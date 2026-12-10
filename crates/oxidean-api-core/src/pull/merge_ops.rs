//! Merge-gate evaluation shared by `merge_queue` (core) and the `pull.merge`
//! handler (domain). Handler surface lives in `oxidean-api-pulls` (#162).

use crate::git::bare_repo_path;
use crate::protection::{evaluate_merge, MergeEvalInput};
use oxidean_core::AppError;
use std::path::Path;

use super::db_err;

fn check_run_state_for_gate(run: &oxidean_db::checks::CheckRunGateRow) -> String {
    if run
        .current_attempt
        .is_some_and(|attempt| attempt != run.actions_attempt)
    {
        "pending".into()
    } else if run.status == "completed" {
        run.conclusion.clone().unwrap_or_else(|| "failure".into())
    } else {
        "pending".into()
    }
}

async fn git_is_ancestor(
    bare: &std::path::Path,
    maybe_ancestor: &str,
    tip: &str,
) -> Result<bool, String> {
    if maybe_ancestor.is_empty() || tip.is_empty() || maybe_ancestor == tip {
        return Ok(true);
    }
    let bare_str = bare.to_str().ok_or("non-utf8 bare path")?;
    let out = tokio::process::Command::new("git")
        .args([
            "-C",
            bare_str,
            "merge-base",
            "--is-ancestor",
            maybe_ancestor,
            tip,
        ])
        .output()
        .await
        .map_err(|e| format!("git merge-base: {e}"))?;
    Ok(out.status.success())
}

fn approving_reviewer_ids(
    reviews: &[oxidean_db::PullReviewRow],
    head_sha: &str,
    dismiss_stale_reviews: bool,
) -> Vec<String> {
    super::latest_unambiguous_reviews_by_author(reviews.iter())
        .into_iter()
        .filter(|review| {
            review.state == "approved"
                && review.dismissed_at.is_none()
                && (!dismiss_stale_reviews || review.commit_sha.as_deref() == Some(head_sha))
        })
        .map(|review| review.author_id.clone())
        .collect()
}

/// The branch-protection merge gate shared by `pull.merge` and
/// `merge_queue.enqueue` — GitHub only admits PRs to the queue (or the merge
/// button) once every *other* protection is green: approvals, stale-review
/// dismissal, unresolved threads, required status contexts (commit statuses
/// + check runs), up-to-date-head requirements, draft state.
///
/// `merge_method` reports GitHub's eval shape — `None` from the queue path
/// (the queue decides the method; the allowed-methods check is skipped).
pub async fn evaluate_merge_gate(
    db: &oxidean_db::Database,
    git: &dyn oxidean_git::GitBackend,
    repos_dir: &Path,
    accessible: &crate::repo::AccessibleRepo,
    eff: &crate::protection::EffectiveProtection,
    row: &oxidean_db::PullRow,
    merge_method: Option<String>,
) -> Result<String, AppError> {
    if row.draft {
        return Err(AppError::new(
            "pull.merge_blocked",
            "draft pull requests cannot be merged",
        ));
    }
    let path_for_anc = bare_repo_path(repos_dir, &accessible.owner_username, &accessible.row.name)?;
    let live_base_sha = git
        .rev_parse(&path_for_anc, &row.base_ref)
        .await
        .map_err(|e| {
            AppError::new(
                "pull.merge_blocked",
                format!("base branch lookup failed: {e}"),
            )
        })?;
    let mut live_row = row.clone();
    live_row.base_sha.clone_from(&live_base_sha);
    let reviews = db.list_pull_reviews(&row.id).await.map_err(db_err)?;
    let approving_reviewer_ids =
        approving_reviewer_ids(&reviews, &row.head_sha, eff.dismiss_stale_reviews);
    // Pending drafts never gate merges — only submitted comments count.
    let comments = db.list_pull_comments(&row.id, None).await.map_err(db_err)?;
    let unresolved = comments
        .iter()
        .filter(|c| c.path.is_some() && !c.resolved)
        .count() as i32;
    let statuses = db
        .list_commit_statuses(&accessible.row.id, &row.head_sha)
        .await
        .map_err(db_err)?;
    let mut status_by_context = std::collections::BTreeMap::new();
    for s in statuses {
        status_by_context.insert(s.context, s.state);
    }
    // Check runs satisfy required contexts by name (GitHub treats a
    // required check as met when a check run — not just a commit
    // status — reports the name). Completed runs map their
    // conclusion onto the status vocabulary; mid-flight reads as
    // `pending`. Check runs win over same-named commit statuses —
    // they're the newer context writer.
    if let Ok(check_runs) = db
        .list_check_run_gate_rows(&accessible.row.id, &row.head_sha, 500)
        .await
    {
        let mut latest_by_name: std::collections::BTreeMap<String, String> =
            std::collections::BTreeMap::new();
        for r in &check_runs {
            // Rows come newest-first; first write per name wins.
            latest_by_name
                .entry(r.name.clone())
                .or_insert_with(|| check_run_state_for_gate(r));
        }
        for (name, state) in latest_by_name {
            status_by_context.insert(name, state);
        }
    }
    let head_up_to_date = git_is_ancestor(&path_for_anc, &live_base_sha, &row.head_sha)
        .await
        .unwrap_or(false);
    let (codeowners_approved, codeowners_errors) = if eff.require_code_owner_reviews {
        let current_head_approving_reviewer_ids =
            super::codeowners::current_head_approved_user_ids(&reviews, &row.head_sha);
        match super::codeowners::evaluate(
            db,
            git,
            repos_dir,
            super::codeowners::EvaluationInput {
                repository: &accessible.row,
                base_owner: &accessible.owner_username,
                pull: &live_row,
                approved_user_ids: &current_head_approving_reviewer_ids,
                required: true,
            },
        )
        .await
        {
            Ok(evaluation) => (evaluation.approved, evaluation.status.errors),
            Err(_) => (
                false,
                vec!["CODEOWNERS evaluation could not complete".into()],
            ),
        }
    } else {
        (true, Vec::new())
    };
    let merge_input = MergeEvalInput {
        approving_review_count: approving_reviewer_ids.len() as i32,
        unresolved_review_threads: unresolved,
        last_head_pusher_id: None,
        approving_reviewer_ids,
        codeowners_approved,
        codeowners_errors,
        head_sha: row.head_sha.clone(),
        base_sha: live_base_sha.clone(),
        head_up_to_date,
        merge_method,
        is_draft: row.draft,
        status_by_context,
    };
    evaluate_merge(eff, accessible.capability, &merge_input)?;
    Ok(live_base_sha)
}

#[cfg(test)]
mod tests {
    use super::{approving_reviewer_ids, check_run_state_for_gate};
    use oxidean_db::PullReviewRow;

    fn review(
        state: &str,
        submission_order: Option<i64>,
        submitted_at: &str,
        commit_sha: &str,
    ) -> PullReviewRow {
        PullReviewRow {
            id: format!("{state}-{submission_order:?}"),
            pull_id: "pull".into(),
            author_id: "reviewer".into(),
            state: state.into(),
            body: String::new(),
            commit_sha: Some(commit_sha.into()),
            submitted_at: submitted_at.into(),
            submission_order,
            dismissed_at: None,
            dismiss_reason: None,
        }
    }

    #[test]
    fn later_changes_requested_review_clears_approval_despite_earlier_transaction_start() {
        let reviews = [
            review("approved", Some(1), "2026-11-23T11:00:02Z", "head"),
            review("changes_requested", Some(2), "2026-11-23T11:00:00Z", "head"),
        ];
        assert!(approving_reviewer_ids(&reviews, "head", false).is_empty());
    }

    #[test]
    fn dismiss_stale_reviews_filters_the_latest_approval_by_head() {
        let reviews = [
            review("approved", Some(1), "2026-11-23T11:00:00Z", "old-head"),
            review("approved", Some(2), "2026-11-23T11:00:01Z", "head"),
        ];
        assert_eq!(
            approving_reviewer_ids(&reviews, "head", true),
            ["reviewer".to_string()]
        );
    }

    #[test]
    fn dismissed_approval_does_not_count() {
        let mut dismissed = review("approved", Some(1), "2026-11-23T11:00:00Z", "head");
        dismissed.dismissed_at = Some("2026-11-23T11:01:00Z".into());

        assert!(approving_reviewer_ids(&[dismissed], "head", false).is_empty());
    }

    #[test]
    fn superseded_actions_attempt_is_pending_for_merge_gate() {
        let run = oxidean_db::checks::CheckRunGateRow {
            name: "build".into(),
            status: "completed".into(),
            conclusion: Some("success".into()),
            actions_attempt: 1,
            current_attempt: Some(2),
        };
        assert_eq!(check_run_state_for_gate(&run), "pending");
    }
}
