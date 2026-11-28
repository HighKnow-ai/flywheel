//! The plan: what Autopilot does next, from a snapshot of the board. Pure, so every rule is a table
//! test. A project's stories arrive in execution order (Milestone, Epic, then Story rank), and the
//! plan keeps that order.

use std::collections::VecDeque;

use jiff::{SignedDuration, Timestamp};

use crate::domain::autopilot_limits::{BATCH_SIZE, BATCH_WAIT_MINUTES, SESSION_CAP};
use crate::domain::story::StoryState;
use crate::timestamp::format_rfc3339;

/// The fleet-wide limits. The rate-limit facts lower a project's share of the cap, never raise it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Limits {
    /// Most unattended sessions running at once, across every project.
    pub session_cap: usize,
    /// Most unattended sessions a project runs at once while its limit status is `allowed_warning`.
    pub warning_cap: usize,
    /// A project whose weekly utilization is past this share starts nothing new.
    pub weekly_share: f64,
    /// A Batch closes when it holds this many Stories.
    pub batch_size: usize,
    /// A Batch closes this long after its first Story joined, with fewer Stories.
    pub batch_wait: SignedDuration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            session_cap: SESSION_CAP,
            warning_cap: 2,
            weekly_share: 0.70,
            batch_size: BATCH_SIZE,
            batch_wait: SignedDuration::from_mins(BATCH_WAIT_MINUTES),
        }
    }
}

/// What the plan reads. Every field is a value: the plan opens no connection.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Snapshot {
    pub projects: Vec<ProjectView>,
    /// The project of the latest unattended session. The next round starts after it.
    pub last_served_project: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProjectView {
    pub id: String,
    /// Unattended sessions running now in this project.
    pub running_unattended: usize,
    /// The Developer paused the project: nothing new starts, and what runs finishes.
    pub paused: bool,
    pub limits: Vec<LimitView>,
    pub stories: Vec<StoryView>,
    /// How the project's Landings go: a Batch needs a forge or a landing command.
    pub landing: LandingKind,
    /// The Batch still taking Stories, if one is open.
    pub forming: Option<FormingBatch>,
}

/// What the project's landing setting allows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LandingKind {
    /// A request on a forge, or the project's landing command: a Landing may carry many Stories.
    Batch,
    /// Neither: one Story at a time by local merge.
    Single,
}

/// A Batch that has taken Stories and is not closed.
#[derive(Debug, Clone, PartialEq)]
pub struct FormingBatch {
    pub id: String,
    /// When its first Story joined.
    pub opened_at: Timestamp,
    /// Its Stories, in the order they joined.
    pub story_ids: Vec<String>,
}

pub use crate::domain::story_lane::RiskLane;

/// The stored status of one limit type, as the session policy keeps it (ADR 48).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LimitStatus {
    Allowed,
    Warning,
    Rejected,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LimitView {
    pub limit_type: String,
    pub status: LimitStatus,
    pub utilization: Option<f64>,
    /// `None` when the event named no reset time: the status then holds until a later event says
    /// otherwise.
    pub resets_at: Option<Timestamp>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct StoryView {
    pub id: String,
    pub state: StoryState,
    /// The Story's Epic holds a live grant.
    pub granted: bool,
    pub prepare_only: bool,
    /// A Running Story that a Correction sent back, and no session has worked on since. The plan
    /// resumes it. No other Running Story is a candidate.
    pub corrected: bool,
    /// Why nothing may start it now, when something blocks it. An escalated Story is blocked: its
    /// fourth start never happens.
    pub blocked: Option<String>,
    pub lane: Option<RiskLane>,
    /// The Story is In review and its Checks passed in the run of record: it may join a Batch.
    pub landable: bool,
}

impl StoryView {
    fn may_batch(&self) -> bool {
        self.state == StoryState::InReview
            && self.granted
            && self.landable
            && !self.prepare_only
            && !matches!(self.lane, Some(RiskLane::Wide | RiskLane::OneWay))
    }

    /// A wide Story lands, but in a Landing of its own. A one-way Story is prepare-only: it never
    /// lands by Autopilot.
    fn lands_alone(&self) -> bool {
        self.state == StoryState::InReview
            && self.granted
            && self.landable
            && !self.prepare_only
            && self.lane == Some(RiskLane::Wide)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Start {
        project_id: String,
        story_id: String,
    },
    /// A Running Story that a Correction sent back and no session has worked on since: its session
    /// is launched again.
    Resume {
        project_id: String,
        story_id: String,
    },
    /// A Story that is Ready and granted but not started, and why. Written once to the Run ledger.
    Skip { story_id: String, reason: String },
    /// A project's share of the session cap is lowered (`cap`, 0 for a hold) because of its limits.
    BackOff {
        project_id: String,
        cap: usize,
        reason: String,
    },
    /// Form a Batch: `story_ids` join the project's forming Batch (`batch_id`, or a new one) in
    /// order. With `close`, the Batch is full or its time is up, and it lands.
    FormBatch {
        project_id: String,
        batch_id: Option<String>,
        story_ids: Vec<String>,
        close: bool,
    },
    /// A Story of the forming Batch whose lane turned wide or one-way leaves it before it lands.
    LeaveBatch {
        project_id: String,
        batch_id: String,
        story_id: String,
        reason: String,
    },
    /// A wide Story lands in a Batch of its own.
    LandAlone {
        project_id: String,
        story_id: String,
    },
    /// Land one Story alone by local merge: the project has no forge and no landing command.
    LandSingly {
        project_id: String,
        story_id: String,
    },
}

/// The weekly limit types the session reports start with this.
const WEEKLY_LIMIT_PREFIX: &str = "seven_day";

pub const PREPARE_ONLY_REASON: &str = "prepare-only: Autopilot never starts it";

pub const PAUSED_REASON: &str = "paused";

fn still_in_force(fact: &LimitView, now: Timestamp) -> bool {
    fact.resets_at.is_none_or(|reset| reset > now)
}

/// The lowered cap of a project and why, or `None` when its limits leave the cap alone. A rejection
/// and the weekly share hold every new start; a warning lowers the cap to `limits.warning_cap`.
fn lowered_cap(project: &ProjectView, now: Timestamp, limits: &Limits) -> Option<(usize, String)> {
    let live = || project.limits.iter().filter(|f| still_in_force(f, now));
    if let Some(fact) = live().find(|f| f.status == LimitStatus::Rejected) {
        let until = fact
            .resets_at
            .map_or("a later report".to_string(), format_rfc3339);
        return Some((
            0,
            format!(
                "{} limit rejected: no new start until {until}",
                fact.limit_type
            ),
        ));
    }
    if let Some(fact) = live().find(|f| {
        f.limit_type.starts_with(WEEKLY_LIMIT_PREFIX)
            && f.utilization.is_some_and(|u| u > limits.weekly_share)
    }) {
        let share = fact.utilization.unwrap_or_default() * 100.0;
        return Some((
            0,
            format!(
                "{} limit at {share:.0}%, past {:.0}%: no new start",
                fact.limit_type,
                limits.weekly_share * 100.0
            ),
        ));
    }
    live()
        .find(|f| f.status == LimitStatus::Warning)
        .map(|fact| {
            (
                limits.warning_cap.min(limits.session_cap),
                format!(
                    "{} limit warns: at most {} sessions",
                    fact.limit_type, limits.warning_cap
                ),
            )
        })
}

struct Lane<'a> {
    project_id: &'a str,
    cap: usize,
    running: usize,
    queue: VecDeque<&'a StoryView>,
}

/// What Autopilot does now. The actions come back as back-offs, then skips, then starts. Starts go
/// round-robin over the projects, beginning after `snapshot.last_served_project`, and stop at the
/// fleet-wide cap and at each project's own cap.
pub fn plan(snapshot: &Snapshot, now: Timestamp, limits: &Limits) -> Vec<Action> {
    let mut backoffs = Vec::new();
    let mut skips = Vec::new();
    let mut lanes = Vec::new();

    let mut projects: Vec<&ProjectView> = snapshot.projects.iter().collect();
    projects.sort_by(|a, b| a.id.cmp(&b.id));
    for project in projects {
        if project.paused {
            // A paused project keeps its lane so its running sessions still count against the
            // fleet cap, but it queues nothing.
            for story in project
                .stories
                .iter()
                .filter(|s| s.state == StoryState::Ready && s.granted)
            {
                skips.push(Action::Skip {
                    story_id: story.id.clone(),
                    reason: PAUSED_REASON.to_string(),
                });
            }
            lanes.push(Lane {
                project_id: &project.id,
                cap: 0,
                running: project.running_unattended,
                queue: VecDeque::new(),
            });
            continue;
        }
        let cap = match lowered_cap(project, now, limits) {
            Some((cap, reason)) => {
                backoffs.push(Action::BackOff {
                    project_id: project.id.clone(),
                    cap,
                    reason,
                });
                cap
            }
            None => limits.session_cap,
        };
        let mut queue = VecDeque::new();
        for story in &project.stories {
            let candidate = story.state == StoryState::Ready
                || (story.state == StoryState::Running && story.corrected);
            if !candidate || !story.granted {
                continue;
            }
            let reason = if story.prepare_only {
                Some(PREPARE_ONLY_REASON.to_string())
            } else {
                story.blocked.clone()
            };
            match reason {
                Some(reason) => skips.push(Action::Skip {
                    story_id: story.id.clone(),
                    reason,
                }),
                None => queue.push_back(story),
            }
        }
        lanes.push(Lane {
            project_id: &project.id,
            cap,
            running: project.running_unattended,
            queue,
        });
    }

    if let Some(last) = &snapshot.last_served_project {
        if let Some(at) = lanes.iter().position(|l| l.project_id > last.as_str()) {
            lanes.rotate_left(at);
        }
    }

    let mut running: usize = lanes.iter().map(|l| l.running).sum();
    let mut starts = Vec::new();
    'rounds: loop {
        let mut started = false;
        for lane in &mut lanes {
            if running >= limits.session_cap {
                break 'rounds;
            }
            if lane.running >= lane.cap {
                continue;
            }
            if let Some(story) = lane.queue.pop_front() {
                let (project_id, story_id) = (lane.project_id.to_string(), story.id.clone());
                starts.push(if story.corrected {
                    Action::Resume {
                        project_id,
                        story_id,
                    }
                } else {
                    Action::Start {
                        project_id,
                        story_id,
                    }
                });
                lane.running += 1;
                running += 1;
                started = true;
            }
        }
        if !started {
            break;
        }
    }

    let landings = landing_actions(&snapshot.projects, now, limits);
    backoffs
        .into_iter()
        .chain(skips)
        .chain(starts)
        .chain(landings)
        .collect()
}

/// The landing half of the plan, for every project in id order. A Story joins a Batch when it may
/// batch (see [`StoryView`]). A Batch closes at `batch_size` Stories, or `batch_wait` after its
/// first Story joined.
fn landing_actions(projects: &[ProjectView], now: Timestamp, limits: &Limits) -> Vec<Action> {
    let mut ordered: Vec<&ProjectView> = projects.iter().collect();
    ordered.sort_by(|a, b| a.id.cmp(&b.id));
    ordered
        .into_iter()
        .flat_map(|project| landing_for(project, now, limits))
        .collect()
}

fn lane_reason(lane: Option<RiskLane>) -> &'static str {
    match lane {
        Some(RiskLane::OneWay) => "its Risk lane is one-way: it waits for the Developer's Merge",
        _ => "its Risk lane is wide: it lands alone",
    }
}

fn landing_for(project: &ProjectView, now: Timestamp, limits: &Limits) -> Vec<Action> {
    let mut actions = Vec::new();
    let mut members: Vec<&String> = project
        .forming
        .as_ref()
        .map_or(Vec::new(), |b| b.story_ids.iter().collect());
    if let Some(forming) = &project.forming {
        let leaving = |id: &String| {
            project.stories.iter().find(|s| &s.id == id).filter(|s| {
                s.state == StoryState::InReview
                    && matches!(s.lane, Some(RiskLane::Wide | RiskLane::OneWay))
            })
        };
        for id in &forming.story_ids {
            if let Some(story) = leaving(id) {
                actions.push(Action::LeaveBatch {
                    project_id: project.id.clone(),
                    batch_id: forming.id.clone(),
                    story_id: id.clone(),
                    reason: lane_reason(story.lane).to_string(),
                });
            }
        }
        members.retain(|id| leaving(id).is_none());
    }
    let mut eligible = project
        .stories
        .iter()
        .filter(|s| s.may_batch() && !members.contains(&&s.id));
    match project.landing {
        LandingKind::Single => {
            let next = project
                .stories
                .iter()
                .find(|s| (s.may_batch() || s.lands_alone()) && !members.contains(&&s.id));
            actions.extend(next.map(|story| Action::LandSingly {
                project_id: project.id.clone(),
                story_id: story.id.clone(),
            }));
        }
        LandingKind::Batch => {
            actions.extend(
                project
                    .stories
                    .iter()
                    .filter(|s| s.lands_alone())
                    .map(|story| Action::LandAlone {
                        project_id: project.id.clone(),
                        story_id: story.id.clone(),
                    }),
            );
            let room = limits.batch_size.saturating_sub(members.len());
            let joining: Vec<String> = eligible.by_ref().take(room).map(|s| s.id.clone()).collect();
            let total = members.len() + joining.len();
            if total == 0 {
                return actions;
            }
            let opened_at = project.forming.as_ref().map_or(now, |b| b.opened_at);
            let close =
                total >= limits.batch_size || now.duration_since(opened_at) >= limits.batch_wait;
            if joining.is_empty() && !close {
                return actions;
            }
            actions.push(Action::FormBatch {
                project_id: project.id.clone(),
                batch_id: project.forming.as_ref().map(|b| b.id.clone()),
                story_ids: joining,
                close,
            });
        }
    }
    actions
}
