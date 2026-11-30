-- The text of a Story at which the lane command could not classify its paths. Without this row the
-- Story is asked again every tick. It is not a lane: the Story keeps no guess.
CREATE TABLE shaping_lane_asked (
    story_id TEXT PRIMARY KEY NOT NULL REFERENCES stories(id),
    asked_text TEXT NOT NULL
);
