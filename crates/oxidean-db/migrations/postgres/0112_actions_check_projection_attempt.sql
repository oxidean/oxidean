-- Track the Actions job attempt represented by its public check run. A newer
-- attempt resets the existing projection; delayed events from an older
-- attempt must not overwrite it.
ALTER TABLE check_runs
  ADD COLUMN actions_attempt BIGINT NOT NULL DEFAULT 1;

UPDATE check_runs AS runs
SET actions_attempt = jobs.attempt,
    status = CASE
      WHEN jobs.status IN ('success', 'failure', 'cancelled', 'skipped', 'timed_out',
                           'neutral', 'action_required', 'startup_failure', 'stale')
        THEN 'completed'
      ELSE jobs.status
    END,
    conclusion = CASE
      WHEN jobs.status IN ('success', 'failure', 'cancelled', 'skipped', 'timed_out',
                           'neutral', 'action_required', 'startup_failure', 'stale')
        THEN jobs.status
      ELSE NULL
    END,
    started_at = jobs.started_at,
    completed_at = jobs.finished_at
FROM action_jobs AS jobs
WHERE jobs.id = runs.job_id;

-- Older concurrent projections may have produced duplicate rows. Preserve
-- their annotations on the latest row, then enforce the one-row-per-job
-- invariant for all future writers.
WITH ranked AS (
  SELECT id, job_id,
         FIRST_VALUE(id) OVER (
           PARTITION BY job_id ORDER BY updated_at DESC, seq DESC
         ) AS keeper_id,
         ROW_NUMBER() OVER (
           PARTITION BY job_id ORDER BY updated_at DESC, seq DESC
         ) AS projection_rank
  FROM check_runs
  WHERE job_id IS NOT NULL
)
UPDATE check_run_annotations AS annotations
SET check_run_id = ranked.keeper_id
FROM ranked
WHERE annotations.check_run_id = ranked.id
  AND ranked.projection_rank > 1;

WITH ranked AS (
  SELECT id,
         ROW_NUMBER() OVER (
           PARTITION BY job_id ORDER BY updated_at DESC, seq DESC
         ) AS projection_rank
  FROM check_runs
  WHERE job_id IS NOT NULL
)
DELETE FROM check_runs AS runs
USING ranked
WHERE runs.id = ranked.id
  AND ranked.projection_rank > 1;

CREATE UNIQUE INDEX uq_check_runs_actions_job
  ON check_runs(job_id)
  WHERE job_id IS NOT NULL;

-- Run-bound suites are also a projection keyed by an Actions run. Repair
-- duplicates left by the same find-then-insert race before enforcing it.
WITH ranked AS (
  SELECT id, run_id,
         FIRST_VALUE(id) OVER (
           PARTITION BY run_id ORDER BY updated_at DESC, seq DESC
         ) AS keeper_id,
         ROW_NUMBER() OVER (
           PARTITION BY run_id ORDER BY updated_at DESC, seq DESC
         ) AS projection_rank
  FROM check_suites
  WHERE run_id IS NOT NULL
)
UPDATE check_runs AS runs
SET check_suite_id = ranked.keeper_id
FROM ranked
WHERE runs.check_suite_id = ranked.id
  AND ranked.projection_rank > 1;

WITH ranked AS (
  SELECT id,
         ROW_NUMBER() OVER (
           PARTITION BY run_id ORDER BY updated_at DESC, seq DESC
         ) AS projection_rank
  FROM check_suites
  WHERE run_id IS NOT NULL
)
DELETE FROM check_suites AS suites
USING ranked
WHERE suites.id = ranked.id
  AND ranked.projection_rank > 1;

CREATE UNIQUE INDEX uq_check_suites_actions_run
  ON check_suites(run_id)
  WHERE run_id IS NOT NULL;