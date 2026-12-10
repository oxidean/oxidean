//! Shared post-gate merge execution — `pull.merge` (RPC, actor = caller)
//! and the COL-07 auto-merge fire path (actor = the enabling user) both
//! run this exact sequence. Extracted from `oxidean-api-pulls`'s merge
//! handler; admissibility checks (repo settings, `evaluate_merge_gate`,
//! merge-queue-required) stay with the callers.

use crate::git::{bare_repo_path, quota::refresh_repo_size_bytes};
use crate::merge_queue::{repo_coords, MqDeps, QueueScope};
use crate::mirror::notify_mirror_after_local_mutation;
use crate::notify;
use crate::pull::{closing_refs, db_err, emit_pull_event_db, notify_actions_for_pull, refs};
use crate::webhook::dispatch;
use oxidean_core::{AppError, MergeMethod};
use oxidean_db::pull_merge_publications::PullMergePublicationRow;
use oxidean_db::PullRow;

/// Actor of record for the merge — the RPC caller for `pull.merge`, the
/// enabling user for the auto-merge fire path.
pub struct MergeActor<'a> {
    pub id: &'a str,
    pub login: &'a str,
}

pub fn method_enabled(settings: &oxidean_db::RepoMergeSettingsRow, method: MergeMethod) -> bool {
    match method {
        MergeMethod::Merge => settings.allow_merge_commit,
        MergeMethod::Squash => settings.allow_squash_merge,
        MergeMethod::Rebase => settings.allow_rebase_merge,
    }
}

pub struct PendingPublicationOptions<'a> {
    pub claim_id: &'a str,
    pub method: MergeMethod,
    pub base_sha: &'a str,
    pub commit_title: Option<&'a str>,
    pub commit_message: Option<&'a str>,
    pub delete_branch: bool,
    /// Claim origin: `true` for an auto-merge arm claim, `false` for a
    /// manual `pull.merge`. Recovery applies the saved arm's method/actor
    /// checks only to auto-merge publications.
    pub auto_merge: bool,
    pub actor: &'a MergeActor<'a>,
}

pub fn pending_publication(
    row: &PullRow,
    scope: &QueueScope,
    options: PendingPublicationOptions<'_>,
) -> PullMergePublicationRow {
    let PendingPublicationOptions {
        claim_id,
        method,
        base_sha,
        commit_title,
        commit_message,
        delete_branch,
        auto_merge,
        actor,
    } = options;
    let merged_at = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let title = commit_title
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(row.title.as_str());
    let message = match commit_message
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        Some(body) => format!("{title}\n\n{body}"),
        None => title.to_string(),
    };
    PullMergePublicationRow {
        claim_id: claim_id.to_string(),
        pull_id: row.id.clone(),
        repository_id: scope.repo_id.clone(),
        base_ref: row.base_ref.clone(),
        base_sha: base_sha.to_string(),
        head_sha: row.head_sha.clone(),
        merge_method: method.as_str().to_string(),
        merged_by: actor.id.to_string(),
        actor_login: actor.login.to_string(),
        commit_message: message,
        delete_branch,
        auto_merge,
        merge_sha: None,
        merged_at: merged_at.clone(),
        last_activity_at: merged_at,
    }
}

#[derive(Clone, Copy)]
pub struct MergeOptions<'a> {
    pub method: MergeMethod,
    pub expected_base_sha: Option<&'a str>,
    pub expected_auto_merge_method: Option<&'a str>,
    pub expected_auto_merge_set_by: Option<&'a str>,
    /// Existing claim acquired before the auto-merge gate check. Manual merge
    /// calls leave this unset and the executor claims atomically itself.
    pub merge_claim: Option<&'a str>,
    pub commit_title: Option<&'a str>,
    pub commit_message: Option<&'a str>,
    pub delete_branch: bool,
}

/// Merge `row` onto `row.base_ref` inside `scope` using `method`, record
/// the merge, and replay the post-merge fan-out. Returns the merge commit
/// sha. The pull row must already be known-open and the caller must have
/// cleared admissibility — this function re-loads nothing before writing.
pub async fn execute(
    deps: &MqDeps,
    scope: &QueueScope,
    row: &PullRow,
    options: MergeOptions<'_>,
    actor: &MergeActor<'_>,
) -> Result<String, AppError> {
    if options.merge_claim.is_none() {
        if let Some(sha) = recover_pending_publication(deps, scope, row).await? {
            return Ok(sha);
        }
    }
    let claim_id = options
        .merge_claim
        .map(str::to_owned)
        .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    let initial_publication = pending_publication(
        row,
        scope,
        PendingPublicationOptions {
            claim_id: &claim_id,
            method: options.method,
            base_sha: options.expected_base_sha.unwrap_or(&row.base_sha),
            commit_title: options.commit_title,
            commit_message: options.commit_message,
            delete_branch: options.delete_branch,
            auto_merge: options.expected_auto_merge_method.is_some(),
            actor,
        },
    );
    if options.merge_claim.is_none() {
        let claimed = deps
            .db
            .claim_pull_merge_with_publication(
                &row.id,
                &row.head_sha,
                &row.base_ref,
                options.expected_auto_merge_method,
                options.expected_auto_merge_set_by,
                &initial_publication,
            )
            .await
            .map_err(db_err)?;
        if !claimed {
            return Err(AppError::new(
                "pull.invalid_state",
                "pull request changed or is already being merged",
            ));
        }
    }
    let publication = deps
        .db
        .find_pull_merge_publication(&row.id)
        .await
        .map_err(db_err)?
        .filter(|publication| publication.claim_id == claim_id)
        .ok_or_else(|| AppError::new("pull.invalid_state", "merge publication claim is missing"))?;
    let result = execute_claimed(deps, scope, row, options, &claim_id, publication).await;
    let mut released_claim = false;
    if result.is_err() {
        // The fence is keyed by repository id, not the bare path, so a
        // rename cannot split it between stale and fresh coordinates. The
        // bare path is still needed to discard prepared merge refs.
        let fence = crate::git::merge_publication_fence_dir(&deps.repos_dir, &scope.repo_id);
        let path = bare_repo_path(&deps.repos_dir, &scope.owner, &scope.name).ok();
        match deps.git.lock_merge_publications(&fence).await {
            Ok(_publication_lock) => match deps.db.find_pull_merge_publication(&row.id).await {
                Ok(Some(publication)) if publication.claim_id == claim_id => {
                    if let Some(sha) = publication.merge_sha.as_deref() {
                        tracing::error!(pull = %row.id, claim = %claim_id, merge_sha = %sha, "merge publication needs recovery; retaining claim");
                    } else {
                        match deps
                            .db
                            .discard_pull_merge_publication_and_release(&row.id, &claim_id)
                            .await
                        {
                            Ok(released) => {
                                released_claim = released;
                                if released {
                                    if let Some(path) = path.as_deref() {
                                        if let Err(error) =
                                            deps.git.discard_prepared_merge(path, &claim_id).await
                                        {
                                            tracing::warn!(pull = %row.id, error = %error, "failed to discard unprepared merge ref");
                                        }
                                    }
                                }
                            }
                            Err(error) => {
                                tracing::error!(pull = %row.id, error = %error, "failed to release unprepared merge claim")
                            }
                        }
                    }
                }
                Ok(Some(_)) => {
                    tracing::error!(pull = %row.id, claim = %claim_id, "merge publication belongs to a different claim; retaining claim")
                }
                Ok(None) => match deps.db.release_pull_merge_claim(&row.id, &claim_id).await {
                    Ok(released) => {
                        released_claim = released;
                        if released {
                            if let Some(path) = path.as_deref() {
                                if let Err(error) =
                                    deps.git.discard_prepared_merge(path, &claim_id).await
                                {
                                    tracing::warn!(pull = %row.id, error = %error, "failed to discard unprepared merge ref");
                                }
                            }
                        }
                    }
                    Err(error) => {
                        tracing::error!(pull = %row.id, error = %error, "failed to release pull merge claim")
                    }
                },
                Err(error) => {
                    tracing::error!(pull = %row.id, error = %error, "failed to inspect merge publication; retaining claim")
                }
            },
            Err(error) => {
                tracing::error!(pull = %row.id, error = %error, "merge publication fence failed; retaining claim")
            }
        }
    }
    if released_claim {
        retry_merge_queue_after_claim_release(deps, row).await;
    }
    result
}

pub async fn retry_merge_queue_after_claim_release(deps: &MqDeps, row: &PullRow) {
    let Ok(Some(entry)) = deps.db.find_queued_entry_for_pull(&row.id).await else {
        return;
    };
    let Some(group_id) = entry.group_id.as_deref() else {
        return;
    };
    let Ok(Some(group)) = deps.db.find_merge_group(group_id).await else {
        return;
    };
    if group.state != "checking" {
        return;
    }
    // `after_suite_completed` destroys a group whose summary is empty, so a
    // group that has not received any suite yet must not be re-resolved here.
    let has_suites = deps
        .db
        .summarize_check_suites(&row.repo_id, &group.head_sha)
        .await
        .map(|(total, _, _)| total > 0)
        .unwrap_or(false);
    if !has_suites {
        return;
    }
    crate::merge_queue::after_suite_completed(deps, &row.repo_id, &group.head_sha, "success").await;
}

async fn execute_claimed(
    deps: &MqDeps,
    scope: &QueueScope,
    row: &PullRow,
    options: MergeOptions<'_>,
    claim_id: &str,
    mut publication: PullMergePublicationRow,
) -> Result<String, AppError> {
    let path = bare_repo_path(&deps.repos_dir, &scope.owner, &scope.name)?;
    let current = deps
        .db
        .find_pull_by_id(&row.id)
        .await
        .map_err(db_err)?
        .ok_or_else(|| AppError::new("pull.not_found", "pull request not found"))?;
    if current.state != "open"
        || current.head_sha != row.head_sha
        || current.base_ref != row.base_ref
        || current.draft
        || options.expected_auto_merge_method.is_some_and(|method| {
            current.auto_merge_method.as_deref() != Some(method)
                || current.auto_merge_set_by.as_deref() != options.expected_auto_merge_set_by
        })
    {
        return Err(AppError::new(
            "pull.invalid_state",
            "pull request changed before merge publication",
        ));
    }
    let settings = deps
        .db
        .get_repo_merge_settings(&current.repo_id)
        .await
        .map_err(db_err)?;
    if !method_enabled(&settings, options.method) {
        return Err(AppError::new(
            "pull.merge_disabled",
            "the selected merge method is disabled for this repository",
        ));
    }

    // Pre-merge base tip — rebase merges rewrite several commits so the
    // merge result's first parent is not the old tip; the recorded
    // attribution range needs the tip the worktree merged onto.
    let base_tip = match options.expected_base_sha {
        Some(expected) => expected.to_string(),
        None => deps
            .git
            .rev_parse(&path, &row.base_ref)
            .await
            .map_err(|e| {
                AppError::new(
                    "pull.merge_failed",
                    format!("base branch lookup failed: {e}"),
                )
            })?,
    };

    let base_updated = deps
        .db
        .set_pull_merge_publication_base_sha(&row.id, claim_id, &base_tip)
        .await
        .map_err(db_err)?;
    if !base_updated {
        return Err(AppError::new(
            "pull.invalid_state",
            "merge publication claim changed before preparation",
        ));
    }
    publication.base_sha = base_tip.clone();

    let sha = prepare_with_lease(
        deps,
        &path,
        row,
        claim_id,
        &base_tip,
        &publication.commit_message,
        options.method,
    )
    .await?;
    let saved = deps
        .db
        .set_pull_merge_publication_sha(&row.id, claim_id, &sha)
        .await
        .map_err(db_err)?;
    if !saved {
        return Err(AppError::new(
            "pull.invalid_state",
            "merge publication record changed before Git publication",
        ));
    }
    let mut publication = publication;
    publication.merge_sha = Some(sha.clone());
    let publication_lock = match try_publish_saved_merge_if_claimed(deps, scope, &publication).await
    {
        Err(failure) if !failure.push_attempted => {
            // Definitive pre-push rejection: under the publication fence
            // the claim, live head, protection, actor, and full gate were
            // all revalidated and one of them failed — the base ref was
            // never touched. Retire the claim so the pull is not wedged
            // behind a saved SHA no publisher will accept. This matters
            // most for no-op merges, whose saved SHA equals the base tip
            // and so cannot be told apart from a landed push by the
            // ancestry probe below.
            let released =
                release_rejected_publication_claim(deps, scope, &path, row, claim_id).await;
            // The publication lock is dropped inside the helper — queue
            // resolution re-acquires the same repository lock and would
            // deadlock against a still-held fence.
            if released {
                retry_merge_queue_after_claim_release(deps, row).await;
            }
            return Err(failure.error);
        }
        Err(failure) => {
            let error = failure.error;
            if sha == base_tip {
                // No-op candidate: the prepared result IS the base tip, so
                // an unchanged base cannot prove the publish gate accepted
                // it — the push ran and may have been rejected by a real
                // gate miss (e.g. a merge queue enabled mid-flight).
                // Propagate it; the retained claim goes through recovery,
                // which re-validates the gate.
                return Err(error);
            }
            let error_message = error.message.clone();
            let actual_base = deps
                .git
                .branch_tip(&path, &row.base_ref)
                .await
                .map_err(|_| {
                    AppError::new(
                        "pull.merge_failed",
                        format!("merge publication failed: {error_message}"),
                    )
                })?
                .ok_or_else(|| {
                    AppError::new(
                        "pull.merge_failed",
                        format!("merge publication failed: {error_message}"),
                    )
                })?;
            let published = deps
                .git
                .is_ancestor(&path, &sha, &actual_base)
                .await
                .map_err(|_| {
                    AppError::new(
                        "pull.merge_failed",
                        format!("merge publication failed: {error_message}"),
                    )
                })?;
            if !published {
                // Git definitively rejected the push (e.g. a receive-hook
                // rule the application gate does not model) and the
                // candidate never landed — release the claim so the pull
                // is not wedged retrying the same prepared merge. The
                // publication fence serializes this against a concurrent
                // recovery still holding the lock; an uncertain outcome
                // keeps the journal for retry instead.
                let released =
                    release_rejected_publication_claim(deps, scope, &path, row, claim_id).await;
                // The publication lock is dropped inside the helper —
                // queue resolution re-acquires the same repository lock
                // and would deadlock against a still-held fence (same
                // ordering as `release_claim_and_retry_queue`).
                if released {
                    retry_merge_queue_after_claim_release(deps, row).await;
                }
                return Err(AppError::new(
                    "pull.merge_failed",
                    format!("merge publication failed: {error_message}"),
                ));
            }
            // The push reported an error but the merge landed — record it
            // under a freshly acquired fence so rejection cleanup cannot
            // release the claim first.
            let fence = crate::git::merge_publication_fence_dir(&deps.repos_dir, &scope.repo_id);
            deps.git
                .lock_merge_publications(&fence)
                .await
                .map_err(|lock_error| {
                    AppError::new(
                        "pull.merge_failed",
                        format!("merge publication fence failed: {lock_error}"),
                    )
                })?
        }
        Ok(publication_lock) => publication_lock,
    };
    // The fence stays held through the claimed merge record — a rejected
    // attempt's cleanup cannot release a claim this accepted publisher
    // still needs. `finalize_publication` drops it before event fan-out.
    finalize_publication(deps, scope, row, &publication, publication_lock).await
}

/// Retire a claim whose publication was definitively rejected — either a
/// pre-push gate/policy miss (the push never ran) or a Git rejection that
/// provably did not land. Serialized on the repository-id publication
/// fence; returns whether the claim was released.
async fn release_rejected_publication_claim(
    deps: &MqDeps,
    scope: &QueueScope,
    path: &std::path::Path,
    row: &PullRow,
    claim_id: &str,
) -> bool {
    let fence = crate::git::merge_publication_fence_dir(&deps.repos_dir, &scope.repo_id);
    match deps.git.lock_merge_publications(&fence).await {
        Ok(_publication_lock) => {
            match deps
                .db
                .discard_pull_merge_publication_and_release(&row.id, claim_id)
                .await
            {
                Ok(released) => {
                    if released {
                        if let Err(discard_error) =
                            deps.git.discard_prepared_merge(path, claim_id).await
                        {
                            tracing::warn!(pull = %row.id, error = %discard_error, "failed to discard rejected merge ref");
                        }
                    }
                    released
                }
                Err(release_error) => {
                    tracing::error!(pull = %row.id, error = %release_error, "failed to release rejected merge claim");
                    false
                }
            }
        }
        Err(lock_error) => {
            tracing::error!(pull = %row.id, error = %lock_error, "merge publication fence failed while releasing rejected claim");
            false
        }
    }
}

async fn publication_claim_matches(
    deps: &MqDeps,
    pull_id: &str,
    claim_id: &str,
    merge_sha: &str,
) -> Result<bool, AppError> {
    Ok(deps
        .db
        .find_pull_merge_publication(pull_id)
        .await
        .map_err(db_err)?
        .is_some_and(|publication| {
            publication.claim_id == claim_id && publication.merge_sha.as_deref() == Some(merge_sha)
        }))
}

/// The saved merge actor must still be a verified, unbanned account before
/// a new push runs under their identity — suspension revokes sessions but
/// not the capability derived from the stored actor id.
async fn merge_actor_eligible(deps: &MqDeps, user_id: &str) -> Result<bool, AppError> {
    Ok(deps
        .db
        .find_user_by_id(user_id)
        .await
        .map_err(db_err)?
        .is_some_and(|user| user.email_verified_at.is_some() && user.banned_at.is_none()))
}

/// Live tip of the pull's source ref. The merge claim blocks the database
/// head update, not a git push to the source branch — so before publishing
/// the captured `head_sha` must still be what the source ref (the fork's
/// ref for cross-repo pulls) resolves to. `Ok(None)` means the pull row,
/// head repo, or ref lookup itself failed; callers treat that as unknown
/// and refuse to publish rather than merge a stale head.
async fn live_source_head(
    deps: &MqDeps,
    scope: &QueueScope,
    publication: &PullMergePublicationRow,
) -> Result<Option<String>, AppError> {
    let Some(pull) = deps
        .db
        .find_pull_by_id(&publication.pull_id)
        .await
        .map_err(db_err)?
    else {
        return Ok(None);
    };
    let (owner, name) = if pull.head_repo_id == pull.repo_id {
        (scope.owner.clone(), scope.name.clone())
    } else {
        match repo_coords(&deps.db, &pull.head_repo_id).await {
            Some(coords) => (coords.owner, coords.name),
            None => return Ok(None),
        }
    };
    // Exact branch resolution only: the loose resolver's `/`-suffixed and
    // raw-oid fallbacks could bless `feature/topic`'s tip as the live head
    // of a deleted `topic` ref. A missing ref is `None` — unknown, so the
    // caller refuses to publish rather than merge a stale head.
    Ok(crate::pull::resolve_branch_sha_at(
        deps.git.as_ref(),
        &deps.repos_dir,
        &owner,
        &name,
        &pull.head_ref,
    )
    .await)
}

/// Why a saved-publication attempt failed. `push_attempted` is true only
/// when the Git publish call itself ran — every earlier rejection is
/// definitive (the base ref was never touched), so the caller may retire
/// the claim; a failed or uncertain push stays recoverable instead.
pub(crate) struct SavedPublishFailure {
    pub error: AppError,
    pub push_attempted: bool,
}

/// Take the repository-id publication fence and revalidate everything the
/// caller's earlier gate could not cover: the durable claim, the live
/// source head, branch protection, actor eligibility, and the full merge
/// gate against the live base tip. Returns the bare path and the held
/// fence — the fence must stay held through the prepared-merge push.
async fn saved_merge_publication_lock(
    deps: &MqDeps,
    scope: &QueueScope,
    publication: &PullMergePublicationRow,
) -> Result<
    (
        std::path::PathBuf,
        Box<dyn oxidean_git::backend::MergePublicationLock>,
    ),
    AppError,
> {
    let sha = publication
        .merge_sha
        .as_deref()
        .ok_or_else(|| AppError::new("pull.merge_failed", "prepared merge SHA is missing"))?;
    let path = bare_repo_path(&deps.repos_dir, &scope.owner, &scope.name)?;
    // The fence is keyed by the stable repository id, not the bare path —
    // a rename or transfer cannot split it between stale and fresh
    // coordinates while a publication is in flight.
    let fence =
        crate::git::merge_publication_fence_dir(&deps.repos_dir, &publication.repository_id);
    let publication_lock = deps
        .git
        .lock_merge_publications(&fence)
        .await
        .map_err(|error| {
            AppError::new(
                "pull.merge_failed",
                format!("merge publication fence failed: {error}"),
            )
        })?;
    if !publication_claim_matches(deps, &publication.pull_id, &publication.claim_id, sha).await? {
        return Err(AppError::new(
            "pull.invalid_state",
            "merge publication claim was released before Git publication",
        ));
    }
    // The claim blocks the database head update, not a git push to the
    // source ref — revalidate the live head under the fence so a moved
    // branch cannot publish the stale reviewed SHA. An unresolvable lookup
    // is unknown: refuse to publish and let recovery retry.
    let live_head = live_source_head(deps, scope, publication).await?;
    if live_head.as_deref() != Some(publication.head_sha.as_str()) {
        return Err(AppError::new(
            "pull.invalid_state",
            "pull request head changed before merge publication",
        ));
    }
    // Branch protection can change between the caller's preflight and this
    // push — re-read the effective rule so a newly-required merge queue
    // cannot be bypassed by an in-flight publication.
    let protection = crate::protection::effective_for_branch(
        &deps.db,
        &publication.repository_id,
        &publication.base_ref,
    )
    .await?;
    if protection.required_merge_queue {
        return Err(AppError::new(
            "pull.merge_queue_required",
            "merge queue is required for the base branch",
        ));
    }
    // Same actor eligibility as unpublished recovery — a suspension between
    // claim and publication must not let the push run under a dead identity.
    if !merge_actor_eligible(deps, &publication.merged_by).await? {
        return Err(AppError::new(
            "pull.invalid_state",
            "merge actor is no longer eligible",
        ));
    }
    // The caller's gate ran before the publication lock — reviews, required
    // contexts, and protection rules can change in between (protection
    // writes now serialize on this same flock, so this read is
    // authoritative). Re-evaluate the full gate under the fence, the same
    // check recovery runs, and require the gate's base expectation to still
    // match both the live tip and the base the merge was prepared against.
    let pull = deps
        .db
        .find_pull_by_id(&publication.pull_id)
        .await
        .map_err(db_err)?
        .ok_or_else(|| AppError::new("pull.not_found", "pull request not found"))?;
    let method = MergeMethod::parse(&publication.merge_method).map_err(|error| {
        AppError::new(
            "pull.merge_failed",
            format!("invalid saved merge method: {error}"),
        )
    })?;
    let base_tip = deps
        .git
        .branch_tip(&path, &publication.base_ref)
        .await
        .map_err(|error| {
            AppError::new(
                "pull.merge_failed",
                format!("base branch lookup failed: {error}"),
            )
        })?
        .ok_or_else(|| AppError::new("pull.merge_failed", "base branch is missing"))?;
    let gate_base = publication_gate_base(deps, &pull, publication, method).await?;
    if gate_base
        .as_deref()
        .is_none_or(|expected| expected != base_tip || expected != publication.base_sha)
    {
        return Err(AppError::new(
            "pull.merge_blocked",
            "merge requirements changed before publication",
        ));
    }
    Ok((path, publication_lock))
}

/// Push the prepared merge commit at the base tip. Only runs while the
/// fence returned by [`saved_merge_publication_lock`] is held.
async fn publish_prepared_saved_merge(
    deps: &MqDeps,
    path: &std::path::Path,
    publication: &PullMergePublicationRow,
) -> Result<(), AppError> {
    let sha = publication
        .merge_sha
        .as_deref()
        .ok_or_else(|| AppError::new("pull.merge_failed", "prepared merge SHA is missing"))?;
    deps.git
        .publish_prepared_merge_at_base(
            path,
            &publication.base_ref,
            &publication.base_sha,
            sha,
            &publication.claim_id,
        )
        .await
        .map_err(|error| {
            AppError::new(
                "pull.merge_failed",
                format!("merge publication failed: {error}"),
            )
        })
}

/// Publish a saved merge SHA only while its durable claim is still current.
/// This is public for the recovery regression seam: a worker resuming after
/// recovery must take the same lock and observe that its claim was released.
pub async fn publish_saved_merge_if_claimed(
    deps: &MqDeps,
    scope: &QueueScope,
    publication: &PullMergePublicationRow,
) -> Result<(), AppError> {
    let (path, _publication_lock) = saved_merge_publication_lock(deps, scope, publication).await?;
    publish_prepared_saved_merge(deps, &path, publication).await
}

/// [`publish_saved_merge_if_claimed`] with the push-attempt boundary
/// surfaced: `push_attempted == false` failures are definitive pre-push
/// rejections the caller may retire the claim for; `push_attempted ==
/// true` failures are ambiguous and must stay recoverable. On success the
/// publication fence stays held — the caller must keep it through the
/// claimed merge record so rejection cleanup cannot release a claim an
/// accepted publisher still needs, and drop it before event fan-out.
pub(crate) async fn try_publish_saved_merge_if_claimed(
    deps: &MqDeps,
    scope: &QueueScope,
    publication: &PullMergePublicationRow,
) -> Result<Box<dyn oxidean_git::backend::MergePublicationLock>, Box<SavedPublishFailure>> {
    let (path, publication_lock) = saved_merge_publication_lock(deps, scope, publication)
        .await
        .map_err(|error| {
            Box::new(SavedPublishFailure {
                error,
                push_attempted: false,
            })
        })?;
    publish_prepared_saved_merge(deps, &path, publication)
        .await
        .map_err(|error| {
            Box::new(SavedPublishFailure {
                error,
                push_attempted: true,
            })
        })?;
    Ok(publication_lock)
}

pub async fn recover_pending_publication(
    deps: &MqDeps,
    scope: &QueueScope,
    row: &PullRow,
) -> Result<Option<String>, AppError> {
    recover_pending_publication_mode(deps, scope, row, true).await
}

/// Retire-only recovery for callers that must not publish the saved merge
/// (e.g. a differently shaped `pull.merge` request): releases claims whose
/// gate failed or went obsolete, but leaves a still-valid claim untouched
/// and reports `None`.
pub async fn recover_pending_publication_retire_only(
    deps: &MqDeps,
    scope: &QueueScope,
    row: &PullRow,
) -> Result<Option<String>, AppError> {
    recover_pending_publication_mode(deps, scope, row, false).await
}

async fn recover_pending_publication_mode(
    deps: &MqDeps,
    scope: &QueueScope,
    row: &PullRow,
    allow_publish: bool,
) -> Result<Option<String>, AppError> {
    let Some(initial_publication) = deps
        .db
        .find_pull_merge_publication(&row.id)
        .await
        .map_err(db_err)?
    else {
        return Ok(None);
    };
    let path = bare_repo_path(&deps.repos_dir, &scope.owner, &scope.name)?;
    // Same repository-id fence as the publishers — a rename cannot split
    // recovery from an in-flight publication.
    let fence = crate::git::merge_publication_fence_dir(
        &deps.repos_dir,
        &initial_publication.repository_id,
    );
    let _publication_lock = deps
        .git
        .lock_merge_publications(&fence)
        .await
        .map_err(|error| {
            AppError::new(
                "pull.merge_failed",
                format!("merge publication fence failed: {error}"),
            )
        })?;
    let Some(publication) = deps
        .db
        .find_pull_merge_publication(&row.id)
        .await
        .map_err(db_err)?
    else {
        return Ok(None);
    };
    if publication.claim_id != initial_publication.claim_id {
        return Ok(None);
    }
    let Some(merge_sha) = publication.merge_sha.clone() else {
        let cutoff = chrono::Utc::now() - chrono::Duration::minutes(15);
        let last_activity = chrono::DateTime::parse_from_rfc3339(&publication.last_activity_at)
            .map_err(|error| {
                AppError::new(
                    "pull.merge_failed",
                    format!("invalid merge lease timestamp: {error}"),
                )
            })?;
        if last_activity > cutoff {
            return Ok(None);
        }
        let cutoff = cutoff.to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        let discarded = deps
            .db
            .discard_stale_pull_merge_publication_and_release(
                &row.id,
                &publication.claim_id,
                &cutoff,
            )
            .await
            .map_err(db_err)?;
        if discarded {
            let _ = deps
                .git
                .discard_prepared_merge(&path, &publication.claim_id)
                .await;
        }
        return Ok(None);
    };
    // Re-read after taking the same lock used by the publisher. If a prior
    // recovery released this claim while we waited, the old saved SHA is no
    // longer authorized to touch the base ref.
    let still_current = deps
        .db
        .find_pull_merge_publication(&row.id)
        .await
        .map_err(db_err)?
        .is_some_and(|current| {
            current.claim_id == publication.claim_id
                && current.merge_sha.as_deref() == Some(merge_sha.as_str())
        });
    if !still_current {
        return Ok(None);
    }
    let current = deps
        .db
        .find_pull_by_id(&row.id)
        .await
        .map_err(db_err)?
        .ok_or_else(|| AppError::new("pull.not_found", "pull request not found"))?;
    if current.state == "merged" {
        let _ = deps
            .db
            .delete_pull_merge_publication(&publication.claim_id)
            .await;
        if merge_sha != publication.base_sha {
            let _ = deps
                .git
                .discard_prepared_merge(&path, &publication.claim_id)
                .await;
        }
        return Ok(Some(current.merge_commit_sha.unwrap_or(merge_sha)));
    }

    let Some(base_tip) = deps
        .git
        .branch_tip(&path, &publication.base_ref)
        .await
        .map_err(|error| {
            AppError::new(
                "pull.merge_failed",
                format!("base branch lookup failed: {error}"),
            )
        })?
    else {
        // A missing branch is a recoverable terminal condition, unlike an
        // inability to inspect the repository: clear the abandoned claim so
        // subsequent pull edits and merges are not blocked.
        let released = deps
            .db
            .discard_pull_merge_publication_and_release(&row.id, &publication.claim_id)
            .await
            .map_err(db_err)?;
        if released {
            let _ = deps
                .git
                .discard_prepared_merge(&path, &publication.claim_id)
                .await;
        }
        return Ok(None);
    };
    // A no-op candidate (`merge_sha == base_sha`) has no commit to find on
    // the base — SHA equality cannot prove it passed the publish gate, so
    // it is never "already published" here. It re-enters the gate checks
    // below and republishes (a no-op push is harmless) before finalizing.
    // Distinct candidates still recover by ancestry: a saved merge that is
    // already an ancestor of the base tip landed.
    let already_published = merge_sha != publication.base_sha
        && deps
            .git
            .is_ancestor(&path, &merge_sha, &base_tip)
            .await
            .map_err(|error| {
                AppError::new(
                    "pull.merge_failed",
                    format!("publication check failed: {error}"),
                )
            })?;
    if !already_published {
        if base_tip != publication.base_sha {
            let released = deps
                .db
                .discard_pull_merge_publication_and_release(&row.id, &publication.claim_id)
                .await
                .map_err(db_err)?;
            if released {
                let _ = deps
                    .git
                    .discard_prepared_merge(&path, &publication.claim_id)
                    .await;
            }
            return Ok(None);
        }
        let method = MergeMethod::parse(&publication.merge_method).map_err(|error| {
            AppError::new(
                "pull.merge_failed",
                format!("invalid saved merge method: {error}"),
            )
        })?;
        if !recovery_gate_passes(deps, &current, &publication, method, &base_tip).await? {
            let released = deps
                .db
                .discard_pull_merge_publication_and_release(&row.id, &publication.claim_id)
                .await
                .map_err(db_err)?;
            if released {
                let _ = deps
                    .git
                    .discard_prepared_merge(&path, &publication.claim_id)
                    .await;
            }
            return Ok(None);
        }
        if !publication_claim_matches(deps, &row.id, &publication.claim_id, &merge_sha).await? {
            return Ok(None);
        }
        // Same rule as the fresh path: the source ref may have moved while
        // the claim blocked the database head update, leaving the saved
        // candidate stale. An unresolvable lookup is unknown — release the
        // claim like any other gate miss rather than publish a stale head.
        let live_head = live_source_head(deps, scope, &publication).await?;
        if live_head.as_deref() != Some(publication.head_sha.as_str()) {
            let released = deps
                .db
                .discard_pull_merge_publication_and_release(&row.id, &publication.claim_id)
                .await
                .map_err(db_err)?;
            if released {
                let _ = deps
                    .git
                    .discard_prepared_merge(&path, &publication.claim_id)
                    .await;
            }
            return Ok(None);
        }
        // Branch protection is not serialized by the publication lock, so
        // the gate check above can be stale by the time the push runs —
        // re-read the effective rule and actor eligibility immediately
        // before publishing, same as the fresh path in
        // `publish_saved_merge_if_claimed`.
        let protection = crate::protection::effective_for_branch(
            &deps.db,
            &publication.repository_id,
            &publication.base_ref,
        )
        .await?;
        if protection.required_merge_queue
            || !merge_actor_eligible(deps, &publication.merged_by).await?
        {
            let released = deps
                .db
                .discard_pull_merge_publication_and_release(&row.id, &publication.claim_id)
                .await
                .map_err(db_err)?;
            if released {
                let _ = deps
                    .git
                    .discard_prepared_merge(&path, &publication.claim_id)
                    .await;
            }
            return Ok(None);
        }
        if !allow_publish {
            // Retire-only pass: every gate check passed, so the claim is
            // still valid — leave it for its rightful caller.
            return Ok(None);
        }
        if let Err(error) = deps
            .git
            .publish_prepared_merge_at_base(
                &path,
                &publication.base_ref,
                &publication.base_sha,
                &merge_sha,
                &publication.claim_id,
            )
            .await
        {
            match deps
                .git
                .branch_tip(&path, &publication.base_ref)
                .await
                .map_err(|lookup_error| {
                    AppError::new(
                        "pull.merge_failed",
                        format!(
                            "merge publication recovery failed ({error}); base lookup failed: {lookup_error}"
                        ),
                    )
                })? {
                None => {
                    let released = deps
                        .db
                        .discard_pull_merge_publication_and_release(
                            &row.id,
                            &publication.claim_id,
                        )
                        .await
                        .map_err(db_err)?;
                    if released {
                        let _ = deps
                            .git
                            .discard_prepared_merge(&path, &publication.claim_id)
                            .await;
                    }
                    return Ok(None);
                }
                Some(actual_base) => {
                    if merge_sha == publication.base_sha {
                        // No-op candidate: the prepared result IS the base
                        // tip, so an unchanged base cannot prove the publish
                        // gate accepted it — same rule as the fresh path.
                        // Propagate the error; the retained claim goes
                        // through recovery again, which re-validates the
                        // gate before retrying.
                        return Err(AppError::new(
                            "pull.merge_failed",
                            format!("merge publication recovery failed: {error}"),
                        ));
                    }
                    let published = deps
                        .git
                        .is_ancestor(&path, &merge_sha, &actual_base)
                        .await
                        .map_err(|lookup_error| {
                            AppError::new(
                                "pull.merge_failed",
                                format!(
                                    "merge publication recovery failed ({error}); ancestry check failed: {lookup_error}"
                                ),
                            )
                        })?;
                    if !published {
                        return Err(AppError::new(
                            "pull.merge_failed",
                            format!("merge publication recovery failed: {error}"),
                        ));
                    }
                }
            }
        }
    }
    // The fence stays held through the claimed merge record — see
    // `finalize_publication`; it is dropped before event fan-out.
    finalize_publication(deps, scope, row, &publication, _publication_lock)
        .await
        .map(Some)
}

/// Full merge-gate re-evaluation for a saved publication, always run under
/// the publication lock. `Ok(Some(expected_base))` means every check passed
/// and the gate produced a base expectation; `Ok(None)` is a soft miss
/// (state, policy, or gate failure) the caller treats as "do not publish";
/// `Err` is infrastructure.
async fn publication_gate_base(
    deps: &MqDeps,
    pull: &PullRow,
    publication: &PullMergePublicationRow,
    method: MergeMethod,
) -> Result<Option<String>, AppError> {
    if pull.state != "open"
        || pull.draft
        || pull.head_sha != publication.head_sha
        || pull.base_ref != publication.base_ref
        // The saved arm's method/actor match applies only to publications
        // claimed through auto-merge — a manual merge may legitimately use
        // a different method/actor while someone else's arm is set.
        || (publication.auto_merge
            && pull.auto_merge_method.as_deref().is_some_and(|armed| {
                armed != publication.merge_method
                    || pull.auto_merge_set_by.as_deref()
                        != Some(publication.merged_by.as_str())
            }))
    {
        return Ok(None);
    }
    let repository = deps
        .db
        .find_repository_by_id(&pull.repo_id)
        .await
        .map_err(db_err)?
        .ok_or_else(|| AppError::new("repo.not_found", "repository not found"))?;
    if repository.archived {
        return Ok(None);
    }
    let owner_ref = crate::repo::owner_ref_for_repo(&deps.db, &repository)
        .await
        .map_err(|error| AppError::new("repo.internal", error))?
        .ok_or_else(|| AppError::new("repo.internal", "repository owner missing"))?;
    // Suspending an account revokes its sessions but not the personal-owner
    // capability `effective_capability` derives from the saved actor id.
    // This gate only guards unpublished retries; an already-landed merge is
    // recorded regardless.
    if !merge_actor_eligible(deps, &publication.merged_by).await? {
        return Ok(None);
    }
    let capability = crate::repo::effective_capability(
        &deps.db,
        Some(&publication.merged_by),
        &repository,
        &owner_ref,
    )
    .await
    .map_err(|error| AppError::new("repo.internal", error))?;
    if !crate::repo::meets(capability, crate::repo::Capability::Write) {
        return Ok(None);
    }
    let accessible = crate::repo::AccessibleRepo {
        row: repository,
        owner_username: owner_ref.slug().to_string(),
        capability,
    };
    let settings = deps
        .db
        .get_repo_merge_settings(&accessible.row.id)
        .await
        .map_err(db_err)?;
    if !method_enabled(&settings, method) {
        return Ok(None);
    }
    let protection =
        crate::protection::effective_for_branch(&deps.db, &accessible.row.id, &pull.base_ref)
            .await?;
    if protection.required_merge_queue {
        return Ok(None);
    }
    match crate::pull::merge_ops::evaluate_merge_gate(
        &deps.db,
        deps.git.as_ref(),
        &deps.repos_dir,
        &accessible,
        &protection,
        pull,
        Some(method.as_str().to_owned()),
    )
    .await
    {
        Ok(expected_base) => Ok(Some(expected_base)),
        Err(error)
            if matches!(
                error.code.as_str(),
                "pull.merge_blocked" | "pull.merge_disabled" | "pull.merge_queue_required"
            ) =>
        {
            Ok(None)
        }
        Err(error) => Err(error),
    }
}

async fn recovery_gate_passes(
    deps: &MqDeps,
    pull: &PullRow,
    publication: &PullMergePublicationRow,
    method: MergeMethod,
    base_tip: &str,
) -> Result<bool, AppError> {
    Ok(publication_gate_base(deps, pull, publication, method)
        .await?
        .is_some_and(|expected| expected == base_tip && expected == publication.base_sha))
}

async fn prepare_with_lease(
    deps: &MqDeps,
    path: &std::path::Path,
    row: &PullRow,
    claim_id: &str,
    base_sha: &str,
    commit_message: &str,
    method: MergeMethod,
) -> Result<String, AppError> {
    let preparation = deps.git.prepare_merge_at_base(
        path,
        &row.base_ref,
        base_sha,
        &row.head_sha,
        commit_message,
        method.as_str(),
        claim_id,
    );
    tokio::pin!(preparation);
    let mut heartbeat = tokio::time::interval(std::time::Duration::from_secs(60));
    loop {
        tokio::select! {
            result = &mut preparation => {
                return result.map_err(|error| {
                    let message = error.to_string();
                    if message.to_lowercase().contains("conflict") {
                        AppError::new("pull.merge_conflict", "merge conflict")
                    } else if message.to_lowercase().contains("no changes to squash") {
                        AppError::new("pull.empty_squash", "pull request contains no changes to merge")
                    } else {
                        AppError::new("pull.merge_failed", format!("merge failed: {error}"))
                    }
                });
            }
            _ = heartbeat.tick() => {
                let touched = deps
                    .db
                    .touch_pull_merge_publication(&row.id, claim_id)
                    .await
                    .map_err(db_err)?;
                if !touched {
                    return Err(AppError::new("pull.invalid_state", "merge publication claim was lost during preparation"));
                }
            }
        }
    }
}

/// Record the merge and replay the post-merge fan-out. `publication_lock`
/// is the fence the publisher held through the Git push — it stays held
/// across [`Database::mark_claimed_pull_merged`] so a rejected attempt's
/// claim cleanup cannot interleave between an accepted publish and the
/// merge record, and is dropped before the event fan-out.
async fn finalize_publication(
    deps: &MqDeps,
    scope: &QueueScope,
    row: &PullRow,
    publication: &PullMergePublicationRow,
    publication_lock: Box<dyn oxidean_git::backend::MergePublicationLock>,
) -> Result<String, AppError> {
    let sha = publication
        .merge_sha
        .as_deref()
        .ok_or_else(|| AppError::new("pull.merge_failed", "prepared merge SHA is missing"))?;
    let marked = deps
        .db
        .mark_claimed_pull_merged(
            &row.id,
            &publication.head_sha,
            &publication.merged_by,
            sha,
            &publication.merge_method,
            &publication.merged_at,
            &publication.claim_id,
        )
        .await
        .map_err(db_err)?;
    if !marked {
        let current = deps
            .db
            .find_pull_by_id(&row.id)
            .await
            .map_err(db_err)?
            .ok_or_else(|| AppError::new("pull.not_found", "pull request not found"))?;
        if current.state == "merged" {
            let _ = deps
                .db
                .delete_pull_merge_publication(&publication.claim_id)
                .await;
            if sha != publication.base_sha {
                let path = bare_repo_path(&deps.repos_dir, &scope.owner, &scope.name)?;
                let _ = deps
                    .git
                    .discard_prepared_merge(&path, &publication.claim_id)
                    .await;
            }
            return Ok(current.merge_commit_sha.unwrap_or_else(|| sha.to_string()));
        }
        return Err(AppError::new(
            "pull.invalid_state",
            "pull request changed state before the merge was recorded",
        ));
    }
    if let Err(error) = deps
        .db
        .delete_pull_merge_publication(&publication.claim_id)
        .await
    {
        tracing::warn!(pull = %row.id, error = %error, "failed to remove finalized merge publication record");
    }
    let path = bare_repo_path(&deps.repos_dir, &scope.owner, &scope.name)?;
    if sha != publication.base_sha {
        if let Err(error) = deps
            .git
            .discard_prepared_merge(&path, &publication.claim_id)
            .await
        {
            tracing::warn!(pull = %row.id, error = %error, "failed to remove prepared merge ref");
        }
    }
    // The merge is recorded — release the publication fence before the
    // event fan-out so queue resolution and webhook dispatch never wait
    // on it.
    drop(publication_lock);

    refs::sync_merge_ref(
        deps.git.as_ref(),
        &deps.repos_dir,
        &scope.owner,
        &scope.name,
        row.number,
        sha,
    )
    .await;
    let merge_subject = publication
        .commit_message
        .lines()
        .next()
        .unwrap_or("")
        .trim();
    crate::repo::record_pr_merge(
        &deps.db,
        &scope.repo_id,
        &publication.merged_by,
        &publication.base_ref,
        sha,
        row.number,
        if merge_subject.is_empty() {
            None
        } else {
            Some(merge_subject)
        },
    )
    .await;
    crate::repo::record_authored_merge(
        &deps.db,
        deps.git.clone(),
        path.clone(),
        &scope.repo_id,
        &publication.base_ref,
        sha,
        Some(&publication.base_sha),
    )
    .await;
    notify_mirror_after_local_mutation(
        deps.db.clone(),
        deps.git.clone(),
        deps.repos_dir.clone(),
        scope.repo_id.clone(),
    );
    if let Err(error) = refresh_repo_size_bytes(&deps.db, &scope.repo_id, &path).await {
        tracing::warn!(error = %error, "refresh repo size_bytes failed");
    }

    if publication.base_ref == scope.default_branch {
        let mut close_refs = closing_refs::closing_refs(&row.body);
        if publication.merge_method != "rebase" {
            close_refs.extend(closing_refs::closing_refs(&publication.commit_message));
        }
        let mut seen = std::collections::HashSet::new();
        close_refs.retain(|reference| {
            seen.insert((
                reference
                    .repo
                    .as_ref()
                    .map(|(owner, name)| (owner.to_lowercase(), name.to_lowercase())),
                reference.number,
            ))
        });
        for reference in close_refs {
            let same_repo = match &reference.repo {
                None => true,
                Some((owner, name)) => {
                    owner.eq_ignore_ascii_case(&scope.owner)
                        && name.eq_ignore_ascii_case(&scope.name)
                }
            };
            if !same_repo {
                continue;
            }
            if let Ok(Some(issue)) = deps
                .db
                .find_issue_by_repo_number(&scope.repo_id, reference.number)
                .await
            {
                if issue.state == "open" {
                    let _ = deps.db.close_issue(&issue.id, &publication.merged_by).await;
                }
            }
        }
    }

    let source_branch_deleted = if publication.delete_branch && row.head_repo_id == row.repo_id {
        match deps
            .git
            .branch_delete_if_matches(&path, &row.head_ref, &publication.head_sha)
            .await
        {
            Ok(()) => true,
            Err(error) => {
                tracing::debug!(
                    pull = %row.id,
                    head_ref = %row.head_ref,
                    error = %error,
                    "source branch was not deleted because it moved or could not be updated"
                );
                false
            }
        }
    } else {
        false
    };
    if source_branch_deleted {
        let payload = dispatch::ref_event_payload(
            "delete",
            &row.head_ref,
            "branch",
            &scope.default_branch,
            &scope.description,
            &scope.owner,
            &scope.name,
            &scope.repo_id,
            &publication.actor_login,
            &publication.merged_by,
        );
        dispatch::emit(
            &deps.db,
            &scope.repo_id,
            "delete",
            "",
            payload,
            &deps.env_name,
        )
        .await;
    }

    let updated = deps
        .db
        .find_pull_by_id(&row.id)
        .await
        .map_err(db_err)?
        .ok_or_else(|| AppError::new("pull.internal", "pull missing after merge"))?;
    emit_pull_event_db(
        &deps.db,
        &scope.owner,
        &scope.name,
        &scope.repo_id,
        &updated,
        "closed",
        &publication.actor_login,
        &publication.merged_by,
        true,
        &deps.env_name,
        None,
    )
    .await;
    let (head_owner, head_name) = if updated.head_repo_id == updated.repo_id {
        (scope.owner.clone(), scope.name.clone())
    } else {
        repo_coords(&deps.db, &updated.head_repo_id)
            .await
            .map(|coordinates| (coordinates.owner, coordinates.name))
            .unwrap_or_else(|| (scope.owner.clone(), scope.name.clone()))
    };
    notify_actions_for_pull(
        &deps.db,
        deps.git.as_ref(),
        &deps.repos_dir,
        &updated,
        &scope.owner,
        &scope.name,
        &head_owner,
        &head_name,
        Some(&publication.merged_by),
        deps.job_token_actor,
        crate::actions::PullRequestAction::Closed,
        true,
    )
    .await;
    let subject = notify::subject_for_pull(&updated);
    let recipients = notify::pull_participant_ids(&deps.db, &updated.id, &updated.author_id).await;
    notify::fanout_activity(
        &deps.db,
        &publication.merged_by,
        recipients,
        "pr_merged",
        &subject,
    )
    .await;
    Ok(sha.to_string())
}
