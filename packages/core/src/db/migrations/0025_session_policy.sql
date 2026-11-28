-- The session policy (ADR 48). A session records whether anyone was at the keyboard. A request that
-- parks an unattended Story is stored on the Story, with the request as its reason. The rate-limit
-- facts of each `rate_limit_event` are kept per project and limit type; the Autopilot tick reads them.
ALTER TABLE sessions ADD COLUMN mode TEXT NOT NULL DEFAULT 'attended' CHECK (mode IN ('attended', 'unattended'));

ALTER TABLE stories ADD COLUMN parked_at TEXT;
ALTER TABLE stories ADD COLUMN parked_reason TEXT;

CREATE TABLE rate_limit_facts (
    project_id TEXT NOT NULL REFERENCES projects(id),
    limit_type TEXT NOT NULL,
    status TEXT NOT NULL,
    utilization REAL,
    resets_at TEXT,
    observed_at TEXT NOT NULL,
    PRIMARY KEY (project_id, limit_type)
);
