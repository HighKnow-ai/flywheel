-- Autopilot (ADR 46). Accepting an Epic writes one grant that lets Autopilot take its Stories' acts;
-- Withdraw closes it. An Epic holds at most one live grant.
CREATE TABLE grants (
    id TEXT PRIMARY KEY NOT NULL CHECK (length(id) = 26),
    project_id TEXT NOT NULL REFERENCES projects(id),
    epic_id TEXT NOT NULL REFERENCES epics(id),
    granted_by TEXT NOT NULL REFERENCES actors(id),
    granted_at TEXT NOT NULL,
    withdrawn_by TEXT REFERENCES actors(id),
    withdrawn_at TEXT,
    CHECK ((withdrawn_by IS NULL) = (withdrawn_at IS NULL))
);
CREATE UNIQUE INDEX grants_one_live_per_epic ON grants(epic_id) WHERE withdrawn_at IS NULL;

-- Autopilot acts as its own actor, never as the Developer.
INSERT INTO actors (id, type, display_name, auth_ref, created_at) VALUES
    ('01M21VR17F2SKYJMVH3P3DFJBW', 'system', 'Autopilot', NULL, '2026-11-28T00:00:00.000Z');

-- A prepare-only Story is built to In review and never merged by Autopilot.
ALTER TABLE stories ADD COLUMN prepare_only INTEGER NOT NULL DEFAULT 0 CHECK (prepare_only IN (0, 1));
