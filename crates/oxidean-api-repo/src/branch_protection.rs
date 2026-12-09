//! `repo.branchProtection.*` Admin CRUD (ORG-05 / D-03 / D-26).

use oxidean_core::{
    AppError, BranchProtectionDeleteRequest, BranchProtectionListResponse,
    BranchProtectionRuleInput, BranchProtectionRulePublic, BranchProtectionUpdateRequest,
    RepoGetRequest,
};
use oxidean_db::BranchProtectionRuleRow;
use uuid::Uuid;

use oxidean_api_core::auth::gate::require_verified;
use oxidean_api_core::git::merge_publication_fence_dir;
use oxidean_api_core::repo::{resolve_repo_for_admin, AccessibleRepo};
use oxidean_api_core::rpc::RpcCtx;
use oxidean_git::backend::MergePublicationLock;

fn db_err(e: String) -> AppError {
    if e == "database not configured" {
        AppError::new(
            "db.not_configured",
            "no database configured for this instance",
        )
    } else if e == "branch protection rule not found" {
        AppError::new(
            "repo.branch_protection_not_found",
            "Branch protection rule not found",
        )
    } else {
        tracing::error!(error = %e, "branch protection db error");
        AppError::new("repo.internal", "repository operation failed")
    }
}

fn validate_pattern(pattern: &str) -> Result<(), AppError> {
    let p = pattern.trim();
    if p.is_empty() || p.len() > 255 {
        return Err(AppError::new(
            "rpc.bad_input",
            "branch pattern must be 1–255 characters",
        ));
    }
    if p.contains('\0') || p.contains("..") {
        return Err(AppError::new("rpc.bad_input", "invalid branch pattern"));
    }
    Ok(())
}

fn validate_review_count(require: bool, count: i32) -> Result<i32, AppError> {
    if !require {
        return Ok(count.clamp(1, 6));
    }
    if !(1..=6).contains(&count) {
        return Err(AppError::new(
            "rpc.bad_input",
            "required_approving_review_count must be 1..6",
        ));
    }
    Ok(count)
}

fn contexts_json(contexts: &[String]) -> Result<String, AppError> {
    for c in contexts {
        let t = c.trim();
        if t.is_empty() || t.len() > 255 {
            return Err(AppError::new(
                "rpc.bad_input",
                "status context must be 1–255 characters",
            ));
        }
    }
    serde_json::to_string(contexts).map_err(|_| AppError::new("repo.internal", "contexts encode"))
}

fn row_public(row: &BranchProtectionRuleRow) -> BranchProtectionRulePublic {
    let contexts: Vec<String> =
        serde_json::from_str(&row.required_status_contexts).unwrap_or_default();
    BranchProtectionRulePublic {
        id: row.id.clone(),
        repo_id: row.repo_id.clone(),
        pattern: row.pattern.clone(),
        require_reviews: row.require_reviews,
        required_approving_review_count: row.required_approving_review_count,
        dismiss_stale_reviews: row.dismiss_stale_reviews,
        require_conversation_resolution: row.require_conversation_resolution,
        require_last_push_approval: row.require_last_push_approval,
        required_status_contexts: contexts,
        strict_status_checks: row.strict_status_checks,
        allow_force_pushes: row.allow_force_pushes,
        allow_deletions: row.allow_deletions,
        enforce_admins: row.enforce_admins,
        required_linear_history: row.required_linear_history,
        lock_branch: row.lock_branch,
        require_signed_commits: row.require_signed_commits,
        required_merge_queue: row.required_merge_queue,
        require_code_owner_reviews: row.require_code_owner_reviews,
        created_at: row.created_at.clone(),
        updated_at: row.updated_at.clone(),
    }
}

/// `repo.branchProtection.list` — Admin.
pub async fn list(
    ctx: &RpcCtx,
    input: serde_json::Value,
) -> Result<BranchProtectionListResponse, AppError> {
    let req: RepoGetRequest = serde_json::from_value(input).map_err(|e| {
        AppError::new(
            "rpc.bad_input",
            format!("invalid repo.branchProtection.list input: {e}"),
        )
    })?;
    let accessible = resolve_repo_for_admin(ctx, &req.owner, &req.name).await?;
    let rows = ctx
        .db
        .list_branch_protection_rules(&accessible.row.id)
        .await
        .map_err(db_err)?;
    Ok(BranchProtectionListResponse {
        rules: rows.iter().map(row_public).collect(),
    })
}

/// Serialize a protection write with in-flight merge publications. A
/// publisher re-reads the effective rule under `lock_merge_publications`
/// immediately before pushing, so a rule change must not commit inside that
/// window — holding the same flock across the DB write makes the re-read
/// authoritative. The fence is keyed by repository id, not the bare path:
/// `resolve_repo_for_admin` snapshots owner/name, and a rename or transfer
/// can move the bare directory before this lock is taken — a path-keyed
/// lock would then exclude a different file than the publisher holds. The
/// guard must be dropped before calling `auto_merge::maybe_fire_for_repo`,
/// which acquires the same lock.
async fn protection_write_lock(
    ctx: &RpcCtx,
    accessible: &AccessibleRepo,
) -> Result<Option<Box<dyn MergePublicationLock>>, AppError> {
    let fence = merge_publication_fence_dir(&ctx.repos_dir, &accessible.row.id);
    ctx.git
        .lock_merge_publications(&fence)
        .await
        .map(Some)
        .map_err(|error| {
            AppError::new(
                "repo.internal",
                format!("merge publication fence failed: {error}"),
            )
        })
}

/// `repo.branchProtection.create` — Admin.
pub async fn create(
    ctx: &RpcCtx,
    input: serde_json::Value,
) -> Result<BranchProtectionRulePublic, AppError> {
    let req: BranchProtectionRuleInput = serde_json::from_value(input).map_err(|e| {
        AppError::new(
            "rpc.bad_input",
            format!("invalid repo.branchProtection.create input: {e}"),
        )
    })?;
    validate_pattern(&req.pattern)?;
    let count = validate_review_count(req.require_reviews, req.required_approving_review_count)?;
    let contexts = contexts_json(&req.required_status_contexts)?;
    let accessible = resolve_repo_for_admin(ctx, &req.owner, &req.name).await?;
    let id = Uuid::new_v4().to_string();
    let row = {
        let _publication_lock = protection_write_lock(ctx, &accessible).await?;
        ctx.db
            .insert_branch_protection_rule(
                &id,
                &accessible.row.id,
                req.pattern.trim(),
                req.require_reviews,
                count,
                req.dismiss_stale_reviews,
                req.require_conversation_resolution,
                req.require_last_push_approval,
                &contexts,
                req.strict_status_checks,
                req.allow_force_pushes,
                req.allow_deletions,
                req.enforce_admins,
                req.required_linear_history,
                req.lock_branch,
                req.require_signed_commits,
                req.required_merge_queue,
                req.require_code_owner_reviews,
            )
            .await
            .map_err(db_err)?
    };
    notify_actions_rule(ctx, &accessible, "created", &rule_payload(&row)).await;
    oxidean_api_core::auto_merge::maybe_fire_for_repo(
        &oxidean_api_core::merge_queue::MqDeps::from_ctx(ctx),
        &accessible.row.id,
    )
    .await;
    Ok(row_public(&row))
}

/// `repo.branchProtection.update` — Admin.
pub async fn update(
    ctx: &RpcCtx,
    input: serde_json::Value,
) -> Result<BranchProtectionRulePublic, AppError> {
    let req: BranchProtectionUpdateRequest = serde_json::from_value(input).map_err(|e| {
        AppError::new(
            "rpc.bad_input",
            format!("invalid repo.branchProtection.update input: {e}"),
        )
    })?;
    validate_pattern(&req.pattern)?;
    let count = validate_review_count(req.require_reviews, req.required_approving_review_count)?;
    let contexts = contexts_json(&req.required_status_contexts)?;
    let accessible = resolve_repo_for_admin(ctx, &req.owner, &req.name).await?;
    let row = {
        let _publication_lock = protection_write_lock(ctx, &accessible).await?;
        ctx.db
            .update_branch_protection_rule(
                &accessible.row.id,
                &req.id,
                req.pattern.trim(),
                req.require_reviews,
                count,
                req.dismiss_stale_reviews,
                req.require_conversation_resolution,
                req.require_last_push_approval,
                &contexts,
                req.strict_status_checks,
                req.allow_force_pushes,
                req.allow_deletions,
                req.enforce_admins,
                req.required_linear_history,
                req.lock_branch,
                req.require_signed_commits,
                req.required_merge_queue,
                req.require_code_owner_reviews,
            )
            .await
            .map_err(db_err)?
    };
    notify_actions_rule(ctx, &accessible, "edited", &rule_payload(&row)).await;
    oxidean_api_core::auto_merge::maybe_fire_for_repo(
        &oxidean_api_core::merge_queue::MqDeps::from_ctx(ctx),
        &accessible.row.id,
    )
    .await;
    Ok(row_public(&row))
}

/// `repo.branchProtection.delete` — Admin.
pub async fn delete(ctx: &RpcCtx, input: serde_json::Value) -> Result<serde_json::Value, AppError> {
    let req: BranchProtectionDeleteRequest = serde_json::from_value(input).map_err(|e| {
        AppError::new(
            "rpc.bad_input",
            format!("invalid repo.branchProtection.delete input: {e}"),
        )
    })?;
    let accessible = resolve_repo_for_admin(ctx, &req.owner, &req.name).await?;
    {
        let _publication_lock = protection_write_lock(ctx, &accessible).await?;
        ctx.db
            .delete_branch_protection_rule(&accessible.row.id, &req.id)
            .await
            .map_err(db_err)?;
    }
    oxidean_api_core::auto_merge::maybe_fire_for_repo(
        &oxidean_api_core::merge_queue::MqDeps::from_ctx(ctx),
        &accessible.row.id,
    )
    .await;
    // The row is gone at this point — the id is all the payload needs.
    notify_actions_rule(
        ctx,
        &accessible,
        "deleted",
        &serde_json::json!({"id": req.id}),
    )
    .await;
    Ok(serde_json::json!({ "ok": true }))
}

/// `on: branch_protection_rule` — one dispatch per CRUD mutation. Soft-fail:
/// the mutation already committed.
async fn notify_actions_rule(
    ctx: &RpcCtx,
    accessible: &oxidean_api_core::repo::AccessibleRepo,
    action: &str,
    rule: &serde_json::Value,
) {
    let Ok(user) = require_verified(ctx).await else {
        return;
    };
    let repository = oxidean_api_core::actions::payload::repository_embed(
        &accessible.owner_username,
        &accessible.row.name,
        &accessible.row.default_branch,
    );
    let payload = serde_json::json!({
        "action": action,
        "rule": rule,
        "repository": repository,
        "sender": oxidean_api_core::actions::payload::user_embed(&user.username),
    });
    if let Some(ev) = oxidean_api_core::actions::events::rpc_lifecycle_event(
        ctx,
        &accessible.owner_username,
        &accessible.row.name,
        &accessible.row.id,
        &accessible.row.default_branch,
        "branch_protection_rule",
        action,
        payload,
        Some(user.id),
    ) {
        oxidean_api_core::actions::events::notify_lifecycle_actions(&ctx.db, ctx.git.as_ref(), &ev)
            .await;
    }
}

fn rule_payload(row: &BranchProtectionRuleRow) -> serde_json::Value {
    serde_json::json!({
        "id": row.id,
        "pattern": row.pattern,
        "enforce_admins": row.enforce_admins,
        "required_approving_review_count": row.required_approving_review_count,
        "require_code_owner_reviews": row.require_code_owner_reviews,
        "created_at": row.created_at,
        "updated_at": row.updated_at,
    })
}
