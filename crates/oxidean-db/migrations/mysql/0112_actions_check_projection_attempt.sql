-- Track the Actions job attempt represented by its public check run. A newer
-- attempt resets the existing projection; delayed events from an older
-- attempt must not overwrite it.
ALTER TABLE check_runs
  ADD COLUMN actions_attempt INT NOT NULL DEFAULT 1;

UPDATE check_runs
SET actions_attempt = COALESCE(
  (SELECT attempt FROM action_jobs WHERE action_jobs.id = check_runs.job_id),
  1
)
WHERE job_id IS NOT NULL;

-- Older concurrent projections may have produced duplicate rows. Preserve
-- their annotations on the latest row, then enforce the one-row-per-job
-- invariant for all future writers.
UPDATE check_run_annotations annotations
JOIN check_runs duplicate ON duplicate.id = annotations.check_run_id
JOIN check_runs keeper ON keeper.job_id = duplicate.job_id
  AND keeper.seq = (
    SELECT latest.seq FROM check_runs latest
    WHERE latest.job_id = duplicate.job_id
    ORDER BY latest.updated_at DESC, latest.seq DESC
    LIMIT 1
  )
SET annotations.check_run_id = keeper.id
WHERE duplicate.job_id IS NOT NULL
  AND duplicate.seq <> keeper.seq;

DELETE duplicate
FROM check_runs duplicate
JOIN check_runs keeper
  ON keeper.job_id = duplicate.job_id
  AND (
    keeper.updated_at > duplicate.updated_at
    OR (keeper.updated_at = duplicate.updated_at AND keeper.seq > duplicate.seq)
  );

CREATE UNIQUE INDEX uq_check_runs_actions_job
  ON check_runs(job_id);

-- Run-bound suites are also a projection keyed by an Actions run. Repair
-- duplicates left by the same find-then-insert race before enforcing it.
UPDATE check_runs runs
JOIN check_suites duplicate ON duplicate.id = runs.check_suite_id
JOIN check_suites keeper ON keeper.run_id = duplicate.run_id
  AND keeper.seq = (
    SELECT latest.seq FROM check_suites latest
    WHERE latest.run_id = duplicate.run_id
    ORDER BY latest.updated_at DESC, latest.seq DESC
    LIMIT 1
  )
SET runs.check_suite_id = keeper.id
WHERE duplicate.run_id IS NOT NULL
  AND duplicate.seq <> keeper.seq;

DELETE duplicate
FROM check_suites duplicate
JOIN check_suites keeper
  ON keeper.run_id = duplicate.run_id
  AND (
    keeper.updated_at > duplicate.updated_at
    OR (keeper.updated_at = duplicate.updated_at AND keeper.seq > duplicate.seq)
  );

CREATE UNIQUE INDEX uq_check_suites_actions_run
  ON check_suites(run_id);