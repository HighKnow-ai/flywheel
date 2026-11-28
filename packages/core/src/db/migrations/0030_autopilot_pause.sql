-- Pause (ADR 46): the Developer's switch on a project. Autopilot's tick starts nothing in a paused
-- project; running sessions finish.
ALTER TABLE projects ADD COLUMN autopilot_paused INTEGER NOT NULL DEFAULT 0 CHECK (autopilot_paused IN (0, 1));
