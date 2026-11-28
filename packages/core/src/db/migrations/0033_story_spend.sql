-- A Story's spend (ADR 47, issue #2117). `spend_line_usd` is what Shaping expects the Story to cost;
-- `spend_cap_usd` is the most it may cost. The Developer approves the cap when they accept the Epic
-- (`spend_cap_approved_at`), and a Story out of Shaping keeps the cap it was accepted with. NULL cap:
-- the Story has no cap of its own.
ALTER TABLE stories ADD COLUMN spend_line_usd REAL CHECK (spend_line_usd IS NULL OR spend_line_usd >= 0);
ALTER TABLE stories ADD COLUMN spend_cap_usd REAL CHECK (spend_cap_usd IS NULL OR spend_cap_usd > 0);
ALTER TABLE stories ADD COLUMN spend_cap_approved_at TEXT;

-- The Run ledger gains a `spend` kind: a row of money a Story spent. `source` says where the figure
-- came from (a session), `amount_usd` is the dollars and `basis` says how they were known: an
-- `estimate` (list-price arithmetic a session reports) or `measured` (an invoice-grade figure such
-- as hosted job minutes). A SQLite CHECK cannot change, so the table is rebuilt with the same rows.
CREATE TABLE run_ledger_next (
    id TEXT PRIMARY KEY NOT NULL CHECK (length(id) = 26),
    subject_type TEXT NOT NULL CHECK (subject_type IN ('story', 'landing')),
    subject_id TEXT NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('check', 'agent_review', 'merge_gate', 'correction', 'skip', 'spend')),
    actor_id TEXT NOT NULL REFERENCES actors(id),
    head_sha TEXT,
    verdict TEXT NOT NULL CHECK (length(verdict) > 0),
    evidence_ref TEXT,
    started_at TEXT NOT NULL,
    recorded_at TEXT NOT NULL,
    check_id TEXT,
    exit_code INTEGER,
    output_tail TEXT,
    spend_source TEXT,
    amount_usd REAL,
    basis TEXT,
    CHECK (kind <> 'check' OR (check_id IS NOT NULL AND head_sha IS NOT NULL
        AND subject_type = 'story' AND verdict IN ('passed', 'failed', 'timed_out'))),
    CHECK (kind = 'check' OR (check_id IS NULL AND exit_code IS NULL AND output_tail IS NULL)),
    CHECK (kind <> 'spend' OR (subject_type = 'story' AND spend_source IS NOT NULL AND amount_usd >= 0
        AND basis IN ('estimate', 'measured'))),
    CHECK (kind = 'spend' OR (spend_source IS NULL AND amount_usd IS NULL AND basis IS NULL))
);

INSERT INTO run_ledger_next (id, subject_type, subject_id, kind, actor_id, head_sha, verdict, evidence_ref,
                             started_at, recorded_at, check_id, exit_code, output_tail)
SELECT id, subject_type, subject_id, kind, actor_id, head_sha, verdict, evidence_ref,
       started_at, recorded_at, check_id, exit_code, output_tail
FROM run_ledger;

DROP TABLE run_ledger;
ALTER TABLE run_ledger_next RENAME TO run_ledger;

CREATE INDEX idx_run_ledger_check_started ON run_ledger (check_id, started_at DESC) WHERE kind = 'check';
CREATE INDEX idx_run_ledger_subject_kind ON run_ledger (subject_type, subject_id, kind, recorded_at);

CREATE TRIGGER run_ledger_no_update BEFORE UPDATE ON run_ledger
BEGIN
    SELECT RAISE(ABORT, 'the run ledger is append-only: a row is never updated');
END;
CREATE TRIGGER run_ledger_no_delete BEFORE DELETE ON run_ledger
BEGIN
    SELECT RAISE(ABORT, 'the run ledger is append-only: a row is never deleted');
END;
