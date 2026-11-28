-- A Batch forms from Stories whose Checks passed, one forming Batch per project at a time, and lands
-- as one Landing of its Stories (ADR 51). `opened_at` is when its first Story joined: the Batch closes
-- at N Stories, or T minutes after that. A closed Batch is handed to its route, which makes the
-- Landing; `landing_id` then names it.
CREATE TABLE batches (
    id TEXT PRIMARY KEY NOT NULL CHECK (length(id) = 26),
    project_id TEXT NOT NULL REFERENCES projects(id),
    state TEXT NOT NULL CHECK (state IN ('forming', 'landing', 'landed', 'failed')),
    opened_at TEXT NOT NULL,
    closed_at TEXT,
    landing_id TEXT REFERENCES landings(id),
    note TEXT
);
CREATE UNIQUE INDEX idx_batches_one_forming ON batches (project_id) WHERE state = 'forming';
CREATE INDEX idx_batches_state ON batches (state);

-- The Stories of a Batch in the order they joined, which is the order the Landing merges them.
CREATE TABLE batch_stories (
    batch_id TEXT NOT NULL REFERENCES batches(id),
    story_id TEXT NOT NULL REFERENCES stories(id),
    position INTEGER NOT NULL CHECK (position >= 0),
    PRIMARY KEY (batch_id, story_id),
    UNIQUE (batch_id, position)
);
