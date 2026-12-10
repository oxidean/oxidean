//! `pull.*` RPC handlers — get/list/update/close/reopen.
//! `pull.create` + synchronize/enrichment helpers live in
//! `oxidean_api_core::pull` (issue #162).

use oxidean_core::{
    AppError, PullListRequest, PullListResponse, PullPublic, PullRefRequest, UpdatePullRequest,
};

use oxidean_api_core::auth::gate::require_verified;
use oxidean_api_core::git::bare_repo_path;
use oxidean_api_core::notify;
use oxidean_api_core::pull::acl;
use oxidean_api_core::pull::refs;
use oxidean_api_core::pull::{
    db_err, emit_pull_event, latest_unambiguous_reviews_by_author, load_pull_in_repo,
    notify_actions_for_pull, resolve_ref_sha, to_public, to_public_many, validate_body,
    validate_ref_name, validate_title,
};
use oxidean_api_core::rpc::RpcCtx;

/// `pull.get` — Read+.
pub async fn get(ctx: &RpcCtx, input: serde_json::Value) -> Result<PullPublic, AppError> {
    let req: PullRefRequest = serde_json::from_value(input)
        .map_err(|e| AppError::new("rpc.bad_input", format!("invalid pull.get input: {e}")))?;
    let accessible = acl::resolve_for_read(ctx, &req.owner, &req.name).await?;
    let row = load_pull_in_repo(ctx, &accessible.row.id, req.number).await?;
    oxidean_api_core::pull::to_public_with_codeowners_status(ctx, &row).await
}

/// `pull.list` — Read+; default state `open` (D-PR-26).
pub async fn list(ctx: &RpcCtx, input: serde_json::Value) -> Result<PullListResponse, AppError> {
    let req: PullListRequest = serde_json::from_value(input)
        .map_err(|e| AppError::new("rpc.bad_input", format!("invalid pull.list input: {e}")))?;
    let accessible = acl::resolve_for_read(ctx, &req.owner, &req.name).await?;
    let state = req.state.as_deref().unwrap_or("open");
    let state_filter = match state {
        "all" => None,
        "closed" => Some("closed"), // note: merged listed separately via state=merged or all
        "merged" => Some("merged"),
        "open" => Some("open"),
        other => {
            return Err(AppError::new(
                "rpc.bad_input",
                format!("invalid pull state filter: {other}"),
            ));
        }
    };
    let offset = req.offset.unwrap_or(0);
    let limit = req.limit.unwrap_or(25);

    let author_id = resolve_username_filter(ctx, req.author.as_deref()).await?;
    if req
        .author
        .as_deref()
        .map(str::trim)
        .is_some_and(|s| !s.is_empty())
        && author_id.is_none()
    {
        return Ok(PullListResponse {
            pulls: vec![],
            total: 0,
            offset,
            limit,
            pinned: vec![],
        });
    }
    let assignee_id = resolve_username_filter(ctx, req.assignee.as_deref()).await?;
    if req
        .assignee
        .as_deref()
        .map(str::trim)
        .is_some_and(|s| !s.is_empty())
        && assignee_id.is_none()
    {
        return Ok(PullListResponse {
            pulls: vec![],
            total: 0,
            offset,
            limit,
            pinned: vec![],
        });
    }
    let label_filter = req
        .label
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string());
    let review_state = req
        .review_state
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string());
    let q = req
        .q
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string());
    let needs_post_filter = label_filter.is_some()
        || assignee_id.is_some()
        || review_state.is_some()
        || state == "closed"
        || (state == "merged" && author_id.is_some());

    let (rows, total) = if needs_post_filter || author_id.is_some() || q.is_some() {
        // Author/q via DB when possible; closed/label/assignee/review post-filtered (D-PR-26).
        let fetch_limit = if needs_post_filter { 500 } else { limit };
        let fetch_offset = if needs_post_filter { 0 } else { offset };
        let search_state = if matches!(state, "closed" | "merged" | "all") {
            "all"
        } else {
            state
        };
        let (all, _) = ctx
            .db
            .search_pulls_for_repo(
                &accessible.row.id,
                oxidean_db::PullSearchFilters {
                    state: search_state,
                    author_id: author_id.as_deref(),
                    q: q.as_deref(),
                    offset: fetch_offset,
                    limit: fetch_limit,
                },
            )
            .await
            .map_err(db_err)?;
        let mut filtered = all;
        if state == "closed" {
            filtered.retain(|r| r.state == "closed" || r.state == "merged");
        }
        if state == "merged" {
            filtered.retain(|r| r.state == "merged");
        }
        if let Some(ref lid) = label_filter {
            let ids: Vec<String> = filtered.iter().map(|r| r.id.clone()).collect();
            let matching: std::collections::HashSet<String> = ctx
                .db
                .pull_ids_with_label(&ids, lid)
                .await
                .map_err(db_err)?
                .into_iter()
                .collect();
            filtered.retain(|r| matching.contains(&r.id));
        }
        if let Some(ref aid) = assignee_id {
            let ids: Vec<String> = filtered.iter().map(|r| r.id.clone()).collect();
            let matching: std::collections::HashSet<String> = ctx
                .db
                .list_pull_assignees_for_pulls(&ids)
                .await
                .map_err(db_err)?
                .into_iter()
                .filter(|(_, a)| &a.user_id == aid)
                .map(|(pull_id, _)| pull_id)
                .collect();
            filtered.retain(|r| matching.contains(&r.id));
        }
        if let Some(ref rs) = review_state {
            let ids: Vec<String> = filtered.iter().map(|r| r.id.clone()).collect();
            let reviews = ctx.db.list_reviews_for_pulls(&ids).await.map_err(db_err)?;
            let mut by_pull: std::collections::HashMap<&str, Vec<&oxidean_db::PullReviewRow>> =
                std::collections::HashMap::new();
            for r in &reviews {
                by_pull.entry(r.pull_id.as_str()).or_default().push(r);
            }
            filtered.retain(|row| pull_review_state_matches(by_pull.get(row.id.as_str()), rs));
        }
        let total = filtered.len() as i64;
        let page: Vec<_> = if needs_post_filter {
            filtered
                .into_iter()
                .skip(offset as usize)
                .take(limit as usize)
                .collect()
        } else {
            filtered
        };
        (page, total)
    } else {
        ctx.db
            .list_pulls_for_repo(&accessible.row.id, state_filter, offset, limit)
            .await
            .map_err(db_err)?
    };

    let pulls = to_public_many(ctx, &rows).await?;

    // GitHub-style pinned box — only on the unfiltered open first page.
    let pinned = if state == "open"
        && offset == 0
        && author_id.is_none()
        && assignee_id.is_none()
        && label_filter.is_none()
        && review_state.is_none()
        && q.is_none()
    {
        let rows = ctx
            .db
            .list_pinned_pulls(&accessible.row.id)
            .await
            .map_err(db_err)?;
        to_public_many(ctx, &rows).await?
    } else {
        vec![]
    };
    Ok(PullListResponse {
        pulls,
        total,
        offset,
        limit,
        pinned,
    })
}

async fn resolve_username_filter(
    ctx: &RpcCtx,
    raw: Option<&str>,
) -> Result<Option<String>, AppError> {
    let Some(raw) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let username = raw.strip_prefix('@').unwrap_or(raw);
    let user = ctx
        .db
        .find_user_by_username(username)
        .await
        .map_err(db_err)?;
    Ok(user.map(|u| u.id))
}

/// Aggregate a pull's review state from its (already-fetched) reviews and
/// compare against the wanted filter value. Latest review per author wins;
/// `changes_requested` dominates `approved`; no reviews → `review_required`.
fn pull_review_state_matches(
    reviews: Option<&Vec<&oxidean_db::PullReviewRow>>,
    want: &str,
) -> bool {
    let latest = latest_unambiguous_reviews_by_author(reviews.into_iter().flatten().copied());
    let has_changes = latest
        .iter()
        .any(|review| review.state == "changes_requested");
    let has_approved = latest.iter().any(|review| review.state == "approved");
    let actual = if has_changes {
        "changes_requested"
    } else if has_approved {
        "approved"
    } else {
        "review_required"
    };
    actual == want
}

/// `pull.close` — Author or Write+; open → closed (PR-06 / D-PR-29).
pub async fn close(ctx: &RpcCtx, input: serde_json::Value) -> Result<PullPublic, AppError> {
    let user = require_verified(ctx).await?;
    let req: PullRefRequest = serde_json::from_value(input)
        .map_err(|e| AppError::new("rpc.bad_input", format!("invalid pull.close input: {e}")))?;
    let accessible = acl::resolve_for_read(ctx, &req.owner, &req.name).await?;
    let row = load_pull_in_repo(ctx, &accessible.row.id, req.number).await?;
    if !acl::can_edit_pull(&user.id, &row, accessible.capability) {
        return Err(oxidean_api_core::repo::not_found());
    }
    if row.state != "open" {
        return Err(AppError::new(
            "pull.invalid_state",
            "only open pull requests can be closed",
        ));
    }
    let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let closed = ctx
        .db
        .close_pull_and_clear_auto_merge(&row.id, &now, &user.id)
        .await
        .map_err(db_err)?;
    if !closed {
        return Err(AppError::new(
            "pull.invalid_state",
            "only open pull requests can be closed",
        ));
    }
    let updated = load_pull_in_repo(ctx, &accessible.row.id, req.number).await?;
    let subject = notify::subject_for_pull(&updated);
    let recipients = notify::pull_participant_ids(&ctx.db, &updated.id, &updated.author_id).await;
    notify::fanout_activity(&ctx.db, &user.id, recipients, "pr_closed", &subject).await;
    emit_pull_event(
        ctx,
        &accessible,
        &updated,
        "closed",
        &user.username,
        &user.id,
        false,
    )
    .await;
    // Merge queue: closing a queued PR removes it from the train.
    oxidean_api_core::merge_queue::after_pull_closed(
        &oxidean_api_core::merge_queue::MqDeps::from_ctx(ctx),
        &accessible.row.id,
        &updated,
        &user.username,
        &user.id,
    )
    .await;
    to_public(ctx, &updated).await
}

/// `pull.reopen` — Author or Write+; closed → open (not merged) (PR-06 / D-PR-29).
pub async fn reopen(ctx: &RpcCtx, input: serde_json::Value) -> Result<PullPublic, AppError> {
    let user = require_verified(ctx).await?;
    let req: PullRefRequest = serde_json::from_value(input)
        .map_err(|e| AppError::new("rpc.bad_input", format!("invalid pull.reopen input: {e}")))?;
    let accessible = acl::resolve_for_read(ctx, &req.owner, &req.name).await?;
    let row = load_pull_in_repo(ctx, &accessible.row.id, req.number).await?;
    if !acl::can_edit_pull(&user.id, &row, accessible.capability) {
        return Err(oxidean_api_core::repo::not_found());
    }
    if row.state != "closed" {
        return Err(AppError::new(
            "pull.invalid_state",
            "only closed (unmerged) pull requests can be reopened",
        ));
    }
    let reopened = ctx
        .db
        .set_pull_state(&row.id, "open", None, None)
        .await
        .map_err(db_err)?;
    if !reopened {
        return Err(AppError::new(
            "pull.invalid_state",
            "only closed pull requests can be reopened",
        ));
    }
    let updated = load_pull_in_repo(ctx, &accessible.row.id, req.number).await?;
    // API-06: self-heal the pull head ref for PRs opened before the namespace
    // existed (or after a ref write was lost).
    refs::sync_head_ref(
        ctx.git.as_ref(),
        &ctx.repos_dir,
        &ctx.db,
        &accessible.owner_username,
        &accessible.row.name,
        &updated,
    )
    .await;
    let subject = notify::subject_for_pull(&updated);
    let recipients = notify::pull_participant_ids(&ctx.db, &updated.id, &updated.author_id).await;
    notify::fanout_activity(&ctx.db, &user.id, recipients, "pr_reopened", &subject).await;
    emit_pull_event(
        ctx,
        &accessible,
        &updated,
        "reopened",
        &user.username,
        &user.id,
        false,
    )
    .await;
    let (head_owner, head_name) = if updated.head_repo_id == updated.repo_id {
        (
            accessible.owner_username.clone(),
            accessible.row.name.clone(),
        )
    } else if let Ok(Some(head_repo)) = ctx.db.find_repository_by_id(&updated.head_repo_id).await {
        let owner = match head_repo.owner_type.as_str() {
            "org" => ctx
                .db
                .find_organization_by_id(&head_repo.owner_id)
                .await
                .ok()
                .flatten()
                .map(|o| o.slug)
                .unwrap_or_default(),
            _ => ctx
                .db
                .find_user_by_id(&head_repo.owner_id)
                .await
                .ok()
                .flatten()
                .map(|u| u.username)
                .unwrap_or_default(),
        };
        (owner, head_repo.name)
    } else {
        (
            accessible.owner_username.clone(),
            accessible.row.name.clone(),
        )
    };
    notify_actions_for_pull(
        &ctx.db,
        ctx.git.as_ref(),
        &ctx.repos_dir,
        &updated,
        &accessible.owner_username,
        &accessible.row.name,
        &head_owner,
        &head_name,
        Some(&user.id),
        oxidean_api_core::actions::events::rpc_caller_is_job_token(ctx),
        oxidean_api_core::actions::PullRequestAction::Reopened,
        false,
    )
    .await;
    to_public(ctx, &updated).await
}

/// `pull.update` — Author or Write+; title/body/base_ref/draft (D-PR-04 partial / D-PR-29).
pub async fn update(ctx: &RpcCtx, input: serde_json::Value) -> Result<PullPublic, AppError> {
    let user = require_verified(ctx).await?;
    let req: UpdatePullRequest = serde_json::from_value(input)
        .map_err(|e| AppError::new("rpc.bad_input", format!("invalid pull.update input: {e}")))?;
    let accessible = acl::resolve_for_read(ctx, &req.owner, &req.name).await?;
    let row = load_pull_in_repo(ctx, &accessible.row.id, req.number).await?;
    if !acl::can_edit_pull(&user.id, &row, accessible.capability) {
        return Err(oxidean_api_core::repo::not_found());
    }
    if row.state == "merged" {
        return Err(AppError::new(
            "pull.invalid_state",
            "merged pull requests cannot be updated",
        ));
    }
    let title = match req.title.as_deref() {
        Some(t) => validate_title(t)?.to_string(),
        None => row.title.clone(),
    };
    let body = match req.body.as_deref() {
        Some(b) => validate_body(Some(b))?,
        None => row.body.clone(),
    };
    // Explicit draft edits take the publication fence before the transition
    // is decided — a concurrent ready+enqueue must not interleave with a
    // stale draft write.
    let draft_publication_lock = if req.draft.is_some() {
        // The publication fence is keyed by repository id — a rename
        // cannot split it between stale and fresh bare coordinates.
        let fence =
            oxidean_api_core::git::merge_publication_fence_dir(&ctx.repos_dir, &accessible.row.id);
        Some(
            ctx.git
                .lock_merge_publications(&fence)
                .await
                .map_err(|error| {
                    AppError::new(
                        "pull.update_failed",
                        format!("merge queue publication fence failed: {error}"),
                    )
                })?,
        )
    } else {
        None
    };
    // Decide the transition from the draft state committed under the fence,
    // not the pre-lock snapshot.
    let fenced_pull = if draft_publication_lock.is_some() {
        ctx.db.find_pull_by_id(&row.id).await.map_err(db_err)?
    } else {
        None
    };
    let draft_before = fenced_pull
        .as_ref()
        .map(|pull| pull.draft)
        .unwrap_or(row.draft);
    let draft = req.draft.unwrap_or(draft_before);
    let draft_queue_entry_id = if draft && !draft_before {
        ctx.db
            .find_queued_entry_for_pull(&row.id)
            .await
            .map_err(db_err)?
            .map(|entry| entry.id)
    } else {
        None
    };
    // `None` when the request omits `base_ref` — storage then preserves the
    // locked row's base instead of writing back this pre-lock snapshot,
    // which could otherwise undo a concurrent retarget and its disarm.
    let base_update = if let Some(br) = req.base_ref.as_deref() {
        let base_ref = validate_ref_name(br, "base_ref")?;
        let base_sha = resolve_ref_sha(
            ctx,
            &accessible.owner_username,
            &accessible.row.name,
            &base_ref,
        )
        .await?;
        Some((base_ref, base_sha))
    } else {
        None
    };

    // Exact source-branch lookup — the same resolver the synchronize and
    // publication paths use, so a deleted branch cannot resolve through a
    // nested/tag/raw-oid fallback and a qualified `refs/…` head_ref cannot
    // diverge between this write and later syncs.
    let new_head_sha = if row.head_repo_id == row.repo_id {
        oxidean_api_core::pull::resolve_branch_sha_at(
            ctx.git.as_ref(),
            &ctx.repos_dir,
            &accessible.owner_username,
            &accessible.row.name,
            &row.head_ref,
        )
        .await
        .unwrap_or_else(|| row.head_sha.clone())
    } else {
        row.head_sha.clone()
    };
    let head_changed = new_head_sha != row.head_sha;

    let mut auto_merge_disarmed = ctx
        .db
        .update_pull_fields(
            &row.id,
            &title,
            &body,
            req.draft,
            base_update
                .as_ref()
                .map(|(base_ref, base_sha)| (base_ref.as_str(), base_sha.as_str())),
        )
        .await
        .map_err(db_err)?;
    drop(draft_publication_lock);
    let fallback_head_sha = new_head_sha.clone();
    let mut synchronized_head_sha: Option<String> = None;
    if head_changed {
        let gate_result = oxidean_api_core::pull::retry_merge_gate_write(|| async {
            let resolved_head_sha = if row.head_repo_id == row.repo_id {
                // A head ref that vanished after the field commit must
                // not fail the whole update — skip head sync and let the
                // notifications for the committed fields still run.
                oxidean_api_core::pull::resolve_branch_sha_at(
                    ctx.git.as_ref(),
                    &ctx.repos_dir,
                    &accessible.owner_username,
                    &accessible.row.name,
                    &row.head_ref,
                )
                .await
            } else {
                Some(fallback_head_sha.clone())
            };
            let Some(synchronized_head_sha) = resolved_head_sha else {
                return Ok((false, None));
            };
            match ctx
                .db
                .update_pull_head_sha(&row.id, &synchronized_head_sha)
                .await?
            {
                oxidean_db::PullHeadUpdate::Committed { disarmed } => {
                    Ok((disarmed, Some(synchronized_head_sha)))
                }
                // Stored head already equals the resolved tip — no
                // head move committed, so no head-move effects.
                oxidean_db::PullHeadUpdate::Unchanged => Ok((false, None)),
            }
        })
        .await;
        match gate_result {
            Ok((head_auto_merge_disarmed, latest_head_sha)) => {
                auto_merge_disarmed |= head_auto_merge_disarmed;
                synchronized_head_sha = latest_head_sha;
            }
            Err(error) if error == oxidean_api_core::pull::PULL_MERGE_IN_PROGRESS => {
                // Title/body/draft (and possibly base) already committed —
                // do not fail the update for a head refresh blocked by a
                // live merge publication. The detached worker completes
                // the head synchronize once the claim clears; the
                // committed edit still gets its events below.
                if let Some(committed) = ctx.db.find_pull_by_id(&row.id).await.map_err(db_err)? {
                    oxidean_api_core::pull::schedule_head_move_synchronize_retry(
                        ctx.db.clone(),
                        ctx.repos_dir.clone(),
                        committed,
                        accessible.owner_username.clone(),
                        accessible.row.name.clone(),
                        accessible.owner_username.clone(),
                        accessible.row.name.clone(),
                        fallback_head_sha.clone(),
                        user.username.clone(),
                        user.id.clone(),
                        ctx.env_name.clone(),
                        oxidean_api_core::actions::events::rpc_caller_is_job_token(ctx),
                    );
                }
            }
            Err(error) => return Err(db_err(error)),
        }
    }
    let updated = load_pull_in_repo(ctx, &accessible.row.id, req.number).await?;
    if updated.state == "merged" {
        return Err(AppError::new(
            "pull.invalid_state",
            "merged pull requests cannot be updated",
        ));
    }
    let head_changed = head_changed
        && updated.state == "open"
        && synchronized_head_sha.as_deref() == Some(updated.head_sha.as_str());
    let base_changed = updated.base_ref != row.base_ref || updated.base_sha != row.base_sha;
    if head_changed {
        // API-06: refresh refs/pull/{N}/head (same-repo refresh — object present).
        if let Ok(bare) = bare_repo_path(
            &ctx.repos_dir,
            &accessible.owner_username,
            &accessible.row.name,
        ) {
            if let Some(head_sha) = synchronized_head_sha.as_deref() {
                if let Err(e) = ctx
                    .git
                    .update_ref(&bare, &refs::head_ref_name(row.number), head_sha)
                    .await
                {
                    tracing::warn!(error = %e, pull = %row.id, "pull refs: head ref write failed");
                }
            }
        }
    }
    if head_changed || base_changed {
        ctx.db
            .mark_pull_line_comments_outdated(&row.id)
            .await
            .map_err(db_err)?;
    }
    if head_changed {
        // Complete the shared head-move bookkeeping the push synchronize
        // path runs — every successful head writer dismisses stale
        // approvals under the same base-branch protection rule.
        oxidean_api_core::pull::dismiss_stale_approvals(&ctx.db, &updated)
            .await
            .map_err(db_err)?;
    }
    if auto_merge_disarmed {
        let scope = oxidean_api_core::merge_queue::QueueScope::of(&accessible);
        oxidean_api_core::auto_merge::emit_disabled_for_pull(
            &ctx.db,
            ctx.git.as_ref(),
            &ctx.repos_dir,
            &ctx.env_name,
            oxidean_api_core::actions::events::rpc_caller_is_job_token(ctx),
            &scope,
            &updated,
            &user.username,
            &user.id,
        )
        .await;
    }
    if updated.draft && !draft_before {
        let deps = oxidean_api_core::merge_queue::MqDeps::from_ctx(ctx);
        let scope = oxidean_api_core::merge_queue::QueueScope::of(&accessible);
        if let Some(entry_id) = draft_queue_entry_id.as_deref() {
            oxidean_api_core::merge_queue::dequeue_entry_for_draft_transition(
                &deps,
                &accessible.row.id,
                &updated,
                entry_id,
                &user.username,
                &user.id,
            )
            .await;
        }
        if let Err(error) =
            oxidean_api_core::merge_queue::form_group(&deps, &scope, &updated.base_ref, None).await
        {
            tracing::warn!(error = %error.message, pull = %updated.id, "merge queue re-form after draft change failed");
        }
    }
    if head_changed || base_changed {
        if let Err(error) = oxidean_api_core::pull::refresh_codeowners_review_requests(
            &ctx.db,
            ctx.git.as_ref(),
            &ctx.repos_dir,
            &accessible.row,
            &accessible.owner_username,
            &updated,
            &user.id,
        )
        .await
        {
            tracing::warn!(error = %error, pull = %updated.id, "CODEOWNERS review request refresh failed");
        }
    }
    // Merge queue: a head move or base retarget removes the PR from its
    // train — the queued commit/branch is stale.
    if head_changed || base_changed {
        let reason = if head_changed {
            "head_changed"
        } else {
            "base_changed"
        };
        let deps = oxidean_api_core::merge_queue::MqDeps::from_ctx(ctx);
        if head_changed {
            oxidean_api_core::merge_queue::after_pull_head_moved(
                &deps,
                &accessible.row.id,
                &updated,
                &user.username,
                &user.id,
            )
            .await;
        } else {
            oxidean_api_core::merge_queue::dequeue_entry_for_pull(
                &deps,
                &accessible.row.id,
                &updated,
                reason,
                &user.username,
                &user.id,
            )
            .await;
        }
    }
    // The event's `base_sha` feeds `pull_request_target` workflow
    // discovery — refresh the stored base tip first so a base that
    // advanced since the last sync cannot leak a stale SHA into the
    // dispatch. The guarded write preserves a concurrent retarget; when
    // the base has not moved this is a no-op and dispatch is unchanged.
    let event_pull = match oxidean_api_core::pull::resolve_branch_sha_at(
        ctx.git.as_ref(),
        &ctx.repos_dir,
        &accessible.owner_username,
        &accessible.row.name,
        &updated.base_ref,
    )
    .await
    {
        Some(base_tip) if base_tip != updated.base_sha => {
            if ctx
                .db
                .update_pull_base_sha_if_ref(&updated.id, &updated.base_ref, &base_tip)
                .await
                .map_err(db_err)?
            {
                let mut refreshed = updated.clone();
                refreshed.base_sha = base_tip;
                refreshed
            } else {
                // The guarded write refused — a concurrent retarget or a
                // merge claim owns the row now; re-read so the event
                // carries the committed base, not this snapshot.
                ctx.db
                    .find_pull_by_id(&updated.id)
                    .await
                    .map_err(db_err)?
                    .unwrap_or_else(|| updated.clone())
            }
        }
        _ => updated.clone(),
    };
    let action = if head_changed {
        "synchronize"
    } else {
        "edited"
    };
    emit_pull_event(
        ctx,
        &accessible,
        &event_pull,
        action,
        &user.username,
        &user.id,
        false,
    )
    .await;
    if head_changed {
        // `pull_request: synchronize` for Actions — same notify the push
        // synchronize path emits, so a head move via `pull.update` cannot
        // leave required synchronize checks unstarted.
        notify_actions_for_pull(
            &ctx.db,
            ctx.git.as_ref(),
            &ctx.repos_dir,
            &event_pull,
            &accessible.owner_username,
            &accessible.row.name,
            &accessible.owner_username,
            &accessible.row.name,
            Some(&user.id),
            oxidean_api_core::actions::events::rpc_caller_is_job_token(ctx),
            oxidean_api_core::actions::PullRequestAction::Synchronize,
            false,
        )
        .await;
    }
    // COL-07: a draft→ready flip (or any edit) may open the gate for an
    // armed pull — re-evaluate and merge if it now passes.
    {
        let deps = oxidean_api_core::merge_queue::MqDeps::from_ctx(ctx);
        let scope = oxidean_api_core::merge_queue::QueueScope::of(&accessible);
        if let Err(e) = oxidean_api_core::auto_merge::maybe_fire_pull(&deps, &scope, &updated).await
        {
            tracing::warn!(pull = %updated.id, error = %e.message, "auto-merge fire failed");
        }
    }
    let current = load_pull_in_repo(ctx, &accessible.row.id, req.number).await?;
    to_public(ctx, &current).await
}

/// `pull.pin` — Write+; add to the repo's pinned box (≤`MAX_PINNED_PULLS`).
/// Idempotent — pinning an already-pinned pull returns it unchanged.
pub async fn pin(ctx: &RpcCtx, input: serde_json::Value) -> Result<PullPublic, AppError> {
    let _user = require_verified(ctx).await?;
    let req: PullRefRequest = serde_json::from_value(input)
        .map_err(|e| AppError::new("rpc.bad_input", format!("invalid pull.pin input: {e}")))?;
    // Maintainer-only action — `can_edit_pull`'s author ladder does not apply.
    let accessible = acl::resolve_for_write(ctx, &req.owner, &req.name).await?;
    let row = load_pull_in_repo(ctx, &accessible.row.id, req.number).await?;
    if row.pinned_position.is_none() {
        ctx.db
            .pin_pull(
                &accessible.row.id,
                &row.id,
                oxidean_core::MAX_PINNED_PULLS as i64,
            )
            .await
            .map_err(|e| {
                if e == oxidean_db::pulls::PULL_TOO_MANY_PINS {
                    AppError::new(
                        "pull.too_many_pins",
                        format!(
                            "at most {} pull requests can be pinned",
                            oxidean_core::MAX_PINNED_PULLS
                        ),
                    )
                } else {
                    db_err(e)
                }
            })?;
    }
    let updated = load_pull_in_repo(ctx, &accessible.row.id, req.number).await?;
    to_public(ctx, &updated).await
}

/// `pull.unpin` — Write+; remove from the pinned box (survivors renumber).
pub async fn unpin(ctx: &RpcCtx, input: serde_json::Value) -> Result<PullPublic, AppError> {
    let _user = require_verified(ctx).await?;
    let req: PullRefRequest = serde_json::from_value(input)
        .map_err(|e| AppError::new("rpc.bad_input", format!("invalid pull.unpin input: {e}")))?;
    let accessible = acl::resolve_for_write(ctx, &req.owner, &req.name).await?;
    let row = load_pull_in_repo(ctx, &accessible.row.id, req.number).await?;
    if row.pinned_position.is_some() {
        ctx.db
            .unpin_pull(&accessible.row.id, &row.id)
            .await
            .map_err(db_err)?;
    }
    let updated = load_pull_in_repo(ctx, &accessible.row.id, req.number).await?;
    to_public(ctx, &updated).await
}

#[cfg(test)]
mod review_state_tests {
    use super::pull_review_state_matches;
    use oxidean_db::PullReviewRow;

    fn review(id: &str, state: &str, submission_order: i64, submitted_at: &str) -> PullReviewRow {
        PullReviewRow {
            id: id.into(),
            pull_id: "pull".into(),
            author_id: "reviewer".into(),
            state: state.into(),
            body: String::new(),
            commit_sha: Some("head".into()),
            submitted_at: submitted_at.into(),
            submission_order: Some(submission_order),
            dismissed_at: None,
            dismiss_reason: None,
        }
    }

    #[test]
    fn ambiguous_legacy_reviews_do_not_match_an_approval_or_changes_filter() {
        let rows = [
            PullReviewRow {
                id: "legacy-approved".into(),
                pull_id: "pull".into(),
                author_id: "reviewer".into(),
                state: "approved".into(),
                body: String::new(),
                commit_sha: Some("head".into()),
                submitted_at: "2026-11-23T11:00:00Z".into(),
                submission_order: None,
                dismissed_at: None,
                dismiss_reason: None,
            },
            PullReviewRow {
                id: "legacy-changes".into(),
                pull_id: "pull".into(),
                author_id: "reviewer".into(),
                state: "changes_requested".into(),
                body: String::new(),
                commit_sha: Some("head".into()),
                submitted_at: "2026-11-23T11:00:00Z".into(),
                submission_order: None,
                dismissed_at: None,
                dismiss_reason: None,
            },
        ];
        let reviews = rows.iter().collect::<Vec<_>>();
        assert!(!pull_review_state_matches(Some(&reviews), "approved"));
        assert!(!pull_review_state_matches(
            Some(&reviews),
            "changes_requested"
        ));
        assert!(pull_review_state_matches(Some(&reviews), "review_required"));
    }

    #[test]
    fn review_state_filter_uses_persisted_order_when_transaction_timestamps_invert() {
        let rows = [
            review("approval", "approved", 1, "2026-11-23T11:00:02Z"),
            review("changes", "changes_requested", 2, "2026-11-23T11:00:00Z"),
        ];
        let reviews = rows.iter().collect::<Vec<_>>();
        assert!(pull_review_state_matches(
            Some(&reviews),
            "changes_requested"
        ));
        assert!(!pull_review_state_matches(Some(&reviews), "approved"));
    }
}
