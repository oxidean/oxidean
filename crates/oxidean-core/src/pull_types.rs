//! Pull request domain DTOs and enums for `pull.*` RPC (Phase 12).

use serde::{Deserialize, Serialize};

/// PR lifecycle: open ↔ closed; merged is terminal for reopen-as-open of same merge.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum PullState {
    Open,
    Closed,
    Merged,
}

impl PullState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Closed => "closed",
            Self::Merged => "merged",
        }
    }

    pub fn parse(s: &str) -> Result<Self, String> {
        match s.trim() {
            "open" => Ok(Self::Open),
            "closed" => Ok(Self::Closed),
            "merged" => Ok(Self::Merged),
            other => Err(format!("invalid pull state: {other}")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MergeMethod {
    Merge,
    Squash,
    Rebase,
}

impl MergeMethod {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Merge => "merge",
            Self::Squash => "squash",
            Self::Rebase => "rebase",
        }
    }

    pub fn parse(s: &str) -> Result<Self, String> {
        match s.trim() {
            "merge" => Ok(Self::Merge),
            "squash" => Ok(Self::Squash),
            "rebase" => Ok(Self::Rebase),
            other => Err(format!("invalid merge method: {other}")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PullReviewState {
    Approved,
    ChangesRequested,
    Commented,
    Dismissed,
}

impl PullReviewState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Approved => "approved",
            Self::ChangesRequested => "changes_requested",
            Self::Commented => "commented",
            Self::Dismissed => "dismissed",
        }
    }

    pub fn parse(s: &str) -> Result<Self, String> {
        match s.trim() {
            "approved" => Ok(Self::Approved),
            "changes_requested" => Ok(Self::ChangesRequested),
            "commented" => Ok(Self::Commented),
            "dismissed" => Ok(Self::Dismissed),
            other => Err(format!("invalid review state: {other}")),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
pub struct PullPublic {
    pub id: String,
    pub repo_id: String,
    pub number: i64,
    pub title: String,
    pub body: String,
    pub state: PullState,
    pub draft: bool,
    pub author_id: String,
    pub author_username: String,
    pub base_ref: String,
    pub base_sha: String,
    pub head_repo_id: String,
    pub head_owner: String,
    pub head_name: String,
    pub head_ref: String,
    pub head_sha: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merged_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merged_by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merge_commit_sha: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merge_method: Option<MergeMethod>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closed_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closed_by: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default)]
    pub comment_count: i64,
    #[serde(default)]
    pub assignees: Vec<crate::IssueAssigneePublic>,
    /// Labels applied to the pull (effective repo/org label set).
    #[serde(default)]
    pub labels: Vec<crate::LabelPublic>,
    /// Repo-maintainer pin (COL-04) — pinned PRs surface in the pinned box
    /// above the open-PR list.
    #[serde(default)]
    pub pinned: bool,
    /// Milestone this pull belongs to (embedded object, GitHub parity with
    /// issues — PRs share the repo milestone set).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub milestone: Option<Box<crate::MilestonePublic>>,
    /// Armed auto-merge state (COL-07); `None` = auto-merge not enabled.
    /// GitHub's PR `autoMergeRequest` embed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_merge: Option<PullAutoMergePublic>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub codeowners_status: Option<PullCodeownersStatus>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, schemars::JsonSchema)]
pub struct PullCodeownersStatus {
    pub required: bool,
    pub file_present: bool,
    #[serde(default)]
    pub errors: Vec<String>,
    #[serde(default)]
    pub paths: Vec<PullCodeownersPathStatus>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, schemars::JsonSchema)]
pub struct PullCodeownersPathStatus {
    pub path: String,
    #[serde(default)]
    pub owners: Vec<String>,
    pub approved: bool,
}

/// Armed auto-merge state on a pull (COL-07).
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
pub struct PullAutoMergePublic {
    /// Merge method the merge will use when the gate greens.
    pub method: MergeMethod,
    /// User id that armed auto-merge.
    pub set_by: String,
    /// Username of the arming user (display + REST `enabled_by` fill).
    pub set_by_username: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit_title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit_message: Option<String>,
}

/// `pull.auto_merge.enable` input (COL-07).
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
pub struct PullAutoMergeEnableRequest {
    pub owner: String,
    pub name: String,
    pub number: i64,
    /// Method the eventual merge uses — must be repo-allowed.
    pub method: MergeMethod,
    #[serde(default)]
    pub commit_title: Option<String>,
    #[serde(default)]
    pub commit_message: Option<String>,
}

/// GitHub parity — at most three pinned pull requests per repository.
pub const MAX_PINNED_PULLS: usize = 3;

#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
pub struct CreatePullRequest {
    pub owner: String,
    pub name: String,
    pub title: String,
    #[serde(default)]
    pub body: Option<String>,
    pub base_ref: String,
    pub head_ref: String,
    /// Optional fork head owner (defaults to base owner / same-repo).
    #[serde(default)]
    pub head_owner: Option<String>,
    #[serde(default)]
    pub head_name: Option<String>,
    #[serde(default)]
    pub draft: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
pub struct PullRefRequest {
    pub owner: String,
    pub name: String,
    pub number: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
pub struct PullListRequest {
    pub owner: String,
    pub name: String,
    /// `open` (default) | `closed` | `merged` | `all`
    #[serde(default)]
    pub state: Option<String>,
    #[serde(default)]
    pub author: Option<String>,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub assignee: Option<String>,
    /// Title/body substring search (same semantics as issue.list `q`).
    #[serde(default)]
    pub q: Option<String>,
    /// `approved` | `changes_requested` | `review_required` | …
    #[serde(default, alias = "review")]
    pub review_state: Option<String>,
    #[serde(default)]
    pub offset: Option<u32>,
    #[serde(default)]
    pub limit: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
pub struct PullListResponse {
    pub pulls: Vec<PullPublic>,
    pub total: i64,
    pub offset: u32,
    pub limit: u32,
    /// Pinned PRs for the pinned box — populated only on the unfiltered open
    /// first page (GitHub-style pinned box hides under filters/state/offset).
    #[serde(default)]
    pub pinned: Vec<PullPublic>,
}

#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
pub struct UpdatePullRequest {
    pub owner: String,
    pub name: String,
    pub number: i64,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub body: Option<String>,
    #[serde(default)]
    pub base_ref: Option<String>,
    #[serde(default)]
    pub draft: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
pub struct MergePullRequest {
    pub owner: String,
    pub name: String,
    pub number: i64,
    pub method: MergeMethod,
    #[serde(default)]
    pub commit_title: Option<String>,
    #[serde(default)]
    pub commit_message: Option<String>,
    #[serde(default)]
    pub delete_branch: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
pub struct MergePullResponse {
    pub pull: PullPublic,
    pub merge_commit_sha: String,
}

/// `pull.branchStatus` response — head vs live base tip freshness (GIT-24).
/// `PullRefRequest` input.
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
pub struct PullBranchStatusResponse {
    /// `up_to_date` when the base tip is already reachable from the head,
    /// otherwise `behind` (the base branch has commits the head lacks).
    pub status: String,
    /// Commits on the head branch the base lacks (the PR's own commits).
    pub ahead_count: i64,
    /// Commits on the base branch the head lacks.
    pub behind_count: i64,
    /// Live base branch tip.
    pub base_sha: String,
    /// Live head branch tip.
    pub head_sha: String,
    /// Caller can update the head branch (Write on base repo or head repo).
    #[serde(default)]
    pub can_update: bool,
}

/// `pull.updateBranch` response (GIT-24). `PullRefRequest` input.
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
pub struct UpdatePullBranchResponse {
    pub pull: PullPublic,
    /// `up_to_date` (no-op) | `updated` (merge commit created on the head).
    pub status: String,
    /// Merge commit SHA when `status == "updated"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merge_commit_sha: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
pub struct RepoMergeSettings {
    pub allow_merge_commit: bool,
    pub allow_squash_merge: bool,
    pub allow_rebase_merge: bool,
    /// GitHub "Allow auto-merge" repository toggle (COL-07).
    #[serde(default)]
    pub allow_auto_merge: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
pub struct UpdateRepoMergeSettingsRequest {
    pub owner: String,
    pub name: String,
    #[serde(default)]
    pub allow_merge_commit: Option<bool>,
    #[serde(default)]
    pub allow_squash_merge: Option<bool>,
    #[serde(default)]
    pub allow_rebase_merge: Option<bool>,
    #[serde(default)]
    pub allow_auto_merge: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
pub struct PullCommentPublic {
    pub id: String,
    pub pull_id: String,
    pub author_id: String,
    pub author_username: String,
    pub body: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub side: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_line: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit_sha: Option<String>,
    pub outdated: bool,
    pub resolved: bool,
    /// Review this comment was submitted under (pending-review linkage).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review_id: Option<String>,
    /// Server-persisted review draft — only visible to the author until a
    /// submitted review links it.
    pub pending: bool,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
pub struct CreatePullCommentRequest {
    pub owner: String,
    pub name: String,
    pub number: i64,
    pub body: String,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub side: Option<String>,
    #[serde(default)]
    pub line: Option<i64>,
    #[serde(default)]
    pub start_line: Option<i64>,
    #[serde(default)]
    pub commit_sha: Option<String>,
    /// Persist as a pending review draft instead of a submitted comment —
    /// only the author sees it until `pull.reviews.submit` links it.
    #[serde(default)]
    pub pending: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
pub struct PullCommentsListResponse {
    pub comments: Vec<PullCommentPublic>,
}

#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ResolvePullCommentRequest {
    pub owner: String,
    pub name: String,
    pub number: i64,
    pub comment_id: String,
    pub resolved: bool,
}

/// Update / delete / history for a comment on a pull request.
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
pub struct PullCommentRefRequest {
    pub owner: String,
    pub name: String,
    pub number: i64,
    #[serde(rename = "commentId", alias = "comment_id")]
    pub comment_id: String,
}

/// Update comment body (author only; mirrors `issue.comments.update`).
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
pub struct UpdatePullCommentRequest {
    pub owner: String,
    pub name: String,
    pub number: i64,
    #[serde(rename = "commentId", alias = "comment_id")]
    pub comment_id: String,
    pub body: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
pub struct DeletePullCommentResponse {
    pub ok: bool,
}

/// `pull.suggestions.apply` input (COL-08) — apply one suggestion fenced
/// block from a diff-anchored review comment as a commit on the PR head
/// branch.
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ApplyPullSuggestionRequest {
    pub owner: String,
    pub name: String,
    pub number: i64,
    #[serde(rename = "commentId", alias = "comment_id")]
    pub comment_id: String,
    /// Which suggestion fence in the comment body to apply (default 0).
    #[serde(rename = "suggestionIndex", alias = "suggestion_index", default)]
    pub suggestion_index: Option<i64>,
    /// Commit message; defaults to "Apply suggestion from code review".
    #[serde(default)]
    pub message: Option<String>,
}

/// `pull.suggestions.apply` response.
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ApplyPullSuggestionResponse {
    pub commit_sha: String,
    /// Head branch that received the commit.
    pub branch: String,
}

/// `pull.suggestions.apply_batch` input (COL-08) — apply the first
/// suggestion fence of each listed comment in ONE head-branch commit.
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ApplyPullSuggestionBatchRequest {
    pub owner: String,
    pub name: String,
    pub number: i64,
    /// Comment IDs to apply (maximum 30).
    #[serde(rename = "commentIds", alias = "comment_ids")]
    pub comment_ids: Vec<String>,
    /// Commit message; defaults to "Apply suggestions from code review".
    #[serde(default)]
    pub message: Option<String>,
}

/// `pull.suggestions.apply_batch` response.
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ApplyPullSuggestionBatchResponse {
    pub commit_sha: String,
    pub branch: String,
    /// Number of suggestion blocks applied.
    pub applied: i64,
}
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
pub struct PullReviewPublic {
    pub id: String,
    pub pull_id: String,
    pub author_id: String,
    pub author_username: String,
    pub state: PullReviewState,
    pub body: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit_sha: Option<String>,
    pub submitted_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dismissed_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dismiss_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
pub struct SubmitPullReviewRequest {
    pub owner: String,
    pub name: String,
    pub number: i64,
    /// `approved` | `changes_requested` | `commented`
    pub state: String,
    #[serde(default)]
    pub body: Option<String>,
    /// Pending review comments to link to the new review — must exist on
    /// this pull and be authored by the submitter.
    #[serde(default)]
    pub comment_ids: Vec<String>,
}

/// `pull.labels.set` — replace the pull's labels (Write+; ids must be in the
/// repo's effective label set, mirroring `issue.labels.set`).
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
pub struct SetPullLabelsRequest {
    pub owner: String,
    pub name: String,
    pub number: i64,
    #[serde(rename = "labelIds", alias = "label_ids")]
    pub label_ids: Vec<String>,
}

/// `pull.assignees.set` — replace the pull's assignees (Write+; each user
/// needs Read+ on the repo, mirroring `issue.assignees.set`).
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
pub struct SetPullAssigneesRequest {
    pub owner: String,
    pub name: String,
    pub number: i64,
    #[serde(rename = "userIds", alias = "user_ids")]
    pub user_ids: Vec<String>,
}

/// `pull.files.setViewed` — mark one changed file viewed/unviewed for the
/// calling user (per-user review state, WI-0001).
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
pub struct PullFilesSetViewedRequest {
    pub owner: String,
    pub name: String,
    pub number: i64,
    pub path: String,
    pub viewed: bool,
}

/// `pull.files` — extends `PullRefRequest` with diff display options
/// (WI-0001 diff settings; both optional, `w` mirrors GitHub's flag).
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
pub struct PullFilesRequest {
    pub owner: String,
    pub name: String,
    pub number: i64,
    /// Hide whitespace-only differences (`git diff -w`).
    #[serde(default)]
    pub w: Option<bool>,
    /// Unified context lines around each hunk (`git diff -U<n>`, clamped 0..=20).
    #[serde(default)]
    pub context: Option<u32>,
    /// Scope the diff to a single commit (its first parent..sha).
    #[serde(default)]
    pub sha: Option<String>,
    /// Scope the diff to a commit range — requires `head_sha`.
    #[serde(default)]
    pub base_sha: Option<String>,
    /// Range end — requires `base_sha`.
    #[serde(default)]
    pub head_sha: Option<String>,
    /// Diff the caller's latest submitted review commit against the pull head
    /// ("changes since your last review"). Requires a session.
    #[serde(default)]
    pub since_review: Option<bool>,
}

/// `pull.files.listViewed` — paths the calling user already marked viewed.
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
pub struct PullFilesViewedRequest {
    pub owner: String,
    pub name: String,
    pub number: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
pub struct PullFilesViewedResponse {
    pub viewed_paths: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
pub struct DismissPullReviewRequest {
    pub owner: String,
    pub name: String,
    pub number: i64,
    pub review_id: String,
    #[serde(default)]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
pub struct PullReviewsListResponse {
    pub reviews: Vec<PullReviewPublic>,
}

#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
pub struct PullReviewRequestMutate {
    pub owner: String,
    pub name: String,
    pub number: i64,
    pub username: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
pub struct PullReviewRequestsListResponse {
    pub usernames: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
pub struct PullFilesResponse {
    pub files: Vec<PullDiffFile>,
    pub empty: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
pub struct PullDiffFile {
    pub path: String,
    pub status: String,
    pub patch: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
pub struct PullCommitsResponse {
    pub commits: Vec<PullCommitSummary>,
}

#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
pub struct PullCommitSummary {
    pub sha: String,
    pub short_sha: String,
    pub subject: String,
    pub author_name: String,
    pub author_email: String,
    pub authored_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author_user_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author_username: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author_avatar_url: Option<String>,
    #[serde(default = "default_sig_none")]
    pub signature_status: String,
    #[serde(default)]
    pub signature_kind: String,
}

fn default_sig_none() -> String {
    "none".into()
}

#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ForkRepoRequest {
    pub owner: String,
    pub name: String,
    /// Destination owner (user username). Defaults to session user.
    #[serde(default)]
    pub into_owner: Option<String>,
    #[serde(default)]
    pub into_name: Option<String>,
}

/// `pull.milestone.set` — Write+. `milestone` is the milestone `#N`;
/// `null`/absent clears (mirrors `issue.milestone.set`).
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
pub struct SetPullMilestoneRequest {
    pub owner: String,
    pub name: String,
    /// Pull `#N`.
    pub number: i64,
    /// Milestone `#N`; `null` clears the pull's milestone.
    #[serde(default)]
    pub milestone: Option<i64>,
}

/// One row of the PR rail "Development" section — an issue this pull's
/// body/title references with a closing keyword (`close`/`fix`/`resolve`
/// and their inflections), optionally qualified as `owner/repo#N`.
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
pub struct PullDevelopmentItem {
    /// Closing keyword matched in the pull title/body.
    pub relation: String,
    /// Owner slug of the repository containing `issue`.
    pub repo_owner: String,
    /// Repository name containing `issue`.
    pub repo_name: String,
    pub issue: crate::IssuePublic,
}

#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
pub struct PullDevelopmentListResponse {
    pub items: Vec<PullDevelopmentItem>,
}

/// One row of the PR rail "Projects" section — a project-board card linked
/// to this pull.
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
pub struct PullProjectLink {
    /// Linked card row id (for future move/archive affordances).
    pub card_id: String,
    /// Board column the card sits in.
    pub column_name: String,
    /// Board per-repo `#N`.
    pub project_number: i64,
    pub project_title: String,
    /// `open` | `closed`.
    pub project_state: String,
    /// `/{owner}/{repo}/projects/{number}` web route.
    pub project_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
pub struct PullProjectsListResponse {
    pub links: Vec<PullProjectLink>,
}

#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
pub struct PullDeploymentsListResponse {
    pub deployments: Vec<crate::ActionDeploymentPublic>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pull_state_roundtrip() {
        assert_eq!(PullState::parse("merged").unwrap(), PullState::Merged);
        assert_eq!(MergeMethod::parse("squash").unwrap().as_str(), "squash");
        assert_eq!(
            PullReviewState::parse("changes_requested")
                .unwrap()
                .as_str(),
            "changes_requested"
        );
    }
}
