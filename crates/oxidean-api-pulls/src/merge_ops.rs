//! `pull.files` / `pull.commits` / `pull.merge` / `repo.mergeSettings.*`
//! handlers. Merge-gate evaluation lives in `oxidean_api_core::pull::merge_ops` (#162).

use oxidean_api_core::auth::gate::require_verified;
use oxidean_api_core::git::bare_repo_path;
use oxidean_api_core::protection::effective_for_branch;
use oxidean_api_core::pull::acl;
use oxidean_api_core::pull::merge_ops::evaluate_merge_gate;
use oxidean_api_core::pull::{db_err, load_pull_in_repo, to_public};
use oxidean_api_core::repo::AccessibleRepo;
use oxidean_api_core::rpc::RpcCtx;
use oxidean_core::{
    AppError, MergeMethod, MergePullRequest, MergePullResponse, PullCommitSummary,
    PullCommitsResponse, PullDiffFile, PullFilesResponse, PullRefRequest, RepoGetRequest,
    RepoMergeSettings, UpdateRepoMergeSettingsRequest,
};
use oxidean_db::pull_merge_publications::PullMergePublicationRow;
use oxidean_db::PullRow;

/// Well-known empty-tree object — the diff base for root-commit scopes.
const EMPTY_TREE_SHA: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

/// Rebuild the commit message `pending_publication` stores for this
/// request — used to tell whether a pending publication is the same merge
/// operation.
fn expected_commit_message(row: &PullRow, req: &MergePullRequest) -> String {
    let title = req
        .commit_title
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(row.title.as_str());
    match req
        .commit_message
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        Some(body) => format!("{title}\n\n{body}"),
        None => title.to_string(),
    }
}

/// True when the pending publication is the same merge this request asks
/// for — same head/base, method, commit message, and branch deletion, and
/// claimed manually (an auto-merge publication belongs to its enabler).
fn pending_publication_matches(
    publication: &PullMergePublicationRow,
    row: &PullRow,
    req: &MergePullRequest,
) -> bool {
    !publication.auto_merge
        && publication.pull_id == row.id
        && publication.head_sha == row.head_sha
        && publication.base_ref == row.base_ref
        && publication.merge_method == req.method.as_str()
        && publication.delete_branch == req.delete_branch.unwrap_or(false)
        && publication.commit_message == expected_commit_message(row, req)
}

/// True only when recovery would republish the saved merge — the candidate
/// is unpublished AND the base still sits at the publication's captured
/// base, so it has not gone obsolete. An obsolete candidate (base advanced
/// without it) or an already-landed one must reach recovery first: recovery
/// retires the former and finalizes the latter regardless of this request's
/// options. A no-op candidate (`merge_sha == base_sha`) cannot prove
/// publication by ancestry, but recovery still republishes and finalizes it
/// under the saved options — so a differently shaped request must be blocked
/// the same way. Lookup failures return `false` so recovery keeps its
/// existing error handling.
async fn saved_merge_needs_republish(
    ctx: &RpcCtx,
    accessible: &AccessibleRepo,
    publication: &PullMergePublicationRow,
) -> bool {
    let Some(merge_sha) = publication.merge_sha.as_deref() else {
        return false;
    };
    let Ok(bare) = bare_repo_path(
        &ctx.repos_dir,
        &accessible.owner_username,
        &accessible.row.name,
    ) else {
        return false;
    };
    let Ok(Some(base_tip)) = ctx.git.branch_tip(&bare, &publication.base_ref).await else {
        return false;
    };
    if base_tip != publication.base_sha {
        return false;
    }
    if merge_sha == publication.base_sha {
        // No-op candidate: ancestry cannot distinguish published from
        // unpublished (the merge IS the base tip), but the publication row
        // only exists until finalize runs — recovery will republish and
        // finalize under the saved options, so this request must not slip
        // past with different options (e.g. `delete_branch`).
        return true;
    }
    match ctx.git.is_ancestor(&bare, merge_sha, &base_tip).await {
        Ok(ancestor) => !ancestor,
        Err(_) => false,
    }
}

/// `pull.files` — Read+ unified diff base...head (PR-02).
pub async fn files(ctx: &RpcCtx, input: serde_json::Value) -> Result<PullFilesResponse, AppError> {
    let req: oxidean_core::PullFilesRequest = serde_json::from_value(input)
        .map_err(|e| AppError::new("rpc.bad_input", format!("invalid pull.files input: {e}")))?;
    let accessible = acl::resolve_for_read(ctx, &req.owner, &req.name).await?;
    let row = load_pull_in_repo(ctx, &accessible.row.id, req.number).await?;
    let path = bare_repo_path(
        &ctx.repos_dir,
        &accessible.owner_username,
        &accessible.row.name,
    )?;
    if row.head_repo_id != row.repo_id {
        let head_repo = ctx
            .db
            .find_repository_by_id(&row.head_repo_id)
            .await
            .map_err(db_err)?
            .ok_or_else(|| AppError::new("pull.internal", "head repo missing"))?;
        let head_owner = match head_repo.owner_type.as_str() {
            "org" => ctx
                .db
                .find_organization_by_id(&head_repo.owner_id)
                .await
                .map_err(db_err)?
                .map(|o| o.slug)
                .unwrap_or_default(),
            _ => ctx
                .db
                .find_user_by_id(&head_repo.owner_id)
                .await
                .map_err(db_err)?
                .map(|u| u.username)
                .unwrap_or_default(),
        };
        let head_path = bare_repo_path(&ctx.repos_dir, &head_owner, &head_repo.name)?;
        let _ = ctx
            .git
            .fetch_ref_from(&path, &head_path, &row.head_sha)
            .await;
        // A scoped diff may name head-side objects not reachable from the
        // pull head (fork side-branch tips); fetch them explicitly. Base-repo
        // commits that don't exist on the fork fail here harmlessly — the
        // diff below resolves them locally.
        for scoped in [
            req.sha.as_deref(),
            req.base_sha.as_deref(),
            req.head_sha.as_deref(),
        ]
        .into_iter()
        .flatten()
        {
            let _ = ctx.git.fetch_ref_from(&path, &head_path, scoped).await;
        }
    }
    // Scoped diff resolution (per-commit / range / since-last-review). The
    // default is the pull's full base...head; exactly one scope form applies.
    let sha = req.sha.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let base_sha = req
        .base_sha
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let head_sha = req
        .head_sha
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let since_review = req.since_review.unwrap_or(false);
    let (base, head): (String, String) = match (sha, base_sha, head_sha, since_review) {
        (Some(s), None, None, false) => {
            // Root commits have no parent — diff against the empty tree
            // (diff_opts peels non-commit tips via ^{tree}).
            let parent = ctx
                .git
                .cat_commit(&path, s)
                .await
                .map_err(|e| AppError::new("pull.diff_failed", format!("diff failed: {e}")))?
                .parents
                .into_iter()
                .next()
                .unwrap_or_else(|| EMPTY_TREE_SHA.to_string());
            (parent, s.to_string())
        }
        (None, Some(b), Some(h), false) => (b.to_string(), h.to_string()),
        (None, None, None, true) => {
            let Some(session) = &ctx.session else {
                return Err(AppError::new("auth.unauthenticated", "not authenticated"));
            };
            let reviewed = ctx
                .db
                .latest_review_commit_sha(&row.id, &session.user_id)
                .await
                .map_err(db_err)?
                .ok_or_else(|| {
                    AppError::new(
                        "pull.no_prior_review",
                        "no submitted review to diff against",
                    )
                })?;
            (reviewed, row.head_sha.clone())
        }
        (None, None, None, false) => (row.base_sha.clone(), row.head_sha.clone()),
        _ => {
            return Err(AppError::new(
                "rpc.bad_input",
                "scope accepts exactly one of sha, base_sha+head_sha, or since_review",
            ));
        }
    };
    let diff = ctx
        .git
        .diff_opts(
            &path,
            &base,
            &head,
            &oxidean_git::DiffOpts {
                ignore_whitespace: req.w.unwrap_or(false),
                context_lines: req.context.map(|n| n.min(20)),
            },
        )
        .await
        .map_err(|e| AppError::new("pull.diff_failed", format!("diff failed: {e}")))?;
    Ok(PullFilesResponse {
        empty: diff.empty,
        files: diff
            .files
            .into_iter()
            .map(|f| PullDiffFile {
                path: f.path,
                status: f.status,
                patch: f.patch,
            })
            .collect(),
    })
}

/// `pull.commits` — Read+.
pub async fn commits(
    ctx: &RpcCtx,
    input: serde_json::Value,
) -> Result<PullCommitsResponse, AppError> {
    let req: PullRefRequest = serde_json::from_value(input)
        .map_err(|e| AppError::new("rpc.bad_input", format!("invalid pull.commits input: {e}")))?;
    let accessible = acl::resolve_for_read(ctx, &req.owner, &req.name).await?;
    let row = load_pull_in_repo(ctx, &accessible.row.id, req.number).await?;
    let path = bare_repo_path(
        &ctx.repos_dir,
        &accessible.owner_username,
        &accessible.row.name,
    )?;
    // Fork heads live in the head repo — pull the head objects into the base
    // bare repo so the base..head range resolves (same as pull.files/merge).
    oxidean_api_core::pull::ensure_head_objects_in_base(
        &ctx.db,
        ctx.git.as_ref(),
        &ctx.repos_dir,
        &path,
        &row,
    )
    .await?;
    // The PR commit set is base..head — plain `git log head` would list up to
    // 100 ancestors including commits already on the base branch.
    let summaries = ctx
        .git
        .log_range(&path, &row.base_sha, &row.head_sha, 0, 100, None, None)
        .await
        .map_err(|e| AppError::new("pull.commits_failed", format!("log failed: {e}")))?;
    let mut emails: Vec<String> = Vec::new();
    for c in &summaries {
        if !c.committer_email.trim().is_empty() {
            emails.push(c.committer_email.clone());
        }
        emails.push(c.author_email.clone());
    }
    // Resolve all committer/author emails once — the same map drives the
    // response rows, the signature keyring, and the verified policy.
    let resolved = oxidean_api_core::repo::author_resolve::resolve_authors_for_emails(
        &ctx.db,
        emails.iter().map(String::as_str),
    )
    .await;
    let keyring =
        oxidean_api_core::repo::signatures::keyring_for_resolved(&ctx.db, &emails, &resolved).await;
    let summaries = if keyring.has_any() {
        ctx.git
            .log_range(
                &path,
                &row.base_sha,
                &row.head_sha,
                0,
                100,
                keyring.allowed_signers.as_deref(),
                keyring.gpg_home.as_deref(),
            )
            .await
            .map_err(|e| AppError::new("pull.commits_failed", format!("log failed: {e}")))?
    } else {
        summaries
    };
    let (any_valid, any_gpg) = oxidean_api_core::repo::signatures::needs_verified_policy(
        summaries
            .iter()
            .map(|c| (&c.signature_status, &c.signature_kind)),
    );
    let policy = if any_valid {
        let uids: Vec<String> = {
            let mut seen = std::collections::HashSet::new();
            resolved
                .values()
                .filter_map(|r| r.user_id.clone())
                .filter(|id| seen.insert(id.clone()))
                .collect()
        };
        oxidean_api_core::repo::signatures::VerifiedPolicy::load(&ctx.db, &uids, any_gpg).await
    } else {
        oxidean_api_core::repo::signatures::VerifiedPolicy::none()
    };
    let mut commits = Vec::with_capacity(summaries.len());
    for c in summaries {
        let r = resolved.get(&c.author_email).cloned().unwrap_or_default();
        let signature_status = policy.status(
            &resolved,
            &c.committer_email,
            &c.author_email,
            &c.signature_status,
            &c.signature_kind,
        );
        commits.push(PullCommitSummary {
            sha: c.sha,
            short_sha: c.short_sha,
            subject: c.subject,
            author_name: c.author_name,
            author_email: c.author_email,
            authored_at: c.authored_at,
            author_user_id: r.user_id,
            author_username: r.username,
            author_avatar_url: r.avatar_url,
            signature_status,
            signature_kind: c.signature_kind,
        });
    }
    Ok(PullCommitsResponse { commits })
}

/// `pull.merge` — Write+ (PR-05 / D-PR-17..23).
pub async fn merge(ctx: &RpcCtx, input: serde_json::Value) -> Result<MergePullResponse, AppError> {
    let user = require_verified(ctx).await?;
    let req: MergePullRequest = serde_json::from_value(input)
        .map_err(|e| AppError::new("rpc.bad_input", format!("invalid pull.merge input: {e}")))?;
    let accessible = acl::resolve_for_write(ctx, &req.owner, &req.name).await?;
    let row = load_pull_in_repo(ctx, &accessible.row.id, req.number).await?;
    let recovery_scope = oxidean_api_core::merge_queue::QueueScope::of(&accessible);
    // A pending publication prepared by an earlier request must not be
    // published and reported as this request's success when the method,
    // message, or branch deletion differ. Finalizing a commit that already
    // landed on the base stays automatic.
    if let Some(publication) = ctx
        .db
        .find_pull_merge_publication(&row.id)
        .await
        .map_err(db_err)?
    {
        if publication.merge_sha.is_some()
            && !pending_publication_matches(&publication, &row, &req)
            && saved_merge_needs_republish(ctx, &accessible, &publication).await
        {
            // A differently shaped request must not be attributed the saved
            // merge's options — but refusing before recovery can wedge the
            // pull when the saved gate has since failed: only a retry with
            // the exact saved options ever reaches recovery. Run a
            // retire-only recovery first: it releases the claim when the
            // gate failed or the candidate went obsolete, but never
            // publishes — a still-valid saved merge stays for its rightful
            // caller.
            if let Some(sha) =
                oxidean_api_core::pull::merge_exec::recover_pending_publication_retire_only(
                    &oxidean_api_core::merge_queue::MqDeps::from_ctx(ctx),
                    &recovery_scope,
                    &row,
                )
                .await?
            {
                let updated = load_pull_in_repo(ctx, &accessible.row.id, req.number).await?;
                let pull = to_public(ctx, &updated).await?;
                return Ok(MergePullResponse {
                    pull,
                    merge_commit_sha: sha,
                });
            }
            // Recovery declined. If the claim was retired the pull can take
            // a fresh merge; a surviving pending publication still blocks
            // differently shaped requests.
            if ctx
                .db
                .find_pull_merge_publication(&row.id)
                .await
                .map_err(db_err)?
                .is_some_and(|current| {
                    current.merge_sha.is_some()
                        && !pending_publication_matches(&current, &row, &req)
                })
            {
                return Err(AppError::new(
                    "pull.merge_in_progress",
                    "a different merge is already prepared for this pull request; retry the original merge request or wait for it to resolve",
                ));
            }
        }
    }
    if let Some(sha) = oxidean_api_core::pull::merge_exec::recover_pending_publication(
        &oxidean_api_core::merge_queue::MqDeps::from_ctx(ctx),
        &recovery_scope,
        &row,
    )
    .await?
    {
        let updated = load_pull_in_repo(ctx, &accessible.row.id, req.number).await?;
        let pull = to_public(ctx, &updated).await?;
        return Ok(MergePullResponse {
            pull,
            merge_commit_sha: sha,
        });
    }
    if row.state != "open" {
        return Err(AppError::new(
            "pull.invalid_state",
            "only open pull requests can be merged",
        ));
    }
    if row.draft {
        return Err(AppError::new(
            "pull.merge_blocked",
            "draft pull requests cannot be merged",
        ));
    }
    let settings = ctx
        .db
        .get_repo_merge_settings(&accessible.row.id)
        .await
        .map_err(db_err)?;
    match req.method {
        MergeMethod::Merge if !settings.allow_merge_commit => {
            return Err(AppError::new(
                "pull.merge_disabled",
                "merge commits are disabled for this repository",
            ));
        }
        MergeMethod::Squash if !settings.allow_squash_merge => {
            return Err(AppError::new(
                "pull.merge_disabled",
                "squash merges are disabled for this repository",
            ));
        }
        MergeMethod::Rebase if !settings.allow_rebase_merge => {
            return Err(AppError::new(
                "pull.merge_disabled",
                "rebase merges are disabled for this repository",
            ));
        }
        _ => {}
    }

    let bare = bare_repo_path(
        &ctx.repos_dir,
        &accessible.owner_username,
        &accessible.row.name,
    )?;
    oxidean_api_core::pull::ensure_head_objects_in_base(
        &ctx.db,
        ctx.git.as_ref(),
        &ctx.repos_dir,
        &bare,
        &row,
    )
    .await?;
    let claim_id = uuid::Uuid::new_v4().to_string();
    let merge_actor = oxidean_api_core::pull::merge_exec::MergeActor {
        id: &user.id,
        login: &user.username,
    };
    let publication = oxidean_api_core::pull::merge_exec::pending_publication(
        &row,
        &recovery_scope,
        oxidean_api_core::pull::merge_exec::PendingPublicationOptions {
            claim_id: &claim_id,
            method: req.method,
            base_sha: &row.base_sha,
            commit_title: req.commit_title.as_deref(),
            commit_message: req.commit_message.as_deref(),
            delete_branch: req.delete_branch.unwrap_or(false),
            auto_merge: false,
            actor: &merge_actor,
        },
    );
    if !ctx
        .db
        .claim_pull_merge_with_publication(
            &row.id,
            &row.head_sha,
            &row.base_ref,
            None,
            None,
            &publication,
        )
        .await
        .map_err(db_err)?
    {
        let current = ctx.db.find_pull_by_id(&row.id).await.map_err(db_err)?;
        let code = current.is_some_and(|current| {
            current.state == "open"
                && current.head_sha == row.head_sha
                && current.base_ref == row.base_ref
                && !current.draft
        });
        return Err(if code {
            AppError::new(
                "pull.merge_in_progress",
                "another merge is already in progress",
            )
        } else {
            AppError::new(
                "pull.invalid_state",
                "pull request changed before merge publication",
            )
        });
    }
    let touched = ctx
        .db
        .touch_pull_merge_publication(&row.id, &claim_id)
        .await;
    match touched {
        Ok(true) => {}
        Ok(false) => {
            return Err(AppError::new(
                "pull.merge_in_progress",
                "merge claim was lost",
            ));
        }
        Err(error) => {
            // The claim committed but never prepared — release it so the
            // pull does not stay claimed until the stale window, then let
            // the queued merge retry. Mirrors the auto-merge caller.
            oxidean_api_core::auto_merge::release_claim_and_retry_queue(
                &oxidean_api_core::merge_queue::MqDeps::from_ctx(ctx),
                &recovery_scope,
                &row,
                &claim_id,
            )
            .await;
            return Err(db_err(error));
        }
    }
    // Recheck settings and the full gate under the claim. From this point,
    // pull state edits and close/disarm lose to this merge publication.
    let gate_result: Result<Option<String>, AppError> = async {
        let current_settings = ctx.db.get_repo_merge_settings(&accessible.row.id).await.map_err(db_err)?;
        if !oxidean_api_core::pull::merge_exec::method_enabled(&current_settings, req.method) {
            return Err(AppError::new("pull.merge_disabled", "the selected merge method is disabled for this repository"));
        }
        let eff = effective_for_branch(&ctx.db, &accessible.row.id, &row.base_ref).await?;
        if eff.required_merge_queue {
            return Err(AppError::new(
                "pull.merge_queue_required",
                "merge queue is required for the base branch — add this pull request to the merge queue instead",
            ));
        }
        if eff.matched {
            evaluate_merge_gate(
                &ctx.db,
                ctx.git.as_ref(),
                &ctx.repos_dir,
                &accessible,
                &eff,
                &row,
                Some(req.method.as_str().to_owned()),
            ).await.map(Some)
        } else {
            Ok(None)
        }
    }.await;
    let expected_base_sha = match gate_result {
        Ok(sha) => sha,
        Err(error) => {
            let released = ctx
                .db
                .discard_pull_merge_publication_and_release(&row.id, &claim_id)
                .await
                .unwrap_or(false);
            if released {
                oxidean_api_core::pull::merge_exec::retry_merge_queue_after_claim_release(
                    &oxidean_api_core::merge_queue::MqDeps::from_ctx(ctx),
                    &row,
                )
                .await;
            }
            return Err(error);
        }
    };

    let touched = ctx
        .db
        .touch_pull_merge_publication(&row.id, &claim_id)
        .await;
    match touched {
        Ok(true) => {}
        Ok(false) => {
            return Err(AppError::new(
                "pull.merge_in_progress",
                "merge claim was lost",
            ));
        }
        Err(error) => {
            // Same unprepared-claim release as the first heartbeat above.
            oxidean_api_core::auto_merge::release_claim_and_retry_queue(
                &oxidean_api_core::merge_queue::MqDeps::from_ctx(ctx),
                &recovery_scope,
                &row,
                &claim_id,
            )
            .await;
            return Err(db_err(error));
        }
    }
    // Shared executor (COL-07): the auto-merge fire path runs the same
    // post-gate merge + fan-out with the enabling user as actor.
    let sha = oxidean_api_core::pull::merge_exec::execute(
        &oxidean_api_core::merge_queue::MqDeps::from_ctx(ctx),
        &oxidean_api_core::merge_queue::QueueScope::of(&accessible),
        &row,
        oxidean_api_core::pull::merge_exec::MergeOptions {
            method: req.method,
            expected_base_sha: expected_base_sha.as_deref(),
            expected_auto_merge_method: None,
            expected_auto_merge_set_by: None,
            merge_claim: Some(&claim_id),
            commit_title: req.commit_title.as_deref(),
            commit_message: req.commit_message.as_deref(),
            delete_branch: req.delete_branch.unwrap_or(false),
        },
        &oxidean_api_core::pull::merge_exec::MergeActor {
            id: &user.id,
            login: &user.username,
        },
    )
    .await?;
    let updated = load_pull_in_repo(ctx, &accessible.row.id, req.number).await?;
    let pull = to_public(ctx, &updated).await?;
    Ok(MergePullResponse {
        pull,
        merge_commit_sha: sha,
    })
}

/// `repo.mergeSettings.get` — repo Read+; NOT gated on the pulls unit so the
/// merge-settings panel in repository settings stays usable while pulls are
/// disabled (COL-13).
pub async fn merge_settings_get(
    ctx: &RpcCtx,
    input: serde_json::Value,
) -> Result<RepoMergeSettings, AppError> {
    let req: RepoGetRequest = serde_json::from_value(input)
        .map_err(|e| AppError::new("rpc.bad_input", format!("invalid merge settings get: {e}")))?;
    let accessible =
        oxidean_api_core::repo::resolve_repo_for_read(ctx, &req.owner, &req.name).await?;
    let s = ctx
        .db
        .get_repo_merge_settings(&accessible.row.id)
        .await
        .map_err(db_err)?;
    Ok(RepoMergeSettings {
        allow_merge_commit: s.allow_merge_commit,
        allow_squash_merge: s.allow_squash_merge,
        allow_rebase_merge: s.allow_rebase_merge,
        allow_auto_merge: s.allow_auto_merge,
    })
}

pub async fn merge_settings_update(
    ctx: &RpcCtx,
    input: serde_json::Value,
) -> Result<RepoMergeSettings, AppError> {
    let _user = require_verified(ctx).await?;
    let req: UpdateRepoMergeSettingsRequest = serde_json::from_value(input).map_err(|e| {
        AppError::new(
            "rpc.bad_input",
            format!("invalid merge settings update: {e}"),
        )
    })?;
    let accessible = acl::resolve_for_admin(ctx, &req.owner, &req.name).await?;
    ctx.db
        .patch_repo_merge_settings(
            &accessible.row.id,
            req.allow_merge_commit,
            req.allow_squash_merge,
            req.allow_rebase_merge,
            req.allow_auto_merge,
        )
        .await
        .map_err(db_err)?;
    oxidean_api_core::auto_merge::maybe_fire_for_repo(
        &oxidean_api_core::merge_queue::MqDeps::from_ctx(ctx),
        &accessible.row.id,
    )
    .await;
    let current = ctx
        .db
        .get_repo_merge_settings(&accessible.row.id)
        .await
        .map_err(db_err)?;
    Ok(RepoMergeSettings {
        allow_merge_commit: current.allow_merge_commit,
        allow_squash_merge: current.allow_squash_merge,
        allow_rebase_merge: current.allow_rebase_merge,
        allow_auto_merge: current.allow_auto_merge,
    })
}
