-- Issues opened on the forge by someone else become Intake Proposals (issue #2118). The issues whose
-- text may reach an agent as it stands come from the developer (`mirror_forge_login`) or from the
-- project's own automation: a comma-separated list of forge logins, NULL for none.
ALTER TABLE projects ADD COLUMN mirror_automation_logins TEXT CHECK (mirror_automation_logins IS NULL OR length(mirror_automation_logins) > 0);
