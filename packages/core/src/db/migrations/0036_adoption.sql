-- Adoption (#2119): onboarding reads a project's open issues once. One row per issue it decided on,
-- so a second pass adopts nothing and the Issue mirror's poll leaves a skipped issue alone.
-- `outcome`: `intake` (an Intake Proposal), `epic` (an Epic Proposal) or `skipped` (not adopted, with its `reason`).
CREATE TABLE issue_adoptions (
    project_id TEXT NOT NULL REFERENCES projects(id),
    issue_number INTEGER NOT NULL CHECK (issue_number > 0),
    outcome TEXT NOT NULL CHECK (outcome IN ('intake', 'epic', 'skipped')),
    reason TEXT,
    adopted_at TEXT NOT NULL,
    PRIMARY KEY (project_id, issue_number)
);
