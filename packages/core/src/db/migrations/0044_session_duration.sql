-- A session's duration (decision #2108): the result line's own `num_turns` and `duration_ms`. NULL
-- when the backend reported none.
ALTER TABLE sessions ADD COLUMN num_turns INTEGER CHECK (num_turns IS NULL OR num_turns >= 0);
ALTER TABLE sessions ADD COLUMN duration_ms INTEGER CHECK (duration_ms IS NULL OR duration_ms >= 0);
