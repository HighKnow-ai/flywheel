-- The retro pass (ADR 47, decision 2103): one row for each pass of a project. A pass read the Run
-- ledger from `read_from` (the previous pass's `read_until`, empty for the first) up to `read_until`.
-- A weekly pass has no `trigger_ref`; an Escalation's pass names the run id of the Story's third
-- Correction, and the unique index lets that Escalation raise one pass only.
CREATE TABLE retro_passes (
    id TEXT PRIMARY KEY NOT NULL CHECK (length(id) = 26),
    project_id TEXT NOT NULL REFERENCES projects(id),
    trigger TEXT NOT NULL CHECK (trigger IN ('weekly', 'escalation')),
    trigger_ref TEXT,
    read_from TEXT NOT NULL,
    read_until TEXT NOT NULL,
    filed INTEGER NOT NULL CHECK (filed BETWEEN 0 AND 3),
    CHECK ((trigger = 'escalation') = (trigger_ref IS NOT NULL))
);
CREATE UNIQUE INDEX idx_retro_passes_escalation ON retro_passes (project_id, trigger_ref) WHERE trigger_ref IS NOT NULL;
CREATE INDEX idx_retro_passes_project_until ON retro_passes (project_id, read_until);
