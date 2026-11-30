//! Decision ↔ test: what a repo's ADRs say keeps them true, read from the files (issue #2119).
//!
//! An ADR names its enforcers in one of two shapes: a front-matter `enforced_by` list, or the bullets
//! of a closing `## Enforced by` section whose first backticked token is a path. An entry is `path`
//! or `path:symbol`, relative to the repo root (or to the ADR folder). A bullet in the section may
//! also name further backticked symbols of the same file. `enforceable: false` in the front matter,
//! or the bullet `Not machine-enforceable: <reason>.`, exempts the ADR.

use std::path::{Path, PathBuf};

/// Folders that hold a repo's ADRs, in the order they are looked for.
pub const ADR_FOLDERS: [&str; 4] = [
    "docs/adr",
    "docs/decisions",
    "docs/architecture/decisions",
    "adr",
];

/// Status words of an ADR that no longer binds: nothing is asked of it.
const INACTIVE: [&str; 7] = [
    "withdrawn",
    "superseded",
    "deprecated",
    "rejected",
    "draft",
    "proposed",
    "consolidated",
];

/// One thing an ADR names as its enforcer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Enforcer {
    pub path: String,
    pub symbols: Vec<String>,
}

/// An ADR file as read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Adr {
    /// Relative to the repo root.
    pub path: String,
    pub enforcers: Vec<Enforcer>,
    pub exempt: bool,
    /// Why the ADR is exempt, when it says.
    pub exempt_reason: Option<String>,
}

/// The ADR folder of a repo, relative to its root; `None` when the repo keeps no ADRs.
pub fn adr_folder(repo: &Path) -> Option<String> {
    ADR_FOLDERS
        .iter()
        .find(|f| {
            std::fs::read_dir(repo.join(f))
                .is_ok_and(|mut d| d.any(|e| e.is_ok_and(|e| is_adr_file(&e.path()))))
        })
        .map(|f| f.to_string())
}

fn is_adr_file(path: &Path) -> bool {
    path.extension().is_some_and(|e| e == "md")
        && path
            .file_name()
            .is_some_and(|n| !n.to_string_lossy().eq_ignore_ascii_case("README.md"))
}

/// Every active ADR of `folder`, sorted by path.
pub fn read_adrs(repo: &Path, folder: &str) -> anyhow::Result<Vec<Adr>> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(repo.join(folder))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| is_adr_file(p))
        .collect();
    files.sort();
    let mut adrs = Vec::new();
    for file in files {
        let text = std::fs::read_to_string(&file)?;
        let rel = format!("{folder}/{}", file.file_name().unwrap().to_string_lossy());
        if let Some(adr) = parse_adr(&rel, &text) {
            adrs.push(adr);
        }
    }
    Ok(adrs)
}

/// `None` for an ADR whose status says it no longer binds.
pub fn parse_adr(path: &str, text: &str) -> Option<Adr> {
    let (front, body) = split_front_matter(text);
    let value = |key: &str| {
        front
            .iter()
            .find_map(|l| l.strip_prefix(key).and_then(|r| r.strip_prefix(':')))
            .map(|v| v.trim().trim_matches('"').to_string())
    };
    if value("status").is_some_and(|s| INACTIVE.contains(&s.to_lowercase().as_str())) {
        return None;
    }
    let mut enforcers: Vec<Enforcer> = front_list(&front, "enforced_by")
        .into_iter()
        .map(|entry| match entry.split_once(':') {
            Some((p, s)) if !s.is_empty() => Enforcer {
                path: p.to_string(),
                symbols: vec![s.to_string()],
            },
            _ => Enforcer {
                path: entry.trim_end_matches(':').to_string(),
                symbols: vec![],
            },
        })
        .collect();
    let mut exempt = value("enforceable").is_some_and(|v| v.eq_ignore_ascii_case("false"));
    let mut exempt_reason = value("enforceable_reason").filter(|r| !r.is_empty());
    let mut in_section = false;
    for line in body.lines() {
        if line.trim() == "## Enforced by" {
            in_section = true;
            continue;
        }
        if line.starts_with("## ") {
            in_section = false;
        }
        let Some(bullet) = line
            .trim_start()
            .strip_prefix("- ")
            .or_else(|| line.trim_start().strip_prefix("* "))
            .filter(|_| in_section)
        else {
            continue;
        };
        let bullet = bullet.trim().trim_matches('*');
        if let Some(reason) = bullet
            .to_lowercase()
            .starts_with("not machine-enforceable:")
            .then(|| {
                bullet["not machine-enforceable:".len()..]
                    .trim()
                    .to_string()
            })
        {
            exempt = true;
            exempt_reason = Some(reason).filter(|r| !r.is_empty());
            continue;
        }
        let mut ticks = bullet.split('`').skip(1).step_by(2).map(str::to_string);
        if let Some(path) = ticks.next() {
            enforcers.push(Enforcer {
                path,
                symbols: ticks.collect(),
            });
        }
    }
    Some(Adr {
        path: path.to_string(),
        enforcers,
        exempt,
        exempt_reason,
    })
}

fn split_front_matter(text: &str) -> (Vec<&str>, &str) {
    let Some(rest) = text.strip_prefix("---\n") else {
        return (vec![], text);
    };
    match rest.find("\n---") {
        Some(end) => (
            rest[..end].lines().collect(),
            rest[end + 4..].trim_start_matches('\n'),
        ),
        None => (vec![], text),
    }
}

/// The entries of a front-matter list, written inline (`[a, b]`) or as `- a` lines.
fn front_list(front: &[&str], key: &str) -> Vec<String> {
    let Some(at) = front.iter().position(|l| l.starts_with(&format!("{key}:"))) else {
        return vec![];
    };
    let inline = front[at][key.len() + 1..].trim();
    if let Some(list) = inline.strip_prefix('[') {
        return list
            .trim_end_matches(']')
            .split(',')
            .map(|e| e.trim().trim_matches(['"', '\'']).to_string())
            .filter(|e| !e.is_empty())
            .collect();
    }
    front[at + 1..]
        .iter()
        .map_while(|l| l.trim_start().strip_prefix("- "))
        .map(|e| e.trim().trim_matches(['"', '\'']).to_string())
        .collect()
}

/// Whether an enforcer exists: its file is in the repo, and each symbol is in the file's text.
/// `Err` carries what is missing.
pub fn enforcer_exists(repo: &Path, folder: &str, enforcer: &Enforcer) -> Result<(), String> {
    let found = [
        repo.join(&enforcer.path),
        repo.join(folder).join(&enforcer.path),
    ]
    .into_iter()
    .find(|p| p.is_file());
    let Some(file) = found else {
        return Err(format!("`{}` does not exist", enforcer.path));
    };
    let text = std::fs::read_to_string(&file).unwrap_or_default();
    for symbol in &enforcer.symbols {
        if !text.contains(symbol.as_str()) {
            return Err(format!("`{symbol}` is not in `{}`", enforcer.path));
        }
    }
    Ok(())
}
