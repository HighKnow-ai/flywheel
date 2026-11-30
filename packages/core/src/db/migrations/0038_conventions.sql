-- The Conventions a project holds its work to (issue #2119, decision #2104). A row exists once onboarding
-- found or defaulted the Convention; `enabled` is the Developer's switch. A re-run of discovery never
-- overwrites a row, so a Convention the Developer turned off stays off.
CREATE TABLE project_conventions (
    project_id TEXT NOT NULL REFERENCES projects(id),
    convention TEXT NOT NULL CHECK (convention IN ('criterion_check', 'issue_artefact', 'decision_test')),
    enabled INTEGER NOT NULL CHECK (enabled IN (0, 1)),
    PRIMARY KEY (project_id, convention)
) WITHOUT ROWID;
