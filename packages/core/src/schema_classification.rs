//! FNC-02 / D-22: the closed-world classification of every table in the migrated schema.
//!
//! Migrations are SQL text, so a new table reaches the database without the compiler ever seeing
//! it. That is why this is a const list checked against `sqlite_master` by
//! `tests/table_classification.rs`, and not an enum a `match` could be exhaustive over. The list
//! holds data only: no connection, no query, no test logic.
//!
//! There is deliberately no catch-all class. A table whose only honest class is "not decided yet"
//! is an unclassified table, and the build must fail until someone decides.

/// What membership in a class means, and who may write the table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TableClass {
    /// Board substance. An agent never writes it directly: it reaches the board only through a
    /// Proposal the developer accepts, applied by the owning domain module's writer.
    Canonical,
    /// Agent-proposed rows that wait for the developer's decision. Agents may file here; nothing
    /// here is board substance until the developer accepts it.
    Staging,
    /// Rows the core writes as a consequence of running sessions and worktrees, plus the Task
    /// checklist a Story's agent keeps current itself (docs/mvp-spec.md §4.3).
    Runtime,
    /// Identity, projects, settings, the event log and its counters.
    Infrastructure,
    /// FTS5 virtual tables. They carry no independent substance; triggers on the canonical tables
    /// keep them in step. Their implicit shadow tables (`_data`, `_idx`, `_content`, `_docsize`,
    /// `_config`) are not listed: SQLite creates them and no migration can name them. The baseline
    /// has none; the class stays so a search index added later is classified, not improvised.
    SearchIndex,
}

/// Every table in the migrated schema, sorted by name, each with its reason.
pub const TABLE_CLASSES: &[(&str, TableClass)] = &[
    // Testable statements a Story must satisfy; acceptance is the developer's act.
    ("acceptance_criteria", TableClass::Canonical),
    // Identity of whoever acted: the local human, the system, each agent.
    ("actors", TableClass::Infrastructure),
    // Links from a Milestone, Epic or Story to an ADR kept in the managed repo.
    ("adr_links", TableClass::Canonical),
    // The Stories of a Batch, in the order they joined (ADR 51).
    ("batch_stories", TableClass::Runtime),
    // A Batch of Stories forming or landing as one Landing (ADR 51).
    ("batches", TableClass::Runtime),
    // The executable test attached to a criterion; only the developer edits it.
    ("checks", TableClass::Canonical),
    // The Epic: a capability inside one Milestone, with its spec and exit test.
    ("epics", TableClass::Canonical),
    // Per-stream counters that give events their order.
    ("event_sequence_counters", TableClass::Infrastructure),
    // The append-only event log.
    ("events", TableClass::Infrastructure),
    // The record, written when the developer accepts an Epic, that lets Autopilot take its Stories' acts (ADR 46).
    ("grants", TableClass::Canonical),
    // What a Landing Story waits for: its request, the forge's last answer and a note (ADR 0042).
    ("landings", TableClass::Runtime),
    // The Stories a Landing carries, in order (ADR 51).
    ("landing_stories", TableClass::Runtime),
    // The Milestone: an outcome with an exit test; the Roadmap is their rank order.
    ("milestones", TableClass::Canonical),
    // A tool-permission request a session raised and a human answers.
    ("permission_requests", TableClass::Runtime),
    // Standing "always allow <pattern>" rules, keyed by (project, tool, pattern).
    ("permission_rules", TableClass::Runtime),
    // The Conventions found or defaulted for a project, and the Developer's switch on each (#2119); a per-project standing
    // row like `permission_rules`, so it has the same class.
    ("project_conventions", TableClass::Runtime),
    // Registered repositories.
    ("projects", TableClass::Infrastructure),
    // Agent-suggested changes awaiting the developer's decision.
    ("proposals", TableClass::Staging),
    // The latest rate-limit reading of each limit type, per project; written by the core from the agent's `rate_limit_event` (ADR 48).
    ("rate_limit_facts", TableClass::Runtime),
    // A shaping question an agent asked, with its recommended answer, until the developer answers
    // it; the answer is the developer's alone (`round::answer_round_question` is human-only).
    ("round_questions", TableClass::Staging),
    // A batch of questions a shaping session posted into a Stage, held open until every one is
    // answered.
    ("rounds", TableClass::Staging),
    // What a session left for the next one, so a fresh session can reconstitute.
    ("session_summaries", TableClass::Runtime),
    // One row per agent session, a Story session or a shaping one; the core writes it as it starts,
    // ends and abandons sessions.
    ("sessions", TableClass::Runtime),
    // A note the developer sent to a running Story session, and whether the agent has it yet.
    ("session_notes", TableClass::Runtime),
    // The Run ledger: every verdict, append-only (ADR 47); written by the core.
    ("run_ledger", TableClass::Runtime),
    // One row per pass of the retro pass: the window of the ledger it read; written by the core.
    ("retro_passes", TableClass::Runtime),
    // A Story's review: opened by the core at hand-off with what the review is judged on, closed by
    // the developer's Merge or request for changes (`story_merge::merge_story` is human-only).
    ("reviews", TableClass::Runtime),
    // Labels the forge is known to hold, so the mirror creates each once; written by the mirror.
    ("mirror_labels", TableClass::Runtime),
    // Writes the Issue mirror owes the forge, applied one at a time; written by the core.
    ("mirror_outbox", TableClass::Runtime),
    // The comments the mirror owes or has made on a record's issue, one per wait on the developer; written by the core.
    ("mirror_milestones", TableClass::Runtime),
    ("mirror_notices", TableClass::Runtime),
    // Where the mirror's last read of the forge stopped (its ETag and cursor); written by the core.
    ("mirror_poll", TableClass::Runtime),
    // What the forge holds for each mirrored record, as the last write left it; written by the core.
    ("mirror_synced", TableClass::Runtime),
    // Each open issue onboarding adopted or skipped, with the reason; written by the core, so a second pass adopts nothing.
    ("issue_adoptions", TableClass::Runtime),
    // Each dry-run report the Developer accepted, with its digest; written by the core.
    ("onboarding_acceptances", TableClass::Runtime),
    // What the forge last said of each issue the mirror read (open or closed); a Story's issue blockers read it.
    ("mirror_issue_states", TableClass::Runtime),
    // Application settings.
    ("settings", TableClass::Infrastructure),
    // The two-way questions unattended Shaping answered with its recommendation, one row for each; the Epic Proposal lists them.
    ("shaping_assumptions", TableClass::Runtime),
    // The steps of shaping an Epic or a Milestone; opened by the core when shaping starts, closed
    // only by the developer. No agent writes one.
    ("stages", TableClass::Canonical),
    // What a Story waits on before a Start: another Story, an Epic or a mirrored issue; only the Developer's Shape acts write it.
    ("story_blockers", TableClass::Canonical),
    // The Story: the unit of agent work, inside one Epic.
    ("stories", TableClass::Canonical),
    // A Story's Risk lane and where it came from: Shaping's guess, then the landing check's reading of the real diff.
    ("story_lanes", TableClass::Runtime),
    // The head at which a project with no lane command had a Story's diff read, so the read happens once per hand-off.
    ("story_lane_reads", TableClass::Runtime),
    // The Story text at which the lane command could not classify its paths, so it is asked again only when the text changes.
    ("shaping_lane_asked", TableClass::Runtime),
    // A Story's checklist, written and kept current by its agent through the board tool.
    ("tasks", TableClass::Runtime),
    // The worktree a Story owns.
    ("worktrees", TableClass::Runtime),
];

/// The `Canonical` members of [`TABLE_CLASSES`], in declaration order.
pub fn canonical_tables() -> impl Iterator<Item = &'static str> {
    TABLE_CLASSES
        .iter()
        .filter(|(_, class)| *class == TableClass::Canonical)
        .map(|(name, _)| *name)
}
