-- The head at which the landing check read a Story's diff in a project with no lane command. A read
-- that finds no one-way path stores no lane, so without this row the Story is read again every tick.
-- It is not a lane: the Story keeps the lane it has.
CREATE TABLE story_lane_reads (
    story_id TEXT PRIMARY KEY NOT NULL REFERENCES stories(id),
    head_sha TEXT NOT NULL
);
