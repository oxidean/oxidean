//! Uniform database adapter boundary — the only place dialect branching is allowed (D-08).

pub const PULL_MERGE_IN_PROGRESS: &str = "pull merge publication is in progress";

pub mod actions;
pub mod actions_cache;
pub mod admin;
pub mod audit_events;
pub mod auth_identities;
pub mod auth_settings;
pub mod authored_commits;
pub mod branch_protection;
pub mod dialect;
pub mod email_tokens;
pub mod experiments;
pub mod follows;
pub mod git_settings;

pub mod deploy_keys;
pub mod gpg_keys;
pub mod instance_invites;
pub mod issue_labels;
pub mod issues;
pub mod lfs;
pub mod mcp_settings;
pub mod merge_queue;
pub mod migrate;
pub mod milestones;
pub mod mirrors;
pub mod notifications;
pub mod oauth;
pub mod org_invites;
pub mod org_members;
pub mod org_teams;
pub mod organizations;
pub mod packages;
pub mod pages;
pub mod pat_settings;
pub mod pats;
pub mod pinned_repos;
pub mod pool;
pub mod probe;
pub mod projects;
pub mod pull_merge_publications;
pub mod pulls;
pub mod redirects;
pub mod releases;
pub mod repo_access;
pub mod repo_activity;
pub mod repo_collaborators;
pub mod repo_invites;
pub mod repo_units;
pub mod repositories;
pub mod saved_replies;
pub mod search;
pub mod sessions;
pub mod ssh_keys;
pub mod stars;
pub mod tag_protection;
pub mod templates;
pub mod topics;
pub mod two_factor;
pub mod user_emails;
pub mod users;
pub mod vcs;
pub mod watches;
pub mod webhooks;
pub mod workflow_templates;

pub mod checks;
pub mod comment_attachments;
pub mod contribution_days;
pub mod contributions;
pub mod deployments;
pub mod discussions;
pub use actions::{
    ActionArtifactRow, ActionEnvironmentRow, ActionJobRow, ActionJobTokenRow, ActionOidcKeyRow,
    ActionPayloadRow, ActionRunFilter, ActionRunRow, ActionRunnerRow, ActionSecretCipherRow,
    ActionSecretMetaRow, EnvSecretMetaRow, JobInsert, LogIndexCas, OrgSecretRow, StaleJobRow,
};
pub use audit_events::AuditEventRow;
pub use auth_settings::AuthSettingsRow;
pub use authored_commits::{ContributionRepoRow, ObservedCommit};
pub use branch_protection::{BranchProtectionRuleRow, CommitStatusRow};
pub use checks::{CheckRunAnnotationRow, CheckRunRow, CheckSuiteRow};
pub use contribution_days::ContributionDayCount;
pub use contributions::ContributionEventRow;
pub use deploy_keys::DeployKeyRow;
pub use deployments::{ActionDeploymentRow, ActionDeploymentStatusRow};
use dialect::resolve_dialect_from_env as resolve_from_env;
pub use dialect::{redact_url, resolve_dialect, resolve_dialect_from_env, Dialect};
pub use discussions::{DiscussionCategoryRow, DiscussionCommentRow, DiscussionRow};
pub use follows::UserFollowListRow;
pub use git_settings::GitSettingsRow;
pub use gpg_keys::GpgKeyRow;
pub use instance_invites::InstanceInviteRow;
pub use issue_labels::{IssueAssigneeRow, LabelRow};
pub use issues::{
    CommentRevisionRow, IssueCommentRow, IssueLinkRow, IssueListFilters, IssueRevisionRow,
    IssueRow, MilestoneListFilter,
};
pub use lfs::LfsObjectRow;
pub use mcp_settings::McpSettingsRow;
pub use merge_queue::{MergeGroupRow, MergeQueueEntryRow, QueueMergeClaim, QueueMergeFinalization};
pub use milestones::MilestoneRow;
pub use mirrors::{RepositoryMirrorRefResultRow, RepositoryMirrorRow};
pub use notifications::NotificationRow;
pub use oauth::{OAuthAppRow, OAuthCodeRow, OAuthDeviceCodeRow, OAuthTokenRow};
pub use org_invites::OrgInviteRow;
pub use org_members::{OrgMemberListRow, OrgMemberRow, OrgMineRow};
pub use org_teams::{
    OrgTeamListRow, OrgTeamMemberListRow, OrgTeamMemberRow, OrgTeamRepoListRow, OrgTeamRepoRow,
    OrgTeamRow, RepoTeamListRow,
};
pub use organizations::OrganizationRow;
pub use oxidean_core::DbProbeResponse;
pub use packages::{PackageRow, PackageUsageBreakdownRow, PackageVersionRow};
pub use pages::{PagesBuildRow, RepoPagesRow};
pub use pats::PatRow;
pub use pool::DbPool;
use pool::DbPool as Pool;
pub use projects::{ProjectCardLinkRow, ProjectCardRow, ProjectColumnRow, ProjectRow};
pub use pulls::{
    PullCommentRow, PullHeadUpdate, PullReviewRow, PullRow, PullSearchFilters, RepoMergeSettingsRow,
};
pub use redirects::RedirectRow;
pub use releases::{ReleaseAssetRow, ReleaseRow};
pub use repo_activity::RepoActivityRow;
pub use repo_collaborators::{
    RepoCollaboratorGrantRow, RepoCollaboratorListRow, RepoCollaboratorRow,
};
pub use repo_invites::RepoInviteRow;
pub use repo_units::RepoUnitFlags;
pub use repositories::{RepoDiskRef, RepositoryRow};
pub use saved_replies::SavedReplyRow;
pub use search::{
    GlobalIssueHitRow, GlobalOrgHitRow, GlobalPullHitRow, GlobalRepoHitRow, GlobalUserHitRow,
    ScanRepoRow,
};
pub use ssh_keys::SshKeyRow;
pub use stars::{ForkListSort, ForkNetworkRow, RepoForkListRow, RepoStargazerListRow};
pub use tag_protection::TagProtectionRuleRow;
pub use templates::{InstanceTemplatePackRow, TemplateRepoListRow};
pub use user_emails::UserEmailRow;
pub use users::UserRow;
pub use vcs::{
    CasOutcome, VcsChangesetInsert, VcsChangesetRow, VcsDerivedIndexRow, VcsDerivedIndexUpsert,
    VcsFileChangeInsert, VcsFileChangeRow, VcsImportLinkRow, VcsObjectLinkRow, VcsObjectRow,
    VcsRefRow, VcsRepoObjectCounts, VcsRepoSurfaceFlagRow,
};
pub use watches::RepoWatcherListRow;
pub use webhooks::{WebhookDeliveryAttemptRow, WebhookDeliveryRow, WebhookRow};
pub use workflow_templates::InstanceWorkflowTemplateRow;

#[derive(Clone)]
pub struct Database {
    pool: Option<Pool>,
    dialect: Option<Dialect>,
}

impl Database {
    pub fn skipped() -> Self {
        Self {
            pool: None,
            dialect: None,
        }
    }

    /// True when no database pool is configured.
    pub fn is_skipped(&self) -> bool {
        self.pool.is_none()
    }

    /// Connect using `DATABASE_URL` when set; otherwise run without a pool (`skipped` ping).
    pub async fn from_env() -> Result<Self, String> {
        match std::env::var("DATABASE_URL") {
            Ok(url) if !url.is_empty() => Self::connect(&url).await,
            _ => Ok(Self::skipped()),
        }
    }

    pub async fn connect(url: &str) -> Result<Self, String> {
        let dialect = resolve_from_env(url)?;
        Self::connect_as(url, dialect).await
    }

    /// Connect with an explicit dialect, ignoring `OXIDEAN_DB_DIALECT`.
    /// Tests and tools that manage more than one engine in one process
    /// (e.g. a scratch sqlite DB under a postgres probe run) need this —
    /// `connect` would reject the scheme mismatch.
    pub async fn connect_as(url: &str, dialect: Dialect) -> Result<Self, String> {
        let pool = Pool::connect(url, dialect).await?;
        Ok(Self {
            pool: Some(pool),
            dialect: Some(dialect),
        })
    }

    pub fn dialect(&self) -> Option<Dialect> {
        self.dialect
    }

    fn require_pool(&self) -> Result<&Pool, String> {
        self.pool
            .as_ref()
            .ok_or_else(|| "database not configured".into())
    }

    pub async fn ping(&self) -> &'static str {
        let Some(pool) = &self.pool else {
            return "skipped";
        };
        let ok = match pool {
            Pool::Postgres(p) => sqlx::query("SELECT 1").execute(p).await.is_ok(),
            Pool::MySql(p) => sqlx::query("SELECT 1").execute(p).await.is_ok(),
            Pool::Sqlite(p) => sqlx::query("SELECT 1").execute(p).await.is_ok(),
        };
        if ok {
            "ok"
        } else {
            "error"
        }
    }

    pub async fn migrate(&self) -> Result<(), String> {
        let Some(pool) = &self.pool else {
            return Err("database not configured".into());
        };
        migrate::run_migrations(pool).await
    }

    pub async fn is_empty(&self) -> Result<bool, String> {
        let Some(pool) = &self.pool else {
            return Err("database not configured".into());
        };
        migrate::is_empty(pool).await
    }

    pub async fn probe(&self) -> Result<DbProbeResponse, String> {
        let (Some(pool), Some(dialect)) = (&self.pool, self.dialect) else {
            return Err("database not configured".into());
        };
        probe::probe(pool, dialect).await
    }

    // --- organizations ---

    pub async fn insert_organization(
        &self,
        id: &str,
        slug: &str,
        display_name: &str,
        member_base_permission: &str,
    ) -> Result<OrganizationRow, String> {
        organizations::insert_organization(
            self.require_pool()?,
            id,
            slug,
            display_name,
            member_base_permission,
        )
        .await
    }

    pub async fn find_organization_by_id(
        &self,
        id: &str,
    ) -> Result<Option<OrganizationRow>, String> {
        organizations::find_by_id(self.require_pool()?, id).await
    }

    pub async fn delete_organization(&self, id: &str) -> Result<(), String> {
        organizations::delete_organization(self.require_pool()?, id).await
    }

    /// Batch variant — one `IN (...)` round trip.
    pub async fn find_organizations_by_ids(
        &self,
        ids: &[String],
    ) -> Result<Vec<OrganizationRow>, String> {
        organizations::find_many_by_id(self.require_pool()?, ids).await
    }

    pub async fn find_organization_by_slug(
        &self,
        slug: &str,
    ) -> Result<Option<OrganizationRow>, String> {
        organizations::find_by_slug(self.require_pool()?, slug).await
    }

    pub async fn insert_org_owner_membership(
        &self,
        org_id: &str,
        user_id: &str,
    ) -> Result<OrgMemberRow, String> {
        org_members::insert_owner_membership(self.require_pool()?, org_id, user_id).await
    }

    pub async fn insert_org_member(
        &self,
        org_id: &str,
        user_id: &str,
        role: &str,
    ) -> Result<OrgMemberRow, String> {
        org_members::insert_member(self.require_pool()?, org_id, user_id, role).await
    }

    pub async fn find_org_member(
        &self,
        org_id: &str,
        user_id: &str,
    ) -> Result<Option<OrgMemberRow>, String> {
        org_members::find_member(self.require_pool()?, org_id, user_id).await
    }

    pub async fn find_org_member_role(
        &self,
        org_id: &str,
        user_id: &str,
    ) -> Result<Option<String>, String> {
        org_members::find_member_role(self.require_pool()?, org_id, user_id).await
    }

    pub async fn find_org_member_base_permission(
        &self,
        org_id: &str,
    ) -> Result<Option<String>, String> {
        organizations::find_member_base_permission(self.require_pool()?, org_id).await
    }

    pub async fn update_organization_settings(
        &self,
        id: &str,
        member_base_permission: Option<&str>,
        display_name: Option<&str>,
        require_two_factor: Option<bool>,
    ) -> Result<OrganizationRow, String> {
        organizations::update_settings(
            self.require_pool()?,
            id,
            member_base_permission,
            display_name,
            require_two_factor,
        )
        .await
    }

    pub async fn count_org_owners(&self, org_id: &str) -> Result<i64, String> {
        org_members::count_owners(self.require_pool()?, org_id).await
    }

    pub async fn update_org_member_role(
        &self,
        org_id: &str,
        user_id: &str,
        role: &str,
    ) -> Result<OrgMemberRow, String> {
        org_members::update_member_role(self.require_pool()?, org_id, user_id, role).await
    }

    pub async fn remove_org_member(&self, org_id: &str, user_id: &str) -> Result<(), String> {
        org_members::remove_member(self.require_pool()?, org_id, user_id).await
    }

    pub async fn list_org_members(&self, org_id: &str) -> Result<Vec<OrgMemberListRow>, String> {
        org_members::list_members(self.require_pool()?, org_id).await
    }

    pub async fn list_orgs_for_user(&self, user_id: &str) -> Result<Vec<OrgMineRow>, String> {
        org_members::list_orgs_for_user(self.require_pool()?, user_id).await
    }

    // --- org teams (COL-05) ---

    pub async fn insert_org_team(
        &self,
        id: &str,
        org_id: &str,
        slug: &str,
        name: &str,
        description: &str,
    ) -> Result<OrgTeamRow, String> {
        org_teams::insert_team(self.require_pool()?, id, org_id, slug, name, description).await
    }

    pub async fn find_org_team_by_slug(
        &self,
        org_id: &str,
        slug: &str,
    ) -> Result<Option<OrgTeamRow>, String> {
        org_teams::find_team_by_slug(self.require_pool()?, org_id, slug).await
    }

    pub async fn find_org_team_by_id(&self, team_id: &str) -> Result<Option<OrgTeamRow>, String> {
        org_teams::find_team_by_id(self.require_pool()?, team_id).await
    }

    pub async fn list_org_teams(&self, org_id: &str) -> Result<Vec<OrgTeamListRow>, String> {
        org_teams::list_teams_for_org(self.require_pool()?, org_id).await
    }

    pub async fn update_org_team(
        &self,
        team_id: &str,
        slug: &str,
        name: &str,
        description: &str,
    ) -> Result<OrgTeamRow, String> {
        org_teams::update_team(self.require_pool()?, team_id, slug, name, description).await
    }

    pub async fn delete_org_team(&self, team_id: &str) -> Result<(), String> {
        org_teams::delete_team(self.require_pool()?, team_id).await
    }

    pub async fn insert_team_member(
        &self,
        team_id: &str,
        user_id: &str,
        role: &str,
    ) -> Result<OrgTeamMemberRow, String> {
        org_teams::insert_team_member(self.require_pool()?, team_id, user_id, role).await
    }

    pub async fn find_team_member(
        &self,
        team_id: &str,
        user_id: &str,
    ) -> Result<Option<OrgTeamMemberRow>, String> {
        org_teams::find_team_member(self.require_pool()?, team_id, user_id).await
    }

    pub async fn list_team_members(
        &self,
        team_id: &str,
    ) -> Result<Vec<OrgTeamMemberListRow>, String> {
        org_teams::list_team_members(self.require_pool()?, team_id).await
    }

    pub async fn list_team_members_limited(
        &self,
        team_id: &str,
        limit: i64,
    ) -> Result<Vec<OrgTeamMemberListRow>, String> {
        org_teams::list_team_members_limited(self.require_pool()?, team_id, limit).await
    }

    pub async fn update_team_member_role(
        &self,
        team_id: &str,
        user_id: &str,
        role: &str,
    ) -> Result<OrgTeamMemberRow, String> {
        org_teams::update_team_member_role(self.require_pool()?, team_id, user_id, role).await
    }

    pub async fn delete_team_member(&self, team_id: &str, user_id: &str) -> Result<(), String> {
        org_teams::delete_team_member(self.require_pool()?, team_id, user_id).await
    }

    pub async fn delete_team_memberships_for_org_member(
        &self,
        org_id: &str,
        user_id: &str,
    ) -> Result<u64, String> {
        org_teams::delete_team_memberships_for_org_member(self.require_pool()?, org_id, user_id)
            .await
    }

    pub async fn upsert_team_repo(
        &self,
        team_id: &str,
        repo_id: &str,
        permission: &str,
    ) -> Result<OrgTeamRepoRow, String> {
        org_teams::upsert_team_repo(self.require_pool()?, team_id, repo_id, permission).await
    }

    pub async fn find_team_repo(
        &self,
        team_id: &str,
        repo_id: &str,
    ) -> Result<Option<OrgTeamRepoRow>, String> {
        org_teams::find_team_repo(self.require_pool()?, team_id, repo_id).await
    }

    pub async fn list_team_repos(&self, team_id: &str) -> Result<Vec<OrgTeamRepoListRow>, String> {
        org_teams::list_team_repos(self.require_pool()?, team_id).await
    }

    pub async fn list_repo_teams(&self, repo_id: &str) -> Result<Vec<RepoTeamListRow>, String> {
        org_teams::list_repos_teams(self.require_pool()?, repo_id).await
    }

    pub async fn update_team_repo_permission(
        &self,
        team_id: &str,
        repo_id: &str,
        permission: &str,
    ) -> Result<OrgTeamRepoRow, String> {
        org_teams::update_team_repo_permission(self.require_pool()?, team_id, repo_id, permission)
            .await
    }

    pub async fn delete_team_repo(&self, team_id: &str, repo_id: &str) -> Result<(), String> {
        org_teams::delete_team_repo(self.require_pool()?, team_id, repo_id).await
    }

    /// Highest team-derived grant (`admin`|`write`|`read`) for a user on a
    /// repo — the team ACL source (COL-05).
    pub async fn max_team_permission_for_user_repo(
        &self,
        repo_id: &str,
        user_id: &str,
    ) -> Result<Option<String>, String> {
        org_teams::max_team_permission_for_user_repo(self.require_pool()?, repo_id, user_id).await
    }

    // --- instance invites ---

    pub async fn insert_instance_invite(
        &self,
        id: &str,
        email: Option<&str>,
        token_hash: &str,
        expires_at: Option<&str>,
        invited_by: &str,
        max_uses: Option<i64>,
    ) -> Result<InstanceInviteRow, String> {
        instance_invites::insert_invite(
            self.require_pool()?,
            id,
            email,
            token_hash,
            expires_at,
            invited_by,
            max_uses,
        )
        .await
    }

    pub async fn find_instance_invite_by_id(
        &self,
        id: &str,
    ) -> Result<Option<InstanceInviteRow>, String> {
        instance_invites::find_by_id(self.require_pool()?, id).await
    }

    pub async fn find_instance_invite_by_token_hash(
        &self,
        token_hash: &str,
    ) -> Result<Option<InstanceInviteRow>, String> {
        instance_invites::find_by_token_hash(self.require_pool()?, token_hash).await
    }

    pub async fn find_pending_instance_invite_by_email(
        &self,
        email: &str,
    ) -> Result<Option<InstanceInviteRow>, String> {
        instance_invites::find_pending_by_email(self.require_pool()?, email).await
    }

    pub async fn list_pending_instance_invites(&self) -> Result<Vec<InstanceInviteRow>, String> {
        instance_invites::list_pending(self.require_pool()?).await
    }

    pub async fn revoke_instance_invite(&self, id: &str, revoked_at: &str) -> Result<(), String> {
        instance_invites::revoke(self.require_pool()?, id, revoked_at).await
    }

    /// Atomic seat consumption — errors when the invite is revoked or out of seats.
    pub async fn consume_instance_invite(&self, id: &str, accepted_at: &str) -> Result<(), String> {
        instance_invites::consume(self.require_pool()?, id, accepted_at).await
    }

    pub async fn count_instance_invites_created_by_since(
        &self,
        invited_by: &str,
        since: &str,
    ) -> Result<i64, String> {
        instance_invites::count_created_by_since(self.require_pool()?, invited_by, since).await
    }

    pub async fn set_instance_invite_expires_at(
        &self,
        id: &str,
        expires_at: &str,
    ) -> Result<(), String> {
        instance_invites::set_expires_at(self.require_pool()?, id, expires_at).await
    }

    // --- organization invites ---

    #[allow(clippy::too_many_arguments)]
    pub async fn insert_org_invite(
        &self,
        id: &str,
        org_id: &str,
        email: Option<&str>,
        role: &str,
        token_hash: &str,
        expires_at: Option<&str>,
        invited_by: &str,
        max_uses: Option<i64>,
    ) -> Result<OrgInviteRow, String> {
        org_invites::insert_invite(
            self.require_pool()?,
            id,
            org_id,
            email,
            role,
            token_hash,
            expires_at,
            invited_by,
            max_uses,
        )
        .await
    }

    pub async fn find_org_invite_by_id(&self, id: &str) -> Result<Option<OrgInviteRow>, String> {
        org_invites::find_by_id(self.require_pool()?, id).await
    }

    pub async fn find_org_invite_by_token_hash(
        &self,
        token_hash: &str,
    ) -> Result<Option<OrgInviteRow>, String> {
        org_invites::find_by_token_hash(self.require_pool()?, token_hash).await
    }

    pub async fn find_pending_org_invite_by_org_email(
        &self,
        org_id: &str,
        email: &str,
    ) -> Result<Option<OrgInviteRow>, String> {
        org_invites::find_pending_by_org_email(self.require_pool()?, org_id, email).await
    }

    pub async fn list_pending_org_invites(
        &self,
        org_id: &str,
    ) -> Result<Vec<OrgInviteRow>, String> {
        org_invites::list_pending(self.require_pool()?, org_id).await
    }

    pub async fn revoke_org_invite(&self, id: &str, revoked_at: &str) -> Result<(), String> {
        org_invites::revoke(self.require_pool()?, id, revoked_at).await
    }

    /// Atomic seat consumption — errors when the invite is revoked or out of seats.
    pub async fn consume_org_invite(&self, id: &str, accepted_at: &str) -> Result<(), String> {
        org_invites::consume(self.require_pool()?, id, accepted_at).await
    }

    pub async fn count_org_invites_created_by_since(
        &self,
        invited_by: &str,
        since: &str,
    ) -> Result<i64, String> {
        org_invites::count_created_by_since(self.require_pool()?, invited_by, since).await
    }

    pub async fn set_org_invite_expires_at(
        &self,
        id: &str,
        expires_at: &str,
    ) -> Result<(), String> {
        org_invites::set_expires_at(self.require_pool()?, id, expires_at).await
    }

    // --- repository invites ---

    #[allow(clippy::too_many_arguments)]
    pub async fn insert_repo_invite(
        &self,
        id: &str,
        repository_id: &str,
        email: Option<&str>,
        permission: &str,
        token_hash: &str,
        expires_at: Option<&str>,
        invited_by: &str,
        max_uses: Option<i64>,
    ) -> Result<RepoInviteRow, String> {
        repo_invites::insert_invite(
            self.require_pool()?,
            id,
            repository_id,
            email,
            permission,
            token_hash,
            expires_at,
            invited_by,
            max_uses,
        )
        .await
    }

    pub async fn find_repo_invite_by_id(&self, id: &str) -> Result<Option<RepoInviteRow>, String> {
        repo_invites::find_by_id(self.require_pool()?, id).await
    }

    pub async fn find_repo_invite_by_token_hash(
        &self,
        token_hash: &str,
    ) -> Result<Option<RepoInviteRow>, String> {
        repo_invites::find_by_token_hash(self.require_pool()?, token_hash).await
    }

    pub async fn find_pending_repo_invite_by_repo_email(
        &self,
        repository_id: &str,
        email: &str,
    ) -> Result<Option<RepoInviteRow>, String> {
        repo_invites::find_pending_by_repo_email(self.require_pool()?, repository_id, email).await
    }

    pub async fn list_pending_repo_invites(
        &self,
        repository_id: &str,
    ) -> Result<Vec<RepoInviteRow>, String> {
        repo_invites::list_pending(self.require_pool()?, repository_id).await
    }

    pub async fn revoke_repo_invite(&self, id: &str, revoked_at: &str) -> Result<(), String> {
        repo_invites::revoke(self.require_pool()?, id, revoked_at).await
    }

    /// Atomic seat consumption — errors when the invite is revoked or out of seats.
    pub async fn consume_repo_invite(&self, id: &str, accepted_at: &str) -> Result<(), String> {
        repo_invites::consume(self.require_pool()?, id, accepted_at).await
    }

    pub async fn count_repo_invites_created_by_since(
        &self,
        invited_by: &str,
        since: &str,
    ) -> Result<i64, String> {
        repo_invites::count_created_by_since(self.require_pool()?, invited_by, since).await
    }

    pub async fn set_repo_invite_expires_at(
        &self,
        id: &str,
        expires_at: &str,
    ) -> Result<(), String> {
        repo_invites::set_expires_at(self.require_pool()?, id, expires_at).await
    }

    pub async fn find_repo_collaborator(
        &self,
        repo_id: &str,
        user_id: &str,
    ) -> Result<Option<RepoCollaboratorRow>, String> {
        repo_collaborators::find_collaborator(self.require_pool()?, repo_id, user_id).await
    }

    pub async fn list_repo_collaborators(
        &self,
        repo_id: &str,
    ) -> Result<Vec<RepoCollaboratorListRow>, String> {
        repo_collaborators::list_collaborators(self.require_pool()?, repo_id).await
    }

    pub async fn list_repo_collaborator_grants_for_user(
        &self,
        user_id: &str,
    ) -> Result<Vec<RepoCollaboratorGrantRow>, String> {
        repo_collaborators::list_grants_for_user(self.require_pool()?, user_id).await
    }

    pub async fn insert_repo_collaborator(
        &self,
        repo_id: &str,
        user_id: &str,
        permission: &str,
    ) -> Result<RepoCollaboratorRow, String> {
        repo_collaborators::insert_collaborator(self.require_pool()?, repo_id, user_id, permission)
            .await
    }

    pub async fn update_repo_collaborator_permission(
        &self,
        repo_id: &str,
        user_id: &str,
        permission: &str,
    ) -> Result<RepoCollaboratorRow, String> {
        repo_collaborators::update_collaborator_permission(
            self.require_pool()?,
            repo_id,
            user_id,
            permission,
        )
        .await
    }

    pub async fn remove_repo_collaborator(
        &self,
        repo_id: &str,
        user_id: &str,
    ) -> Result<(), String> {
        repo_collaborators::remove_collaborator(self.require_pool()?, repo_id, user_id).await
    }

    // --- repositories ---

    #[allow(clippy::too_many_arguments)]
    pub async fn insert_repository(
        &self,
        id: &str,
        owner_id: &str,
        owner_type: &str,
        name: &str,
        visibility: &str,
        description: &str,
        default_branch: &str,
    ) -> Result<RepositoryRow, String> {
        let row = repositories::insert_repository(
            self.require_pool()?,
            id,
            owner_id,
            owner_type,
            name,
            visibility,
            description,
            default_branch,
        )
        .await?;
        // D-SOC-14: roots get fork_network_id = id (column from 0020_social).
        let _ = stars::set_fork_network_id(self.require_pool()?, &row.id, &row.id).await;
        if owner_type == "user" {
            let _ = contribution_days::bump(
                self.require_pool()?,
                owner_id,
                &row.id,
                contribution_days::day_of(&row.created_at),
                "repository",
                1,
            )
            .await;
        }
        Ok(row)
    }

    pub async fn star_repository(&self, user_id: &str, repository_id: &str) -> Result<i64, String> {
        stars::star_repository(self.require_pool()?, user_id, repository_id).await
    }

    pub async fn unstar_repository(
        &self,
        user_id: &str,
        repository_id: &str,
    ) -> Result<i64, String> {
        stars::unstar_repository(self.require_pool()?, user_id, repository_id).await
    }

    pub async fn get_repo_star_count(&self, repository_id: &str) -> Result<i64, String> {
        stars::get_star_count(self.require_pool()?, repository_id).await
    }

    pub async fn has_starred_repo(
        &self,
        user_id: &str,
        repository_id: &str,
    ) -> Result<bool, String> {
        stars::has_starred(self.require_pool()?, user_id, repository_id).await
    }

    /// Upsert the viewer's subscription row at `level` (`all` | `participating`
    /// | `ignore`); `watch_count` counts only non-ignore rows (DEBT-06).
    pub async fn watch_repository(
        &self,
        user_id: &str,
        repository_id: &str,
        level: &str,
    ) -> Result<i64, String> {
        watches::watch_repository(self.require_pool()?, user_id, repository_id, level).await
    }

    /// Viewer's subscription level for a repo, `None` when no row exists (DEBT-06).
    pub async fn get_repo_watch_level(
        &self,
        user_id: &str,
        repository_id: &str,
    ) -> Result<Option<String>, String> {
        watches::get_watch_level(self.require_pool()?, user_id, repository_id).await
    }

    /// `(user_id, level)` for every subscription row on a repo — the fan-out
    /// matrix input (DEBT-06).
    pub async fn list_repo_watch_levels(
        &self,
        repository_id: &str,
    ) -> Result<Vec<(String, String)>, String> {
        watches::list_repo_watch_levels(self.require_pool()?, repository_id).await
    }

    /// Repo ids with a subscription row at any level, newest first — the
    /// settings notification matrix (DEBT-06).
    pub async fn list_watched_repo_ids(
        &self,
        user_id: &str,
        offset: i64,
        limit: i64,
    ) -> Result<Vec<String>, String> {
        watches::list_watched_repo_ids(self.require_pool()?, user_id, offset, limit).await
    }

    pub async fn unwatch_repository(
        &self,
        user_id: &str,
        repository_id: &str,
    ) -> Result<i64, String> {
        watches::unwatch_repository(self.require_pool()?, user_id, repository_id).await
    }

    pub async fn get_repo_watch_count(&self, repository_id: &str) -> Result<i64, String> {
        watches::get_watch_count(self.require_pool()?, repository_id).await
    }

    /// Open-issue count for repo chrome tab badges.
    pub async fn count_open_issues_for_repo(&self, repository_id: &str) -> Result<i64, String> {
        issues::count_open_issues_for_repo(self.require_pool()?, repository_id).await
    }

    /// Open-PR count for repo chrome tab badges.
    pub async fn count_open_pulls_for_repo(&self, repository_id: &str) -> Result<i64, String> {
        pulls::count_open_pulls_for_repo(self.require_pool()?, repository_id).await
    }

    pub async fn has_watched_repo(
        &self,
        user_id: &str,
        repository_id: &str,
    ) -> Result<bool, String> {
        watches::has_watched(self.require_pool()?, user_id, repository_id).await
    }

    pub async fn list_repo_watchers(
        &self,
        repository_id: &str,
        q: Option<&str>,
        offset: i64,
        limit: i64,
    ) -> Result<Vec<watches::RepoWatcherListRow>, String> {
        watches::list_repo_watchers(self.require_pool()?, repository_id, q, offset, limit).await
    }

    pub async fn count_repo_watchers(
        &self,
        repository_id: &str,
        q: Option<&str>,
    ) -> Result<i64, String> {
        watches::count_repo_watchers(self.require_pool()?, repository_id, q).await
    }

    // --- user follows (DEBT-06) -------------------------------------------

    /// Idempotent follow edge. Returns `true` when a new edge was created.
    pub async fn follow_user(&self, follower_id: &str, followed_id: &str) -> Result<bool, String> {
        follows::follow_user(self.require_pool()?, follower_id, followed_id).await
    }

    /// Idempotent unfollow. Returns `true` when an edge was removed.
    pub async fn unfollow_user(
        &self,
        follower_id: &str,
        followed_id: &str,
    ) -> Result<bool, String> {
        follows::unfollow_user(self.require_pool()?, follower_id, followed_id).await
    }

    pub async fn is_following_user(
        &self,
        follower_id: &str,
        followed_id: &str,
    ) -> Result<bool, String> {
        follows::is_following(self.require_pool()?, follower_id, followed_id).await
    }

    /// Accounts following `user_id`.
    pub async fn user_follower_count(&self, user_id: &str) -> Result<i64, String> {
        follows::follower_count(self.require_pool()?, user_id).await
    }

    /// Accounts `user_id` follows.
    pub async fn user_following_count(&self, user_id: &str) -> Result<i64, String> {
        follows::following_count(self.require_pool()?, user_id).await
    }

    /// Followers of `user_id`, newest first; `q` filters username/display_name.
    pub async fn list_user_followers(
        &self,
        user_id: &str,
        q: Option<&str>,
        offset: i64,
        limit: i64,
    ) -> Result<Vec<UserFollowListRow>, String> {
        follows::list_followers(self.require_pool()?, user_id, q, offset, limit).await
    }

    /// Accounts `user_id` follows, newest first; `q` filters username/display_name.
    pub async fn list_user_following(
        &self,
        user_id: &str,
        q: Option<&str>,
        offset: i64,
        limit: i64,
    ) -> Result<Vec<UserFollowListRow>, String> {
        follows::list_following(self.require_pool()?, user_id, q, offset, limit).await
    }

    /// Follower count matching the `q` filter used by `list_user_followers`.
    pub async fn count_user_followers(
        &self,
        user_id: &str,
        q: Option<&str>,
    ) -> Result<i64, String> {
        follows::count_followers(self.require_pool()?, user_id, q).await
    }

    /// Following count matching the `q` filter used by `list_user_following`.
    pub async fn count_user_following(
        &self,
        user_id: &str,
        q: Option<&str>,
    ) -> Result<i64, String> {
        follows::count_following(self.require_pool()?, user_id, q).await
    }

    pub async fn list_repo_stargazers(
        &self,
        repository_id: &str,
        q: Option<&str>,
        offset: i64,
        limit: i64,
    ) -> Result<Vec<stars::RepoStargazerListRow>, String> {
        stars::list_repo_stargazers(self.require_pool()?, repository_id, q, offset, limit).await
    }

    pub async fn count_repo_stargazers(
        &self,
        repository_id: &str,
        q: Option<&str>,
    ) -> Result<i64, String> {
        stars::count_repo_stargazers(self.require_pool()?, repository_id, q).await
    }

    pub async fn list_network_forks(
        &self,
        fork_network_id: &str,
        q: Option<&str>,
        sort: stars::ForkListSort,
        offset: i64,
        limit: i64,
    ) -> Result<Vec<stars::RepoForkListRow>, String> {
        stars::list_network_forks(
            self.require_pool()?,
            fork_network_id,
            q,
            sort,
            offset,
            limit,
        )
        .await
    }

    pub async fn count_network_forks(
        &self,
        fork_network_id: &str,
        q: Option<&str>,
    ) -> Result<i64, String> {
        stars::count_network_forks(self.require_pool()?, fork_network_id, q).await
    }

    /// Fork-network members for `repo.insights.forkNetwork` (GIT-26): public
    /// network repos (root included) plus `current_repo_id` itself.
    pub async fn list_fork_network(
        &self,
        fork_network_id: &str,
        current_repo_id: &str,
        limit: i64,
    ) -> Result<Vec<stars::ForkNetworkRow>, String> {
        stars::list_fork_network(
            self.require_pool()?,
            fork_network_id,
            current_repo_id,
            limit,
        )
        .await
    }

    /// Total rows [`Database::list_fork_network`] can return (same filter).
    pub async fn count_fork_network_members(
        &self,
        fork_network_id: &str,
        current_repo_id: &str,
    ) -> Result<i64, String> {
        stars::count_fork_network_members(self.require_pool()?, fork_network_id, current_repo_id)
            .await
    }

    pub async fn get_repo_homepage(&self, repository_id: &str) -> Result<String, String> {
        repositories::get_homepage(self.require_pool()?, repository_id).await
    }

    pub async fn update_repository_metadata(
        &self,
        id: &str,
        description: &str,
        homepage: &str,
    ) -> Result<RepositoryRow, String> {
        repositories::update_metadata(self.require_pool()?, id, description, homepage).await
    }

    pub async fn list_repo_topics(&self, repository_id: &str) -> Result<Vec<String>, String> {
        topics::list_repo_topics(self.require_pool()?, repository_id).await
    }

    pub async fn set_repo_topics(
        &self,
        repository_id: &str,
        topic_names: &[String],
    ) -> Result<Vec<String>, String> {
        topics::set_repo_topics(self.require_pool()?, repository_id, topic_names).await
    }

    /// Topic autocomplete: `(name, linked_repo_count)` most-used first.
    pub async fn suggest_topics(
        &self,
        prefix: &str,
        limit: i64,
    ) -> Result<Vec<(String, i64)>, String> {
        topics::suggest_topics(self.require_pool()?, prefix, limit).await
    }

    pub async fn get_repo_fork_count(&self, repository_id: &str) -> Result<i64, String> {
        repositories::get_fork_count(self.require_pool()?, repository_id).await
    }

    pub async fn recount_fork_count_for_network(&self, network_id: &str) -> Result<i64, String> {
        repositories::recount_fork_count_for_network(self.require_pool()?, network_id).await
    }

    /// Recount and return the network fork_count (alias for fork bump after create).
    pub async fn bump_fork_count_for_network(&self, network_id: &str) -> Result<i64, String> {
        self.recount_fork_count_for_network(network_id).await
    }

    pub async fn get_repo_fork_network_id(
        &self,
        repository_id: &str,
    ) -> Result<Option<String>, String> {
        stars::get_fork_network_id(self.require_pool()?, repository_id).await
    }

    pub async fn set_repo_fork_network_id(
        &self,
        repository_id: &str,
        network_id: &str,
    ) -> Result<(), String> {
        stars::set_fork_network_id(self.require_pool()?, repository_id, network_id).await
    }

    pub async fn find_active_fork_in_network(
        &self,
        owner_id: &str,
        fork_network_id: &str,
    ) -> Result<Option<RepositoryRow>, String> {
        stars::find_active_fork_in_network(self.require_pool()?, owner_id, fork_network_id).await
    }

    pub async fn list_starred_repo_ids(
        &self,
        user_id: &str,
        offset: i64,
        limit: i64,
    ) -> Result<Vec<String>, String> {
        stars::list_starred_repo_ids(self.require_pool()?, user_id, offset, limit).await
    }

    /// Enabled experiment flag keys for `user_id` (WI-0001). Registry order
    /// is applied by callers; absence of a row means the flag is off.
    pub async fn list_user_experiments(&self, user_id: &str) -> Result<Vec<String>, String> {
        experiments::list_user_experiments(self.require_pool()?, user_id).await
    }

    /// Enable or disable one experiment flag for `user_id` (WI-0001).
    /// Idempotent: enabling an enabled flag / disabling a disabled flag is a
    /// no-op.
    pub async fn set_user_experiment(
        &self,
        user_id: &str,
        flag_key: &str,
        enabled: bool,
    ) -> Result<(), String> {
        experiments::set_user_experiment(self.require_pool()?, user_id, flag_key, enabled).await
    }

    // --- saved replies (per-user comment templates) ---

    /// All of a user's saved replies, most recently updated first.
    pub async fn list_saved_replies(&self, user_id: &str) -> Result<Vec<SavedReplyRow>, String> {
        saved_replies::list_saved_replies(self.require_pool()?, user_id).await
    }

    /// Fetch one reply scoped to its owner (`None` when missing or foreign).
    pub async fn find_saved_reply(
        &self,
        user_id: &str,
        id: &str,
    ) -> Result<Option<SavedReplyRow>, String> {
        saved_replies::find_saved_reply(self.require_pool()?, user_id, id).await
    }

    pub async fn insert_saved_reply(
        &self,
        id: &str,
        user_id: &str,
        name: &str,
        body: &str,
    ) -> Result<SavedReplyRow, String> {
        saved_replies::insert_saved_reply(self.require_pool()?, id, user_id, name, body).await
    }

    /// Update name/body; `None` when the row is missing or not the caller's.
    pub async fn update_saved_reply(
        &self,
        user_id: &str,
        id: &str,
        name: &str,
        body: &str,
    ) -> Result<Option<SavedReplyRow>, String> {
        saved_replies::update_saved_reply(self.require_pool()?, user_id, id, name, body).await
    }

    /// Delete scoped to the owner — returns whether a row was removed.
    pub async fn delete_saved_reply(&self, user_id: &str, id: &str) -> Result<bool, String> {
        saved_replies::delete_saved_reply(self.require_pool()?, user_id, id).await
    }

    /// Bodies containing `/uploads/comment-attachments/` markers — the GC
    /// reference set for filesystem-backed comment attachments.
    pub async fn comment_attachment_reference_bodies(&self) -> Result<Vec<String>, String> {
        comment_attachments::bodies_containing_comment_attachment_refs(self.require_pool()?).await
    }

    /// Pinned repo ids for `user_id`, display order (COL-04 profile pins).
    pub async fn list_pinned_repo_ids(&self, user_id: &str) -> Result<Vec<String>, String> {
        pinned_repos::list_pinned_repo_ids(self.require_pool()?, user_id).await
    }

    /// Atomically replace a user's pin list (ordered, caller-validated ids).
    pub async fn set_pinned_repos(
        &self,
        user_id: &str,
        repository_ids: &[String],
    ) -> Result<(), String> {
        pinned_repos::set_pinned_repos(self.require_pool()?, user_id, repository_ids).await
    }

    /// Pinned repo ids for `org_id`, display order (COL-04 org pins).
    pub async fn list_org_pinned_repo_ids(&self, org_id: &str) -> Result<Vec<String>, String> {
        pinned_repos::list_org_pinned_repo_ids(self.require_pool()?, org_id).await
    }

    /// Atomically replace an org's pin list (ordered, caller-validated ids).
    pub async fn set_org_pinned_repos(
        &self,
        org_id: &str,
        repository_ids: &[String],
    ) -> Result<(), String> {
        pinned_repos::set_org_pinned_repos(self.require_pool()?, org_id, repository_ids).await
    }

    /// Pinned issues for `repo_id`, display order (COL-04 repo pins).
    pub async fn list_pinned_issues(&self, repo_id: &str) -> Result<Vec<IssueRow>, String> {
        issues::list_pinned_issues(self.require_pool()?, repo_id).await
    }

    /// Pin `issue_id` at the next position — `Err(issues::ISSUE_TOO_MANY_PINS)`
    /// at the cap, no-op when already pinned.
    pub async fn pin_issue(
        &self,
        repo_id: &str,
        issue_id: &str,
        max_pins: i64,
    ) -> Result<(), String> {
        issues::pin_issue(self.require_pool()?, repo_id, issue_id, max_pins).await
    }

    /// Unpin `issue_id` and renumber the survivors contiguously.
    pub async fn unpin_issue(&self, repo_id: &str, issue_id: &str) -> Result<(), String> {
        issues::unpin_issue(self.require_pool()?, repo_id, issue_id).await
    }

    /// Pinned pull requests for `repo_id`, display order (COL-04 repo pins).
    pub async fn list_pinned_pulls(&self, repo_id: &str) -> Result<Vec<PullRow>, String> {
        pulls::list_pinned_pulls(self.require_pool()?, repo_id).await
    }

    /// Pin `pull_id` at the next position — `Err(pulls::PULL_TOO_MANY_PINS)`
    /// at the cap, no-op when already pinned.
    pub async fn pin_pull(
        &self,
        repo_id: &str,
        pull_id: &str,
        max_pins: i64,
    ) -> Result<(), String> {
        pulls::pin_pull(self.require_pool()?, repo_id, pull_id, max_pins).await
    }

    /// Unpin `pull_id` and renumber the survivors contiguously.
    pub async fn unpin_pull(&self, repo_id: &str, pull_id: &str) -> Result<(), String> {
        pulls::unpin_pull(self.require_pool()?, repo_id, pull_id).await
    }

    pub async fn list_explore_repositories(
        &self,
        q: Option<&str>,
        offset: i64,
        limit: i64,
    ) -> Result<Vec<RepositoryRow>, String> {
        stars::list_explore(self.require_pool()?, q, offset, limit).await
    }

    // ── Sitewide search (`search.global`, DEBT-03) ─────────────────────────
    //
    // All repo-scoped queries apply the viewer-visibility predicate (public +
    // owned/collaborator/org-readable) inside `search.rs` — same policy as
    // `repo::acl::effective_capability` Read.

    pub async fn search_global_repositories(
        &self,
        viewer_user_id: Option<&str>,
        q: &str,
        offset: i64,
        limit: i64,
    ) -> Result<(Vec<GlobalRepoHitRow>, i64), String> {
        search::search_repositories(self.require_pool()?, viewer_user_id, q, offset, limit).await
    }

    pub async fn search_global_issues(
        &self,
        viewer_user_id: Option<&str>,
        q: Option<&str>,
        state: Option<&str>,
        author_id: Option<&str>,
        offset: i64,
        limit: i64,
    ) -> Result<(Vec<GlobalIssueHitRow>, i64), String> {
        search::search_issues(
            self.require_pool()?,
            viewer_user_id,
            q,
            state,
            author_id,
            offset,
            limit,
        )
        .await
    }

    pub async fn search_global_pulls(
        &self,
        viewer_user_id: Option<&str>,
        q: Option<&str>,
        state: Option<&str>,
        author_id: Option<&str>,
        offset: i64,
        limit: i64,
    ) -> Result<(Vec<GlobalPullHitRow>, i64), String> {
        search::search_pulls(
            self.require_pool()?,
            viewer_user_id,
            q,
            state,
            author_id,
            offset,
            limit,
        )
        .await
    }

    /// Caller must gate on a verified session (anti-enumeration).
    pub async fn search_global_users(
        &self,
        q: &str,
        offset: i64,
        limit: i64,
    ) -> Result<(Vec<GlobalUserHitRow>, i64), String> {
        search::search_users(self.require_pool()?, q, offset, limit).await
    }

    pub async fn search_global_orgs(
        &self,
        q: &str,
        offset: i64,
        limit: i64,
    ) -> Result<(Vec<GlobalOrgHitRow>, i64), String> {
        search::search_orgs(self.require_pool()?, q, offset, limit).await
    }

    /// Bounded candidate set for the cross-repo commits/code git scans.
    pub async fn list_global_scan_repos(
        &self,
        viewer_user_id: Option<&str>,
        limit: i64,
    ) -> Result<Vec<ScanRepoRow>, String> {
        search::list_scan_repos(self.require_pool()?, viewer_user_id, limit).await
    }

    pub async fn find_repository_by_owner_name(
        &self,
        owner_id: &str,
        name: &str,
    ) -> Result<Option<RepositoryRow>, String> {
        repositories::find_by_owner_and_name(self.require_pool()?, owner_id, name).await
    }

    pub async fn find_repository_by_id(&self, id: &str) -> Result<Option<RepositoryRow>, String> {
        repositories::find_by_id(self.require_pool()?, id).await
    }

    /// Batch variant — one `IN (...)` round trip.
    pub async fn find_repositories_by_ids(
        &self,
        ids: &[String],
    ) -> Result<Vec<RepositoryRow>, String> {
        repositories::find_many_by_id(self.require_pool()?, ids).await
    }

    pub async fn list_repositories_by_owner(
        &self,
        owner_id: &str,
    ) -> Result<Vec<RepositoryRow>, String> {
        repositories::list_by_owner(self.require_pool()?, owner_id).await
    }

    pub async fn update_repository_visibility(
        &self,
        id: &str,
        visibility: &str,
    ) -> Result<RepositoryRow, String> {
        let row = repositories::update_visibility(self.require_pool()?, id, visibility).await?;
        let _ =
            contribution_days::retag_repo(self.require_pool()?, id, visibility != "public").await;
        Ok(row)
    }

    pub async fn update_repository_name(
        &self,
        id: &str,
        name: &str,
    ) -> Result<RepositoryRow, String> {
        repositories::update_name(self.require_pool()?, id, name).await
    }

    pub async fn update_repository_default_branch(
        &self,
        id: &str,
        default_branch: &str,
    ) -> Result<RepositoryRow, String> {
        repositories::update_default_branch(self.require_pool()?, id, default_branch).await
    }

    pub async fn update_repository_owner(
        &self,
        id: &str,
        owner_id: &str,
        owner_type: &str,
    ) -> Result<RepositoryRow, String> {
        repositories::update_owner(self.require_pool()?, id, owner_id, owner_type).await
    }

    /// Read-only archive toggle (GIT-20) — returns the updated row.
    pub async fn set_repository_archived(
        &self,
        id: &str,
        archived: bool,
    ) -> Result<RepositoryRow, String> {
        repositories::set_archived(self.require_pool()?, id, archived).await
    }

    /// Persist the measured on-disk size of the bare repo (GIT-25 bookkeeping).
    pub async fn update_repository_size_bytes(
        &self,
        id: &str,
        size_bytes: i64,
    ) -> Result<(), String> {
        repositories::update_size_bytes(self.require_pool()?, id, size_bytes).await
    }

    /// Set/clear the per-repo git object size quota override (GIT-25).
    pub async fn update_repository_size_quota(
        &self,
        id: &str,
        size_quota_bytes: Option<i64>,
    ) -> Result<RepositoryRow, String> {
        repositories::update_size_quota_bytes(self.require_pool()?, id, size_quota_bytes).await
    }

    /// Instance git settings singleton (`instance_git_settings`, GIT-25).
    pub async fn get_git_settings(&self) -> Result<git_settings::GitSettingsRow, String> {
        git_settings::get_git_settings(self.require_pool()?).await
    }

    pub async fn update_git_settings(
        &self,
        repo_quota_bytes: Option<i64>,
    ) -> Result<git_settings::GitSettingsRow, String> {
        git_settings::update_git_settings(self.require_pool()?, repo_quota_bytes).await
    }

    pub async fn soft_delete_repository(&self, id: &str) -> Result<(), String> {
        repositories::soft_delete(self.require_pool()?, id).await
    }

    pub async fn list_repo_disk_refs(&self) -> Result<Vec<repositories::RepoDiskRef>, String> {
        repositories::list_repo_disk_refs(self.require_pool()?).await
    }

    pub async fn hard_delete_repository(&self, id: &str) -> Result<(), String> {
        repositories::hard_delete(self.require_pool()?, id).await
    }

    pub async fn hard_delete_repositories_by_owner(
        &self,
        owner_id: &str,
        owner_type: &str,
    ) -> Result<u64, String> {
        repositories::hard_delete_by_owner(self.require_pool()?, owner_id, owner_type).await
    }

    // --- pulls ---

    #[allow(clippy::too_many_arguments)]
    pub async fn insert_pull(
        &self,
        id: &str,
        repo_id: &str,
        number: i64,
        title: &str,
        body: &str,
        author_id: &str,
        base_ref: &str,
        base_sha: &str,
        head_repo_id: &str,
        head_ref: &str,
        head_sha: &str,
        draft: bool,
    ) -> Result<PullRow, String> {
        let row = pulls::insert_pull(
            self.require_pool()?,
            id,
            repo_id,
            number,
            title,
            body,
            author_id,
            base_ref,
            base_sha,
            head_repo_id,
            head_ref,
            head_sha,
            draft,
        )
        .await?;
        let _ = contribution_days::bump(
            self.require_pool()?,
            author_id,
            repo_id,
            contribution_days::day_of(&row.created_at),
            "pull_request",
            1,
        )
        .await;
        Ok(row)
    }

    pub async fn find_pull_by_repo_number(
        &self,
        repo_id: &str,
        number: i64,
    ) -> Result<Option<PullRow>, String> {
        pulls::find_by_repo_and_number(self.require_pool()?, repo_id, number).await
    }

    /// Id lookup — used by project-card enrichment and other cross-entity
    /// joins that only hold the row id.
    pub async fn find_pull_by_id(&self, id: &str) -> Result<Option<PullRow>, String> {
        pulls::find_by_id(self.require_pool()?, id).await
    }

    pub async fn list_open_pulls_for_head_repo_ref(
        &self,
        head_repo_id: &str,
        head_ref: &str,
    ) -> Result<Vec<PullRow>, String> {
        pulls::list_open_by_head_repo_ref(self.require_pool()?, head_repo_id, head_ref).await
    }

    pub async fn list_pulls_for_repo(
        &self,
        repo_id: &str,
        state: Option<&str>,
        offset: u32,
        limit: u32,
    ) -> Result<(Vec<PullRow>, i64), String> {
        pulls::list_by_repo(self.require_pool()?, repo_id, state, offset, limit).await
    }

    pub async fn search_pulls_for_repo(
        &self,
        repo_id: &str,
        filters: pulls::PullSearchFilters<'_>,
    ) -> Result<(Vec<PullRow>, i64), String> {
        pulls::search_by_repo(self.require_pool()?, repo_id, filters).await
    }

    pub async fn set_pull_state(
        &self,
        id: &str,
        state: &str,
        closed_at: Option<&str>,
        closed_by: Option<&str>,
    ) -> Result<bool, String> {
        pulls::set_state(self.require_pool()?, id, state, closed_at, closed_by).await
    }

    pub async fn close_pull_and_clear_auto_merge(
        &self,
        id: &str,
        closed_at: &str,
        closed_by: &str,
    ) -> Result<bool, String> {
        pulls::close_and_clear_auto_merge(self.require_pool()?, id, closed_at, closed_by).await
    }

    pub async fn get_repo_merge_settings(
        &self,
        repo_id: &str,
    ) -> Result<RepoMergeSettingsRow, String> {
        pulls::get_merge_settings(self.require_pool()?, repo_id).await
    }

    pub async fn patch_repo_merge_settings(
        &self,
        repo_id: &str,
        allow_merge_commit: Option<bool>,
        allow_squash_merge: Option<bool>,
        allow_rebase_merge: Option<bool>,
        allow_auto_merge: Option<bool>,
    ) -> Result<(), String> {
        pulls::patch_merge_settings(
            self.require_pool()?,
            repo_id,
            allow_merge_commit,
            allow_squash_merge,
            allow_rebase_merge,
            allow_auto_merge,
        )
        .await
    }

    pub async fn set_repo_merge_settings(
        &self,
        repo_id: &str,
        allow_merge_commit: bool,
        allow_squash_merge: bool,
        allow_rebase_merge: bool,
        allow_auto_merge: bool,
    ) -> Result<(), String> {
        pulls::set_merge_settings(
            self.require_pool()?,
            repo_id,
            allow_merge_commit,
            allow_squash_merge,
            allow_rebase_merge,
            allow_auto_merge,
        )
        .await
    }

    /// Arm auto-merge on a pull (COL-07).
    #[allow(clippy::too_many_arguments)]
    pub async fn set_pull_auto_merge(
        &self,
        id: &str,
        expected_head_sha: &str,
        expected_base_ref: &str,
        method: &str,
        set_by: &str,
        commit_title: Option<&str>,
        commit_message: Option<&str>,
    ) -> Result<bool, String> {
        pulls::set_pull_auto_merge(
            self.require_pool()?,
            id,
            expected_head_sha,
            expected_base_ref,
            method,
            set_by,
            commit_title,
            commit_message,
        )
        .await
    }

    /// Disarm auto-merge — explicit disable, head push, retarget, close.
    pub async fn clear_pull_auto_merge(&self, id: &str) -> Result<bool, String> {
        pulls::clear_pull_auto_merge(self.require_pool()?, id).await
    }

    /// Claim a pull for the interval between final eligibility checks and publication.
    pub async fn claim_pull_merge(
        &self,
        id: &str,
        expected_head_sha: &str,
        expected_base_ref: &str,
        expected_auto_merge_method: Option<&str>,
        expected_auto_merge_set_by: Option<&str>,
        claim_id: &str,
    ) -> Result<bool, String> {
        pulls::claim_pull_merge(
            self.require_pool()?,
            id,
            expected_head_sha,
            expected_base_ref,
            expected_auto_merge_method,
            expected_auto_merge_set_by,
            claim_id,
        )
        .await
    }

    pub async fn claim_pull_merge_with_publication(
        &self,
        id: &str,
        expected_head_sha: &str,
        expected_base_ref: &str,
        expected_auto_merge_method: Option<&str>,
        expected_auto_merge_set_by: Option<&str>,
        publication: &pull_merge_publications::PullMergePublicationRow,
    ) -> Result<bool, String> {
        pulls::claim_pull_merge_with_publication(
            self.require_pool()?,
            id,
            expected_head_sha,
            expected_base_ref,
            expected_auto_merge_method,
            expected_auto_merge_set_by,
            publication,
        )
        .await
    }

    pub async fn release_pull_merge_claim(&self, id: &str, claim_id: &str) -> Result<bool, String> {
        pulls::release_pull_merge_claim(self.require_pool()?, id, claim_id).await
    }

    pub async fn touch_pull_merge_publication(
        &self,
        pull_id: &str,
        claim_id: &str,
    ) -> Result<bool, String> {
        pull_merge_publications::touch(self.require_pool()?, pull_id, claim_id).await
    }

    pub async fn set_pull_merge_publication_base_sha(
        &self,
        pull_id: &str,
        claim_id: &str,
        base_sha: &str,
    ) -> Result<bool, String> {
        pull_merge_publications::set_base_sha(self.require_pool()?, pull_id, claim_id, base_sha)
            .await
    }

    pub async fn set_pull_merge_publication_sha(
        &self,
        pull_id: &str,
        claim_id: &str,
        merge_sha: &str,
    ) -> Result<bool, String> {
        pull_merge_publications::set_merge_sha(self.require_pool()?, pull_id, claim_id, merge_sha)
            .await
    }

    pub async fn list_stale_pull_merge_publications(
        &self,
        cutoff: &str,
        limit: i64,
    ) -> Result<Vec<pull_merge_publications::PullMergePublicationRow>, String> {
        pull_merge_publications::list_stale(self.require_pool()?, cutoff, limit).await
    }

    pub async fn find_pull_merge_publication(
        &self,
        pull_id: &str,
    ) -> Result<Option<pull_merge_publications::PullMergePublicationRow>, String> {
        pull_merge_publications::find(self.require_pool()?, pull_id).await
    }

    pub async fn delete_pull_merge_publication(&self, claim_id: &str) -> Result<(), String> {
        pull_merge_publications::delete(self.require_pool()?, claim_id).await
    }

    pub async fn discard_stale_pull_merge_publication_and_release(
        &self,
        pull_id: &str,
        claim_id: &str,
        cutoff: &str,
    ) -> Result<bool, String> {
        pull_merge_publications::discard_stale_and_release(
            self.require_pool()?,
            pull_id,
            claim_id,
            cutoff,
        )
        .await
    }

    pub async fn discard_pull_merge_publication_and_release(
        &self,
        pull_id: &str,
        claim_id: &str,
    ) -> Result<bool, String> {
        pull_merge_publications::discard_and_release(self.require_pool()?, pull_id, claim_id).await
    }

    /// Open pulls armed for auto-merge whose head is `head_sha`.
    pub async fn list_armed_pulls_for_head(
        &self,
        repo_id: &str,
        head_sha: &str,
    ) -> Result<Vec<PullRow>, String> {
        pulls::list_armed_pulls_for_head(self.require_pool()?, repo_id, head_sha).await
    }

    /// Open pulls in a repository that are armed for auto-merge.
    pub async fn list_armed_pulls_for_repo(&self, repo_id: &str) -> Result<Vec<PullRow>, String> {
        pulls::list_armed_pulls_for_repo(self.require_pool()?, repo_id).await
    }

    pub async fn set_repo_forked_from(
        &self,
        repo_id: &str,
        forked_from: Option<&str>,
    ) -> Result<(), String> {
        pulls::set_forked_from(self.require_pool()?, repo_id, forked_from).await
    }

    pub async fn get_repo_forked_from(&self, repo_id: &str) -> Result<Option<String>, String> {
        pulls::get_forked_from(self.require_pool()?, repo_id).await
    }

    pub async fn update_pull_base_sha_if_ref(
        &self,
        id: &str,
        expected_base_ref: &str,
        base_sha: &str,
    ) -> Result<bool, String> {
        pulls::update_base_sha_if_ref(self.require_pool()?, id, expected_base_ref, base_sha).await
    }

    /// `base = None` preserves the stored base — a title/body/draft-only
    /// edit must not overwrite a base changed after the caller's snapshot.
    pub async fn update_pull_fields(
        &self,
        id: &str,
        title: &str,
        body: &str,
        draft: Option<bool>,
        base: Option<(&str, &str)>,
    ) -> Result<bool, String> {
        pulls::update_fields(self.require_pool()?, id, title, body, draft, base).await
    }

    pub async fn mark_pull_merged(
        &self,
        id: &str,
        expected_head_sha: &str,
        merged_by: &str,
        merge_commit_sha: &str,
        merge_method: &str,
        merged_at: &str,
    ) -> Result<bool, String> {
        pulls::mark_merged(
            self.require_pool()?,
            id,
            expected_head_sha,
            merged_by,
            merge_commit_sha,
            merge_method,
            merged_at,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn mark_claimed_pull_merged(
        &self,
        id: &str,
        expected_head_sha: &str,
        merged_by: &str,
        merge_commit_sha: &str,
        merge_method: &str,
        merged_at: &str,
        claim_id: &str,
    ) -> Result<bool, String> {
        pulls::mark_merged_claimed(
            self.require_pool()?,
            id,
            expected_head_sha,
            merged_by,
            merge_commit_sha,
            merge_method,
            merged_at,
            claim_id,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn insert_pull_comment(
        &self,
        id: &str,
        pull_id: &str,
        author_id: &str,
        body: &str,
        path: Option<&str>,
        side: Option<&str>,
        line: Option<i64>,
        start_line: Option<i64>,
        commit_sha: Option<&str>,
        pending: bool,
    ) -> Result<PullCommentRow, String> {
        pulls::insert_pull_comment(
            self.require_pool()?,
            id,
            pull_id,
            author_id,
            body,
            path,
            side,
            line,
            start_line,
            commit_sha,
            pending,
        )
        .await
    }

    pub async fn find_pull_comment_by_id(
        &self,
        id: &str,
    ) -> Result<Option<PullCommentRow>, String> {
        pulls::find_pull_comment_by_id(self.require_pool()?, id).await
    }

    pub async fn list_pull_comments(
        &self,
        pull_id: &str,
        viewer_id: Option<&str>,
    ) -> Result<Vec<PullCommentRow>, String> {
        pulls::list_pull_comments(self.require_pool()?, pull_id, viewer_id).await
    }

    /// Latest non-dismissed review commit SHA for (pull, author).
    pub async fn latest_review_commit_sha(
        &self,
        pull_id: &str,
        author_id: &str,
    ) -> Result<Option<String>, String> {
        pulls::latest_review_commit_sha(self.require_pool()?, pull_id, author_id).await
    }

    /// Distinct comment author ids — participant fan-out (no body transfer).
    pub async fn list_pull_comment_author_ids(&self, pull_id: &str) -> Result<Vec<String>, String> {
        pulls::list_pull_comment_author_ids(self.require_pool()?, pull_id).await
    }

    pub async fn set_pull_comment_resolved(
        &self,
        id: &str,
        resolved: bool,
    ) -> Result<PullCommentRow, String> {
        pulls::set_pull_comment_resolved(self.require_pool()?, id, resolved).await
    }

    pub async fn update_pull_comment_body(
        &self,
        id: &str,
        body: &str,
    ) -> Result<PullCommentRow, String> {
        pulls::update_pull_comment_body(self.require_pool()?, id, body).await
    }

    /// Deleting a pull comment cascades its `pull_comment_revisions` rows.
    pub async fn delete_pull_comment(&self, id: &str) -> Result<(), String> {
        pulls::delete_pull_comment(self.require_pool()?, id).await
    }

    pub async fn insert_pull_comment_revision(
        &self,
        id: &str,
        comment_id: &str,
        editor_id: &str,
        body: &str,
    ) -> Result<CommentRevisionRow, String> {
        pulls::insert_pull_comment_revision(self.require_pool()?, id, comment_id, editor_id, body)
            .await
    }

    pub async fn list_pull_comment_revisions(
        &self,
        comment_id: &str,
    ) -> Result<Vec<CommentRevisionRow>, String> {
        pulls::list_pull_comment_revisions(self.require_pool()?, comment_id).await
    }

    pub async fn mark_pull_line_comments_outdated(&self, pull_id: &str) -> Result<(), String> {
        pulls::mark_pull_line_comments_outdated(self.require_pool()?, pull_id).await
    }

    pub async fn update_pull_head_sha(
        &self,
        id: &str,
        head_sha: &str,
    ) -> Result<PullHeadUpdate, String> {
        pulls::update_pull_head_sha(self.require_pool()?, id, head_sha).await
    }

    /// Set/clear a pull's milestone (`None` clears).
    pub async fn set_pull_milestone(
        &self,
        pull_id: &str,
        milestone_id: Option<&str>,
    ) -> Result<(), String> {
        pulls::set_pull_milestone(self.require_pool()?, pull_id, milestone_id).await
    }

    pub async fn pull_has_label(&self, pull_id: &str, label: &str) -> Result<bool, String> {
        pulls::pull_has_label(self.require_pool()?, pull_id, label).await
    }

    pub async fn pull_has_assignee(&self, pull_id: &str, user_id: &str) -> Result<bool, String> {
        pulls::pull_has_assignee(self.require_pool()?, pull_id, user_id).await
    }

    pub async fn list_pull_assignees(
        &self,
        pull_id: &str,
    ) -> Result<Vec<pulls::PullAssigneeRow>, String> {
        pulls::list_pull_assignees(self.require_pool()?, pull_id).await
    }

    /// Batch variant — `(pull_id, assignee)` pairs in one `IN (...)` round trip.
    pub async fn list_pull_assignees_for_pulls(
        &self,
        pull_ids: &[String],
    ) -> Result<Vec<(String, pulls::PullAssigneeRow)>, String> {
        pulls::list_pull_assignees_for_pulls(self.require_pool()?, pull_ids).await
    }

    /// Replace the assignee set on a pull (WI-0001).
    pub async fn set_pull_assignees(
        &self,
        pull_id: &str,
        user_ids: &[String],
    ) -> Result<(), String> {
        pulls::set_pull_assignees(self.require_pool()?, pull_id, user_ids).await
    }

    /// Labels on a pull, name-sorted (WI-0001).
    pub async fn list_pull_labels(&self, pull_id: &str) -> Result<Vec<LabelRow>, String> {
        issue_labels::list_labels_for_pull(self.require_pool()?, pull_id).await
    }

    /// Batch `list_pull_labels` — `(pull_id, label)` pairs in one round trip.
    pub async fn list_pull_labels_for_pulls(
        &self,
        pull_ids: &[String],
    ) -> Result<Vec<(String, LabelRow)>, String> {
        issue_labels::list_labels_for_pulls(self.require_pool()?, pull_ids).await
    }

    /// Replace the label set on a pull (WI-0001).
    pub async fn set_pull_labels(&self, pull_id: &str, label_ids: &[String]) -> Result<(), String> {
        pulls::set_pull_labels(self.require_pool()?, pull_id, label_ids).await
    }

    /// Mark/unmark a changed file viewed for a user (WI-0001).
    pub async fn set_pull_file_view(
        &self,
        pull_id: &str,
        user_id: &str,
        path: &str,
        head_sha: &str,
        viewed: bool,
    ) -> Result<(), String> {
        pulls::set_pull_file_view(
            self.require_pool()?,
            pull_id,
            user_id,
            path,
            head_sha,
            viewed,
        )
        .await
    }

    /// Paths a user marked viewed on a pull (WI-0001).
    pub async fn list_pull_file_views(
        &self,
        pull_id: &str,
        user_id: &str,
    ) -> Result<Vec<String>, String> {
        pulls::list_pull_file_views(self.require_pool()?, pull_id, user_id).await
    }

    /// Attach pull comments to a review — pending-review submission (WI-0001).
    pub async fn link_pull_comments_to_review(
        &self,
        pull_id: &str,
        review_id: &str,
        author_id: &str,
        comment_ids: &[String],
    ) -> Result<(), String> {
        pulls::link_pull_comments_to_review(
            self.require_pool()?,
            pull_id,
            review_id,
            author_id,
            comment_ids,
        )
        .await
    }

    /// Subset of `pull_ids` carrying a label matching `label` (id or name).
    pub async fn pull_ids_with_label(
        &self,
        pull_ids: &[String],
        label: &str,
    ) -> Result<Vec<String>, String> {
        pulls::pull_ids_with_label(self.require_pool()?, pull_ids, label).await
    }

    /// Batch `list_pull_reviews` — one `IN (...)` round trip for many pulls.
    pub async fn list_reviews_for_pulls(
        &self,
        pull_ids: &[String],
    ) -> Result<Vec<PullReviewRow>, String> {
        pulls::list_reviews_for_pulls(self.require_pool()?, pull_ids).await
    }

    pub async fn insert_pull_review(
        &self,
        id: &str,
        pull_id: &str,
        author_id: &str,
        state: &str,
        body: &str,
        commit_sha: Option<&str>,
    ) -> Result<PullReviewRow, String> {
        let row = pulls::insert_pull_review(
            self.require_pool()?,
            id,
            pull_id,
            author_id,
            state,
            body,
            commit_sha,
        )
        .await?;
        let _ = contribution_days::bump_for_pull(
            self.require_pool()?,
            author_id,
            pull_id,
            contribution_days::day_of(&row.submitted_at),
            "review",
            1,
        )
        .await;
        Ok(row)
    }

    pub async fn find_pull_review_by_id(&self, id: &str) -> Result<Option<PullReviewRow>, String> {
        pulls::find_pull_review_by_id(self.require_pool()?, id).await
    }

    pub async fn list_pull_reviews(&self, pull_id: &str) -> Result<Vec<PullReviewRow>, String> {
        pulls::list_pull_reviews(self.require_pool()?, pull_id).await
    }

    /// Distinct review author ids — participant fan-out (no row transfer).
    pub async fn list_pull_review_author_ids(&self, pull_id: &str) -> Result<Vec<String>, String> {
        pulls::list_pull_review_author_ids(self.require_pool()?, pull_id).await
    }

    pub async fn dismiss_pull_review(
        &self,
        id: &str,
        reason: Option<&str>,
        dismissed_at: &str,
    ) -> Result<PullReviewRow, String> {
        pulls::dismiss_pull_review(self.require_pool()?, id, reason, dismissed_at).await
    }

    pub async fn upsert_pull_review_request(
        &self,
        pull_id: &str,
        user_id: &str,
        requested_by: &str,
    ) -> Result<bool, String> {
        pulls::upsert_review_request(self.require_pool()?, pull_id, user_id, requested_by).await
    }

    pub async fn delete_pull_review_request(
        &self,
        pull_id: &str,
        user_id: &str,
    ) -> Result<(), String> {
        pulls::delete_review_request(self.require_pool()?, pull_id, user_id).await
    }

    pub async fn list_pull_review_request_user_ids(
        &self,
        pull_id: &str,
    ) -> Result<Vec<String>, String> {
        pulls::list_review_request_user_ids(self.require_pool()?, pull_id).await
    }

    // --- branch protection + commit statuses (Phase 13) ---

    pub async fn list_branch_protection_rules(
        &self,
        repo_id: &str,
    ) -> Result<Vec<BranchProtectionRuleRow>, String> {
        branch_protection::list_rules(self.require_pool()?, repo_id).await
    }

    pub async fn find_branch_protection_rule(
        &self,
        repo_id: &str,
        rule_id: &str,
    ) -> Result<Option<BranchProtectionRuleRow>, String> {
        branch_protection::find_rule(self.require_pool()?, repo_id, rule_id).await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn insert_branch_protection_rule(
        &self,
        id: &str,
        repo_id: &str,
        pattern: &str,
        require_reviews: bool,
        required_approving_review_count: i32,
        dismiss_stale_reviews: bool,
        require_conversation_resolution: bool,
        require_last_push_approval: bool,
        required_status_contexts: &str,
        strict_status_checks: bool,
        allow_force_pushes: bool,
        allow_deletions: bool,
        enforce_admins: bool,
        required_linear_history: bool,
        lock_branch: bool,
        require_signed_commits: bool,
        required_merge_queue: bool,
        require_code_owner_reviews: bool,
    ) -> Result<BranchProtectionRuleRow, String> {
        branch_protection::insert_rule(
            self.require_pool()?,
            id,
            repo_id,
            pattern,
            require_reviews,
            required_approving_review_count,
            dismiss_stale_reviews,
            require_conversation_resolution,
            require_last_push_approval,
            required_status_contexts,
            strict_status_checks,
            allow_force_pushes,
            allow_deletions,
            enforce_admins,
            required_linear_history,
            lock_branch,
            require_signed_commits,
            required_merge_queue,
            require_code_owner_reviews,
        )
        .await
    }

    #[expect(clippy::too_many_arguments)]
    pub async fn insert_pull_review_with_comments(
        &self,
        id: &str,
        pull_id: &str,
        author_id: &str,
        state: &str,
        body: &str,
        commit_sha: Option<&str>,
        comment_ids: &[String],
    ) -> Result<PullReviewRow, String> {
        let row = pulls::insert_pull_review_with_comments(
            self.require_pool()?,
            id,
            pull_id,
            author_id,
            state,
            body,
            commit_sha,
            comment_ids,
        )
        .await?;
        let _ = contribution_days::bump_for_pull(
            self.require_pool()?,
            author_id,
            pull_id,
            contribution_days::day_of(&row.submitted_at),
            "review",
            1,
        )
        .await;
        Ok(row)
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn update_branch_protection_rule(
        &self,
        repo_id: &str,
        rule_id: &str,
        pattern: &str,
        require_reviews: bool,
        required_approving_review_count: i32,
        dismiss_stale_reviews: bool,
        require_conversation_resolution: bool,
        require_last_push_approval: bool,
        required_status_contexts: &str,
        strict_status_checks: bool,
        allow_force_pushes: bool,
        allow_deletions: bool,
        enforce_admins: bool,
        required_linear_history: bool,
        lock_branch: bool,
        require_signed_commits: bool,
        required_merge_queue: bool,
        require_code_owner_reviews: bool,
    ) -> Result<BranchProtectionRuleRow, String> {
        branch_protection::update_rule(
            self.require_pool()?,
            repo_id,
            rule_id,
            pattern,
            require_reviews,
            required_approving_review_count,
            dismiss_stale_reviews,
            require_conversation_resolution,
            require_last_push_approval,
            required_status_contexts,
            strict_status_checks,
            allow_force_pushes,
            allow_deletions,
            enforce_admins,
            required_linear_history,
            lock_branch,
            require_signed_commits,
            required_merge_queue,
            require_code_owner_reviews,
        )
        .await
    }

    pub async fn delete_branch_protection_rule(
        &self,
        repo_id: &str,
        rule_id: &str,
    ) -> Result<(), String> {
        branch_protection::delete_rule(self.require_pool()?, repo_id, rule_id).await
    }

    // --- tag protection rulesets (GIT-21) ---

    pub async fn list_tag_protection_rules(
        &self,
        repo_id: &str,
    ) -> Result<Vec<TagProtectionRuleRow>, String> {
        tag_protection::list_rules(self.require_pool()?, repo_id).await
    }

    pub async fn find_tag_protection_rule(
        &self,
        repo_id: &str,
        rule_id: &str,
    ) -> Result<Option<TagProtectionRuleRow>, String> {
        tag_protection::find_rule(self.require_pool()?, repo_id, rule_id).await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn insert_tag_protection_rule(
        &self,
        id: &str,
        repo_id: &str,
        pattern: &str,
        allow_create: bool,
        allow_update: bool,
        allow_delete: bool,
        enforce_admins: bool,
    ) -> Result<TagProtectionRuleRow, String> {
        tag_protection::insert_rule(
            self.require_pool()?,
            id,
            repo_id,
            pattern,
            allow_create,
            allow_update,
            allow_delete,
            enforce_admins,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn update_tag_protection_rule(
        &self,
        repo_id: &str,
        rule_id: &str,
        pattern: &str,
        allow_create: bool,
        allow_update: bool,
        allow_delete: bool,
        enforce_admins: bool,
    ) -> Result<TagProtectionRuleRow, String> {
        tag_protection::update_rule(
            self.require_pool()?,
            repo_id,
            rule_id,
            pattern,
            allow_create,
            allow_update,
            allow_delete,
            enforce_admins,
        )
        .await
    }

    pub async fn delete_tag_protection_rule(
        &self,
        repo_id: &str,
        rule_id: &str,
    ) -> Result<(), String> {
        tag_protection::delete_rule(self.require_pool()?, repo_id, rule_id).await
    }

    pub async fn list_commit_statuses(
        &self,
        repo_id: &str,
        sha: &str,
    ) -> Result<Vec<CommitStatusRow>, String> {
        branch_protection::list_statuses_for_sha(self.require_pool()?, repo_id, sha).await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn upsert_commit_status(
        &self,
        id: &str,
        repo_id: &str,
        sha: &str,
        context: &str,
        state: &str,
        description: &str,
        target_url: Option<&str>,
        creator_id: Option<&str>,
    ) -> Result<CommitStatusRow, String> {
        branch_protection::upsert_status(
            self.require_pool()?,
            id,
            repo_id,
            sha,
            context,
            state,
            description,
            target_url,
            creator_id,
        )
        .await
    }

    // --- issues ---

    pub async fn allocate_next_issue_number(&self, repo_id: &str) -> Result<i64, String> {
        issues::allocate_next_number(self.require_pool()?, repo_id).await
    }

    pub async fn insert_issue(
        &self,
        id: &str,
        repo_id: &str,
        author_id: &str,
        title: &str,
        body: &str,
    ) -> Result<IssueRow, String> {
        let row =
            issues::insert_issue(self.require_pool()?, id, repo_id, author_id, title, body).await?;
        let _ = contribution_days::bump(
            self.require_pool()?,
            author_id,
            repo_id,
            contribution_days::day_of(&row.created_at),
            "issue",
            1,
        )
        .await;
        Ok(row)
    }

    pub async fn find_issue_by_id(&self, id: &str) -> Result<Option<IssueRow>, String> {
        issues::find_by_id(self.require_pool()?, id).await
    }

    pub async fn find_issue_by_repo_number(
        &self,
        repo_id: &str,
        number: i64,
    ) -> Result<Option<IssueRow>, String> {
        issues::find_by_repo_number(self.require_pool()?, repo_id, number).await
    }

    /// List issues with state/author/label/assignee/text filters (D-ISS-16..18).
    /// Returns `(rows, total)`.
    pub async fn list_issues_for_repo(
        &self,
        repo_id: &str,
        filters: issues::IssueListFilters<'_>,
    ) -> Result<(Vec<IssueRow>, i64), String> {
        issues::list_for_repo(self.require_pool()?, repo_id, filters).await
    }

    /// Hard-delete; does not reclaim `#N` (D-ISS-01).
    pub async fn delete_issue(&self, id: &str) -> Result<(), String> {
        issues::delete_issue(self.require_pool()?, id).await
    }

    // --- milestones ---

    /// Allocate the next per-repo milestone `#N` (monotonic; never reclaims).
    pub async fn allocate_next_milestone_number(&self, repo_id: &str) -> Result<i64, String> {
        milestones::allocate_next_number(self.require_pool()?, repo_id).await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn insert_milestone(
        &self,
        id: &str,
        repo_id: &str,
        number: i64,
        title: &str,
        description: &str,
        due_on: Option<&str>,
        creator_id: Option<&str>,
    ) -> Result<MilestoneRow, String> {
        milestones::insert_milestone(
            self.require_pool()?,
            id,
            repo_id,
            number,
            title,
            description,
            due_on,
            creator_id,
        )
        .await
    }

    pub async fn find_milestone_by_id(&self, id: &str) -> Result<Option<MilestoneRow>, String> {
        milestones::find_milestone_by_id(self.require_pool()?, id).await
    }

    pub async fn find_milestone_by_repo_number(
        &self,
        repo_id: &str,
        number: i64,
    ) -> Result<Option<MilestoneRow>, String> {
        milestones::find_milestone_by_repo_number(self.require_pool()?, repo_id, number).await
    }

    /// Case-insensitive title match within a repo (duplicate-create check).
    pub async fn find_milestone_by_repo_title(
        &self,
        repo_id: &str,
        title: &str,
    ) -> Result<Option<MilestoneRow>, String> {
        milestones::find_milestone_by_repo_title(self.require_pool()?, repo_id, title).await
    }

    /// `state` is `open`/`closed`/`all` — sorted by soonest due date.
    pub async fn list_milestones_for_repo(
        &self,
        repo_id: &str,
        state: &str,
    ) -> Result<Vec<MilestoneRow>, String> {
        milestones::list_milestones_for_repo(self.require_pool()?, repo_id, state).await
    }

    /// Batch lookup for issue enrichment.
    pub async fn list_milestones_by_ids(
        &self,
        ids: &[String],
    ) -> Result<Vec<MilestoneRow>, String> {
        milestones::list_milestones_by_ids(self.require_pool()?, ids).await
    }

    /// Edit title/description/due_on — `due_on` `Some(None)` clears the date.
    /// `None` when the milestone vanished mid-update.
    pub async fn update_milestone(
        &self,
        id: &str,
        title: Option<&str>,
        description: Option<&str>,
        due_on: Option<Option<&str>>,
    ) -> Result<Option<MilestoneRow>, String> {
        milestones::update_milestone(self.require_pool()?, id, title, description, due_on).await
    }

    /// Open/close a milestone (`closed_at` stamps on close, clears on reopen).
    /// `None` when the milestone vanished mid-update.
    pub async fn set_milestone_state(
        &self,
        id: &str,
        state: &str,
    ) -> Result<Option<MilestoneRow>, String> {
        milestones::set_milestone_state(self.require_pool()?, id, state).await
    }

    /// Hard-delete; `issues.milestone_id` clears via `ON DELETE SET NULL`.
    pub async fn delete_milestone(&self, id: &str) -> Result<(), String> {
        milestones::delete_milestone(self.require_pool()?, id).await
    }

    /// Set/clear an issue's milestone (`None` clears).
    pub async fn set_issue_milestone(
        &self,
        issue_id: &str,
        milestone_id: Option<&str>,
    ) -> Result<(), String> {
        milestones::set_issue_milestone(self.require_pool()?, issue_id, milestone_id).await
    }

    // --- projects (classic boards) ---

    pub async fn allocate_next_project_number(&self, repo_id: &str) -> Result<i64, String> {
        projects::allocate_next_project_number(self.require_pool()?, repo_id).await
    }

    pub async fn insert_project(
        &self,
        id: &str,
        repo_id: &str,
        number: i64,
        title: &str,
        body: &str,
        creator_id: Option<&str>,
    ) -> Result<ProjectRow, String> {
        projects::insert_project(
            self.require_pool()?,
            id,
            repo_id,
            number,
            title,
            body,
            creator_id,
        )
        .await
    }

    pub async fn find_project_by_id(&self, id: &str) -> Result<Option<ProjectRow>, String> {
        projects::find_project_by_id(self.require_pool()?, id).await
    }

    pub async fn find_project_by_repo_number(
        &self,
        repo_id: &str,
        number: i64,
    ) -> Result<Option<ProjectRow>, String> {
        projects::find_project_by_repo_number(self.require_pool()?, repo_id, number).await
    }

    pub async fn list_projects_for_repo(
        &self,
        repo_id: &str,
        state: &str,
    ) -> Result<Vec<ProjectRow>, String> {
        projects::list_projects_for_repo(self.require_pool()?, repo_id, state).await
    }

    pub async fn update_project(
        &self,
        id: &str,
        title: Option<&str>,
        body: Option<&str>,
    ) -> Result<Option<ProjectRow>, String> {
        projects::update_project(self.require_pool()?, id, title, body).await
    }

    pub async fn set_project_state(
        &self,
        id: &str,
        state: &str,
    ) -> Result<Option<ProjectRow>, String> {
        projects::set_project_state(self.require_pool()?, id, state).await
    }

    pub async fn delete_project(&self, id: &str) -> Result<(), String> {
        projects::delete_project(self.require_pool()?, id).await
    }

    pub async fn find_column_by_id(&self, id: &str) -> Result<Option<ProjectColumnRow>, String> {
        projects::find_column_by_id(self.require_pool()?, id).await
    }

    pub async fn find_column_in_project(
        &self,
        project_id: &str,
        id: &str,
    ) -> Result<Option<ProjectColumnRow>, String> {
        projects::find_column_in_project(self.require_pool()?, project_id, id).await
    }

    pub async fn list_columns_for_project(
        &self,
        project_id: &str,
    ) -> Result<Vec<ProjectColumnRow>, String> {
        projects::list_columns_for_project(self.require_pool()?, project_id).await
    }

    pub async fn insert_project_column(
        &self,
        id: &str,
        project_id: &str,
        name: &str,
    ) -> Result<ProjectColumnRow, String> {
        projects::insert_project_column(self.require_pool()?, id, project_id, name).await
    }

    pub async fn update_project_column(
        &self,
        id: &str,
        name: &str,
    ) -> Result<Option<ProjectColumnRow>, String> {
        projects::update_project_column(self.require_pool()?, id, name).await
    }

    pub async fn move_project_column(
        &self,
        id: &str,
        new_position: i64,
    ) -> Result<Option<ProjectColumnRow>, String> {
        projects::move_project_column(self.require_pool()?, id, new_position).await
    }

    pub async fn delete_project_column(&self, id: &str) -> Result<(), String> {
        projects::delete_project_column(self.require_pool()?, id).await
    }

    pub async fn find_card_by_id(&self, id: &str) -> Result<Option<ProjectCardRow>, String> {
        projects::find_card_by_id(self.require_pool()?, id).await
    }

    pub async fn find_card_in_column(
        &self,
        column_id: &str,
        id: &str,
    ) -> Result<Option<ProjectCardRow>, String> {
        projects::find_card_in_column(self.require_pool()?, column_id, id).await
    }

    pub async fn list_cards_for_column(
        &self,
        column_id: &str,
        include_archived: bool,
    ) -> Result<Vec<ProjectCardRow>, String> {
        projects::list_cards_for_column(self.require_pool()?, column_id, include_archived).await
    }

    /// Non-archived cards in `repo_id` linked to `content_id`
    /// (`content_type` = `issue` | `pull_request`) — PR rail Projects.
    pub async fn list_project_cards_for_content(
        &self,
        repo_id: &str,
        content_type: &str,
        content_id: &str,
    ) -> Result<Vec<ProjectCardLinkRow>, String> {
        projects::list_cards_for_content(self.require_pool()?, repo_id, content_type, content_id)
            .await
    }

    pub async fn insert_project_card(
        &self,
        id: &str,
        column_id: &str,
        note: Option<&str>,
        content_type: Option<&str>,
        content_id: Option<&str>,
        creator_id: Option<&str>,
    ) -> Result<ProjectCardRow, String> {
        projects::insert_project_card(
            self.require_pool()?,
            id,
            column_id,
            note,
            content_type,
            content_id,
            creator_id,
        )
        .await
    }

    pub async fn update_project_card(
        &self,
        id: &str,
        note: Option<&str>,
        archived: Option<bool>,
    ) -> Result<Option<ProjectCardRow>, String> {
        projects::update_project_card(self.require_pool()?, id, note, archived).await
    }

    pub async fn convert_project_card(
        &self,
        id: &str,
        content_type: &str,
        content_id: &str,
    ) -> Result<Option<ProjectCardRow>, String> {
        projects::convert_project_card(self.require_pool()?, id, content_type, content_id).await
    }

    pub async fn move_project_card(
        &self,
        id: &str,
        dest_column_id: &str,
        new_position: i64,
    ) -> Result<Option<ProjectCardRow>, String> {
        projects::move_project_card(self.require_pool()?, id, dest_column_id, new_position).await
    }

    pub async fn delete_project_card(&self, id: &str) -> Result<(), String> {
        projects::delete_project_card(self.require_pool()?, id).await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn insert_discussion_category(
        &self,
        id: &str,
        repo_id: &str,
        name: &str,
        slug: &str,
        emoji: &str,
        description: &str,
        is_answerable: bool,
    ) -> Result<DiscussionCategoryRow, String> {
        discussions::insert_category(
            self.require_pool()?,
            id,
            repo_id,
            name,
            slug,
            emoji,
            description,
            is_answerable,
        )
        .await
    }

    pub async fn find_discussion_category_by_id(
        &self,
        id: &str,
    ) -> Result<Option<DiscussionCategoryRow>, String> {
        discussions::find_category_by_id(self.require_pool()?, id).await
    }

    pub async fn find_discussion_category_by_slug(
        &self,
        repo_id: &str,
        slug: &str,
    ) -> Result<Option<DiscussionCategoryRow>, String> {
        discussions::find_category_by_slug(self.require_pool()?, repo_id, slug).await
    }

    pub async fn list_discussion_categories(
        &self,
        repo_id: &str,
    ) -> Result<Vec<DiscussionCategoryRow>, String> {
        discussions::list_categories(self.require_pool()?, repo_id).await
    }

    pub async fn update_discussion_category(
        &self,
        id: &str,
        name: Option<&str>,
        emoji: Option<&str>,
        description: Option<&str>,
        is_answerable: Option<bool>,
    ) -> Result<Option<DiscussionCategoryRow>, String> {
        discussions::update_category(
            self.require_pool()?,
            id,
            name,
            emoji,
            description,
            is_answerable,
        )
        .await
    }

    pub async fn delete_discussion_category(&self, id: &str) -> Result<(), String> {
        discussions::delete_category(self.require_pool()?, id).await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn insert_discussion(
        &self,
        id: &str,
        repo_id: &str,
        number: i64,
        title: &str,
        body: &str,
        category_id: Option<&str>,
        author_id: Option<&str>,
    ) -> Result<DiscussionRow, String> {
        discussions::insert_discussion(
            self.require_pool()?,
            id,
            repo_id,
            number,
            title,
            body,
            category_id,
            author_id,
        )
        .await
    }

    pub async fn find_discussion_by_id(&self, id: &str) -> Result<Option<DiscussionRow>, String> {
        discussions::find_discussion_by_id(self.require_pool()?, id).await
    }

    pub async fn find_discussion_by_number(
        &self,
        repo_id: &str,
        number: i64,
    ) -> Result<Option<DiscussionRow>, String> {
        discussions::find_discussion_by_number(self.require_pool()?, repo_id, number).await
    }

    pub async fn list_discussions(
        &self,
        repo_id: &str,
        category_id: Option<&str>,
        answered: Option<bool>,
    ) -> Result<Vec<DiscussionRow>, String> {
        discussions::list_discussions(self.require_pool()?, repo_id, category_id, answered).await
    }

    pub async fn update_discussion(
        &self,
        id: &str,
        title: Option<&str>,
        body: Option<&str>,
        category_id: Option<Option<&str>>,
    ) -> Result<Option<DiscussionRow>, String> {
        discussions::update_discussion(self.require_pool()?, id, title, body, category_id).await
    }

    pub async fn set_discussion_flags(
        &self,
        id: &str,
        pinned: Option<bool>,
        locked: Option<bool>,
    ) -> Result<Option<DiscussionRow>, String> {
        discussions::set_discussion_flags(self.require_pool()?, id, pinned, locked).await
    }

    pub async fn set_discussion_answer(
        &self,
        id: &str,
        comment_id: Option<&str>,
        actor_id: Option<&str>,
    ) -> Result<Option<DiscussionRow>, String> {
        discussions::set_discussion_answer(self.require_pool()?, id, comment_id, actor_id).await
    }

    pub async fn transfer_discussion(
        &self,
        id: &str,
        target_repo_id: &str,
        target_number: i64,
    ) -> Result<Option<DiscussionRow>, String> {
        discussions::transfer_discussion(self.require_pool()?, id, target_repo_id, target_number)
            .await
    }

    pub async fn delete_discussion(&self, id: &str) -> Result<(), String> {
        discussions::delete_discussion(self.require_pool()?, id).await
    }

    pub async fn insert_discussion_comment(
        &self,
        id: &str,
        discussion_id: &str,
        parent_id: Option<&str>,
        author_id: Option<&str>,
        body: &str,
    ) -> Result<DiscussionCommentRow, String> {
        discussions::insert_comment(
            self.require_pool()?,
            id,
            discussion_id,
            parent_id,
            author_id,
            body,
        )
        .await
    }

    pub async fn find_discussion_comment_by_id(
        &self,
        id: &str,
    ) -> Result<Option<DiscussionCommentRow>, String> {
        discussions::find_comment_by_id(self.require_pool()?, id).await
    }

    pub async fn list_discussion_comments(
        &self,
        discussion_id: &str,
    ) -> Result<Vec<DiscussionCommentRow>, String> {
        discussions::list_comments(self.require_pool()?, discussion_id).await
    }

    pub async fn update_discussion_comment(
        &self,
        id: &str,
        body: &str,
    ) -> Result<Option<DiscussionCommentRow>, String> {
        discussions::update_comment(self.require_pool()?, id, body).await
    }

    pub async fn delete_discussion_comment(&self, id: &str) -> Result<(), String> {
        discussions::delete_comment(self.require_pool()?, id).await
    }

    pub async fn set_discussion_labels(
        &self,
        discussion_id: &str,
        label_ids: &[String],
    ) -> Result<(), String> {
        discussions::set_discussion_labels(self.require_pool()?, discussion_id, label_ids).await
    }

    pub async fn list_discussion_label_ids(
        &self,
        discussion_id: &str,
    ) -> Result<Vec<String>, String> {
        discussions::list_discussion_label_ids(self.require_pool()?, discussion_id).await
    }

    pub async fn find_repo_pages(&self, repo_id: &str) -> Result<Option<RepoPagesRow>, String> {
        pages::find_repo_pages(self.require_pool()?, repo_id).await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn upsert_repo_pages(
        &self,
        repo_id: &str,
        build_type: &str,
        source_branch: &str,
        source_path: &str,
        cname: &str,
        https_enforced: bool,
    ) -> Result<RepoPagesRow, String> {
        pages::upsert_repo_pages(
            self.require_pool()?,
            repo_id,
            build_type,
            source_branch,
            source_path,
            cname,
            https_enforced,
        )
        .await
    }

    pub async fn delete_repo_pages(&self, repo_id: &str) -> Result<(), String> {
        pages::delete_repo_pages(self.require_pool()?, repo_id).await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn insert_pages_build(
        &self,
        id: &str,
        repo_id: &str,
        build_type: &str,
        commit_sha: &str,
        branch: &str,
        path: &str,
        pusher_id: Option<&str>,
        run_id: Option<&str>,
    ) -> Result<PagesBuildRow, String> {
        pages::insert_pages_build(
            self.require_pool()?,
            id,
            repo_id,
            build_type,
            commit_sha,
            branch,
            path,
            pusher_id,
            run_id,
        )
        .await
    }

    pub async fn finish_pages_build(
        &self,
        id: &str,
        status: &str,
        url: &str,
        error_message: &str,
        duration_ms: i64,
    ) -> Result<Option<PagesBuildRow>, String> {
        pages::finish_pages_build(
            self.require_pool()?,
            id,
            status,
            url,
            error_message,
            duration_ms,
        )
        .await
    }

    pub async fn find_pages_build(&self, id: &str) -> Result<Option<PagesBuildRow>, String> {
        pages::find_pages_build(self.require_pool()?, id).await
    }

    pub async fn latest_pages_build(
        &self,
        repo_id: &str,
        status: Option<&str>,
    ) -> Result<Option<PagesBuildRow>, String> {
        pages::latest_pages_build(self.require_pool()?, repo_id, status).await
    }

    pub async fn list_pages_builds(
        &self,
        repo_id: &str,
        status: Option<&str>,
        limit: i64,
    ) -> Result<Vec<PagesBuildRow>, String> {
        pages::list_pages_builds(self.require_pool()?, repo_id, status, limit).await
    }

    pub async fn delete_pages_builds_for_repo(&self, repo_id: &str) -> Result<(), String> {
        pages::delete_pages_builds_for_repo(self.require_pool()?, repo_id).await
    }

    // --- merge queue ---------------------------------------------------

    #[allow(clippy::too_many_arguments)]
    pub async fn insert_merge_queue_entry(
        &self,
        id: &str,
        repo_id: &str,
        pull_id: &str,
        pull_number: i64,
        base_ref: &str,
        enqueued_by: &str,
    ) -> Result<MergeQueueEntryRow, String> {
        merge_queue::insert_merge_queue_entry(
            self.require_pool()?,
            id,
            repo_id,
            pull_id,
            pull_number,
            base_ref,
            enqueued_by,
        )
        .await
    }

    pub async fn find_merge_queue_entry(
        &self,
        id: &str,
    ) -> Result<Option<MergeQueueEntryRow>, String> {
        merge_queue::find_merge_queue_entry(self.require_pool()?, id).await
    }

    pub async fn find_queued_entry_for_pull(
        &self,
        pull_id: &str,
    ) -> Result<Option<MergeQueueEntryRow>, String> {
        merge_queue::find_queued_entry_for_pull(self.require_pool()?, pull_id).await
    }

    pub async fn find_merge_queue_entry_for_pull_number(
        &self,
        repo_id: &str,
        pull_number: i64,
        state: &str,
    ) -> Result<Option<MergeQueueEntryRow>, String> {
        merge_queue::find_merge_queue_entry_for_pull_number(
            self.require_pool()?,
            repo_id,
            pull_number,
            state,
        )
        .await
    }

    pub async fn find_latest_merge_queue_entry_for_pull_number(
        &self,
        repo_id: &str,
        pull_number: i64,
    ) -> Result<Option<MergeQueueEntryRow>, String> {
        merge_queue::find_latest_merge_queue_entry_for_pull_number(
            self.require_pool()?,
            repo_id,
            pull_number,
        )
        .await
    }

    pub async fn list_merge_queue_entries(
        &self,
        repo_id: &str,
        base_ref: &str,
        state: &str,
    ) -> Result<Vec<MergeQueueEntryRow>, String> {
        merge_queue::list_merge_queue_entries(self.require_pool()?, repo_id, base_ref, state).await
    }

    pub async fn list_merge_queue_entries_for_group(
        &self,
        group_id: &str,
    ) -> Result<Vec<MergeQueueEntryRow>, String> {
        merge_queue::list_merge_queue_entries_for_group(self.require_pool()?, group_id).await
    }

    pub async fn dequeue_merge_queue_entry_for_draft_transition(
        &self,
        id: &str,
        pull_id: &str,
        dequeue_reason: &str,
    ) -> Result<Option<MergeQueueEntryRow>, String> {
        merge_queue::dequeue_merge_queue_entry_for_draft_transition(
            self.require_pool()?,
            id,
            pull_id,
            dequeue_reason,
        )
        .await
    }

    pub async fn dequeue_merge_queue_entry_for_group_member(
        &self,
        id: &str,
        pull_id: &str,
        group_id: &str,
        dequeue_reason: &str,
    ) -> Result<Option<MergeQueueEntryRow>, String> {
        merge_queue::dequeue_merge_queue_entry_for_group_member(
            self.require_pool()?,
            id,
            pull_id,
            group_id,
            dequeue_reason,
        )
        .await
    }

    pub async fn set_merge_queue_entry_state(
        &self,
        id: &str,
        state: &str,
        dequeue_reason: &str,
    ) -> Result<Option<MergeQueueEntryRow>, String> {
        merge_queue::set_merge_queue_entry_state(self.require_pool()?, id, state, dequeue_reason)
            .await
    }

    pub async fn set_entry_group_and_chain(
        &self,
        entry_id: &str,
        expected_group_id: Option<&str>,
        group_id: Option<&str>,
        chain_sha: &str,
        tested_head_sha: &str,
    ) -> Result<bool, String> {
        merge_queue::set_entry_group_and_chain(
            self.require_pool()?,
            entry_id,
            expected_group_id,
            group_id,
            chain_sha,
            tested_head_sha,
        )
        .await
    }

    pub async fn insert_merge_group(
        &self,
        id: &str,
        repo_id: &str,
        base_ref: &str,
        base_sha: &str,
        head_ref: &str,
        head_sha: &str,
    ) -> Result<MergeGroupRow, String> {
        merge_queue::insert_merge_group(
            self.require_pool()?,
            id,
            repo_id,
            base_ref,
            base_sha,
            head_ref,
            head_sha,
        )
        .await
    }

    pub async fn set_merge_group_state(
        &self,
        id: &str,
        state: &str,
    ) -> Result<Option<MergeGroupRow>, String> {
        merge_queue::set_merge_group_state(self.require_pool()?, id, state).await
    }

    pub async fn claim_merge_queue_group(
        &self,
        group_id: &str,
        claims: &[QueueMergeClaim],
    ) -> Result<bool, String> {
        merge_queue::claim_merge_queue_group(self.require_pool()?, group_id, claims).await
    }

    pub async fn finalize_merge_queue_group(
        &self,
        group_id: &str,
        finalizations: &[QueueMergeFinalization],
        merged_at: &str,
    ) -> Result<bool, String> {
        merge_queue::finalize_merge_queue_group(
            self.require_pool()?,
            group_id,
            finalizations,
            merged_at,
        )
        .await
    }

    pub async fn destroy_merge_group_if_unclaimed(&self, group_id: &str) -> Result<bool, String> {
        merge_queue::destroy_merge_group_if_unclaimed(self.require_pool()?, group_id).await
    }

    pub async fn find_merge_group(&self, id: &str) -> Result<Option<MergeGroupRow>, String> {
        merge_queue::find_merge_group(self.require_pool()?, id).await
    }

    pub async fn find_checking_merge_group(
        &self,
        repo_id: &str,
        base_ref: &str,
    ) -> Result<Option<MergeGroupRow>, String> {
        merge_queue::find_checking_merge_group(self.require_pool()?, repo_id, base_ref).await
    }

    pub async fn find_checking_merge_group_for_head(
        &self,
        repo_id: &str,
        head_sha: &str,
    ) -> Result<Option<MergeGroupRow>, String> {
        merge_queue::find_checking_merge_group_for_head(self.require_pool()?, repo_id, head_sha)
            .await
    }

    pub async fn list_merge_groups(
        &self,
        repo_id: &str,
        base_ref: &str,
        limit: i64,
    ) -> Result<Vec<MergeGroupRow>, String> {
        merge_queue::list_merge_groups(self.require_pool()?, repo_id, base_ref, limit).await
    }

    pub async fn insert_issue_revision(
        &self,
        id: &str,
        issue_id: &str,
        editor_id: &str,
        title: &str,
        body: &str,
    ) -> Result<IssueRevisionRow, String> {
        issues::insert_issue_revision(self.require_pool()?, id, issue_id, editor_id, title, body)
            .await
    }

    pub async fn list_issue_revisions(
        &self,
        issue_id: &str,
    ) -> Result<Vec<IssueRevisionRow>, String> {
        issues::list_issue_revisions(self.require_pool()?, issue_id).await
    }

    pub async fn update_issue_content(
        &self,
        id: &str,
        title: &str,
        body: &str,
    ) -> Result<IssueRow, String> {
        issues::update_issue_content(self.require_pool()?, id, title, body).await
    }

    pub async fn close_issue(&self, id: &str, closed_by: &str) -> Result<IssueRow, String> {
        issues::close_issue(self.require_pool()?, id, closed_by).await
    }

    pub async fn reopen_issue(&self, id: &str) -> Result<IssueRow, String> {
        issues::reopen_issue(self.require_pool()?, id).await
    }

    pub async fn insert_issue_comment(
        &self,
        id: &str,
        issue_id: &str,
        author_id: &str,
        body: &str,
    ) -> Result<IssueCommentRow, String> {
        issues::insert_issue_comment(self.require_pool()?, id, issue_id, author_id, body).await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn insert_notification(
        &self,
        id: &str,
        recipient_id: &str,
        actor_id: &str,
        reason: &str,
        subject_kind: &str,
        subject_repo_id: &str,
        subject_number: i64,
        subject_title: &str,
        subject_ref: Option<&str>,
    ) -> Result<NotificationRow, String> {
        notifications::insert_notification(
            self.require_pool()?,
            id,
            recipient_id,
            actor_id,
            reason,
            subject_kind,
            subject_repo_id,
            subject_number,
            subject_title,
            subject_ref,
        )
        .await
    }

    pub async fn find_notification_by_id(
        &self,
        id: &str,
    ) -> Result<Option<NotificationRow>, String> {
        notifications::find_notification_by_id(self.require_pool()?, id).await
    }

    /// Access-loss pruning (DEBT-06): drop a recipient's notification rows for
    /// one repository once read access is gone.
    pub async fn delete_notifications_for_repo_recipient(
        &self,
        recipient_id: &str,
        subject_repo_id: &str,
    ) -> Result<i64, String> {
        notifications::delete_notifications_for_repo_recipient(
            self.require_pool()?,
            recipient_id,
            subject_repo_id,
        )
        .await
    }

    /// Distinct repositories a recipient holds notifications for (read-time
    /// access re-check sweep set, DEBT-06).
    pub async fn list_notification_repo_ids_for_recipient(
        &self,
        recipient_id: &str,
    ) -> Result<Vec<String>, String> {
        notifications::list_notification_repo_ids_for_recipient(self.require_pool()?, recipient_id)
            .await
    }

    /// Distinct recipients holding notifications for one repository (affected
    /// set on repo-wide ACL changes, DEBT-06).
    pub async fn list_notification_recipient_ids_for_repo(
        &self,
        subject_repo_id: &str,
    ) -> Result<Vec<String>, String> {
        notifications::list_notification_recipient_ids_for_repo(
            self.require_pool()?,
            subject_repo_id,
        )
        .await
    }

    /// Bulk read-ACL check (DEBT-06): which of `repo_ids` `user_id` can still
    /// read — one `IN (...)` round trip for access-loss pruning.
    pub async fn readable_repo_ids(
        &self,
        user_id: &str,
        repo_ids: &[String],
    ) -> Result<std::collections::HashSet<String>, String> {
        repo_access::readable_repo_ids(self.require_pool()?, user_id, repo_ids).await
    }

    /// Bulk read-ACL check (DEBT-06): which of `user_ids` can still read
    /// `repo_id` — one round trip for repo-wide access sweeps. Caller must
    /// shortcut non-private repos (everyone) and missing/deleted (nobody).
    pub async fn readers_of_repo(
        &self,
        repo_id: &str,
        user_ids: &[String],
    ) -> Result<std::collections::HashSet<String>, String> {
        repo_access::readers_of_repo(self.require_pool()?, repo_id, user_ids).await
    }

    pub async fn list_notifications(
        &self,
        recipient_id: &str,
        unread_only: bool,
        offset: i64,
        limit: i64,
    ) -> Result<(Vec<NotificationRow>, i64), String> {
        notifications::list_notifications(
            self.require_pool()?,
            recipient_id,
            unread_only,
            offset,
            limit,
        )
        .await
    }

    pub async fn notification_unread_count(&self, recipient_id: &str) -> Result<i64, String> {
        notifications::unread_count(self.require_pool()?, recipient_id).await
    }

    pub async fn mark_notifications_read(
        &self,
        recipient_id: &str,
        ids: &[String],
        read_at: &str,
    ) -> Result<i64, String> {
        notifications::mark_read(self.require_pool()?, recipient_id, ids, read_at).await
    }

    pub async fn mark_all_notifications_read(
        &self,
        recipient_id: &str,
        read_at: &str,
    ) -> Result<i64, String> {
        notifications::mark_all_read(self.require_pool()?, recipient_id, read_at).await
    }

    pub async fn find_issue_comment_by_id(
        &self,
        id: &str,
    ) -> Result<Option<IssueCommentRow>, String> {
        issues::find_issue_comment_by_id(self.require_pool()?, id).await
    }

    pub async fn list_issue_comments(
        &self,
        issue_id: &str,
    ) -> Result<Vec<IssueCommentRow>, String> {
        issues::list_issue_comments(self.require_pool()?, issue_id).await
    }

    /// Distinct comment author ids — participant fan-out (no body transfer).
    pub async fn list_issue_comment_author_ids(
        &self,
        issue_id: &str,
    ) -> Result<Vec<String>, String> {
        issues::list_issue_comment_author_ids(self.require_pool()?, issue_id).await
    }

    pub async fn update_issue_comment_body(
        &self,
        id: &str,
        body: &str,
    ) -> Result<IssueCommentRow, String> {
        issues::update_issue_comment_body(self.require_pool()?, id, body).await
    }

    pub async fn delete_issue_comment(&self, id: &str) -> Result<(), String> {
        issues::delete_issue_comment(self.require_pool()?, id).await
    }

    pub async fn insert_comment_revision(
        &self,
        id: &str,
        comment_id: &str,
        editor_id: &str,
        body: &str,
    ) -> Result<CommentRevisionRow, String> {
        issues::insert_comment_revision(self.require_pool()?, id, comment_id, editor_id, body).await
    }

    pub async fn list_comment_revisions(
        &self,
        comment_id: &str,
    ) -> Result<Vec<CommentRevisionRow>, String> {
        issues::list_comment_revisions(self.require_pool()?, comment_id).await
    }

    pub async fn insert_label(
        &self,
        id: &str,
        name: &str,
        color: &str,
        description: &str,
        org_id: Option<&str>,
        repo_id: Option<&str>,
    ) -> Result<LabelRow, String> {
        issue_labels::insert_label(
            self.require_pool()?,
            id,
            name,
            color,
            description,
            org_id,
            repo_id,
        )
        .await
    }

    pub async fn find_label_by_id(&self, id: &str) -> Result<Option<LabelRow>, String> {
        issue_labels::find_label_by_id(self.require_pool()?, id).await
    }

    pub async fn update_label(
        &self,
        id: &str,
        name: &str,
        color: &str,
        description: &str,
    ) -> Result<LabelRow, String> {
        issue_labels::update_label(self.require_pool()?, id, name, color, description).await
    }

    pub async fn delete_label(&self, id: &str) -> Result<(), String> {
        issue_labels::delete_label(self.require_pool()?, id).await
    }

    pub async fn list_labels_for_org(&self, org_id: &str) -> Result<Vec<LabelRow>, String> {
        issue_labels::list_labels_for_org(self.require_pool()?, org_id).await
    }

    pub async fn list_labels_for_repo(&self, repo_id: &str) -> Result<Vec<LabelRow>, String> {
        issue_labels::list_labels_for_repo(self.require_pool()?, repo_id).await
    }

    pub async fn list_hidden_label_ids(&self, repo_id: &str) -> Result<Vec<String>, String> {
        issue_labels::list_hidden_label_ids(self.require_pool()?, repo_id).await
    }

    pub async fn set_repo_label_hidden(
        &self,
        repo_id: &str,
        label_id: &str,
        hidden: bool,
    ) -> Result<(), String> {
        issue_labels::set_repo_label_hidden(self.require_pool()?, repo_id, label_id, hidden).await
    }

    pub async fn list_labels_for_issue(&self, issue_id: &str) -> Result<Vec<LabelRow>, String> {
        issue_labels::list_labels_for_issue(self.require_pool()?, issue_id).await
    }

    /// Batch variant — `(issue_id, label)` pairs in one `IN (...)` round trip.
    pub async fn list_labels_for_issues(
        &self,
        issue_ids: &[String],
    ) -> Result<Vec<(String, LabelRow)>, String> {
        issue_labels::list_labels_for_issues(self.require_pool()?, issue_ids).await
    }

    pub async fn list_issue_assignees(
        &self,
        issue_id: &str,
    ) -> Result<Vec<issue_labels::IssueAssigneeRow>, String> {
        issue_labels::list_issue_assignees(self.require_pool()?, issue_id).await
    }

    /// Batch variant — `(issue_id, assignee)` pairs in one `IN (...)` round trip.
    pub async fn list_assignees_for_issues(
        &self,
        issue_ids: &[String],
    ) -> Result<Vec<(String, issue_labels::IssueAssigneeRow)>, String> {
        issue_labels::list_assignees_for_issues(self.require_pool()?, issue_ids).await
    }

    pub async fn set_issue_labels(
        &self,
        issue_id: &str,
        label_ids: &[String],
    ) -> Result<(), String> {
        issue_labels::set_issue_labels(self.require_pool()?, issue_id, label_ids).await
    }

    pub async fn set_issue_assignees(
        &self,
        issue_id: &str,
        user_ids: &[String],
    ) -> Result<(), String> {
        issue_labels::set_issue_assignees(self.require_pool()?, issue_id, user_ids).await
    }

    pub async fn list_issue_reaction_groups(
        &self,
        issue_id: &str,
        viewer_user_id: Option<&str>,
    ) -> Result<Vec<issues::ReactionGroupRow>, String> {
        issues::list_issue_reaction_groups(self.require_pool()?, issue_id, viewer_user_id).await
    }

    /// Batch variant — `(issue_id, group)` pairs in one `IN (...)` round trip.
    pub async fn list_issue_reaction_groups_for_issues(
        &self,
        issue_ids: &[String],
        viewer_user_id: Option<&str>,
    ) -> Result<Vec<(String, issues::ReactionGroupRow)>, String> {
        issues::list_issue_reaction_groups_for_issues(
            self.require_pool()?,
            issue_ids,
            viewer_user_id,
        )
        .await
    }

    pub async fn list_comment_reaction_groups(
        &self,
        comment_id: &str,
        viewer_user_id: Option<&str>,
    ) -> Result<Vec<issues::ReactionGroupRow>, String> {
        issues::list_comment_reaction_groups(self.require_pool()?, comment_id, viewer_user_id).await
    }

    /// Batch variant — `(comment_id, group)` pairs in one `IN (...)` round trip.
    pub async fn list_comment_reaction_groups_for_comments(
        &self,
        comment_ids: &[String],
        viewer_user_id: Option<&str>,
    ) -> Result<Vec<(String, issues::ReactionGroupRow)>, String> {
        issues::list_comment_reaction_groups_for_comments(
            self.require_pool()?,
            comment_ids,
            viewer_user_id,
        )
        .await
    }

    /// Returns `true` if the reaction is now present (inserted), `false` if removed.
    pub async fn toggle_issue_reaction(
        &self,
        issue_id: &str,
        user_id: &str,
        content: &str,
    ) -> Result<bool, String> {
        issues::toggle_issue_reaction(self.require_pool()?, issue_id, user_id, content).await
    }

    /// Returns `true` if the reaction is now present (inserted), `false` if removed.
    pub async fn toggle_comment_reaction(
        &self,
        comment_id: &str,
        user_id: &str,
        content: &str,
    ) -> Result<bool, String> {
        issues::toggle_comment_reaction(self.require_pool()?, comment_id, user_id, content).await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn insert_issue_link(
        &self,
        id: &str,
        issue_id: &str,
        kind: &str,
        target_repo_id: Option<&str>,
        target_number: Option<i64>,
        target_opaque_id: Option<&str>,
        title: Option<&str>,
        created_by: &str,
    ) -> Result<issues::IssueLinkRow, String> {
        issues::insert_issue_link(
            self.require_pool()?,
            id,
            issue_id,
            kind,
            target_repo_id,
            target_number,
            target_opaque_id,
            title,
            created_by,
        )
        .await
    }

    pub async fn find_issue_link_by_id(
        &self,
        id: &str,
    ) -> Result<Option<issues::IssueLinkRow>, String> {
        issues::find_issue_link_by_id(self.require_pool()?, id).await
    }

    pub async fn list_issue_links(
        &self,
        issue_id: &str,
    ) -> Result<Vec<issues::IssueLinkRow>, String> {
        issues::list_issue_links(self.require_pool()?, issue_id).await
    }

    pub async fn delete_issue_link(&self, issue_id: &str, link_id: &str) -> Result<bool, String> {
        issues::delete_issue_link(self.require_pool()?, issue_id, link_id).await
    }

    // --- users ---

    #[allow(clippy::too_many_arguments)]
    pub async fn create_user(
        &self,
        id: &str,
        email: &str,
        username: &str,
        password_hash: Option<&str>,
        display_name: &str,
        bio: &str,
        avatar_path: Option<&str>,
        role: oxidean_core::Role,
    ) -> Result<UserRow, String> {
        let pool = self.require_pool()?;
        let user = users::insert_user(
            pool,
            id,
            email,
            username,
            password_hash,
            display_name,
            bio,
            avatar_path,
            role,
        )
        .await?;
        // Mirror primary into user_emails (idempotent if backfill already ran).
        if user_emails::find_primary_for_user(pool, id)
            .await?
            .is_none()
        {
            let email_id = format!("{id}-primary-email");
            let _ = user_emails::create(pool, &email_id, id, email, true, None).await;
        }
        Ok(user)
    }

    pub async fn find_user_by_email(&self, email: &str) -> Result<Option<UserRow>, String> {
        users::find_by_email(self.require_pool()?, email).await
    }

    /// Rows in `user_emails` for many addresses — one `IN` round trip
    /// (commit author batch resolution).
    pub async fn find_user_emails_by_addresses(
        &self,
        emails: &[String],
    ) -> Result<Vec<user_emails::UserEmailRow>, String> {
        user_emails::find_many_by_email(self.require_pool()?, emails).await
    }

    /// Legacy `users.email` fallback matches for many addresses — one round trip.
    pub async fn find_users_by_emails(&self, emails: &[String]) -> Result<Vec<UserRow>, String> {
        users::find_many_by_email(self.require_pool()?, emails).await
    }

    /// Users for many usernames — one `IN` round trip (mention resolution).
    pub async fn find_users_by_usernames(
        &self,
        usernames: &[String],
    ) -> Result<Vec<UserRow>, String> {
        users::find_many_by_username(self.require_pool()?, usernames).await
    }

    pub async fn find_user_by_username(&self, username: &str) -> Result<Option<UserRow>, String> {
        users::find_by_username(self.require_pool()?, username).await
    }

    /// Username prefix autocomplete rows (no email) — ORG-01 / T-10-03.
    pub async fn list_users_by_username_prefix(
        &self,
        prefix: &str,
        limit: i64,
    ) -> Result<Vec<users::UserLookupRow>, String> {
        users::list_by_username_prefix(self.require_pool()?, prefix, limit).await
    }

    pub async fn find_user_by_id(&self, id: &str) -> Result<Option<UserRow>, String> {
        users::find_by_id(self.require_pool()?, id).await
    }

    /// Batch variant — one `IN (...)` round trip (list enrichment).
    pub async fn find_users_by_ids(&self, ids: &[String]) -> Result<Vec<UserRow>, String> {
        users::find_many_by_id(self.require_pool()?, ids).await
    }

    pub async fn update_user_profile(
        &self,
        id: &str,
        display_name: &str,
        username: &str,
        bio: &str,
        avatar_path: Option<&str>,
    ) -> Result<UserRow, String> {
        users::update_profile(
            self.require_pool()?,
            id,
            display_name,
            username,
            bio,
            avatar_path,
        )
        .await
    }

    pub async fn set_user_default_branch(
        &self,
        id: &str,
        default_branch: &str,
    ) -> Result<UserRow, String> {
        users::set_default_branch(self.require_pool()?, id, default_branch).await
    }

    /// GitHub-parity "Include private contributions on my profile" toggle.
    pub async fn set_show_private_contributions(
        &self,
        id: &str,
        show: bool,
    ) -> Result<UserRow, String> {
        users::set_show_private_contributions(self.require_pool()?, id, show).await
    }

    pub async fn count_users(&self) -> Result<i64, String> {
        users::count_users(self.require_pool()?).await
    }

    pub async fn count_sys_admins(&self) -> Result<i64, String> {
        users::count_sys_admins(self.require_pool()?).await
    }

    pub async fn list_users_page(
        &self,
        query: Option<&str>,
        limit: i64,
        offset: i64,
    ) -> Result<(Vec<UserRow>, i64), String> {
        users::list_page(self.require_pool()?, query, limit, offset).await
    }

    pub async fn set_user_banned_at(&self, id: &str, at: &str) -> Result<UserRow, String> {
        users::set_banned_at(self.require_pool()?, id, at).await
    }

    pub async fn clear_user_banned_at(&self, id: &str) -> Result<UserRow, String> {
        users::clear_banned_at(self.require_pool()?, id).await
    }

    pub async fn set_user_role(&self, id: &str, role: &str) -> Result<UserRow, String> {
        users::set_role(self.require_pool()?, id, role).await
    }

    pub async fn delete_user(&self, id: &str) -> Result<(), String> {
        users::delete_user(self.require_pool()?, id).await
    }

    pub async fn set_email_verified_at(&self, id: &str, at: &str) -> Result<UserRow, String> {
        let pool = self.require_pool()?;
        let user = users::set_email_verified_at(pool, id, at).await?;
        if let Some(primary) = user_emails::find_primary_for_user(pool, id).await? {
            let _ = user_emails::set_verified_at(pool, &primary.id, Some(at)).await;
        } else {
            let email_id = format!("{id}-primary-email");
            let _ = user_emails::create(pool, &email_id, id, &user.email, true, Some(at)).await;
        }
        Ok(user)
    }

    pub async fn clear_email_verified_at(&self, id: &str) -> Result<UserRow, String> {
        let pool = self.require_pool()?;
        let user = users::clear_email_verified_at(pool, id).await?;
        if let Some(primary) = user_emails::find_primary_for_user(pool, id).await? {
            let _ = user_emails::set_verified_at(pool, &primary.id, None).await;
        }
        Ok(user)
    }

    pub async fn set_password_hash(
        &self,
        id: &str,
        password_hash: &str,
    ) -> Result<UserRow, String> {
        users::set_password_hash(self.require_pool()?, id, password_hash).await
    }

    pub async fn update_user_email(&self, id: &str, email: &str) -> Result<UserRow, String> {
        let pool = self.require_pool()?;
        let email = email.trim().to_ascii_lowercase();
        let user = users::update_user_email(pool, id, &email).await?;
        if let Some(primary) = user_emails::find_primary_for_user(pool, id).await? {
            let _ = user_emails::update_email_address(pool, &primary.id, &email).await;
        } else {
            let email_id = format!("{id}-primary-email");
            let _ = user_emails::create(pool, &email_id, id, &email, true, None).await;
        }
        Ok(user)
    }

    pub async fn set_must_change_credentials(
        &self,
        id: &str,
        must_change: bool,
    ) -> Result<UserRow, String> {
        users::set_must_change_credentials(self.require_pool()?, id, must_change).await
    }

    pub async fn clear_must_change_credentials(&self, id: &str) -> Result<UserRow, String> {
        users::clear_must_change_credentials(self.require_pool()?, id).await
    }

    // --- email tokens ---

    #[allow(clippy::too_many_arguments)]
    pub async fn upsert_email_token(
        &self,
        id: &str,
        user_id: &str,
        purpose: &str,
        token_hash: &str,
        otp_hash: &str,
        expires_at: &str,
        issue_count: i32,
    ) -> Result<email_tokens::EmailTokenRow, String> {
        self.upsert_email_token_for_target(
            id,
            user_id,
            purpose,
            "",
            token_hash,
            otp_hash,
            expires_at,
            issue_count,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn upsert_email_token_for_target(
        &self,
        id: &str,
        user_id: &str,
        purpose: &str,
        target_email: &str,
        token_hash: &str,
        otp_hash: &str,
        expires_at: &str,
        issue_count: i32,
    ) -> Result<email_tokens::EmailTokenRow, String> {
        email_tokens::upsert_by_user_purpose(
            self.require_pool()?,
            id,
            user_id,
            purpose,
            target_email,
            token_hash,
            otp_hash,
            expires_at,
            issue_count,
        )
        .await
    }

    pub async fn find_email_token_by_token_hash(
        &self,
        token_hash: &str,
    ) -> Result<Option<email_tokens::EmailTokenRow>, String> {
        email_tokens::find_by_token_hash(self.require_pool()?, token_hash).await
    }

    pub async fn find_email_token_by_otp_hash(
        &self,
        otp_hash: &str,
    ) -> Result<Option<email_tokens::EmailTokenRow>, String> {
        email_tokens::find_by_otp_hash(self.require_pool()?, otp_hash).await
    }

    pub async fn find_email_token_by_user_purpose(
        &self,
        user_id: &str,
        purpose: &str,
    ) -> Result<Option<email_tokens::EmailTokenRow>, String> {
        self.find_email_token_by_user_purpose_target(user_id, purpose, "")
            .await
    }

    pub async fn find_email_token_by_user_purpose_target(
        &self,
        user_id: &str,
        purpose: &str,
        target_email: &str,
    ) -> Result<Option<email_tokens::EmailTokenRow>, String> {
        email_tokens::find_by_user_purpose(self.require_pool()?, user_id, purpose, target_email)
            .await
    }

    pub async fn increment_email_token_attempts(&self, id: &str) -> Result<i32, String> {
        email_tokens::increment_attempts(self.require_pool()?, id).await
    }

    pub async fn delete_email_token(&self, id: &str) -> Result<(), String> {
        email_tokens::delete(self.require_pool()?, id).await
    }

    /// Test helper: rewrite token `created_at` for rate-limit simulations.
    ///
    /// Updates every token for `(user_id, purpose)` (any `target_email`).
    pub async fn set_email_token_created_at(
        &self,
        user_id: &str,
        purpose: &str,
        created_at: &str,
    ) -> Result<(), String> {
        email_tokens::set_created_at(self.require_pool()?, user_id, purpose, created_at).await
    }

    // --- user emails ---

    pub async fn create_user_email(
        &self,
        id: &str,
        user_id: &str,
        email: &str,
        is_primary: bool,
        verified_at: Option<&str>,
    ) -> Result<UserEmailRow, String> {
        user_emails::create(
            self.require_pool()?,
            id,
            user_id,
            email,
            is_primary,
            verified_at,
        )
        .await
    }

    pub async fn find_user_email_by_id(&self, id: &str) -> Result<Option<UserEmailRow>, String> {
        user_emails::find_by_id(self.require_pool()?, id).await
    }

    pub async fn find_user_email_by_address(
        &self,
        email: &str,
    ) -> Result<Option<UserEmailRow>, String> {
        user_emails::find_by_email(self.require_pool()?, email).await
    }

    pub async fn list_user_emails(&self, user_id: &str) -> Result<Vec<UserEmailRow>, String> {
        user_emails::list_for_user(self.require_pool()?, user_id).await
    }

    pub async fn count_user_emails(&self, user_id: &str) -> Result<i64, String> {
        user_emails::count_for_user(self.require_pool()?, user_id).await
    }

    pub async fn set_user_email_verified_at(
        &self,
        id: &str,
        verified_at: Option<&str>,
    ) -> Result<UserEmailRow, String> {
        user_emails::set_verified_at(self.require_pool()?, id, verified_at).await
    }

    pub async fn set_user_email_primary(&self, id: &str) -> Result<UserEmailRow, String> {
        let pool = self.require_pool()?;
        let primary = user_emails::set_primary(pool, id).await?;
        // Mirror onto users.email / email_verified_at.
        users::update_user_email(pool, &primary.user_id, &primary.email).await?;
        if let Some(at) = primary.verified_at.as_deref() {
            users::set_email_verified_at(pool, &primary.user_id, at).await?;
        } else {
            users::clear_email_verified_at(pool, &primary.user_id).await?;
        }
        Ok(primary)
    }

    pub async fn delete_user_email(&self, id: &str) -> Result<(), String> {
        user_emails::delete(self.require_pool()?, id).await
    }

    pub async fn list_verified_emails_for_user(
        &self,
        user_id: &str,
    ) -> Result<Vec<String>, String> {
        user_emails::list_verified_emails_for_user(self.require_pool()?, user_id).await
    }

    /// `(user_id, email)` verified pairs for many users — one `IN` round trip.
    pub async fn list_verified_emails_for_users(
        &self,
        user_ids: &[String],
    ) -> Result<Vec<(String, String)>, String> {
        user_emails::list_verified_emails_for_users(self.require_pool()?, user_ids).await
    }

    /// `(user_id, email)` primary-verified pairs for many users — one `IN`
    /// round trip; each user yields at most one row (NOT-01).
    pub async fn list_primary_verified_emails_for_users(
        &self,
        user_ids: &[String],
    ) -> Result<Vec<(String, String)>, String> {
        user_emails::list_primary_verified_emails_for_users(self.require_pool()?, user_ids).await
    }

    // --- sessions ---

    #[allow(clippy::too_many_arguments)]
    pub async fn create_session(
        &self,
        id: &str,
        user_id: &str,
        token_hash: &str,
        expires_at: &str,
        remember_me: bool,
        ip_address: Option<&str>,
        user_agent: Option<&str>,
    ) -> Result<(), String> {
        sessions::create(
            self.require_pool()?,
            id,
            user_id,
            token_hash,
            expires_at,
            remember_me,
            ip_address,
            user_agent,
        )
        .await
    }

    pub async fn find_session_by_token_hash(
        &self,
        token_hash: &str,
    ) -> Result<Option<sessions::SessionRow>, String> {
        sessions::find_by_token_hash(self.require_pool()?, token_hash).await
    }

    pub async fn touch_session(
        &self,
        id: &str,
        expires_at: &str,
        last_seen_at: &str,
        ip_address: Option<&str>,
        user_agent: Option<&str>,
    ) -> Result<(), String> {
        sessions::touch(
            self.require_pool()?,
            id,
            expires_at,
            last_seen_at,
            ip_address,
            user_agent,
        )
        .await
    }

    /// All sessions for a user (admin view — `token_hash` must never be exposed).
    pub async fn list_sessions_for_user(
        &self,
        user_id: &str,
    ) -> Result<Vec<sessions::SessionRow>, String> {
        sessions::list_for_user(self.require_pool()?, user_id).await
    }

    pub async fn delete_session(&self, id: &str) -> Result<(), String> {
        sessions::delete(self.require_pool()?, id).await
    }

    pub async fn delete_sessions_for_user(&self, user_id: &str) -> Result<u64, String> {
        sessions::delete_all_for_user(self.require_pool()?, user_id).await
    }

    // --- two-factor credentials (#130) ---

    pub async fn totp_upsert(&self, user_id: &str, secret_enc: &str) -> Result<(), String> {
        two_factor::totp_upsert(self.require_pool()?, user_id, secret_enc).await
    }

    pub async fn totp_find(&self, user_id: &str) -> Result<Option<two_factor::TotpRow>, String> {
        two_factor::totp_find(self.require_pool()?, user_id).await
    }

    pub async fn totp_confirm(&self, user_id: &str) -> Result<(), String> {
        two_factor::totp_confirm(self.require_pool()?, user_id).await
    }

    pub async fn totp_touch_last_used(&self, user_id: &str) -> Result<(), String> {
        two_factor::totp_touch_last_used(self.require_pool()?, user_id).await
    }

    pub async fn totp_delete(&self, user_id: &str) -> Result<(), String> {
        two_factor::totp_delete(self.require_pool()?, user_id).await
    }

    pub async fn recovery_replace(
        &self,
        user_id: &str,
        codes: &[(String, String)],
    ) -> Result<(), String> {
        two_factor::recovery_replace(self.require_pool()?, user_id, codes).await
    }

    pub async fn recovery_consume(&self, user_id: &str, code_hash: &str) -> Result<bool, String> {
        two_factor::recovery_consume(self.require_pool()?, user_id, code_hash).await
    }

    pub async fn recovery_count_remaining(&self, user_id: &str) -> Result<i64, String> {
        two_factor::recovery_count_remaining(self.require_pool()?, user_id).await
    }

    pub async fn recovery_delete_all(&self, user_id: &str) -> Result<(), String> {
        two_factor::recovery_delete_all(self.require_pool()?, user_id).await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn passkey_insert(
        &self,
        id: &str,
        user_id: &str,
        credential_id: &str,
        nickname: &str,
        passkey_json: &str,
        transports: &str,
        sign_count: i64,
    ) -> Result<(), String> {
        two_factor::passkey_insert(
            self.require_pool()?,
            id,
            user_id,
            credential_id,
            nickname,
            passkey_json,
            transports,
            sign_count,
        )
        .await
    }

    pub async fn passkey_list_for_user(
        &self,
        user_id: &str,
    ) -> Result<Vec<two_factor::PasskeyRow>, String> {
        two_factor::passkey_list_for_user(self.require_pool()?, user_id).await
    }

    pub async fn passkey_find_for_user(
        &self,
        user_id: &str,
        id: &str,
    ) -> Result<Option<two_factor::PasskeyRow>, String> {
        two_factor::passkey_find_for_user(self.require_pool()?, user_id, id).await
    }

    pub async fn passkey_update_nickname(
        &self,
        user_id: &str,
        id: &str,
        nickname: &str,
    ) -> Result<bool, String> {
        two_factor::passkey_update_nickname(self.require_pool()?, user_id, id, nickname).await
    }

    pub async fn passkey_after_assertion(
        &self,
        id: &str,
        sign_count: i64,
        passkey_json: &str,
    ) -> Result<(), String> {
        two_factor::passkey_after_assertion(self.require_pool()?, id, sign_count, passkey_json)
            .await
    }

    pub async fn passkey_delete(&self, user_id: &str, id: &str) -> Result<bool, String> {
        two_factor::passkey_delete(self.require_pool()?, user_id, id).await
    }

    pub async fn passkey_delete_all_for_user(&self, user_id: &str) -> Result<(), String> {
        two_factor::passkey_delete_all_for_user(self.require_pool()?, user_id).await
    }

    /// Confirmed TOTP or any passkey exists for the user.
    pub async fn user_has_confirmed_factor(&self, user_id: &str) -> Result<bool, String> {
        two_factor::user_has_confirmed_factor(self.require_pool()?, user_id).await
    }

    /// The user belongs to at least one org with `require_two_factor`.
    pub async fn user_in_org_requiring_two_factor(&self, user_id: &str) -> Result<bool, String> {
        two_factor::user_in_org_requiring_two_factor(self.require_pool()?, user_id).await
    }

    // --- personal access tokens ---

    #[allow(clippy::too_many_arguments)]
    pub async fn create_pat(
        &self,
        id: &str,
        user_id: &str,
        kind: &str,
        name: &str,
        token_prefix: &str,
        token_hash: &str,
        scopes_json: Option<&str>,
        contents_perm: Option<&str>,
        perms_json: Option<&str>,
        repo_access: Option<&str>,
        expires_at: Option<&str>,
        repository_ids: &[String],
    ) -> Result<(), String> {
        pats::create(
            self.require_pool()?,
            id,
            user_id,
            kind,
            name,
            token_prefix,
            token_hash,
            scopes_json,
            contents_perm,
            perms_json,
            repo_access,
            expires_at,
            repository_ids,
        )
        .await
    }

    pub async fn find_pat_by_token_hash(
        &self,
        token_hash: &str,
    ) -> Result<Option<pats::PatRow>, String> {
        pats::find_by_token_hash(self.require_pool()?, token_hash).await
    }

    /// Same as [`Self::find_pat_by_token_hash`] but returns soft-revoked rows too —
    /// the bearer-auth taxonomy needs this to tell revoked apart from unknown.
    pub async fn find_pat_by_token_hash_including_revoked(
        &self,
        token_hash: &str,
    ) -> Result<Option<pats::PatRow>, String> {
        pats::find_by_token_hash_including_revoked(self.require_pool()?, token_hash).await
    }

    pub async fn list_pats_for_user(&self, user_id: &str) -> Result<Vec<pats::PatRow>, String> {
        pats::list_for_user(self.require_pool()?, user_id).await
    }

    pub async fn revoke_pat(&self, id: &str, revoked_at: &str) -> Result<(), String> {
        pats::revoke(self.require_pool()?, id, revoked_at).await
    }

    pub async fn touch_pat_last_used(
        &self,
        id: &str,
        last_used_at: &str,
        last_used_ip: Option<&str>,
    ) -> Result<(), String> {
        pats::touch_last_used(self.require_pool()?, id, last_used_at, last_used_ip).await
    }

    // --- oauth applications / codes / tokens (API-03) ---

    #[allow(clippy::too_many_arguments)]
    pub async fn insert_oauth_app(
        &self,
        id: &str,
        owner_id: &str,
        name: &str,
        client_id: &str,
        client_secret_hash: &str,
        client_secret_prefix: &str,
        redirect_uris_json: &str,
    ) -> Result<(), String> {
        oauth::insert_app(
            self.require_pool()?,
            id,
            owner_id,
            name,
            client_id,
            client_secret_hash,
            client_secret_prefix,
            redirect_uris_json,
        )
        .await
    }

    pub async fn find_oauth_app_by_id(
        &self,
        id: &str,
    ) -> Result<Option<oauth::OAuthAppRow>, String> {
        oauth::find_app_by_id(self.require_pool()?, id).await
    }

    pub async fn find_oauth_app_by_client_id(
        &self,
        client_id: &str,
    ) -> Result<Option<oauth::OAuthAppRow>, String> {
        oauth::find_app_by_client_id(self.require_pool()?, client_id).await
    }

    pub async fn list_oauth_apps_for_owner(
        &self,
        owner_id: &str,
    ) -> Result<Vec<oauth::OAuthAppRow>, String> {
        oauth::list_apps_for_owner(self.require_pool()?, owner_id).await
    }

    pub async fn update_oauth_app(
        &self,
        id: &str,
        name: &str,
        redirect_uris_json: &str,
        updated_at: &str,
    ) -> Result<(), String> {
        oauth::update_app(
            self.require_pool()?,
            id,
            name,
            redirect_uris_json,
            updated_at,
        )
        .await
    }

    pub async fn update_oauth_app_secret(
        &self,
        id: &str,
        client_secret_hash: &str,
        client_secret_prefix: &str,
        updated_at: &str,
    ) -> Result<(), String> {
        oauth::update_app_secret(
            self.require_pool()?,
            id,
            client_secret_hash,
            client_secret_prefix,
            updated_at,
        )
        .await
    }

    pub async fn delete_oauth_app(&self, id: &str) -> Result<(), String> {
        oauth::delete_app(self.require_pool()?, id).await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn insert_oauth_code(
        &self,
        id: &str,
        code_hash: &str,
        application_id: &str,
        user_id: &str,
        redirect_uri: &str,
        scopes: &str,
        expires_at: &str,
    ) -> Result<(), String> {
        oauth::insert_code(
            self.require_pool()?,
            id,
            code_hash,
            application_id,
            user_id,
            redirect_uri,
            scopes,
            expires_at,
        )
        .await
    }

    /// Atomically mark a code used; `None` when unknown or already consumed.
    pub async fn consume_oauth_code(
        &self,
        code_hash: &str,
        used_at: &str,
    ) -> Result<Option<oauth::OAuthCodeRow>, String> {
        oauth::consume_code(self.require_pool()?, code_hash, used_at).await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn insert_oauth_token(
        &self,
        id: &str,
        application_id: &str,
        user_id: &str,
        token_prefix: &str,
        token_hash: &str,
        scopes: &str,
        expires_at: &str,
    ) -> Result<(), String> {
        oauth::insert_token(
            self.require_pool()?,
            id,
            application_id,
            user_id,
            token_prefix,
            token_hash,
            scopes,
            expires_at,
        )
        .await
    }

    /// Same as [`Self::find_oauth_token_by_hash`] including revoked rows — the auth
    /// taxonomy needs it to distinguish revoked from unknown.
    pub async fn find_oauth_token_by_hash_including_revoked(
        &self,
        token_hash: &str,
    ) -> Result<Option<oauth::OAuthTokenRow>, String> {
        oauth::find_token_by_hash_including_revoked(self.require_pool()?, token_hash).await
    }

    /// Lookup by SHA-256 hex — `None` when missing or revoked.
    pub async fn find_oauth_token_by_hash(
        &self,
        token_hash: &str,
    ) -> Result<Option<oauth::OAuthTokenRow>, String> {
        oauth::find_token_by_hash(self.require_pool()?, token_hash).await
    }

    pub async fn list_active_oauth_tokens_for_user(
        &self,
        user_id: &str,
    ) -> Result<Vec<oauth::OAuthTokenRow>, String> {
        oauth::list_active_tokens_for_user(self.require_pool()?, user_id).await
    }

    /// Revoke all of a user's tokens for one application; returns count revoked.
    pub async fn revoke_oauth_tokens_for_user_app(
        &self,
        user_id: &str,
        application_id: &str,
        revoked_at: &str,
    ) -> Result<u64, String> {
        oauth::revoke_tokens_for_user_app(self.require_pool()?, user_id, application_id, revoked_at)
            .await
    }

    pub async fn touch_oauth_token_last_used(
        &self,
        id: &str,
        last_used_at: &str,
        last_used_ip: Option<&str>,
    ) -> Result<(), String> {
        oauth::touch_token_last_used(self.require_pool()?, id, last_used_at, last_used_ip).await
    }

    // --- oauth device authorization grant (RFC 8628) ---

    #[allow(clippy::too_many_arguments)]
    pub async fn insert_oauth_device_code(
        &self,
        id: &str,
        device_code_hash: &str,
        user_code: &str,
        scopes: &str,
        interval_secs: i64,
        expires_at: &str,
    ) -> Result<(), String> {
        oauth::insert_device_code(
            self.require_pool()?,
            id,
            device_code_hash,
            user_code,
            scopes,
            interval_secs,
            expires_at,
        )
        .await
    }

    pub async fn find_oauth_device_code_by_hash(
        &self,
        device_code_hash: &str,
    ) -> Result<Option<oauth::OAuthDeviceCodeRow>, String> {
        oauth::find_device_code_by_hash(self.require_pool()?, device_code_hash).await
    }

    pub async fn find_oauth_device_code_by_user_code(
        &self,
        user_code: &str,
    ) -> Result<Option<oauth::OAuthDeviceCodeRow>, String> {
        oauth::find_device_code_by_user_code(self.require_pool()?, user_code).await
    }

    /// Single-claim approve — false when the code was not pending.
    /// `granted_scopes` replaces the stored scope string when `Some`
    /// (consent-screen narrowing — caller validates ⊆ requested).
    pub async fn approve_oauth_device_code(
        &self,
        id: &str,
        user_id: &str,
        approved_at: &str,
        granted_scopes: Option<&str>,
    ) -> Result<bool, String> {
        oauth::approve_device_code(
            self.require_pool()?,
            id,
            user_id,
            approved_at,
            granted_scopes,
        )
        .await
    }

    /// Single-claim deny — false when the code was not pending.
    pub async fn deny_oauth_device_code(&self, id: &str) -> Result<bool, String> {
        oauth::deny_device_code(self.require_pool()?, id).await
    }

    /// Single-claim consume — false when the code was not approved.
    pub async fn consume_oauth_device_code(&self, id: &str) -> Result<bool, String> {
        oauth::consume_device_code(self.require_pool()?, id).await
    }

    pub async fn record_oauth_device_code_poll(
        &self,
        id: &str,
        polled_at: &str,
        new_interval_secs: i64,
    ) -> Result<(), String> {
        oauth::record_device_code_poll(self.require_pool()?, id, polled_at, new_interval_secs).await
    }

    pub async fn delete_expired_oauth_device_codes(&self, now: &str) -> Result<u64, String> {
        oauth::delete_expired_device_codes(self.require_pool()?, now).await
    }

    // --- packages registry ---

    pub async fn upsert_package_blob(&self, digest: &str, size_bytes: i64) -> Result<(), String> {
        packages::upsert_blob(self.require_pool()?, digest, size_bytes).await
    }

    pub async fn adjust_package_blob_refcount(
        &self,
        digest: &str,
        delta: i64,
    ) -> Result<i64, String> {
        packages::adjust_blob_refcount(self.require_pool()?, digest, delta).await
    }

    pub async fn find_package(
        &self,
        owner_type: &str,
        owner_id: &str,
        name: &str,
        format: &str,
    ) -> Result<Option<packages::PackageRow>, String> {
        packages::find_package(self.require_pool()?, owner_type, owner_id, name, format).await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn insert_package(
        &self,
        id: &str,
        owner_type: &str,
        owner_id: &str,
        name: &str,
        format: &str,
        visibility: &str,
        repository_id: Option<&str>,
        description: &str,
    ) -> Result<(), String> {
        packages::insert_package(
            self.require_pool()?,
            id,
            owner_type,
            owner_id,
            name,
            format,
            visibility,
            repository_id,
            description,
        )
        .await
    }

    pub async fn find_package_version(
        &self,
        package_id: &str,
        version: &str,
    ) -> Result<Option<packages::PackageVersionRow>, String> {
        packages::find_version(self.require_pool()?, package_id, version).await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn insert_package_version(
        &self,
        id: &str,
        package_id: &str,
        version: &str,
        digest: Option<&str>,
        metadata_json: &str,
        published_by: Option<&str>,
    ) -> Result<(), String> {
        packages::insert_version(
            self.require_pool()?,
            id,
            package_id,
            version,
            digest,
            metadata_json,
            published_by,
        )
        .await
    }

    pub async fn add_package_blob_ref(
        &self,
        version_id: &str,
        digest: &str,
        role: &str,
    ) -> Result<(), String> {
        packages::add_blob_ref(self.require_pool()?, version_id, digest, role).await
    }

    pub async fn list_package_version_blob_digests(
        &self,
        version_id: &str,
    ) -> Result<Vec<String>, String> {
        packages::list_version_blob_digests(self.require_pool()?, version_id).await
    }

    pub async fn update_package_version_metadata(
        &self,
        version_id: &str,
        metadata_json: &str,
    ) -> Result<(), String> {
        packages::update_version_metadata(self.require_pool()?, version_id, metadata_json).await
    }

    pub async fn delete_package_version(&self, version_id: &str) -> Result<(), String> {
        packages::delete_version(self.require_pool()?, version_id).await
    }

    pub async fn delete_package(&self, package_id: &str) -> Result<(), String> {
        packages::delete_package(self.require_pool()?, package_id).await
    }

    pub async fn find_package_quota_override(
        &self,
        owner_type: &str,
        owner_id: &str,
    ) -> Result<Option<i64>, String> {
        packages::find_package_quota_override(self.require_pool()?, owner_type, owner_id).await
    }

    pub async fn upsert_package_quota_override(
        &self,
        owner_type: &str,
        owner_id: &str,
        max_bytes: i64,
    ) -> Result<(), String> {
        packages::upsert_package_quota_override(
            self.require_pool()?,
            owner_type,
            owner_id,
            max_bytes,
        )
        .await
    }

    pub async fn sum_package_blob_bytes_for_owner(
        &self,
        owner_type: &str,
        owner_id: &str,
    ) -> Result<i64, String> {
        packages::sum_package_blob_bytes_for_owner(self.require_pool()?, owner_type, owner_id).await
    }

    pub async fn list_package_usage_for_owner(
        &self,
        owner_type: &str,
        owner_id: &str,
    ) -> Result<Vec<packages::PackageUsageBreakdownRow>, String> {
        packages::list_package_usage_for_owner(self.require_pool()?, owner_type, owner_id).await
    }

    pub async fn list_unref_package_blobs(&self, grace_secs: i64) -> Result<Vec<String>, String> {
        packages::list_unref_package_blobs(self.require_pool()?, grace_secs).await
    }

    pub async fn delete_package_blob(&self, digest: &str) -> Result<(), String> {
        packages::delete_package_blob(self.require_pool()?, digest).await
    }

    // --- actions (Phase 19) ---

    /// `owner_type`/`owner_id` mark non-repo ownership — `('org', org_id)`
    /// for org-level runners (GitHub `POST /orgs/{org}/actions/runners/…`
    /// registration); repo-bound runners set `repository_id` instead.
    #[allow(clippy::too_many_arguments)]
    pub async fn insert_action_runner(
        &self,
        id: &str,
        name: &str,
        token_hash: &str,
        labels_json: &str,
        repository_id: Option<&str>,
        owner_type: Option<&str>,
        owner_id: Option<&str>,
        ephemeral: bool,
    ) -> Result<actions::ActionRunnerRow, String> {
        actions::insert_runner(
            self.require_pool()?,
            id,
            name,
            token_hash,
            labels_json,
            repository_id,
            owner_type,
            owner_id,
            ephemeral,
        )
        .await
    }

    pub async fn find_action_runner_by_id(
        &self,
        id: &str,
    ) -> Result<Option<actions::ActionRunnerRow>, String> {
        actions::find_runner_by_id(self.require_pool()?, id).await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn insert_action_run(
        &self,
        id: &str,
        repository_id: &str,
        workflow_path: &str,
        workflow_name: &str,
        event: &str,
        head_sha: &str,
        head_ref: &str,
        title: &str,
        triggered_by: Option<&str>,
        head_repo_id: Option<&str>,
        event_payload_json: Option<&str>,
    ) -> Result<actions::ActionRunRow, String> {
        actions::insert_run(
            self.require_pool()?,
            id,
            repository_id,
            workflow_path,
            workflow_name,
            event,
            head_sha,
            head_ref,
            title,
            triggered_by,
            head_repo_id,
            event_payload_json,
        )
        .await
    }

    pub async fn find_action_run_by_id(
        &self,
        id: &str,
    ) -> Result<Option<actions::ActionRunRow>, String> {
        actions::find_run_by_id(self.require_pool()?, id).await
    }

    /// Record the evaluated workflow-level `concurrency:` group on a run.
    pub async fn set_action_run_concurrency(
        &self,
        run_id: &str,
        group: &str,
    ) -> Result<(), String> {
        actions::set_run_concurrency(self.require_pool()?, run_id, group).await
    }

    /// Insert a job + its claim labels in one transaction (Phase-1 durable
    /// payloads): `JobInsert::basic` for plain jobs, full struct for
    /// scheduled/matrix jobs.
    pub async fn insert_action_job(
        &self,
        job: actions::JobInsert,
    ) -> Result<actions::ActionJobRow, String> {
        actions::insert_job(self.require_pool()?, &job).await
    }

    /// Content-addressed job payload — `INSERT OR IGNORE` semantics (shas
    /// dedupe across runs/reruns).
    pub async fn insert_action_payload(
        &self,
        sha: &str,
        repository_id: &str,
        workflow_path: &str,
        head_sha: &str,
        payload_json: &str,
    ) -> Result<(), String> {
        actions::insert_payload(
            self.require_pool()?,
            sha,
            repository_id,
            workflow_path,
            head_sha,
            payload_json,
        )
        .await
    }

    pub async fn find_action_payload(
        &self,
        sha: &str,
    ) -> Result<Option<actions::ActionPayloadRow>, String> {
        actions::find_payload(self.require_pool()?, sha).await
    }

    pub async fn find_action_job_by_id(
        &self,
        id: &str,
    ) -> Result<Option<actions::ActionJobRow>, String> {
        actions::find_job_by_id(self.require_pool()?, id).await
    }

    pub async fn insert_action_secret(
        &self,
        id: &str,
        repository_id: &str,
        name: &str,
        ciphertext: &str,
    ) -> Result<(), String> {
        actions::insert_secret(self.require_pool()?, id, repository_id, name, ciphertext).await
    }

    pub async fn list_action_secret_names(
        &self,
        repository_id: &str,
    ) -> Result<Vec<actions::ActionSecretMetaRow>, String> {
        actions::list_secret_names(self.require_pool()?, repository_id).await
    }

    pub async fn list_action_secret_ciphertexts(
        &self,
        repository_id: &str,
    ) -> Result<Vec<actions::ActionSecretCipherRow>, String> {
        actions::list_secret_ciphertexts(self.require_pool()?, repository_id).await
    }

    pub async fn delete_action_secret_by_name(
        &self,
        repository_id: &str,
        name: &str,
    ) -> Result<bool, String> {
        actions::delete_secret_by_name(self.require_pool()?, repository_id, name).await
    }

    // ---- configuration variables (`vars` context — plaintext) -------------

    pub async fn upsert_action_variable(
        &self,
        id: &str,
        repository_id: &str,
        name: &str,
        value: &str,
    ) -> Result<(), String> {
        actions::upsert_variable(self.require_pool()?, id, repository_id, name, value).await
    }

    pub async fn find_action_variable(
        &self,
        repository_id: &str,
        name: &str,
    ) -> Result<Option<actions::ActionVariableRow>, String> {
        actions::find_variable_by_name(self.require_pool()?, repository_id, name).await
    }

    pub async fn delete_action_variable(
        &self,
        repository_id: &str,
        name: &str,
    ) -> Result<bool, String> {
        actions::delete_variable(self.require_pool()?, repository_id, name).await
    }

    pub async fn list_action_variables(
        &self,
        repository_id: &str,
    ) -> Result<Vec<actions::ActionVariableRow>, String> {
        actions::list_variables(self.require_pool()?, repository_id).await
    }

    pub async fn list_action_variable_values(
        &self,
        repository_id: &str,
    ) -> Result<Vec<actions::VariableValueRow>, String> {
        actions::list_variable_values(self.require_pool()?, repository_id).await
    }

    pub async fn upsert_action_org_variable(
        &self,
        id: &str,
        owner_id: &str,
        name: &str,
        value: &str,
        visibility: &str,
    ) -> Result<(), String> {
        actions::upsert_org_variable(self.require_pool()?, id, owner_id, name, value, visibility)
            .await
    }

    pub async fn find_action_org_variable(
        &self,
        owner_id: &str,
        name: &str,
    ) -> Result<Option<actions::OrgVariableRow>, String> {
        actions::find_org_variable_by_name(self.require_pool()?, owner_id, name).await
    }

    pub async fn delete_action_org_variable(
        &self,
        owner_id: &str,
        name: &str,
    ) -> Result<bool, String> {
        actions::delete_org_variable(self.require_pool()?, owner_id, name).await
    }

    pub async fn list_action_org_variables(
        &self,
        owner_id: &str,
    ) -> Result<Vec<actions::OrgVariableRow>, String> {
        actions::list_org_variables(self.require_pool()?, owner_id).await
    }

    pub async fn set_action_org_variable_repos(
        &self,
        variable_id: &str,
        repository_ids: &[String],
    ) -> Result<(), String> {
        actions::set_org_variable_repos(self.require_pool()?, variable_id, repository_ids).await
    }

    pub async fn list_action_org_variable_repos(
        &self,
        variable_id: &str,
    ) -> Result<Vec<String>, String> {
        actions::list_org_variable_repos(self.require_pool()?, variable_id).await
    }

    pub async fn list_action_org_variables_for_repo(
        &self,
        repository_id: &str,
    ) -> Result<Vec<actions::VariableValueRow>, String> {
        actions::list_org_variables_for_repo(self.require_pool()?, repository_id).await
    }

    pub async fn upsert_action_environment_variable(
        &self,
        id: &str,
        environment_id: &str,
        name: &str,
        value: &str,
    ) -> Result<(), String> {
        actions::upsert_environment_variable(self.require_pool()?, id, environment_id, name, value)
            .await
    }

    pub async fn list_action_environment_variables(
        &self,
        environment_id: &str,
    ) -> Result<Vec<actions::EnvVariableRow>, String> {
        actions::list_environment_variables(self.require_pool()?, environment_id).await
    }

    pub async fn delete_action_environment_variable(
        &self,
        environment_id: &str,
        name: &str,
    ) -> Result<bool, String> {
        actions::delete_environment_variable(self.require_pool()?, environment_id, name).await
    }

    pub async fn list_action_environment_variable_values(
        &self,
        environment_id: &str,
    ) -> Result<Vec<actions::VariableValueRow>, String> {
        actions::list_environment_variable_values(self.require_pool()?, environment_id).await
    }

    pub async fn list_action_runners(&self) -> Result<Vec<actions::ActionRunnerRow>, String> {
        actions::list_runners(self.require_pool()?).await
    }

    /// Runners scoped to the repo plus instance-wide shared runners.
    pub async fn list_action_runners_for_repo(
        &self,
        repository_id: &str,
        owner_org: Option<&str>,
    ) -> Result<Vec<actions::ActionRunnerRow>, String> {
        actions::list_runners_for_repo(self.require_pool()?, repository_id, owner_org).await
    }

    /// Runners bound to an organization (`owner_type='org'`).
    pub async fn list_action_runners_for_org(
        &self,
        org_id: &str,
    ) -> Result<Vec<actions::ActionRunnerRow>, String> {
        actions::list_runners_for_org(self.require_pool()?, org_id).await
    }

    /// Delete a runner row by id; false when absent.
    pub async fn delete_action_runner(&self, runner_id: &str) -> Result<bool, String> {
        actions::delete_runner(self.require_pool()?, runner_id).await
    }

    /// True while the runner executes a job (`status = in_progress`).
    pub async fn action_runner_busy(&self, runner_id: &str) -> Result<bool, String> {
        actions::runner_busy(self.require_pool()?, runner_id).await
    }

    /// `purpose` separates credential kinds: `register` (runner bootstrap) vs
    /// `remove` (GitHub's `remove-token` — authorizes runner deletion only).
    pub async fn insert_action_runner_token(
        &self,
        id: &str,
        token_hash: &str,
        scope_type: &str,
        scope_id: Option<&str>,
        purpose: &str,
        active: bool,
    ) -> Result<(), String> {
        actions::insert_runner_token(
            self.require_pool()?,
            id,
            token_hash,
            scope_type,
            scope_id,
            purpose,
            active,
        )
        .await
    }

    pub async fn get_repo_actions_enabled(&self, repo_id: &str) -> Result<bool, String> {
        actions::get_actions_enabled(self.require_pool()?, repo_id).await
    }

    pub async fn set_repo_actions_enabled(
        &self,
        repo_id: &str,
        enabled: bool,
    ) -> Result<(), String> {
        actions::set_actions_enabled(self.require_pool()?, repo_id, enabled).await
    }

    /// `pull_request_target` opt-in — trusted-context PR workflows on forks.
    pub async fn get_repo_actions_pull_request_target(
        &self,
        repo_id: &str,
    ) -> Result<bool, String> {
        actions::get_actions_pull_request_target(self.require_pool()?, repo_id).await
    }

    pub async fn set_repo_actions_pull_request_target(
        &self,
        repo_id: &str,
        enabled: bool,
    ) -> Result<(), String> {
        actions::set_actions_pull_request_target(self.require_pool()?, repo_id, enabled).await
    }

    /// Fork-PR approval policy: 'never' | 'first-time' | 'always'.
    pub async fn get_repo_actions_fork_pr_approval(&self, repo_id: &str) -> Result<String, String> {
        actions::get_actions_fork_pr_approval(self.require_pool()?, repo_id).await
    }

    pub async fn set_repo_actions_fork_pr_approval(
        &self,
        repo_id: &str,
        policy: &str,
    ) -> Result<(), String> {
        actions::set_actions_fork_pr_approval(self.require_pool()?, repo_id, policy).await
    }

    /// Hold a run for maintainer approval (run + claimable jobs →
    /// `waiting_approval`).
    pub async fn hold_run_for_approval(&self, run_id: &str) -> Result<(), String> {
        actions::hold_run_for_approval(self.require_pool()?, run_id).await
    }

    /// Release an approval-held run — jobs become `waiting` for the
    /// scheduler's recompute pass to restore.
    pub async fn approve_action_run(&self, run_id: &str) -> Result<(), String> {
        actions::approve_run(self.require_pool()?, run_id).await
    }

    /// Release one approval-held job — per-deployment review approval.
    pub async fn approve_action_job(&self, job_id: &str) -> Result<bool, String> {
        actions::approve_job(self.require_pool()?, job_id).await
    }

    /// Reject one approval-held job — terminal `failure`, hold cleared.
    pub async fn reject_action_job(&self, job_id: &str) -> Result<bool, String> {
        actions::reject_action_job(self.require_pool()?, job_id).await
    }

    /// `first-time` policy probe — actor has a prior non-held run in repo.
    pub async fn actor_has_prior_approved_run(
        &self,
        repo_id: &str,
        actor_id: &str,
    ) -> Result<bool, String> {
        actions::actor_has_prior_approved_run(self.require_pool()?, repo_id, actor_id).await
    }

    /// Cron-sweeper tick claim — one fire per (repo, workflow, cron, minute).
    pub async fn claim_schedule_tick(
        &self,
        repo_id: &str,
        workflow_path: &str,
        cron: &str,
        minute: i64,
    ) -> Result<bool, String> {
        actions::claim_schedule_tick(self.require_pool()?, repo_id, workflow_path, cron, minute)
            .await
    }

    /// Every repo with Actions enabled — the cron sweeper's iteration set.
    pub async fn list_actions_enabled_repo_ids(&self) -> Result<Vec<String>, String> {
        actions::list_actions_enabled_repo_ids(self.require_pool()?).await
    }

    /// `read` (restricted) | `write` (permissive) — the effective permission
    /// floor when a workflow declares no `permissions:` block.
    pub async fn get_repo_actions_default_permissions(
        &self,
        repo_id: &str,
    ) -> Result<String, String> {
        actions::get_actions_default_permissions(self.require_pool()?, repo_id).await
    }

    pub async fn set_repo_actions_default_permissions(
        &self,
        repo_id: &str,
        default_permissions: &str,
    ) -> Result<(), String> {
        actions::set_actions_default_permissions(self.require_pool()?, repo_id, default_permissions)
            .await
    }

    /// Auto-create the environment row on first workflow reference; returns
    /// the stored row either way.
    pub async fn ensure_action_environment(
        &self,
        id: &str,
        repository_id: &str,
        name: &str,
    ) -> Result<ActionEnvironmentRow, String> {
        actions::ensure_environment(self.require_pool()?, id, repository_id, name).await
    }

    pub async fn find_action_environment(
        &self,
        repository_id: &str,
        name: &str,
    ) -> Result<Option<ActionEnvironmentRow>, String> {
        actions::find_environment(self.require_pool()?, repository_id, name).await
    }

    pub async fn list_action_environments(
        &self,
        repository_id: &str,
    ) -> Result<Vec<ActionEnvironmentRow>, String> {
        actions::list_environments(self.require_pool()?, repository_id).await
    }

    pub async fn upsert_action_environment(
        &self,
        id: &str,
        repository_id: &str,
        name: &str,
        protection_json: &str,
    ) -> Result<(), String> {
        actions::upsert_environment(
            self.require_pool()?,
            id,
            repository_id,
            name,
            protection_json,
        )
        .await
    }

    pub async fn delete_action_environment(
        &self,
        repository_id: &str,
        name: &str,
    ) -> Result<bool, String> {
        actions::delete_environment(self.require_pool()?, repository_id, name).await
    }

    pub async fn insert_action_deployment(
        &self,
        d: &deployments::NewDeployment<'_>,
    ) -> Result<ActionDeploymentRow, String> {
        deployments::insert_deployment(self.require_pool()?, d).await
    }

    pub async fn find_action_deployment_by_id(
        &self,
        id: &str,
    ) -> Result<Option<ActionDeploymentRow>, String> {
        deployments::find_deployment_by_id(self.require_pool()?, id).await
    }

    pub async fn find_action_deployment_by_job_id(
        &self,
        job_id: &str,
    ) -> Result<Option<ActionDeploymentRow>, String> {
        deployments::find_deployment_by_job_id(self.require_pool()?, job_id).await
    }

    pub async fn list_action_deployments_for_run(
        &self,
        run_id: &str,
    ) -> Result<Vec<ActionDeploymentRow>, String> {
        deployments::list_deployments_for_run(self.require_pool()?, run_id).await
    }

    /// Repo-scoped deployment listing, newest first; `environment` narrows.
    pub async fn list_action_deployments_for_repo(
        &self,
        repository_id: &str,
        environment: Option<&str>,
        limit: i64,
    ) -> Result<Vec<ActionDeploymentRow>, String> {
        deployments::list_deployments_for_repo(
            self.require_pool()?,
            repository_id,
            environment,
            limit,
        )
        .await
    }

    /// Public Deployments-API listing with all GitHub query filters.
    #[allow(clippy::too_many_arguments)]
    pub async fn list_action_deployments_filtered(
        &self,
        repository_id: &str,
        environment: Option<&str>,
        sha: Option<&str>,
        git_ref: Option<&str>,
        task: Option<&str>,
        limit: i64,
    ) -> Result<Vec<ActionDeploymentRow>, String> {
        deployments::list_deployments_filtered(
            self.require_pool()?,
            repository_id,
            environment,
            sha,
            git_ref,
            task,
            limit,
        )
        .await
    }

    /// Deployments associated with a pull request's head (sha or head-ref
    /// match) — the PR rail "Deployments" section.
    #[allow(clippy::too_many_arguments)]
    pub async fn list_action_deployments_for_pull(
        &self,
        repository_id: &str,
        head_sha: &str,
        head_ref: &str,
        pull_number: i64,
        limit: i64,
    ) -> Result<Vec<ActionDeploymentRow>, String> {
        deployments::list_deployments_for_pull(
            self.require_pool()?,
            repository_id,
            head_sha,
            head_ref,
            pull_number,
            limit,
        )
        .await
    }

    /// Deployments in `repo + environment` whose latest status is not
    /// `inactive` — `auto_inactive` targets.
    pub async fn list_active_deployments_for_environment(
        &self,
        repository_id: &str,
        environment: &str,
        except_deployment_id: &str,
    ) -> Result<Vec<ActionDeploymentRow>, String> {
        deployments::list_active_deployments_for_environment(
            self.require_pool()?,
            repository_id,
            environment,
            except_deployment_id,
        )
        .await
    }

    pub async fn delete_action_deployment(&self, id: &str) -> Result<bool, String> {
        deployments::delete_deployment(self.require_pool()?, id).await
    }

    pub async fn insert_action_deployment_status(
        &self,
        s: &deployments::NewDeploymentStatus<'_>,
    ) -> Result<deployments::ActionDeploymentStatusRow, String> {
        deployments::insert_deployment_status(self.require_pool()?, s).await
    }

    /// Statuses for one deployment, newest first.
    pub async fn list_action_deployment_statuses(
        &self,
        deployment_id: &str,
        limit: i64,
    ) -> Result<Vec<deployments::ActionDeploymentStatusRow>, String> {
        deployments::list_deployment_statuses(self.require_pool()?, deployment_id, limit).await
    }

    // ---- check_suites / check_runs / check_run_annotations ----

    pub async fn insert_check_suite(
        &self,
        s: &checks::NewCheckSuite<'_>,
    ) -> Result<checks::CheckSuiteRow, String> {
        checks::insert_check_suite(self.require_pool()?, s).await
    }

    /// Get or create an Actions run's check suite under its unique run key.
    pub async fn get_or_create_actions_check_suite(
        &self,
        s: &checks::NewCheckSuite<'_>,
    ) -> Result<checks::ActionsCheckSuiteProjection, String> {
        checks::get_or_create_actions_check_suite(self.require_pool()?, s).await
    }

    pub async fn find_check_suite(
        &self,
        id: &str,
    ) -> Result<Option<checks::CheckSuiteRow>, String> {
        checks::find_check_suite(self.require_pool()?, id).await
    }

    /// The shared non-run suite for (repo, sha, app) — GitHub's per-app
    /// suite semantics for API-created check runs.
    pub async fn find_check_suite_for(
        &self,
        repository_id: &str,
        head_sha: &str,
        app: &str,
    ) -> Result<Option<checks::CheckSuiteRow>, String> {
        checks::find_check_suite_for(self.require_pool()?, repository_id, head_sha, app).await
    }

    /// The Actions-run suite bound to `run_id`, if projected yet.
    pub async fn find_check_suite_for_run(
        &self,
        run_id: &str,
    ) -> Result<Option<checks::CheckSuiteRow>, String> {
        checks::find_check_suite_for_run(self.require_pool()?, run_id).await
    }

    /// Suites newest-first, optionally narrowed to a head sha.
    pub async fn list_check_suites(
        &self,
        repository_id: &str,
        head_sha: Option<&str>,
        limit: i64,
    ) -> Result<Vec<checks::CheckSuiteRow>, String> {
        checks::list_check_suites(self.require_pool()?, repository_id, head_sha, limit).await
    }

    pub async fn summarize_check_suites(
        &self,
        repository_id: &str,
        head_sha: &str,
    ) -> Result<(i64, i64, i64), String> {
        checks::summarize_check_suites(self.require_pool()?, repository_id, head_sha).await
    }

    pub async fn update_check_suite_state(
        &self,
        id: &str,
        status: &str,
        conclusion: Option<&str>,
    ) -> Result<(), String> {
        checks::update_check_suite_state(self.require_pool()?, id, status, conclusion).await
    }

    /// Recompute suite status/conclusion from its runs (GitHub rollup).
    pub async fn recompute_check_suite(
        &self,
        suite_id: &str,
    ) -> Result<(String, Option<String>), String> {
        checks::recompute_check_suite(self.require_pool()?, suite_id).await
    }

    pub async fn insert_check_run(
        &self,
        r: &checks::NewCheckRun<'_>,
    ) -> Result<checks::CheckRunRow, String> {
        checks::insert_check_run(self.require_pool()?, r).await
    }

    /// Apply one Actions job's check projection atomically with attempt
    /// ordering and terminal-state protection.
    pub async fn project_action_check_run(
        &self,
        r: &checks::NewCheckRun<'_>,
        attempt: i64,
    ) -> Result<checks::ActionsCheckRunProjection, String> {
        checks::project_action_check_run(self.require_pool()?, r, attempt).await
    }

    pub async fn find_check_run(&self, id: &str) -> Result<Option<checks::CheckRunRow>, String> {
        checks::find_check_run(self.require_pool()?, id).await
    }

    /// The check run projected for an Actions job.
    pub async fn find_check_run_by_job(
        &self,
        job_id: &str,
    ) -> Result<Option<checks::CheckRunRow>, String> {
        checks::find_check_run_by_job(self.require_pool()?, job_id).await
    }

    /// Runs under one suite, oldest first.
    pub async fn list_check_runs_for_suite(
        &self,
        suite_id: &str,
        limit: i64,
    ) -> Result<Vec<checks::CheckRunRow>, String> {
        checks::list_check_runs_for_suite(self.require_pool()?, suite_id, limit).await
    }

    /// Runs on a commit with GitHub's `check_name`/`status`/`conclusion`
    /// filters (each `None` passes).
    pub async fn list_check_runs_for_sha(
        &self,
        repository_id: &str,
        head_sha: &str,
        check_name: Option<&str>,
        status: Option<&str>,
        conclusion: Option<&str>,
        limit: i64,
    ) -> Result<Vec<checks::CheckRunRow>, String> {
        checks::list_check_runs_for_sha(
            self.require_pool()?,
            repository_id,
            head_sha,
            check_name,
            status,
            conclusion,
            limit,
        )
        .await
    }

    pub async fn list_check_run_gate_rows(
        &self,
        repository_id: &str,
        head_sha: &str,
        limit: i64,
    ) -> Result<Vec<checks::CheckRunGateRow>, String> {
        checks::list_check_run_gate_rows(self.require_pool()?, repository_id, head_sha, limit).await
    }

    pub async fn update_check_run(
        &self,
        id: &str,
        patch: &checks::CheckRunPatch<'_>,
    ) -> Result<checks::CheckRunUpdate, String> {
        checks::update_check_run(self.require_pool()?, id, patch).await
    }

    pub async fn insert_check_run_annotation(
        &self,
        a: &checks::NewCheckRunAnnotation<'_>,
    ) -> Result<(), String> {
        checks::insert_check_run_annotation(self.require_pool()?, a).await
    }

    /// Annotations on one check run, insertion order.
    pub async fn list_check_run_annotations(
        &self,
        check_run_id: &str,
    ) -> Result<Vec<checks::CheckRunAnnotationRow>, String> {
        checks::list_check_run_annotations(self.require_pool()?, check_run_id).await
    }

    /// Record one approve/reject decision on an environment-held job.
    pub async fn insert_deployment_review(
        &self,
        r: &actions::ActionDeploymentReviewRow,
    ) -> Result<(), String> {
        actions::insert_deployment_review(self.require_pool()?, r).await
    }

    /// Every review recorded against a run's jobs.
    pub async fn list_deployment_reviews_for_run(
        &self,
        run_id: &str,
    ) -> Result<Vec<actions::ActionDeploymentReviewRow>, String> {
        actions::list_deployment_reviews_for_run(self.require_pool()?, run_id).await
    }

    /// Record one workflow-command annotation (`::error|warning|notice::`)
    /// extracted at log ingest.
    pub async fn insert_action_annotation(
        &self,
        a: &actions::ActionAnnotationRow,
    ) -> Result<(), String> {
        actions::insert_action_annotation(self.require_pool()?, a).await
    }

    /// Annotations for one job, oldest first.
    pub async fn list_action_annotations_for_job(
        &self,
        job_id: &str,
    ) -> Result<Vec<actions::ActionAnnotationRow>, String> {
        actions::list_action_annotations_for_job(self.require_pool()?, job_id).await
    }

    /// Annotations across a run's jobs — the run summary surface.
    pub async fn list_action_annotations_for_run(
        &self,
        run_id: &str,
    ) -> Result<Vec<actions::ActionAnnotationRow>, String> {
        actions::list_action_annotations_for_run(self.require_pool()?, run_id).await
    }

    /// Stamp the environment wait-timer deadline on a needs-gated leg.
    pub async fn set_job_deployment_timer(
        &self,
        job_id: &str,
        not_before: &str,
    ) -> Result<(), String> {
        actions::set_deployment_timer(self.require_pool()?, job_id, not_before).await
    }

    /// Promote `waiting` legs whose wait timer lapsed (scheduler sweep tick).
    pub async fn promote_due_deployment_jobs(&self, now: &str) -> Result<Vec<String>, String> {
        actions::promote_due_deployment_jobs(self.require_pool()?, now).await
    }

    pub async fn insert_action_oidc_key(
        &self,
        kid: &str,
        alg: &str,
        private_der: &str,
        private_enc: Option<&str>,
        public_jwk_json: &str,
    ) -> Result<(), String> {
        actions::insert_oidc_key(
            self.require_pool()?,
            kid,
            alg,
            private_der,
            private_enc,
            public_jwk_json,
        )
        .await
    }

    pub async fn find_active_action_oidc_key(
        &self,
        alg: &str,
    ) -> Result<Option<ActionOidcKeyRow>, String> {
        actions::find_active_oidc_key(self.require_pool()?, alg).await
    }

    /// Public JWK JSON for every key of an algorithm — JWKS keeps rotated keys
    /// of the current alg verifiable.
    pub async fn list_action_oidc_public_jwks(&self, alg: &str) -> Result<Vec<String>, String> {
        actions::list_oidc_public_jwks(self.require_pool()?, alg).await
    }

    // ---- Phase 8: heartbeat, log ordering, org/env secrets -----------------

    /// Bump a live job's `heartbeat_at` — every runner contact is a liveness
    /// proof for the stale-claim sweeper. Best-effort.
    pub async fn touch_action_job_heartbeat(&self, job_id: &str, at: &str) -> Result<(), String> {
        actions::touch_job_heartbeat(self.require_pool()?, job_id, at).await
    }

    /// Log-batch ordering CAS — see [`actions::advance_job_log_index`].
    pub async fn advance_action_job_log_index(
        &self,
        job_id: &str,
        index: i64,
    ) -> Result<actions::LogIndexCas, String> {
        actions::advance_job_log_index(self.require_pool()?, job_id, index).await
    }

    /// Guarded cursor move for the gitea row-index protocol.
    pub async fn set_action_job_log_index_if(
        &self,
        job_id: &str,
        expected: i64,
        next: i64,
    ) -> Result<bool, String> {
        actions::set_job_log_index_if(self.require_pool()?, job_id, expected, next).await
    }

    /// The stored next-expected log batch index for a job.
    pub async fn action_job_log_index(&self, job_id: &str) -> Result<i64, String> {
        actions::job_log_index(self.require_pool()?, job_id).await
    }

    /// All `in_progress` jobs — the sweeper evaluates staleness/deadline in
    /// Rust (dialect timestamp formats stay inside this crate).
    pub async fn list_in_progress_action_jobs(&self) -> Result<Vec<StaleJobRow>, String> {
        actions::list_in_progress_jobs(self.require_pool()?).await
    }

    /// Requeue a stale `in_progress` job (runner_id/log cursor cleared,
    /// attempt bumped). Returns false when the row already left `in_progress`.
    pub async fn requeue_stale_action_job(&self, job_id: &str) -> Result<bool, String> {
        actions::requeue_stale_job(self.require_pool()?, job_id).await
    }

    /// Fail a job whose `timeout_at` deadline lapsed while `in_progress`.
    pub async fn fail_action_job_deadline(&self, job_id: &str, now: &str) -> Result<bool, String> {
        actions::fail_job_deadline(self.require_pool()?, job_id, now).await
    }

    pub async fn upsert_action_org_secret(
        &self,
        id: &str,
        owner_id: &str,
        name: &str,
        ciphertext: &str,
        visibility: &str,
    ) -> Result<(), String> {
        actions::upsert_org_secret(
            self.require_pool()?,
            id,
            owner_id,
            name,
            ciphertext,
            visibility,
        )
        .await
    }

    pub async fn list_action_org_secrets(
        &self,
        owner_id: &str,
    ) -> Result<Vec<OrgSecretRow>, String> {
        actions::list_org_secrets(self.require_pool()?, owner_id).await
    }

    pub async fn find_action_org_secret(
        &self,
        owner_id: &str,
        name: &str,
    ) -> Result<Option<OrgSecretRow>, String> {
        actions::find_org_secret_by_name(self.require_pool()?, owner_id, name).await
    }

    pub async fn delete_action_org_secret(
        &self,
        owner_id: &str,
        name: &str,
    ) -> Result<bool, String> {
        actions::delete_org_secret(self.require_pool()?, owner_id, name).await
    }

    /// Replace the `visibility = 'selected'` repo set for an org secret.
    pub async fn set_action_org_secret_repos(
        &self,
        secret_id: &str,
        repository_ids: &[String],
    ) -> Result<(), String> {
        actions::set_org_secret_repos(self.require_pool()?, secret_id, repository_ids).await
    }

    /// Repo ids in an org secret's `visibility = 'selected'` allow set.
    pub async fn list_action_org_secret_repos(
        &self,
        secret_id: &str,
    ) -> Result<Vec<String>, String> {
        actions::list_org_secret_repos(self.require_pool()?, secret_id).await
    }

    /// Org secrets visible to a repo at claim — owner + visibility resolved
    /// inside the query.
    pub async fn list_action_org_secret_ciphertexts_for_repo(
        &self,
        repository_id: &str,
    ) -> Result<Vec<ActionSecretCipherRow>, String> {
        actions::list_org_secret_ciphertexts_for_repo(self.require_pool()?, repository_id).await
    }

    /// Org-secret metadata visible to this repo (all/private/selected
    /// visibility) — GitHub's repo `organization-secrets` listing.
    pub async fn list_action_org_secret_metas_for_repo(
        &self,
        repository_id: &str,
    ) -> Result<Vec<actions::OrgSecretRow>, String> {
        actions::list_org_secret_metas_for_repo(self.require_pool()?, repository_id).await
    }

    /// Org variables (plaintext value + visibility) visible to this repo —
    /// GitHub's repo `organization-variables` listing.
    pub async fn list_action_org_variable_rows_for_repo(
        &self,
        repository_id: &str,
    ) -> Result<Vec<actions::OrgVariableRow>, String> {
        actions::list_org_variable_rows_for_repo(self.require_pool()?, repository_id).await
    }

    pub async fn upsert_action_environment_secret(
        &self,
        id: &str,
        environment_id: &str,
        name: &str,
        ciphertext: &str,
    ) -> Result<(), String> {
        actions::upsert_environment_secret(
            self.require_pool()?,
            id,
            environment_id,
            name,
            ciphertext,
        )
        .await
    }

    pub async fn list_action_environment_secrets(
        &self,
        environment_id: &str,
    ) -> Result<Vec<EnvSecretMetaRow>, String> {
        actions::list_environment_secrets(self.require_pool()?, environment_id).await
    }

    pub async fn delete_action_environment_secret(
        &self,
        environment_id: &str,
        name: &str,
    ) -> Result<bool, String> {
        actions::delete_environment_secret(self.require_pool()?, environment_id, name).await
    }

    /// Claim-time environment-secret read — ciphertexts only.
    pub async fn list_action_environment_secret_ciphertexts(
        &self,
        environment_id: &str,
    ) -> Result<Vec<ActionSecretCipherRow>, String> {
        actions::list_environment_secret_ciphertexts(self.require_pool()?, environment_id).await
    }

    /// Per-repo unit enable flags (COL-13): issues / pulls / wiki.
    pub async fn get_repo_unit_flags(&self, repo_id: &str) -> Result<RepoUnitFlags, String> {
        repo_units::get_unit_flags(self.require_pool()?, repo_id).await
    }

    pub async fn set_repo_issues_enabled(
        &self,
        repo_id: &str,
        enabled: bool,
    ) -> Result<(), String> {
        repo_units::set_issues_enabled(self.require_pool()?, repo_id, enabled).await
    }

    pub async fn set_repo_pulls_enabled(&self, repo_id: &str, enabled: bool) -> Result<(), String> {
        repo_units::set_pulls_enabled(self.require_pool()?, repo_id, enabled).await
    }

    pub async fn set_repo_wiki_enabled(&self, repo_id: &str, enabled: bool) -> Result<(), String> {
        repo_units::set_wiki_enabled(self.require_pool()?, repo_id, enabled).await
    }

    pub async fn set_repo_projects_enabled(
        &self,
        repo_id: &str,
        enabled: bool,
    ) -> Result<(), String> {
        repo_units::set_projects_enabled(self.require_pool()?, repo_id, enabled).await
    }

    pub async fn set_repo_discussions_enabled(
        &self,
        repo_id: &str,
        enabled: bool,
    ) -> Result<(), String> {
        repo_units::set_discussions_enabled(self.require_pool()?, repo_id, enabled).await
    }

    /// Consume a registration token, returning `(scope_type, scope_id)` so
    /// the caller can bind the runner to the token's scope.
    pub async fn consume_action_runner_registration_token(
        &self,
        token_hash: &str,
    ) -> Result<Option<(String, Option<String>)>, String> {
        actions::consume_registration_token(self.require_pool()?, token_hash).await
    }

    /// Consume a `purpose='remove'` runner token — returns `(scope_type,
    /// scope_id)` so the caller can bound the delete to a repo or org.
    pub async fn consume_action_runner_remove_token(
        &self,
        token_hash: &str,
    ) -> Result<Option<(String, Option<String>)>, String> {
        actions::consume_remove_token(self.require_pool()?, token_hash).await
    }

    pub async fn find_action_runner_by_token_hash(
        &self,
        token_hash: &str,
    ) -> Result<Option<actions::ActionRunnerRow>, String> {
        actions::find_runner_by_token_hash(self.require_pool()?, token_hash).await
    }

    pub async fn claim_queued_action_job_for_labels(
        &self,
        runner_id: &str,
        labels: &[String],
    ) -> Result<Option<actions::ActionJobRow>, String> {
        actions::claim_queued_job_for_labels(self.require_pool()?, runner_id, labels).await
    }

    /// Runner scope isolation — `repo_scope` binds to one repository's queue;
    /// `org_scope` binds to repositories owned by that org; `(None, None)`
    /// keeps the global queue.
    pub async fn claim_queued_action_job_for_labels_scoped(
        &self,
        runner_id: &str,
        labels: &[String],
        repo_scope: Option<&str>,
        org_scope: Option<&str>,
    ) -> Result<Option<actions::ActionJobRow>, String> {
        actions::claim_queued_job_for_labels_scoped(
            self.require_pool()?,
            runner_id,
            labels,
            repo_scope,
            org_scope,
        )
        .await
    }

    pub async fn list_action_runs_for_repo(
        &self,
        repository_id: &str,
        filter: &actions::ActionRunFilter,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<actions::ActionRunRow>, String> {
        actions::list_runs_for_repo(self.require_pool()?, repository_id, filter, limit, offset)
            .await
    }

    pub async fn count_action_runs_for_repo(
        &self,
        repository_id: &str,
        filter: &actions::ActionRunFilter,
    ) -> Result<i64, String> {
        actions::count_runs_for_repo(self.require_pool()?, repository_id, filter).await
    }

    /// `failed_only` requeues just failed/cancelled jobs; `job_id` requeues a
    /// single job; both unset requeues all jobs.
    /// Requeue a run for re-run; returns the ids of the jobs whose state was
    /// reset so the caller can wipe their on-disk logs (rerun replaces the
    /// prior attempt's output rather than appending to it).
    /// `debug` stamps `debug_logging` on the reset jobs — GitHub's "enable
    /// debug logging" checkbox — surfaced at claim as ACTIONS_*_DEBUG vars.
    pub async fn requeue_action_run(
        &self,
        run_id: &str,
        failed_only: bool,
        job_id: Option<&str>,
        debug: bool,
    ) -> Result<Vec<String>, String> {
        actions::requeue_run(self.require_pool()?, run_id, failed_only, job_id, debug).await
    }

    /// `concurrency` pending-supersede — cancels older same-group *queued*
    /// runs (GitHub: newest pending wins, `cancel-in-progress` or not).
    pub async fn cancel_pending_concurrency_runs(
        &self,
        repository_id: &str,
        group: &str,
        new_run_id: &str,
    ) -> Result<Vec<String>, String> {
        actions::cancel_pending_concurrency_runs(
            self.require_pool()?,
            repository_id,
            group,
            new_run_id,
        )
        .await
    }

    /// Job-level variant — cancels older same-group *queued/waiting* jobs in
    /// other runs; returns affected run ids for rollup + status publishing.
    pub async fn cancel_pending_concurrency_jobs(
        &self,
        repository_id: &str,
        group: &str,
        new_run_id: &str,
    ) -> Result<Vec<String>, String> {
        actions::cancel_pending_concurrency_jobs(
            self.require_pool()?,
            repository_id,
            group,
            new_run_id,
        )
        .await
    }

    /// `deleteRun` — cascades jobs/tokens/artifacts on `run_id` and returns
    /// the on-disk paths the caller should remove. `None` when absent.
    pub async fn delete_action_run(
        &self,
        run_id: &str,
    ) -> Result<Option<actions::RunFilesToDelete>, String> {
        actions::delete_run(self.require_pool()?, run_id).await
    }

    /// `setWorkflowEnabled` — upserts the disable flag for `(repo, path)`.
    pub async fn set_action_workflow_disabled(
        &self,
        repository_id: &str,
        path: &str,
        disabled: bool,
    ) -> Result<(), String> {
        actions::set_workflow_disabled(self.require_pool()?, repository_id, path, disabled).await
    }

    /// Disabled workflow paths for a repo — `listWorkflows` marks these.
    pub async fn list_disabled_action_workflows(
        &self,
        repository_id: &str,
    ) -> Result<std::collections::HashSet<String>, String> {
        actions::list_disabled_workflows(self.require_pool()?, repository_id).await
    }

    /// Single-path check for the dispatch/event/`workflow_call` gates.
    pub async fn is_action_workflow_disabled(
        &self,
        repository_id: &str,
        path: &str,
    ) -> Result<bool, String> {
        actions::is_workflow_disabled(self.require_pool()?, repository_id, path).await
    }

    /// `false` when the run had already finished — nothing was clobbered.
    pub async fn cancel_action_run(&self, run_id: &str) -> Result<bool, String> {
        actions::cancel_run(self.require_pool()?, run_id).await
    }

    /// Atomically claim emitting the "run completed" in-app notification once
    /// per finished run (DEBT-06).
    pub async fn claim_run_completion_notice(&self, run_id: &str) -> Result<bool, String> {
        actions::claim_run_completion_notice(self.require_pool()?, run_id).await
    }

    pub async fn list_action_jobs_for_run(
        &self,
        run_id: &str,
    ) -> Result<Vec<actions::ActionJobRow>, String> {
        actions::list_jobs_for_run(self.require_pool()?, run_id).await
    }

    pub async fn update_action_job_status(&self, job_id: &str, status: &str) -> Result<(), String> {
        actions::update_job_status(self.require_pool()?, job_id, status).await
    }

    /// Guarded transition — only lands while the job is nonterminal.
    /// `false` = the job was already terminal (e.g. server-side cancel).
    pub async fn transition_action_job_status(
        &self,
        job_id: &str,
        status: &str,
    ) -> Result<bool, String> {
        actions::transition_job_status(self.require_pool()?, job_id, status).await
    }

    /// Delete a caller leg's callee rows (re-expansion on rerun replaces
    /// them); only rows whose `caller_job_id` matches are touched.
    pub async fn delete_callee_jobs(&self, caller_job_id: &str) -> Result<u64, String> {
        actions::delete_callee_jobs(self.require_pool()?, caller_job_id).await
    }

    /// Persist the evaluated `outputs` map — read by `needs.<id>.outputs.*`.
    pub async fn set_action_job_outputs(
        &self,
        job_id: &str,
        outputs_json: &str,
    ) -> Result<(), String> {
        actions::set_job_outputs(self.require_pool()?, job_id, outputs_json).await
    }

    /// `$GITHUB_STEP_SUMMARY` markdown reported by the runner at terminal.
    pub async fn set_action_job_summary(
        &self,
        job_id: &str,
        summary_md: &str,
    ) -> Result<(), String> {
        actions::set_job_summary(self.require_pool()?, job_id, summary_md).await
    }

    /// Insert-or-replace an artifact record (GitHub v4 `overwrite` semantics).
    pub async fn upsert_action_artifact(
        &self,
        a: &actions::ActionArtifactRow,
    ) -> Result<(), String> {
        actions::upsert_action_artifact(self.require_pool()?, a).await
    }

    pub async fn find_action_artifact(
        &self,
        run_id: &str,
        name: &str,
    ) -> Result<Option<actions::ActionArtifactRow>, String> {
        actions::find_action_artifact(self.require_pool()?, run_id, name).await
    }

    pub async fn list_action_artifacts_for_run(
        &self,
        run_id: &str,
    ) -> Result<Vec<actions::ActionArtifactRow>, String> {
        actions::list_action_artifacts_for_run(self.require_pool()?, run_id).await
    }

    pub async fn find_action_artifact_by_id(
        &self,
        id: &str,
    ) -> Result<Option<actions::ActionArtifactRow>, String> {
        actions::find_action_artifact_by_id(self.require_pool()?, id).await
    }

    /// Delete an artifact record (row only; caller owns the payload file).
    pub async fn delete_action_artifact(&self, id: &str) -> Result<bool, String> {
        actions::delete_action_artifact(self.require_pool()?, id).await
    }

    /// 'pending' → 'committed' once the Twirp blob upload verifies.
    pub async fn commit_action_artifact(
        &self,
        id: &str,
        size_bytes: i64,
        digest_sha256: &str,
    ) -> Result<bool, String> {
        actions::commit_action_artifact(self.require_pool()?, id, size_bytes, digest_sha256).await
    }

    /// Repo-wide committed artifact listing (GitHub REST facade), newest
    /// first.
    pub async fn list_action_artifacts_for_repo(
        &self,
        repo_id: &str,
    ) -> Result<Vec<actions::ActionArtifactRow>, String> {
        actions::list_action_artifacts_for_repo(self.require_pool()?, repo_id).await
    }

    /// 'pending' rows older than `cutoff` — abandoned Twirp reservations.
    pub async fn list_stale_pending_artifacts(
        &self,
        cutoff: &str,
    ) -> Result<Vec<actions::ActionArtifactRow>, String> {
        actions::list_stale_pending_artifacts(self.require_pool()?, cutoff).await
    }

    /// Committed artifacts past `expires_at` — returns payload paths.
    pub async fn reap_expired_action_artifacts(&self, now: &str) -> Result<Vec<String>, String> {
        actions::reap_expired_action_artifacts(self.require_pool()?, now).await
    }

    // --- actions/cache service (0062) ----------------------------------------

    /// Exact committed-entry lookup by (repo, key, version, scope) hash.
    pub async fn find_action_cache(
        &self,
        repo_id: &str,
        lookup_hash: &str,
    ) -> Result<Option<actions_cache::ActionCacheRow>, String> {
        actions_cache::find_action_cache(self.require_pool()?, repo_id, lookup_hash).await
    }

    /// Reserved-row lookup by (repo, key, version, scope) — the v2
    /// FinalizeCacheEntryUpload RPC binds the pending row this way.
    pub async fn find_action_cache_reservation(
        &self,
        repo_id: &str,
        lookup_hash: &str,
    ) -> Result<Option<actions_cache::ActionCacheRow>, String> {
        actions_cache::find_action_cache_reservation(self.require_pool()?, repo_id, lookup_hash)
            .await
    }

    /// By-id probe — any state; caller filters reserved/committed.
    pub async fn find_action_cache_by_id(
        &self,
        id: &str,
    ) -> Result<Option<actions_cache::ActionCacheRow>, String> {
        actions_cache::find_action_cache_by_id(self.require_pool()?, id).await
    }

    /// Prefix fallback for `restore-keys` — committed rows, newest first.
    pub async fn find_action_caches_by_key_prefix(
        &self,
        repo_id: &str,
        prefix: &str,
        scope: &str,
    ) -> Result<Vec<actions_cache::ActionCacheRow>, String> {
        actions_cache::find_action_caches_by_key_prefix(
            self.require_pool()?,
            repo_id,
            prefix,
            scope,
        )
        .await
    }

    /// Reserve an entry (`POST /caches`). Unique-conflict surfaces as Err.
    pub async fn insert_action_cache(
        &self,
        c: &actions_cache::ActionCacheRow,
    ) -> Result<(), String> {
        actions_cache::insert_action_cache(self.require_pool()?, c).await
    }

    /// Finalize a reservation (`POST /caches/{id}`); false = already committed.
    pub async fn commit_action_cache(&self, id: &str, size_bytes: i64) -> Result<bool, String> {
        actions_cache::commit_action_cache(self.require_pool()?, id, size_bytes).await
    }

    /// Bump `last_accessed_at` on download (LRU basis).
    pub async fn touch_action_cache(&self, id: &str) -> Result<(), String> {
        actions_cache::touch_action_cache(self.require_pool()?, id).await
    }

    /// Delete a cache row (caller owns the payload file).
    pub async fn delete_action_cache(&self, id: &str) -> Result<bool, String> {
        actions_cache::delete_action_cache(self.require_pool()?, id).await
    }

    /// Committed rows for a repo, LRU-first (eviction scans head → tail).
    pub async fn list_action_caches_for_repo(
        &self,
        repo_id: &str,
    ) -> Result<Vec<actions_cache::ActionCacheRow>, String> {
        actions_cache::list_action_caches_for_repo(self.require_pool()?, repo_id).await
    }

    /// Reap `reserved` rows older than `cutoff` (abandoned uploads) — returns
    /// their storage paths for payload cleanup.
    pub async fn reap_stale_action_cache_reservations(
        &self,
        cutoff: &str,
    ) -> Result<Vec<String>, String> {
        actions_cache::reap_stale_action_cache_reservations(self.require_pool()?, cutoff).await
    }

    /// Mint a per-job cache-service token (hash persisted; plaintext stays
    /// with the claiming runner).
    pub async fn insert_action_cache_token(
        &self,
        token_hash: &str,
        job_id: &str,
        repository_id: &str,
        expires_at: &str,
    ) -> Result<(), String> {
        actions_cache::insert_action_cache_token(
            self.require_pool()?,
            token_hash,
            job_id,
            repository_id,
            expires_at,
        )
        .await
    }

    /// Resolve a presented bearer token → job + repo scope (unexpired only).
    pub async fn find_action_cache_token(
        &self,
        token_hash: &str,
        now: &str,
    ) -> Result<Option<actions_cache::ActionCacheTokenRow>, String> {
        actions_cache::find_action_cache_token(self.require_pool()?, token_hash, now).await
    }

    /// Drop expired token rows (sweep).
    pub async fn reap_action_cache_tokens(&self, now: &str) -> Result<u64, String> {
        actions_cache::reap_action_cache_tokens(self.require_pool()?, now).await
    }

    /// `concurrency.cancel-in-progress` — cancel every nonterminal run in
    /// the same repo+group, returning the superseded run ids.
    pub async fn cancel_superseded_concurrency_runs(
        &self,
        repository_id: &str,
        group: &str,
        new_run_id: &str,
    ) -> Result<Vec<String>, String> {
        actions::cancel_superseded_concurrency_runs(
            self.require_pool()?,
            repository_id,
            group,
            new_run_id,
        )
        .await
    }

    /// Job-level `concurrency.cancel-in-progress` — cancel nonterminal
    /// same-group jobs in *other* unfinished runs; returns affected run ids.
    pub async fn cancel_superseded_concurrency_jobs(
        &self,
        repository_id: &str,
        group: &str,
        new_run_id: &str,
    ) -> Result<Vec<String>, String> {
        actions::cancel_superseded_concurrency_jobs(
            self.require_pool()?,
            repository_id,
            group,
            new_run_id,
        )
        .await
    }

    /// Restore/clear `action_jobs.timeout_at` after a requeue reset —
    /// `timeout_at` is RFC3339 text (Postgres casts it).
    pub async fn set_action_job_timeout_at(
        &self,
        job_id: &str,
        timeout_at: Option<&str>,
    ) -> Result<(), String> {
        actions::set_job_timeout_at(self.require_pool()?, job_id, timeout_at).await
    }

    /// Per-job bearer token (`OXIDEAN_TOKEN`) — upserts on `job_id` so a
    /// requeued job re-mints cleanly. `expires_at` is RFC3339 text.
    /// `perms_json` carries the serialized effective permission map (Phase 7).
    #[allow(clippy::too_many_arguments)]
    pub async fn insert_action_job_token(
        &self,
        id: &str,
        job_id: &str,
        run_id: &str,
        repository_id: &str,
        user_id: &str,
        permission: &str,
        perms_json: Option<&str>,
        token_hash: &str,
        expires_at: &str,
    ) -> Result<(), String> {
        actions::insert_action_job_token(
            self.require_pool()?,
            id,
            job_id,
            run_id,
            repository_id,
            user_id,
            permission,
            perms_json,
            token_hash,
            expires_at,
        )
        .await
    }

    /// Hash lookup returns revoked/expired rows too — the bearer edge
    /// distinguishes revoked tokens from nonexistent ones.
    pub async fn find_action_job_token_by_hash(
        &self,
        token_hash: &str,
    ) -> Result<Option<ActionJobTokenRow>, String> {
        actions::find_action_job_token_by_hash(self.require_pool()?, token_hash).await
    }

    pub async fn find_action_job_token_by_id(
        &self,
        id: &str,
    ) -> Result<Option<ActionJobTokenRow>, String> {
        actions::find_action_job_token_by_id(self.require_pool()?, id).await
    }

    /// Bind the per-job OIDC request-token hash (`ACTIONS_ID_TOKEN_REQUEST_TOKEN`).
    pub async fn set_job_token_oidc_hash(&self, job_id: &str, hash: &str) -> Result<(), String> {
        actions::set_job_token_oidc_hash(self.require_pool()?, job_id, hash).await
    }

    /// Resolve an `ACTIONS_ID_TOKEN_REQUEST_TOKEN` to its bound job token row.
    pub async fn find_job_token_by_oidc_hash(
        &self,
        hash: &str,
    ) -> Result<Option<ActionJobTokenRow>, String> {
        actions::find_job_token_by_oidc_hash(self.require_pool()?, hash).await
    }

    pub async fn revoke_action_job_token_for_job(&self, job_id: &str) -> Result<(), String> {
        actions::revoke_action_job_token_for_job(self.require_pool()?, job_id).await
    }

    pub async fn revoke_action_job_tokens_for_run(&self, run_id: &str) -> Result<(), String> {
        actions::revoke_action_job_tokens_for_run(self.require_pool()?, run_id).await
    }

    pub async fn recompute_action_run_status(&self, run_id: &str) -> Result<(), String> {
        actions::recompute_run_status(self.require_pool()?, run_id).await
    }

    pub async fn touch_action_runner_online(&self, runner_id: &str) -> Result<(), String> {
        actions::touch_runner_online(self.require_pool()?, runner_id).await
    }

    pub async fn update_action_runner_labels(
        &self,
        runner_id: &str,
        labels_json: &str,
    ) -> Result<(), String> {
        actions::update_runner_labels(self.require_pool()?, runner_id, labels_json).await
    }

    pub async fn wipe_actions_domain(&self) -> Result<(), String> {
        actions::wipe_actions_domain(self.require_pool()?).await
    }

    pub async fn find_package_by_id(
        &self,
        id: &str,
    ) -> Result<Option<packages::PackageRow>, String> {
        packages::find_package_by_id(self.require_pool()?, id).await
    }

    pub async fn list_packages_by_repository(
        &self,
        repository_id: &str,
    ) -> Result<Vec<packages::PackageRow>, String> {
        packages::list_packages_by_repository(self.require_pool()?, repository_id).await
    }

    pub async fn list_packages_by_owner(
        &self,
        owner_type: &str,
        owner_id: &str,
    ) -> Result<Vec<packages::PackageRow>, String> {
        packages::list_packages_by_owner(self.require_pool()?, owner_type, owner_id).await
    }

    pub async fn update_package_description(
        &self,
        id: &str,
        description: &str,
    ) -> Result<(), String> {
        packages::update_package_description(self.require_pool()?, id, description).await
    }

    pub async fn list_package_versions(
        &self,
        package_id: &str,
    ) -> Result<Vec<packages::PackageVersionRow>, String> {
        packages::list_versions_for_package(self.require_pool()?, package_id).await
    }

    // --- ssh public keys ---

    #[allow(clippy::too_many_arguments)]
    pub async fn create_ssh_key(
        &self,
        id: &str,
        user_id: &str,
        title: &str,
        public_key: &str,
        fingerprint: &str,
        key_type: &str,
        can_authenticate: bool,
        can_sign: bool,
    ) -> Result<(), String> {
        ssh_keys::create(
            self.require_pool()?,
            id,
            user_id,
            title,
            public_key,
            fingerprint,
            key_type,
            can_authenticate,
            can_sign,
        )
        .await
    }

    pub async fn find_ssh_key_by_fingerprint(
        &self,
        fingerprint: &str,
    ) -> Result<Option<ssh_keys::SshKeyRow>, String> {
        ssh_keys::find_by_fingerprint(self.require_pool()?, fingerprint).await
    }

    pub async fn list_ssh_keys_for_user(
        &self,
        user_id: &str,
    ) -> Result<Vec<ssh_keys::SshKeyRow>, String> {
        ssh_keys::list_for_user(self.require_pool()?, user_id).await
    }

    /// Keys for many users — one `IN` round trip (commit keyring batching).
    pub async fn list_ssh_keys_for_users(
        &self,
        user_ids: &[String],
    ) -> Result<Vec<ssh_keys::SshKeyRow>, String> {
        ssh_keys::list_for_users(self.require_pool()?, user_ids).await
    }

    pub async fn revoke_ssh_key(&self, id: &str) -> Result<(), String> {
        ssh_keys::revoke(self.require_pool()?, id).await
    }

    pub async fn touch_ssh_key_last_used(
        &self,
        id: &str,
        last_used_at: &str,
        last_used_ip: Option<&str>,
    ) -> Result<(), String> {
        ssh_keys::touch_last_used(self.require_pool()?, id, last_used_at, last_used_ip).await
    }

    // --- deploy keys (GIT-23) ---

    #[allow(clippy::too_many_arguments)]
    pub async fn create_deploy_key(
        &self,
        id: &str,
        repo_id: &str,
        title: &str,
        public_key: &str,
        fingerprint: &str,
        key_type: &str,
        can_write: bool,
        created_by: &str,
    ) -> Result<(), String> {
        deploy_keys::create(
            self.require_pool()?,
            id,
            repo_id,
            title,
            public_key,
            fingerprint,
            key_type,
            can_write,
            created_by,
        )
        .await
    }

    /// Any deploy key row with this fingerprint (SSH auth-time lookup; the
    /// repo binding is re-checked per pack exec via `find_deploy_key_for_repo`).
    pub async fn find_deploy_key_by_fingerprint(
        &self,
        fingerprint: &str,
    ) -> Result<Option<deploy_keys::DeployKeyRow>, String> {
        deploy_keys::find_by_fingerprint(self.require_pool()?, fingerprint).await
    }

    /// The deploy key attached to `repo_id` carrying this fingerprint.
    pub async fn find_deploy_key_for_repo(
        &self,
        repo_id: &str,
        fingerprint: &str,
    ) -> Result<Option<deploy_keys::DeployKeyRow>, String> {
        deploy_keys::find_for_repo(self.require_pool()?, repo_id, fingerprint).await
    }

    pub async fn list_deploy_keys_for_repo(
        &self,
        repo_id: &str,
    ) -> Result<Vec<deploy_keys::DeployKeyRow>, String> {
        deploy_keys::list_for_repo(self.require_pool()?, repo_id).await
    }

    /// Hard-delete a deploy key scoped to its repo; returns true when removed.
    pub async fn revoke_deploy_key(&self, repo_id: &str, id: &str) -> Result<bool, String> {
        deploy_keys::revoke(self.require_pool()?, repo_id, id).await
    }

    pub async fn touch_deploy_key_last_used(
        &self,
        id: &str,
        last_used_at: &str,
        last_used_ip: Option<&str>,
    ) -> Result<(), String> {
        deploy_keys::touch_last_used(self.require_pool()?, id, last_used_at, last_used_ip).await
    }

    // --- gpg public keys ---

    #[allow(clippy::too_many_arguments)]
    pub async fn create_gpg_key(
        &self,
        id: &str,
        user_id: &str,
        title: &str,
        armored_public_key: &str,
        fingerprint: &str,
        key_id: &str,
        uid_emails_json: &str,
    ) -> Result<(), String> {
        gpg_keys::create(
            self.require_pool()?,
            id,
            user_id,
            title,
            armored_public_key,
            fingerprint,
            key_id,
            uid_emails_json,
        )
        .await
    }

    pub async fn find_gpg_key_by_fingerprint(
        &self,
        fingerprint: &str,
    ) -> Result<Option<gpg_keys::GpgKeyRow>, String> {
        gpg_keys::find_by_fingerprint(self.require_pool()?, fingerprint).await
    }

    pub async fn list_gpg_keys_for_user(
        &self,
        user_id: &str,
    ) -> Result<Vec<gpg_keys::GpgKeyRow>, String> {
        gpg_keys::list_for_user(self.require_pool()?, user_id).await
    }

    /// Keys for many users — one `IN` round trip (commit keyring batching).
    pub async fn list_gpg_keys_for_users(
        &self,
        user_ids: &[String],
    ) -> Result<Vec<gpg_keys::GpgKeyRow>, String> {
        gpg_keys::list_for_users(self.require_pool()?, user_ids).await
    }

    pub async fn revoke_gpg_key(&self, id: &str) -> Result<(), String> {
        gpg_keys::revoke(self.require_pool()?, id).await
    }

    // --- auth identities ---

    pub async fn upsert_auth_identity(
        &self,
        id: &str,
        user_id: &str,
        provider: &str,
        provider_subject: &str,
        provider_email: Option<&str>,
    ) -> Result<auth_identities::AuthIdentityRow, String> {
        auth_identities::upsert(
            self.require_pool()?,
            id,
            user_id,
            provider,
            provider_subject,
            provider_email,
        )
        .await
    }

    pub async fn find_auth_identity(
        &self,
        provider: &str,
        provider_subject: &str,
    ) -> Result<Option<auth_identities::AuthIdentityRow>, String> {
        auth_identities::find(self.require_pool()?, provider, provider_subject).await
    }

    // --- auth settings ---

    pub async fn get_auth_settings(&self) -> Result<auth_settings::AuthSettingsRow, String> {
        auth_settings::get(self.require_pool()?).await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn update_auth_settings(
        &self,
        provider_mode: &str,
        email_provider: &str,
        from_address: Option<&str>,
        oidc_issuer: Option<&str>,
        oidc_client_id: Option<&str>,
        workos_client_id: Option<&str>,
        allow_signup: bool,
        default_visibility: &str,
        require_two_factor_local: bool,
        require_two_factor_external: bool,
    ) -> Result<auth_settings::AuthSettingsRow, String> {
        auth_settings::update(
            self.require_pool()?,
            provider_mode,
            email_provider,
            from_address,
            oidc_issuer,
            oidc_client_id,
            workos_client_id,
            allow_signup,
            default_visibility,
            require_two_factor_local,
            require_two_factor_external,
        )
        .await
    }

    // --- Releases / redirects (Phase 15) ---

    #[allow(clippy::too_many_arguments)]
    pub async fn insert_release(
        &self,
        id: &str,
        repo_id: &str,
        tag_name: &str,
        title: &str,
        body: &str,
        draft: bool,
        prerelease: bool,
        author_id: &str,
    ) -> Result<ReleaseRow, String> {
        releases::insert_release(
            self.require_pool()?,
            id,
            repo_id,
            tag_name,
            title,
            body,
            draft,
            prerelease,
            author_id,
        )
        .await
    }
    pub async fn find_release_by_id(&self, id: &str) -> Result<Option<ReleaseRow>, String> {
        releases::find_release_by_id(self.require_pool()?, id).await
    }
    pub async fn find_release_by_repo_tag(
        &self,
        repo_id: &str,
        tag_name: &str,
    ) -> Result<Option<ReleaseRow>, String> {
        releases::find_release_by_repo_tag(self.require_pool()?, repo_id, tag_name).await
    }
    pub async fn list_releases_for_repo(
        &self,
        repo_id: &str,
        include_drafts: bool,
    ) -> Result<Vec<ReleaseRow>, String> {
        releases::list_releases_for_repo(self.require_pool()?, repo_id, include_drafts).await
    }
    pub async fn update_release(
        &self,
        id: &str,
        title: &str,
        body: &str,
        draft: bool,
        prerelease: bool,
    ) -> Result<ReleaseRow, String> {
        releases::update_release(self.require_pool()?, id, title, body, draft, prerelease).await
    }
    pub async fn delete_release(&self, id: &str) -> Result<(), String> {
        releases::delete_release(self.require_pool()?, id).await
    }
    pub async fn list_assets_for_release(
        &self,
        release_id: &str,
    ) -> Result<Vec<ReleaseAssetRow>, String> {
        releases::list_assets_for_release(self.require_pool()?, release_id).await
    }
    pub async fn find_release_asset_by_id(
        &self,
        id: &str,
    ) -> Result<Option<ReleaseAssetRow>, String> {
        releases::find_asset_by_id(self.require_pool()?, id).await
    }
    pub async fn find_release_asset_by_filename(
        &self,
        release_id: &str,
        filename: &str,
    ) -> Result<Option<ReleaseAssetRow>, String> {
        releases::find_asset_by_release_filename(self.require_pool()?, release_id, filename).await
    }
    pub async fn insert_release_asset(
        &self,
        id: &str,
        release_id: &str,
        filename: &str,
        content_type: &str,
        byte_size: i64,
        uploader_id: &str,
    ) -> Result<ReleaseAssetRow, String> {
        releases::insert_asset(
            self.require_pool()?,
            id,
            release_id,
            filename,
            content_type,
            byte_size,
            uploader_id,
        )
        .await
    }
    pub async fn update_release_asset_bytes(
        &self,
        id: &str,
        content_type: &str,
        byte_size: i64,
    ) -> Result<ReleaseAssetRow, String> {
        releases::update_asset_bytes(self.require_pool()?, id, content_type, byte_size).await
    }
    pub async fn delete_release_asset(&self, id: &str) -> Result<(), String> {
        releases::delete_asset(self.require_pool()?, id).await
    }
    pub async fn insert_repository_redirect(
        &self,
        id: &str,
        old_owner_slug: &str,
        old_name: &str,
        repo_id: &str,
        expires_at: &str,
    ) -> Result<RedirectRow, String> {
        redirects::insert_redirect(
            self.require_pool()?,
            id,
            old_owner_slug,
            old_name,
            repo_id,
            expires_at,
        )
        .await
    }
    pub async fn find_repository_redirect(
        &self,
        old_owner_slug: &str,
        old_name: &str,
    ) -> Result<Option<RedirectRow>, String> {
        redirects::find_redirect(self.require_pool()?, old_owner_slug, old_name).await
    }
    pub async fn delete_repository_redirect(
        &self,
        old_owner_slug: &str,
        old_name: &str,
    ) -> Result<(), String> {
        redirects::delete_redirect(self.require_pool()?, old_owner_slug, old_name).await
    }
    pub async fn purge_expired_repository_redirects(
        &self,
        now_rfc3339: &str,
    ) -> Result<u64, String> {
        redirects::purge_expired_redirects(self.require_pool()?, now_rfc3339).await
    }

    // --- git LFS (D-LFS-02 / D-LFS-10) ---

    pub async fn get_repo_lfs_enabled(&self, repo_id: &str) -> Result<bool, String> {
        lfs::get_lfs_enabled(self.require_pool()?, repo_id).await
    }

    pub async fn set_repo_lfs_enabled(&self, repo_id: &str, enabled: bool) -> Result<(), String> {
        lfs::set_lfs_enabled(self.require_pool()?, repo_id, enabled).await
    }

    pub async fn find_lfs_object(&self, oid: &str) -> Result<Option<LfsObjectRow>, String> {
        lfs::find_lfs_object(self.require_pool()?, oid).await
    }

    pub async fn upsert_lfs_object(&self, oid: &str, size: i64) -> Result<(), String> {
        lfs::upsert_lfs_object(self.require_pool()?, oid, size).await
    }

    pub async fn link_lfs_object(&self, repository_id: &str, oid: &str) -> Result<(), String> {
        lfs::link_lfs_object(self.require_pool()?, repository_id, oid).await
    }

    pub async fn link_lfs_object_as(
        &self,
        repository_id: &str,
        oid: &str,
        uploaded_by: Option<&str>,
    ) -> Result<(), String> {
        lfs::link_lfs_object_as(self.require_pool()?, repository_id, oid, uploaded_by).await
    }

    pub async fn has_lfs_link(&self, repository_id: &str, oid: &str) -> Result<bool, String> {
        lfs::has_lfs_link(self.require_pool()?, repository_id, oid).await
    }

    pub async fn get_lfs_settings(&self) -> Result<lfs::LfsSettingsRow, String> {
        lfs::get_lfs_settings(self.require_pool()?).await
    }

    pub async fn update_lfs_settings(
        &self,
        max_object_bytes: Option<i64>,
        quota_repo_bytes: Option<i64>,
        quota_user_bytes: Option<i64>,
    ) -> Result<lfs::LfsSettingsRow, String> {
        lfs::update_lfs_settings(
            self.require_pool()?,
            max_object_bytes,
            quota_repo_bytes,
            quota_user_bytes,
        )
        .await
    }

    pub async fn lfs_repo_logical_bytes(&self, repository_id: &str) -> Result<i64, String> {
        lfs::repo_logical_bytes(self.require_pool()?, repository_id).await
    }

    pub async fn lfs_owner_logical_bytes(&self, owner_id: &str) -> Result<i64, String> {
        lfs::owner_logical_bytes(self.require_pool()?, owner_id).await
    }

    pub async fn lfs_physical_bytes(&self) -> Result<i64, String> {
        lfs::physical_bytes(self.require_pool()?).await
    }

    pub async fn list_unreferenced_lfs_oids(
        &self,
        created_before: &str,
    ) -> Result<Vec<String>, String> {
        lfs::list_unreferenced_lfs_oids(self.require_pool()?, created_before).await
    }

    pub async fn list_repo_lfs_objects(
        &self,
        repository_id: &str,
        limit: i64,
    ) -> Result<Vec<lfs::LfsLinkedObjectRow>, String> {
        lfs::list_repo_lfs_objects(self.require_pool()?, repository_id, limit).await
    }

    pub async fn repo_lfs_object_count(&self, repository_id: &str) -> Result<i64, String> {
        lfs::repo_lfs_object_count(self.require_pool()?, repository_id).await
    }

    pub async fn instance_lfs_object_count(&self) -> Result<i64, String> {
        lfs::instance_lfs_object_count(self.require_pool()?).await
    }

    pub async fn lfs_instance_logical_bytes(&self) -> Result<i64, String> {
        lfs::instance_logical_bytes(self.require_pool()?).await
    }

    pub async fn lfs_usage_by_repo(&self, limit: i64) -> Result<Vec<lfs::LfsRepoUsageRow>, String> {
        lfs::usage_by_repo(self.require_pool()?, limit).await
    }

    pub async fn lfs_usage_by_owner(
        &self,
        limit: i64,
    ) -> Result<Vec<lfs::LfsOwnerUsageRow>, String> {
        lfs::usage_by_owner(self.require_pool()?, limit).await
    }

    pub async fn delete_lfs_object(&self, oid: &str) -> Result<(), String> {
        lfs::delete_lfs_object(self.require_pool()?, oid).await
    }

    // --- MCP endpoint settings (AGT-03) ---

    pub async fn get_mcp_settings(&self) -> Result<mcp_settings::McpSettingsRow, String> {
        mcp_settings::get_mcp_settings(self.require_pool()?).await
    }

    pub async fn update_mcp_settings(
        &self,
        enabled: Option<bool>,
    ) -> Result<mcp_settings::McpSettingsRow, String> {
        mcp_settings::update_mcp_settings(self.require_pool()?, enabled).await
    }

    // --- instance PAT expiration policy (PAT-01) ---

    pub async fn get_pat_settings(&self) -> Result<pat_settings::PatSettingsRow, String> {
        pat_settings::get_pat_settings(self.require_pool()?).await
    }

    /// Write the full override triple in one UPDATE — `None` clears that column
    /// back to "env default". Partial updates merge with the stored row first
    /// (the API layer does this).
    pub async fn update_pat_settings(
        &self,
        default_ttl_days: Option<i64>,
        max_ttl_days: Option<i64>,
        allow_never_expire: Option<bool>,
    ) -> Result<pat_settings::PatSettingsRow, String> {
        pat_settings::update_pat_settings(
            self.require_pool()?,
            default_ttl_days,
            max_ttl_days,
            allow_never_expire,
        )
        .await
    }

    /// Wipe tenant + auth data so the instance returns to empty-setup (`needs_setup`).
    /// Deletes repositories (cascades collaborators / PAT-repo links / issue domain
    /// tables: issues, counters, comments, revisions, labels, assignees, reactions,
    /// links), organizations (cascades members / invites / org-scoped labels), then
    /// sessions, identities, email tokens, and users; resets auth settings to
    /// local/log defaults with signup closed.
    pub async fn factory_reset_instance(&self) -> Result<(), String> {
        let pool = self.require_pool()?;
        // D-ACT-19: wipe Actions domain before cascading repo deletes (instance runners/tokens).
        actions::wipe_actions_domain(pool).await?;
        match pool {
            Pool::Postgres(p) => {
                // Polymorphic repos no longer cascade from users — wipe explicitly (T-10-15).
                sqlx::query("DELETE FROM repositories")
                    .execute(p)
                    .await
                    .map_err(|e| e.to_string())?;
                sqlx::query("DELETE FROM organizations")
                    .execute(p)
                    .await
                    .map_err(|e| e.to_string())?;
                // audit_events survive user deletion via SET NULL — a factory
                // reset must wipe them explicitly.
                sqlx::query("DELETE FROM audit_events")
                    .execute(p)
                    .await
                    .map_err(|e| e.to_string())?;
                sqlx::query("DELETE FROM auth_email_tokens")
                    .execute(p)
                    .await
                    .map_err(|e| e.to_string())?;
                sqlx::query("DELETE FROM sessions")
                    .execute(p)
                    .await
                    .map_err(|e| e.to_string())?;
                sqlx::query("DELETE FROM auth_identities")
                    .execute(p)
                    .await
                    .map_err(|e| e.to_string())?;
                sqlx::query("DELETE FROM users")
                    .execute(p)
                    .await
                    .map_err(|e| e.to_string())?;
                sqlx::query(
                    "UPDATE instance_auth_settings SET
                      provider_mode = 'local',
                      email_provider = 'log',
                      from_address = NULL,
                      oidc_issuer = NULL,
                      oidc_client_id = NULL,
                      workos_client_id = NULL,
                      allow_signup = false,
                      updated_at = now()
                     WHERE id = 1",
                )
                .execute(p)
                .await
                .map_err(|e| e.to_string())?;
            }
            Pool::MySql(p) => {
                sqlx::query("DELETE FROM repositories")
                    .execute(p)
                    .await
                    .map_err(|e| e.to_string())?;
                sqlx::query("DELETE FROM organizations")
                    .execute(p)
                    .await
                    .map_err(|e| e.to_string())?;
                sqlx::query("DELETE FROM audit_events")
                    .execute(p)
                    .await
                    .map_err(|e| e.to_string())?;
                sqlx::query("DELETE FROM auth_email_tokens")
                    .execute(p)
                    .await
                    .map_err(|e| e.to_string())?;
                sqlx::query("DELETE FROM sessions")
                    .execute(p)
                    .await
                    .map_err(|e| e.to_string())?;
                sqlx::query("DELETE FROM auth_identities")
                    .execute(p)
                    .await
                    .map_err(|e| e.to_string())?;
                sqlx::query("DELETE FROM users")
                    .execute(p)
                    .await
                    .map_err(|e| e.to_string())?;
                sqlx::query(
                    "UPDATE instance_auth_settings SET
                      provider_mode = 'local',
                      email_provider = 'log',
                      from_address = NULL,
                      oidc_issuer = NULL,
                      oidc_client_id = NULL,
                      workos_client_id = NULL,
                      allow_signup = 0,
                      updated_at = NOW()
                     WHERE id = 1",
                )
                .execute(p)
                .await
                .map_err(|e| e.to_string())?;
            }
            Pool::Sqlite(p) => {
                // Ensure FK cascades / order are honored.
                sqlx::query("PRAGMA foreign_keys = ON")
                    .execute(p)
                    .await
                    .map_err(|e| e.to_string())?;
                sqlx::query("DELETE FROM repositories")
                    .execute(p)
                    .await
                    .map_err(|e| e.to_string())?;
                sqlx::query("DELETE FROM organizations")
                    .execute(p)
                    .await
                    .map_err(|e| e.to_string())?;
                sqlx::query("DELETE FROM audit_events")
                    .execute(p)
                    .await
                    .map_err(|e| e.to_string())?;
                sqlx::query("DELETE FROM auth_email_tokens")
                    .execute(p)
                    .await
                    .map_err(|e| e.to_string())?;
                sqlx::query("DELETE FROM sessions")
                    .execute(p)
                    .await
                    .map_err(|e| e.to_string())?;
                sqlx::query("DELETE FROM auth_identities")
                    .execute(p)
                    .await
                    .map_err(|e| e.to_string())?;
                sqlx::query("DELETE FROM users")
                    .execute(p)
                    .await
                    .map_err(|e| e.to_string())?;
                sqlx::query(
                    "UPDATE instance_auth_settings SET
                      provider_mode = 'local',
                      email_provider = 'log',
                      from_address = NULL,
                      oidc_issuer = NULL,
                      oidc_client_id = NULL,
                      workos_client_id = NULL,
                      allow_signup = 0,
                      updated_at = strftime('%Y-%m-%d %H:%M:%S','now')
                     WHERE id = 1",
                )
                .execute(p)
                .await
                .map_err(|e| e.to_string())?;
            }
        }
        Ok(())
    }

    // --- webhooks (Phase 18) ---

    #[allow(clippy::too_many_arguments)]
    pub async fn insert_webhook(
        &self,
        id: &str,
        repository_id: &str,
        url: &str,
        secret: &str,
        active: bool,
        events_json: &str,
        name: &str,
        created_by: &str,
    ) -> Result<WebhookRow, String> {
        webhooks::insert_webhook(
            self.require_pool()?,
            id,
            repository_id,
            url,
            secret,
            active,
            events_json,
            name,
            created_by,
        )
        .await
    }

    pub async fn get_webhook(&self, id: &str) -> Result<WebhookRow, String> {
        webhooks::get_webhook(self.require_pool()?, id).await
    }

    pub async fn list_webhooks_for_repo(
        &self,
        repository_id: &str,
    ) -> Result<Vec<WebhookRow>, String> {
        webhooks::list_webhooks_for_repo(self.require_pool()?, repository_id).await
    }

    pub async fn get_mirror_by_repo(
        &self,
        repository_id: &str,
    ) -> Result<Option<RepositoryMirrorRow>, String> {
        mirrors::get_mirror_by_repo(self.require_pool()?, repository_id).await
    }

    pub async fn get_mirror_by_id(&self, id: &str) -> Result<Option<RepositoryMirrorRow>, String> {
        mirrors::get_mirror_by_id(self.require_pool()?, id).await
    }

    pub async fn list_enabled_mirrors(&self) -> Result<Vec<RepositoryMirrorRow>, String> {
        mirrors::list_enabled_mirrors(self.require_pool()?).await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn upsert_mirror(
        &self,
        id: &str,
        repository_id: &str,
        remote_url: &str,
        auth_kind: &str,
        username: &str,
        secret_ciphertext: &str,
        ssh_public_key: &str,
        known_hosts: &str,
        webhook_secret_ciphertext: &str,
        poll_interval_secs: i64,
        enabled: bool,
        sync_mode: &str,
        clear_ref_snapshot: bool,
    ) -> Result<RepositoryMirrorRow, String> {
        mirrors::upsert_mirror(
            self.require_pool()?,
            id,
            repository_id,
            remote_url,
            auth_kind,
            username,
            secret_ciphertext,
            ssh_public_key,
            known_hosts,
            webhook_secret_ciphertext,
            poll_interval_secs,
            enabled,
            sync_mode,
            clear_ref_snapshot,
        )
        .await
    }

    pub async fn update_mirror_ref_snapshot(
        &self,
        mirror_id: &str,
        snapshot_json: &str,
    ) -> Result<(), String> {
        mirrors::update_mirror_ref_snapshot(self.require_pool()?, mirror_id, snapshot_json).await
    }

    pub async fn delete_mirror_by_repo(&self, repository_id: &str) -> Result<bool, String> {
        mirrors::delete_mirror_by_repo(self.require_pool()?, repository_id).await
    }

    pub async fn update_mirror_status(
        &self,
        mirror_id: &str,
        status: &str,
        last_error: &str,
        synced: bool,
    ) -> Result<(), String> {
        mirrors::update_mirror_status(self.require_pool()?, mirror_id, status, last_error, synced)
            .await
    }

    pub async fn set_mirror_webhook_secret(
        &self,
        mirror_id: &str,
        ciphertext: &str,
    ) -> Result<(), String> {
        mirrors::set_webhook_secret(self.require_pool()?, mirror_id, ciphertext).await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn upsert_mirror_ref_result(
        &self,
        id: &str,
        mirror_id: &str,
        refname: &str,
        outcome: &str,
        local_oid: &str,
        remote_oid: &str,
        detail: &str,
    ) -> Result<(), String> {
        mirrors::upsert_ref_result(
            self.require_pool()?,
            id,
            mirror_id,
            refname,
            outcome,
            local_oid,
            remote_oid,
            detail,
        )
        .await
    }

    pub async fn list_mirror_ref_results(
        &self,
        mirror_id: &str,
    ) -> Result<Vec<RepositoryMirrorRefResultRow>, String> {
        mirrors::list_ref_results(self.require_pool()?, mirror_id).await
    }

    pub async fn list_active_webhooks_for_event(
        &self,
        repository_id: &str,
        event: &str,
    ) -> Result<Vec<WebhookRow>, String> {
        webhooks::list_active_webhooks_for_event(self.require_pool()?, repository_id, event).await
    }

    pub async fn update_webhook(
        &self,
        id: &str,
        url: Option<&str>,
        secret: Option<&str>,
        active: Option<bool>,
        events_json: Option<&str>,
        name: Option<&str>,
    ) -> Result<WebhookRow, String> {
        webhooks::update_webhook(
            self.require_pool()?,
            id,
            url,
            secret,
            active,
            events_json,
            name,
        )
        .await
    }

    pub async fn delete_webhook(&self, id: &str) -> Result<(), String> {
        webhooks::delete_webhook(self.require_pool()?, id).await
    }

    /// `ref_name`/`before_oid`/`after_oid`/`commits_count` are `Option` per C4 —
    /// ref-free `vcs.*` activity kinds write NULLs (migration 0053).
    #[allow(clippy::too_many_arguments)]
    pub async fn insert_repo_activity(
        &self,
        id: &str,
        repository_id: &str,
        actor_id: &str,
        push_type: &str,
        ref_name: Option<&str>,
        before_oid: Option<&str>,
        after_oid: Option<&str>,
        commits_count: Option<i64>,
        commit_message: Option<&str>,
        pr_number: Option<i64>,
    ) -> Result<(), String> {
        repo_activity::insert_activity(
            self.require_pool()?,
            repo_activity::InsertRepoActivity {
                id,
                repository_id,
                actor_id,
                push_type,
                ref_name,
                before_oid,
                after_oid,
                commits_count,
                commit_message,
                pr_number,
            },
        )
        .await
    }

    pub async fn list_repo_activity(
        &self,
        repository_id: &str,
        push_type: Option<&str>,
        since: Option<&str>,
        offset: i64,
        limit: i64,
    ) -> Result<(Vec<RepoActivityRow>, i64), String> {
        repo_activity::list_activity(
            self.require_pool()?,
            repository_id,
            push_type,
            since,
            offset,
            limit,
        )
        .await
    }

    /// Repo activity authored by a user, newest first (admin user-activity view).
    pub async fn list_repo_activity_by_actor(
        &self,
        actor_id: &str,
        limit: i64,
    ) -> Result<Vec<RepoActivityRow>, String> {
        repo_activity::list_by_actor(self.require_pool()?, actor_id, limit).await
    }

    /// Public-repo-only actor activity for Atom feeds (API-05) — private repos excluded.
    pub async fn list_repo_activity_by_actor_public(
        &self,
        actor_id: &str,
        limit: i64,
    ) -> Result<Vec<RepoActivityRow>, String> {
        repo_activity::list_by_actor_public(self.require_pool()?, actor_id, limit).await
    }

    /// Normalized contribution events for `user.getContributions` (COL-12):
    /// commits in pushed ranges, PRs/issues opened, reviews submitted, repos
    /// created — one row per event (`from` inclusive, `to_exclusive`
    /// exclusive `YYYY-MM-DD`).
    pub async fn list_user_contribution_events(
        &self,
        user_id: &str,
        from: &str,
        to_exclusive: &str,
        public_only: bool,
    ) -> Result<Vec<ContributionEventRow>, String> {
        contributions::list_user_contribution_events(
            self.require_pool()?,
            user_id,
            from,
            to_exclusive,
            public_only,
        )
        .await
    }

    /// Attribute commits observed on a repo's default branch to verified
    /// users and record the new ones (dedup on `(repository_id, sha)`);
    /// bumps the contribution rollup for rows that land. Returns rows
    /// inserted. Best-effort — caller warns, never fails the push.
    pub async fn record_authored_commits(
        &self,
        repository_id: &str,
        commits: &[ObservedCommit],
    ) -> Result<u64, String> {
        authored_commits::record_authored(self.require_pool()?, repository_id, commits).await
    }

    /// Materialized per-day, per-kind totals backing the heatmap, by_type,
    /// and streaks (`public_only` excludes private-repo buckets).
    pub async fn list_user_contribution_days(
        &self,
        user_id: &str,
        from: &str,
        to_exclusive: &str,
        public_only: bool,
    ) -> Result<Vec<ContributionDayCount>, String> {
        contribution_days::list_days(
            self.require_pool()?,
            user_id,
            from,
            to_exclusive,
            public_only,
        )
        .await
    }

    /// Rebuild one user's rollup rows from the source tables (one-time lazy
    /// backfill; write-time bumps keep it fresh afterwards).
    pub async fn rebuild_user_contribution_days(&self, user_id: &str) -> Result<(), String> {
        contribution_days::rebuild_user(self.require_pool()?, user_id).await
    }

    /// Delete all rollup rows for `user_id` (rebuild/testing helper).
    pub async fn clear_user_contribution_days(&self, user_id: &str) -> Result<(), String> {
        contribution_days::clear_user(self.require_pool()?, user_id).await
    }

    /// Atomically claim a backfill scope (`repo:<id>` / `user:<id>`); the
    /// winner (`true`) owns the walk, losers must not duplicate it.
    pub async fn claim_contribution_backfill(&self, scope: &str) -> Result<bool, String> {
        authored_commits::claim_backfill(self.require_pool()?, scope).await
    }

    /// Release a failed backfill claim so a later view can retry.
    pub async fn release_contribution_backfill(&self, scope: &str) -> Result<(), String> {
        authored_commits::release_backfill(self.require_pool()?, scope).await
    }

    /// `repo:<id>` scopes already claimed — subtract before spawning walks.
    pub async fn claimed_repo_backfill_scopes(
        &self,
        repo_ids: &[String],
    ) -> Result<std::collections::HashSet<String>, String> {
        authored_commits::claimed_repo_scopes(self.require_pool()?, repo_ids).await
    }

    /// Repos `user_id` plausibly authored commits in (pushed to, PRed
    /// against, merged into, or owns) — lazy history backfill targets.
    pub async fn list_actor_contribution_repos(
        &self,
        user_id: &str,
    ) -> Result<Vec<ContributionRepoRow>, String> {
        authored_commits::list_actor_contribution_repos(self.require_pool()?, user_id).await
    }

    // --- audit events ---

    #[allow(clippy::too_many_arguments)]
    pub async fn insert_audit_event(
        &self,
        id: &str,
        actor_id: Option<&str>,
        actor_username: &str,
        event_type: &str,
        target_type: Option<&str>,
        target_id: Option<&str>,
        detail: Option<&str>,
        ip_address: Option<&str>,
        user_agent: Option<&str>,
    ) -> Result<(), String> {
        audit_events::insert(
            self.require_pool()?,
            audit_events::InsertAuditEvent {
                id,
                actor_id,
                actor_username,
                event_type,
                target_type,
                target_id,
                detail,
                ip_address,
                user_agent,
            },
        )
        .await
    }

    pub async fn list_audit_events_for_actor(
        &self,
        actor_id: &str,
        event_type: Option<&str>,
        limit: i64,
    ) -> Result<Vec<AuditEventRow>, String> {
        audit_events::list_for_actor(self.require_pool()?, actor_id, event_type, limit).await
    }

    pub async fn list_audit_event_types_for_actor(
        &self,
        actor_id: &str,
    ) -> Result<Vec<String>, String> {
        audit_events::list_event_types_for_actor(self.require_pool()?, actor_id).await
    }

    pub async fn insert_webhook_delivery(
        &self,
        id: &str,
        webhook_id: &str,
        delivery_guid: &str,
        event: &str,
        action: &str,
        payload_json: &str,
    ) -> Result<WebhookDeliveryRow, String> {
        webhooks::insert_delivery(
            self.require_pool()?,
            id,
            webhook_id,
            delivery_guid,
            event,
            action,
            payload_json,
        )
        .await
    }

    pub async fn get_webhook_delivery(&self, id: &str) -> Result<WebhookDeliveryRow, String> {
        webhooks::get_delivery(self.require_pool()?, id).await
    }

    pub async fn list_webhook_deliveries(
        &self,
        webhook_id: &str,
        limit: i64,
    ) -> Result<Vec<WebhookDeliveryRow>, String> {
        webhooks::list_deliveries_for_webhook(self.require_pool()?, webhook_id, limit).await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn insert_webhook_delivery_attempt(
        &self,
        id: &str,
        delivery_id: &str,
        attempt_number: i64,
        http_status: Option<i32>,
        error_message: Option<&str>,
        duration_ms: Option<i64>,
        response_snippet: Option<&str>,
    ) -> Result<WebhookDeliveryAttemptRow, String> {
        webhooks::insert_delivery_attempt(
            self.require_pool()?,
            id,
            delivery_id,
            attempt_number,
            http_status,
            error_message,
            duration_ms,
            response_snippet,
        )
        .await
    }

    pub async fn latest_webhook_delivery_attempt(
        &self,
        delivery_id: &str,
    ) -> Result<Option<WebhookDeliveryAttemptRow>, String> {
        webhooks::latest_attempt_for_delivery(self.require_pool()?, delivery_id).await
    }

    pub async fn mark_webhook_delivery_result(
        &self,
        delivery_id: &str,
        status: &str,
        attempt_count: i64,
        next_attempt_at: Option<&str>,
    ) -> Result<(), String> {
        webhooks::mark_delivery_result(
            self.require_pool()?,
            delivery_id,
            status,
            attempt_count,
            next_attempt_at,
        )
        .await
    }

    pub async fn list_pending_webhook_deliveries(
        &self,
        limit: i64,
    ) -> Result<Vec<WebhookDeliveryRow>, String> {
        webhooks::list_pending_deliveries(self.require_pool()?, limit).await
    }

    // --- templates (issue #18) ---

    pub async fn list_instance_template_packs(
        &self,
        enabled_only: bool,
    ) -> Result<Vec<InstanceTemplatePackRow>, String> {
        templates::list_instance_template_packs(self.require_pool()?, enabled_only).await
    }

    pub async fn get_instance_template_pack(
        &self,
        id: &str,
    ) -> Result<Option<InstanceTemplatePackRow>, String> {
        templates::get_instance_template_pack(self.require_pool()?, id).await
    }

    pub async fn get_instance_template_pack_by_slug(
        &self,
        slug: &str,
    ) -> Result<Option<InstanceTemplatePackRow>, String> {
        templates::get_instance_template_pack_by_slug(self.require_pool()?, slug).await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn insert_instance_template_pack(
        &self,
        id: &str,
        slug: &str,
        label: &str,
        group: &str,
        description: &str,
        default_gitignore: Option<&str>,
        enabled: bool,
        byte_size: i64,
        content_digest: &str,
        uploaded_by_user_id: &str,
    ) -> Result<InstanceTemplatePackRow, String> {
        templates::insert_instance_template_pack(
            self.require_pool()?,
            id,
            slug,
            label,
            group,
            description,
            default_gitignore,
            enabled,
            byte_size,
            content_digest,
            uploaded_by_user_id,
        )
        .await
    }

    pub async fn update_instance_template_pack(
        &self,
        id: &str,
        label: Option<&str>,
        group: Option<&str>,
        description: Option<&str>,
        default_gitignore: Option<Option<&str>>,
    ) -> Result<(), String> {
        templates::update_instance_template_pack(
            self.require_pool()?,
            id,
            label,
            group,
            description,
            default_gitignore,
        )
        .await
    }

    pub async fn set_instance_template_pack_enabled(
        &self,
        id: &str,
        enabled: bool,
    ) -> Result<(), String> {
        templates::set_instance_template_pack_enabled(self.require_pool()?, id, enabled).await
    }

    pub async fn delete_instance_template_pack(&self, id: &str) -> Result<(), String> {
        templates::delete_instance_template_pack(self.require_pool()?, id).await
    }

    pub async fn count_instance_template_packs_by_digest(
        &self,
        digest: &str,
    ) -> Result<i64, String> {
        templates::count_instance_template_packs_by_digest(self.require_pool()?, digest).await
    }

    pub async fn get_repo_is_template(&self, repo_id: &str) -> Result<bool, String> {
        templates::get_repo_is_template(self.require_pool()?, repo_id).await
    }

    pub async fn set_repo_is_template(&self, repo_id: &str, enabled: bool) -> Result<(), String> {
        templates::set_repo_is_template(self.require_pool()?, repo_id, enabled).await
    }

    pub async fn set_created_from_template_repo(
        &self,
        repo_id: &str,
        template_repo_id: Option<&str>,
    ) -> Result<(), String> {
        templates::set_created_from_template_repo(self.require_pool()?, repo_id, template_repo_id)
            .await
    }

    pub async fn list_template_repositories(
        &self,
        viewer_user_id: Option<&str>,
    ) -> Result<Vec<TemplateRepoListRow>, String> {
        templates::list_template_repositories(self.require_pool()?, viewer_user_id).await
    }

    // --- instance workflow templates (actions.templates catalog) ---

    pub async fn list_instance_workflow_templates(
        &self,
        enabled_only: bool,
    ) -> Result<Vec<InstanceWorkflowTemplateRow>, String> {
        workflow_templates::list_instance_workflow_templates(self.require_pool()?, enabled_only)
            .await
    }

    pub async fn find_instance_workflow_template_by_id(
        &self,
        id: &str,
    ) -> Result<Option<InstanceWorkflowTemplateRow>, String> {
        workflow_templates::find_instance_workflow_template_by_id(self.require_pool()?, id).await
    }

    pub async fn find_instance_workflow_template_by_slug(
        &self,
        slug: &str,
    ) -> Result<Option<InstanceWorkflowTemplateRow>, String> {
        workflow_templates::find_instance_workflow_template_by_slug(self.require_pool()?, slug)
            .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn insert_instance_workflow_template(
        &self,
        id: &str,
        slug: &str,
        name: &str,
        description: &str,
        icon_name: Option<&str>,
        categories_json: &str,
        file_patterns_json: &str,
        filename: &str,
        content: &str,
        created_by_user_id: &str,
    ) -> Result<InstanceWorkflowTemplateRow, String> {
        workflow_templates::insert_instance_workflow_template(
            self.require_pool()?,
            id,
            slug,
            name,
            description,
            icon_name,
            categories_json,
            file_patterns_json,
            filename,
            content,
            created_by_user_id,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn update_instance_workflow_template(
        &self,
        id: &str,
        name: &str,
        description: &str,
        icon_name: Option<&str>,
        categories_json: &str,
        file_patterns_json: &str,
        filename: &str,
        content: &str,
    ) -> Result<(), String> {
        workflow_templates::update_instance_workflow_template(
            self.require_pool()?,
            id,
            name,
            description,
            icon_name,
            categories_json,
            file_patterns_json,
            filename,
            content,
        )
        .await
    }

    pub async fn set_instance_workflow_template_enabled(
        &self,
        id: &str,
        enabled: bool,
    ) -> Result<(), String> {
        workflow_templates::set_instance_workflow_template_enabled(
            self.require_pool()?,
            id,
            enabled,
        )
        .await
    }

    pub async fn delete_instance_workflow_template(&self, id: &str) -> Result<(), String> {
        workflow_templates::delete_instance_workflow_template(self.require_pool()?, id).await
    }
}

// --- `runner.v1` task claims + tasks_version (0055) ------------------------
impl Database {
    /// Bump the global `tasks` watermark and return the new value.
    pub async fn bump_action_tasks_version(&self) -> Result<i64, String> {
        actions::bump_action_tasks_version(self.require_pool()?).await
    }

    /// Current `tasks` watermark (0 before the first enqueue).
    pub async fn action_tasks_version(&self) -> Result<i64, String> {
        actions::action_tasks_version(self.require_pool()?).await
    }

    /// Mint a never-reused numeric task_id for a claimed job.
    pub async fn mint_action_task_claim(
        &self,
        job_id: &str,
        runner_id: &str,
    ) -> Result<i64, String> {
        actions::mint_task_claim(self.require_pool()?, job_id, runner_id).await
    }

    /// Resolve a task_id to `(job_id, runner_id)`.
    pub async fn find_action_task_claim(
        &self,
        task_id: i64,
    ) -> Result<Option<(String, String)>, String> {
        actions::find_task_claim(self.require_pool()?, task_id).await
    }
}
