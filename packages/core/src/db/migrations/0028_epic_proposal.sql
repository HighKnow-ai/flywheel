-- The Epic Proposal (#2116): an Epic in Shaping whose shaping is done and that waits for the
-- Developer's one decision. `proposed_at` is set while it waits; Accept and Send back clear it.
-- `proposal_note` is the Developer's note to Shaping from the last Send back.
ALTER TABLE epics ADD COLUMN proposed_at TEXT;
ALTER TABLE epics ADD COLUMN proposal_note TEXT;

-- What the Developer chose on a Story's exception card: `owner` keeps the Story with the Developer
-- (Autopilot builds it to review and never merges it), `shaping` keeps it in Shaping until Shaping
-- fixes it. Cleared when the Epic is accepted or sent back.
ALTER TABLE stories ADD COLUMN proposal_choice TEXT CHECK (proposal_choice IS NULL OR proposal_choice IN ('owner', 'shaping'));
