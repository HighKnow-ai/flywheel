-- The Issue mirror comments on a mirrored record's issue once when the record starts waiting on the
-- developer (issue #2118). A row is one such wait: sent when `sent_at` is set, and deleted when the
-- wait ends, so the next wait comments again and the same wait never does twice.
--
-- 1. The developer's forge login, mentioned in the comment. NULL means no mention.
ALTER TABLE projects ADD COLUMN mirror_forge_login TEXT CHECK (mirror_forge_login IS NULL OR length(mirror_forge_login) > 0);

-- 2. The comments owed and sent. A row names the wait, not the text: the text is read from the board
--    when the comment is made.
CREATE TABLE mirror_notices (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    project_id TEXT NOT NULL REFERENCES projects(id),
    record_kind TEXT NOT NULL CHECK (record_kind IN ('epic', 'story')),
    record_id TEXT NOT NULL,
    kind TEXT NOT NULL CHECK (length(kind) > 0),
    attempts INTEGER NOT NULL DEFAULT 0,
    last_error TEXT,
    created_at TEXT NOT NULL,
    sent_at TEXT,
    UNIQUE (record_id, kind)
);
