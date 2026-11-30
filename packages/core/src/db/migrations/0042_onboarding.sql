-- Onboarding (#2119, decision 2092): one row for each dry-run report the Developer accepted.
-- `digest` identifies what the report showed, so Accept applies that and nothing else; `summary` is
-- the one line of what it applied.
CREATE TABLE onboarding_acceptances (
    id TEXT PRIMARY KEY NOT NULL CHECK (length(id) = 26),
    project_id TEXT NOT NULL REFERENCES projects(id),
    actor_id TEXT NOT NULL REFERENCES actors(id),
    accepted_at TEXT NOT NULL,
    digest TEXT NOT NULL,
    summary TEXT NOT NULL
);
CREATE INDEX idx_onboarding_acceptances_project ON onboarding_acceptances (project_id, accepted_at);
