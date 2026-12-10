use crate::pool::DbPool;
use sqlx::Row;

#[derive(Debug, Clone)]
pub struct PullMergePublicationRow {
    pub claim_id: String,
    pub pull_id: String,
    pub repository_id: String,
    pub base_ref: String,
    pub base_sha: String,
    pub head_sha: String,
    pub merge_method: String,
    pub merged_by: String,
    pub actor_login: String,
    pub commit_message: String,
    pub delete_branch: bool,
    /// Whether the claim came from an auto-merge arm (`true`) or a manual
    /// `pull.merge` (`false`) — recovery applies the saved arm's method and
    /// actor checks only to auto-merge publications.
    pub auto_merge: bool,
    pub merge_sha: Option<String>,
    pub merged_at: String,
    pub last_activity_at: String,
}

pub async fn set_base_sha(
    pool: &DbPool,
    pull_id: &str,
    claim_id: &str,
    base_sha: &str,
) -> Result<bool, String> {
    let affected = match pool {
        DbPool::Sqlite(p) => sqlx::query("UPDATE pull_merge_publications SET base_sha = ?1, last_activity_at = ?4 WHERE pull_id = ?2 AND claim_id = ?3 AND merge_sha IS NULL")
            .bind(base_sha).bind(pull_id).bind(claim_id).bind(chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)).execute(p).await
            .map_err(|e| format!("set pull merge publication base SHA failed: {e}"))?.rows_affected(),
        DbPool::Postgres(p) => sqlx::query("UPDATE pull_merge_publications SET base_sha = $1, last_activity_at = $4 WHERE pull_id = $2 AND claim_id = $3 AND merge_sha IS NULL")
            .bind(base_sha).bind(pull_id).bind(claim_id).bind(chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)).execute(p).await
            .map_err(|e| format!("set pull merge publication base SHA failed: {e}"))?.rows_affected(),
        DbPool::MySql(p) => sqlx::query("UPDATE pull_merge_publications SET base_sha = ?, last_activity_at = ? WHERE pull_id = ? AND claim_id = ? AND merge_sha IS NULL")
            .bind(base_sha).bind(chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)).bind(pull_id).bind(claim_id).execute(p).await
            .map_err(|e| format!("set pull merge publication base SHA failed: {e}"))?.rows_affected(),
    };
    if affected > 0 {
        return Ok(true);
    }
    Ok(find(pool, pull_id).await?.is_some_and(|row| {
        row.claim_id == claim_id && row.base_sha == base_sha && row.merge_sha.is_none()
    }))
}

pub async fn set_merge_sha(
    pool: &DbPool,
    pull_id: &str,
    claim_id: &str,
    merge_sha: &str,
) -> Result<bool, String> {
    let affected = match pool {
        DbPool::Sqlite(p) => sqlx::query(
            "UPDATE pull_merge_publications SET merge_sha = ?1, last_activity_at = ?4
             WHERE pull_id = ?2 AND claim_id = ?3 AND merge_sha IS NULL",
        )
        .bind(merge_sha)
        .bind(pull_id)
        .bind(claim_id)
        .bind(chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
        .execute(p)
        .await
        .map_err(|e| format!("set pull merge publication sha failed: {e}"))?
        .rows_affected(),
        DbPool::Postgres(p) => sqlx::query(
            "UPDATE pull_merge_publications SET merge_sha = $1, last_activity_at = $4
             WHERE pull_id = $2 AND claim_id = $3 AND merge_sha IS NULL",
        )
        .bind(merge_sha)
        .bind(pull_id)
        .bind(claim_id)
        .bind(chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
        .execute(p)
        .await
        .map_err(|e| format!("set pull merge publication sha failed: {e}"))?
        .rows_affected(),
        DbPool::MySql(p) => sqlx::query(
            "UPDATE pull_merge_publications SET merge_sha = ?, last_activity_at = ?
             WHERE pull_id = ? AND claim_id = ? AND merge_sha IS NULL",
        )
        .bind(merge_sha)
        .bind(chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
        .bind(pull_id)
        .bind(claim_id)
        .execute(p)
        .await
        .map_err(|e| format!("set pull merge publication sha failed: {e}"))?
        .rows_affected(),
    };
    if affected > 0 {
        return Ok(true);
    }
    Ok(find(pool, pull_id)
        .await?
        .is_some_and(|row| row.claim_id == claim_id && row.merge_sha.as_deref() == Some(merge_sha)))
}

macro_rules! map_publication {
    ($row:expr) => {{
        let row = $row;
        let delete_branch = row
            .try_get::<bool, _>("delete_branch")
            .or_else(|_| {
                row.try_get::<i64, _>("delete_branch")
                    .map(|value| value != 0)
            })
            .map_err(|e| format!("pull merge publication row: {e}"))?;
        let auto_merge = row
            .try_get::<bool, _>("auto_merge")
            .or_else(|_| row.try_get::<i64, _>("auto_merge").map(|value| value != 0))
            .map_err(|e| format!("pull merge publication row: {e}"))?;
        Ok(PullMergePublicationRow {
            claim_id: row
                .try_get("claim_id")
                .map_err(|e| format!("pull merge publication row: {e}"))?,
            pull_id: row
                .try_get("pull_id")
                .map_err(|e| format!("pull merge publication row: {e}"))?,
            repository_id: row
                .try_get("repository_id")
                .map_err(|e| format!("pull merge publication row: {e}"))?,
            base_ref: row
                .try_get("base_ref")
                .map_err(|e| format!("pull merge publication row: {e}"))?,
            base_sha: row
                .try_get("base_sha")
                .map_err(|e| format!("pull merge publication row: {e}"))?,
            head_sha: row
                .try_get("head_sha")
                .map_err(|e| format!("pull merge publication row: {e}"))?,
            merge_method: row
                .try_get("merge_method")
                .map_err(|e| format!("pull merge publication row: {e}"))?,
            merged_by: row
                .try_get("merged_by")
                .map_err(|e| format!("pull merge publication row: {e}"))?,
            actor_login: row
                .try_get("actor_login")
                .map_err(|e| format!("pull merge publication row: {e}"))?,
            commit_message: row
                .try_get("commit_message")
                .map_err(|e| format!("pull merge publication row: {e}"))?,
            delete_branch,
            auto_merge,
            merge_sha: row
                .try_get("merge_sha")
                .map_err(|e| format!("pull merge publication row: {e}"))?,
            merged_at: row
                .try_get("merged_at")
                .map_err(|e| format!("pull merge publication row: {e}"))?,
            last_activity_at: row
                .try_get("last_activity_at")
                .map_err(|e| format!("pull merge publication row: {e}"))?,
        })
    }};
}

pub async fn find(pool: &DbPool, pull_id: &str) -> Result<Option<PullMergePublicationRow>, String> {
    match pool {
        DbPool::Sqlite(p) => sqlx::query(
            "SELECT claim_id, pull_id, repository_id, base_ref, base_sha, head_sha,
                    merge_method, merged_by, actor_login, commit_message, delete_branch, auto_merge,
                    merge_sha, merged_at, last_activity_at
             FROM pull_merge_publications WHERE pull_id = ?1",
        )
        .bind(pull_id)
        .fetch_optional(p)
        .await
        .map_err(|e| format!("find pull merge publication failed: {e}"))?
        .map(|row| map_publication!(row))
        .transpose(),
        DbPool::Postgres(p) => sqlx::query(
            "SELECT claim_id, pull_id, repository_id, base_ref, base_sha, head_sha,
                    merge_method, merged_by, actor_login, commit_message, delete_branch, auto_merge,
                    merge_sha, merged_at, last_activity_at
             FROM pull_merge_publications WHERE pull_id = $1",
        )
        .bind(pull_id)
        .fetch_optional(p)
        .await
        .map_err(|e| format!("find pull merge publication failed: {e}"))?
        .map(|row| map_publication!(row))
        .transpose(),
        DbPool::MySql(p) => sqlx::query(
            "SELECT claim_id, pull_id, repository_id, base_ref, base_sha, head_sha,
                    merge_method, merged_by, actor_login, commit_message, delete_branch, auto_merge,
                    merge_sha, merged_at, last_activity_at
             FROM pull_merge_publications WHERE pull_id = ?",
        )
        .bind(pull_id)
        .fetch_optional(p)
        .await
        .map_err(|e| format!("find pull merge publication failed: {e}"))?
        .map(|row| map_publication!(row))
        .transpose(),
    }
}

pub async fn list_stale(
    pool: &DbPool,
    cutoff: &str,
    limit: i64,
) -> Result<Vec<PullMergePublicationRow>, String> {
    match pool {
        DbPool::Sqlite(p) => sqlx::query(
            "SELECT claim_id, pull_id, repository_id, base_ref, base_sha, head_sha,
                    merge_method, merged_by, actor_login, commit_message, delete_branch, auto_merge,
                    merge_sha, merged_at, last_activity_at
             FROM pull_merge_publications WHERE last_activity_at < ?1
             ORDER BY last_activity_at LIMIT ?2",
        )
        .bind(cutoff)
        .bind(limit)
        .fetch_all(p)
        .await
        .map_err(|e| format!("list stale pull merge publications failed: {e}"))?
        .into_iter()
        .map(|row| map_publication!(row))
        .collect(),
        DbPool::Postgres(p) => sqlx::query(
            "SELECT claim_id, pull_id, repository_id, base_ref, base_sha, head_sha,
                    merge_method, merged_by, actor_login, commit_message, delete_branch, auto_merge,
                    merge_sha, merged_at, last_activity_at
             FROM pull_merge_publications WHERE last_activity_at < $1
             ORDER BY last_activity_at LIMIT $2",
        )
        .bind(cutoff)
        .bind(limit)
        .fetch_all(p)
        .await
        .map_err(|e| format!("list stale pull merge publications failed: {e}"))?
        .into_iter()
        .map(|row| map_publication!(row))
        .collect(),
        DbPool::MySql(p) => sqlx::query(
            "SELECT claim_id, pull_id, repository_id, base_ref, base_sha, head_sha,
                    merge_method, merged_by, actor_login, commit_message, delete_branch, auto_merge,
                    merge_sha, merged_at, last_activity_at
             FROM pull_merge_publications WHERE last_activity_at < ?
             ORDER BY last_activity_at LIMIT ?",
        )
        .bind(cutoff)
        .bind(limit)
        .fetch_all(p)
        .await
        .map_err(|e| format!("list stale pull merge publications failed: {e}"))?
        .into_iter()
        .map(|row| map_publication!(row))
        .collect(),
    }
}

pub async fn touch(pool: &DbPool, pull_id: &str, claim_id: &str) -> Result<bool, String> {
    let timestamp = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let affected = match pool {
        DbPool::Sqlite(p) => sqlx::query("UPDATE pull_merge_publications SET last_activity_at = ?1 WHERE pull_id = ?2 AND claim_id = ?3")
            .bind(&timestamp).bind(pull_id).bind(claim_id).execute(p).await
            .map_err(|e| format!("touch pull merge publication failed: {e}"))?.rows_affected(),
        DbPool::Postgres(p) => sqlx::query("UPDATE pull_merge_publications SET last_activity_at = $1 WHERE pull_id = $2 AND claim_id = $3")
            .bind(&timestamp).bind(pull_id).bind(claim_id).execute(p).await
            .map_err(|e| format!("touch pull merge publication failed: {e}"))?.rows_affected(),
        DbPool::MySql(p) => sqlx::query("UPDATE pull_merge_publications SET last_activity_at = ? WHERE pull_id = ? AND claim_id = ?")
            .bind(&timestamp).bind(pull_id).bind(claim_id).execute(p).await
            .map_err(|e| format!("touch pull merge publication failed: {e}"))?.rows_affected(),
    };
    if affected > 0 {
        return Ok(true);
    }
    Ok(find(pool, pull_id)
        .await?
        .is_some_and(|row| row.claim_id == claim_id))
}

pub async fn delete(pool: &DbPool, claim_id: &str) -> Result<(), String> {
    match pool {
        DbPool::Sqlite(p) => sqlx::query("DELETE FROM pull_merge_publications WHERE claim_id = ?1")
            .bind(claim_id)
            .execute(p)
            .await
            .map(|_| ())
            .map_err(|e| format!("delete pull merge publication failed: {e}")),
        DbPool::Postgres(p) => {
            sqlx::query("DELETE FROM pull_merge_publications WHERE claim_id = $1")
                .bind(claim_id)
                .execute(p)
                .await
                .map(|_| ())
                .map_err(|e| format!("delete pull merge publication failed: {e}"))
        }
        DbPool::MySql(p) => sqlx::query("DELETE FROM pull_merge_publications WHERE claim_id = ?")
            .bind(claim_id)
            .execute(p)
            .await
            .map(|_| ())
            .map_err(|e| format!("delete pull merge publication failed: {e}")),
    }
}

pub async fn discard_stale_and_release(
    pool: &DbPool,
    pull_id: &str,
    claim_id: &str,
    cutoff: &str,
) -> Result<bool, String> {
    match pool {
        DbPool::Sqlite(p) => {
            let mut tx = p
                .begin()
                .await
                .map_err(|e| format!("begin stale merge recovery failed: {e}"))?;
            let deleted = sqlx::query("DELETE FROM pull_merge_publications WHERE pull_id = ?1 AND claim_id = ?2 AND merge_sha IS NULL AND last_activity_at < ?3")
                .bind(pull_id).bind(claim_id).bind(cutoff).execute(&mut *tx).await
                .map_err(|e| format!("delete stale pull merge publication failed: {e}"))?.rows_affected();
            if deleted == 0 {
                tx.rollback()
                    .await
                    .map_err(|e| format!("rollback stale merge recovery failed: {e}"))?;
                return Ok(false);
            }
            sqlx::query("UPDATE pull_requests SET merge_claim_id = NULL WHERE id = ?1 AND state = 'open' AND merge_claim_id = ?2")
                .bind(pull_id).bind(claim_id).execute(&mut *tx).await
                .map_err(|e| format!("release stale pull merge claim failed: {e}"))?;
            tx.commit()
                .await
                .map_err(|e| format!("commit stale merge recovery failed: {e}"))?;
            Ok(true)
        }
        DbPool::Postgres(p) => {
            let mut tx = p
                .begin()
                .await
                .map_err(|e| format!("begin stale merge recovery failed: {e}"))?;
            let deleted = sqlx::query("DELETE FROM pull_merge_publications WHERE pull_id = $1 AND claim_id = $2 AND merge_sha IS NULL AND last_activity_at < $3")
                .bind(pull_id).bind(claim_id).bind(cutoff).execute(&mut *tx).await
                .map_err(|e| format!("delete stale pull merge publication failed: {e}"))?.rows_affected();
            if deleted == 0 {
                tx.rollback()
                    .await
                    .map_err(|e| format!("rollback stale merge recovery failed: {e}"))?;
                return Ok(false);
            }
            sqlx::query("UPDATE pull_requests SET merge_claim_id = NULL WHERE id = $1 AND state = 'open' AND merge_claim_id = $2")
                .bind(pull_id).bind(claim_id).execute(&mut *tx).await
                .map_err(|e| format!("release stale pull merge claim failed: {e}"))?;
            tx.commit()
                .await
                .map_err(|e| format!("commit stale merge recovery failed: {e}"))?;
            Ok(true)
        }
        DbPool::MySql(p) => {
            let mut tx = p
                .begin()
                .await
                .map_err(|e| format!("begin stale merge recovery failed: {e}"))?;
            let deleted = sqlx::query("DELETE FROM pull_merge_publications WHERE pull_id = ? AND claim_id = ? AND merge_sha IS NULL AND last_activity_at < ?")
                .bind(pull_id).bind(claim_id).bind(cutoff).execute(&mut *tx).await
                .map_err(|e| format!("delete stale pull merge publication failed: {e}"))?.rows_affected();
            if deleted == 0 {
                tx.rollback()
                    .await
                    .map_err(|e| format!("rollback stale merge recovery failed: {e}"))?;
                return Ok(false);
            }
            sqlx::query("UPDATE pull_requests SET merge_claim_id = NULL WHERE id = ? AND state = 'open' AND merge_claim_id = ?")
                .bind(pull_id).bind(claim_id).execute(&mut *tx).await
                .map_err(|e| format!("release stale pull merge claim failed: {e}"))?;
            tx.commit()
                .await
                .map_err(|e| format!("commit stale merge recovery failed: {e}"))?;
            Ok(true)
        }
    }
}

pub async fn discard_and_release(
    pool: &DbPool,
    pull_id: &str,
    claim_id: &str,
) -> Result<bool, String> {
    match pool {
        DbPool::Sqlite(p) => {
            let mut tx = p
                .begin()
                .await
                .map_err(|e| format!("begin pull merge recovery failed: {e}"))?;
            sqlx::query("DELETE FROM pull_merge_publications WHERE pull_id = ?1 AND claim_id = ?2")
                .bind(pull_id)
                .bind(claim_id)
                .execute(&mut *tx)
                .await
                .map_err(|e| format!("delete pull merge publication failed: {e}"))?;
            let affected = sqlx::query("UPDATE pull_requests SET merge_claim_id = NULL WHERE id = ?1 AND state = 'open' AND merge_claim_id = ?2")
                .bind(pull_id).bind(claim_id).execute(&mut *tx).await
                .map_err(|e| format!("release pull merge claim failed: {e}"))?.rows_affected();
            tx.commit()
                .await
                .map_err(|e| format!("commit pull merge recovery failed: {e}"))?;
            Ok(affected > 0)
        }
        DbPool::Postgres(p) => {
            let mut tx = p
                .begin()
                .await
                .map_err(|e| format!("begin pull merge recovery failed: {e}"))?;
            sqlx::query("DELETE FROM pull_merge_publications WHERE pull_id = $1 AND claim_id = $2")
                .bind(pull_id)
                .bind(claim_id)
                .execute(&mut *tx)
                .await
                .map_err(|e| format!("delete pull merge publication failed: {e}"))?;
            let affected = sqlx::query("UPDATE pull_requests SET merge_claim_id = NULL WHERE id = $1 AND state = 'open' AND merge_claim_id = $2")
                .bind(pull_id).bind(claim_id).execute(&mut *tx).await
                .map_err(|e| format!("release pull merge claim failed: {e}"))?.rows_affected();
            tx.commit()
                .await
                .map_err(|e| format!("commit pull merge recovery failed: {e}"))?;
            Ok(affected > 0)
        }
        DbPool::MySql(p) => {
            let mut tx = p
                .begin()
                .await
                .map_err(|e| format!("begin pull merge recovery failed: {e}"))?;
            sqlx::query("DELETE FROM pull_merge_publications WHERE pull_id = ? AND claim_id = ?")
                .bind(pull_id)
                .bind(claim_id)
                .execute(&mut *tx)
                .await
                .map_err(|e| format!("delete pull merge publication failed: {e}"))?;
            let affected = sqlx::query("UPDATE pull_requests SET merge_claim_id = NULL WHERE id = ? AND state = 'open' AND merge_claim_id = ?")
                .bind(pull_id).bind(claim_id).execute(&mut *tx).await
                .map_err(|e| format!("release pull merge claim failed: {e}"))?.rows_affected();
            tx.commit()
                .await
                .map_err(|e| format!("commit pull merge recovery failed: {e}"))?;
            Ok(affected > 0)
        }
    }
}
