//! The Needs you kinds, defined once (docs/mvp-spec.md §2 and §13; decision #2094). [`KINDS`] is the only
//! place a kind's wire name, rank, label and payload are written: the ranking in `needs_you`, the
//! command's DTO and the renderer all read it, so no kind's rank or label lives in two places.
//!
//! The ranks, most urgent first:
//!
//! | rank | kinds |
//! |---|---|
//! | 1 | Gated action, permission request, question (a live session is held) |
//! | 2 | Escalated |
//! | 3 | Parked |
//! | 4 | Stopped |
//! | 5 | Epic Proposal (reserved: [`EPIC_PROPOSAL_RANK`]) |
//! | 6 | Review, judged-on change |
//! | 7 | Yours |
//! | 8 | Confirm exit test |
//! | 9 | Proposals |
//! | 10 | Shaping Round |
//!
//! Kinds that share a rank are mixed by age.

use super::needs_you::NeedsYouItem;

/// What an item waits on the developer for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NeedsYouKind {
    GatedAction,
    PermissionRequest,
    /// An agent's question (`AskUserQuestion`), answered rather than allowed.
    Question,
    /// A Story past its third correction: the Story, not its session, is wrong.
    Escalated,
    /// A Story Autopilot set aside because it needs a one-way decision no record answers.
    Parked,
    /// A Stopped Story, or one whose worktree is missing (`NeedsYouItem::missing_worktree`).
    Stopped,
    Review,
    /// A Proposal that changes what a Story is judged on (issue #163), ranked with Review.
    JudgedOn,
    /// A prepare-only Story: built for the Developer, never merged by Autopilot.
    Yours,
    ConfirmExitTest,
    /// The Proposals filed during execution, as one row (issue #162).
    Proposals,
    ShapingRound,
}

/// The payload an item of a kind carries, as a field of [`NeedsYouItem`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Payload {
    /// The item's record alone.
    None,
    Request,
    Escalation,
    Parked,
    Yours,
    Stopped,
    Review,
    JudgedOn,
    ConfirmExitTest,
    Proposals,
    Round,
}

impl Payload {
    /// Whether `item` carries this payload.
    pub fn is_carried_by(self, item: &NeedsYouItem) -> bool {
        match self {
            Payload::None => true,
            Payload::Request => item.request.is_some(),
            Payload::Escalation => item.escalation.is_some(),
            Payload::Parked => item.parked.is_some(),
            Payload::Yours => item.yours.is_some(),
            Payload::Stopped => item.missing_worktree || item.session_id.is_some(),
            Payload::Review => true,
            Payload::JudgedOn => item.judged_on.is_some(),
            Payload::ConfirmExitTest => item.milestone_title.is_some() || item.exit_test.is_some(),
            Payload::Proposals => item.proposals.is_some(),
            Payload::Round => item.round.is_some(),
        }
    }
}

/// One row of the table.
#[derive(Debug, Clone, Copy)]
pub struct KindSpec {
    pub kind: NeedsYouKind,
    /// The kind's name on the wire.
    pub name: &'static str,
    /// The kind's place in the order; kinds that share a rank are mixed by age.
    pub rank: u8,
    /// The kind's word, as the card's lead line reads it.
    pub label: &'static str,
    pub payload: Payload,
}

/// The rank spec §13 gives the Epic Proposal. No row holds it yet: the Epic Proposal's own row
/// takes it, and this constant goes then.
pub const EPIC_PROPOSAL_RANK: u8 = 5;

/// Every kind, once.
pub const KINDS: [KindSpec; 12] = [
    KindSpec {
        kind: NeedsYouKind::GatedAction,
        name: "gated_action",
        rank: 1,
        label: "Gated action",
        payload: Payload::Request,
    },
    KindSpec {
        kind: NeedsYouKind::PermissionRequest,
        name: "permission_request",
        rank: 1,
        label: "Permission request",
        payload: Payload::Request,
    },
    KindSpec {
        kind: NeedsYouKind::Question,
        name: "question",
        rank: 1,
        label: "Question",
        payload: Payload::Request,
    },
    KindSpec {
        kind: NeedsYouKind::Escalated,
        name: "escalated",
        rank: 2,
        label: "Escalated",
        payload: Payload::Escalation,
    },
    KindSpec {
        kind: NeedsYouKind::Parked,
        name: "parked",
        rank: 3,
        label: "Parked",
        payload: Payload::Parked,
    },
    KindSpec {
        kind: NeedsYouKind::Stopped,
        name: "stopped",
        rank: 4,
        label: "Stopped",
        payload: Payload::Stopped,
    },
    KindSpec {
        kind: NeedsYouKind::Review,
        name: "review",
        rank: 6,
        label: "Review",
        payload: Payload::Review,
    },
    KindSpec {
        kind: NeedsYouKind::JudgedOn,
        name: "judged_on",
        rank: 6,
        label: "Judged-on change",
        payload: Payload::JudgedOn,
    },
    KindSpec {
        kind: NeedsYouKind::Yours,
        name: "yours",
        rank: 7,
        label: "Yours",
        payload: Payload::Yours,
    },
    KindSpec {
        kind: NeedsYouKind::ConfirmExitTest,
        name: "confirm_exit_test",
        rank: 8,
        label: "Confirm exit test",
        payload: Payload::ConfirmExitTest,
    },
    KindSpec {
        kind: NeedsYouKind::Proposals,
        name: "proposals",
        rank: 9,
        label: "Proposals",
        payload: Payload::Proposals,
    },
    KindSpec {
        kind: NeedsYouKind::ShapingRound,
        name: "shaping_round",
        rank: 10,
        label: "Shaping Round",
        payload: Payload::Round,
    },
];

impl NeedsYouKind {
    /// The kind's row of [`KINDS`].
    pub fn spec(self) -> &'static KindSpec {
        KINDS
            .iter()
            .find(|spec| spec.kind == self)
            .expect("every kind has a row in KINDS")
    }

    pub fn as_str(self) -> &'static str {
        self.spec().name
    }

    pub fn rank(self) -> u8 {
        self.spec().rank
    }

    pub fn label(self) -> &'static str {
        self.spec().label
    }
}
