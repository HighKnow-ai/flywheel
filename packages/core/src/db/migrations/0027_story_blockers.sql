-- A Story's blockers and not-before date (issue #2115). A Start waits while a blocker holds: another
-- Story not yet Merged, an Epic not yet Done, or a mirrored issue still open. `not_before` is the
-- instant before which a Start waits. Only the Developer's Shape acts write them.
ALTER TABLE stories ADD COLUMN not_before TEXT;

CREATE TABLE story_blockers (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    story_id TEXT NOT NULL REFERENCES stories(id),
    kind TEXT NOT NULL CHECK (kind IN ('story', 'epic', 'issue')),
    blocker_story_id TEXT REFERENCES stories(id),
    blocker_epic_id TEXT REFERENCES epics(id),
    issue_number INTEGER CHECK (issue_number IS NULL OR issue_number > 0),
    added_by TEXT NOT NULL REFERENCES actors(id),
    added_at TEXT NOT NULL,
    CHECK (
        (kind = 'story' AND blocker_story_id IS NOT NULL AND blocker_epic_id IS NULL AND issue_number IS NULL)
        OR (kind = 'epic' AND blocker_epic_id IS NOT NULL AND blocker_story_id IS NULL AND issue_number IS NULL)
        OR (kind = 'issue' AND issue_number IS NOT NULL AND blocker_story_id IS NULL AND blocker_epic_id IS NULL)
    ),
    CHECK (blocker_story_id IS NULL OR blocker_story_id <> story_id)
);
CREATE UNIQUE INDEX story_blockers_one_per_target ON story_blockers (
    story_id, kind, COALESCE(blocker_story_id, blocker_epic_id, issue_number)
);

-- What the forge last said of each issue the mirror read, so a blocker on an issue is judged with no
-- network. An issue never read is not known closed.
CREATE TABLE mirror_issue_states (
    project_id TEXT NOT NULL REFERENCES projects(id),
    issue_number INTEGER NOT NULL,
    closed INTEGER NOT NULL CHECK (closed IN (0, 1)),
    read_at TEXT NOT NULL,
    PRIMARY KEY (project_id, issue_number)
);
