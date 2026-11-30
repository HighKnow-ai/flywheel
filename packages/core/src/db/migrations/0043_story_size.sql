-- A Story's size estimate (decision #2108, issue #2117): Shaping gives `S`, `M` or `L` with `propose_story`,
-- and the Shape check refuses an `L` Story until it is split. NULL when Shaping gave none.
ALTER TABLE stories ADD COLUMN size TEXT CHECK (size IN ('S', 'M', 'L'));
