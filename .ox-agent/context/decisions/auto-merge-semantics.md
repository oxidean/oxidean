# ADR: auto-merge semantics — event-driven fire after gate transitions, disable-on-head-move

- **Status**: accepted (WI-0003 / COL-07)
- **Date**: 2026-11-22
- **Supersedes**: none — companion to `auto-merge-core-orchestrator.md`.

## Decision

Auto-merge is **event-driven**: each mutation that can flip the merge gate
re-evaluates armed pulls, and head movement **disarms** them.

- **Fire seams (re-evaluate + merge when `evaluate_merge_gate` passes)** —
  every writer that can satisfy a required context or approval:
  `check.runs.create/update` terminal transitions (api-check), the
  Actions job→check-run projection (`webhook/dispatch.rs`), Actions terminal
  job transitions after scheduler recomputation (runner finalization,
  review/approval/requeue RPCs, and deadline sweeps; statuses are published by
  `actions/statuses.rs::publish_from_job_update`), `repo.commitStatus.create`,
  `pull.reviews.submit`, and `pull.update` draft→ready.
- **Disarm seams** — head moves (`synchronize_pull_after_head_move` plus
  `pull.update`'s direct head refresh), base retarget, close (silent
  clear), explicit `pull.auto_merge.disable`.
- **No timers, no polling loops** — a failed evaluation leaves the PR
  armed; the next seam event retries.

## Rationale

- The work item chooses disable-on-any-head-move semantics: the arm is bound
  to the exact head tree the enabler accepted, including routine branch
  updates. This is stricter than GitHub's behavior for maintainer pushes.
- Actions-bound checks bypass `api-check` handlers entirely. Scheduler passes
  can also resolve dependent jobs to skipped or roll up reusable-workflow
  callers after the original job update, so re-evaluation runs after the
  scheduler reaches a fixpoint at runner, RPC, and deadline-sweep boundaries.
- Event-driven matches the merge queue's own resolution model
  (`after_suite_completed` et al.) — no new scheduler machinery.

## Consequences

- A required context satisfied mid-suite (sibling non-required runs
  still pending) fires immediately — check-run completion, not just
  suite completion, is the trigger granularity.
- Fire attempts are soft-fail. Each re-loads and re-verifies
  (`state=="open"`, still armed) before executing, and
  `evaluate_merge_gate` is the single green test. A repeated merge whose
  non-empty changes are already on the base returns the current base tip
  instead of creating another commit. An empty merge-commit request still
  creates a merge commit so the pull head remains reachable. `mark_pull_merged`
  is a conditional open-to-merged transition; losing attempts skip
  attribution and fan-out.
