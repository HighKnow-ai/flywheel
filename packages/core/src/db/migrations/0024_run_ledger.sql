-- The Run ledger (ADR 47): one append-only table holds every verdict, and replaces `check_runs`.
-- A row says who judged which subject (a Story or a Landing) at which head commit, and what the
-- verdict was. `evidence_ref` points at evidence kept elsewhere (a review id, a pull request URL);
-- a Check row keeps its own evidence, the exit code and the output tail. `started_at` orders a
-- Check's runs against the Check's last edit (ADR 0012, ADR 0015); `recorded_at` is when the row
-- was written. A Check row has no foreign key to `checks`: deleting a Check never deletes a verdict.
CREATE TABLE run_ledger (
    id TEXT PRIMARY KEY NOT NULL CHECK (length(id) = 26),
    subject_type TEXT NOT NULL CHECK (subject_type IN ('story', 'landing')),
    subject_id TEXT NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('check', 'agent_review', 'merge_gate', 'correction', 'skip')),
    actor_id TEXT NOT NULL REFERENCES actors(id),
    head_sha TEXT,
    verdict TEXT NOT NULL CHECK (length(verdict) > 0),
    evidence_ref TEXT,
    started_at TEXT NOT NULL,
    recorded_at TEXT NOT NULL,
    check_id TEXT,
    exit_code INTEGER,
    output_tail TEXT,
    CHECK (kind <> 'check' OR (check_id IS NOT NULL AND head_sha IS NOT NULL
        AND subject_type = 'story' AND verdict IN ('passed', 'failed', 'timed_out'))),
    CHECK (kind = 'check' OR (check_id IS NULL AND exit_code IS NULL AND output_tail IS NULL))
);
CREATE INDEX idx_run_ledger_check_started ON run_ledger (check_id, started_at DESC) WHERE kind = 'check';
CREATE INDEX idx_run_ledger_subject_kind ON run_ledger (subject_type, subject_id, kind, recorded_at);

INSERT INTO run_ledger (id, subject_type, subject_id, kind, actor_id, head_sha, verdict, started_at, recorded_at,
                        check_id, exit_code, output_tail)
SELECT r.id, 'story', c.story_id, 'check', (SELECT id FROM actors WHERE type = 'system' ORDER BY created_at LIMIT 1),
       r.commit_sha, r.result, r.started_at, r.ended_at, r.check_id, r.exit_code, r.output_tail
FROM check_runs r
JOIN checks k ON k.id = r.check_id
JOIN acceptance_criteria c ON c.id = k.criterion_id;

CREATE TRIGGER run_ledger_no_update BEFORE UPDATE ON run_ledger
BEGIN
    SELECT RAISE(ABORT, 'the run ledger is append-only: a row is never updated');
END;
CREATE TRIGGER run_ledger_no_delete BEFORE DELETE ON run_ledger
BEGIN
    SELECT RAISE(ABORT, 'the run ledger is append-only: a row is never deleted');
END;

DROP TABLE check_runs;
