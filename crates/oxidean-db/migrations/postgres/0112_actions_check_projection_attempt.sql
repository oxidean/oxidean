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
-- The backfill above can leave a run-bound suite in_progress/queued while
-- every surviving check run is already terminal, and no further job event
-- will fire to roll it up. Recompute those suites from their runs using the
-- same rollup rules as `recompute_check_suite`; already-consistent suites
-- keep their result.
UPDATE check_suites AS suites
SET status = rolled.up_status,
    conclusion = rolled.up_conclusion,
    updated_at = now()
FROM (
  SELECT s.id,
         CASE
           WHEN agg.run_count = 0 THEN 'queued'
           WHEN agg.incomplete = 0 THEN 'completed'
           WHEN agg.running > 0 THEN 'in_progress'
           ELSE 'queued'
         END AS up_status,
         CASE
           WHEN agg.run_count > 0 AND agg.incomplete = 0 THEN
             CASE
               WHEN agg.failures > 0 THEN 'failure'
               WHEN agg.cancelled > 0 THEN 'cancelled'
               ELSE 'success'
             END
           ELSE NULL
         END AS up_conclusion
  FROM check_suites s
  LEFT JOIN (
    SELECT check_suite_id,
           COUNT(*) AS run_count,
           SUM(CASE WHEN status <> 'completed' THEN 1 ELSE 0 END) AS incomplete,
           SUM(CASE WHEN status IN ('in_progress', 'waiting', 'pending') THEN 1 ELSE 0 END) AS running,
           SUM(CASE WHEN status = 'completed'
                     AND conclusion IN ('failure', 'timed_out', 'startup_failure', 'action_required')
                    THEN 1 ELSE 0 END) AS failures,
           SUM(CASE WHEN status = 'completed'
                     AND conclusion IN ('cancelled', 'stale')
                    THEN 1 ELSE 0 END) AS cancelled
    FROM check_runs
    GROUP BY check_suite_id
  ) agg ON agg.check_suite_id = s.id
  WHERE s.run_id IS NOT NULL
) rolled
WHERE suites.id = rolled.id
  AND (suites.status, suites.conclusion) IS DISTINCT FROM (rolled.up_status, rolled.up_conclusion);
