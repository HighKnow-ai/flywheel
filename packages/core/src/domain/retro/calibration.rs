//! The size-calibration signal of the retro pass (decision 2108): Shaping gives each Story a size,
//! and the sessions of Stories that ended show what each size really took.

use rusqlite::{params, Transaction};

use super::{plural, Candidate, Evidence};

/// The fewest sized Stories with an ended session that a size needs before it is compared: fewer
/// make an average of one or two outliers.
pub const MIN_STORIES_PER_SIZE: usize = 3;

/// A smaller size took clearly more than a larger one when its average duration is above this many
/// times the larger's: a gap under a quarter is within the spread of one Story to the next.
pub const INVERSION_RATIO: f64 = 1.25;

/// An S or M size took as long as an L when its average duration reaches this share of the L's:
/// at four fifths the estimate no longer separates the two.
pub const AS_LONG_AS_LARGE_SHARE: f64 = 0.8;

const SIZES: [&str; 3] = ["S", "M", "L"];

struct SizedStory {
    key: String,
    issue: Option<i64>,
    size: &'static str,
    duration_ms: i64,
    tokens: i64,
    ended_at: String,
}

impl SizedStory {
    fn cites(&self) -> Vec<String> {
        let mut cites = vec![self.key.clone()];
        cites.extend(self.issue.map(|n| format!("#{n}")));
        cites
    }
}

fn sized_stories(
    tx: &Transaction,
    project_id: &str,
    until: &str,
) -> anyhow::Result<Vec<SizedStory>> {
    let mut stmt = tx.prepare(
        "SELECT s.key, s.issue_number, s.size, SUM(r.duration_ms), \
                SUM(COALESCE(r.tokens_in, 0) + COALESCE(r.tokens_out, 0)), MAX(r.ended_at) \
         FROM stories s JOIN sessions r ON r.story_id = s.id \
         WHERE s.project_id = ?1 AND s.size IS NOT NULL \
           AND r.ended_at IS NOT NULL AND r.ended_at <= ?2 AND r.duration_ms IS NOT NULL \
         GROUP BY s.id ORDER BY s.key",
    )?;
    let rows = stmt
        .query_map(params![project_id, until], |r| {
            let size: String = r.get(2)?;
            Ok(SizedStory {
                key: r.get(0)?,
                issue: r.get(1)?,
                size: SIZES.into_iter().find(|s| *s == size).unwrap_or("S"),
                duration_ms: r.get(3)?,
                tokens: r.get(4)?,
                ended_at: r.get(5)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>();
    Ok(rows?)
}

fn average(stories: &[&SizedStory], measure: impl Fn(&SizedStory) -> i64) -> f64 {
    stories.iter().map(|s| measure(s) as f64).sum::<f64>() / stories.len() as f64
}

fn minutes(ms: f64) -> String {
    format!("{:.0} min", ms / 60_000.0)
}

/// At most one candidate: the pair of sizes whose averages are the most out of order.
pub(super) fn size_calibration(
    tx: &Transaction,
    project_id: &str,
    until: &str,
) -> anyhow::Result<Vec<Candidate>> {
    let stories = sized_stories(tx, project_id, until)?;
    let by_size: Vec<(&str, Vec<&SizedStory>)> = SIZES
        .into_iter()
        .map(|size| (size, stories.iter().filter(|s| s.size == size).collect()))
        .filter(|(_, group): &(&str, Vec<&SizedStory>)| group.len() >= MIN_STORIES_PER_SIZE)
        .collect();

    let mut worst: Option<(f64, usize, usize)> = None;
    for (i, (_, small)) in by_size.iter().enumerate() {
        for (j, (large_size, large)) in by_size.iter().enumerate().skip(i + 1) {
            let ratio = average(small, |s| s.duration_ms) / average(large, |s| s.duration_ms);
            let fires =
                ratio > INVERSION_RATIO || (*large_size == "L" && ratio >= AS_LONG_AS_LARGE_SHARE);
            if fires && worst.is_none_or(|(w, _, _)| ratio > w) {
                worst = Some((ratio, i, j));
            }
        }
    }
    let Some((_, i, j)) = worst else {
        return Ok(Vec::new());
    };
    let (small_size, small) = &by_size[i];
    let (large_size, large) = &by_size[j];
    let figures = |group: &[&SizedStory]| {
        format!(
            "{} on average, {} tokens",
            minutes(average(group, |s| s.duration_ms)),
            average(group, |s| s.tokens).round()
        )
    };
    Ok(vec![Candidate {
        signature: format!("size_calibration:{small_size}:{large_size}"),
        kind: "shaping_constraint",
        title: format!(
            "Constrain Shaping: {small_size} Stories took as long as {large_size} Stories"
        ),
        summary: format!(
            "{} sized {small_size} took {}. {} sized {large_size} took {}. Shaping may estimate a Story as {large_size} when it looks like the {small_size} Stories that took this long, and size from what sessions took.",
            plural(small.len(), "Story", "Stories"),
            figures(small),
            plural(large.len(), "Story", "Stories"),
            figures(large),
        ),
        needs: MIN_STORIES_PER_SIZE,
        evidence: small
            .iter()
            .chain(large.iter())
            .map(|s| Evidence {
                at: s.ended_at.clone(),
                cites: s.cites(),
            })
            .collect(),
    }])
}
