//! The Shape check (issue #2117, decisions #2090, #2099 and #2108): the deterministic test a Story or an
//! Epic must pass before Autopilot takes it.
//!
//! [`shape_check`] is pure over a [`ShapeInput`]. It returns [`ShapeCheck::Pass`], or
//! [`ShapeCheck::Refused`] with every reason, never only the first. A prose dependency it can resolve
//! comes with the field Shaping can write ([`ProposedField`]); the check writes nothing.
//!
//! | Rule | Refuses when |
//! |---|---|
//! | open sub-issue | `open_sub_issues` is above 0 |
//! | open boxes | more than [`MAX_OPEN_BOXES`] unticked `- [ ]` lines in the body, struck-through ones not counted |
//! | owner or hardware marker | a label in [`MARKER_LABELS`], a phrase of [`ACTION_MARKERS`] in an unchecked box or in a title with no [`READY_LABEL`], or a phrase of [`HOLD_PHRASES`] in the body or a comment |
//! | prose dependency | a dependency stated in the body that no blocker field carries |
//! | missing criterion | a Story has none |
//! | unchecked criterion | a criterion has no Check |
//! | size | the estimate is L |
//! | criteria | more than [`MAX_CRITERIA`] |
//! | Context packet | above [`SOFT_LIMIT_TOKENS`] |
//!
//! The thresholds of the open boxes, the size, the criteria and the packet come from the decisions.
//! The marker rule follows the research note `docs/research/shape-check-and-risk-lanes.md` (rule S3);
//! the dependency phrases are this module's choice. A dependency or hold phrase is also read in
//! [`ShapeInput::comments`]; the board stores no comment, so a caller that has the issue's latest
//! comments sets them and the board read leaves them empty.

use anyhow::Context;
use rusqlite::{params, Connection};
use serde::Serialize;

use crate::context_packet::SOFT_LIMIT_TOKENS;
use crate::domain::acceptance_criterion::criteria_for_story;
use crate::domain::check::check_for_criterion;
use crate::domain::story::get_story;
use crate::domain::story_blockers::Blocker;

/// "More than about 3 open boxes" refuses: 4 refuses, 3 passes.
pub const MAX_OPEN_BOXES: usize = 3;
/// A Story with more than 5 criteria is split (decision #2108).
pub const MAX_CRITERIA: usize = 5;

/// Labels that mark work for the owner or for hardware.
pub const MARKER_LABELS: [&str; 3] = ["ready-for-human", "owner-hold", "hardware"];
/// Phrases (matched in lower case) that make an unchecked box line, or a title with no
/// `ready-for-agent` label, work for the owner or for hardware (research #2090, rule S3).
pub const ACTION_MARKERS: [&str; 11] = [
    "by hand",
    "the owner runs",
    "the owner starts",
    "the owner re-runs",
    "the owner dispatches",
    "owner runs",
    "hardware",
    "physical device",
    "ms-a2",
    "nixos",
    "hosted macos",
];
/// Phrases that hold work, or put its spend in the owner's hands, wherever the body or a comment says
/// them (S3 hold phrases, S7 spend).
pub const HOLD_PHRASES: [&str; 14] = [
    "do not work on it now",
    "don't work on it now",
    "for later",
    "held by the owner",
    "the owner's call",
    "owner hold",
    "owner-hold",
    "owner only",
    "owner-only",
    "needs the owner",
    "paid run",
    "paid eval",
    "hosted macos",
    "vertex credentials",
];
/// The label that, applied to an issue, outweighs a marker in its title.
pub const READY_LABEL: &str = "ready-for-agent";

/// Words that open a dependency clause, matched as whole words in lower case.
const DEPENDENCY_TRIGGERS: [&str; 9] = [
    "after",
    "blocked by",
    "depends on",
    "waits on",
    "waiting on",
    "runs after",
    "requires",
    "once",
    "not before",
];
/// A clause with one of these and no reference is a dependency Shaping cannot resolve ("after the release").
const RELEASE_WORDS: [&str; 4] = ["release", "ships", "shipped", "tag"];
const MONTHS: [&str; 12] = [
    "january",
    "february",
    "march",
    "april",
    "may",
    "june",
    "july",
    "august",
    "september",
    "october",
    "november",
    "december",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordKind {
    Story,
    Epic,
}

/// A Story's size estimate (decision #2108).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Size {
    S,
    M,
    L,
}

impl Size {
    pub fn as_str(self) -> &'static str {
        match self {
            Size::S => "S",
            Size::M => "M",
            Size::L => "L",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "S" => Some(Size::S),
            "M" => Some(Size::M),
            "L" => Some(Size::L),
            _ => None,
        }
    }
}

/// The size estimate stored on a Story, or `None` when Shaping gave none.
pub fn story_size(conn: &Connection, story_id: &str) -> anyhow::Result<Option<Size>> {
    let stored: Option<String> = conn
        .query_row(
            "SELECT size FROM stories WHERE id = ?1",
            params![story_id],
            |r| r.get(0),
        )
        .with_context(|| format!("Story {story_id:?} not found"))?;
    Ok(stored.as_deref().and_then(Size::parse))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShapeCriterion {
    pub statement: String,
    pub has_check: bool,
}

/// A Story or Epic the prose may name, to resolve a dependency to a field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnownRecord {
    pub kind: RecordKind,
    pub id: String,
    pub key: String,
    pub title: String,
}

/// The shaped record the check judges.
#[derive(Debug, Clone)]
pub struct ShapeInput {
    pub kind: RecordKind,
    pub title: String,
    pub body: String,
    /// The issue's latest comments, oldest first. Not stored on the board yet: empty until a caller
    /// that read them from the forge sets them.
    pub comments: Vec<String>,
    pub labels: Vec<String>,
    pub open_sub_issues: u32,
    /// A Story's criteria. An Epic carries none.
    pub criteria: Vec<ShapeCriterion>,
    pub size: Option<Size>,
    /// The Context packet's estimated tokens. `None` when there is no packet to measure (an Epic).
    pub packet_tokens: Option<usize>,
    /// The blocker and not-before fields already written.
    pub fields: Vec<ProposedField>,
    /// The Stories and Epics a dependency may name.
    pub known: Vec<KnownRecord>,
    /// An issue number is a blocker only while the project mirrors.
    pub mirror_enabled: bool,
}

/// A value the Shaping step can write, as a blocker or a not-before date.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ProposedField {
    Story {
        id: String,
        key: String,
    },
    Epic {
        id: String,
        key: String,
    },
    Issue {
        number: u64,
    },
    /// `YYYY-MM-DD`.
    NotBefore {
        date: String,
    },
}

impl ProposedField {
    /// The blocker to add, or `None` for a date.
    pub fn blocker(&self) -> Option<Blocker> {
        match self {
            ProposedField::Story { id, .. } => Some(Blocker::Story(id.clone())),
            ProposedField::Epic { id, .. } => Some(Blocker::Epic(id.clone())),
            ProposedField::Issue { number } => Some(Blocker::Issue(*number)),
            ProposedField::NotBefore { .. } => None,
        }
    }

    fn words(&self) -> String {
        match self {
            ProposedField::Story { key, .. } => format!("blocker Story {key}"),
            ProposedField::Epic { key, .. } => format!("blocker Epic {key}"),
            ProposedField::Issue { number } => format!("blocker issue #{number}"),
            ProposedField::NotBefore { date } => format!("not-before {date}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ShapeRefusal {
    OpenSubIssue {
        count: u32,
    },
    OpenBoxes {
        count: usize,
    },
    /// A label or phrase that marks work for the owner or for hardware.
    Marker {
        markers: Vec<String>,
    },
    /// A dependency in prose. `proposed` is what Shaping can write; it is empty when nothing resolves.
    ProseDependency {
        text: String,
        proposed: Vec<ProposedField>,
    },
    MissingCriterion,
    UncheckedCriteria {
        criteria: Vec<String>,
    },
    SizeL,
    TooManyCriteria {
        count: usize,
    },
    OversizedPacket {
        tokens: usize,
    },
}

impl ShapeRefusal {
    /// One sentence for the Developer.
    pub fn words(&self) -> String {
        match self {
            ShapeRefusal::OpenSubIssue { count } => {
                format!("{count} sub-issue(s) are still open. Close or split them first.")
            }
            ShapeRefusal::OpenBoxes { count } => format!(
                "{count} boxes are open (at most {MAX_OPEN_BOXES}). Make each one a criterion or a Story."
            ),
            ShapeRefusal::Marker { markers } => format!(
                "It is marked for the owner or for hardware ({}).",
                markers.join(", ")
            ),
            ShapeRefusal::ProseDependency { text, proposed } if proposed.is_empty() => format!(
                "A dependency is stated in prose and names nothing Shaping can resolve: \"{text}\". Write it as a blocker or a not-before date."
            ),
            ShapeRefusal::ProseDependency { text, proposed } => format!(
                "A dependency is stated in prose: \"{text}\". Propose: {}.",
                proposed
                    .iter()
                    .map(ProposedField::words)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            ShapeRefusal::MissingCriterion => "It has no criterion.".to_string(),
            ShapeRefusal::UncheckedCriteria { criteria } => format!(
                "{} criteria have no Check.",
                criteria.len()
            ),
            ShapeRefusal::SizeL => "Its size estimate is L. Split it.".to_string(),
            ShapeRefusal::TooManyCriteria { count } => {
                format!("It has {count} criteria (at most {MAX_CRITERIA}). Split it.")
            }
            ShapeRefusal::OversizedPacket { tokens } => format!(
                "Its Context packet is about {tokens} tokens (soft limit {SOFT_LIMIT_TOKENS}). Split it."
            ),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShapeCheck {
    Pass,
    /// Every reason, in the order of the table above.
    Refused(Vec<ShapeRefusal>),
}

pub fn shape_check(input: &ShapeInput) -> ShapeCheck {
    let mut reasons = Vec::new();
    if input.open_sub_issues > 0 {
        reasons.push(ShapeRefusal::OpenSubIssue {
            count: input.open_sub_issues,
        });
    }
    let open = open_boxes(&input.body);
    if open > MAX_OPEN_BOXES {
        reasons.push(ShapeRefusal::OpenBoxes { count: open });
    }
    let markers = markers(input);
    if !markers.is_empty() {
        reasons.push(ShapeRefusal::Marker { markers });
    }
    reasons.extend(prose_dependencies(input));
    if input.kind == RecordKind::Story {
        if input.criteria.is_empty() {
            reasons.push(ShapeRefusal::MissingCriterion);
        }
        let unchecked: Vec<String> = input
            .criteria
            .iter()
            .filter(|c| !c.has_check)
            .map(|c| c.statement.clone())
            .collect();
        if !unchecked.is_empty() {
            reasons.push(ShapeRefusal::UncheckedCriteria {
                criteria: unchecked,
            });
        }
        if input.size == Some(Size::L) {
            reasons.push(ShapeRefusal::SizeL);
        }
        if input.criteria.len() > MAX_CRITERIA {
            reasons.push(ShapeRefusal::TooManyCriteria {
                count: input.criteria.len(),
            });
        }
        if let Some(tokens) = input.packet_tokens.filter(|t| *t > SOFT_LIMIT_TOKENS) {
            reasons.push(ShapeRefusal::OversizedPacket { tokens });
        }
    }
    if reasons.is_empty() {
        ShapeCheck::Pass
    } else {
        ShapeCheck::Refused(reasons)
    }
}

/// Unticked checkbox lines: `- [ ]` and `* [ ]`.
fn open_boxes(body: &str) -> usize {
    unchecked_box_lines(body).count()
}

/// Unchecked box lines whose text is not struck through (`- [ ] ~~old~~`).
fn unchecked_box_lines(body: &str) -> impl Iterator<Item = &str> {
    body.lines()
        .map(str::trim_start)
        .filter_map(|l| l.strip_prefix("- [ ]").or_else(|| l.strip_prefix("* [ ]")))
        .map(str::trim)
        .filter(|text| !text.starts_with("~~"))
}

fn markers(input: &ShapeInput) -> Vec<String> {
    let mut found: Vec<String> = input
        .labels
        .iter()
        .map(|l| l.to_ascii_lowercase())
        .filter(|l| MARKER_LABELS.contains(&l.as_str()))
        .collect();
    let mut note = |phrase: &str| {
        if !found.iter().any(|f| f == phrase) {
            found.push(phrase.to_string());
        }
    };
    let ready = input
        .labels
        .iter()
        .any(|l| l.eq_ignore_ascii_case(READY_LABEL));
    let mut actions: Vec<String> = unchecked_box_lines(&input.body)
        .map(str::to_ascii_lowercase)
        .collect();
    if !ready {
        actions.push(input.title.to_ascii_lowercase());
    }
    for phrase in ACTION_MARKERS {
        if actions.iter().any(|text| text.contains(phrase)) {
            note(phrase);
        }
    }
    let said = std::iter::once(input.body.as_str())
        .chain(input.comments.iter().map(String::as_str))
        .collect::<Vec<_>>()
        .join("\n")
        .to_ascii_lowercase();
    for phrase in HOLD_PHRASES {
        if said.contains(phrase) {
            note(phrase);
        }
    }
    found
}

/// One refusal per body line that states a dependency no field carries yet.
fn prose_dependencies(input: &ShapeInput) -> Vec<ShapeRefusal> {
    let mut refusals = Vec::new();
    for line in input
        .body
        .lines()
        .chain(input.comments.iter().flat_map(|c| c.lines()))
    {
        let Some(clause) = dependency_clause(line) else {
            continue;
        };
        let (resolved, unresolved) = references(clause, input);
        let release_only = resolved.is_empty() && !unresolved && mentions_release(clause);
        if resolved.is_empty() && !unresolved && !release_only {
            continue;
        }
        let new: Vec<ProposedField> = resolved
            .into_iter()
            .filter(|f| !input.fields.contains(f))
            .collect();
        if new.is_empty() && !unresolved && !release_only {
            continue;
        }
        refusals.push(ShapeRefusal::ProseDependency {
            text: line.trim().trim_start_matches(['-', '*', ' ']).to_string(),
            proposed: new,
        });
    }
    refusals
}

fn mentions_release(clause: &str) -> bool {
    let lower = clause.to_ascii_lowercase();
    let found = words(&lower).any(|w| RELEASE_WORDS.contains(&w));
    found
}

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !(c.is_alphanumeric() || c == '#' || c == '-'))
        .filter(|w| !w.is_empty())
}

/// The text after the first dependency trigger in `line`, as a whole word.
fn dependency_clause(line: &str) -> Option<&str> {
    let lower = line.to_ascii_lowercase();
    DEPENDENCY_TRIGGERS
        .iter()
        .filter_map(|trigger| {
            let mut from = 0;
            while let Some(at) = lower[from..].find(trigger) {
                let start = from + at;
                let end = start + trigger.len();
                let before_ok = lower[..start]
                    .chars()
                    .next_back()
                    .is_none_or(|c| !c.is_alphanumeric());
                let after_ok = lower[end..]
                    .chars()
                    .next()
                    .is_none_or(|c| !c.is_alphanumeric());
                if before_ok && after_ok {
                    return Some(end);
                }
                from = end;
            }
            None
        })
        .min()
        .map(|end| &line[end..])
}

/// The fields a clause resolves to, and whether any reference in it does not resolve.
fn references(clause: &str, input: &ShapeInput) -> (Vec<ProposedField>, bool) {
    let mut resolved: Vec<ProposedField> = Vec::new();
    let mut unresolved = false;
    let push = |field: ProposedField, resolved: &mut Vec<ProposedField>| {
        if !resolved.contains(&field) {
            resolved.push(field);
        }
    };
    let tokens: Vec<&str> = words(clause).collect();
    for (i, token) in tokens.iter().enumerate() {
        if let Some(number) = token.strip_prefix('#').and_then(|n| n.parse::<u64>().ok()) {
            if number > 0 && input.mirror_enabled {
                push(ProposedField::Issue { number }, &mut resolved);
            } else {
                unresolved = true;
            }
        } else if is_key(token) {
            match input
                .known
                .iter()
                .find(|k| k.key.eq_ignore_ascii_case(token))
            {
                Some(k) => push(field_of(k), &mut resolved),
                None => unresolved = true,
            }
        } else if is_iso_date(token) {
            push(
                ProposedField::NotBefore {
                    date: (*token).to_string(),
                },
                &mut resolved,
            );
        } else if MONTHS.contains(&token.to_ascii_lowercase().as_str())
            && tokens
                .get(i + 1)
                .is_some_and(|y| y.len() == 4 && y.chars().all(|c| c.is_ascii_digit()))
        {
            unresolved = true;
        }
    }
    let lower = clause.to_ascii_lowercase();
    for known in &input.known {
        let title = known.title.to_ascii_lowercase();
        if title.len() >= 4 && lower.contains(&title) {
            push(field_of(known), &mut resolved);
        }
    }
    (resolved, unresolved)
}

fn field_of(known: &KnownRecord) -> ProposedField {
    match known.kind {
        RecordKind::Story => ProposedField::Story {
            id: known.id.clone(),
            key: known.key.clone(),
        },
        RecordKind::Epic => ProposedField::Epic {
            id: known.id.clone(),
            key: known.key.clone(),
        },
    }
}

/// `FLY-25`: letters, a hyphen and digits.
fn is_key(token: &str) -> bool {
    token.split_once('-').is_some_and(|(prefix, number)| {
        !prefix.is_empty()
            && prefix.chars().all(|c| c.is_ascii_alphabetic())
            && !number.is_empty()
            && number.chars().all(|c| c.is_ascii_digit())
    })
}

fn is_iso_date(token: &str) -> bool {
    let parts: Vec<&str> = token.split('-').collect();
    matches!(parts.as_slice(), [y, m, d]
        if y.len() == 4 && m.len() == 2 && d.len() == 2
            && parts.iter().all(|p| p.chars().all(|c| c.is_ascii_digit())))
}

/// The input for a Story on the board, read from the database only, so the board lock may be held.
/// Labels and open sub-issues are not stored on the board yet, and the Context packet needs git
/// (`context_packet_size`); a caller that knows them sets those fields before it runs the check.
pub fn shape_input_for_story(conn: &Connection, story_id: &str) -> anyhow::Result<ShapeInput> {
    let story =
        get_story(conn, story_id)?.with_context(|| format!("Story {story_id:?} not found"))?;
    let mut criteria = Vec::new();
    for criterion in criteria_for_story(conn, story_id)? {
        criteria.push(ShapeCriterion {
            has_check: check_for_criterion(conn, &criterion.id)?.is_some(),
            statement: criterion.statement,
        });
    }
    let mut known = Vec::new();
    for (kind, table) in [(RecordKind::Story, "stories"), (RecordKind::Epic, "epics")] {
        let mut stmt = conn.prepare(&format!(
            "SELECT id, key, title FROM {table} WHERE project_id = ?1"
        ))?;
        let rows = stmt.query_map(params![story.project_id], |r| {
            Ok(KnownRecord {
                kind,
                id: r.get(0)?,
                key: r.get(1)?,
                title: r.get(2)?,
            })
        })?;
        for row in rows {
            let row = row?;
            if row.id != story.id {
                known.push(row);
            }
        }
    }
    Ok(ShapeInput {
        kind: RecordKind::Story,
        title: story.title.clone(),
        comments: Vec::new(),
        body: story.description.clone().unwrap_or_default(),
        labels: Vec::new(),
        open_sub_issues: 0,
        criteria,
        size: story_size(conn, story_id)?,
        packet_tokens: None,
        fields: written_fields(conn, story_id, &known)?,
        known,
        mirror_enabled: crate::domain::issue_mirror::read_settings(conn, &story.project_id)?
            .enabled,
    })
}

fn written_fields(
    conn: &Connection,
    story_id: &str,
    known: &[KnownRecord],
) -> anyhow::Result<Vec<ProposedField>> {
    let mut stmt = conn.prepare(
        "SELECT blocker_story_id, blocker_epic_id, issue_number FROM story_blockers WHERE story_id = ?1",
    )?;
    let rows = stmt.query_map(params![story_id], |r| {
        Ok((
            r.get::<_, Option<String>>(0)?,
            r.get::<_, Option<String>>(1)?,
            r.get::<_, Option<i64>>(2)?,
        ))
    })?;
    let mut fields = Vec::new();
    for row in rows {
        let (story, epic, issue) = row?;
        if let Some(number) = issue {
            fields.push(ProposedField::Issue {
                number: number as u64,
            });
        } else if let Some(id) = story.or(epic) {
            if let Some(k) = known.iter().find(|k| k.id == id) {
                fields.push(field_of(k));
            }
        }
    }
    Ok(fields)
}
