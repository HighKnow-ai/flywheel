-- A Story's Risk lane (ADR 50, issue #2115): where the Story's change sits on the blast-radius scale.
-- Shaping guesses it from the paths the Story names; the landing check reclassifies it from the real
-- diff through the project's lane command. `head_sha` is the head the landing check read, so a new
-- hand-off reads it again.
CREATE TABLE story_lanes (
    story_id TEXT PRIMARY KEY NOT NULL REFERENCES stories(id),
    lane TEXT NOT NULL CHECK (lane IN ('contained', 'wide', 'one_way')),
    source TEXT NOT NULL CHECK (source IN ('shaping', 'landing')),
    rule TEXT,
    head_sha TEXT,
    classified_at TEXT NOT NULL
);

-- The command that classifies a change. It runs in the repository with `<base>...<head>` after its
-- own text, and prints one JSON line with `lane` (`contained`, `wide` or `one-way`) and `rule`.
-- NULL: the project has none, and a Story keeps the lane it has.
ALTER TABLE projects ADD COLUMN lane_command TEXT CHECK (lane_command IS NULL OR length(lane_command) > 0);

-- A wide Story lands in a Batch of its own. It is not the project's forming Batch, so the one
-- forming Batch per project is the one that is not solo.
ALTER TABLE batches ADD COLUMN solo INTEGER NOT NULL DEFAULT 0 CHECK (solo IN (0, 1));
DROP INDEX idx_batches_one_forming;
CREATE UNIQUE INDEX idx_batches_one_forming ON batches (project_id) WHERE state = 'forming' AND solo = 0;
