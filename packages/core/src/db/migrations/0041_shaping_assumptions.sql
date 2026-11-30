-- Unattended Shaping (ADR 55, issue #2117). The Developer hands an Epic's Stages 2 and 3 to Autopilot:
-- `shaping_handed_at` is set by that act and never read by the attended flow. A Round question the
-- session marks `one_way` is never answered by Autopilot; it waits for the Developer.
ALTER TABLE epics ADD COLUMN shaping_handed_at TEXT;
ALTER TABLE round_questions ADD COLUMN one_way INTEGER NOT NULL DEFAULT 0 CHECK (one_way IN (0, 1));

-- A two-way question Autopilot answered with its recommendation. The Epic Proposal lists each one;
-- the text of the question and its answer stay on the `round_questions` row.
CREATE TABLE shaping_assumptions (
    id TEXT PRIMARY KEY NOT NULL CHECK (length(id) = 26),
    project_id TEXT NOT NULL REFERENCES projects(id),
    epic_id TEXT NOT NULL REFERENCES epics(id),
    question_id TEXT NOT NULL UNIQUE REFERENCES round_questions(id),
    actor_id TEXT NOT NULL REFERENCES actors(id),
    recorded_at TEXT NOT NULL
);
CREATE INDEX shaping_assumptions_epic ON shaping_assumptions (epic_id, recorded_at);
