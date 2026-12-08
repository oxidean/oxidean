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
  `evaluate_merge_gate` is the single green test. The merge path first claims
  the open pull in the database, then performs its final settings and gate
  checks while holding that claim. The successful final gate evaluation is
  the merge decision's linearization point: a concurrent review/check update
  that overlaps that evaluation may be ordered after the merge decision.
  Pull-row changes that can invalidate the claim (close, head/base/draft
  edits, arm, or disarm) are rejected until publication completes or fails.
  A repeated merge whose non-empty changes are already on the base returns
  the current base tip instead of creating another commit. An empty
  merge-commit request still creates a merge commit so the pull head remains
  reachable. The claimed finalizer requires the claim token, open state, and
  exact head; it cannot overwrite a close that won before claim acquisition.
  Unclaimed legacy finalization is also restricted to open pulls. Losing
  attempts skip attribution and fan-out.
- Merge-queue landers acquire every member claim in one database transaction
  while locking the still-checking group. The group's UUID is the stable claim
  token shared by every member pull across retries; it fits MySQL's 36-character
  claim column and lets recovery identify the same immutable group. A confirmed
  publication never overrides a different pull claim. Git publication remains
  a compare-and-swap. If the base already contains the group's head, a retry
  resumes the transaction that marks every pull and entry merged and changes
  the group to `merged`. Failed finalization leaves claims and queue rows intact.
  A later base-push event retries finalization when the group head is already in
  the base. Group destruction is conditional on `checking` and refuses to run
  while member claims exist.

## Stale queue-claim recovery

There is no TTL takeover. An operator must stop every Oxidean API instance
and wait for all of them to exit *before* the ref and claim reads below — a
live lander could otherwise publish the group head and fail finalization
between those reads and the claim update, and the procedure would then clear
claims for a group that already landed. Only then inspect the `checking`
group, its queued entries, and the base ref. Use these queries to get the
expected base/head SHAs and confirm each member still has its group's
claim:

```sql
SELECT id, repo_id, base_ref, base_sha, head_sha
FROM merge_groups WHERE id = '<GROUP_ID>' AND state = 'checking';

SELECT e.id, e.pull_id, e.state, p.state, p.head_sha, p.base_ref, p.merge_claim_id
FROM merge_queue_entries e JOIN pull_requests p ON p.id = e.pull_id
WHERE e.group_id = '<GROUP_ID>';
```

Read the Git base tip and compare it with the returned `base_sha` and
`head_sha`:

```sh
git --git-dir='<BARE_REPO_PATH>' rev-parse 'refs/heads/<BASE_REF>'
```

Determine publication from Git before considering check evidence. Treat the
group as published when the live base tip equals `head_sha` or `head_sha` is
an ancestor of that tip. Check ancestry with
`git --git-dir='<BARE_REPO_PATH>' merge-base --is-ancestor '<GROUP_HEAD_SHA>' '<BASE_TIP>'`.
If Git cannot determine ancestry, stop and retain the claims.

A published group must not have its claims cleared, and the recovery check is
not publication evidence: a completed-success suite event or a later
base-push event re-enters landing and recovers finalization.

For an unpublished group, independently verify the exact group head before
clearing claims or submitting the recovery check. With every API instance
stopped, read the check suites straight from the database — the RPC listing
is unavailable while the API is down and is capped, so it cannot prove
completeness. Using the `repo_id` returned by the group query above:

```sql
SELECT id, app, run_id, status, conclusion, created_at, updated_at
FROM check_suites
WHERE repository_id = '<REPO_ID>' AND head_sha = '<GROUP_HEAD_SHA>'
ORDER BY seq;
```

This returns every suite on the exact group head with no RPC limit. The
unpublished-group result must contain at least one suite for
`<GROUP_HEAD_SHA>`, and every suite must be `completed` with conclusion
`success` (or `skipped`, matching the queue gate); an empty result is not
verification. If any suite failed or remains in progress, repair or rerun
those checks first.

Existing suites alone are not sufficient: a merge-group workflow dispatch
can fail after another workflow was enqueued, leaving an expected check
with no suite row at all. Before replaying, confirm the suite set covers
every check the group head was expected to run — compare against the
workflows and checks enqueued for `<GROUP_HEAD_SHA>` (the `action_runs` /
`check_runs` rows for that head and the base branch's required contexts).
A successful suite from one workflow does not prove a missing workflow
ran; if any expected check has no completed-success suite on the group
head, repair or rerun it first. Then confirm all group members show the
same `merge_claim_id` in the query above, and use that exact value below.
If the member claims differ, stop and investigate instead of clearing
them.

For any SQL dialect, the operation is:

```sql
UPDATE pull_requests
SET merge_claim_id = NULL
WHERE id IN (
  SELECT pull_id FROM merge_queue_entries WHERE group_id = '<GROUP_ID>'
)
AND merge_claim_id = '<CLAIM_ID>';
```

Do not clear claims for other groups or run this while any API instance is
active. Restart the API, then submit a completed-success `check.runs.create`
RPC as a repository writer to replay group resolution. Use the group's exact
`head_sha`:

```json
{"procedure":"check.runs.create","input":{"owner":"<OWNER>","name":"<REPO>","check_name":"merge-queue-recovery","head_sha":"<GROUP_HEAD_SHA>","status":"completed","conclusion":"success"}}
```

Send that JSON to `/api/rpc` with the normal `Oxidean-RPC-Version: 1` header
and an authenticated session. If the base is still the group's `base_sha`,
the landing retries its Git CAS. If the group's `head_sha` is the live base tip
or an ancestor of it, the retry only finalizes the database rows. If the base
has moved elsewhere and does not contain the group's `head_sha`, the stale
group is destroyed and the queued entries are re-formed against the new tip.

The same replay is also the explicit recovery for a published group whose
Git publication succeeded but whose database finalization failed after the
last suite event: once Git confirms the group's `head_sha` is on the base,
submit the completed-success `check.runs.create` above for
`<GROUP_HEAD_SHA>`. Landing re-enters, recognizes the already-published
head, and only finalizes the database rows — it does not re-publish, and it
never uses the claim-clearing SQL, so member claims are released only by
the normal finalization path. Do not run that SQL for a published group,
and do not submit the replay when the unpublished-group verification above
is missing, failed, or inconclusive.
