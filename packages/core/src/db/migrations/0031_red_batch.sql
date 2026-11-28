-- A red Merge gate changes a Batch (ADR 0050): a Batch whose Stories moved to a new Batch is
-- `replaced`, a Batch held after an infrastructure red is `held`, and a Batch whose request was closed
-- unmerged is `closed`. A `relanding` Batch is one the red path made: it lands at once, so it is
-- exempt from the one forming Batch of a project. `gate_reruns` counts the re-runs of the gate.
-- `batches` is rebuilt because its state CHECK changes; the migration runner turns `foreign_keys`
-- off around every migration.
CREATE TABLE batches_new (
    id TEXT PRIMARY KEY NOT NULL CHECK (length(id) = 26),
    project_id TEXT NOT NULL REFERENCES projects(id),
    state TEXT NOT NULL CHECK (state IN ('forming', 'relanding', 'landing', 'landed', 'failed', 'replaced', 'held', 'closed')),
    opened_at TEXT NOT NULL,
    closed_at TEXT,
    landing_id TEXT REFERENCES landings(id),
    note TEXT,
    gate_reruns INTEGER NOT NULL DEFAULT 0 CHECK (gate_reruns >= 0)
);
INSERT INTO batches_new (id, project_id, state, opened_at, closed_at, landing_id, note)
SELECT id, project_id, state, opened_at, closed_at, landing_id, note FROM batches;
DROP TABLE batches;
ALTER TABLE batches_new RENAME TO batches;
CREATE UNIQUE INDEX idx_batches_one_forming ON batches (project_id) WHERE state = 'forming';
CREATE INDEX idx_batches_state ON batches (state);
