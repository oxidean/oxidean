//! Shared machinery retained in core after the RPC handlers moved to
//! `oxidean-api-merge-queue` (#162).

use crate::git::bare_repo_path;
use crate::repo::{ensure_not_archived, meets, resolve_repo_for_read, AccessibleRepo, Capability};
use crate::rpc::RpcCtx;
use crate::webhook::dispatch;
use oxidean_core::AppError;
use oxidean_db::{Database, MergeGroupRow, MergeQueueEntryRow, PullRow, UserRow};
use oxidean_git::GitBackend;
use std::path::PathBuf;
use std::sync::Arc;

pub fn db_err(e: String) -> AppError {
    tracing::error!(error = %e, "merge_queue db error");
    AppError::new("merge_queue.internal", "merge queue operation failed")
}

pub fn invalid(message: &str) -> AppError {
    AppError::new("merge_queue.invalid", message)
}

pub fn conflict(message: &str) -> AppError {
    AppError::new("merge_queue.conflict", message)
}

/// GitHub names the queue's verification ref `gh-readonly-queue/…` — kept
/// verbatim so `github.ref` on `merge_group` runs matches upstream.
pub fn group_head_ref(base_ref: &str, group_id: &str) -> String {
    format!("refs/heads/gh-readonly-queue/{base_ref}/group-{group_id}")
}

/// Everything the queue orchestrator needs — `MqDeps::from_ctx` for RPC
/// handlers; check/post-receive seams build it field-by-field.
#[derive(Clone)]
pub struct MqDeps {
    pub db: Database,
    pub git: Arc<dyn GitBackend>,
    pub repos_dir: PathBuf,
    pub pages_dir: PathBuf,
    pub env_name: String,
    pub job_token_actor: bool,
    pub actions_enabled: bool,
}

impl MqDeps {
    pub fn from_ctx(ctx: &RpcCtx) -> Self {
        Self {
            db: ctx.db.clone(),
            git: ctx.git.clone(),
            repos_dir: ctx.repos_dir.clone(),
            pages_dir: ctx.pages_dir.clone(),
            env_name: ctx.env_name.clone(),
            job_token_actor: crate::actions::events::rpc_caller_is_job_token(ctx),
            actions_enabled: crate::actions::env_actions_enabled(),
        }
    }
}

/// Narrow repo scope for non-RPC seams (check completion, post-receive,
/// pull sync) — the `AccessibleRepo` fields the orchestrator touches.
pub struct QueueScope {
    pub owner: String,
    pub name: String,
    pub default_branch: String,
    pub repo_id: String,
    /// Repo description — `ref_event_payload` wants it for `delete` events.
    pub description: String,
}

impl QueueScope {
    pub fn of(accessible: &AccessibleRepo) -> Self {
        Self {
            owner: accessible.owner_username.clone(),
            name: accessible.row.name.clone(),
            default_branch: accessible.row.default_branch.clone(),
            repo_id: accessible.row.id.clone(),
            description: accessible.row.description.clone(),
        }
    }

    pub fn owner(&self) -> &str {
        &self.owner
    }

    pub fn name(&self) -> &str {
        &self.name
    }
}

/// Repo coords for db-only seams — mirrors `emit_pull_event_db`'s owner
/// resolution (user → username, org → slug).
pub async fn repo_coords(db: &Database, repo_id: &str) -> Option<QueueScope> {
    let repo = db.find_repository_by_id(repo_id).await.ok()??;
    let owner = match repo.owner_type.as_str() {
        "org" => db
            .find_organization_by_id(&repo.owner_id)
            .await
            .ok()?
            .map(|o| o.slug)
            .unwrap_or_default(),
        _ => db
            .find_user_by_id(&repo.owner_id)
            .await
            .ok()?
            .map(|u| u.username)
            .unwrap_or_default(),
    };
    Some(QueueScope {
        owner,
        name: repo.name,
        default_branch: repo.default_branch,
        repo_id: repo_id.to_string(),
        description: repo.description,
    })
}

pub fn entry_to_public(
    row: &MergeQueueEntryRow,
    pull: Option<&PullRow>,
    enqueued_by_username: Option<String>,
) -> oxidean_core::MergeQueueEntryPublic {
    oxidean_core::MergeQueueEntryPublic {
        id: row.id.clone(),
        repo_id: row.repo_id.clone(),
        pull_number: row.pull_number,
        base_ref: row.base_ref.clone(),
        position: row.position,
        state: row.state.clone(),
        group_id: row.group_id.clone(),
        enqueued_by: (!row.enqueued_by.is_empty()).then(|| row.enqueued_by.clone()),
        enqueued_by_username,
        dequeue_reason: row.dequeue_reason.clone(),
        pull: pull.map(|p| oxidean_core::MergeQueuePullEmbed {
            number: p.number,
            title: p.title.clone(),
            state: p.state.clone(),
            head_ref: p.head_ref.clone(),
            head_sha: p.head_sha.clone(),
            base_ref: p.base_ref.clone(),
        }),
        created_at: row.created_at.clone(),
        updated_at: row.updated_at.clone(),
    }
}

pub async fn group_to_public(db: &Database, row: &MergeGroupRow) -> oxidean_core::MergeGroupPublic {
    let pull_numbers = db
        .list_merge_queue_entries_for_group(&row.id)
        .await
        .unwrap_or_default()
        .iter()
        .map(|e| e.pull_number)
        .collect();
    oxidean_core::MergeGroupPublic {
        id: row.id.clone(),
        repo_id: row.repo_id.clone(),
        base_ref: row.base_ref.clone(),
        base_sha: row.base_sha.clone(),
        head_ref: row.head_ref.clone(),
        head_sha: row.head_sha.clone(),
        state: row.state.clone(),
        pull_numbers,
        created_at: row.created_at.clone(),
        updated_at: row.updated_at.clone(),
    }
}

pub async fn load_pull_for_entry(db: &Database, entry: &MergeQueueEntryRow) -> Option<PullRow> {
    db.find_pull_by_id(&entry.pull_id).await.ok().flatten()
}

pub async fn username_of(db: &Database, user_id: &str) -> Option<String> {
    if user_id.is_empty() {
        return None;
    }
    db.find_user_by_id(user_id).await.ok()?.map(|u| u.username)
}

pub async fn resolve_capability(
    ctx: &RpcCtx,
    owner: &str,
    name: &str,
    need: Capability,
) -> Result<AccessibleRepo, AppError> {
    let accessible = resolve_repo_for_read(ctx, owner, name).await?;
    if !meets(accessible.capability, need) {
        return Err(crate::repo::not_found());
    }
    ensure_not_archived(&accessible)?;
    Ok(accessible)
}

pub async fn load_pull_in_repo(
    ctx: &RpcCtx,
    repo_id: &str,
    number: i64,
) -> Result<PullRow, AppError> {
    ctx.db
        .find_pull_by_repo_number(repo_id, number)
        .await
        .map_err(db_err)?
        .ok_or_else(crate::repo::not_found)
}

/// `pull_request` webhook + lifecycle for queue membership changes —
/// `enqueued`/`dequeued` activity types (GitHub emits both).
pub async fn emit_pull_queue_event(
    deps: &MqDeps,
    scope: &QueueScope,
    pull: &PullRow,
    action: &str,
    dequeue_reason: Option<&str>,
    sender_login: &str,
    sender_id: &str,
) {
    crate::pull::emit_pull_event_db(
        &deps.db,
        &scope.owner,
        &scope.name,
        &scope.repo_id,
        pull,
        action,
        sender_login,
        sender_id,
        false,
        &deps.env_name,
        dequeue_reason,
    )
    .await;
    let (head_owner, head_name) = if pull.head_repo_id == pull.repo_id {
        (scope.owner.clone(), scope.name.clone())
    } else {
        repo_coords(&deps.db, &pull.head_repo_id)
            .await
            .map(|s| (s.owner, s.name))
            .unwrap_or_else(|| (scope.owner.clone(), scope.name.clone()))
    };
    let pr_action = if action == "enqueued" {
        crate::actions::PullRequestAction::Enqueued
    } else {
        crate::actions::PullRequestAction::Dequeued
    };
    crate::pull::notify_actions_for_pull(
        &deps.db,
        deps.git.as_ref(),
        &deps.repos_dir,
        pull,
        &scope.owner,
        &scope.name,
        &head_owner,
        &head_name,
        (!sender_id.is_empty()).then_some(sender_id),
        deps.job_token_actor,
        pr_action,
        false,
    )
    .await;
}

enum FormGroupAttempt {
    Done(Option<Box<MergeGroupRow>>),
    Retry,
}

/// Form the next `checking` group for a train — no-op while one is already
/// checking (entries wait; they join the *next* group, GitHub parity) or
/// when nothing is queued. Returns the formed group.
pub async fn form_group(
    deps: &MqDeps,
    scope: &QueueScope,
    base_ref: &str,
    actor: Option<&UserRow>,
) -> Result<Option<MergeGroupRow>, AppError> {
    for _ in 0..2 {
        match form_group_once(deps, scope, base_ref, actor).await? {
            FormGroupAttempt::Done(group) => return Ok(group.map(|group| *group)),
            FormGroupAttempt::Retry => {}
        }
    }
    Ok(None)
}

async fn form_group_once(
    deps: &MqDeps,
    scope: &QueueScope,
    base_ref: &str,
    actor: Option<&UserRow>,
) -> Result<FormGroupAttempt, AppError> {
    let bare = bare_repo_path(&deps.repos_dir, &scope.owner, &scope.name)?;
    // The publication fence is keyed by repository id — a rename cannot
    // split it between stale and fresh bare coordinates.
    let fence = crate::git::merge_publication_fence_dir(&deps.repos_dir, &scope.repo_id);
    let _publication_lock = deps
        .git
        .lock_merge_publications(&fence)
        .await
        .map_err(|error| invalid(&format!("merge queue publication fence failed: {error}")))?;
    if deps
        .db
        .find_checking_merge_group(&scope.repo_id, base_ref)
        .await
        .map_err(db_err)?
        .is_some()
    {
        return Ok(FormGroupAttempt::Done(None));
    }
    let pending: Vec<MergeQueueEntryRow> = deps
        .db
        .list_merge_queue_entries(&scope.repo_id, base_ref, "queued")
        .await
        .map_err(db_err)?
        .into_iter()
        .filter(|e| e.group_id.is_none())
        .collect();
    if pending.is_empty() {
        return Ok(FormGroupAttempt::Done(None));
    }
    let base_sha = deps
        .git
        .rev_parse(&bare, &format!("refs/heads/{base_ref}"))
        .await
        .map_err(|_| invalid("base branch does not resolve"))?;

    // Build the merge-commit chain; entries that no longer merge (closed
    // PRs, mid-train conflicts) dequeue — GitHub drops unmergeable PRs
    // from the group rather than wedging the train.
    let mut chain_tip = base_sha.clone();
    let mut survivors: Vec<(MergeQueueEntryRow, PullRow, String)> = Vec::new();
    for entry in pending {
        let Some(pull) = load_pull_for_entry(&deps.db, &entry).await else {
            deps.db
                .set_merge_queue_entry_state(&entry.id, "dequeued", "closed")
                .await
                .map_err(db_err)?;
            continue;
        };
        if pull.state != "open" {
            deps.db
                .set_merge_queue_entry_state(&entry.id, "dequeued", "closed")
                .await
                .map_err(db_err)?;
            continue;
        }
        if let Err(e) = crate::pull::ensure_head_objects_in_base(
            &deps.db,
            deps.git.as_ref(),
            &deps.repos_dir,
            &bare,
            &pull,
        )
        .await
        {
            tracing::warn!(error = %e.message, pull = pull.number, "merge queue: head fetch failed");
            deps.db
                .set_merge_queue_entry_state(&entry.id, "dequeued", "merge_conflict")
                .await
                .map_err(db_err)?;
            continue;
        }
        let message = format!(
            "Merge pull request #{} from {}\n\n{}",
            pull.number, pull.head_ref, pull.title
        );
        match deps
            .git
            .test_merge_commit(&bare, &chain_tip, &pull.head_sha, &message)
            .await
        {
            Ok(sha) => {
                chain_tip = sha.clone();
                survivors.push((entry, pull, sha));
            }
            Err(e) => {
                tracing::warn!(error = %e, pull = pull.number, "merge queue: train merge conflict");
                deps.db
                    .set_merge_queue_entry_state(&entry.id, "dequeued", "merge_conflict")
                    .await
                    .map_err(db_err)?;
            }
        }
    }
    if survivors.is_empty() {
        return Ok(FormGroupAttempt::Done(None));
    }

    let group_id = uuid::Uuid::new_v4().to_string();
    let head_ref = group_head_ref(base_ref, &group_id);
    // The row inserts before the ref publishes: the checking-per-base
    // unique index resolves concurrent `form_group` calls here — the
    // loser re-checks and rides the winner's group (its own ref is
    // never written, so no orphan refs).
    let group = match deps
        .db
        .insert_merge_group(
            &group_id,
            &scope.repo_id,
            base_ref,
            &base_sha,
            &head_ref,
            &chain_tip,
        )
        .await
    {
        Ok(g) => g,
        Err(e) => {
            if deps
                .db
                .find_checking_merge_group(&scope.repo_id, base_ref)
                .await
                .map_err(db_err)?
                .is_some()
            {
                return Ok(FormGroupAttempt::Done(None));
            }
            return Err(db_err(e));
        }
    };
    let mut pull_numbers = Vec::with_capacity(survivors.len());
    for (entry, pull, chain_sha) in &survivors {
        let attached = match deps
            .db
            .set_entry_group_and_chain(&entry.id, None, Some(&group_id), chain_sha, &pull.head_sha)
            .await
        {
            Ok(attached) => attached,
            Err(error) => {
                if let Err(cleanup) = destroy_group_contents_locked(deps, scope, &group, true).await
                {
                    tracing::error!(group = %group.id, error = %cleanup.message, "merge queue group cleanup failed");
                }
                return Err(db_err(error));
            }
        };
        if !attached {
            destroy_group_contents_locked(deps, scope, &group, true).await?;
            return Ok(FormGroupAttempt::Retry);
        }
        pull_numbers.push(pull.number);
    }
    if let Err(error) = deps.git.update_ref(&bare, &head_ref, &chain_tip).await {
        destroy_group_contents_locked(deps, scope, &group, true).await?;
        return Err(invalid(&format!("publish queue head failed: {error}")));
    }

    emit_merge_group(
        deps,
        scope,
        &group,
        "checks_requested",
        &pull_numbers,
        actor,
    )
    .await;
    Ok(FormGroupAttempt::Done(Some(Box::new(group))))
}

/// `merge_group` webhook + `on: merge_group` lifecycle. `checks_requested`
/// is the only type that starts runs; `destroyed` is webhook-only upstream.
pub async fn emit_merge_group(
    deps: &MqDeps,
    scope: &QueueScope,
    group: &MergeGroupRow,
    action: &str,
    pull_numbers: &[i64],
    actor: Option<&UserRow>,
) {
    let repository =
        crate::actions::payload::repository_embed(&scope.owner, &scope.name, &scope.default_branch);
    let sender = crate::actions::payload::user_embed(
        actor.map(|u| u.username.as_str()).unwrap_or("oxidean[bot]"),
    );
    let bare = match bare_repo_path(&deps.repos_dir, &scope.owner, &scope.name) {
        Ok(p) => p,
        Err(_) => return,
    };
    let head_commit = match deps
        .git
        .show_commit(&bare, &group.head_sha, None, None)
        .await
    {
        Ok(c) => serde_json::json!({
            "id": group.head_sha,
            "message": format!("{}\n{}", c.subject, c.body).trim_end(),
            "timestamp": c.authored_at,
            "author": {"name": c.author_name, "email": c.author_email},
            "committer": {"name": c.author_name, "email": c.committer_email},
        }),
        Err(_) => serde_json::json!({"id": group.head_sha}),
    };
    let payload = crate::actions::payload::merge_group_payload(
        action,
        group,
        &head_commit,
        pull_numbers,
        &repository,
        &sender,
    );
    dispatch::emit(
        &deps.db,
        &scope.repo_id,
        "merge_group",
        action,
        payload.clone(),
        &deps.env_name,
    )
    .await;
    if action != "checks_requested" {
        return;
    }
    crate::actions::dispatch::notify_merge_group_actions(
        &deps.db,
        deps.git.as_ref(),
        &bare,
        &scope.repo_id,
        &group.head_sha,
        &group.head_ref,
        &payload,
        actor.map(|u| u.id.as_str()),
        deps.job_token_actor,
        deps.actions_enabled,
    )
    .await;
}

/// Remove one entry from the train — marks `dequeued`, emits
/// `pull_request` `dequeued`, and when the entry rode the `checking` group
/// destroys it; remaining members stay queued and re-form.
pub async fn remove_entry(
    deps: &MqDeps,
    scope: &QueueScope,
    entry: &MergeQueueEntryRow,
    reason: &str,
    sender_login: &str,
    sender_id: &str,
) -> Result<MergeQueueEntryRow, AppError> {
    // The publication fence is keyed by repository id — a rename cannot
    // split it between stale and fresh bare coordinates.
    let fence = crate::git::merge_publication_fence_dir(&deps.repos_dir, &scope.repo_id);
    let publication_lock = deps
        .git
        .lock_merge_publications(&fence)
        .await
        .map_err(|error| invalid(&format!("merge queue publication fence failed: {error}")))?;
    let entry = deps
        .db
        .set_merge_queue_entry_state(&entry.id, "dequeued", reason)
        .await
        .map_err(db_err)?
        .ok_or_else(|| AppError::new("merge_queue.internal", "entry vanished"))?;
    if entry.state != "dequeued" {
        return Err(conflict("pull merge publication is in progress"));
    }
    if let Some(pull) = load_pull_for_entry(&deps.db, &entry).await {
        emit_pull_queue_event(
            deps,
            scope,
            &pull,
            "dequeued",
            Some(&entry.dequeue_reason),
            sender_login,
            sender_id,
        )
        .await;
    }
    let mut reform_base = None;
    if let Some(gid) = entry.group_id.as_deref() {
        if let Some(group) = deps.db.find_merge_group(gid).await.map_err(db_err)? {
            if group.state == "checking"
                && destroy_group_contents_locked(deps, scope, &group, true).await?
            {
                reform_base = Some(group.base_ref);
            }
        }
    }
    drop(publication_lock);
    if let Some(base_ref) = reform_base {
        form_group(deps, scope, &base_ref, None).await?;
    }
    Ok(entry)
}

/// Teardown for a `checking` group — marks it `destroyed`, emits the
/// `merge_group` webhook, then either dequeues every member
/// (`keep_entries = false`, group verification failed) or clears them back
/// to unassigned `queued` (`keep_entries = true` — one entry left, or the
/// base moved). The train re-forms afterwards either way.
pub async fn destroy_group(
    deps: &MqDeps,
    scope: &QueueScope,
    group: &MergeGroupRow,
    keep_entries: bool,
) -> Result<(), AppError> {
    if destroy_group_contents(deps, scope, group, keep_entries).await? {
        form_group(deps, scope, &group.base_ref, None).await?;
    }
    Ok(())
}

async fn destroy_group_contents(
    deps: &MqDeps,
    scope: &QueueScope,
    group: &MergeGroupRow,
    keep_entries: bool,
) -> Result<bool, AppError> {
    // The publication fence is keyed by repository id — a rename cannot
    // split it between stale and fresh bare coordinates.
    let fence = crate::git::merge_publication_fence_dir(&deps.repos_dir, &scope.repo_id);
    let _publication_lock = deps
        .git
        .lock_merge_publications(&fence)
        .await
        .map_err(|error| invalid(&format!("merge queue publication fence failed: {error}")))?;
    destroy_group_contents_locked(deps, scope, group, keep_entries).await
}

async fn destroy_group_contents_locked(
    deps: &MqDeps,
    scope: &QueueScope,
    group: &MergeGroupRow,
    keep_entries: bool,
) -> Result<bool, AppError> {
    let destroyed = deps
        .db
        .destroy_merge_group_if_unclaimed(&group.id)
        .await
        .map_err(db_err)?;
    if !destroyed {
        return Ok(false);
    }
    let entries = deps
        .db
        .list_merge_queue_entries_for_group(&group.id)
        .await
        .map_err(db_err)?;
    let pull_numbers: Vec<i64> = entries.iter().map(|e| e.pull_number).collect();
    emit_merge_group(deps, scope, group, "destroyed", &pull_numbers, None).await;
    for entry in entries {
        if keep_entries {
            deps.db
                .set_entry_group_and_chain(&entry.id, Some(&group.id), None, "", "")
                .await
                .map_err(db_err)?;
        } else {
            let updated = deps
                .db
                .set_merge_queue_entry_state(&entry.id, "dequeued", "failed_checks")
                .await
                .map_err(db_err)?;
            match updated.as_ref().map(|e| e.state.as_str()) {
                Some("dequeued") => {
                    if let Some(pull) = load_pull_for_entry(&deps.db, &entry).await {
                        emit_pull_queue_event(
                            deps,
                            scope,
                            &pull,
                            "dequeued",
                            Some("failed_checks"),
                            "oxidean[bot]",
                            "",
                        )
                        .await;
                    }
                }
                Some("queued") => {
                    // A competing merge claim fenced this member after the
                    // group row was destroyed — the dequeue was refused, so
                    // no event fires. Detach it from the dead group: it
                    // stays queued and rejoins the next train once the
                    // claim resolves instead of wedging on `group_id`.
                    deps.db
                        .set_entry_group_and_chain(&entry.id, Some(&group.id), None, "", "")
                        .await
                        .map_err(db_err)?;
                }
                _ => {}
            }
        }
    }
    Ok(true)
}

fn landing_claim_id(group_id: &str) -> String {
    group_id.to_owned()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LandingMode {
    PublishAfterChecks,
    RecoverPublishedOnly,
}

/// Land a verified group: claim every member together, publish the tested
/// ref by Git CAS, then atomically finalize all database rows. Stable claim IDs
/// and recognizing an already-published base make a failed DB finalization
/// safe to retry after process restart.
pub async fn land_group(
    deps: &MqDeps,
    scope: &QueueScope,
    group: &MergeGroupRow,
) -> Result<(), AppError> {
    land_group_with_mode(deps, scope, group, LandingMode::PublishAfterChecks).await
}

pub async fn resolve_group_after_base_push(
    deps: &MqDeps,
    scope: &QueueScope,
    group: &MergeGroupRow,
) -> Result<(), AppError> {
    land_group_with_mode(deps, scope, group, LandingMode::RecoverPublishedOnly).await
}

async fn land_group_with_mode(
    deps: &MqDeps,
    scope: &QueueScope,
    group: &MergeGroupRow,
    mode: LandingMode,
) -> Result<(), AppError> {
    let bare = bare_repo_path(&deps.repos_dir, &scope.owner, &scope.name)?;
    // The publication fence is keyed by repository id — a rename cannot
    // split it between stale and fresh bare coordinates.
    let fence = crate::git::merge_publication_fence_dir(&deps.repos_dir, &scope.repo_id);
    let base_ref = format!("refs/heads/{}", group.base_ref);
    let publication_lock = deps
        .git
        .lock_merge_publications(&fence)
        .await
        .map_err(|error| invalid(&format!("merge queue publication fence failed: {error}")))?;
    let current_group = deps.db.find_merge_group(&group.id).await.map_err(db_err)?;
    if current_group.is_none_or(|current| current.state != "checking") {
        return Ok(());
    }
    // Membership is read under the publication fence: group formation holds
    // the same lock across insert + entry attach, so a snapshot taken before
    // it could be empty or partial.
    let entries = deps
        .db
        .list_merge_queue_entries_for_group(&group.id)
        .await
        .map_err(db_err)?;
    if entries.is_empty() {
        return Err(invalid("merge queue group has no entries"));
    }
    // A member dequeued after formation stays attached to the group, but the
    // published chain still contains its commits — claiming only the queued
    // survivors would wedge the group (the claim count never matches) or
    // publish a head the train no longer contains. Tear down and re-form
    // without it instead. When another claim still fences the group the
    // destroy refuses; the claim-release retry re-enters here.
    if entries.iter().any(|entry| entry.state != "queued") {
        let destroyed = destroy_group_contents_locked(deps, scope, group, true).await?;
        drop(publication_lock);
        if destroyed {
            if let Err(error) = form_group(deps, scope, &group.base_ref, None).await {
                tracing::warn!(error = %error.message, "merge queue re-form after member dequeue failed");
            }
        }
        return Ok(());
    }
    let base_tip = deps
        .git
        .rev_parse(&bare, &base_ref)
        .await
        .map_err(|error| invalid(&format!("read queue base before landing: {error}")))?;
    let already_published = if base_tip == group.head_sha {
        true
    } else if base_tip == group.base_sha {
        false
    } else {
        deps.git
            .is_ancestor(&bare, &group.head_sha, &base_tip)
            .await
            .map_err(|error| invalid(&format!("check queue landing ancestry: {error}")))?
    };
    // Re-read the suite summary under the fence: a rerun that reset the
    // group's jobs after `after_suite_completed`'s read superseded the green
    // result, and the group must not publish that head.
    if mode == LandingMode::PublishAfterChecks && !already_published {
        match deps
            .db
            .summarize_check_suites(&scope.repo_id, &group.head_sha)
            .await
        {
            Ok((total, incomplete, unsuccessful)) => {
                if total == 0 || incomplete > 0 || unsuccessful > 0 {
                    let destroyed = destroy_group_contents_locked(deps, scope, group, true).await?;
                    drop(publication_lock);
                    if destroyed {
                        if let Err(error) = form_group(deps, scope, &group.base_ref, None).await {
                            tracing::warn!(error = %error.message, "merge queue re-form after superseded checks failed");
                        }
                    }
                    return Ok(());
                }
            }
            Err(error) => return Err(db_err(error)),
        }
    }
    let landing_claim_id = landing_claim_id(&group.id);
    if !already_published && entries.iter().any(|entry| entry.tested_head_sha.is_empty()) {
        let destroyed = destroy_group_contents_locked(deps, scope, group, true).await?;
        drop(publication_lock);
        if destroyed {
            if let Err(error) = form_group(deps, scope, &group.base_ref, None).await {
                tracing::warn!(error = %error.message, "merge queue re-form after missing tested head failed");
            }
        }
        return Ok(());
    }
    if base_tip != group.base_sha && !already_published {
        for entry in &entries {
            deps.db
                .release_pull_merge_claim(&entry.pull_id, &landing_claim_id)
                .await
                .map_err(db_err)?;
        }
        let destroyed = destroy_group_contents_locked(deps, scope, group, true).await?;
        drop(publication_lock);
        if destroyed {
            if let Err(error) = form_group(deps, scope, &group.base_ref, None).await {
                tracing::warn!(error = %error.message, "merge queue re-form after base movement failed");
            }
        }
        return Ok(());
    }
    if mode == LandingMode::RecoverPublishedOnly && !already_published {
        return Ok(());
    }
    let mut members = Vec::with_capacity(entries.len());
    let mut claim_requests = Vec::with_capacity(entries.len());
    let mut finalizations = Vec::with_capacity(entries.len());
    for entry in &entries {
        let Some(pull) = load_pull_for_entry(&deps.db, entry).await else {
            let destroyed = destroy_group_contents_locked(deps, scope, group, true).await?;
            drop(publication_lock);
            if destroyed {
                form_group(deps, scope, &group.base_ref, None).await?;
            }
            return Ok(());
        };
        if !already_published {
            let reason = if pull.draft {
                Some("draft")
            } else if pull.state != "open" {
                Some("closed")
            } else if pull.base_ref != entry.base_ref || entry.base_ref != group.base_ref {
                Some("retargeted")
            } else if pull.head_sha != entry.tested_head_sha {
                Some("head_changed")
            } else {
                None
            };
            if let Some(reason) = reason {
                if dequeue_observed_group_member(deps, scope, &pull, entry, group, reason).await? {
                    let destroyed = destroy_group_contents_locked(deps, scope, group, true).await?;
                    drop(publication_lock);
                    if destroyed {
                        if let Err(error) = form_group(deps, scope, &group.base_ref, None).await {
                            tracing::warn!(error = %error.message, "merge queue re-form after member change failed");
                        }
                    }
                }
                return Ok(());
            }
        }
        let claim_id = landing_claim_id.clone();
        let merge_sha = if entry.chain_sha.is_empty() {
            group.head_sha.clone()
        } else {
            entry.chain_sha.clone()
        };
        claim_requests.push(oxidean_db::QueueMergeClaim {
            entry_id: entry.id.clone(),
            pull_id: pull.id.clone(),
            expected_head_sha: entry.tested_head_sha.clone(),
            base_ref: entry.base_ref.clone(),
            claim_id: claim_id.clone(),
            publication_confirmed: already_published,
        });
        finalizations.push(oxidean_db::QueueMergeFinalization {
            entry_id: entry.id.clone(),
            pull_id: pull.id.clone(),
            expected_head_sha: entry.tested_head_sha.clone(),
            merge_commit_sha: merge_sha,
            merged_by: entry.enqueued_by.clone(),
            claim_id,
            publication_confirmed: already_published,
        });
        members.push((entry.clone(), pull));
    }
    let claimed = deps
        .db
        .claim_merge_queue_group(&group.id, &claim_requests)
        .await
        .map_err(db_err)?;
    if !claimed {
        let current = deps.db.find_merge_group(&group.id).await.map_err(db_err)?;
        if current.is_none_or(|g| g.state != "checking") {
            return Ok(());
        }
        return Err(conflict(
            "merge queue group could not claim every pull atomically",
        ));
    }

    if !already_published {
        if let Err(error) = deps
            .git
            .update_ref_if_matches(&bare, &base_ref, &group.base_sha, &group.head_sha)
            .await
        {
            // Git's response may be lost after publication. If reading the ref
            // is also unavailable, retain every claim for a deterministic retry.
            let published = deps
                .git
                .rev_parse(&bare, &base_ref)
                .await
                .map_err(|read_error| {
                    invalid(&format!(
                        "queue landing outcome is unknown ({error}); base read failed ({read_error}); retry the completed check suite"
                    ))
                })?;
            let published_group = published == group.head_sha
                || deps
                    .git
                    .is_ancestor(&bare, &group.head_sha, &published)
                    .await
                    .map_err(|read_error| {
                        invalid(&format!(
                            "queue landing outcome is unknown ({error}); ancestry read failed ({read_error})"
                        ))
                    })?;
            if !published_group {
                if published == group.base_sha {
                    return Err(invalid(
                        "queue publication did not land; retained claims for retry",
                    ));
                }
                for claim in &claim_requests {
                    deps.db
                        .release_pull_merge_claim(&claim.pull_id, &claim.claim_id)
                        .await
                        .map_err(db_err)?;
                }
                let destroyed = destroy_group_contents_locked(deps, scope, group, true).await?;
                drop(publication_lock);
                if destroyed {
                    if let Err(error) = form_group(deps, scope, &group.base_ref, None).await {
                        tracing::warn!(error = %error.message, "merge queue re-form after failed publication failed");
                    }
                }
                return Ok(());
            }
        }
    }

    let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let finalized = deps
        .db
        .finalize_merge_queue_group(&group.id, &finalizations, &now)
        .await
        .map_err(db_err)?;
    if !finalized {
        let current = deps.db.find_merge_group(&group.id).await.map_err(db_err)?;
        if current.is_some_and(|g| g.state == "merged") {
            // Another concurrent lander completed the same group. It owns the
            // one-time event fan-out; do not emit duplicates here.
            return Ok(());
        }
        return Err(invalid(
            "published queue group could not be finalized; retry the completed check suite",
        ));
    }
    drop(publication_lock);

    for (entry, pull) in &members {
        let merge_sha = finalizations
            .iter()
            .find(|item| item.entry_id == entry.id)
            .map(|item| item.merge_commit_sha.as_str())
            .unwrap_or(&group.head_sha);
        let merger = username_of(&deps.db, &entry.enqueued_by)
            .await
            .unwrap_or_else(|| "oxidean[bot]".into());
        crate::pull::refs::sync_merge_ref(
            deps.git.as_ref(),
            &deps.repos_dir,
            &scope.owner,
            &scope.name,
            pull.number,
            merge_sha,
        )
        .await;
        let subject = format!("{} (#{})", pull.title, pull.number);
        crate::repo::record_pr_merge(
            &deps.db,
            &scope.repo_id,
            &entry.enqueued_by,
            &group.base_ref,
            merge_sha,
            pull.number,
            Some(&subject),
        )
        .await;
        if let Ok(pull_bare) =
            crate::git::bare_repo_path(&deps.repos_dir, &scope.owner, &scope.name)
        {
            crate::repo::record_authored_merge(
                &deps.db,
                deps.git.clone(),
                pull_bare,
                &scope.repo_id,
                &group.base_ref,
                merge_sha,
                None,
            )
            .await;
        }
        crate::pull::emit_pull_event_db(
            &deps.db,
            &scope.owner,
            &scope.name,
            &scope.repo_id,
            pull,
            "closed",
            &merger,
            &entry.enqueued_by,
            true,
            &deps.env_name,
            None,
        )
        .await;
        let (head_owner, head_name) = if pull.head_repo_id == pull.repo_id {
            (scope.owner.clone(), scope.name.clone())
        } else {
            repo_coords(&deps.db, &pull.head_repo_id)
                .await
                .map(|s| (s.owner, s.name))
                .unwrap_or_else(|| (scope.owner.clone(), scope.name.clone()))
        };
        crate::pull::notify_actions_for_pull(
            &deps.db,
            deps.git.as_ref(),
            &deps.repos_dir,
            pull,
            &scope.owner,
            &scope.name,
            &head_owner,
            &head_name,
            Some(&entry.enqueued_by),
            deps.job_token_actor,
            crate::actions::PullRequestAction::Closed,
            true,
        )
        .await;
    }

    // The branch just moved — replay the push fan-out a git receive would
    // have produced (API-04 ref events, open-PR base sync, pages rebuild,
    // `push` runs, mirrors). The pusher of record is the enqueuer of the
    // train's last PR (GitHub attributes the queue merge to the merge
    // queue, sender = enqueuer).
    let pusher_id = entries
        .last()
        .map(|e| e.enqueued_by.clone())
        .unwrap_or_default();
    let pusher_login = username_of(&deps.db, &pusher_id)
        .await
        .unwrap_or_else(|| "oxidean[bot]".into());
    let ref_name = format!("refs/heads/{}", group.base_ref);
    let updates = vec![(
        group.base_sha.clone(),
        group.head_sha.clone(),
        ref_name.clone(),
    )];
    let synchronize_updates = if already_published {
        match deps.git.rev_parse(&bare, &base_ref).await {
            Ok(live_tip) => Some(vec![(group.base_sha.clone(), live_tip, ref_name)]),
            Err(error) => {
                tracing::warn!(
                    error = %error,
                    group_id = %group.id,
                    "resolve live queue base for recovery failed; skipping live pull synchronization"
                );
                None
            }
        }
    } else {
        Some(updates.clone())
    };
    crate::webhook::dispatch::notify_ref_events(
        &deps.db,
        &scope.repo_id,
        &scope.owner,
        &scope.name,
        &pusher_login,
        &pusher_id,
        &updates,
        &deps.env_name,
        deps.git.as_ref(),
        &bare,
        false,
    )
    .await;
    if let Some(synchronize_updates) = synchronize_updates.as_deref() {
        crate::pull::synchronize_after_push(
            &deps.db,
            &deps.repos_dir,
            &scope.repo_id,
            &scope.owner,
            &scope.name,
            &pusher_login,
            &pusher_id,
            synchronize_updates,
            &deps.env_name,
            false,
        )
        .await;
        crate::pages::rebuild_after_push(
            &deps.db,
            deps.git.as_ref(),
            &deps.repos_dir,
            &deps.pages_dir,
            &deps.env_name,
            &scope.repo_id,
            &scope.owner,
            &pusher_id,
            synchronize_updates,
            false,
            deps.actions_enabled,
        )
        .await;
    }
    crate::actions::notify_push_actions(
        &deps.db,
        deps.git.clone(),
        &deps.repos_dir,
        &scope.repo_id,
        &scope.owner,
        &scope.name,
        (!pusher_id.is_empty()).then_some(pusher_id.as_str()),
        &updates,
        deps.actions_enabled,
    )
    .await;
    crate::mirror::notify_mirror_after_local_mutation(
        deps.db.clone(),
        deps.git.clone(),
        deps.repos_dir.clone(),
        scope.repo_id.clone(),
    );
    if let Err(error) = form_group(deps, scope, &group.base_ref, None).await {
        tracing::warn!(error = %error.message, "merge queue re-form after landing failed");
    }
    Ok(())
}

/// Whether the group's tested head is already contained in the base — the
/// same publication test [`land_group_with_mode`] runs under the fence, used
/// here to decide if a suite completion must recover instead of resolve.
async fn group_head_published(
    deps: &MqDeps,
    scope: &QueueScope,
    group: &MergeGroupRow,
) -> Result<bool, AppError> {
    let bare = bare_repo_path(&deps.repos_dir, &scope.owner, &scope.name)?;
    let base_ref = format!("refs/heads/{}", group.base_ref);
    let base_tip = deps
        .git
        .rev_parse(&bare, &base_ref)
        .await
        .map_err(|error| invalid(&format!("read queue base before suite resolution: {error}")))?;
    if base_tip == group.head_sha {
        return Ok(true);
    }
    if base_tip == group.base_sha {
        return Ok(false);
    }
    deps.git
        .is_ancestor(&bare, &group.head_sha, &base_tip)
        .await
        .map_err(|error| invalid(&format!("check queue landing ancestry: {error}")))
}

/// Check-suite completion seam — [`crate::check`] calls this whenever a
/// suite rolls `completed`. A `checking` group resolves only once *every*
/// suite on its head finishes (GitHub requires the whole group check set):
/// all `success`/`skipped` lands the train (base fast-forwards to the
/// verified chain — the tested commits become history); any other
/// conclusion destroys the group and dequeues its entries `failed_checks`.
pub async fn after_suite_completed(
    deps: &MqDeps,
    suite_repo_id: &str,
    suite_head_sha: &str,
    suite_conclusion: &str,
) {
    let Some(group) = deps
        .db
        .find_checking_merge_group_for_head(suite_repo_id, suite_head_sha)
        .await
        .ok()
        .flatten()
    else {
        return;
    };
    let Some(scope) = repo_coords(&deps.db, suite_repo_id).await else {
        return;
    };
    // A group whose tested head already landed (Git published but the DB
    // finalization failed) must finalize, not tear down — even when the
    // newest suite summary is no longer green. Only run the recovery pass
    // when the base actually contains the group head; the unpublished path
    // keeps its suite-driven land/destroy decision below.
    match group_head_published(deps, &scope, &group).await {
        Ok(true) => {
            if let Err(error) = resolve_group_after_base_push(deps, &scope, &group).await {
                tracing::warn!(
                    error = %error.message,
                    head_sha = suite_head_sha,
                    "merge queue published-group recovery failed (soft-fail)"
                );
            }
            return;
        }
        Ok(false) => {}
        Err(error) => {
            tracing::warn!(
                error = %error.message,
                head_sha = suite_head_sha,
                "merge queue published-group check failed (soft-fail)"
            );
            return;
        }
    }
    let (total, incomplete, unsuccessful) = match deps
        .db
        .summarize_check_suites(suite_repo_id, suite_head_sha)
        .await
    {
        Ok(summary) => summary,
        Err(error) => {
            tracing::warn!(error = %error, head_sha = suite_head_sha, "merge queue suite summary failed");
            return;
        }
    };
    // A failing suite decides immediately; otherwise the group waits for
    // every suite on the head to report in.
    let failed_now = suite_conclusion != "success" && suite_conclusion != "skipped";
    if !failed_now && incomplete > 0 {
        return;
    }
    let success = !failed_now && total > 0 && incomplete == 0 && unsuccessful == 0;
    let result = if success {
        land_group(deps, &scope, &group).await
    } else {
        destroy_group(deps, &scope, &group, false).await
    };
    if let Err(e) = result {
        tracing::warn!(
            error = %e.message,
            head_sha = suite_head_sha,
            "merge queue group resolution failed (soft-fail)"
        );
    }
}

/// Post-receive seam: recover a published group when the base contains its
/// head; otherwise invalidate and re-form on the new tip.
pub async fn after_base_pushed(deps: &MqDeps, repo_id: &str, base_ref: &str) {
    let landed = async {
        let Some(group) = deps
            .db
            .find_checking_merge_group(repo_id, base_ref)
            .await
            .map_err(db_err)?
        else {
            return Ok(());
        };
        let Some(scope) = repo_coords(&deps.db, repo_id).await else {
            return Ok(());
        };
        resolve_group_after_base_push(deps, &scope, &group).await
    }
    .await;
    if let Err(e) = landed {
        tracing::warn!(
            error = %e.message,
            repo_id,
            base_ref,
            "merge queue base-push invalidation failed (soft-fail)"
        );
    }
}

/// PR head moved (`synchronize_pull_after_head_move` calls this after the
/// stored head updates) — the queued commit is stale; GitHub removes the
/// PR from the queue.
pub async fn after_pull_head_moved(
    deps: &MqDeps,
    repo_id: &str,
    pull: &PullRow,
    sender_login: &str,
    sender_id: &str,
) {
    dequeue_entry_for_pull(deps, repo_id, pull, "head_changed", sender_login, sender_id).await;
}

/// PR closed without merging — GitHub removes it from the queue.
pub async fn after_pull_closed(
    deps: &MqDeps,
    repo_id: &str,
    pull: &PullRow,
    sender_login: &str,
    sender_id: &str,
) {
    dequeue_entry_for_pull(deps, repo_id, pull, "closed", sender_login, sender_id).await;
}

pub async fn dequeue_entry_for_draft_transition(
    deps: &MqDeps,
    repo_id: &str,
    pull: &PullRow,
    entry_id: &str,
    sender_login: &str,
    sender_id: &str,
) {
    let reason = "draft";
    let result: Result<(), AppError> = async {
        let Some(scope) = repo_coords(&deps.db, repo_id).await else {
            return Ok(());
        };
        // The publication fence is keyed by repository id — a rename
        // cannot split it between stale and fresh bare coordinates.
        let fence = crate::git::merge_publication_fence_dir(&deps.repos_dir, &scope.repo_id);
        let publication_lock = deps
            .git
            .lock_merge_publications(&fence)
            .await
            .map_err(|error| invalid(&format!("merge queue publication fence failed: {error}")))?;
        let Some(current_pull) = deps.db.find_pull_by_id(&pull.id).await.map_err(db_err)? else {
            return Ok(());
        };
        if current_pull.state != "open" || !current_pull.draft {
            return Ok(());
        }
        let Some(entry) = deps
            .db
            .find_merge_queue_entry(entry_id)
            .await
            .map_err(db_err)?
        else {
            return Ok(());
        };
        if entry.pull_id != pull.id || entry.state != "queued" {
            return Ok(());
        }
        let Some(updated) = deps
            .db
            .dequeue_merge_queue_entry_for_draft_transition(entry_id, &pull.id, reason)
            .await
            .map_err(db_err)?
        else {
            return Ok(());
        };
        if updated.state != "dequeued" {
            return Ok(());
        }
        emit_pull_queue_event(
            deps,
            &scope,
            pull,
            "dequeued",
            Some(reason),
            sender_login,
            sender_id,
        )
        .await;
        let mut reform_base = None;
        if let Some(group_id) = updated.group_id.as_deref() {
            if let Some(group) = deps.db.find_merge_group(group_id).await.map_err(db_err)? {
                if group.state == "checking"
                    && destroy_group_contents_locked(deps, &scope, &group, true).await?
                {
                    reform_base = Some(group.base_ref);
                }
            }
        }
        drop(publication_lock);
        if let Some(base_ref) = reform_base {
            form_group(deps, &scope, &base_ref, None).await?;
        }
        Ok(())
    }
    .await;
    if let Err(error) = result {
        tracing::warn!(
            error = %error.message,
            pull = pull.number,
            reason,
            "merge queue auto-dequeue failed (soft-fail)"
        );
    }
}

/// Dequeue a pull's live entry — shared by every auto-remove reason
/// (`head_moved`, `closed`, `retargeted`). Emits `pull_request` `dequeued`
/// and tears down the riding `checking` group (members stay queued).
pub async fn dequeue_entry_for_pull(
    deps: &MqDeps,
    repo_id: &str,
    pull: &PullRow,
    reason: &str,
    sender_login: &str,
    sender_id: &str,
) {
    let result: Result<(), AppError> = async {
        let Some(scope) = repo_coords(&deps.db, repo_id).await else {
            return Ok(());
        };
        // The publication fence is keyed by repository id — a rename
        // cannot split it between stale and fresh bare coordinates.
        let fence = crate::git::merge_publication_fence_dir(&deps.repos_dir, &scope.repo_id);
        let publication_lock = deps
            .git
            .lock_merge_publications(&fence)
            .await
            .map_err(|error| invalid(&format!("merge queue publication fence failed: {error}")))?;
        let Some(entry) = deps
            .db
            .find_queued_entry_for_pull(&pull.id)
            .await
            .map_err(db_err)?
        else {
            return Ok(());
        };
        let Some(updated) = deps
            .db
            .set_merge_queue_entry_state(&entry.id, "dequeued", reason)
            .await
            .map_err(db_err)?
        else {
            return Ok(());
        };
        if updated.state != "dequeued" {
            // The group's all-or-none publisher owns the pull; do not detach
            // its queue entry while Git publication is in flight.
            return Ok(());
        }
        emit_pull_queue_event(
            deps,
            &scope,
            pull,
            "dequeued",
            Some(reason),
            sender_login,
            sender_id,
        )
        .await;
        let mut reform_base = None;
        if let Some(gid) = updated.group_id.as_deref() {
            if let Some(group) = deps.db.find_merge_group(gid).await.map_err(db_err)? {
                if group.state == "checking"
                    && destroy_group_contents_locked(deps, &scope, &group, true).await?
                {
                    reform_base = Some(group.base_ref);
                }
            }
        }
        drop(publication_lock);
        if let Some(base_ref) = reform_base {
            form_group(deps, &scope, &base_ref, None).await?;
        }
        Ok(())
    }
    .await;
    if let Err(e) = result {
        tracing::warn!(
            error = %e.message,
            pull = pull.number,
            reason,
            "merge queue auto-dequeue failed (soft-fail)"
        );
    }
}

async fn dequeue_observed_group_member(
    deps: &MqDeps,
    scope: &QueueScope,
    pull: &PullRow,
    entry: &oxidean_db::MergeQueueEntryRow,
    group: &MergeGroupRow,
    reason: &str,
) -> Result<bool, AppError> {
    let Some(updated) = deps
        .db
        .dequeue_merge_queue_entry_for_group_member(&entry.id, &pull.id, &group.id, reason)
        .await
        .map_err(db_err)?
    else {
        return Ok(false);
    };
    if updated.state != "dequeued" {
        return Ok(false);
    }
    emit_pull_queue_event(
        deps,
        scope,
        pull,
        "dequeued",
        Some(reason),
        "oxidean[bot]",
        "",
    )
    .await;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::landing_claim_id;

    #[test]
    fn landing_claim_fits_mysql_claim_columns() {
        assert_eq!(landing_claim_id(&"a".repeat(36)).len(), 36);
    }
}
