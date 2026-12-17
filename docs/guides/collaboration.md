# Collaboration: teams, CODEOWNERS, merge queue & auto-merge, suggested changes

Repository collaboration depth — org teams, ownership rules, merge automation, and review suggestions. RPC contracts live in [API.md](../API.md); this guide covers the operator/user-facing behavior.

## Organization teams

Org admins create named **teams** under `/{org}/settings/teams` — groups of org members that carry their own per-repo access lists. A team grant is `read`, `write`, or `admin` on an org-owned repo, attached either from the team's Repositories tab or the repo's Settings → Teams panel.

- Team membership is org members only. Team roles: `member` and `maintainer` — maintainers manage the team's members and profile without full org Admin. Managing a repo grant additionally requires repo Admin on that repo, so a maintainer holding only Write access cannot change the grant.
- Effective repo access is highest-wins across org role, `member_base_permission`, collaborator grants, and every team grant a user holds. Org-2FA lockout suppresses team grants the same way it suppresses collaborator grants.
- Removing a member or deleting a team/downgrading a grant re-checks read access and prunes notifications for repos the user can no longer see.
- Teams are exposed via `org.teams.*` / `repo.teams.*` RPCs (and `client.org.teams` / `client.repo.teams` in `@oxidean/api-client`). There is no REST `/api/v1` mirror yet.

## CODEOWNERS

Repositories can declare owners in `.github/CODEOWNERS` on the **base branch** — GitHub-style patterns (`*`, `**`, `?`, character classes, leading `/`) with `@username` or `@org/team` owners.

- `pull.get` reports per-path `codeowners_status`: which declared owners cover each changed path and whether they have approved.
- Owners get pulled into review requests automatically; the PR author is never requested as their own reviewer.
- Branch protection `require_code_owner_reviews` makes each CODEOWNERS-matched path require approval from a current owner other than the author. Evaluation is bounded (file size, line/pattern counts, changed-path and work-unit caps) — exceeding a limit shows in status and blocks merge only when the setting is on.
- Team owners resolve through org teams, so CODEOWNERS can reference `@org/team-slug` once teams exist. A team is an eligible owner only with a Write or Admin grant on the repo and at least one write-capable member — a team holding only a read grant does not satisfy owner review, and with required owner reviews enabled an ineligible owner can block merge.

## Merge queue

Repos can require the **merge queue** via branch protection ("must go through the merge queue"). Enabling it routes protected-base PRs through `merge_queue.*`: entries group into merge groups, are tested together, and land in order — the same model as GitHub's merge queue. The merge panel reflects queue state; direct `pull.merge` on a queue-required base is rejected in favor of enqueueing.

## Auto-merge

When a repo's merge settings allow it (**Allow auto-merge**, `repo.mergeSettings.update` → `allow_auto_merge`), any Write+ user can arm a PR with a merge method (`merge`, `squash`, or `rebase`) plus optional commit title/message — via the merge panel or `pull.auto_merge.enable`.

- The PR merges automatically the moment the merge gate passes: required checks green, required reviews in, branches up to date.
- Arming is rejected when the base's branch protection requires the merge queue — queue-required PRs merge through the queue instead.
- Auto-merge disarms on push to the head, retargeting the base, closing the PR, or explicit `pull.auto_merge.disable`. Draft PRs can arm — the merge fires once the PR is marked ready and the gate passes.
- `pull.get` exposes the armed state (`auto_merge.method`, `set_by`) so the UI can show "auto-merge enabled" and who armed it.

## Suggested changes

Reviewers can propose edits directly in PR review comments using ````suggestion` fenced blocks on RIGHT-side diff lines:

```suggestion
let x = corrected_value;
```

- Anyone with Write on the head branch — including fork heads — or Write on the base repo (the "maintainer can edit" case) applies a suggestion, which splices the fenced content over the anchored lines at the head tip and commits to the head branch with a `Co-authored-by` trailer for each suggestion author other than the applier.
- Multiple suggestions batch-apply via `pull.suggestions.apply_batch`, which accepts one shared commit `message` for the whole batch (default: "Apply suggestions from code review") and applies only the **first** `suggestion` fence of each comment — extra fences in the same comment are skipped without error. After a successful batch the head has moved, so `pull.suggestions.apply` rejects those remaining fences as anchored to a different head commit; edit the leftover changes manually or leave a new suggestion anchored to the current head.
- Suggestions render as diffs in the changes tab; stale, out-of-range, overlapping, or no-op suggestions are rejected with typed errors (`pull.suggestion_*`).
- Applying respects branch protection and runs the normal receive-pack fan-out (synchronize events, webhooks, Actions, mirrors).

## Notification email

In-app notifications are always on; outbound email is opt-in — see [Administration → Notification email](administration.md#notification-email) for the `OXIDEAN_NOTIFY_EMAIL_ENABLED` flag and provider setup (Resend / SMTP / log).
