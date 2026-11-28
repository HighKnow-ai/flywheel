-- The Issue mirror copies milestones (issue #2118). A record's issue is put in the forge milestone
-- that has the title of the record's Milestone, and the mirror keeps what the forge holds in
-- `mirror_synced`, as it does for the label.
--
-- 1. The milestone title the forge holds for a record. NULL means none.
ALTER TABLE mirror_synced ADD COLUMN milestone TEXT;

-- 2. Milestones known to exist on the forge, so a milestone is created once.
CREATE TABLE mirror_milestones (
    project_id TEXT NOT NULL REFERENCES projects(id),
    title TEXT NOT NULL,
    PRIMARY KEY (project_id, title)
);

-- 3. The outbox gets the write that sets a milestone. SQLite cannot change a CHECK, so the table is
--    made again and its rows are kept.
CREATE TABLE mirror_outbox_new (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    project_id TEXT NOT NULL REFERENCES projects(id),
    record_kind TEXT NOT NULL CHECK (record_kind IN ('epic', 'story')),
    record_id TEXT NOT NULL,
    op TEXT NOT NULL CHECK (op IN ('create', 'link_parent', 'edit', 'close', 'milestone')),
    attempts INTEGER NOT NULL DEFAULT 0,
    last_error TEXT,
    created_at TEXT NOT NULL,
    UNIQUE (record_id, op)
);
INSERT INTO mirror_outbox_new (id, project_id, record_kind, record_id, op, attempts, last_error, created_at)
    SELECT id, project_id, record_kind, record_id, op, attempts, last_error, created_at FROM mirror_outbox;
DROP TABLE mirror_outbox;
ALTER TABLE mirror_outbox_new RENAME TO mirror_outbox;
