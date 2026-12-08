-- Track the Actions job attempt represented by its public check run. A newer
-- attempt resets the existing projection; delayed events from an older
-- attempt must not overwrite it.
ALTER TABLE check_runs
  ADD COLUMN actions_attempt INTEGER NOT NULL DEFAULT 1;

UPDATE check_runs
SET actions_attempt = (SELECT attempt FROM action_jobs WHERE action_jobs.id = check_runs.job_id),
    status = CASE
      WHEN (SELECT status FROM action_jobs WHERE action_jobs.id = check_runs.job_id)
        IN ('success', 'failure', 'cancelled', 'skipped', 'timed_out',
            'neutral', 'action_required', 'startup_failure', 'stale')
        THEN 'completed'
      ELSE (SELECT status FROM action_jobs WHERE action_jobs.id = check_runs.job_id)
    END,
    conclusion = CASE
      WHEN (SELECT status FROM action_jobs WHERE action_jobs.id = check_runs.job_id)
        IN ('success', 'failure', 'cancelled', 'skipped', 'timed_out',
            'neutral', 'action_required', 'startup_failure', 'stale')
        THEN (SELECT status FROM action_jobs WHERE action_jobs.id = check_runs.job_id)
      ELSE NULL
    END,
    started_at = (SELECT started_at FROM action_jobs WHERE action_jobs.id = check_runs.job_id),
    completed_at = (SELECT finished_at FROM action_jobs WHERE action_jobs.id = check_runs.job_id)
WHERE job_id IS NOT NULL
  AND EXISTS (SELECT 1 FROM action_jobs WHERE action_jobs.id = check_runs.job_id);

-- Older concurrent projections may have produced duplicate rows. Preserve
-- their annotations on the latest row, then enforce the one-row-per-job
-- invariant for all future writers.
UPDATE check_run_annotations
SET check_run_id = (
  SELECT keeper.id
  FROM check_runs duplicate
  JOIN check_runs keeper ON keeper.job_id = duplicate.job_id
  WHERE duplicate.id = check_run_annotations.check_run_id
  ORDER BY keeper.updated_at DESC, keeper.rowid DESC
  LIMIT 1
)
WHERE check_run_id IN (
  SELECT id
  FROM (
    SELECT id, ROW_NUMBER() OVER (
      PARTITION BY job_id ORDER BY updated_at DESC, rowid DESC
    ) AS projection_rank
    FROM check_runs
    WHERE job_id IS NOT NULL
  )
  WHERE projection_rank > 1
);

DELETE FROM check_runs
WHERE id IN (
  SELECT id
  FROM (
    SELECT id, ROW_NUMBER() OVER (
      PARTITION BY job_id ORDER BY updated_at DESC, rowid DESC
    ) AS projection_rank
    FROM check_runs
    WHERE job_id IS NOT NULL
  )
  WHERE projection_rank > 1
);

CREATE UNIQUE INDEX uq_check_runs_actions_job
  ON check_runs(job_id)
  WHERE job_id IS NOT NULL;

-- Run-bound suites are also a projection keyed by an Actions run. Repair
-- duplicates left by the same find-then-insert race before enforcing it.
UPDATE check_runs
SET check_suite_id = (
  SELECT keeper.id
  FROM check_suites duplicate
  JOIN check_suites keeper ON keeper.run_id = duplicate.run_id
  WHERE duplicate.id = check_runs.check_suite_id
  ORDER BY keeper.updated_at DESC, keeper.rowid DESC
  LIMIT 1
)
WHERE check_suite_id IN (
  SELECT id
  FROM (
    SELECT id, ROW_NUMBER() OVER (
      PARTITION BY run_id ORDER BY updated_at DESC, rowid DESC
    ) AS projection_rank
    FROM check_suites
    WHERE run_id IS NOT NULL
  )
  WHERE projection_rank > 1
);

DELETE FROM check_suites
WHERE id IN (
  SELECT id
  FROM (
    SELECT id, ROW_NUMBER() OVER (
      PARTITION BY run_id ORDER BY updated_at DESC, rowid DESC
    ) AS projection_rank
    FROM check_suites
    WHERE run_id IS NOT NULL
  )
  WHERE projection_rank > 1
);

CREATE UNIQUE INDEX uq_check_suites_actions_run
  ON check_suites(run_id)
  WHERE run_id IS NOT NULL;