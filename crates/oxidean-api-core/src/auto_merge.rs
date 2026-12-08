//! COL-07 auto-merge orchestrator — plain-PR auto-merge-when-green.
//!
//! A pull is *armed* when `auto_merge_method` is set (see
//! `pull.auto_merge.enable`). Fire seams — terminal Actions job status,
//! check-run completion, commit-status arrival, review approval, review
//! dismissal, thread resolution, draft-to-ready transition, and the enable
//! RPC itself call [`maybe_fire_pull`]/[`maybe_fire_for_head`]; each re-reads
//! the pull row, rebuilds the *enabling* user's capability, re-runs the
//! shared `evaluate_merge_gate`, and merges via `pull::merge_exec` only
//! when every protection is green. A merge queue-required base branch
//! never merges here — the queue owns those merges.

use std::time::Duration;

use crate::actions::PullRequestAction;
use crate::merge_queue::{repo_coords, MqDeps, QueueScope};
use crate::protection::effective_for_branch;
use crate::pull::{
    db_err, emit_pull_event_db, merge_exec, merge_ops::evaluate_merge_gate, notify_actions_for_pull,
};
use crate::repo::{effective_capability, owner_ref_for_repo, AccessibleRepo};
use oxidean_core::{AppError, MergeMethod};
use oxidean_db::PullRow;

/// Release an unprepared auto-merge claim and retry the merge queue. Shared
/// with the manual `pull.merge` heartbeat-error path in `oxidean-api-pulls`.
pub async fn release_claim_and_retry_queue(
    deps: &MqDeps,
    scope: &QueueScope,
    row: &PullRow,
    claim_id: &str,
) {
    let path = match crate::git::bare_repo_path(&deps.repos_dir, &scope.owner, &scope.name) {
        Ok(path) => path,
        Err(error) => {
            tracing::error!(pull = %row.id, error = %error.message, "merge publication path failed; retaining claim");
            return;
        }
    };
    let publication_lock = match deps.git.lock_merge_publications(&path).await {
        Ok(lock) => lock,
        Err(error) => {
            tracing::error!(pull = %row.id, error = %error, "merge publication fence failed; retaining claim");
            return;
        }
    };
    let released = match deps
        .db
        .discard_pull_merge_publication_and_release(&row.id, claim_id)
        .await
    {
        Ok(released) => released,
        Err(error) => {
            tracing::error!(pull = %row.id, error = %error, "failed to release auto-merge claim");
            false
        }
    };
    drop(publication_lock);
    if released {
        merge_exec::retry_merge_queue_after_claim_release(deps, row).await;
    }
}

/// A contending evaluation lost the claim race — the recheck must not be
/// dropped: the in-flight attempt may be merging a now-stale evaluation
/// (e.g. a blocking branch rule was deleted mid-attempt). Re-fire once the
/// claim is released; `maybe_fire_pull` re-reads the row, so a merged or
/// disarmed pull turns the deferred fire into a no-op.
fn spawn_recheck_after_claim_release(deps: &MqDeps, scope: &QueueScope, row: &PullRow) {
    let deps = deps.clone();
    let scope = QueueScope {
        owner: scope.owner.clone(),
        name: scope.name.clone(),
        default_branch: scope.default_branch.clone(),
        repo_id: scope.repo_id.clone(),
        description: scope.description.clone(),
    };
    let row = row.clone();
    tokio::spawn(async move {
        // Outlive the 15-minute unprepared-claim stale window so a stuck
        // claim is still re-evaluated (recovery discards it on the re-fire).
        let deadline = tokio::time::Instant::now() + Duration::from_secs(16 * 60);
        loop {
            match deps.db.find_pull_merge_publication(&row.id).await {
                Ok(None) => break,
                Ok(Some(_)) => {}
                Err(error) => {
                    tracing::warn!(pull = %row.id, error = %error, "auto-merge recheck claim probe failed");
                    return;
                }
            }
            if tokio::time::Instant::now() >= deadline {
                break;
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
        if let Err(error) = maybe_fire_pull(&deps, &scope, &row).await {
            tracing::error!(pull = %row.id, error = %error.message, "deferred auto-merge recheck failed");
        }
    });
}

pub fn source_head_sha(event: &str, event_payload_json: Option<&str>, fallback: &str) -> String {
    if event == "pull_request" {
        if let Some(head_sha) = event_payload_json
            .and_then(|payload| serde_json::from_str::<serde_json::Value>(payload).ok())
            .and_then(|payload| {
                payload
                    .pointer("/pull_request/head/sha")
                    .and_then(|sha| sha.as_str())
                    .map(str::to_owned)
            })
        {
            return head_sha;
        }
    }
    fallback.to_owned()
}

/// Re-evaluate every armed pull on `repo_id` whose head sha is `head_sha`
/// — the check/status seams know the completed sha, nothing else.
/// Soft-fails per pull: one failing merge must not starve the others.
pub fn spawn_maybe_fire_for_head(deps: MqDeps, repo_id: String, head_sha: String) {
    tokio::spawn(async move {
        maybe_fire_for_head(&deps, &repo_id, &head_sha).await;
    });
}

pub async fn maybe_fire_for_head(deps: &MqDeps, repo_id: &str, head_sha: &str) {
    let pulls = match deps.db.list_armed_pulls_for_head(repo_id, head_sha).await {
        Ok(v) => v,
        Err(e) => {
            tracing::error!(error = %e, repo_id, head_sha, "list_armed_pulls_for_head failed");
            return;
        }
    };
    for row in pulls {
        let Some(scope) = repo_coords(&deps.db, &row.repo_id).await else {
            continue;
        };
        if let Err(e) = maybe_fire_pull(deps, &scope, &row).await {
            tracing::error!(pull = %row.id, error = %e.message, "auto-merge fire failed");
        }
    }
}

/// Re-evaluate every armed pull in a repository after merge-protection changes.
pub async fn maybe_fire_for_repo(deps: &MqDeps, repo_id: &str) {
    let pulls = match deps.db.list_armed_pulls_for_repo(repo_id).await {
        Ok(pulls) => pulls,
        Err(error) => {
            tracing::error!(error = %error, repo_id, "list_armed_pulls_for_repo failed");
            return;
        }
    };
    for pull in pulls {
        let Some(scope) = repo_coords(&deps.db, &pull.repo_id).await else {
            continue;
        };
        if let Err(error) = maybe_fire_pull(deps, &scope, &pull).await {
            tracing::error!(pull = %pull.id, error = %error.message, "auto-merge recheck failed");
        }
    }
}

/// Re-evaluate one armed pull: reload the row, re-check arm state and the
/// enabling user's capability, run the shared merge gate, and execute the
/// merge when green. Returns `Ok` when the pull simply isn't mergeable
/// yet — gate failures are the normal "wait for the next signal" path.
pub async fn maybe_fire_pull(
    deps: &MqDeps,
    scope: &QueueScope,
    pull: &PullRow,
) -> Result<(), AppError> {
    // Re-read: the seam's row is stale the moment any concurrent merge or
    // disarm ran; bail silently when the arm was cleared or state moved.
    let row = deps
        .db
        .find_pull_by_id(&pull.id)
        .await
        .map_err(db_err)?
        .ok_or_else(|| AppError::new("pull.not_found", "pull request not found"))?;
    if row.state != "open" {
        return Ok(());
    }
    if merge_exec::recover_pending_publication(deps, scope, &row)
        .await?
        .is_some()
    {
        return Ok(());
    }
    if row.draft {
        return Ok(());
    }
    let (Some(method), Some(set_by)) = (
        row.auto_merge_method
            .as_deref()
            .and_then(|m| MergeMethod::parse(m).ok()),
        row.auto_merge_set_by.as_deref(),
    ) else {
        return Ok(());
    };

    let repo_row = deps
        .db
        .find_repository_by_id(&row.repo_id)
        .await
        .map_err(db_err)?
        .ok_or_else(|| AppError::new("repo.not_found", "repository not found"))?;
    if repo_row.archived {
        return Ok(());
    }
    let owner_ref = owner_ref_for_repo(&deps.db, &repo_row)
        .await
        .map_err(|e| AppError::new("repo.internal", e))?
        .ok_or_else(|| AppError::new("repo.internal", "repository owner missing"))?;
    // The enabler must still have Write+ at fire time; authorship alone
    // cannot authorize a merge through a stale arm.
    let capability = effective_capability(&deps.db, Some(set_by), &repo_row, &owner_ref)
        .await
        .map_err(|e| AppError::new("repo.internal", e))?;
    // Enabler lost Write+ since arming — hold, don't merge.
    if !crate::repo::meets(capability, crate::repo::Capability::Write) {
        return Ok(());
    }
    let accessible = AccessibleRepo {
        row: repo_row,
        owner_username: owner_ref.slug().to_string(),
        capability,
    };

    let settings = deps
        .db
        .get_repo_merge_settings(&accessible.row.id)
        .await
        .map_err(db_err)?;
    if !merge_exec::method_enabled(&settings, method) {
        return Ok(());
    }

    let eff = effective_for_branch(&deps.db, &accessible.row.id, &row.base_ref).await?;
    // Auto-merge never bypasses the required merge queue — the queue's own
    // lifecycle lands these pulls.
    if eff.required_merge_queue {
        return Ok(());
    }

    let base_path = crate::git::bare_repo_path(
        &deps.repos_dir,
        &accessible.owner_username,
        &accessible.row.name,
    )?;
    crate::pull::ensure_head_objects_in_base(
        &deps.db,
        deps.git.as_ref(),
        &deps.repos_dir,
        &base_path,
        &row,
    )
    .await?;
    let actor_login = deps
        .db
        .find_user_by_id(set_by)
        .await
        .ok()
        .flatten()
        .map(|user| user.username)
        .unwrap_or_else(|| set_by.to_string());
    // Claim before the last gate evaluation. Pull state changes (close, head,
    // base, draft, arm/disarm) are rejected until publication or claim release.
    let claim_id = uuid::Uuid::new_v4().to_string();
    let actor = merge_exec::MergeActor {
        id: set_by,
        login: &actor_login,
    };
    let publication = merge_exec::pending_publication(
        &row,
        scope,
        merge_exec::PendingPublicationOptions {
            claim_id: &claim_id,
            method,
            base_sha: &row.base_sha,
            commit_title: row.auto_merge_commit_title.as_deref(),
            commit_message: row.auto_merge_commit_message.as_deref(),
            delete_branch: false,
            auto_merge: true,
            actor: &actor,
        },
    );
    let claimed = deps
        .db
        .claim_pull_merge_with_publication(
            &row.id,
            &row.head_sha,
            &row.base_ref,
            Some(method.as_str()),
            Some(set_by),
            &publication,
        )
        .await
        .map_err(db_err)?;
    if !claimed {
        spawn_recheck_after_claim_release(deps, scope, &row);
        return Ok(());
    }
    match deps
        .db
        .touch_pull_merge_publication(&row.id, &claim_id)
        .await
    {
        Ok(true) => {}
        Ok(false) => return Ok(()),
        Err(error) => {
            // The claim committed but never prepared — release it so the
            // pull does not stay claimed until the stale window, then let
            // the queued merge retry.
            release_claim_and_retry_queue(deps, scope, &row, &claim_id).await;
            return Err(db_err(error));
        }
    }

    let current = match deps.db.find_pull_by_id(&row.id).await {
        Ok(Some(current)) => current,
        Ok(None) => {
            release_claim_and_retry_queue(deps, scope, &row, &claim_id).await;
            return Err(AppError::new("pull.not_found", "pull request not found"));
        }
        Err(error) => {
            release_claim_and_retry_queue(deps, scope, &row, &claim_id).await;
            return Err(db_err(error));
        }
    };
    if current.state != "open"
        || current.head_sha != row.head_sha
        || current.base_ref != row.base_ref
        || current.draft
        || current.auto_merge_method.as_deref() != Some(method.as_str())
        || current.auto_merge_set_by.as_deref() != Some(set_by)
    {
        release_claim_and_retry_queue(deps, scope, &row, &claim_id).await;
        return Ok(());
    }
    let current_capability =
        match effective_capability(&deps.db, Some(set_by), &accessible.row, &owner_ref).await {
            Ok(capability) => capability,
            Err(error) => {
                release_claim_and_retry_queue(deps, scope, &row, &claim_id).await;
                return Err(AppError::new("repo.internal", error));
            }
        };
    if !crate::repo::meets(current_capability, crate::repo::Capability::Write) {
        release_claim_and_retry_queue(deps, scope, &row, &claim_id).await;
        return Ok(());
    }
    let accessible = AccessibleRepo {
        capability: current_capability,
        ..accessible
    };

    let preflight: Result<Option<String>, AppError> = async {
        // Archive state can flip after the initial repository read but
        // before this final authorization — reload and refuse to start a
        // new merge on a read-only repository. Finalizing an
        // already-published merge is unaffected (it never reaches here).
        let final_repo = deps
            .db
            .find_repository_by_id(&accessible.row.id)
            .await
            .map_err(db_err)?;
        if final_repo.is_none_or(|repo| repo.archived) {
            return Ok(None);
        }
        let final_settings = deps
            .db
            .get_repo_merge_settings(&accessible.row.id)
            .await
            .map_err(db_err)?;
        if !merge_exec::method_enabled(&final_settings, method) {
            return Ok(None);
        }
        let final_eff = effective_for_branch(&deps.db, &accessible.row.id, &row.base_ref).await?;
        if final_eff.required_merge_queue {
            return Ok(None);
        }
        evaluate_merge_gate(
            &deps.db,
            deps.git.as_ref(),
            &deps.repos_dir,
            &accessible,
            &final_eff,
            &row,
            Some(method.as_str().to_string()),
        )
        .await
        .map(Some)
    }
    .await;
    let expected_base_sha = match preflight {
        Ok(Some(expected_base_sha)) => expected_base_sha,
        Ok(None) => {
            release_claim_and_retry_queue(deps, scope, &row, &claim_id).await;
            return Ok(());
        }
        Err(error) => {
            tracing::warn!(pull = %row.id, error = %error.message, "auto-merge preflight failed");
            release_claim_and_retry_queue(deps, scope, &row, &claim_id).await;
            return Ok(());
        }
    };
    match deps
        .db
        .touch_pull_merge_publication(&row.id, &claim_id)
        .await
    {
        Ok(true) => {}
        Ok(false) => return Ok(()),
        Err(error) => {
            release_claim_and_retry_queue(deps, scope, &row, &claim_id).await;
            return Err(db_err(error));
        }
    }

    merge_exec::execute(
        deps,
        scope,
        &current,
        merge_exec::MergeOptions {
            method,
            expected_base_sha: Some(&expected_base_sha),
            expected_auto_merge_method: Some(method.as_str()),
            expected_auto_merge_set_by: Some(set_by),
            merge_claim: Some(&claim_id),
            commit_title: current.auto_merge_commit_title.as_deref(),
            commit_message: current.auto_merge_commit_message.as_deref(),
            delete_branch: false,
        },
        &merge_exec::MergeActor {
            id: set_by,
            login: &actor_login,
        },
    )
    .await
    .map(|_| ())
}

/// Disarm `pull` and emit the `auto_merge_disabled` lifecycle (webhook +
/// Actions activity). Shared by `pull.auto_merge.disable` (sender = the
/// cancelling user) and the disarm seams — head-move, retarget, close
/// (sender = whoever moved the head / closed / retargeted). No-op when the
/// pull isn't armed.
#[allow(clippy::too_many_arguments)]
pub async fn disable_for_pull(
    db: &oxidean_db::Database,
    git: &dyn oxidean_git::GitBackend,
    repos_dir: &std::path::Path,
    env_name: &str,
    job_token_actor: bool,
    scope: &QueueScope,
    pull: &PullRow,
    sender_login: &str,
    sender_id: &str,
) -> Result<(), AppError> {
    let Some(current) = db.find_pull_by_id(&pull.id).await.map_err(db_err)? else {
        return Err(AppError::new("pull.not_found", "pull request not found"));
    };
    if current.auto_merge_method.is_none() {
        return Ok(());
    }
    let cleared = db
        .clear_pull_auto_merge(&current.id)
        .await
        .map_err(db_err)?;
    let Some(updated) = db.find_pull_by_id(&pull.id).await.map_err(db_err)? else {
        return Err(AppError::new("pull.not_found", "pull request not found"));
    };
    if updated.auto_merge_method.is_some() {
        return Err(AppError::new(
            "pull.auto_merge_disable_failed",
            "auto-merge is still enabled on this pull request",
        ));
    }
    if !cleared {
        return Ok(());
    }
    emit_disabled_for_pull(
        db,
        git,
        repos_dir,
        env_name,
        job_token_actor,
        scope,
        &updated,
        sender_login,
        sender_id,
    )
    .await;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub async fn emit_disabled_for_pull(
    db: &oxidean_db::Database,
    git: &dyn oxidean_git::GitBackend,
    repos_dir: &std::path::Path,
    env_name: &str,
    job_token_actor: bool,
    scope: &QueueScope,
    updated: &PullRow,
    sender_login: &str,
    sender_id: &str,
) {
    emit_pull_event_db(
        db,
        &scope.owner,
        &scope.name,
        &scope.repo_id,
        updated,
        "auto_merge_disabled",
        sender_login,
        sender_id,
        false,
        env_name,
        None,
    )
    .await;
    let (head_owner, head_name) = if updated.head_repo_id == updated.repo_id {
        (scope.owner.clone(), scope.name.clone())
    } else {
        repo_coords(db, &updated.head_repo_id)
            .await
            .map(|s| (s.owner, s.name))
            .unwrap_or_else(|| (scope.owner.clone(), scope.name.clone()))
    };
    notify_actions_for_pull(
        db,
        git,
        repos_dir,
        updated,
        &scope.owner,
        &scope.name,
        &head_owner,
        &head_name,
        Some(sender_id),
        job_token_actor,
        PullRequestAction::AutoMergeDisabled,
        false,
    )
    .await;
}

#[cfg(test)]
mod tests {
    use super::source_head_sha;

    #[test]
    fn pull_request_runs_recheck_the_source_head_not_the_test_merge_sha() {
        assert_eq!(
            source_head_sha(
                "pull_request",
                Some(r#"{"pull_request":{"head":{"sha":"source-head"}}}"#),
                "test-merge-sha",
            ),
            "source-head"
        );
        assert_eq!(source_head_sha("push", None, "push-head"), "push-head");
    }
}
