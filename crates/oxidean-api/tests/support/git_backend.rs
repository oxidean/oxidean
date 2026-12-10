//! Pass-through [`GitBackend`] wrapper for tests that need to intercept a
//! single call (e.g. inject a publish failure) while every other method
//! delegates to a real backend.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use oxidean_git::backend::{CommitTimesResult, ContributorScan, MergePublicationLock};
use oxidean_git::*;

/// Delegates every [`GitBackend`] method to `inner`; set
/// `fail_noop_publishes` to make `publish_prepared_merge_at_base` fail only
/// for no-op candidates (`merge_sha == expected_base_sha`).
pub struct PassThroughGit {
    pub inner: Arc<dyn GitBackend>,
    pub fail_noop_publishes: Arc<AtomicBool>,
}

impl PassThroughGit {
    pub fn new(inner: Arc<dyn GitBackend>) -> Self {
        Self {
            inner,
            fail_noop_publishes: Arc::new(AtomicBool::new(false)),
        }
    }
}

#[async_trait::async_trait]
impl GitBackend for PassThroughGit {
    async fn init_bare(&self, path: &Path, initial_branch: &str) -> Result<(), GitError> {
        self.inner.init_bare(path, initial_branch).await
    }

    async fn seed_commit(
        &self,
        bare_path: &Path,
        branch: &str,
        message: &str,
        files: &[(String, Vec<u8>)],
    ) -> Result<(), GitError> {
        self.inner
            .seed_commit(bare_path, branch, message, files)
            .await
    }

    async fn seed_commit_authored(
        &self,
        bare_path: &Path,
        branch: &str,
        message: &str,
        files: &[(String, Vec<u8>)],
        author_name: &str,
        author_email: &str,
        signing_key_path: Option<&Path>,
    ) -> Result<(), GitError> {
        self.inner
            .seed_commit_authored(
                bare_path,
                branch,
                message,
                files,
                author_name,
                author_email,
                signing_key_path,
            )
            .await
    }

    async fn commit_files(
        &self,
        bare_path: &Path,
        branch: &str,
        base: &str,
        message: &str,
        changes: &[FileChange],
        author_name: &str,
        author_email: &str,
        signing_key_path: Option<&Path>,
        actor_capability: &str,
    ) -> Result<FilesCommit, GitError> {
        self.inner
            .commit_files(
                bare_path,
                branch,
                base,
                message,
                changes,
                author_name,
                author_email,
                signing_key_path,
                actor_capability,
            )
            .await
    }

    async fn commit_files_with_expected_base(
        &self,
        bare_path: &Path,
        branch: &str,
        base: &str,
        message: &str,
        changes: &[FileChange],
        author_name: &str,
        author_email: &str,
        signing_key_path: Option<&Path>,
        actor_capability: &str,
        expected_base_sha: Option<&str>,
    ) -> Result<FilesCommit, GitError> {
        self.inner
            .commit_files_with_expected_base(
                bare_path,
                branch,
                base,
                message,
                changes,
                author_name,
                author_email,
                signing_key_path,
                actor_capability,
                expected_base_sha,
            )
            .await
    }

    async fn ls_tree_entry(
        &self,
        repo: &Path,
        treeish: &str,
        path: &str,
    ) -> Result<Option<TreeEntry>, GitError> {
        self.inner.ls_tree_entry(repo, treeish, path).await
    }

    async fn ls_tree(
        &self,
        repo: &Path,
        treeish: &str,
        path: &str,
    ) -> Result<Vec<TreeEntry>, GitError> {
        self.inner.ls_tree(repo, treeish, path).await
    }

    async fn cat_blob(&self, repo: &Path, treeish: &str, path: &str) -> Result<Vec<u8>, GitError> {
        self.inner.cat_blob(repo, treeish, path).await
    }

    async fn list_refs(&self, repo: &Path) -> Result<Vec<GitRef>, GitError> {
        self.inner.list_refs(repo).await
    }

    async fn log(
        &self,
        repo: &Path,
        refname: &str,
        skip: u32,
        limit: u32,
        allowed_signers: Option<&Path>,
        gpg_home: Option<&Path>,
    ) -> Result<Vec<CommitSummary>, GitError> {
        self.inner
            .log(repo, refname, skip, limit, allowed_signers, gpg_home)
            .await
    }

    async fn log_range(
        &self,
        repo: &Path,
        base: &str,
        head: &str,
        skip: u32,
        limit: u32,
        allowed_signers: Option<&Path>,
        gpg_home: Option<&Path>,
    ) -> Result<Vec<CommitSummary>, GitError> {
        self.inner
            .log_range(repo, base, head, skip, limit, allowed_signers, gpg_home)
            .await
    }

    async fn show_commit(
        &self,
        repo: &Path,
        sha: &str,
        allowed_signers: Option<&Path>,
        gpg_home: Option<&Path>,
    ) -> Result<CommitDetail, GitError> {
        self.inner
            .show_commit(repo, sha, allowed_signers, gpg_home)
            .await
    }

    async fn diff(&self, repo: &Path, base: &str, head: &str) -> Result<DiffResult, GitError> {
        self.inner.diff(repo, base, head).await
    }

    async fn diff_opts(
        &self,
        repo: &Path,
        base: &str,
        head: &str,
        _opts: &DiffOpts,
    ) -> Result<DiffResult, GitError> {
        self.inner.diff_opts(repo, base, head, _opts).await
    }

    async fn changed_paths(
        &self,
        repo: &Path,
        base: &str,
        head: &str,
        limit: usize,
    ) -> Result<ChangedPaths, GitError> {
        self.inner.changed_paths(repo, base, head, limit).await
    }

    async fn blame(&self, repo: &Path, refname: &str, path: &str) -> Result<BlameFile, GitError> {
        self.inner.blame(repo, refname, path).await
    }

    async fn branch_create(&self, repo: &Path, name: &str, start: &str) -> Result<(), GitError> {
        self.inner.branch_create(repo, name, start).await
    }

    async fn branch_rename(&self, repo: &Path, from: &str, to: &str) -> Result<(), GitError> {
        self.inner.branch_rename(repo, from, to).await
    }

    async fn branch_delete(&self, repo: &Path, name: &str) -> Result<(), GitError> {
        self.inner.branch_delete(repo, name).await
    }

    async fn branch_delete_if_matches(
        &self,
        repo: &Path,
        name: &str,
        expected_sha: &str,
    ) -> Result<(), GitError> {
        self.inner
            .branch_delete_if_matches(repo, name, expected_sha)
            .await
    }

    async fn archive(
        &self,
        repo: &Path,
        treeish: &str,
        format: ArchiveFormat,
        prefix: &str,
    ) -> Result<Vec<u8>, GitError> {
        self.inner.archive(repo, treeish, format, prefix).await
    }

    async fn gc(&self, repo: &Path) -> Result<(), GitError> {
        self.inner.gc(repo).await
    }

    async fn merge_commit(
        &self,
        repo: &Path,
        base_ref: &str,
        head_sha: &str,
        message: &str,
    ) -> Result<String, GitError> {
        self.inner
            .merge_commit(repo, base_ref, head_sha, message)
            .await
    }

    async fn merge_commit_at_base(
        &self,
        repo: &Path,
        base_ref: &str,
        expected_base_sha: &str,
        head_sha: &str,
        message: &str,
    ) -> Result<String, GitError> {
        self.inner
            .merge_commit_at_base(repo, base_ref, expected_base_sha, head_sha, message)
            .await
    }

    async fn prepare_merge_at_base(
        &self,
        repo: &Path,
        base_ref: &str,
        expected_base_sha: &str,
        head_sha: &str,
        message: &str,
        method: &str,
        claim_id: &str,
    ) -> Result<String, GitError> {
        self.inner
            .prepare_merge_at_base(
                repo,
                base_ref,
                expected_base_sha,
                head_sha,
                message,
                method,
                claim_id,
            )
            .await
    }

    async fn publish_prepared_merge_at_base(
        &self,
        repo: &Path,
        base_ref: &str,
        expected_base_sha: &str,
        merge_sha: &str,
        claim_id: &str,
    ) -> Result<(), GitError> {
        if self.fail_noop_publishes.load(Ordering::Relaxed) && merge_sha == expected_base_sha {
            return Err(GitError::Process("injected no-op publish failure".into()));
        }
        self.inner
            .publish_prepared_merge_at_base(repo, base_ref, expected_base_sha, merge_sha, claim_id)
            .await
    }

    async fn lock_merge_publications(
        &self,
        repo: &Path,
    ) -> Result<Box<dyn MergePublicationLock>, GitError> {
        self.inner.lock_merge_publications(repo).await
    }

    async fn branch_tip(&self, repo: &Path, name: &str) -> Result<Option<String>, GitError> {
        self.inner.branch_tip(repo, name).await
    }

    async fn discard_prepared_merge(&self, repo: &Path, claim_id: &str) -> Result<(), GitError> {
        self.inner.discard_prepared_merge(repo, claim_id).await
    }

    async fn test_merge_commit(
        &self,
        repo: &Path,
        base_sha: &str,
        head_sha: &str,
        message: &str,
    ) -> Result<String, GitError> {
        self.inner
            .test_merge_commit(repo, base_sha, head_sha, message)
            .await
    }

    async fn squash_merge(
        &self,
        repo: &Path,
        base_ref: &str,
        head_sha: &str,
        message: &str,
    ) -> Result<String, GitError> {
        self.inner
            .squash_merge(repo, base_ref, head_sha, message)
            .await
    }

    async fn squash_merge_at_base(
        &self,
        repo: &Path,
        base_ref: &str,
        expected_base_sha: &str,
        head_sha: &str,
        message: &str,
    ) -> Result<String, GitError> {
        self.inner
            .squash_merge_at_base(repo, base_ref, expected_base_sha, head_sha, message)
            .await
    }

    async fn rebase_merge(
        &self,
        repo: &Path,
        base_ref: &str,
        head_sha: &str,
    ) -> Result<String, GitError> {
        self.inner.rebase_merge(repo, base_ref, head_sha).await
    }

    async fn rebase_merge_at_base(
        &self,
        repo: &Path,
        base_ref: &str,
        expected_base_sha: &str,
        head_sha: &str,
    ) -> Result<String, GitError> {
        self.inner
            .rebase_merge_at_base(repo, base_ref, expected_base_sha, head_sha)
            .await
    }

    async fn fetch_ref_from(
        &self,
        dest: &Path,
        source: &Path,
        refname: &str,
    ) -> Result<String, GitError> {
        self.inner.fetch_ref_from(dest, source, refname).await
    }

    async fn clone_bare(&self, source: &Path, dest: &Path) -> Result<(), GitError> {
        self.inner.clone_bare(source, dest).await
    }

    async fn grep(
        &self,
        repo: &Path,
        treeish: &str,
        pattern: &str,
        pathspecs: &[String],
        max_matches: u32,
    ) -> Result<GrepResult, GitError> {
        self.inner
            .grep(repo, treeish, pattern, pathspecs, max_matches)
            .await
    }

    async fn log_search(
        &self,
        repo: &Path,
        refname: &str,
        grep: Option<&str>,
        author: Option<&str>,
        skip: u32,
        limit: u32,
    ) -> Result<Vec<CommitSummary>, GitError> {
        self.inner
            .log_search(repo, refname, grep, author, skip, limit)
            .await
    }

    async fn log_path(
        &self,
        repo: &Path,
        refname: &str,
        path: &str,
        limit: u32,
    ) -> Result<Vec<CommitSummary>, GitError> {
        self.inner.log_path(repo, refname, path, limit).await
    }

    async fn path_last_commits(
        &self,
        repo: &Path,
        refname: &str,
        dir_path: &str,
        entry_names: &[String],
    ) -> Result<std::collections::HashMap<String, CommitSummary>, GitError> {
        self.inner
            .path_last_commits(repo, refname, dir_path, entry_names)
            .await
    }

    async fn push_event_commits(
        &self,
        repo: &Path,
        old: &str,
        new: &str,
        limit: u32,
    ) -> Result<Vec<PushEventCommit>, GitError> {
        self.inner.push_event_commits(repo, old, new, limit).await
    }

    async fn rev_list_count(&self, repo: &Path, refname: &str) -> Result<u64, GitError> {
        self.inner.rev_list_count(repo, refname).await
    }

    async fn commit_exists(&self, repo: &Path, refname: &str) -> Result<bool, GitError> {
        self.inner.commit_exists(repo, refname).await
    }

    async fn shortlog(
        &self,
        repo: &Path,
        refname: &str,
        limit: u32,
    ) -> Result<Vec<ContributorSummary>, GitError> {
        self.inner.shortlog(repo, refname, limit).await
    }

    async fn contributor_scan(
        &self,
        repo: &Path,
        refname: &str,
        limit: u32,
        max_commits: u64,
    ) -> Result<ContributorScan, GitError> {
        self.inner
            .contributor_scan(repo, refname, limit, max_commits)
            .await
    }

    async fn commit_times(
        &self,
        repo: &Path,
        refname: &str,
        since_unix: Option<i64>,
        max_commits: u64,
    ) -> Result<CommitTimesResult, GitError> {
        self.inner
            .commit_times(repo, refname, since_unix, max_commits)
            .await
    }

    async fn ls_tree_sized_blobs(
        &self,
        repo: &Path,
        treeish: &str,
        max_entries: u32,
    ) -> Result<Vec<SizedBlobEntry>, GitError> {
        self.inner
            .ls_tree_sized_blobs(repo, treeish, max_entries)
            .await
    }

    async fn ls_remote_url(
        &self,
        url: &str,
        credentials: &RemoteCredentials,
    ) -> Result<Vec<GitRef>, GitError> {
        self.inner.ls_remote_url(url, credentials).await
    }

    async fn fetch_from_url(
        &self,
        dest: &Path,
        url: &str,
        credentials: &RemoteCredentials,
    ) -> Result<(), GitError> {
        self.inner.fetch_from_url(dest, url, credentials).await
    }

    async fn push_to_url(
        &self,
        repo: &Path,
        url: &str,
        credentials: &RemoteCredentials,
        local_ref: &str,
        remote_ref: &str,
    ) -> Result<(), GitError> {
        self.inner
            .push_to_url(repo, url, credentials, local_ref, remote_ref)
            .await
    }

    async fn push_to_url_force(
        &self,
        repo: &Path,
        url: &str,
        credentials: &RemoteCredentials,
        local_ref: &str,
        remote_ref: &str,
    ) -> Result<(), GitError> {
        self.inner
            .push_to_url_force(repo, url, credentials, local_ref, remote_ref)
            .await
    }

    async fn force_update_ref(
        &self,
        repo: &Path,
        refname: &str,
        target_sha: &str,
        actor_capability: &str,
    ) -> Result<(), GitError> {
        self.inner
            .force_update_ref(repo, refname, target_sha, actor_capability)
            .await
    }

    async fn committer_unix_time(&self, repo: &Path, sha: &str) -> Result<i64, GitError> {
        self.inner.committer_unix_time(repo, sha).await
    }

    async fn clone_bare_url(
        &self,
        url: &str,
        dest: &Path,
        credentials: &RemoteCredentials,
    ) -> Result<(), GitError> {
        self.inner.clone_bare_url(url, dest, credentials).await
    }

    async fn is_ancestor(
        &self,
        repo: &Path,
        maybe_ancestor: &str,
        tip: &str,
    ) -> Result<bool, GitError> {
        self.inner.is_ancestor(repo, maybe_ancestor, tip).await
    }

    async fn ahead_behind(
        &self,
        repo: &Path,
        head: &str,
        base: &str,
    ) -> Result<(u64, u64), GitError> {
        self.inner.ahead_behind(repo, head, base).await
    }

    async fn fast_forward_ref(
        &self,
        repo: &Path,
        refname: &str,
        target_sha: &str,
        actor_capability: &str,
    ) -> Result<(), GitError> {
        self.inner
            .fast_forward_ref(repo, refname, target_sha, actor_capability)
            .await
    }

    async fn rev_parse(&self, repo: &Path, rev: &str) -> Result<String, GitError> {
        self.inner.rev_parse(repo, rev).await
    }

    async fn update_ref(&self, repo: &Path, refname: &str, sha: &str) -> Result<(), GitError> {
        self.inner.update_ref(repo, refname, sha).await
    }

    async fn update_ref_if_matches(
        &self,
        repo: &Path,
        refname: &str,
        expected_old_sha: &str,
        new_sha: &str,
    ) -> Result<(), GitError> {
        self.inner
            .update_ref_if_matches(repo, refname, expected_old_sha, new_sha)
            .await
    }

    async fn set_head_branch(&self, repo: &Path, branch: &str) -> Result<(), GitError> {
        self.inner.set_head_branch(repo, branch).await
    }

    async fn verify_commit_oid(&self, repo: &Path, rev: &str) -> Result<Option<String>, GitError> {
        self.inner.verify_commit_oid(repo, rev).await
    }

    async fn check_refname(&self, repo: &Path, refname: &str) -> Result<bool, GitError> {
        self.inner.check_refname(repo, refname).await
    }

    async fn cat_commit(&self, repo: &Path, sha: &str) -> Result<RawCommit, GitError> {
        self.inner.cat_commit(repo, sha).await
    }

    async fn commit_name_status(
        &self,
        repo: &Path,
        base: Option<&str>,
        sha: &str,
        max_bytes: usize,
    ) -> Result<Vec<NameStatusRow>, GitError> {
        self.inner
            .commit_name_status(repo, base, sha, max_bytes)
            .await
    }

    async fn tree_flat(
        &self,
        repo: &Path,
        sha: &str,
        max_bytes: usize,
    ) -> Result<Vec<FlatTreeEntry>, GitError> {
        self.inner.tree_flat(repo, sha, max_bytes).await
    }

    async fn rev_list(
        &self,
        repo: &Path,
        tips: &[String],
        max: usize,
    ) -> Result<RevList, GitError> {
        self.inner.rev_list(repo, tips, max).await
    }

    async fn write_object(&self, repo: &Path, bytes: &[u8]) -> Result<String, GitError> {
        self.inner.write_object(repo, bytes).await
    }

    async fn write_commit(
        &self,
        repo: &Path,
        entries: &[TreeWriteEntry],
        parents: &[String],
        author: &GitIdent,
        committer: &GitIdent,
        message: &[u8],
    ) -> Result<String, GitError> {
        self.inner
            .write_commit(repo, entries, parents, author, committer, message)
            .await
    }
}
