//! Pull-request domain shared layer — ACL, refs, merge-gate evaluation,
//! synchronize/event fan-out, and the `pull.create` shared entry
//! (`repo::files` create-PR flow + webhook/merge_queue callers). The
//! `pull.*` RPC handlers live in `oxidean-api-pulls` (issue #162).

pub mod acl;
pub mod closing_refs;
pub mod codeowners;
pub mod codeowners_rules;
pub mod merge_exec;
pub mod merge_ops;
pub mod refs;
mod review_order;
pub use review_order::latest_unambiguous_reviews_by_author;

use std::collections::BTreeSet;
use std::future::Future;
use std::path::Path;
use std::time::Duration;

use oxidean_core::{
    AppError, CreatePullRequest, IssueAssigneePublic, LabelPublic, MergeMethod,
    PullCodeownersStatus, PullPublic, PullState,
};
use oxidean_db::{Database, PullRow};
use oxidean_git::{CliGitBackend, GitBackend};
use uuid::Uuid;

use crate::auth::gate::require_verified;
use crate::git::bare_repo_path;
use crate::notify;
use crate::protection;
use crate::rpc::RpcCtx;
use crate::webhook::dispatch;
use crate::webhook::payloads;

const TITLE_MAX_CHARS: usize = 1_024;
const BODY_MAX_CHARS: usize = 65_536;
pub const PULL_MERGE_IN_PROGRESS: &str = oxidean_db::PULL_MERGE_IN_PROGRESS;

pub fn db_err(e: String) -> AppError {
    if e == "database not configured" {
        AppError::new(
            "db.not_configured",
            "no database configured for this instance",
        )
    } else if e == PULL_MERGE_IN_PROGRESS {
        AppError::new(
            "pull.merge_in_progress",
            "merge publication is in progress; retry",
        )
    } else {
        tracing::error!("pull db error: {e}");
        AppError::new("pull.internal", "pull operation failed")
    }
}

/// Retry gate writes after an in-flight merge publication releases its claim.
pub async fn retry_merge_gate_write<T, F, Fut>(mut write: F) -> Result<T, String>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<T, String>>,
{
    let deadline = tokio::time::Instant::now() + Duration::from_secs(300);
    loop {
        match write().await {
            Err(error)
                if error == PULL_MERGE_IN_PROGRESS && tokio::time::Instant::now() < deadline =>
            {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            result => return result,
        }
    }
}

#[allow(clippy::too_many_arguments)]
/// Soft-fail PR → Actions enqueue (CR-02 / D-ACT-05). Never fails the PR mutation.
pub async fn notify_actions_for_pull(
    db: &Database,
    git: &dyn GitBackend,
    repos_dir: &Path,
    pull: &PullRow,
    base_owner: &str,
    base_name: &str,
    head_owner: &str,
    head_name: &str,
    actor_id: Option<&str>,
    job_token_actor: bool,
    action: crate::actions::PullRequestAction,
    // `pull_request.merged` on `closed` events.
    merged: bool,
) {
    let Ok(bare) = bare_repo_path(repos_dir, head_owner, head_name) else {
        return;
    };
    let Ok(base_bare) = bare_repo_path(repos_dir, base_owner, base_name) else {
        return;
    };
    let base_default_branch = db
        .find_repository_by_id(&pull.repo_id)
        .await
        .ok()
        .flatten()
        .map(|r| r.default_branch)
        .unwrap_or_else(|| "main".into());
    let event = crate::actions::PullRequestEvent {
        action,
        repository_id: pull.repo_id.to_string(),
        bare_repo: bare,
        base_bare,
        head_sha: pull.head_sha.clone(),
        head_ref: pull.head_ref.clone(),
        base_ref: pull.base_ref.clone(),
        base_sha: pull.base_sha.clone(),
        pull_number: pull.number,
        pull_title: pull.title.clone(),
        pull_author_id: Some(pull.author_id.clone()),
        head_owner: head_owner.to_string(),
        head_name: head_name.to_string(),
        base_owner: base_owner.to_string(),
        base_name: base_name.to_string(),
        base_default_branch,
        actor_id: actor_id.map(str::to_string),
        head_repo_id: Some(pull.head_repo_id.clone()),
        merged,
        job_token_actor,
        actions_enabled_instance: crate::actions::env_actions_enabled(),
    };
    crate::actions::notify_pull_request_actions(db, git, &event).await;
}

/// Dismiss approvals recorded against a different head when the base
/// branch protection requires it. Shared by the push synchronize path and
/// `pull.update`'s head move so every head writer completes the same
/// stale-review bookkeeping. Each approval is compared against the pull's
/// *current* stored head — re-read per review so a delayed caller cannot
/// dismiss a newer head's approval.
pub async fn dismiss_stale_approvals(db: &Database, pull: &PullRow) -> Result<(), String> {
    let eff = protection::effective_for_branch(db, &pull.repo_id, &pull.base_ref)
        .await
        .map_err(|e| e.message)?;
    if !eff.dismiss_stale_reviews {
        return Ok(());
    }
    let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    if let Ok(reviews) = db.list_pull_reviews(&pull.id).await {
        for r in reviews {
            // An unreadable current head is "unknown", not the snapshot
            // `pull` was built from — dismissing on it could retire an
            // approval that already matches the live head.
            let Ok(Some(current)) = db.find_pull_by_id(&pull.id).await else {
                continue;
            };
            if r.state == "approved" && r.commit_sha.as_deref() != Some(current.head_sha.as_str()) {
                let _ = db
                    .dismiss_pull_review(&r.id, Some("New commits pushed to the head branch"), &now)
                    .await;
            }
        }
    }
    Ok(())
}

pub async fn emit_pull_event(
    ctx: &RpcCtx,
    accessible: &crate::repo::AccessibleRepo,
    row: &PullRow,
    action: &str,
    sender_login: &str,
    sender_id: &str,
    merged: bool,
) {
    emit_pull_event_db(
        &ctx.db,
        &accessible.owner_username,
        &accessible.row.name,
        &accessible.row.id,
        row,
        action,
        sender_login,
        sender_id,
        merged,
        &ctx.env_name,
        None,
    )
    .await;
}

#[allow(clippy::too_many_arguments)]
/// Emit a `pull_request` webhook from git push paths (no [`RpcCtx`]).
pub async fn emit_pull_event_db(
    db: &Database,
    base_owner: &str,
    base_name: &str,
    base_repo_id: &str,
    row: &PullRow,
    action: &str,
    sender_login: &str,
    sender_id: &str,
    merged: bool,
    env_name: &str,
    dequeue_reason: Option<&str>,
) {
    let (head_owner, head_name) = if row.head_repo_id == row.repo_id {
        (base_owner.to_string(), base_name.to_string())
    } else if let Ok(Some(head_repo)) = db.find_repository_by_id(&row.head_repo_id).await {
        let owner = match head_repo.owner_type.as_str() {
            "org" => db
                .find_organization_by_id(&head_repo.owner_id)
                .await
                .ok()
                .flatten()
                .map(|o| o.slug)
                .unwrap_or_default(),
            _ => db
                .find_user_by_id(&head_repo.owner_id)
                .await
                .ok()
                .flatten()
                .map(|u| u.username)
                .unwrap_or_default(),
        };
        (owner, head_repo.name)
    } else {
        (base_owner.to_string(), base_name.to_string())
    };
    let state = if merged { "closed" } else { row.state.as_str() };
    let mut payload = payloads::pull_request_payload(
        action,
        row.number,
        &row.title,
        &row.body,
        state,
        row.draft,
        merged,
        &row.base_ref,
        &row.head_ref,
        &row.head_sha,
        &head_owner,
        &head_name,
        base_owner,
        base_name,
        base_repo_id,
        sender_login,
        sender_id,
    );
    if let Some(reason) = dequeue_reason {
        payload["reason"] = serde_json::Value::String(reason.to_string());
    }
    dispatch::emit(db, base_repo_id, "pull_request", action, payload, env_name).await;
}

/// Pull the PR head commit into the base bare when the head lives in a
/// fork — `merge_commit`/`test_merge_commit` on the base object store need
/// the objects present. Same-repo heads are already local (no-op).
pub async fn ensure_head_objects_in_base(
    db: &Database,
    git: &dyn GitBackend,
    repos_dir: &Path,
    base_bare: &Path,
    pull: &PullRow,
) -> Result<(), AppError> {
    if pull.head_repo_id == pull.repo_id {
        return Ok(());
    }
    let head_repo = db
        .find_repository_by_id(&pull.head_repo_id)
        .await
        .map_err(db_err)?
        .ok_or_else(|| AppError::new("pull.internal", "head repo missing"))?;
    let head_owner = match head_repo.owner_type.as_str() {
        "org" => db
            .find_organization_by_id(&head_repo.owner_id)
            .await
            .map_err(db_err)?
            .map(|o| o.slug)
            .unwrap_or_default(),
        _ => db
            .find_user_by_id(&head_repo.owner_id)
            .await
            .map_err(db_err)?
            .map(|u| u.username)
            .unwrap_or_default(),
    };
    let head_path = bare_repo_path(repos_dir, &head_owner, &head_repo.name)?;
    git.fetch_ref_from(base_bare, &head_path, &pull.head_sha)
        .await
        .map_err(|e| AppError::new("pull.merge_failed", format!("fetch head failed: {e}")))?;
    Ok(())
}

/// Pick the oid a refname resolves to: exact `want` match first, then a
/// `/`-suffixed branch name, then a raw oid. Exact-first keeps `topic`
/// from being shadowed by `aaa/topic` when both exist.
fn pick_ref_oid<'a>(refs: &'a [oxidean_git::GitRef], want: &str, refname: &str) -> Option<&'a str> {
    refs.iter()
        .find(|r| r.name == want)
        .or_else(|| {
            refs.iter()
                .find(|r| r.name.ends_with(&format!("/{refname}")))
        })
        .or_else(|| refs.iter().find(|r| r.oid == refname))
        .map(|r| r.oid.as_str())
}

pub async fn resolve_ref_sha_at(
    git: &dyn GitBackend,
    repos_dir: &Path,
    owner: &str,
    repo_name: &str,
    refname: &str,
) -> Option<String> {
    let path = bare_repo_path(repos_dir, owner, repo_name).ok()?;
    let refs = git.list_refs(&path).await.ok()?;
    let want = if refname.starts_with("refs/") {
        refname.to_string()
    } else {
        format!("refs/heads/{refname}")
    };
    pick_ref_oid(&refs, &want, refname).map(str::to_string)
}

/// Literal `want` match only — unlike [`pick_ref_oid`] there is no
/// `/`-suffixed branch, tag, or raw-oid fallback.
fn pick_exact_ref_oid<'a>(refs: &'a [oxidean_git::GitRef], want: &str) -> Option<&'a str> {
    refs.iter().find(|r| r.name == want).map(|r| r.oid.as_str())
}

/// Exact branch-tip resolution for head synchronization: `refname` is a
/// short branch name and only the literal `refs/heads/<refname>` counts —
/// `refs/heads/` is prepended unconditionally, so a branch literally named
/// `refs/topic` resolves to `refs/heads/refs/topic` and one named
/// `refs/heads/topic` to `refs/heads/refs/heads/topic`. No `/`-suffixed
/// branch, tag, or raw-oid fallback. `None` means the branch is absent or
/// the ref listing failed; callers must treat that as "unknown" rather
/// than substituting a stale event sha.
pub async fn resolve_branch_sha_at(
    git: &dyn GitBackend,
    repos_dir: &Path,
    owner: &str,
    repo_name: &str,
    refname: &str,
) -> Option<String> {
    let path = bare_repo_path(repos_dir, owner, repo_name).ok()?;
    let refs = git.list_refs(&path).await.ok()?;
    let want = format!("refs/heads/{refname}");
    pick_exact_ref_oid(&refs, &want)
        .or_else(|| {
            // Rows written before qualified input was rejected at creation
            // can store a full `refs/…` value that was resolved literally
            // back then. Resolve it literally only when no
            // `refs/heads/`-nested branch claims the name first, so new
            // short-name semantics always win.
            refname
                .starts_with("refs/")
                .then(|| pick_exact_ref_oid(&refs, refname))
                .flatten()
        })
        .map(str::to_string)
}

#[allow(clippy::too_many_arguments)]
/// After a successful push: update open same-repo PR heads, dismiss stale approvals, emit synchronize.
pub async fn synchronize_after_push(
    db: &Database,
    repos_dir: &Path,
    repository_id: &str,
    owner: &str,
    repo_name: &str,
    pusher_login: &str,
    pusher_id: &str,
    updates: &[(String, String, String)],
    env_name: &str,
    // GITHUB_TOKEN parity — job-token pushes must not fire `pull_request`
    // runs off the synchronize.
    job_token_actor: bool,
) {
    let git = CliGitBackend::new();
    let mut branch_after: Vec<(String, String)> = updates
        .iter()
        .filter_map(|(_before, after, refname)| {
            let branch = protection::branch_from_ref(refname)?;
            if after.chars().all(|c| c == '0') {
                return None;
            }
            Some((branch.to_string(), after.clone()))
        })
        .collect();

    // SSH notify_push often has no pkt-line updates — refresh open same-repo heads from live refs.
    if branch_after.is_empty() {
        let (open, _) = match db
            .list_pulls_for_repo(repository_id, Some("open"), 0, 500)
            .await
        {
            Ok(v) => v,
            Err(e) => {
                tracing::warn!(error = %e, "synchronize_after_push: list open pulls failed");
                return;
            }
        };
        for pull in open.into_iter().filter(|p| p.head_repo_id == repository_id) {
            if let Some(sha) =
                resolve_branch_sha_at(&git, repos_dir, owner, repo_name, &pull.head_ref).await
            {
                if sha != pull.head_sha {
                    branch_after.push((pull.head_ref.clone(), sha));
                }
            }
        }
        // Dedupe by branch name (last wins).
        let mut seen = std::collections::BTreeMap::<String, String>::new();
        for (b, s) in branch_after.drain(..) {
            seen.insert(b, s);
        }
        branch_after = seen.into_iter().collect();
    }

    for (branch, after_sha) in branch_after {
        if let Err(e) = sync_open_pulls_for_branch(
            db,
            repos_dir,
            &git,
            repository_id,
            owner,
            repo_name,
            &branch,
            &after_sha,
            pusher_login,
            pusher_id,
            env_name,
            job_token_actor,
        )
        .await
        {
            tracing::warn!(
                error = %e,
                %branch,
                "synchronize_after_push: branch sync failed (soft-fail)"
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub async fn sync_open_pulls_for_branch(
    db: &Database,
    repos_dir: &Path,
    git: &dyn GitBackend,
    repository_id: &str,
    owner: &str,
    repo_name: &str,
    branch: &str,
    after_sha: &str,
    pusher_login: &str,
    pusher_id: &str,
    env_name: &str,
    job_token_actor: bool,
) -> Result<(), String> {
    sync_open_pulls_for_head_branch(
        db,
        repos_dir,
        git,
        repository_id,
        owner,
        repo_name,
        branch,
        after_sha,
        pusher_login,
        pusher_id,
        env_name,
        job_token_actor,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub async fn sync_open_pulls_for_head_branch(
    db: &Database,
    repos_dir: &Path,
    git: &dyn GitBackend,
    head_repo_id: &str,
    head_owner: &str,
    head_name: &str,
    branch: &str,
    after_sha: &str,
    pusher_login: &str,
    pusher_id: &str,
    env_name: &str,
    job_token_actor: bool,
) -> Result<(), String> {
    let matching = db
        .list_open_pulls_for_head_repo_ref(head_repo_id, branch)
        .await?;
    for pull in matching.into_iter().filter(|pull| pull.head_ref == branch) {
        let Some(base) = crate::merge_queue::repo_coords(db, &pull.repo_id).await else {
            continue;
        };
        synchronize_pull_after_head_move(
            db,
            repos_dir,
            git,
            &pull,
            base.owner(),
            base.name(),
            head_owner,
            head_name,
            after_sha,
            pusher_login,
            pusher_id,
            env_name,
            job_token_actor,
        )
        .await?;
    }
    Ok(())
}

/// Detached retry for a head-move synchronize whose gate write timed out
/// behind a live merge publication. Re-runs the full synchronize once the
/// claim clears; bounded by the stale-claim horizon so a dead claim cannot
/// retry forever. Uses a fresh `CliGitBackend` — production callers all run
/// on the CLI backend, and this path only fires after a real 300s timeout.
///
/// This worker is the sole retry owner: it reuses its original deadline and
/// the inner synchronize runs with `detached = true`, so a timed-out retry
/// never spawns a successor worker.
#[allow(clippy::too_many_arguments)]
pub fn schedule_head_move_synchronize_retry(
    db: Database,
    repos_dir: std::path::PathBuf,
    pull: PullRow,
    base_owner: String,
    base_name: String,
    head_owner: String,
    head_name: String,
    new_head_sha: String,
    actor_login: String,
    actor_id: String,
    env_name: String,
    job_token_actor: bool,
) {
    tokio::spawn(async move {
        // Stale merge claims are discarded after 15 minutes without
        // activity; give live publications a margin past that horizon.
        let deadline = tokio::time::Instant::now() + Duration::from_secs(20 * 60);
        loop {
            tokio::time::sleep(Duration::from_secs(30)).await;
            let Ok(Some(current)) = db.find_pull_by_id(&pull.id).await else {
                return;
            };
            if current.state != "open" {
                return;
            }
            let git = CliGitBackend::new();
            match synchronize_pull_after_head_move_inner(
                &db,
                &repos_dir,
                &git,
                &current,
                &base_owner,
                &base_name,
                &head_owner,
                &head_name,
                &new_head_sha,
                &actor_login,
                &actor_id,
                &env_name,
                job_token_actor,
                true,
            )
            .await
            {
                Ok(_) => return,
                Err(error)
                    if error == PULL_MERGE_IN_PROGRESS
                        && tokio::time::Instant::now() < deadline =>
                {
                    continue;
                }
                Err(error) => {
                    tracing::warn!(pull = %pull.id, error = %error, "head-move synchronize retry failed");
                    return;
                }
            }
        }
    });
}

#[allow(clippy::too_many_arguments)]
/// After a pull's head moved to `new_head_sha` — either via a same-repo push
/// (`sync_open_pulls_for_branch`) or via `pull.updateBranch` / `repo.syncFork`
/// on the head repo — run the synchronize bookkeeping: refresh stored base SHA,
/// mark line comments outdated, dismiss stale approvals per base-branch
/// protection, emit `pull_request:synchronize`, and soft-notify Actions.
///
/// `base_owner`/`base_name` identify the repo hosting the PR (`pull.repo_id`);
/// `head_owner`/`head_name` identify the bare holding the new head tip (same for
/// same-repo PRs, the fork for cross-repo PRs). Returns the refreshed row.
pub async fn synchronize_pull_after_head_move(
    db: &Database,
    repos_dir: &Path,
    git: &dyn GitBackend,
    pull: &PullRow,
    base_owner: &str,
    base_name: &str,
    head_owner: &str,
    head_name: &str,
    new_head_sha: &str,
    actor_login: &str,
    actor_id: &str,
    env_name: &str,
    // GITHUB_TOKEN parity — token-caused head moves never start runs.
    job_token_actor: bool,
) -> Result<PullRow, String> {
    synchronize_pull_after_head_move_inner(
        db,
        repos_dir,
        git,
        pull,
        base_owner,
        base_name,
        head_owner,
        head_name,
        new_head_sha,
        actor_login,
        actor_id,
        env_name,
        job_token_actor,
        false,
    )
    .await
}

/// `detached` marks the retry worker's own invocation: it is the sole retry
/// owner, so claim-blocked outcomes return `PULL_MERGE_IN_PROGRESS` for the
/// worker's loop to retry under its original deadline instead of scheduling
/// a successor worker.
#[allow(clippy::too_many_arguments)]
async fn synchronize_pull_after_head_move_inner(
    db: &Database,
    repos_dir: &Path,
    git: &dyn GitBackend,
    pull: &PullRow,
    base_owner: &str,
    base_name: &str,
    head_owner: &str,
    head_name: &str,
    new_head_sha: &str,
    actor_login: &str,
    actor_id: &str,
    env_name: &str,
    // GITHUB_TOKEN parity — token-caused head moves never start runs.
    job_token_actor: bool,
    detached: bool,
) -> Result<PullRow, String> {
    let mut pull = pull.clone();
    if pull.head_sha == new_head_sha {
        return Ok(pull);
    }
    let mut base_sha = pull.base_sha.clone();
    let base_refresh_deadline = tokio::time::Instant::now() + Duration::from_secs(300);
    loop {
        let observed_base_sha =
            resolve_branch_sha_at(git, repos_dir, base_owner, base_name, &pull.base_ref)
                .await
                .unwrap_or_else(|| base_sha.clone());
        if observed_base_sha == base_sha {
            break;
        }
        if db
            .update_pull_base_sha_if_ref(&pull.id, &pull.base_ref, &observed_base_sha)
            .await?
        {
            base_sha = observed_base_sha;
            break;
        }
        // A merge claim deliberately blocks base-refresh writes. Do not emit
        // synchronize Actions against the stale base; wait for the claim to
        // finish and re-read the ref before retrying.
        let Some(current) = db.find_pull_by_id(&pull.id).await? else {
            return Err("pull missing while refreshing base SHA".into());
        };
        if current.state != "open" {
            return Ok(current);
        }
        if current.base_ref != pull.base_ref {
            pull = current;
            base_sha = pull.base_sha.clone();
            continue;
        }
        if current.base_sha == observed_base_sha {
            base_sha = observed_base_sha;
            break;
        }
        if tokio::time::Instant::now() >= base_refresh_deadline {
            // Same recovery as the head-write timeout below: a merge claim
            // blocked the base refresh for the whole budget. Foreground
            // callers hand off to the detached retry worker; the worker
            // itself just reports the in-progress outcome so its own loop
            // retries under the original deadline.
            if !detached {
                schedule_head_move_synchronize_retry(
                    db.clone(),
                    repos_dir.to_path_buf(),
                    pull.clone(),
                    base_owner.to_string(),
                    base_name.to_string(),
                    head_owner.to_string(),
                    head_name.to_string(),
                    new_head_sha.to_string(),
                    actor_login.to_string(),
                    actor_id.to_string(),
                    env_name.to_string(),
                    job_token_actor,
                );
            }
            return Err(PULL_MERGE_IN_PROGRESS.to_string());
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    // Resolve the exact source branch for the head write. A missing or
    // unreadable ref is "unknown", not the event's sha — a delayed sync
    // must never write a stale push sha over a newer synchronized head.
    let gate_write = retry_merge_gate_write(|| async {
        let Some(resolved) =
            resolve_branch_sha_at(git, repos_dir, head_owner, head_name, &pull.head_ref).await
        else {
            let stored = db
                .find_pull_by_id(&pull.id)
                .await?
                .map(|current| current.head_sha)
                .unwrap_or_else(|| pull.head_sha.clone());
            return Ok((false, stored, false));
        };
        // This synchronize is tied to the head move that produced
        // `new_head_sha`: if the live tip already moved past it, a newer
        // push owns the head write and its effects — writing `resolved`
        // here would emit synchronize bookkeeping for a head this
        // callback did not produce.
        if resolved != new_head_sha {
            return Ok((false, resolved, false));
        }
        match db.update_pull_head_sha(&pull.id, &resolved).await? {
            oxidean_db::PullHeadUpdate::Committed { disarmed } => Ok((disarmed, resolved, true)),
            // The stored head already equals the live tip (a delayed
            // callback for an older push) — this callback did not
            // advance the head, so head-move effects must not run.
            oxidean_db::PullHeadUpdate::Unchanged => Ok((false, resolved, false)),
        }
    })
    .await;
    let (auto_merge_disarmed, latest_head_sha, head_committed) = match gate_write {
        Ok(written) => written,
        Err(error) if error == PULL_MERGE_IN_PROGRESS => {
            // A live merge publication can hold the claim far longer than
            // the gate-write budget (large repos, no overall publish
            // timeout). Failing here would leave `head_sha` stale until
            // the next push — a foreground caller schedules the detached
            // retry that re-runs the synchronize once the claim clears;
            // the retry worker itself is the sole owner and just reports
            // the outcome for its own loop to retry under its deadline.
            if !detached {
                schedule_head_move_synchronize_retry(
                    db.clone(),
                    repos_dir.to_path_buf(),
                    pull.clone(),
                    base_owner.to_string(),
                    base_name.to_string(),
                    head_owner.to_string(),
                    head_name.to_string(),
                    new_head_sha.to_string(),
                    actor_login.to_string(),
                    actor_id.to_string(),
                    env_name.to_string(),
                    job_token_actor,
                );
            }
            return Err(error);
        }
        Err(error) => return Err(error),
    };
    let current = db
        .find_pull_by_id(&pull.id)
        .await?
        .ok_or_else(|| "pull missing after head update".to_string())?;
    if current.state != "open" {
        return Ok(current);
    }
    if !head_committed {
        return Ok(current);
    }
    if auto_merge_disarmed {
        if let Some(scope) = crate::merge_queue::repo_coords(db, &pull.repo_id).await {
            match db.find_pull_by_id(&pull.id).await {
                Ok(Some(updated)) => {
                    crate::auto_merge::emit_disabled_for_pull(
                        db,
                        git,
                        repos_dir,
                        env_name,
                        job_token_actor,
                        &scope,
                        &updated,
                        actor_login,
                        actor_id,
                    )
                    .await;
                }
                Err(error) => {
                    tracing::warn!(error = %error, pull = %pull.id, "auto-merge disabled event lookup failed");
                }
                Ok(None) => {}
            }
        }
    }
    // API-06: keep refs/pull/{N}/head tracking the new head tip. The ref lives
    // in the PR's *base* repo — for fork heads `sync_head_ref` fetches the
    // object in first (the head tip may belong to a fork bare).
    let mut pull_for_ref = pull.clone();
    pull_for_ref.head_sha = latest_head_sha.clone();
    pull_for_ref.base_sha = base_sha.clone();
    refs::sync_head_ref(git, repos_dir, db, base_owner, base_name, &pull_for_ref).await;
    if let Ok(Some(repository)) = db.find_repository_by_id(&pull.repo_id).await {
        if let Err(error) = refresh_codeowners_review_requests(
            db,
            git,
            repos_dir,
            &repository,
            base_owner,
            &pull_for_ref,
            actor_id,
        )
        .await
        {
            tracing::warn!(error = %error, pull = %pull.id, "CODEOWNERS review request refresh failed");
        }
    }
    let _ = db.mark_pull_line_comments_outdated(&pull.id).await;
    dismiss_stale_approvals(db, &pull).await?;

    let updated = db
        .find_pull_by_repo_number(&pull.repo_id, pull.number)
        .await?
        .ok_or_else(|| "pull missing after synchronize".to_string())?;
    emit_pull_event_db(
        db,
        base_owner,
        base_name,
        &pull.repo_id,
        &updated,
        "synchronize",
        actor_login,
        actor_id,
        false,
        env_name,
        None,
    )
    .await;
    notify_actions_for_pull(
        db,
        git,
        repos_dir,
        &updated,
        base_owner,
        base_name,
        head_owner,
        head_name,
        Some(actor_id),
        job_token_actor,
        crate::actions::PullRequestAction::Synchronize,
        false,
    )
    .await;
    // Merge queue: a queued PR whose head moved leaves the train — GitHub
    // removes it (the queued commit is stale).
    crate::merge_queue::after_pull_head_moved(
        &crate::merge_queue::MqDeps {
            db: db.clone(),
            git: std::sync::Arc::new(oxidean_git::CliGitBackend::new()),
            repos_dir: repos_dir.to_path_buf(),
            pages_dir: crate::pages::resolve_pages_dir(),
            env_name: env_name.to_string(),
            job_token_actor,
            actions_enabled: crate::actions::env_actions_enabled(),
        },
        &pull.repo_id,
        &updated,
        actor_login,
        actor_id,
    )
    .await;
    Ok(updated)
}

pub fn pull_not_found() -> AppError {
    AppError::new("pull.not_found", "Pull request not found")
}

pub fn validate_title(title: &str) -> Result<&str, AppError> {
    let t = title.trim();
    if t.is_empty() {
        return Err(AppError::new("rpc.bad_input", "title is required"));
    }
    if t.chars().count() > TITLE_MAX_CHARS {
        return Err(AppError::new(
            "rpc.bad_input",
            format!("title exceeds {TITLE_MAX_CHARS} characters"),
        ));
    }
    Ok(t)
}

pub fn validate_body(body: Option<&str>) -> Result<String, AppError> {
    let stored = body.unwrap_or("").to_string();
    if stored.chars().count() > BODY_MAX_CHARS {
        return Err(AppError::new(
            "rpc.bad_input",
            format!("body exceeds {BODY_MAX_CHARS} characters"),
        ));
    }
    Ok(stored)
}

pub fn validate_ref_name(name: &str, field: &str) -> Result<String, AppError> {
    let t = name.trim();
    if t.is_empty() {
        return Err(AppError::new(
            "rpc.bad_input",
            format!("{field} is required"),
        ));
    }
    if t.contains('\0') || t.contains("..") || t.starts_with("refs/") {
        // `refs/`-qualified input is rejected: stored refs are always short
        // branch names and every resolver prepends `refs/heads/`
        // unconditionally, so a qualified value would resolve one branch
        // at creation and a different (usually missing) one at sync.
        return Err(AppError::new("rpc.bad_input", format!("invalid {field}")));
    }
    Ok(t.to_string())
}

pub async fn resolve_ref_sha(
    ctx: &RpcCtx,
    owner: &str,
    repo_name: &str,
    refname: &str,
) -> Result<String, AppError> {
    let path = bare_repo_path(&ctx.repos_dir, owner, repo_name)?;
    let refs =
        ctx.git.list_refs(&path).await.map_err(|e| {
            AppError::new("pull.ref_not_found", format!("could not list refs: {e}"))
        })?;
    let want = if refname.starts_with("refs/") {
        refname.to_string()
    } else {
        format!("refs/heads/{refname}")
    };
    pick_ref_oid(&refs, &want, refname)
        .map(str::to_string)
        .or_else(|| {
            // Allow full SHA if present via show_commit later — try exact oid match length.
            if refname.len() >= 7 && refname.chars().all(|c| c.is_ascii_hexdigit()) {
                Some(refname.to_string())
            } else {
                None
            }
        })
        .ok_or_else(|| AppError::new("pull.ref_not_found", format!("ref not found: {refname}")))
}

/// Resolve `pull.create`'s head input to the `(branch, sha)` pair to
/// store. Head synchronization and publication only honor the literal
/// `refs/heads/<name>` branch, so the input must resolve to a branch:
/// an exact `refs/heads/<name>` match keeps the input name, a
/// `/`-suffixed alias (`topic` matching `aaa/topic`) is stored under
/// the real branch name, and anything else — tags, commit OIDs, missing
/// refs — is rejected because publication could never resolve it.
async fn resolve_head_branch(
    ctx: &RpcCtx,
    owner: &str,
    repo_name: &str,
    head_ref: &str,
) -> Result<(String, String), AppError> {
    let path = bare_repo_path(&ctx.repos_dir, owner, repo_name)?;
    let refs =
        ctx.git.list_refs(&path).await.map_err(|e| {
            AppError::new("pull.ref_not_found", format!("could not list refs: {e}"))
        })?;
    let want = format!("refs/heads/{head_ref}");
    if let Some(reference) = refs.iter().find(|r| r.name == want) {
        return Ok((head_ref.to_string(), reference.oid.clone()));
    }
    if let Some(reference) = refs
        .iter()
        .find(|r| r.name.starts_with("refs/heads/") && r.name.ends_with(&format!("/{head_ref}")))
    {
        let branch = reference
            .name
            .strip_prefix("refs/heads/")
            .unwrap_or(reference.name.as_str())
            .to_string();
        return Ok((branch, reference.oid.clone()));
    }
    Err(AppError::new(
        "pull.ref_not_found",
        format!("head ref not found: {head_ref}"),
    ))
}

pub struct PullEnrichment {
    usernames: std::collections::HashMap<String, String>,
    head_repos: std::collections::HashMap<String, oxidean_db::RepositoryRow>,
    org_slugs: std::collections::HashMap<String, String>,
    assignees: std::collections::HashMap<String, Vec<oxidean_db::pulls::PullAssigneeRow>>,
    labels: std::collections::HashMap<String, Vec<LabelPublic>>,
    /// `milestones.id` → public row for linked pulls.
    milestones: std::collections::HashMap<String, oxidean_core::MilestonePublic>,
}

pub async fn load_pull_enrichment(
    ctx: &RpcCtx,
    rows: &[PullRow],
) -> Result<PullEnrichment, AppError> {
    use std::collections::HashMap;
    if rows.is_empty() {
        return Ok(PullEnrichment {
            usernames: HashMap::new(),
            head_repos: HashMap::new(),
            org_slugs: HashMap::new(),
            assignees: HashMap::new(),
            labels: HashMap::new(),
            milestones: HashMap::new(),
        });
    }
    let pull_ids: Vec<String> = rows.iter().map(|r| r.id.clone()).collect();
    let milestone_ids: Vec<String> = {
        let mut v: Vec<String> = rows.iter().filter_map(|r| r.milestone_id.clone()).collect();
        v.sort();
        v.dedup();
        v
    };
    let head_repo_ids: Vec<String> = {
        let mut v: Vec<String> = rows.iter().map(|r| r.head_repo_id.clone()).collect();
        v.sort();
        v.dedup();
        v
    };
    let (head_repos, assignee_pairs, label_pairs, milestone_rows) = tokio::try_join!(
        ctx.db.find_repositories_by_ids(&head_repo_ids),
        ctx.db.list_pull_assignees_for_pulls(&pull_ids),
        ctx.db.list_pull_labels_for_pulls(&pull_ids),
        ctx.db.list_milestones_by_ids(&milestone_ids),
    )
    .map_err(db_err)?;

    // Authors + user-type head owners share one users lookup; org owners get their own.
    let mut user_ids: Vec<String> = rows.iter().map(|r| r.author_id.clone()).collect();
    user_ids.extend(milestone_rows.iter().filter_map(|m| m.creator_id.clone()));
    user_ids.extend(rows.iter().filter_map(|r| r.auto_merge_set_by.clone()));
    let mut org_ids: Vec<String> = Vec::new();
    for repo in &head_repos {
        match repo.owner_type.as_str() {
            "org" => org_ids.push(repo.owner_id.clone()),
            _ => user_ids.push(repo.owner_id.clone()),
        }
    }
    user_ids.sort();
    user_ids.dedup();
    org_ids.sort();
    org_ids.dedup();
    let (users, orgs) = tokio::try_join!(
        ctx.db.find_users_by_ids(&user_ids),
        ctx.db.find_organizations_by_ids(&org_ids),
    )
    .map_err(db_err)?;

    let mut assignees: HashMap<String, Vec<oxidean_db::pulls::PullAssigneeRow>> = HashMap::new();
    for (pull_id, a) in assignee_pairs {
        assignees.entry(pull_id).or_default().push(a);
    }
    let mut labels: HashMap<String, Vec<LabelPublic>> = HashMap::new();
    for (pull_id, row) in label_pairs {
        labels
            .entry(pull_id)
            .or_default()
            .push(crate::label::to_public(
                &row,
                row.repo_id.is_none() && row.org_id.is_some(),
            ));
    }
    let milestones: HashMap<String, oxidean_core::MilestonePublic> = milestone_rows
        .iter()
        .map(|m| {
            (
                m.id.clone(),
                crate::milestone::milestone_to_public(
                    m,
                    m.creator_id
                        .as_ref()
                        .and_then(|id| users.iter().find(|u| &u.id == id))
                        .map(|u| u.username.clone()),
                ),
            )
        })
        .collect();
    Ok(PullEnrichment {
        usernames: users.into_iter().map(|u| (u.id, u.username)).collect(),
        head_repos: head_repos.into_iter().map(|r| (r.id.clone(), r)).collect(),
        org_slugs: orgs.into_iter().map(|o| (o.id, o.slug)).collect(),
        assignees,
        labels,
        milestones,
    })
}

pub fn pull_row_to_public(row: &PullRow, enr: &PullEnrichment) -> Result<PullPublic, AppError> {
    let state = PullState::parse(&row.state).map_err(|e| {
        tracing::error!(error = %e, "invalid pull state in db");
        AppError::new("pull.internal", "pull operation failed")
    })?;
    let merge_method = match row.merge_method.as_deref() {
        Some(m) => Some(MergeMethod::parse(m).map_err(|e| {
            tracing::error!(error = %e, "invalid merge method in db");
            AppError::new("pull.internal", "pull operation failed")
        })?),
        None => None,
    };
    let author_username = enr
        .usernames
        .get(&row.author_id)
        .cloned()
        .unwrap_or_default();

    let head_repo = enr
        .head_repos
        .get(&row.head_repo_id)
        .ok_or_else(|| AppError::new("pull.internal", "head repository missing"))?;
    let (head_owner, head_name) = match head_repo.owner_type.as_str() {
        "org" => (
            enr.org_slugs
                .get(&head_repo.owner_id)
                .cloned()
                .unwrap_or_default(),
            head_repo.name.clone(),
        ),
        _ => (
            enr.usernames
                .get(&head_repo.owner_id)
                .cloned()
                .unwrap_or_default(),
            head_repo.name.clone(),
        ),
    };

    let assignees = enr
        .assignees
        .get(&row.id)
        .map(Vec::as_slice)
        .unwrap_or(&[])
        .iter()
        .map(|a| IssueAssigneePublic {
            user_id: a.user_id.clone(),
            username: a.username.clone(),
            display_name: a.display_name.clone(),
        })
        .collect();

    Ok(PullPublic {
        id: row.id.clone(),
        repo_id: row.repo_id.clone(),
        number: row.number,
        title: row.title.clone(),
        body: row.body.clone(),
        state,
        draft: row.draft,
        author_id: row.author_id.clone(),
        author_username,
        base_ref: row.base_ref.clone(),
        base_sha: row.base_sha.clone(),
        head_repo_id: row.head_repo_id.clone(),
        head_owner,
        head_name,
        head_ref: row.head_ref.clone(),
        head_sha: row.head_sha.clone(),
        merged_at: row.merged_at.clone(),
        merged_by: row.merged_by.clone(),
        merge_commit_sha: row.merge_commit_sha.clone(),
        merge_method,
        closed_at: row.closed_at.clone(),
        closed_by: row.closed_by.clone(),
        created_at: row.created_at.clone(),
        updated_at: row.updated_at.clone(),
        comment_count: row.comment_count,
        assignees,
        labels: enr.labels.get(&row.id).cloned().unwrap_or_default(),
        pinned: row.pinned_position.is_some(),
        milestone: row
            .milestone_id
            .as_ref()
            .and_then(|id| enr.milestones.get(id))
            .cloned()
            .map(Box::new),
        codeowners_status: None,
        auto_merge: match row.auto_merge_method.as_deref() {
            Some(method) => Some(oxidean_core::PullAutoMergePublic {
                method: MergeMethod::parse(method).map_err(|error| {
                    tracing::error!(error = %error, "invalid auto_merge_method in db");
                    AppError::new("pull.internal", "pull operation failed")
                })?,
                set_by: row.auto_merge_set_by.clone().unwrap_or_default(),
                set_by_username: row
                    .auto_merge_set_by
                    .as_ref()
                    .and_then(|id| enr.usernames.get(id))
                    .cloned()
                    .unwrap_or_default(),
                commit_title: row.auto_merge_commit_title.clone(),
                commit_message: row.auto_merge_commit_message.clone(),
            }),
            None => None,
        },
    })
}

pub async fn to_public(ctx: &RpcCtx, row: &PullRow) -> Result<PullPublic, AppError> {
    let rows = std::slice::from_ref(row);
    let enrichment = load_pull_enrichment(ctx, rows).await?;
    pull_row_to_public(row, &enrichment)
}

pub async fn refresh_codeowners_review_requests(
    db: &Database,
    git: &dyn GitBackend,
    repos_dir: &Path,
    repository: &oxidean_db::RepositoryRow,
    base_owner: &str,
    pull: &PullRow,
    actor_id: &str,
) -> Result<(), String> {
    let evaluation = codeowners::evaluate(
        db,
        git,
        repos_dir,
        codeowners::EvaluationInput {
            repository,
            base_owner,
            pull,
            approved_user_ids: &BTreeSet::new(),
            required: false,
        },
    )
    .await?;
    let result = codeowners::request_reviewers(db, &pull.id, actor_id, &evaluation).await;
    if !result.added_user_ids.is_empty() {
        notify::fanout_suppress_ignored(
            db,
            actor_id,
            result.added_user_ids,
            "pr_review_requested",
            &notify::subject_for_pull(pull),
        )
        .await;
    }
    match result.error {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

pub async fn to_public_with_codeowners_status(
    ctx: &RpcCtx,
    row: &PullRow,
) -> Result<PullPublic, AppError> {
    let mut pull = to_public(ctx, row).await?;
    let mut status = PullCodeownersStatus::default();
    let repository = match ctx.db.find_repository_by_id(&row.repo_id).await {
        Ok(Some(repository)) => repository,
        _ => {
            status
                .errors
                .push("Repository ownership could not be resolved".into());
            pull.codeowners_status = Some(status);
            return Ok(pull);
        }
    };
    let owner = match crate::repo::owner_ref_for_repo(&ctx.db, &repository).await {
        Ok(Some(owner)) => owner,
        _ => {
            status
                .errors
                .push("Repository ownership could not be resolved".into());
            pull.codeowners_status = Some(status);
            return Ok(pull);
        }
    };
    let protection =
        match protection::effective_for_branch(&ctx.db, &row.repo_id, &row.base_ref).await {
            Ok(protection) => protection,
            Err(_) => {
                status
                    .errors
                    .push("Branch protection could not be evaluated".into());
                pull.codeowners_status = Some(status);
                return Ok(pull);
            }
        };
    let reviews = match ctx.db.list_pull_reviews(&row.id).await {
        Ok(reviews) => reviews,
        Err(_) => {
            status
                .errors
                .push("Pull request reviews could not be evaluated".into());
            pull.codeowners_status = Some(status);
            return Ok(pull);
        }
    };
    let approved = codeowners::current_head_approved_user_ids(&reviews, &row.head_sha);
    match codeowners::evaluate(
        &ctx.db,
        ctx.git.as_ref(),
        &ctx.repos_dir,
        codeowners::EvaluationInput {
            repository: &repository,
            base_owner: owner.slug(),
            pull: row,
            approved_user_ids: &approved,
            required: protection.require_code_owner_reviews,
        },
    )
    .await
    {
        Ok(evaluation) => status = evaluation.status,
        Err(_) => status
            .errors
            .push("CODEOWNERS evaluation could not complete".into()),
    }
    pull.codeowners_status = Some(status);
    Ok(pull)
}

pub async fn to_public_many(ctx: &RpcCtx, rows: &[PullRow]) -> Result<Vec<PullPublic>, AppError> {
    let enrichment = load_pull_enrichment(ctx, rows).await?;
    rows.iter()
        .map(|row| pull_row_to_public(row, &enrichment))
        .collect()
}

pub async fn load_pull_in_repo(
    ctx: &RpcCtx,
    repo_id: &str,
    number: i64,
) -> Result<PullRow, AppError> {
    if number < 1 {
        return Err(pull_not_found());
    }
    ctx.db
        .find_pull_by_repo_number(repo_id, number)
        .await
        .map_err(db_err)?
        .ok_or_else(pull_not_found)
}

/// `pull.create` — Read+ on base; Write+ on the head repo (same-repo head ⇒ Write+ on
/// base; fork head ⇒ the caller owns the branch). Shared `#N` with issues (D-PR-02 / D-PR-29).
pub async fn create(ctx: &RpcCtx, input: serde_json::Value) -> Result<PullPublic, AppError> {
    let user = require_verified(ctx).await?;
    let req: CreatePullRequest = serde_json::from_value(input)
        .map_err(|e| AppError::new("rpc.bad_input", format!("invalid pull.create input: {e}")))?;
    let title = validate_title(&req.title)?.to_string();
    let body = validate_body(req.body.as_deref())?;
    let base_ref = validate_ref_name(&req.base_ref, "base_ref")?;
    let head_ref = validate_ref_name(&req.head_ref, "head_ref")?;
    let draft = req.draft.unwrap_or(false);

    let accessible = acl::resolve_for_read(ctx, &req.owner, &req.name).await?;
    // GIT-20: archived base repos reject new PRs (read-only).
    crate::repo::ensure_not_archived(&accessible)?;

    let head_owner = req
        .head_owner
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(accessible.owner_username.as_str())
        .to_string();
    let head_name = req
        .head_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(accessible.row.name.as_str())
        .to_string();

    let (head_repo_id, head_owner_slug, head_repo_name) = if head_owner == accessible.owner_username
        && head_name == accessible.row.name
    {
        if !crate::repo::meets(accessible.capability, crate::repo::Capability::Write) {
            return Err(crate::repo::not_found());
        }
        (
            accessible.row.id.clone(),
            accessible.owner_username.clone(),
            accessible.row.name.clone(),
        )
    } else {
        let head = crate::repo::resolve_repo_for_read(ctx, &head_owner, &head_name).await?;
        if !crate::repo::meets(head.capability, crate::repo::Capability::Write) {
            return Err(crate::repo::not_found());
        }
        let network = ctx
            .db
            .get_repo_fork_network_id(&head.row.id)
            .await
            .map_err(db_err)?;
        if !crate::repo::head_valid_for_base(&accessible.row.id, &head.row.id, network.as_deref()) {
            return Err(AppError::new(
                "pull.invalid_head",
                "head repository must be this repo or a fork of it",
            ));
        }
        (
            head.row.id.clone(),
            head.owner_username.clone(),
            head.row.name.clone(),
        )
    };

    let base_sha = resolve_ref_sha(
        ctx,
        &accessible.owner_username,
        &accessible.row.name,
        &base_ref,
    )
    .await?;
    let (head_ref, head_sha) =
        resolve_head_branch(ctx, &head_owner_slug, &head_repo_name, &head_ref).await?;

    if base_ref == head_ref && accessible.row.id == head_repo_id && base_sha == head_sha {
        return Err(AppError::new(
            "rpc.bad_input",
            "base and head refs are identical",
        ));
    }

    let number = ctx
        .db
        .allocate_next_issue_number(&accessible.row.id)
        .await
        .map_err(db_err)?;
    let id = Uuid::new_v4().to_string();
    let row = ctx
        .db
        .insert_pull(
            &id,
            &accessible.row.id,
            number,
            &title,
            &body,
            &user.id,
            &base_ref,
            &base_sha,
            &head_repo_id,
            &head_ref,
            &head_sha,
            draft,
        )
        .await
        .map_err(db_err)?;
    // API-06: synthesize refs/pull/{N}/head so upload-pack advertises it.
    refs::sync_head_ref(
        ctx.git.as_ref(),
        &ctx.repos_dir,
        &ctx.db,
        &accessible.owner_username,
        &accessible.row.name,
        &row,
    )
    .await;
    match codeowners::evaluate(
        &ctx.db,
        ctx.git.as_ref(),
        &ctx.repos_dir,
        codeowners::EvaluationInput {
            repository: &accessible.row,
            base_owner: &accessible.owner_username,
            pull: &row,
            approved_user_ids: &BTreeSet::new(),
            required: false,
        },
    )
    .await
    {
        Ok(evaluation) => {
            let result =
                codeowners::request_reviewers(&ctx.db, &row.id, &row.author_id, &evaluation).await;
            if let Some(error) = result.error {
                tracing::warn!(error = %error, pull = %row.id, "CODEOWNERS review requests failed");
            }
        }
        Err(error) => {
            tracing::warn!(error = %error, pull = %row.id, "CODEOWNERS evaluation failed")
        }
    }
    let subject = notify::subject_for_pull(&row);
    let mentions = notify::resolve_mention_user_ids(&ctx.db, &body).await;
    let requested = ctx
        .db
        .list_pull_review_request_user_ids(&row.id)
        .await
        .unwrap_or_default();
    let mut recipients = requested;
    for m in &mentions {
        if !recipients.iter().any(|r| r == m) {
            recipients.push(m.clone());
        }
    }
    // One watch-level lookup serves both fanouts below.
    let watch = ctx.db.list_repo_watch_levels(&subject.repo_id).await;
    notify::fanout_activity_with_watch(
        &ctx.db,
        &user.id,
        recipients.clone(),
        "pr_opened",
        &subject,
        &watch,
    )
    .await;
    notify::fanout_suppress_ignored_with_watch(
        &ctx.db,
        &user.id,
        mentions,
        "pr_mention",
        &subject,
        &watch,
    )
    .await;
    emit_pull_event(
        ctx,
        &accessible,
        &row,
        "opened",
        &user.username,
        &user.id,
        false,
    )
    .await;
    notify_actions_for_pull(
        &ctx.db,
        ctx.git.as_ref(),
        &ctx.repos_dir,
        &row,
        &accessible.owner_username,
        &accessible.row.name,
        &head_owner_slug,
        &head_repo_name,
        Some(&user.id),
        crate::actions::events::rpc_caller_is_job_token(ctx),
        crate::actions::PullRequestAction::Opened,
        false,
    )
    .await;
    to_public_with_codeowners_status(ctx, &row).await
}

#[cfg(test)]
mod tests {
    use super::{pick_exact_ref_oid, pick_ref_oid};
    use oxidean_git::GitRef;

    fn git_ref(name: &str, oid: &str) -> GitRef {
        GitRef {
            name: name.to_string(),
            oid: oid.to_string(),
            tip_author_name: None,
            tip_committed_at: None,
        }
    }

    #[test]
    fn exact_branch_wins_over_nested_suffix_match() {
        // `aaa/topic` sorts/lists before `topic` in some ref orders — the
        // exact `refs/heads/topic` must still win for a `topic` lookup.
        let refs = vec![
            git_ref("refs/heads/aaa/topic", "aaa-sha"),
            git_ref("refs/heads/topic", "topic-sha"),
        ];
        assert_eq!(
            pick_ref_oid(&refs, "refs/heads/topic", "topic"),
            Some("topic-sha")
        );
        // The nested branch still resolves through the suffix pass.
        assert_eq!(
            pick_ref_oid(&refs, "refs/heads/aaa/topic", "aaa/topic"),
            Some("aaa-sha")
        );
    }

    #[test]
    fn suffix_match_resolves_nested_branch_names() {
        let refs = vec![git_ref("refs/heads/feature/topic", "nested-sha")];
        assert_eq!(
            pick_ref_oid(&refs, "refs/heads/topic", "topic"),
            Some("nested-sha")
        );
    }

    #[test]
    fn oid_match_is_the_last_resort() {
        let refs = vec![git_ref("refs/heads/other", "deadbeef")];
        assert_eq!(
            pick_ref_oid(&refs, "refs/heads/deadbeef", "deadbeef"),
            Some("deadbeef")
        );
        assert_eq!(pick_ref_oid(&refs, "refs/heads/missing", "missing"), None);
    }

    #[test]
    fn exact_ref_oid_rejects_suffix_tag_and_oid_fallbacks() {
        // A deleted source branch must not resolve through a nested branch,
        // a tag, or a raw oid — head sync treats `None` as "unknown".
        let refs = vec![
            git_ref("refs/heads/feature/topic", "nested-sha"),
            git_ref("refs/tags/topic", "tag-sha"),
            git_ref("refs/heads/other", "deadbeef"),
        ];
        assert_eq!(pick_exact_ref_oid(&refs, "refs/heads/topic"), None);
        assert_eq!(
            pick_exact_ref_oid(&refs, "refs/heads/feature/topic"),
            Some("nested-sha")
        );
    }
}
