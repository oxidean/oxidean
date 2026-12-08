//! `pull.suggestions.apply` / `pull.suggestions.apply_batch` — COL-08
//! suggested-change blocks (GitHub parity). The server parses
//! ````suggestion` fences out of the stored comment body — the client never
//! supplies replacement content — splices the comment's RIGHT-side line
//! anchor at the current head tip, and lands a signed commit on the head
//! branch with the same post-push fan-out as a receive-pack.

use std::collections::{BTreeMap, BTreeSet};

use oxidean_core::{
    AppError, ApplyPullSuggestionBatchRequest, ApplyPullSuggestionBatchResponse,
    ApplyPullSuggestionRequest, ApplyPullSuggestionResponse,
};
use oxidean_db::{PullCommentRow, PullRow, UserRow};
use oxidean_git::{DiffResult, FileChange, TreeEntry, TreeEntryKind};

use oxidean_api_core::auth::gate::require_verified;
use oxidean_api_core::git::{bare_repo_path, branch_tip, web_flow::ensure_web_flow_key};
use oxidean_api_core::protection::{effective_for_branch, evaluate_push, ProtectionIntent};
use oxidean_api_core::pull::{acl, db_err, load_pull_in_repo};
use oxidean_api_core::repo::files::{file_git_err, normalize_edit_path};
use oxidean_api_core::repo::{capability_env_label, meets, not_found, Capability};
use oxidean_api_core::rpc::RpcCtx;

use crate::update_branch::{require_head_repo_token_scope, resolve_head};

/// Maximum number of comments accepted by one `apply_batch` call.
pub const MAX_BATCH_SUGGESTIONS: usize = 30;
/// Maximum contents of a file that can be loaded for a suggestion rewrite.
const MAX_SUGGESTION_FILE_BYTES: u64 = 8 * 1024 * 1024;
const MAX_SUGGESTION_MESSAGE_BYTES: usize = 65_535;

fn suggestion_not_found() -> AppError {
    AppError::new(
        "pull.suggestion_not_found",
        "no suggestion block at that index",
    )
}

fn suggestion_invalid(msg: impl Into<String>) -> AppError {
    AppError::new("pull.suggestion_invalid", msg.into())
}

fn validate_suggestion_target(entry: &TreeEntry) -> Result<(), AppError> {
    if entry.kind != TreeEntryKind::Blob || entry.mode != "100644" {
        return Err(suggestion_invalid(
            "suggestions apply only to regular non-executable files",
        ));
    }
    Ok(())
}

fn head_tree_entry(entry: Option<TreeEntry>) -> Result<TreeEntry, AppError> {
    entry.ok_or_else(|| suggestion_invalid("suggestion target path is absent from the head tree"))
}

fn validate_suggestion_blob_size(size: u64) -> Result<(), AppError> {
    if size > MAX_SUGGESTION_FILE_BYTES {
        return Err(suggestion_invalid(format!(
            "suggestion target exceeds the {} MiB size limit",
            MAX_SUGGESTION_FILE_BYTES / (1024 * 1024)
        )));
    }
    Ok(())
}

fn validate_suggestion_message(message: &str) -> Result<(), AppError> {
    if message.contains('\0') {
        return Err(AppError::new(
            "rpc.bad_input",
            "commit message contains a NUL byte",
        ));
    }
    if message.len() > MAX_SUGGESTION_MESSAGE_BYTES {
        return Err(AppError::new(
            "rpc.bad_input",
            format!("commit message exceeds the {MAX_SUGGESTION_MESSAGE_BYTES} byte limit"),
        ));
    }
    Ok(())
}

fn suggestion_out_of_range() -> AppError {
    AppError::new(
        "pull.suggestion_out_of_range",
        "suggestion range exceeds the file at the head tip",
    )
}

fn suggestion_overlap() -> AppError {
    AppError::new(
        "pull.suggestion_overlap",
        "suggestions in the same file must not overlap",
    )
}

fn suggestion_noop(path: &str, line: i64) -> AppError {
    AppError::new(
        "pull.suggestion_noop",
        format!("suggestion for {path}:{line} makes no change"),
    )
}

fn suggestion_batch_too_large() -> AppError {
    AppError::new(
        "rpc.bad_input",
        format!("comment_ids exceeds the limit of {MAX_BATCH_SUGGESTIONS}"),
    )
}

/// One parsed ````suggestion` block: the suggestion's replacement text plus
/// its position among suggestion fences in the body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SuggestionBlock {
    /// Replacement lines joined by `\n` (no trailing newline). Empty = the
    /// author proposes deleting the anchored range.
    pub body: String,
}

/// Scan markdown source for ````suggestion` fenced code blocks. Only top-level
/// fences count — a `suggestion` info string inside another fence is code
/// content, and quoted fences (`> ``` `) are not suggestion-eligible, matching
/// GitHub's comment pipeline.
///
/// Grammar (GFM): an opener is ≤3-space indentation then 3+ backticks or
/// tildes whose info string trims to exactly `suggestion`; the closer is a
/// run of the same fence char at least as long as the opener. Content lines
/// lose up to the opener's indentation.
pub fn suggestion_blocks(body: &str) -> Vec<SuggestionBlock> {
    let mut out = Vec::new();
    let lines: Vec<&str> = body.lines().collect();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        let indent = line.chars().take_while(|c| *c == ' ').count();
        let stripped = &line[indent..];
        let Some((fence_ch, fence_len)) = fence_marker(stripped) else {
            i += 1;
            continue;
        };
        if indent > 3 {
            // GFM: >3-space indentation makes it a code block, not a fence.
            i += 1;
            continue;
        }
        let info = stripped[fence_len..].trim();
        if fence_ch == '`' && info.contains('`') {
            i += 1;
            continue;
        }
        if info != "suggestion" {
            // Skip the whole non-suggestion fence so a `suggestion` opener
            // nested inside regular code doesn't count.
            i += 1;
            while i < lines.len() && !is_fence_close(lines[i], fence_ch, fence_len) {
                i += 1;
            }
            i += 1; // consume the closer (or EOF)
            continue;
        }
        // Collect the suggestion body until its closer.
        i += 1;
        let mut content_lines = Vec::new();
        while i < lines.len() && !is_fence_close(lines[i], fence_ch, fence_len) {
            content_lines.push(strip_indent(lines[i], indent));
            i += 1;
        }
        i += 1; // consume the closer (or EOF)
        let mut buf = content_lines.join("\n");
        if content_lines.len() > 1 && content_lines.last().is_some_and(|line| line.is_empty()) {
            buf.push('\n');
        }
        out.push(SuggestionBlock { body: buf });
    }
    out
}

/// Parse the inclusive new-side line range from a unified-diff hunk header.
fn new_hunk_range(header: &str) -> Option<(i64, i64)> {
    let fields = header.strip_prefix("@@ ")?.split_once(" @@")?.0;
    let new_range = fields.split_whitespace().nth(1)?.strip_prefix('+')?;
    let (start, count) = match new_range.split_once(',') {
        Some((start, count)) => (start.parse::<i64>().ok()?, count.parse::<i64>().ok()?),
        None => (new_range.parse::<i64>().ok()?, 1),
    };
    if start < 1 || count < 1 {
        return None;
    }
    let end = start.checked_add(count.checked_sub(1)?)?;
    Some((start, end))
}

/// True only when the entire RIGHT-side anchor is contained by one diff hunk.
fn anchor_in_diff_hunks(patch: &str, start_line: i64, end_line: i64) -> bool {
    if start_line < 1 || end_line < start_line {
        return false;
    }
    patch
        .lines()
        .filter_map(new_hunk_range)
        .any(|(start, end)| start_line >= start && end_line <= end)
}

/// Leading fence marker on a trimmed line: ` ``` `/` ~~~ ` runs of length ≥3.
/// Returns `(fence_char, run_length)`.
fn fence_marker(trimmed: &str) -> Option<(char, usize)> {
    let ch = trimmed.chars().next()?;
    if ch != '`' && ch != '~' {
        return None;
    }
    let len = trimmed.chars().take_while(|c| *c == ch).count();
    (len >= 3).then_some((ch, len))
}

/// Closer line: only the fence char (allowing GFM's ≤3-space indentation and
/// trailing whitespace), run length ≥ opener length.
fn is_fence_close(line: &str, fence_ch: char, fence_len: usize) -> bool {
    let indent = line.chars().take_while(|ch| *ch == ' ').count();
    if indent > 3 {
        return false;
    }
    let t = line[indent..].trim_end_matches(' ');
    !t.is_empty() && t.chars().all(|c| c == fence_ch) && t.chars().count() >= fence_len
}

/// GFM content de-indent: drop up to `indent` leading spaces.
fn strip_indent(line: &str, indent: usize) -> &str {
    let mut n = 0;
    let mut byte = 0;
    for c in line.chars() {
        if c == ' ' && n < indent {
            n += 1;
            byte += 1;
        } else {
            break;
        }
    }
    &line[byte..]
}

/// The anchor + replacement extracted from one comment row.
#[derive(Clone)]
struct ResolvedSuggestion {
    path: String,
    /// 1-based first line of the replaced range.
    start_line: i64,
    /// 1-based last line (inclusive).
    end_line: i64,
    suggestion: String,
    /// Comment author — drives the Co-authored-by trailer.
    author_id: String,
}

/// Validate that `row` is a submitted, RIGHT-side line-anchored comment on
/// `pull` and pull its `index`-th suggestion block.
fn validate_anchor_range(start_line: i64, end_line: i64) -> Result<(), AppError> {
    if start_line > end_line {
        Err(suggestion_invalid("suggestion range is invalid"))
    } else {
        Ok(())
    }
}

fn resolve_suggestion(
    row: &PullCommentRow,
    pull: &PullRow,
    index: usize,
    head_tip: &str,
) -> Result<ResolvedSuggestion, AppError> {
    if row.pull_id != pull.id {
        return Err(AppError::new("pull.comment_not_found", "Comment not found"));
    }
    if row.pending {
        return Err(suggestion_invalid(
            "pending review drafts cannot carry suggestions",
        ));
    }
    if row.outdated {
        return Err(suggestion_invalid(
            "suggestion is on an outdated diff position",
        ));
    }
    if row.commit_sha.as_deref() != Some(head_tip) {
        return Err(suggestion_invalid(
            "suggestion is anchored to a different head commit",
        ));
    }
    if row.side.as_deref() != Some("RIGHT") {
        return Err(suggestion_invalid(
            "suggestions require a RIGHT-side line anchor",
        ));
    }
    let Some(line) = row.line else {
        return Err(suggestion_invalid(
            "suggestions require a line-anchored comment",
        ));
    };
    let path = row.path.as_deref().map(str::trim).unwrap_or_default();
    if path.is_empty() {
        return Err(suggestion_invalid(
            "suggestions require a file-anchored comment",
        ));
    }
    let path = normalize_edit_path(path)?;
    let start_line = row.start_line.unwrap_or(line);
    validate_anchor_range(start_line, line)?;
    let blocks = suggestion_blocks(&row.body);
    let Some(block) = blocks.get(index) else {
        return Err(suggestion_not_found());
    };
    Ok(ResolvedSuggestion {
        path,
        start_line,
        end_line: line,
        suggestion: block.body.clone(),
        author_id: row.author_id.clone(),
    })
}

/// Splice `lines[start..=end]` (1-based inclusive) out of `content`,
/// substituting `replacement` (empty = delete the range). Retained line
/// endings survive; replacement lines use the file's dominant line ending.
fn dominant_line_ending(content: &str) -> &'static str {
    let crlf = content.match_indices("\r\n").count();
    let lf = content.bytes().filter(|byte| *byte == b'\n').count() - crlf;
    if crlf > lf {
        "\r\n"
    } else {
        "\n"
    }
}

fn normalize_line_endings(text: &str, line_ending: &str) -> String {
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    if line_ending == "\r\n" {
        normalized.replace('\n', "\r\n")
    } else {
        normalized
    }
}

fn splice_lines(
    content: &str,
    start: i64,
    end: i64,
    replacement: &str,
) -> Result<String, AppError> {
    splice_lines_with_line_ending(
        content,
        start,
        end,
        replacement,
        dominant_line_ending(content),
    )
}

fn splice_lines_with_line_ending(
    content: &str,
    start: i64,
    end: i64,
    replacement: &str,
    line_ending: &str,
) -> Result<String, AppError> {
    let pieces: Vec<&str> = content.split_inclusive('\n').collect();
    if start < 1 || end < start || end as usize > pieces.len() {
        return Err(suggestion_out_of_range());
    }
    let s = (start - 1) as usize;
    let e = end as usize; // exclusive
    let replaced_ended_nl = pieces[e - 1].ends_with('\n');
    let replacement = normalize_line_endings(replacement, line_ending);
    let mut out = String::with_capacity(content.len() + replacement.len());
    for piece in &pieces[..s] {
        out.push_str(piece);
    }
    if !replacement.is_empty() {
        out.push_str(&replacement);
        if !replacement.ends_with('\n') && (e < pieces.len() || replaced_ended_nl) {
            out.push_str(line_ending);
        }
    }
    for piece in &pieces[e..] {
        out.push_str(piece);
    }
    Ok(out)
}

/// Shared gates for both apply RPCs: verified user, open PR, and the
/// update-branch permission model — Write+ on the head repo OR Write+ on the
/// base repo (maintainer parity), with the head branch's protection rules
/// evaluated as a Push intent.
async fn gate(
    ctx: &RpcCtx,
    owner: &str,
    name: &str,
    number: i64,
) -> Result<(PullRow, ApplyContextParts), AppError> {
    let accessible = acl::resolve_for_read(ctx, owner, name).await?;
    oxidean_api_core::repo::ensure_not_archived(&accessible)?;
    let pull = load_pull_in_repo(ctx, &accessible.row.id, number).await?;
    if pull.state != "open" {
        return Err(AppError::new(
            "pull.invalid_state",
            "suggestions can only apply to open pull requests",
        ));
    }
    let (head_repo, head_slug, head_cap) = resolve_head(ctx, &accessible, &pull).await?;
    require_head_repo_token_scope(ctx, &head_repo).await?;
    if head_repo.archived {
        return Err(oxidean_api_core::repo::archived_error());
    }
    if !meets(accessible.capability, Capability::Write) && !meets(head_cap, Capability::Write) {
        return Err(not_found());
    }
    let head_bare = bare_repo_path(&ctx.repos_dir, &head_slug, &head_repo.name)?;
    let base_bare = bare_repo_path(
        &ctx.repos_dir,
        &accessible.owner_username,
        &accessible.row.name,
    )?;
    let head_tip = branch_tip(ctx.git.as_ref(), &head_bare, &pull.head_ref)
        .await?
        .ok_or_else(|| AppError::new("pull.head_unavailable", "head branch is unavailable"))?;
    // Head-branch protection up front — `commit_files`'s update hook
    // re-verifies against races, same contract as web file edits.
    let eff = effective_for_branch(&ctx.db, &head_repo.id, &pull.head_ref).await?;
    evaluate_push(&eff, ProtectionIntent::Push, head_cap)?;
    Ok((
        pull,
        ApplyContextParts {
            head_repo,
            head_slug,
            head_cap,
            head_bare,
            base_bare,
            head_tip,
        },
    ))
}

struct ApplyContextParts {
    head_repo: oxidean_db::RepositoryRow,
    head_slug: String,
    head_cap: Option<Capability>,
    head_bare: std::path::PathBuf,
    base_bare: std::path::PathBuf,
    head_tip: String,
}

/// Reject comments whose complete RIGHT-side range is not represented by a
/// hunk in the pull request diff at the current head tip. Any failed or
/// truncated diff read fails closed.
async fn current_pull_diff(
    ctx: &RpcCtx,
    pull: &PullRow,
    parts: &ApplyContextParts,
) -> Result<DiffResult, AppError> {
    if pull.head_repo_id != pull.repo_id {
        ctx.git
            .fetch_ref_from(&parts.base_bare, &parts.head_bare, &parts.head_tip)
            .await
            .map_err(|error| {
                tracing::warn!(%error, "could not fetch fork head for suggestion diff");
                suggestion_invalid(
                    "could not verify suggestion anchor against the pull request diff",
                )
            })?;
    }
    let live_base_sha = branch_tip(ctx.git.as_ref(), &parts.base_bare, &pull.base_ref)
        .await?
        .ok_or_else(|| suggestion_invalid("pull base branch is unavailable"))?;
    let diff = ctx
        .git
        .diff(&parts.base_bare, &live_base_sha, &parts.head_tip)
        .await
        .map_err(|error| {
            tracing::warn!(%error, "could not verify suggestion against pull diff");
            suggestion_invalid("could not verify suggestion anchor against the pull request diff")
        })?;
    if diff.truncated {
        return Err(suggestion_invalid(
            "pull request diff was truncated; suggestion anchor cannot be verified",
        ));
    }
    Ok(diff)
}

fn validate_anchor_eof(content: &str, end_line: i64) -> Result<(), AppError> {
    let line_count = content.split_inclusive('\n').count();
    if end_line < 1 || end_line as usize > line_count {
        return Err(suggestion_out_of_range());
    }
    Ok(())
}

fn validate_diff_anchor(
    diff: &DiffResult,
    suggestion: &ResolvedSuggestion,
) -> Result<(), AppError> {
    let valid = diff.files.iter().any(|file| {
        file.path == suggestion.path
            && anchor_in_diff_hunks(&file.patch, suggestion.start_line, suggestion.end_line)
    });
    if !valid {
        return Err(suggestion_invalid(
            "suggestion anchor is outside the current pull request diff",
        ));
    }
    Ok(())
}

/// Read the UTF-8 file text at the head tip.
async fn head_file_text(
    ctx: &RpcCtx,
    parts: &ApplyContextParts,
    path: &str,
) -> Result<String, AppError> {
    let entry = ctx
        .git
        .ls_tree_entry(&parts.head_bare, &parts.head_tip, path)
        .await
        .map_err(|error| {
            tracing::warn!(%error, "could not inspect head tree for suggestion target");
            suggestion_invalid("could not safely inspect the head tree for this suggestion")
        })?;
    let entry = head_tree_entry(entry)?;
    validate_suggestion_target(&entry)?;
    let size = entry.size.ok_or_else(|| {
        suggestion_invalid("could not safely inspect the head tree for this suggestion")
    })?;
    validate_suggestion_blob_size(size)?;
    let bytes = ctx
        .git
        .cat_blob(&parts.head_bare, &parts.head_tip, path)
        .await
        .map_err(file_git_err)?;
    String::from_utf8(bytes)
        .map_err(|_| suggestion_invalid("suggestions apply to UTF-8 files only"))
}

/// Signed commit + the same post-push fan-out a receive-pack performs on the
/// head repo: activity rows, push webhook, PR synchronize bookkeeping,
/// Actions dispatch, mirror sync.
async fn commit_to_head(
    ctx: &RpcCtx,
    pull: &PullRow,
    parts: &ApplyContextParts,
    user: &UserRow,
    message: &str,
    changes: Vec<FileChange>,
) -> Result<String, AppError> {
    let signing_key = ensure_web_flow_key().await.map_err(|e| {
        tracing::error!(error = %e, "web-flow signing key unavailable for suggestion commit");
        AppError::new(
            "repo.git_signing_unavailable",
            "web-flow signing key is unavailable",
        )
    })?;
    let author_name = oxidean_api_core::repo::author_resolve::safe_git_author_name(
        &user.display_name,
        &user.username,
    );
    let result = ctx
        .git
        .commit_files_with_expected_base(
            &parts.head_bare,
            &pull.head_ref,
            // `base` is a *branch name* — the in-place tip the commit builds
            // on; passing the tip sha would read refs/heads/<sha> and also
            // trip the new-branch guard when branch != base.
            &pull.head_ref,
            message,
            &changes,
            &author_name,
            &user.email,
            Some(signing_key.as_path()),
            capability_env_label(parts.head_cap),
            Some(&parts.head_tip),
        )
        .await
        .map_err(file_git_err)?;

    let ref_name = format!("refs/heads/{}", pull.head_ref);
    let before = result
        .base_sha
        .clone()
        .unwrap_or_else(|| oxidean_api_core::repo::files::ZERO_OID.to_string());
    let updates = vec![(before, result.sha.clone(), ref_name)];
    oxidean_api_core::repo::record_ref_updates(
        &ctx.db,
        &parts.head_repo.id,
        &user.id,
        &updates,
        Some(ctx.git.clone()),
        Some(parts.head_bare.as_path()),
    )
    .await;
    oxidean_api_core::webhook::dispatch::notify_push(
        &ctx.db,
        &parts.head_repo.id,
        &parts.head_slug,
        &parts.head_repo.name,
        &user.username,
        &user.id,
        &updates,
        &ctx.env_name,
    )
    .await;
    oxidean_api_core::pull::synchronize_after_push(
        &ctx.db,
        &ctx.repos_dir,
        &parts.head_repo.id,
        &parts.head_slug,
        &parts.head_repo.name,
        &user.username,
        &user.id,
        &updates,
        &ctx.env_name,
        oxidean_api_core::actions::events::rpc_caller_is_job_token(ctx),
    )
    .await;
    // GITHUB_TOKEN parity — job-token commits never start `push` runs.
    if !oxidean_api_core::actions::events::rpc_caller_is_job_token(ctx) {
        oxidean_api_core::actions::notify_push_actions(
            &ctx.db,
            ctx.git.clone(),
            &ctx.repos_dir,
            &parts.head_repo.id,
            &parts.head_slug,
            &parts.head_repo.name,
            Some(&user.id),
            &updates,
            oxidean_api_core::actions::env_actions_enabled(),
        )
        .await;
    }
    oxidean_api_core::pages::rebuild_after_push(
        &ctx.db,
        ctx.git.as_ref(),
        &ctx.repos_dir,
        &ctx.pages_dir,
        &ctx.env_name,
        &parts.head_repo.id,
        &parts.head_slug,
        &user.id,
        &updates,
        oxidean_api_core::actions::events::rpc_caller_is_job_token(ctx),
        oxidean_api_core::actions::env_actions_enabled(),
    )
    .await;
    oxidean_api_core::mirror::notify_mirror_after_local_mutation(
        ctx.db.clone(),
        ctx.git.clone(),
        ctx.repos_dir.clone(),
        parts.head_repo.id.clone(),
    );
    Ok(result.sha)
}

/// `{id}+{username}@users.noreply.<host>` — GitHub's co-author noreply shape;
/// resolvable back to the user by `repo::author_resolve`.
fn coauthor_email(author: &UserRow) -> String {
    format!(
        "{}+{}@users.noreply.{}",
        author.id,
        author.username,
        oxidean_api_core::repo::author_resolve::noreply_host()
    )
}

/// Append `Co-authored-by` trailers for each distinct suggestion author who
/// isn't the applier (GitHub parity — the applier is already the commit
/// author).
async fn message_with_coauthors(
    ctx: &RpcCtx,
    base: &str,
    suggestion_authors: &[String],
    applier_id: &str,
) -> String {
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut trailers = Vec::new();
    for id in suggestion_authors {
        if id == applier_id || !seen.insert(id.clone()) {
            continue;
        }
        if let Ok(Some(u)) = ctx.db.find_user_by_id(id).await {
            let name = oxidean_api_core::repo::author_resolve::safe_git_author_name(
                &u.display_name,
                &u.username,
            );
            trailers.push(format!("Co-authored-by: {name} <{}>", coauthor_email(&u)));
        }
    }
    if trailers.is_empty() {
        base.to_string()
    } else {
        format!("{base}\n\n{}", trailers.join("\n"))
    }
}

#[cfg(test)]
mod suggestion_target_tests {
    use oxidean_git::{TreeEntry, TreeEntryKind};

    use super::validate_suggestion_target;

    fn entry(mode: &str, kind: TreeEntryKind) -> TreeEntry {
        TreeEntry {
            mode: mode.into(),
            kind,
            oid: String::new(),
            name: "file".into(),
            size: None,
        }
    }

    #[test]
    fn suggestion_targets_must_be_regular_non_executable_blobs() {
        assert!(validate_suggestion_target(&entry("100644", TreeEntryKind::Blob)).is_ok());
        assert!(validate_suggestion_target(&entry("100755", TreeEntryKind::Blob)).is_err());
        assert!(validate_suggestion_target(&entry("120000", TreeEntryKind::Blob)).is_err());
        assert!(validate_suggestion_target(&entry("160000", TreeEntryKind::Commit)).is_err());
    }
}

/// `pull.suggestions.apply` — one ````suggestion` block → one head commit.
pub async fn apply(
    ctx: &RpcCtx,
    input: serde_json::Value,
) -> Result<ApplyPullSuggestionResponse, AppError> {
    let user = require_verified(ctx).await?;
    let req: ApplyPullSuggestionRequest = serde_json::from_value(input).map_err(|e| {
        AppError::new(
            "rpc.bad_input",
            format!("invalid pull.suggestions.apply input: {e}"),
        )
    })?;
    if let Some(message) = req.message.as_deref() {
        validate_suggestion_message(message)?;
    }
    let (pull, parts) = gate(ctx, &req.owner, &req.name, req.number).await?;
    let index = req.suggestion_index.unwrap_or(0);
    if index < 0 {
        return Err(suggestion_not_found());
    }
    let row = ctx
        .db
        .find_pull_comment_by_id(&req.comment_id)
        .await
        .map_err(db_err)?
        .ok_or_else(|| AppError::new("pull.comment_not_found", "Comment not found"))?;
    let suggestion = resolve_suggestion(&row, &pull, index as usize, &parts.head_tip)?;
    let content = head_file_text(ctx, &parts, &suggestion.path).await?;
    validate_anchor_eof(&content, suggestion.end_line)?;
    let diff = current_pull_diff(ctx, &pull, &parts).await?;
    validate_diff_anchor(&diff, &suggestion)?;
    let new_content = splice_lines(
        &content,
        suggestion.start_line,
        suggestion.end_line,
        &suggestion.suggestion,
    )?;
    if new_content == content {
        return Err(suggestion_noop(&suggestion.path, suggestion.start_line));
    }
    let base_message = req
        .message
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Apply suggestion from code review");
    let message =
        message_with_coauthors(ctx, base_message, &[suggestion.author_id], &user.id).await;
    validate_suggestion_message(&message)?;
    let sha = commit_to_head(
        ctx,
        &pull,
        &parts,
        &user,
        &message,
        vec![FileChange::Upsert {
            path: suggestion.path,
            content: new_content.into_bytes(),
        }],
    )
    .await?;
    Ok(ApplyPullSuggestionResponse {
        commit_sha: sha,
        branch: pull.head_ref.clone(),
    })
}

/// `pull.suggestions.apply_batch` — first ````suggestion` block of each
/// comment, one commit across all touched files.
pub async fn apply_batch(
    ctx: &RpcCtx,
    input: serde_json::Value,
) -> Result<ApplyPullSuggestionBatchResponse, AppError> {
    let user = require_verified(ctx).await?;
    let req: ApplyPullSuggestionBatchRequest = serde_json::from_value(input).map_err(|e| {
        AppError::new(
            "rpc.bad_input",
            format!("invalid pull.suggestions.apply_batch input: {e}"),
        )
    })?;
    if let Some(message) = req.message.as_deref() {
        validate_suggestion_message(message)?;
    }
    if req.comment_ids.is_empty() {
        return Err(AppError::new("rpc.bad_input", "comment_ids is empty"));
    }
    if req.comment_ids.len() > MAX_BATCH_SUGGESTIONS {
        return Err(suggestion_batch_too_large());
    }
    let (pull, parts) = gate(ctx, &req.owner, &req.name, req.number).await?;

    // Resolve + group per path. Descending application order inside a file
    // keeps earlier splices from shifting later anchors.
    let mut by_path: BTreeMap<String, Vec<ResolvedSuggestion>> = BTreeMap::new();
    let mut authors = Vec::with_capacity(req.comment_ids.len());
    let mut seen_ids = BTreeSet::new();
    for id in &req.comment_ids {
        if !seen_ids.insert(id) {
            continue;
        }
        let row = ctx
            .db
            .find_pull_comment_by_id(id)
            .await
            .map_err(db_err)?
            .ok_or_else(|| AppError::new("pull.comment_not_found", "Comment not found"))?;
        let suggestion = resolve_suggestion(&row, &pull, 0, &parts.head_tip)?;
        by_path
            .entry(suggestion.path.clone())
            .or_default()
            .push(suggestion);
    }
    let diff = current_pull_diff(ctx, &pull, &parts).await?;
    let mut changes = Vec::with_capacity(by_path.len());
    let mut applied = 0;
    for (path, group) in &by_path {
        let mut group = group.clone();
        let mut path_applied = 0;
        let mut path_authors = Vec::with_capacity(group.len());
        // Reject overlapping ranges in the same file — GitHub refuses the
        // batch rather than guessing intent.
        group.sort_by_key(|s| s.start_line);
        for w in group.windows(2) {
            if w[1].start_line <= w[0].end_line {
                return Err(suggestion_overlap());
            }
        }
        let content = head_file_text(ctx, &parts, path).await?;
        for suggestion in &group {
            validate_anchor_eof(&content, suggestion.end_line)?;
            validate_diff_anchor(&diff, suggestion)?;
        }
        let line_ending = dominant_line_ending(&content);
        let mut next = content.clone();
        for s in group.iter().rev() {
            let updated = splice_lines_with_line_ending(
                &next,
                s.start_line,
                s.end_line,
                &s.suggestion,
                line_ending,
            )?;
            if updated == next {
                return Err(suggestion_noop(path, s.start_line));
            }
            path_applied += 1;
            path_authors.push(s.author_id.clone());
            next = updated;
        }
        if next != content {
            applied += path_applied;
            authors.extend(path_authors);
            changes.push(FileChange::Upsert {
                path: path.clone(),
                content: next.into_bytes(),
            });
        }
    }
    if changes.is_empty() {
        let Some((path, suggestions)) = by_path.first_key_value() else {
            return Err(suggestion_invalid("suggestions make no change"));
        };
        let Some(suggestion) = suggestions.first() else {
            return Err(suggestion_invalid("suggestions make no change"));
        };
        return Err(suggestion_noop(path, suggestion.start_line));
    }
    let applied = applied as i64;
    let base_message = req
        .message
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Apply suggestions from code review");
    let message = message_with_coauthors(ctx, base_message, &authors, &user.id).await;
    validate_suggestion_message(&message)?;
    let sha = commit_to_head(ctx, &pull, &parts, &user, &message, changes).await?;
    Ok(ApplyPullSuggestionBatchResponse {
        commit_sha: sha,
        branch: pull.head_ref.clone(),
        applied,
    })
}

#[cfg(test)]
mod tests {
    use super::{
        dominant_line_ending, is_fence_close, normalize_line_endings, splice_lines,
        splice_lines_with_line_ending, suggestion_blocks, validate_anchor_range,
    };

    #[test]
    fn author_names_cannot_inject_commit_trailers() {
        assert_eq!(
            oxidean_api_core::repo::author_resolve::safe_git_author_name(
                "Alice\r\n\nSigned-off-by: Admin <admin@example.com>",
                "alice",
            ),
            "Alice Signed-off-by: Admin admin@example.com"
        );
    }

    #[test]
    fn reversed_anchor_ranges_are_rejected() {
        assert!(validate_anchor_range(4, 3).is_err());
        assert!(validate_anchor_range(3, 3).is_ok());
    }

    #[test]
    fn tab_indented_openers_are_not_fences() {
        assert!(suggestion_blocks("\t```suggestion\nreplacement\n```\n").is_empty());
    }

    #[test]
    fn closing_fence_allows_at_most_three_leading_spaces() {
        assert!(is_fence_close("   ```", '`', 3));
        assert!(is_fence_close("```   ", '`', 3));
        assert!(!is_fence_close("    ```", '`', 3));
        assert!(!is_fence_close("```\t", '`', 3));
    }

    #[test]
    fn parses_single_suggestion_block() {
        let body = "please fix\n```suggestion\nlet x = 1;\n```\nthanks";
        let blocks = suggestion_blocks(body);
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].body, "let x = 1;");
    }

    #[test]
    fn ignores_backticks_in_backtick_fence_info_strings() {
        let body = "```lang`\n```suggestion\nreplacement\n```\n";
        let blocks = suggestion_blocks(body);
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].body, "replacement");
    }

    #[test]
    fn empty_block_means_delete() {
        let blocks = suggestion_blocks("```suggestion\n```");
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].body, "");
    }

    #[test]
    fn blank_replacement_lines_are_preserved() {
        assert_eq!(suggestion_blocks("```suggestion\n\n```")[0].body, "");
        assert_eq!(
            suggestion_blocks("```suggestion\nfirst\n\n```")[0].body,
            "first\n\n"
        );
    }

    #[test]
    fn multiple_blocks_and_tilde_fences() {
        let body =
            "a\n```suggestion\none\n```\nb\n~~~suggestion\ntwo\n~~~\n```rust\nnot a suggestion\n```\n";
        let blocks = suggestion_blocks(body);
        assert_eq!(blocks.len(), 2);
        assert_eq!(blocks[0].body, "one");
        assert_eq!(blocks[1].body, "two");
    }

    #[test]
    fn suggestion_inside_other_fence_does_not_count() {
        let body = "```markdown\n```suggestion\nfake\n```\n```\n";
        assert_eq!(suggestion_blocks(body).len(), 0);
    }

    #[test]
    fn longer_closer_and_longer_opener() {
        // 4-backtick suggestion closes only on ≥4 backticks.
        let body = "````suggestion\na ``` b\n````";
        let blocks = suggestion_blocks(body);
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].body, "a ``` b");
    }

    #[test]
    fn diff_anchor_must_fit_entirely_inside_one_new_side_hunk() {
        let patch =
            "@@ -2,4 +2,4 @@ heading\n context\n-old\n+new\n context\n@@ -20 +20 @@\n-old\n+new\n";
        assert!(super::anchor_in_diff_hunks(patch, 2, 5));
        assert!(super::anchor_in_diff_hunks(patch, 20, 20));
        assert!(!super::anchor_in_diff_hunks(patch, 1, 2));
        assert!(!super::anchor_in_diff_hunks(patch, 4, 20));
        assert!(!super::anchor_in_diff_hunks("@@ -1,0 +0,0 @@", 1, 1));
    }

    #[test]
    fn batch_limit_is_thirty_comment_ids() {
        assert!(super::suggestion_batch_too_large().message.contains("30"));
        assert_eq!(super::MAX_BATCH_SUGGESTIONS, 30);
    }

    #[test]
    fn missing_head_tree_entry_has_a_domain_error() {
        let error = super::head_tree_entry(None).unwrap_err();
        assert_eq!(error.code, "pull.suggestion_invalid");
        assert!(error.message.contains("absent from the head tree"));
    }

    #[test]
    fn commit_message_is_bounded_by_the_vcs_message_limit() {
        assert!(super::validate_suggestion_message(
            &"x".repeat(super::MAX_SUGGESTION_MESSAGE_BYTES)
        )
        .is_ok());
        let error = super::validate_suggestion_message(
            &"x".repeat(super::MAX_SUGGESTION_MESSAGE_BYTES + 1),
        )
        .unwrap_err();
        assert_eq!(error.code, "rpc.bad_input");
    }

    #[test]
    fn target_blob_size_is_checked_before_blob_contents_are_loaded() {
        assert!(super::validate_suggestion_blob_size(super::MAX_SUGGESTION_FILE_BYTES).is_ok());
        let error =
            super::validate_suggestion_blob_size(super::MAX_SUGGESTION_FILE_BYTES + 1).unwrap_err();
        assert_eq!(error.code, "pull.suggestion_invalid");
        assert!(error.message.contains("8 MiB size limit"));
    }

    #[test]
    fn no_op_batch_error_identifies_the_unapplied_anchor() {
        let error = super::suggestion_noop("src/main.rs", 8);
        assert_eq!(error.code, "pull.suggestion_noop");
        assert!(error.message.contains("src/main.rs:8"));
    }

    #[test]
    fn indented_opener_strips_content_indent() {
        let body = "   ```suggestion\n   foo\n    bar\n   ```";
        let blocks = suggestion_blocks(body);
        assert_eq!(blocks[0].body, "foo\n bar");
    }

    #[test]
    fn splice_replaces_single_line() {
        let out = splice_lines("a\nb\nc\n", 2, 2, "B").unwrap();
        assert_eq!(out, "a\nB\nc\n");
    }

    #[test]
    fn splice_preserves_blank_replacement_lines() {
        assert_eq!(splice_lines("a\nb\nc\n", 2, 2, "\n").unwrap(), "a\n\nc\n");
    }

    #[test]
    fn batch_splices_keep_the_original_dominant_line_ending() {
        let original = "a\r\nb\nc\r\nd\r\ne\r\n";
        let line_ending = dominant_line_ending(original);
        let after_later_range =
            splice_lines_with_line_ending(original, 4, 4, "D\nx", line_ending).unwrap();
        let final_text =
            splice_lines_with_line_ending(&after_later_range, 2, 2, "B", line_ending).unwrap();
        assert_eq!(final_text, "a\r\nB\r\nc\r\nD\r\nx\r\ne\r\n");
    }

    #[test]
    fn splice_replaces_range_and_deletes() {
        let text = "a\nb\nc\nd\n";
        assert_eq!(splice_lines(text, 2, 3, "X\nY").unwrap(), "a\nX\nY\nd\n");
        assert_eq!(splice_lines(text, 2, 3, "").unwrap(), "a\nd\n");
    }

    #[test]
    fn splice_preserves_trailing_newline_at_eof() {
        assert_eq!(splice_lines("a\nb\n", 2, 2, "B").unwrap(), "a\nB\n");
        // File without trailing newline keeps it that way.
        assert_eq!(splice_lines("a\nb", 2, 2, "B").unwrap(), "a\nB");
    }

    #[test]
    fn splice_uses_the_dominant_crlf_line_ending_for_replacements() {
        let content = "a\r\nb\nc\r\n";
        assert_eq!(dominant_line_ending(content), "\r\n");
        assert_eq!(
            splice_lines(content, 2, 2, "B\nC").unwrap(),
            "a\r\nB\r\nC\r\nc\r\n"
        );
        assert_eq!(normalize_line_endings("B\r\nC\n", "\r\n"), "B\r\nC\r\n");
    }

    #[test]
    fn splice_rejects_out_of_range() {
        assert!(splice_lines("a\nb\n", 3, 3, "x").is_err());
        assert!(splice_lines("a\nb\n", 0, 1, "x").is_err());
        assert!(splice_lines("", 1, 1, "x").is_err());
    }
}
