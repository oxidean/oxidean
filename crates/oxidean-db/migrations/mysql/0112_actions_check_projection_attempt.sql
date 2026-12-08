-- Track the Actions job attempt represented by its public check run. A newer
-- attempt resets the existing projection; delayed events from an older
-- attempt must not overwrite it.
ALTER TABLE check_runs
  ADD COLUMN actions_attempt BIGINT NOT NULL DEFAULT 1;

UPDATE check_runs runs
JOIN action_jobs jobs ON jobs.id = runs.job_id
SET runs.actions_attempt = jobs.attempt,
    runs.status = CASE
      WHEN jobs.status IN ('success', 'failure', 'cancelled', 'skipped', 'timed_out',
                           'neutral', 'action_required', 'startup_failure', 'stale')
        THEN 'completed'
      ELSE jobs.status
    END,
    runs.conclusion = CASE
      WHEN jobs.status IN ('success', 'failure', 'cancelled', 'skipped', 'timed_out',
                           'neutral', 'action_required', 'startup_failure', 'stale')
        THEN jobs.status
      ELSE NULL
    END,
    runs.started_at = jobs.started_at,
    runs.completed_at = jobs.finished_at;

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
-- The backfill above can leave a run-bound suite in_progress/queued while
-- every surviving check run is already terminal, and no further job event
-- will fire to roll it up. Recompute those suites from their runs using the
-- same rollup rules as `recompute_check_suite`; already-consistent suites
-- keep their result.
UPDATE /*+ NO_MERGE(rolled) */ check_suites suites
JOIN (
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
) rolled ON rolled.id = suites.id
SET suites.status = rolled.up_status,
    suites.conclusion = rolled.up_conclusion,
    suites.updated_at = CURRENT_TIMESTAMP
WHERE NOT (suites.status <=> rolled.up_status
           AND suites.conclusion <=> rolled.up_conclusion);
