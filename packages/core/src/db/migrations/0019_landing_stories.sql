-- A Landing has its own id and carries one or more Stories (ADR draft 3). Every Landing today
-- carries exactly one, and takes that Story's id as its own. `landings` is rebuilt because its
-- primary key changes; the migration runner turns `foreign_keys` off around every migration.
CREATE TABLE landings_new (
    id TEXT PRIMARY KEY NOT NULL CHECK (length(id) = 26),
    project_id TEXT NOT NULL REFERENCES projects(id),
    mode TEXT NOT NULL CHECK (mode IN ('pull_request', 'command')),
    forge TEXT CHECK (forge IS NULL OR forge IN ('github', 'gitlab')),
    branch TEXT NOT NULL,
    base_branch TEXT NOT NULL,
    head_sha TEXT NOT NULL,
    request_url TEXT,
    request_state TEXT NOT NULL CHECK (request_state IN ('unknown', 'open', 'merged', 'closed')),
    note TEXT,
    failing_checks_overridden TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(failing_checks_overridden) AND json_type(failing_checks_overridden) = 'array'),
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
INSERT INTO landings_new (id, project_id, mode, forge, branch, base_branch, head_sha, request_url, request_state, note, failing_checks_overridden, created_at, updated_at)
SELECT story_id, project_id, mode, forge, branch, base_branch, head_sha, request_url, request_state, note, failing_checks_overridden, created_at, updated_at FROM landings;
DROP TABLE landings;
ALTER TABLE landings_new RENAME TO landings;

-- The Stories of a Landing, in landing order. A Story is in one Landing at a time.
CREATE TABLE landing_stories (
    landing_id TEXT NOT NULL REFERENCES landings(id),
    story_id TEXT NOT NULL UNIQUE REFERENCES stories(id),
    position INTEGER NOT NULL CHECK (position >= 0),
    PRIMARY KEY (landing_id, story_id),
    UNIQUE (landing_id, position)
);
INSERT INTO landing_stories (landing_id, story_id, position) SELECT id, id, 0 FROM landings;
