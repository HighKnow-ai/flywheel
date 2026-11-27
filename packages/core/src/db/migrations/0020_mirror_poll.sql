-- The Issue mirror reads what changed on the forge (issue #2118): one row per mirrored project holds
-- where the last read stopped, so the next read costs the forge nothing when nothing changed.
CREATE TABLE mirror_poll (
    project_id TEXT PRIMARY KEY NOT NULL REFERENCES projects(id),
    -- The ETag of the last answer; an unchanged list answers 304 to it.
    etag TEXT,
    -- The `updated_at` of the newest issue read; the next read asks for issues changed since then.
    since TEXT,
    polled_at TEXT NOT NULL
);
