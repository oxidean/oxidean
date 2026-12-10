//! Pull request persistence — dialect SQL via `DbPool` match (Phase 12).

use sqlx::Row;

use crate::issues::CommentRevisionRow;
use crate::pool::DbPool;

#[derive(Debug, Clone)]
pub struct PullRow {
    pub id: String,
    pub repo_id: String,
    pub number: i64,
    pub title: String,
    pub body: String,
    pub state: String,
    pub draft: bool,
    pub author_id: String,
    pub base_ref: String,
    pub base_sha: String,
    pub head_repo_id: String,
    pub head_ref: String,
    pub head_sha: String,
    pub merged_at: Option<String>,
    pub merged_by: Option<String>,
    pub merge_commit_sha: Option<String>,
    pub merge_method: Option<String>,
    /// Armed auto-merge method (`merge|squash|rebase`); `NULL` = not armed
    /// (COL-07 auto-merge-when-green).
    pub auto_merge_method: Option<String>,
    /// User id that armed auto-merge — merge attribution + disable ACL.
    pub auto_merge_set_by: Option<String>,
    /// Optional commit title/body armed along with the method.
    pub auto_merge_commit_title: Option<String>,
    pub auto_merge_commit_message: Option<String>,
    pub closed_at: Option<String>,
    pub closed_by: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    /// 0-based pin display order; `NULL` = not pinned (COL-04).
    pub pinned_position: Option<i64>,
    /// `milestones.id` — set via `set_pull_milestone`; cleared when the
    /// milestone row is deleted (`ON DELETE SET NULL`).
    pub milestone_id: Option<String>,
    /// Derived `pull_comments` count carried by every `PULL_COLS` select.
    pub comment_count: i64,
}

#[derive(Debug, Clone)]
pub struct RepoMergeSettingsRow {
    pub allow_merge_commit: bool,
    pub allow_squash_merge: bool,
    pub allow_rebase_merge: bool,
    /// GitHub "Allow auto-merge" repository toggle (COL-07).
    pub allow_auto_merge: bool,
}

macro_rules! flag_col {
    ($row:expr, $col:expr) => {{
        match $row.try_get::<bool, _>($col) {
            Ok(v) => v,
            Err(_) => {
                let n: i64 = $row
                    .try_get($col)
                    .map_err(|e| format!("pull row {}: {e}", $col))?;
                n != 0
            }
        }
    }};
}

macro_rules! map_pull {
    ($row:expr) => {{
        let row = $row;
        PullRow {
            id: row.try_get("id").map_err(|e| format!("pull row: {e}"))?,
            repo_id: row
                .try_get("repo_id")
                .map_err(|e| format!("pull row: {e}"))?,
            number: row
                .try_get("number")
                .map_err(|e| format!("pull row: {e}"))?,
            title: row.try_get("title").map_err(|e| format!("pull row: {e}"))?,
            body: row.try_get("body").map_err(|e| format!("pull row: {e}"))?,
            state: row.try_get("state").map_err(|e| format!("pull row: {e}"))?,
            draft: flag_col!(row, "draft"),
            author_id: row
                .try_get("author_id")
                .map_err(|e| format!("pull row: {e}"))?,
            base_ref: row
                .try_get("base_ref")
                .map_err(|e| format!("pull row: {e}"))?,
            base_sha: row
                .try_get("base_sha")
                .map_err(|e| format!("pull row: {e}"))?,
            head_repo_id: row
                .try_get("head_repo_id")
                .map_err(|e| format!("pull row: {e}"))?,
            head_ref: row
                .try_get("head_ref")
                .map_err(|e| format!("pull row: {e}"))?,
            head_sha: row
                .try_get("head_sha")
                .map_err(|e| format!("pull row: {e}"))?,
            merged_at: row
                .try_get("merged_at")
                .map_err(|e| format!("pull row: {e}"))?,
            merged_by: row
                .try_get("merged_by")
                .map_err(|e| format!("pull row: {e}"))?,
            merge_commit_sha: row
                .try_get("merge_commit_sha")
                .map_err(|e| format!("pull row: {e}"))?,
            merge_method: row
                .try_get("merge_method")
                .map_err(|e| format!("pull row: {e}"))?,
            auto_merge_method: row
                .try_get("auto_merge_method")
                .map_err(|e| format!("pull row: {e}"))?,
            auto_merge_set_by: row
                .try_get("auto_merge_set_by")
                .map_err(|e| format!("pull row: {e}"))?,
            auto_merge_commit_title: row
                .try_get("auto_merge_commit_title")
                .map_err(|e| format!("pull row: {e}"))?,
            auto_merge_commit_message: row
                .try_get("auto_merge_commit_message")
                .map_err(|e| format!("pull row: {e}"))?,
            closed_at: row
                .try_get("closed_at")
                .map_err(|e| format!("pull row: {e}"))?,
            closed_by: row
                .try_get("closed_by")
                .map_err(|e| format!("pull row: {e}"))?,
            created_at: row
                .try_get("created_at")
                .map_err(|e| format!("pull row: {e}"))?,
            updated_at: row
                .try_get("updated_at")
                .map_err(|e| format!("pull row: {e}"))?,
            pinned_position: row
                .try_get::<Option<i64>, _>("pinned_position")
                .or_else(|_| {
                    row.try_get::<Option<i32>, _>("pinned_position")
                        .map(|v| v.map(i64::from))
                })
                .map_err(|e| format!("pull row: {e}"))?,
            milestone_id: row
                .try_get::<Option<String>, _>("milestone_id")
                .map_err(|e| format!("pull row: {e}"))?,
            comment_count: {
                let v: i64 = row
                    .try_get("comment_count")
                    .or_else(|_| row.try_get::<i32, _>("comment_count").map(|v| i64::from(v)))
                    .map_err(|e| format!("pull row comment_count: {e}"))?;
                v
            },
        }
    }};
}

const PULL_COLS: &str = concat!(
    "id, repo_id, number, title, body, state, draft, author_id, base_ref, base_sha, ",
    "head_repo_id, head_ref, head_sha, merged_at, merged_by, merge_commit_sha, merge_method, ",
    "auto_merge_method, auto_merge_set_by, auto_merge_commit_title, auto_merge_commit_message, ",
    "closed_at, closed_by, created_at, updated_at, pinned_position, milestone_id, ",
    "(SELECT COUNT(*) FROM pull_comments pc WHERE pc.pull_id = pull_requests.id) AS comment_count"
);

/// Postgres stores timestamps as TIMESTAMPTZ; map_pull expects String / Option<String>.
const PULL_COLS_PG: &str = concat!(
    "id, repo_id, number, title, body, state, draft, author_id, base_ref, base_sha, head_repo_id, head_ref, head_sha, ",
    "to_char(merged_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"') AS merged_at, ",
    "merged_by, merge_commit_sha, merge_method, auto_merge_method, auto_merge_set_by, auto_merge_commit_title, auto_merge_commit_message, ",
    "to_char(closed_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"') AS closed_at, ",
    "closed_by, ",
    "to_char(created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"') AS created_at, ",
    "to_char(updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"') AS updated_at, ",
    "pinned_position, milestone_id, ",
    "(SELECT COUNT(*)::bigint FROM pull_comments pc WHERE pc.pull_id = pull_requests.id) AS comment_count"
);

/// MySQL stores timestamps as TIMESTAMP/DATETIME; decode as RFC3339 strings.
const PULL_COLS_MYSQL: &str = concat!(
    "id, repo_id, number, title, body, state, draft, author_id, base_ref, base_sha, head_repo_id, head_ref, head_sha, ",
    "DATE_FORMAT(merged_at, '%Y-%m-%dT%H:%i:%sZ') AS merged_at, ",
    "merged_by, merge_commit_sha, merge_method, auto_merge_method, auto_merge_set_by, auto_merge_commit_title, auto_merge_commit_message, ",
    "DATE_FORMAT(closed_at, '%Y-%m-%dT%H:%i:%sZ') AS closed_at, ",
    "closed_by, ",
    "DATE_FORMAT(created_at, '%Y-%m-%dT%H:%i:%sZ') AS created_at, ",
    "DATE_FORMAT(updated_at, '%Y-%m-%dT%H:%i:%sZ') AS updated_at, ",
    "pinned_position, milestone_id, ",
    "(SELECT COUNT(*) FROM pull_comments pc WHERE pc.pull_id = pull_requests.id) AS comment_count"
);

#[allow(clippy::too_many_arguments)]
pub async fn insert_pull(
    pool: &DbPool,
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
    let draft_i: i64 = if draft { 1 } else { 0 };
    match pool {
        DbPool::Postgres(p) => {
            let mut tx = p
                .begin()
                .await
                .map_err(|e| format!("begin pull insert transaction failed: {e}"))?;
            lock_repo_merge_gate_postgres(&mut tx, repo_id).await?;
            sqlx::query(
                "INSERT INTO pull_requests (
                  id, repo_id, number, title, body, author_id, base_ref, base_sha,
                  head_repo_id, head_ref, head_sha, draft
                ) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12)",
            )
            .bind(id)
            .bind(repo_id)
            .bind(number)
            .bind(title)
            .bind(body)
            .bind(author_id)
            .bind(base_ref)
            .bind(base_sha)
            .bind(head_repo_id)
            .bind(head_ref)
            .bind(head_sha)
            .bind(draft)
            .execute(&mut *tx)
            .await
            .map_err(|e| format!("insert pull failed: {e}"))?;
            tx.commit()
                .await
                .map_err(|e| format!("commit pull insert transaction failed: {e}"))?;
        }
        DbPool::MySql(p) => {
            let mut tx = p
                .begin()
                .await
                .map_err(|e| format!("begin pull insert transaction failed: {e}"))?;
            lock_repo_merge_gate_mysql(&mut tx, repo_id).await?;
            sqlx::query(
                "INSERT INTO pull_requests (
                  id, repo_id, number, title, body, author_id, base_ref, base_sha,
                  head_repo_id, head_ref, head_sha, draft
                ) VALUES (?,?,?,?,?,?,?,?,?,?,?,?)",
            )
            .bind(id)
            .bind(repo_id)
            .bind(number)
            .bind(title)
            .bind(body)
            .bind(author_id)
            .bind(base_ref)
            .bind(base_sha)
            .bind(head_repo_id)
            .bind(head_ref)
            .bind(head_sha)
            .bind(draft_i)
            .execute(&mut *tx)
            .await
            .map_err(|e| format!("insert pull failed: {e}"))?;
            tx.commit()
                .await
                .map_err(|e| format!("commit pull insert transaction failed: {e}"))?;
        }
        DbPool::Sqlite(p) => {
            let mut tx = p
                .begin()
                .await
                .map_err(|e| format!("begin pull insert transaction failed: {e}"))?;
            lock_repo_merge_gate_sqlite(&mut tx, repo_id).await?;
            sqlx::query(
                "INSERT INTO pull_requests (
                  id, repo_id, number, title, body, author_id, base_ref, base_sha,
                  head_repo_id, head_ref, head_sha, draft
                ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
            )
            .bind(id)
            .bind(repo_id)
            .bind(number)
            .bind(title)
            .bind(body)
            .bind(author_id)
            .bind(base_ref)
            .bind(base_sha)
            .bind(head_repo_id)
            .bind(head_ref)
            .bind(head_sha)
            .bind(draft_i)
            .execute(&mut *tx)
            .await
            .map_err(|e| format!("insert pull failed: {e}"))?;
            tx.commit()
                .await
                .map_err(|e| format!("commit pull insert transaction failed: {e}"))?;
        }
    }
    find_by_repo_and_number(pool, repo_id, number)
        .await?
        .ok_or_else(|| "insert pull failed: row missing after insert".into())
}

/// Id lookup — used by project-card enrichment and other cross-entity joins
/// that only hold the row id.
pub async fn find_by_id(pool: &DbPool, id: &str) -> Result<Option<PullRow>, String> {
    let sql = format!("SELECT {PULL_COLS_PG} FROM pull_requests WHERE id = $1");
    match pool {
        DbPool::Postgres(p) => {
            let row = sqlx::query(sqlx::AssertSqlSafe(&*sql))
                .bind(id)
                .fetch_optional(p)
                .await
                .map_err(|e| format!("find pull failed: {e}"))?;
            Ok(match row {
                Some(r) => Some(map_pull!(&r)),
                None => None,
            })
        }
        DbPool::MySql(p) => {
            let row = sqlx::query(sqlx::AssertSqlSafe(format!(
                "SELECT {PULL_COLS_MYSQL} FROM pull_requests WHERE id = ?"
            )))
            .bind(id)
            .fetch_optional(p)
            .await
            .map_err(|e| format!("find pull failed: {e}"))?;
            Ok(match row {
                Some(r) => Some(map_pull!(&r)),
                None => None,
            })
        }
        DbPool::Sqlite(p) => {
            let row = sqlx::query(sqlx::AssertSqlSafe(format!(
                "SELECT {PULL_COLS} FROM pull_requests WHERE id = ?1"
            )))
            .bind(id)
            .fetch_optional(p)
            .await
            .map_err(|e| format!("find pull failed: {e}"))?;
            Ok(match row {
                Some(r) => Some(map_pull!(&r)),
                None => None,
            })
        }
    }
}

pub async fn find_by_repo_and_number(
    pool: &DbPool,
    repo_id: &str,
    number: i64,
) -> Result<Option<PullRow>, String> {
    let sql =
        format!("SELECT {PULL_COLS_PG} FROM pull_requests WHERE repo_id = $1 AND number = $2");
    match pool {
        DbPool::Postgres(p) => {
            let row = sqlx::query(sqlx::AssertSqlSafe(&*sql))
                .bind(repo_id)
                .bind(number)
                .fetch_optional(p)
                .await
                .map_err(|e| format!("find pull failed: {e}"))?;
            Ok(match row {
                Some(r) => Some(map_pull!(&r)),
                None => None,
            })
        }
        DbPool::MySql(p) => {
            let row = sqlx::query(sqlx::AssertSqlSafe(format!(
                "SELECT {PULL_COLS_MYSQL} FROM pull_requests WHERE repo_id = ? AND number = ?"
            )))
            .bind(repo_id)
            .bind(number)
            .fetch_optional(p)
            .await
            .map_err(|e| format!("find pull failed: {e}"))?;
            Ok(match row {
                Some(r) => Some(map_pull!(&r)),
                None => None,
            })
        }
        DbPool::Sqlite(p) => {
            let row = sqlx::query(sqlx::AssertSqlSafe(format!(
                "SELECT {PULL_COLS} FROM pull_requests WHERE repo_id = ?1 AND number = ?2"
            )))
            .bind(repo_id)
            .bind(number)
            .fetch_optional(p)
            .await
            .map_err(|e| format!("find pull failed: {e}"))?;
            Ok(match row {
                Some(r) => Some(map_pull!(&r)),
                None => None,
            })
        }
    }
}

pub async fn list_by_repo(
    pool: &DbPool,
    repo_id: &str,
    state: Option<&str>,
    offset: u32,
    limit: u32,
) -> Result<(Vec<PullRow>, i64), String> {
    let limit = limit.clamp(1, 100);
    match pool {
        DbPool::Sqlite(p) => {
            let (rows, total) = if let Some(st) = state.filter(|s| *s != "all") {
                let total: i64 = sqlx::query_scalar(
                    "SELECT COUNT(*) FROM pull_requests WHERE repo_id = ?1 AND state = ?2",
                )
                .bind(repo_id)
                .bind(st)
                .fetch_one(p)
                .await
                .map_err(|e| format!("count pulls failed: {e}"))?;
                let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
                    "SELECT {PULL_COLS} FROM pull_requests WHERE repo_id = ?1 AND state = ?2
                     ORDER BY updated_at DESC LIMIT ?3 OFFSET ?4"
                )))
                .bind(repo_id)
                .bind(st)
                .bind(limit as i64)
                .bind(offset as i64)
                .fetch_all(p)
                .await
                .map_err(|e| format!("list pulls failed: {e}"))?;
                (rows, total)
            } else {
                let total: i64 =
                    sqlx::query_scalar("SELECT COUNT(*) FROM pull_requests WHERE repo_id = ?1")
                        .bind(repo_id)
                        .fetch_one(p)
                        .await
                        .map_err(|e| format!("count pulls failed: {e}"))?;
                let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
                    "SELECT {PULL_COLS} FROM pull_requests WHERE repo_id = ?1
                     ORDER BY updated_at DESC LIMIT ?2 OFFSET ?3"
                )))
                .bind(repo_id)
                .bind(limit as i64)
                .bind(offset as i64)
                .fetch_all(p)
                .await
                .map_err(|e| format!("list pulls failed: {e}"))?;
                (rows, total)
            };
            let mut out = Vec::with_capacity(rows.len());
            for r in rows {
                out.push(map_pull!(&r));
            }
            Ok((out, total))
        }
        DbPool::Postgres(p) => {
            let (rows, total) = if let Some(st) = state.filter(|s| *s != "all") {
                let total: i64 = sqlx::query_scalar(
                    "SELECT COUNT(*) FROM pull_requests WHERE repo_id = $1 AND state = $2",
                )
                .bind(repo_id)
                .bind(st)
                .fetch_one(p)
                .await
                .map_err(|e| format!("count pulls failed: {e}"))?;
                let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
                    "SELECT {PULL_COLS_PG} FROM pull_requests WHERE repo_id = $1 AND state = $2
                     ORDER BY updated_at DESC LIMIT $3 OFFSET $4"
                )))
                .bind(repo_id)
                .bind(st)
                .bind(limit as i64)
                .bind(offset as i64)
                .fetch_all(p)
                .await
                .map_err(|e| format!("list pulls failed: {e}"))?;
                (rows, total)
            } else {
                let total: i64 =
                    sqlx::query_scalar("SELECT COUNT(*) FROM pull_requests WHERE repo_id = $1")
                        .bind(repo_id)
                        .fetch_one(p)
                        .await
                        .map_err(|e| format!("count pulls failed: {e}"))?;
                let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
                    "SELECT {PULL_COLS_PG} FROM pull_requests WHERE repo_id = $1
                     ORDER BY updated_at DESC LIMIT $2 OFFSET $3"
                )))
                .bind(repo_id)
                .bind(limit as i64)
                .bind(offset as i64)
                .fetch_all(p)
                .await
                .map_err(|e| format!("list pulls failed: {e}"))?;
                (rows, total)
            };
            let mut out = Vec::with_capacity(rows.len());
            for r in rows {
                out.push(map_pull!(&r));
            }
            Ok((out, total))
        }
        DbPool::MySql(p) => {
            let (rows, total) = if let Some(st) = state.filter(|s| *s != "all") {
                let total: i64 = sqlx::query_scalar(
                    "SELECT COUNT(*) FROM pull_requests WHERE repo_id = ? AND state = ?",
                )
                .bind(repo_id)
                .bind(st)
                .fetch_one(p)
                .await
                .map_err(|e| format!("count pulls failed: {e}"))?;
                let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
                    "SELECT {PULL_COLS_MYSQL} FROM pull_requests WHERE repo_id = ? AND state = ?
                     ORDER BY updated_at DESC LIMIT ? OFFSET ?"
                )))
                .bind(repo_id)
                .bind(st)
                .bind(limit)
                .bind(offset)
                .fetch_all(p)
                .await
                .map_err(|e| format!("list pulls failed: {e}"))?;
                (rows, total)
            } else {
                let total: i64 =
                    sqlx::query_scalar("SELECT COUNT(*) FROM pull_requests WHERE repo_id = ?")
                        .bind(repo_id)
                        .fetch_one(p)
                        .await
                        .map_err(|e| format!("count pulls failed: {e}"))?;
                let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
                    "SELECT {PULL_COLS_MYSQL} FROM pull_requests WHERE repo_id = ?
                     ORDER BY updated_at DESC LIMIT ? OFFSET ?"
                )))
                .bind(repo_id)
                .bind(limit)
                .bind(offset)
                .fetch_all(p)
                .await
                .map_err(|e| format!("list pulls failed: {e}"))?;
                (rows, total)
            };
            let mut out = Vec::with_capacity(rows.len());
            for r in rows {
                out.push(map_pull!(&r));
            }
            Ok((out, total))
        }
    }
}

/// Search filters for pull_requests title/body (D-SRCH-10 / D-SRCH-12).
#[derive(Debug, Clone, Default)]
pub struct PullSearchFilters<'a> {
    /// `open` | `closed` | `all` (empty → all for search).
    pub state: &'a str,
    pub author_id: Option<&'a str>,
    pub q: Option<&'a str>,
    pub offset: u32,
    pub limit: u32,
}

fn pull_like_pattern(q: &str) -> String {
    format!("%{q}%")
}

pub async fn list_open_by_head_repo_ref(
    pool: &DbPool,
    head_repo_id: &str,
    head_ref: &str,
) -> Result<Vec<PullRow>, String> {
    match pool {
        DbPool::Sqlite(p) => {
            let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
                "SELECT {PULL_COLS} FROM pull_requests
                 WHERE head_repo_id = ?1 AND head_ref = ?2 AND state = 'open'
                 ORDER BY updated_at DESC, id DESC"
            )))
            .bind(head_repo_id)
            .bind(head_ref)
            .fetch_all(p)
            .await
            .map_err(|e| format!("list open pulls by head branch failed: {e}"))?;
            let mut out = Vec::with_capacity(rows.len());
            for row in &rows {
                out.push(map_pull!(row));
            }
            Ok(out)
        }
        DbPool::Postgres(p) => {
            let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
                "SELECT {PULL_COLS_PG} FROM pull_requests
                 WHERE head_repo_id = $1 AND head_ref = $2 AND state = 'open'
                 ORDER BY updated_at DESC, id DESC"
            )))
            .bind(head_repo_id)
            .bind(head_ref)
            .fetch_all(p)
            .await
            .map_err(|e| format!("list open pulls by head branch failed: {e}"))?;
            let mut out = Vec::with_capacity(rows.len());
            for row in &rows {
                out.push(map_pull!(row));
            }
            Ok(out)
        }
        DbPool::MySql(p) => {
            let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
                "SELECT {PULL_COLS_MYSQL} FROM pull_requests
                 WHERE head_repo_id = ? AND BINARY head_ref = BINARY ? AND state = 'open'
                 ORDER BY updated_at DESC, id DESC"
            )))
            .bind(head_repo_id)
            .bind(head_ref)
            .fetch_all(p)
            .await
            .map_err(|e| format!("list open pulls by head branch failed: {e}"))?;
            let mut out = Vec::with_capacity(rows.len());
            for row in &rows {
                out.push(map_pull!(row));
            }
            Ok(out)
        }
    }
}

/// Open-PR count for repo chrome badges (cheap COUNT, no filters).
pub async fn count_open_pulls_for_repo(pool: &DbPool, repo_id: &str) -> Result<i64, String> {
    match pool {
        DbPool::Postgres(p) => sqlx::query_scalar(
            "SELECT COUNT(*) FROM pull_requests WHERE repo_id = $1 AND state = 'open'",
        )
        .bind(repo_id)
        .fetch_one(p)
        .await
        .map_err(|e| format!("count open pulls failed: {e}")),
        DbPool::MySql(p) => sqlx::query_scalar(
            "SELECT COUNT(*) FROM pull_requests WHERE repo_id = ? AND state = 'open'",
        )
        .bind(repo_id)
        .fetch_one(p)
        .await
        .map_err(|e| format!("count open pulls failed: {e}")),
        DbPool::Sqlite(p) => sqlx::query_scalar(
            "SELECT COUNT(*) FROM pull_requests WHERE repo_id = ?1 AND state = 'open'",
        )
        .bind(repo_id)
        .fetch_one(p)
        .await
        .map_err(|e| format!("count open pulls failed: {e}")),
    }
}

// --- Pinned pull requests (COL-04) ------------------------------------------

/// Sentinel `Err` from [`pin_pull`] when the repo is at its pin cap —
/// handlers map it to `pull.too_many_pins`.
pub const PULL_TOO_MANY_PINS: &str = "pull.too_many_pins";

/// Pinned PRs for a repo in display order (any state — a closed/merged pin
/// stays pinned).
pub async fn list_pinned_pulls(pool: &DbPool, repo_id: &str) -> Result<Vec<PullRow>, String> {
    match pool {
        DbPool::Postgres(p) => {
            let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
                "SELECT {PULL_COLS_PG} FROM pull_requests WHERE repo_id = $1 AND pinned_position IS NOT NULL ORDER BY pinned_position"
            )))
            .bind(repo_id)
            .fetch_all(p)
            .await
            .map_err(|e| format!("list pinned pulls failed: {e}"))?;
            let mut out = Vec::with_capacity(rows.len());
            for r in &rows {
                out.push(map_pull!(r));
            }
            Ok(out)
        }
        DbPool::MySql(p) => {
            let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
                "SELECT {PULL_COLS_MYSQL} FROM pull_requests WHERE repo_id = ? AND pinned_position IS NOT NULL ORDER BY pinned_position"
            )))
            .bind(repo_id)
            .fetch_all(p)
            .await
            .map_err(|e| format!("list pinned pulls failed: {e}"))?;
            let mut out = Vec::with_capacity(rows.len());
            for r in &rows {
                out.push(map_pull!(r));
            }
            Ok(out)
        }
        DbPool::Sqlite(p) => {
            let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
                "SELECT {PULL_COLS} FROM pull_requests WHERE repo_id = ?1 AND pinned_position IS NOT NULL ORDER BY pinned_position"
            )))
            .bind(repo_id)
            .fetch_all(p)
            .await
            .map_err(|e| format!("list pinned pulls failed: {e}"))?;
            let mut out = Vec::with_capacity(rows.len());
            for r in &rows {
                out.push(map_pull!(r));
            }
            Ok(out)
        }
    }
}

/// Pin `pull_id` at the end of the repo's pin list. No-op when already
/// pinned; `Err(PULL_TOO_MANY_PINS)` when `max_pins` are taken. The count
/// check + max-position write happen in one transaction so concurrent pins
/// can't overshoot the cap.
pub async fn pin_pull(
    pool: &DbPool,
    repo_id: &str,
    pull_id: &str,
    max_pins: i64,
) -> Result<(), String> {
    match pool {
        DbPool::Postgres(p) => {
            let mut tx = p.begin().await.map_err(|e| e.to_string())?;
            sqlx::query("SELECT id FROM repositories WHERE id = $1 FOR UPDATE")
                .bind(repo_id)
                .execute(&mut *tx)
                .await
                .map_err(|e| format!("pin pull repo lock failed: {e}"))?;
            let (count, next): (i64, i64) = sqlx::query_as(
                "SELECT COUNT(*), COALESCE(MAX(pinned_position) + 1, 0)::bigint FROM pull_requests WHERE repo_id = $1 AND pinned_position IS NOT NULL",
            )
            .bind(repo_id)
            .fetch_one(&mut *tx)
            .await
            .map_err(|e| format!("pin pull count failed: {e}"))?;
            if count >= max_pins {
                return Err(PULL_TOO_MANY_PINS.into());
            }
            sqlx::query(
                "UPDATE pull_requests SET pinned_position = $2 WHERE id = $1 AND repo_id = $3 AND pinned_position IS NULL",
            )
            .bind(pull_id)
            .bind(next)
            .bind(repo_id)
            .execute(&mut *tx)
            .await
            .map_err(|e| format!("pin pull failed: {e}"))?;
            tx.commit().await.map_err(|e| e.to_string())
        }
        DbPool::MySql(p) => {
            let mut tx = p.begin().await.map_err(|e| e.to_string())?;
            sqlx::query("SELECT id FROM repositories WHERE id = ? FOR UPDATE")
                .bind(repo_id)
                .execute(&mut *tx)
                .await
                .map_err(|e| format!("pin pull repo lock failed: {e}"))?;
            let (count, next): (i64, i64) = sqlx::query_as(
                "SELECT COUNT(*), COALESCE(MAX(pinned_position) + 1, 0) FROM pull_requests WHERE repo_id = ? AND pinned_position IS NOT NULL",
            )
            .bind(repo_id)
            .fetch_one(&mut *tx)
            .await
            .map_err(|e| format!("pin pull count failed: {e}"))?;
            if count >= max_pins {
                return Err(PULL_TOO_MANY_PINS.into());
            }
            sqlx::query(
                "UPDATE pull_requests SET pinned_position = ? WHERE id = ? AND repo_id = ? AND pinned_position IS NULL",
            )
            .bind(next)
            .bind(pull_id)
            .bind(repo_id)
            .execute(&mut *tx)
            .await
            .map_err(|e| format!("pin pull failed: {e}"))?;
            tx.commit().await.map_err(|e| e.to_string())
        }
        DbPool::Sqlite(p) => {
            let mut tx = p.begin().await.map_err(|e| e.to_string())?;
            let (count, next): (i64, i64) = sqlx::query_as(
                "SELECT COUNT(*), COALESCE(MAX(pinned_position) + 1, 0) FROM pull_requests WHERE repo_id = ?1 AND pinned_position IS NOT NULL",
            )
            .bind(repo_id)
            .fetch_one(&mut *tx)
            .await
            .map_err(|e| format!("pin pull count failed: {e}"))?;
            if count >= max_pins {
                return Err(PULL_TOO_MANY_PINS.into());
            }
            sqlx::query(
                "UPDATE pull_requests SET pinned_position = ?2 WHERE id = ?1 AND repo_id = ?3 AND pinned_position IS NULL",
            )
            .bind(pull_id)
            .bind(next)
            .bind(repo_id)
            .execute(&mut *tx)
            .await
            .map_err(|e| format!("pin pull failed: {e}"))?;
            tx.commit().await.map_err(|e| e.to_string())
        }
    }
}

/// Unpin `pull_id` and renumber the survivors so positions stay contiguous
/// (0-based, ordered) — one transaction, no partial renumber visible.
pub async fn unpin_pull(pool: &DbPool, repo_id: &str, pull_id: &str) -> Result<(), String> {
    match pool {
        DbPool::Postgres(p) => {
            let mut tx = p.begin().await.map_err(|e| e.to_string())?;
            sqlx::query("SELECT id FROM repositories WHERE id = $1 FOR UPDATE")
                .bind(repo_id)
                .execute(&mut *tx)
                .await
                .map_err(|e| format!("unpin pull repo lock failed: {e}"))?;
            sqlx::query(
                "UPDATE pull_requests SET pinned_position = NULL WHERE id = $1 AND repo_id = $2",
            )
            .bind(pull_id)
            .bind(repo_id)
            .execute(&mut *tx)
            .await
            .map_err(|e| format!("unpin pull failed: {e}"))?;
            let ids: Vec<String> = sqlx::query_scalar(
                "SELECT id FROM pull_requests WHERE repo_id = $1 AND pinned_position IS NOT NULL ORDER BY pinned_position",
            )
            .bind(repo_id)
            .fetch_all(&mut *tx)
            .await
            .map_err(|e| format!("unpin pull renumber failed: {e}"))?;
            for (pos, id) in ids.iter().enumerate() {
                sqlx::query("UPDATE pull_requests SET pinned_position = $1 WHERE id = $2")
                    .bind(pos as i64)
                    .bind(id)
                    .execute(&mut *tx)
                    .await
                    .map_err(|e| format!("unpin pull renumber failed: {e}"))?;
            }
            tx.commit().await.map_err(|e| e.to_string())
        }
        DbPool::MySql(p) => {
            let mut tx = p.begin().await.map_err(|e| e.to_string())?;
            sqlx::query("SELECT id FROM repositories WHERE id = ? FOR UPDATE")
                .bind(repo_id)
                .execute(&mut *tx)
                .await
                .map_err(|e| format!("unpin pull repo lock failed: {e}"))?;
            sqlx::query(
                "UPDATE pull_requests SET pinned_position = NULL WHERE id = ? AND repo_id = ?",
            )
            .bind(pull_id)
            .bind(repo_id)
            .execute(&mut *tx)
            .await
            .map_err(|e| format!("unpin pull failed: {e}"))?;
            let ids: Vec<String> = sqlx::query_scalar(
                "SELECT id FROM pull_requests WHERE repo_id = ? AND pinned_position IS NOT NULL ORDER BY pinned_position",
            )
            .bind(repo_id)
            .fetch_all(&mut *tx)
            .await
            .map_err(|e| format!("unpin pull renumber failed: {e}"))?;
            for (pos, id) in ids.iter().enumerate() {
                sqlx::query("UPDATE pull_requests SET pinned_position = ? WHERE id = ?")
                    .bind(pos as i64)
                    .bind(id)
                    .execute(&mut *tx)
                    .await
                    .map_err(|e| format!("unpin pull renumber failed: {e}"))?;
            }
            tx.commit().await.map_err(|e| e.to_string())
        }
        DbPool::Sqlite(p) => {
            let mut tx = p.begin().await.map_err(|e| e.to_string())?;
            sqlx::query(
                "UPDATE pull_requests SET pinned_position = NULL WHERE id = ?1 AND repo_id = ?2",
            )
            .bind(pull_id)
            .bind(repo_id)
            .execute(&mut *tx)
            .await
            .map_err(|e| format!("unpin pull failed: {e}"))?;
            let ids: Vec<String> = sqlx::query_scalar(
                "SELECT id FROM pull_requests WHERE repo_id = ?1 AND pinned_position IS NOT NULL ORDER BY pinned_position",
            )
            .bind(repo_id)
            .fetch_all(&mut *tx)
            .await
            .map_err(|e| format!("unpin pull renumber failed: {e}"))?;
            for (pos, id) in ids.iter().enumerate() {
                sqlx::query("UPDATE pull_requests SET pinned_position = ?1 WHERE id = ?2")
                    .bind(pos as i64)
                    .bind(id)
                    .execute(&mut *tx)
                    .await
                    .map_err(|e| format!("unpin pull renumber failed: {e}"))?;
            }
            tx.commit().await.map_err(|e| e.to_string())
        }
    }
}

fn normalize_pull_search_state(state: &str) -> Option<&'static str> {
    match state.trim() {
        "open" => Some("open"),
        "closed" => Some("closed"),
        "" | "all" => None,
        _ => None,
    }
}

/// Title/body substring search over `pull_requests` only (never issues — D-SRCH-11).
pub async fn search_by_repo(
    pool: &DbPool,
    repo_id: &str,
    filters: PullSearchFilters<'_>,
) -> Result<(Vec<PullRow>, i64), String> {
    let limit = filters.limit.clamp(1, 100);
    let offset = filters.offset;
    let state = normalize_pull_search_state(filters.state);
    let author_id = filters.author_id.filter(|s| !s.is_empty());
    let q = filters
        .q
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(pull_like_pattern);

    match pool {
        DbPool::Sqlite(p) => {
            let total: i64 = sqlx::query_scalar(
                r#"SELECT COUNT(*) FROM pull_requests
WHERE repo_id = ?1
  AND (?2 IS NULL OR state = ?2)
  AND (?3 IS NULL OR author_id = ?3)
  AND (?4 IS NULL OR title LIKE ?4 COLLATE NOCASE OR body LIKE ?4 COLLATE NOCASE)"#,
            )
            .bind(repo_id)
            .bind(state)
            .bind(author_id)
            .bind(q.as_deref())
            .fetch_one(p)
            .await
            .map_err(|e| format!("count pull search failed: {e}"))?;
            let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
                r#"SELECT {PULL_COLS} FROM pull_requests
WHERE repo_id = ?1
  AND (?2 IS NULL OR state = ?2)
  AND (?3 IS NULL OR author_id = ?3)
  AND (?4 IS NULL OR title LIKE ?4 COLLATE NOCASE OR body LIKE ?4 COLLATE NOCASE)
ORDER BY updated_at DESC LIMIT ?5 OFFSET ?6"#
            )))
            .bind(repo_id)
            .bind(state)
            .bind(author_id)
            .bind(q.as_deref())
            .bind(limit as i64)
            .bind(offset as i64)
            .fetch_all(p)
            .await
            .map_err(|e| format!("search pulls failed: {e}"))?;
            let mut out = Vec::with_capacity(rows.len());
            for r in rows {
                out.push(map_pull!(&r));
            }
            Ok((out, total))
        }
        DbPool::Postgres(p) => {
            let total: i64 = sqlx::query_scalar(
                r#"SELECT COUNT(*)::bigint FROM pull_requests
WHERE repo_id = $1
  AND ($2::text IS NULL OR state = $2)
  AND ($3::text IS NULL OR author_id = $3)
  AND ($4::text IS NULL OR title ILIKE $4 OR body ILIKE $4)"#,
            )
            .bind(repo_id)
            .bind(state)
            .bind(author_id)
            .bind(q.as_deref())
            .fetch_one(p)
            .await
            .map_err(|e| format!("count pull search failed: {e}"))?;
            let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
                r#"SELECT {PULL_COLS_PG} FROM pull_requests
WHERE repo_id = $1
  AND ($2::text IS NULL OR state = $2)
  AND ($3::text IS NULL OR author_id = $3)
  AND ($4::text IS NULL OR title ILIKE $4 OR body ILIKE $4)
ORDER BY updated_at DESC LIMIT $5 OFFSET $6"#
            )))
            .bind(repo_id)
            .bind(state)
            .bind(author_id)
            .bind(q.as_deref())
            .bind(limit as i64)
            .bind(offset as i64)
            .fetch_all(p)
            .await
            .map_err(|e| format!("search pulls failed: {e}"))?;
            let mut out = Vec::with_capacity(rows.len());
            for r in rows {
                out.push(map_pull!(&r));
            }
            Ok((out, total))
        }
        DbPool::MySql(p) => {
            let total: i64 = sqlx::query_scalar(
                r#"SELECT COUNT(*) FROM pull_requests
WHERE repo_id = ?
  AND (? IS NULL OR state = ?)
  AND (? IS NULL OR author_id = ?)
  AND (? IS NULL OR title LIKE ? OR body LIKE ?)"#,
            )
            .bind(repo_id)
            .bind(state)
            .bind(state)
            .bind(author_id)
            .bind(author_id)
            .bind(q.as_deref())
            .bind(q.as_deref())
            .bind(q.as_deref())
            .fetch_one(p)
            .await
            .map_err(|e| format!("count pull search failed: {e}"))?;
            let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
                r#"SELECT {PULL_COLS_MYSQL} FROM pull_requests
WHERE repo_id = ?
  AND (? IS NULL OR state = ?)
  AND (? IS NULL OR author_id = ?)
  AND (? IS NULL OR title LIKE ? OR body LIKE ?)
ORDER BY updated_at DESC LIMIT ? OFFSET ?"#
            )))
            .bind(repo_id)
            .bind(state)
            .bind(state)
            .bind(author_id)
            .bind(author_id)
            .bind(q.as_deref())
            .bind(q.as_deref())
            .bind(q.as_deref())
            .bind(limit)
            .bind(offset)
            .fetch_all(p)
            .await
            .map_err(|e| format!("search pulls failed: {e}"))?;
            let mut out = Vec::with_capacity(rows.len());
            for r in rows {
                out.push(map_pull!(&r));
            }
            Ok((out, total))
        }
    }
}

pub async fn set_state(
    pool: &DbPool,
    id: &str,
    state: &str,
    closed_at: Option<&str>,
    closed_by: Option<&str>,
) -> Result<bool, String> {
    let affected = match pool {
        DbPool::Sqlite(p) => {
            sqlx::query(
                "UPDATE pull_requests SET state = ?1, closed_at = ?2, closed_by = ?3,
                 updated_at = strftime('%Y-%m-%d %H:%M:%S','now')
                 WHERE id = ?4 AND state = 'closed'",
            )
            .bind(state)
            .bind(closed_at)
            .bind(closed_by)
            .bind(id)
            .execute(p)
            .await
            .map_err(|e| format!("set pull state failed: {e}"))?
            .rows_affected()
        }
        DbPool::Postgres(p) => {
            sqlx::query(
                "UPDATE pull_requests SET state = $1, closed_at = $2::timestamptz, closed_by = $3,
                 updated_at = now() WHERE id = $4 AND state = 'closed'",
            )
            .bind(state)
            .bind(closed_at)
            .bind(closed_by)
            .bind(id)
            .execute(p)
            .await
            .map_err(|e| format!("set pull state failed: {e}"))?
            .rows_affected()
        }
        DbPool::MySql(p) => {
            sqlx::query(
                "UPDATE pull_requests SET state = ?, \
                 closed_at = STR_TO_DATE(REPLACE(REPLACE(?, 'T', ' '), 'Z', ''), '%Y-%m-%d %H:%i:%s'), \
                 closed_by = ?, updated_at = CURRENT_TIMESTAMP WHERE id = ? AND state = 'closed'",
            )
            .bind(state)
            .bind(closed_at)
            .bind(closed_by)
            .bind(id)
            .execute(p)
            .await
            .map_err(|e| format!("set pull state failed: {e}"))?
            .rows_affected()
        }
    };
    Ok(affected > 0)
}

pub async fn close_and_clear_auto_merge(
    pool: &DbPool,
    id: &str,
    closed_at: &str,
    closed_by: &str,
) -> Result<bool, String> {
    let affected = match pool {
        DbPool::Sqlite(p) => {
            let mut tx = p
                .begin()
                .await
                .map_err(|e| format!("begin close pull failed: {e}"))?;
            lock_pull_merge_gate_sqlite(&mut tx, id).await?;
            let affected = sqlx::query(
                "UPDATE pull_requests SET state = 'closed', closed_at = ?2, closed_by = ?3,
                 auto_merge_method = NULL, auto_merge_set_by = NULL,
                 auto_merge_commit_title = NULL, auto_merge_commit_message = NULL,
                 updated_at = strftime('%Y-%m-%d %H:%M:%S','now')
                 WHERE id = ?1 AND state = 'open' AND merge_claim_id IS NULL",
            )
            .bind(id)
            .bind(closed_at)
            .bind(closed_by)
            .execute(&mut *tx)
            .await
            .map_err(|e| format!("close pull failed: {e}"))?
            .rows_affected();
            tx.commit()
                .await
                .map_err(|e| format!("commit close pull failed: {e}"))?;
            affected
        }
        DbPool::Postgres(p) => {
            let mut tx = p
                .begin()
                .await
                .map_err(|e| format!("begin close pull failed: {e}"))?;
            lock_pull_merge_gate_postgres(&mut tx, id).await?;
            let affected = sqlx::query(
                "UPDATE pull_requests SET state = 'closed', closed_at = $2::timestamptz, closed_by = $3,
                 auto_merge_method = NULL, auto_merge_set_by = NULL,
                 auto_merge_commit_title = NULL, auto_merge_commit_message = NULL,
                 updated_at = now() WHERE id = $1 AND state = 'open' AND merge_claim_id IS NULL",
            )
            .bind(id)
            .bind(closed_at)
            .bind(closed_by)
            .execute(&mut *tx)
            .await
            .map_err(|e| format!("close pull failed: {e}"))?
            .rows_affected();
            tx.commit()
                .await
                .map_err(|e| format!("commit close pull failed: {e}"))?;
            affected
        }
        DbPool::MySql(p) => {
            let mut tx = p
                .begin()
                .await
                .map_err(|e| format!("begin close pull failed: {e}"))?;
            lock_pull_merge_gate_mysql(&mut tx, id).await?;
            let affected = sqlx::query(
                "UPDATE pull_requests SET state = 'closed',
                 closed_at = STR_TO_DATE(REPLACE(REPLACE(?, 'T', ' '), 'Z', ''), '%Y-%m-%d %H:%i:%s'),
                 closed_by = ?, auto_merge_method = NULL, auto_merge_set_by = NULL,
                 auto_merge_commit_title = NULL, auto_merge_commit_message = NULL,
                 updated_at = CURRENT_TIMESTAMP WHERE id = ? AND state = 'open' AND merge_claim_id IS NULL",
            )
            .bind(closed_at)
            .bind(closed_by)
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(|e| format!("close pull failed: {e}"))?
            .rows_affected();
            tx.commit()
                .await
                .map_err(|e| format!("commit close pull failed: {e}"))?;
            affected
        }
    };
    Ok(affected > 0)
}

pub async fn get_merge_settings(
    pool: &DbPool,
    repo_id: &str,
) -> Result<RepoMergeSettingsRow, String> {
    match pool {
        DbPool::Sqlite(p) => {
            let row = sqlx::query(
                "SELECT allow_merge_commit, allow_squash_merge, allow_rebase_merge, allow_auto_merge
                 FROM repositories WHERE id = ?1",
            )
            .bind(repo_id)
            .fetch_one(p)
            .await
            .map_err(|e| format!("get merge settings failed: {e}"))?;
            Ok(RepoMergeSettingsRow {
                allow_merge_commit: flag_col!(row, "allow_merge_commit"),
                allow_squash_merge: flag_col!(row, "allow_squash_merge"),
                allow_rebase_merge: flag_col!(row, "allow_rebase_merge"),
                allow_auto_merge: flag_col!(row, "allow_auto_merge"),
            })
        }
        DbPool::Postgres(p) => {
            let row = sqlx::query(
                "SELECT allow_merge_commit, allow_squash_merge, allow_rebase_merge, allow_auto_merge
                 FROM repositories WHERE id = $1",
            )
            .bind(repo_id)
            .fetch_one(p)
            .await
            .map_err(|e| format!("get merge settings failed: {e}"))?;
            Ok(RepoMergeSettingsRow {
                allow_merge_commit: row
                    .try_get("allow_merge_commit")
                    .map_err(|e| format!("merge settings: {e}"))?,
                allow_squash_merge: row
                    .try_get("allow_squash_merge")
                    .map_err(|e| format!("merge settings: {e}"))?,
                allow_rebase_merge: row
                    .try_get("allow_rebase_merge")
                    .map_err(|e| format!("merge settings: {e}"))?,
                allow_auto_merge: row
                    .try_get("allow_auto_merge")
                    .map_err(|e| format!("merge settings: {e}"))?,
            })
        }
        DbPool::MySql(p) => {
            let row = sqlx::query(
                "SELECT allow_merge_commit, allow_squash_merge, allow_rebase_merge, allow_auto_merge
                 FROM repositories WHERE id = ?",
            )
            .bind(repo_id)
            .fetch_one(p)
            .await
            .map_err(|e| format!("get merge settings failed: {e}"))?;
            Ok(RepoMergeSettingsRow {
                allow_merge_commit: flag_col!(row, "allow_merge_commit"),
                allow_squash_merge: flag_col!(row, "allow_squash_merge"),
                allow_rebase_merge: flag_col!(row, "allow_rebase_merge"),
                allow_auto_merge: flag_col!(row, "allow_auto_merge"),
            })
        }
    }
}

pub async fn set_merge_settings(
    pool: &DbPool,
    repo_id: &str,
    allow_merge_commit: bool,
    allow_squash_merge: bool,
    allow_rebase_merge: bool,
    allow_auto_merge: bool,
) -> Result<(), String> {
    let a = if allow_merge_commit { 1 } else { 0 };
    let b = if allow_squash_merge { 1 } else { 0 };
    let c = if allow_rebase_merge { 1 } else { 0 };
    let d = if allow_auto_merge { 1 } else { 0 };
    match pool {
        DbPool::Sqlite(p) => {
            sqlx::query(
                "UPDATE repositories SET allow_merge_commit = ?1, allow_squash_merge = ?2,
                 allow_rebase_merge = ?3, allow_auto_merge = ?4 WHERE id = ?5",
            )
            .bind(a)
            .bind(b)
            .bind(c)
            .bind(d)
            .bind(repo_id)
            .execute(p)
            .await
            .map_err(|e| format!("set merge settings failed: {e}"))?;
        }
        DbPool::Postgres(p) => {
            sqlx::query(
                "UPDATE repositories SET allow_merge_commit = $1, allow_squash_merge = $2,
                 allow_rebase_merge = $3, allow_auto_merge = $4 WHERE id = $5",
            )
            .bind(allow_merge_commit)
            .bind(allow_squash_merge)
            .bind(allow_rebase_merge)
            .bind(allow_auto_merge)
            .bind(repo_id)
            .execute(p)
            .await
            .map_err(|e| format!("set merge settings failed: {e}"))?;
        }
        DbPool::MySql(p) => {
            sqlx::query(
                "UPDATE repositories SET allow_merge_commit = ?, allow_squash_merge = ?,
                 allow_rebase_merge = ?, allow_auto_merge = ? WHERE id = ?",
            )
            .bind(a)
            .bind(b)
            .bind(c)
            .bind(d)
            .bind(repo_id)
            .execute(p)
            .await
            .map_err(|e| format!("set merge settings failed: {e}"))?;
        }
    }
    Ok(())
}

pub async fn patch_merge_settings(
    pool: &DbPool,
    repo_id: &str,
    allow_merge_commit: Option<bool>,
    allow_squash_merge: Option<bool>,
    allow_rebase_merge: Option<bool>,
    allow_auto_merge: Option<bool>,
) -> Result<(), String> {
    let merge = allow_merge_commit.map(i32::from);
    let squash = allow_squash_merge.map(i32::from);
    let rebase = allow_rebase_merge.map(i32::from);
    let auto = allow_auto_merge.map(i32::from);
    match pool {
        DbPool::Sqlite(p) => {
            sqlx::query(
                "UPDATE repositories SET allow_merge_commit = COALESCE(?1, allow_merge_commit),
                 allow_squash_merge = COALESCE(?2, allow_squash_merge),
                 allow_rebase_merge = COALESCE(?3, allow_rebase_merge),
                 allow_auto_merge = COALESCE(?4, allow_auto_merge) WHERE id = ?5",
            )
            .bind(merge)
            .bind(squash)
            .bind(rebase)
            .bind(auto)
            .bind(repo_id)
            .execute(p)
            .await
            .map_err(|e| format!("patch merge settings failed: {e}"))?;
        }
        DbPool::Postgres(p) => {
            sqlx::query(
                "UPDATE repositories SET allow_merge_commit = COALESCE($1, allow_merge_commit),
                 allow_squash_merge = COALESCE($2, allow_squash_merge),
                 allow_rebase_merge = COALESCE($3, allow_rebase_merge),
                 allow_auto_merge = COALESCE($4, allow_auto_merge) WHERE id = $5",
            )
            .bind(allow_merge_commit)
            .bind(allow_squash_merge)
            .bind(allow_rebase_merge)
            .bind(allow_auto_merge)
            .bind(repo_id)
            .execute(p)
            .await
            .map_err(|e| format!("patch merge settings failed: {e}"))?;
        }
        DbPool::MySql(p) => {
            sqlx::query(
                "UPDATE repositories SET allow_merge_commit = COALESCE(?, allow_merge_commit),
                 allow_squash_merge = COALESCE(?, allow_squash_merge),
                 allow_rebase_merge = COALESCE(?, allow_rebase_merge),
                 allow_auto_merge = COALESCE(?, allow_auto_merge) WHERE id = ?",
            )
            .bind(merge)
            .bind(squash)
            .bind(rebase)
            .bind(auto)
            .bind(repo_id)
            .execute(p)
            .await
            .map_err(|e| format!("patch merge settings failed: {e}"))?;
        }
    }
    Ok(())
}

/// Arm auto-merge on a pull (COL-07) — stores the method, the enabling
/// user, and the optional commit title/body GitHub's GraphQL input takes.
#[allow(clippy::too_many_arguments)]
pub async fn set_pull_auto_merge(
    pool: &DbPool,
    id: &str,
    expected_head_sha: &str,
    expected_base_ref: &str,
    method: &str,
    set_by: &str,
    commit_title: Option<&str>,
    commit_message: Option<&str>,
) -> Result<bool, String> {
    let affected = match pool {
        DbPool::Sqlite(p) => sqlx::query(
            "UPDATE pull_requests SET auto_merge_method = ?4, auto_merge_set_by = ?5,
                 auto_merge_commit_title = ?6, auto_merge_commit_message = ?7
                 WHERE id = ?1 AND state = 'open' AND head_sha = ?2 AND base_ref = ?3
                 AND merge_claim_id IS NULL",
        )
        .bind(id)
        .bind(expected_head_sha)
        .bind(expected_base_ref)
        .bind(method)
        .bind(set_by)
        .bind(commit_title)
        .bind(commit_message)
        .execute(p)
        .await
        .map_err(|e| format!("set pull auto_merge failed: {e}"))?
        .rows_affected(),
        DbPool::Postgres(p) => sqlx::query(
            "UPDATE pull_requests SET auto_merge_method = $4, auto_merge_set_by = $5,
                 auto_merge_commit_title = $6, auto_merge_commit_message = $7
                 WHERE id = $1 AND state = 'open' AND head_sha = $2 AND base_ref = $3
                 AND merge_claim_id IS NULL",
        )
        .bind(id)
        .bind(expected_head_sha)
        .bind(expected_base_ref)
        .bind(method)
        .bind(set_by)
        .bind(commit_title)
        .bind(commit_message)
        .execute(p)
        .await
        .map_err(|e| format!("set pull auto_merge failed: {e}"))?
        .rows_affected(),
        DbPool::MySql(p) => sqlx::query(
            "UPDATE pull_requests SET auto_merge_method = ?, auto_merge_set_by = ?,
                 auto_merge_commit_title = ?, auto_merge_commit_message = ?
                 WHERE id = ? AND state = 'open' AND head_sha = ? AND base_ref = ?
                 AND merge_claim_id IS NULL",
        )
        .bind(method)
        .bind(set_by)
        .bind(commit_title)
        .bind(commit_message)
        .bind(id)
        .bind(expected_head_sha)
        .bind(expected_base_ref)
        .execute(p)
        .await
        .map_err(|e| format!("set pull auto_merge failed: {e}"))?
        .rows_affected(),
    };
    Ok(affected > 0)
}

/// Disarm auto-merge — explicit disable, head push, retarget, close.
pub async fn clear_pull_auto_merge(pool: &DbPool, id: &str) -> Result<bool, String> {
    let affected = match pool {
        DbPool::Sqlite(p) => sqlx::query(
            "UPDATE pull_requests SET auto_merge_method = NULL, auto_merge_set_by = NULL,
                 auto_merge_commit_title = NULL, auto_merge_commit_message = NULL
                 WHERE id = ?1 AND auto_merge_method IS NOT NULL AND merge_claim_id IS NULL",
        )
        .bind(id)
        .execute(p)
        .await
        .map_err(|e| format!("clear pull auto_merge failed: {e}"))?
        .rows_affected(),
        DbPool::Postgres(p) => sqlx::query(
            "UPDATE pull_requests SET auto_merge_method = NULL, auto_merge_set_by = NULL,
                 auto_merge_commit_title = NULL, auto_merge_commit_message = NULL
                 WHERE id = $1 AND auto_merge_method IS NOT NULL AND merge_claim_id IS NULL",
        )
        .bind(id)
        .execute(p)
        .await
        .map_err(|e| format!("clear pull auto_merge failed: {e}"))?
        .rows_affected(),
        DbPool::MySql(p) => sqlx::query(
            "UPDATE pull_requests SET auto_merge_method = NULL, auto_merge_set_by = NULL,
                 auto_merge_commit_title = NULL, auto_merge_commit_message = NULL
                 WHERE id = ? AND auto_merge_method IS NOT NULL AND merge_claim_id IS NULL",
        )
        .bind(id)
        .execute(p)
        .await
        .map_err(|e| format!("clear pull auto_merge failed: {e}"))?
        .rows_affected(),
    };
    Ok(affected > 0)
}

/// Open pulls armed for auto-merge whose head is `head_sha` — the fire-path
/// lookup run after a check/status lands on that sha (COL-07).
pub async fn list_armed_pulls_for_head(
    pool: &DbPool,
    repo_id: &str,
    head_sha: &str,
) -> Result<Vec<PullRow>, String> {
    let sql = format!(
        "SELECT {cols} FROM pull_requests
         WHERE repo_id = {ph} AND head_sha = {ph} AND state = 'open'
           AND auto_merge_method IS NOT NULL",
        cols = match pool {
            DbPool::Sqlite(_) => PULL_COLS,
            DbPool::Postgres(_) => PULL_COLS_PG,
            DbPool::MySql(_) => PULL_COLS_MYSQL,
        },
        ph = "%PH%"
    );
    match pool {
        DbPool::Sqlite(p) => {
            let sql = sql.replace("%PH%", "?");
            let rows = sqlx::query(sqlx::AssertSqlSafe(&*sql))
                .bind(repo_id)
                .bind(head_sha)
                .fetch_all(p)
                .await
                .map_err(|e| format!("list armed pulls failed: {e}"))?;
            let mut out = Vec::with_capacity(rows.len());
            for r in rows {
                out.push(map_pull!(r));
            }
            Ok(out)
        }
        DbPool::Postgres(p) => {
            let sql = sql.replacen("%PH%", "$1", 1).replacen("%PH%", "$2", 1);
            let rows = sqlx::query(sqlx::AssertSqlSafe(&*sql))
                .bind(repo_id)
                .bind(head_sha)
                .fetch_all(p)
                .await
                .map_err(|e| format!("list armed pulls failed: {e}"))?;
            let mut out = Vec::with_capacity(rows.len());
            for r in rows {
                out.push(map_pull!(r));
            }
            Ok(out)
        }
        DbPool::MySql(p) => {
            let sql = sql.replace("%PH%", "?");
            let rows = sqlx::query(sqlx::AssertSqlSafe(&*sql))
                .bind(repo_id)
                .bind(head_sha)
                .fetch_all(p)
                .await
                .map_err(|e| format!("list armed pulls failed: {e}"))?;
            let mut out = Vec::with_capacity(rows.len());
            for r in rows {
                out.push(map_pull!(r));
            }
            Ok(out)
        }
    }
}

/// Open pulls in a repository that are armed for auto-merge.
pub async fn list_armed_pulls_for_repo(
    pool: &DbPool,
    repo_id: &str,
) -> Result<Vec<PullRow>, String> {
    let sql = format!(
        "SELECT {cols} FROM pull_requests
         WHERE repo_id = {ph} AND state = 'open' AND auto_merge_method IS NOT NULL",
        cols = match pool {
            DbPool::Sqlite(_) => PULL_COLS,
            DbPool::Postgres(_) => PULL_COLS_PG,
            DbPool::MySql(_) => PULL_COLS_MYSQL,
        },
        ph = "%PH%"
    );
    match pool {
        DbPool::Sqlite(p) => {
            let sql = sql.replace("%PH%", "?");
            let rows = sqlx::query(sqlx::AssertSqlSafe(&*sql))
                .bind(repo_id)
                .fetch_all(p)
                .await
                .map_err(|e| format!("list armed pulls failed: {e}"))?;
            let mut out = Vec::with_capacity(rows.len());
            for row in rows {
                out.push(map_pull!(row));
            }
            Ok(out)
        }
        DbPool::Postgres(p) => {
            let sql = sql.replace("%PH%", "$1");
            let rows = sqlx::query(sqlx::AssertSqlSafe(&*sql))
                .bind(repo_id)
                .fetch_all(p)
                .await
                .map_err(|e| format!("list armed pulls failed: {e}"))?;
            let mut out = Vec::with_capacity(rows.len());
            for row in rows {
                out.push(map_pull!(row));
            }
            Ok(out)
        }
        DbPool::MySql(p) => {
            let sql = sql.replace("%PH%", "?");
            let rows = sqlx::query(sqlx::AssertSqlSafe(&*sql))
                .bind(repo_id)
                .fetch_all(p)
                .await
                .map_err(|e| format!("list armed pulls failed: {e}"))?;
            let mut out = Vec::with_capacity(rows.len());
            for row in rows {
                out.push(map_pull!(row));
            }
            Ok(out)
        }
    }
}

pub async fn set_forked_from(
    pool: &DbPool,
    repo_id: &str,
    forked_from: Option<&str>,
) -> Result<(), String> {
    match pool {
        DbPool::Sqlite(p) => {
            sqlx::query("UPDATE repositories SET forked_from_repo_id = ?1 WHERE id = ?2")
                .bind(forked_from)
                .bind(repo_id)
                .execute(p)
                .await
                .map_err(|e| format!("set forked_from failed: {e}"))?;
        }
        DbPool::Postgres(p) => {
            sqlx::query("UPDATE repositories SET forked_from_repo_id = $1 WHERE id = $2")
                .bind(forked_from)
                .bind(repo_id)
                .execute(p)
                .await
                .map_err(|e| format!("set forked_from failed: {e}"))?;
        }
        DbPool::MySql(p) => {
            sqlx::query("UPDATE repositories SET forked_from_repo_id = ? WHERE id = ?")
                .bind(forked_from)
                .bind(repo_id)
                .execute(p)
                .await
                .map_err(|e| format!("set forked_from failed: {e}"))?;
        }
    }
    Ok(())
}

pub async fn get_forked_from(pool: &DbPool, repo_id: &str) -> Result<Option<String>, String> {
    match pool {
        DbPool::Sqlite(p) => {
            sqlx::query_scalar("SELECT forked_from_repo_id FROM repositories WHERE id = ?1")
                .bind(repo_id)
                .fetch_one(p)
                .await
                .map_err(|e| format!("get forked_from failed: {e}"))
        }
        DbPool::Postgres(p) => {
            sqlx::query_scalar("SELECT forked_from_repo_id FROM repositories WHERE id = $1")
                .bind(repo_id)
                .fetch_one(p)
                .await
                .map_err(|e| format!("get forked_from failed: {e}"))
        }
        DbPool::MySql(p) => {
            sqlx::query_scalar("SELECT forked_from_repo_id FROM repositories WHERE id = ?")
                .bind(repo_id)
                .fetch_one(p)
                .await
                .map_err(|e| format!("get forked_from failed: {e}"))
        }
    }
}

pub async fn update_base_sha_if_ref(
    pool: &DbPool,
    id: &str,
    expected_base_ref: &str,
    base_sha: &str,
) -> Result<bool, String> {
    let affected = match pool {
        DbPool::Sqlite(p) => sqlx::query(
            "UPDATE pull_requests SET base_sha = ?1, updated_at = strftime('%Y-%m-%d %H:%M:%S','now') WHERE id = ?2 AND base_ref = ?3 AND merge_claim_id IS NULL AND state = 'open'",
        )
        .bind(base_sha)
        .bind(id)
        .bind(expected_base_ref)
        .execute(p)
        .await
        .map_err(|e| format!("refresh pull base SHA failed: {e}"))?
        .rows_affected(),
        DbPool::Postgres(p) => sqlx::query(
            "UPDATE pull_requests SET base_sha = $1, updated_at = now() WHERE id = $2 AND base_ref = $3 AND merge_claim_id IS NULL AND state = 'open'",
        )
        .bind(base_sha)
        .bind(id)
        .bind(expected_base_ref)
        .execute(p)
        .await
        .map_err(|e| format!("refresh pull base SHA failed: {e}"))?
        .rows_affected(),
        DbPool::MySql(p) => sqlx::query(
            "UPDATE pull_requests SET base_sha = ?, updated_at = CURRENT_TIMESTAMP WHERE id = ? AND base_ref = ? AND merge_claim_id IS NULL AND state = 'open'",
        )
        .bind(base_sha)
        .bind(id)
        .bind(expected_base_ref)
        .execute(p)
        .await
        .map_err(|e| format!("refresh pull base SHA failed: {e}"))?
        .rows_affected(),
    };
    if affected > 0 {
        return Ok(true);
    }
    let current =
        match pool {
            DbPool::Sqlite(p) => sqlx::query_as::<_, (String, String, Option<String>, String)>(
                "SELECT base_ref, base_sha, merge_claim_id, state FROM pull_requests WHERE id = ?1",
            )
            .bind(id)
            .fetch_optional(p)
            .await,
            DbPool::Postgres(p) => sqlx::query_as::<_, (String, String, Option<String>, String)>(
                "SELECT base_ref, base_sha, merge_claim_id, state FROM pull_requests WHERE id = $1",
            )
            .bind(id)
            .fetch_optional(p)
            .await,
            DbPool::MySql(p) => sqlx::query_as::<_, (String, String, Option<String>, String)>(
                "SELECT base_ref, base_sha, merge_claim_id, state FROM pull_requests WHERE id = ?",
            )
            .bind(id)
            .fetch_optional(p)
            .await,
        }
        .map_err(|e| format!("read pull after base SHA refresh failed: {e}"))?;
    Ok(
        current.is_some_and(|(base_ref, current_sha, claim_id, state)| {
            base_ref == expected_base_ref
                && current_sha == base_sha
                && claim_id.is_none()
                && state == "open"
        }),
    )
}

/// `draft = None` preserves the stored value — callers that never saw the
/// draft field must not write back a stale snapshot. `base = None` likewise
/// preserves the locked row's `base_ref`/`base_sha`: a title/body-only edit
/// must not resurrect a base the request never saw (and must not disarm an
/// auto-merge armed by a concurrent retarget).
pub async fn update_fields(
    pool: &DbPool,
    id: &str,
    title: &str,
    body: &str,
    draft: Option<bool>,
    base: Option<(&str, &str)>,
) -> Result<bool, String> {
    let draft_i: Option<i64> = draft.map(|d| if d { 1 } else { 0 });
    match pool {
        DbPool::Sqlite(p) => {
            let mut tx = p
                .begin()
                .await
                .map_err(|e| format!("begin update pull failed: {e}"))?;
            lock_pull_merge_gate_sqlite(&mut tx, id).await?;
            let current = sqlx::query_as::<_, (String, Option<String>)>(
                "SELECT base_ref, auto_merge_method FROM pull_requests WHERE id = ?1",
            )
            .bind(id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(|e| format!("read pull before update failed: {e}"))?;
            let retargeted = base.is_some_and(|(base_ref, _)| {
                current
                    .as_ref()
                    .is_some_and(|(current_base, _)| current_base.as_str() != base_ref)
            });
            let disarmed =
                retargeted && current.as_ref().is_some_and(|(_, method)| method.is_some());
            sqlx::query("UPDATE pull_requests SET title = ?1, body = ?2, draft = COALESCE(?3, draft), base_ref = COALESCE(?4, base_ref), base_sha = COALESCE(?5, base_sha), auto_merge_method = CASE WHEN ?7 THEN NULL ELSE auto_merge_method END, auto_merge_set_by = CASE WHEN ?7 THEN NULL ELSE auto_merge_set_by END, auto_merge_commit_title = CASE WHEN ?7 THEN NULL ELSE auto_merge_commit_title END, auto_merge_commit_message = CASE WHEN ?7 THEN NULL ELSE auto_merge_commit_message END, updated_at = strftime('%Y-%m-%d %H:%M:%S','now') WHERE id = ?6 AND state <> 'merged' AND merge_claim_id IS NULL")
                .bind(title).bind(body).bind(draft_i).bind(base.map(|(r, _)| r)).bind(base.map(|(_, s)| s)).bind(id).bind(retargeted)
                .execute(&mut *tx).await.map_err(|e| format!("update pull failed: {e}"))?;
            tx.commit()
                .await
                .map_err(|e| format!("commit update pull failed: {e}"))?;
            Ok(disarmed)
        }
        DbPool::Postgres(p) => {
            let mut tx = p
                .begin()
                .await
                .map_err(|e| format!("begin update pull failed: {e}"))?;
            lock_pull_merge_gate_postgres(&mut tx, id).await?;
            let current = sqlx::query_as::<_, (String, Option<String>)>(
                "SELECT base_ref, auto_merge_method FROM pull_requests WHERE id = $1",
            )
            .bind(id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(|e| format!("read pull before update failed: {e}"))?;
            let retargeted = base.is_some_and(|(base_ref, _)| {
                current
                    .as_ref()
                    .is_some_and(|(current_base, _)| current_base.as_str() != base_ref)
            });
            let disarmed =
                retargeted && current.as_ref().is_some_and(|(_, method)| method.is_some());
            sqlx::query("UPDATE pull_requests SET title = $1, body = $2, draft = COALESCE($3, draft), base_ref = COALESCE($4, base_ref), base_sha = COALESCE($5, base_sha), auto_merge_method = CASE WHEN $7 THEN NULL ELSE auto_merge_method END, auto_merge_set_by = CASE WHEN $7 THEN NULL ELSE auto_merge_set_by END, auto_merge_commit_title = CASE WHEN $7 THEN NULL ELSE auto_merge_commit_title END, auto_merge_commit_message = CASE WHEN $7 THEN NULL ELSE auto_merge_commit_message END, updated_at = now() WHERE id = $6 AND state <> 'merged' AND merge_claim_id IS NULL")
                .bind(title).bind(body).bind(draft).bind(base.map(|(r, _)| r)).bind(base.map(|(_, s)| s)).bind(id).bind(retargeted)
                .execute(&mut *tx).await.map_err(|e| format!("update pull failed: {e}"))?;
            tx.commit()
                .await
                .map_err(|e| format!("commit update pull failed: {e}"))?;
            Ok(disarmed)
        }
        DbPool::MySql(p) => {
            let mut tx = p
                .begin()
                .await
                .map_err(|e| format!("begin update pull failed: {e}"))?;
            lock_pull_merge_gate_mysql(&mut tx, id).await?;
            let current = sqlx::query_as::<_, (String, Option<String>)>(
                "SELECT base_ref, auto_merge_method FROM pull_requests WHERE id = ?",
            )
            .bind(id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(|e| format!("read pull before update failed: {e}"))?;
            let retargeted = base.is_some_and(|(base_ref, _)| {
                current
                    .as_ref()
                    .is_some_and(|(current_base, _)| current_base.as_str() != base_ref)
            });
            let disarmed =
                retargeted && current.as_ref().is_some_and(|(_, method)| method.is_some());
            sqlx::query("UPDATE pull_requests SET title = ?, body = ?, draft = COALESCE(?, draft), base_ref = COALESCE(?, base_ref), base_sha = COALESCE(?, base_sha), auto_merge_method = CASE WHEN ? THEN NULL ELSE auto_merge_method END, auto_merge_set_by = CASE WHEN ? THEN NULL ELSE auto_merge_set_by END, auto_merge_commit_title = CASE WHEN ? THEN NULL ELSE auto_merge_commit_title END, auto_merge_commit_message = CASE WHEN ? THEN NULL ELSE auto_merge_commit_message END, updated_at = CURRENT_TIMESTAMP WHERE id = ? AND state <> 'merged' AND merge_claim_id IS NULL")
                .bind(title).bind(body).bind(draft_i).bind(base.map(|(r, _)| r)).bind(base.map(|(_, s)| s)).bind(retargeted).bind(retargeted).bind(retargeted).bind(retargeted).bind(id)
                .execute(&mut *tx).await.map_err(|e| format!("update pull failed: {e}"))?;
            tx.commit()
                .await
                .map_err(|e| format!("commit update pull failed: {e}"))?;
            Ok(disarmed)
        }
    }
}

/// Atomically reserve an open pull for merge publication. Auto-merge callers
/// pass the expected arm; manual merge callers pass `None` for both fields.
pub async fn claim_pull_merge_with_publication(
    pool: &DbPool,
    id: &str,
    expected_head_sha: &str,
    expected_base_ref: &str,
    expected_auto_merge_method: Option<&str>,
    expected_auto_merge_set_by: Option<&str>,
    publication: &crate::pull_merge_publications::PullMergePublicationRow,
) -> Result<bool, String> {
    let claim_id = publication.claim_id.as_str();
    if publication.pull_id != id
        || publication.head_sha != expected_head_sha
        || publication.base_ref != expected_base_ref
        || publication.merge_sha.is_some()
    {
        return Err("pull merge publication metadata does not match its claim".into());
    }
    match pool {
        DbPool::Sqlite(p) => {
            let mut tx = p
                .begin()
                .await
                .map_err(|e| format!("begin pull merge claim failed: {e}"))?;
            let changed = sqlx::query(
                "UPDATE pull_requests SET merge_claim_id = ?6
                 WHERE id = ?1 AND state = 'open' AND draft = 0 AND head_sha = ?2
                   AND base_ref = ?3 AND merge_claim_id IS NULL
                   AND (?4 IS NULL OR auto_merge_method = ?4)
                   AND (?5 IS NULL OR auto_merge_set_by = ?5)",
            )
            .bind(id)
            .bind(expected_head_sha)
            .bind(expected_base_ref)
            .bind(expected_auto_merge_method)
            .bind(expected_auto_merge_set_by)
            .bind(claim_id)
            .execute(&mut *tx)
            .await
            .map_err(|e| format!("claim pull merge failed: {e}"))?;
            if changed.rows_affected() == 0 {
                tx.rollback()
                    .await
                    .map_err(|e| format!("rollback pull merge claim failed: {e}"))?;
                return Ok(false);
            }
            let repo_id =
                sqlx::query_scalar::<_, String>("SELECT repo_id FROM pull_requests WHERE id = ?1")
                    .bind(id)
                    .fetch_one(&mut *tx)
                    .await
                    .map_err(|e| format!("read pull repository for merge claim failed: {e}"))?;
            if repo_id != publication.repository_id {
                return Err("pull merge publication repository does not match its pull".into());
            }
            lock_repo_merge_gate_sqlite(&mut tx, &repo_id).await?;
            sqlx::query(
                "INSERT INTO pull_merge_publications (
                    claim_id, pull_id, repository_id, base_ref, base_sha, head_sha,
                    merge_method, merged_by, actor_login, commit_message, delete_branch, auto_merge,
                    merge_sha, merged_at, last_activity_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
            )
            .bind(&publication.claim_id)
            .bind(&publication.pull_id)
            .bind(&publication.repository_id)
            .bind(&publication.base_ref)
            .bind(&publication.base_sha)
            .bind(&publication.head_sha)
            .bind(&publication.merge_method)
            .bind(&publication.merged_by)
            .bind(&publication.actor_login)
            .bind(&publication.commit_message)
            .bind(publication.delete_branch)
            .bind(publication.auto_merge)
            .bind(&publication.merge_sha)
            .bind(&publication.merged_at)
            .bind(&publication.last_activity_at)
            .execute(&mut *tx)
            .await
            .map_err(|e| format!("create pull merge publication failed: {e}"))?;
            tx.commit()
                .await
                .map_err(|e| format!("commit pull merge claim failed: {e}"))?;
            Ok(true)
        }
        DbPool::Postgres(p) => {
            let mut tx = p
                .begin()
                .await
                .map_err(|e| format!("begin pull merge claim failed: {e}"))?;
            let repo_id =
                sqlx::query_scalar::<_, String>("SELECT repo_id FROM pull_requests WHERE id = $1")
                    .bind(id)
                    .fetch_optional(&mut *tx)
                    .await
                    .map_err(|e| format!("read pull repository for merge claim failed: {e}"))?;
            let Some(repo_id) = repo_id else {
                tx.rollback()
                    .await
                    .map_err(|e| format!("rollback pull merge claim failed: {e}"))?;
                return Ok(false);
            };
            if repo_id != publication.repository_id {
                return Err("pull merge publication repository does not match its pull".into());
            }
            lock_repo_merge_gate_postgres(&mut tx, &repo_id).await?;
            let changed = sqlx::query(
                "UPDATE pull_requests SET merge_claim_id = $6
                 WHERE id = $1 AND state = 'open' AND draft = false AND head_sha = $2
                   AND base_ref = $3 AND merge_claim_id IS NULL
                   AND ($4::text IS NULL OR auto_merge_method = $4)
                   AND ($5::text IS NULL OR auto_merge_set_by = $5)",
            )
            .bind(id)
            .bind(expected_head_sha)
            .bind(expected_base_ref)
            .bind(expected_auto_merge_method)
            .bind(expected_auto_merge_set_by)
            .bind(claim_id)
            .execute(&mut *tx)
            .await
            .map_err(|e| format!("claim pull merge failed: {e}"))?;
            if changed.rows_affected() == 0 {
                tx.rollback()
                    .await
                    .map_err(|e| format!("rollback pull merge claim failed: {e}"))?;
                return Ok(false);
            }
            sqlx::query(
                "INSERT INTO pull_merge_publications (
                    claim_id, pull_id, repository_id, base_ref, base_sha, head_sha,
                    merge_method, merged_by, actor_login, commit_message, delete_branch, auto_merge,
                    merge_sha, merged_at, last_activity_at
                 ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15)",
            )
            .bind(&publication.claim_id)
            .bind(&publication.pull_id)
            .bind(&publication.repository_id)
            .bind(&publication.base_ref)
            .bind(&publication.base_sha)
            .bind(&publication.head_sha)
            .bind(&publication.merge_method)
            .bind(&publication.merged_by)
            .bind(&publication.actor_login)
            .bind(&publication.commit_message)
            .bind(publication.delete_branch)
            .bind(publication.auto_merge)
            .bind(&publication.merge_sha)
            .bind(&publication.merged_at)
            .bind(&publication.last_activity_at)
            .execute(&mut *tx)
            .await
            .map_err(|e| format!("create pull merge publication failed: {e}"))?;
            tx.commit()
                .await
                .map_err(|e| format!("commit pull merge claim failed: {e}"))?;
            Ok(true)
        }
        DbPool::MySql(p) => {
            let mut tx = p
                .begin()
                .await
                .map_err(|e| format!("begin pull merge claim failed: {e}"))?;
            let repo_id =
                sqlx::query_scalar::<_, String>("SELECT repo_id FROM pull_requests WHERE id = ?")
                    .bind(id)
                    .fetch_optional(&mut *tx)
                    .await
                    .map_err(|e| format!("read pull repository for merge claim failed: {e}"))?;
            let Some(repo_id) = repo_id else {
                tx.rollback()
                    .await
                    .map_err(|e| format!("rollback pull merge claim failed: {e}"))?;
                return Ok(false);
            };
            if repo_id != publication.repository_id {
                return Err("pull merge publication repository does not match its pull".into());
            }
            lock_repo_merge_gate_mysql(&mut tx, &repo_id).await?;
            let changed = sqlx::query(
                "UPDATE pull_requests SET merge_claim_id = ?
                 WHERE id = ? AND state = 'open' AND draft = 0 AND head_sha = ?
                   AND base_ref = ? AND merge_claim_id IS NULL
                   AND (? IS NULL OR auto_merge_method = ?)
                   AND (? IS NULL OR auto_merge_set_by = ?)",
            )
            .bind(claim_id)
            .bind(id)
            .bind(expected_head_sha)
            .bind(expected_base_ref)
            .bind(expected_auto_merge_method)
            .bind(expected_auto_merge_method)
            .bind(expected_auto_merge_set_by)
            .bind(expected_auto_merge_set_by)
            .execute(&mut *tx)
            .await
            .map_err(|e| format!("claim pull merge failed: {e}"))?;
            if changed.rows_affected() == 0 {
                tx.rollback()
                    .await
                    .map_err(|e| format!("rollback pull merge claim failed: {e}"))?;
                return Ok(false);
            }
            sqlx::query(
                "INSERT INTO pull_merge_publications (
                    claim_id, pull_id, repository_id, base_ref, base_sha, head_sha,
                    merge_method, merged_by, actor_login, commit_message, delete_branch, auto_merge,
                    merge_sha, merged_at, last_activity_at
                 ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            )
            .bind(&publication.claim_id)
            .bind(&publication.pull_id)
            .bind(&publication.repository_id)
            .bind(&publication.base_ref)
            .bind(&publication.base_sha)
            .bind(&publication.head_sha)
            .bind(&publication.merge_method)
            .bind(&publication.merged_by)
            .bind(&publication.actor_login)
            .bind(&publication.commit_message)
            .bind(publication.delete_branch)
            .bind(publication.auto_merge)
            .bind(&publication.merge_sha)
            .bind(&publication.merged_at)
            .bind(&publication.last_activity_at)
            .execute(&mut *tx)
            .await
            .map_err(|e| format!("create pull merge publication failed: {e}"))?;
            tx.commit()
                .await
                .map_err(|e| format!("commit pull merge claim failed: {e}"))?;
            Ok(true)
        }
    }
}

pub async fn claim_pull_merge(
    pool: &DbPool,
    id: &str,
    expected_head_sha: &str,
    expected_base_ref: &str,
    expected_auto_merge_method: Option<&str>,
    expected_auto_merge_set_by: Option<&str>,
    claim_id: &str,
) -> Result<bool, String> {
    match pool {
        DbPool::Sqlite(p) => {
            let mut tx = p
                .begin()
                .await
                .map_err(|e| format!("begin pull merge claim failed: {e}"))?;
            let changed = sqlx::query(
                "UPDATE pull_requests SET merge_claim_id = ?6
                 WHERE id = ?1 AND state = 'open' AND draft = 0 AND head_sha = ?2
                   AND base_ref = ?3 AND merge_claim_id IS NULL
                   AND (?4 IS NULL OR auto_merge_method = ?4)
                   AND (?5 IS NULL OR auto_merge_set_by = ?5)",
            )
            .bind(id)
            .bind(expected_head_sha)
            .bind(expected_base_ref)
            .bind(expected_auto_merge_method)
            .bind(expected_auto_merge_set_by)
            .bind(claim_id)
            .execute(&mut *tx)
            .await
            .map_err(|e| format!("claim pull merge failed: {e}"))?;
            if changed.rows_affected() == 0 {
                tx.rollback()
                    .await
                    .map_err(|e| format!("rollback pull merge claim failed: {e}"))?;
                return Ok(false);
            }
            let repo_id =
                sqlx::query_scalar::<_, String>("SELECT repo_id FROM pull_requests WHERE id = ?1")
                    .bind(id)
                    .fetch_one(&mut *tx)
                    .await
                    .map_err(|e| format!("read pull repository for merge claim failed: {e}"))?;
            lock_repo_merge_gate_sqlite(&mut tx, &repo_id).await?;
            tx.commit()
                .await
                .map_err(|e| format!("commit pull merge claim failed: {e}"))?;
            Ok(true)
        }
        DbPool::Postgres(p) => {
            let mut tx = p
                .begin()
                .await
                .map_err(|e| format!("begin pull merge claim failed: {e}"))?;
            let repo_id =
                sqlx::query_scalar::<_, String>("SELECT repo_id FROM pull_requests WHERE id = $1")
                    .bind(id)
                    .fetch_optional(&mut *tx)
                    .await
                    .map_err(|e| format!("read pull repository for merge claim failed: {e}"))?;
            let Some(repo_id) = repo_id else {
                tx.rollback()
                    .await
                    .map_err(|e| format!("rollback pull merge claim failed: {e}"))?;
                return Ok(false);
            };
            lock_repo_merge_gate_postgres(&mut tx, &repo_id).await?;
            let changed = sqlx::query(
                "UPDATE pull_requests SET merge_claim_id = $6
                 WHERE id = $1 AND state = 'open' AND draft = false AND head_sha = $2
                   AND base_ref = $3 AND merge_claim_id IS NULL
                   AND ($4::text IS NULL OR auto_merge_method = $4)
                   AND ($5::text IS NULL OR auto_merge_set_by = $5)",
            )
            .bind(id)
            .bind(expected_head_sha)
            .bind(expected_base_ref)
            .bind(expected_auto_merge_method)
            .bind(expected_auto_merge_set_by)
            .bind(claim_id)
            .execute(&mut *tx)
            .await
            .map_err(|e| format!("claim pull merge failed: {e}"))?;
            tx.commit()
                .await
                .map_err(|e| format!("commit pull merge claim failed: {e}"))?;
            Ok(changed.rows_affected() > 0)
        }
        DbPool::MySql(p) => {
            let mut tx = p
                .begin()
                .await
                .map_err(|e| format!("begin pull merge claim failed: {e}"))?;
            let repo_id =
                sqlx::query_scalar::<_, String>("SELECT repo_id FROM pull_requests WHERE id = ?")
                    .bind(id)
                    .fetch_optional(&mut *tx)
                    .await
                    .map_err(|e| format!("read pull repository for merge claim failed: {e}"))?;
            let Some(repo_id) = repo_id else {
                tx.rollback()
                    .await
                    .map_err(|e| format!("rollback pull merge claim failed: {e}"))?;
                return Ok(false);
            };
            lock_repo_merge_gate_mysql(&mut tx, &repo_id).await?;
            let changed = sqlx::query(
                "UPDATE pull_requests SET merge_claim_id = ?
                 WHERE id = ? AND state = 'open' AND draft = 0 AND head_sha = ?
                   AND base_ref = ? AND merge_claim_id IS NULL
                   AND (? IS NULL OR auto_merge_method = ?)
                   AND (? IS NULL OR auto_merge_set_by = ?)",
            )
            .bind(claim_id)
            .bind(id)
            .bind(expected_head_sha)
            .bind(expected_base_ref)
            .bind(expected_auto_merge_method)
            .bind(expected_auto_merge_method)
            .bind(expected_auto_merge_set_by)
            .bind(expected_auto_merge_set_by)
            .execute(&mut *tx)
            .await
            .map_err(|e| format!("claim pull merge failed: {e}"))?;
            tx.commit()
                .await
                .map_err(|e| format!("commit pull merge claim failed: {e}"))?;
            Ok(changed.rows_affected() > 0)
        }
    }
}

pub async fn release_pull_merge_claim(
    pool: &DbPool,
    id: &str,
    claim_id: &str,
) -> Result<bool, String> {
    let affected = match pool {
        DbPool::Sqlite(p) => sqlx::query(
            "UPDATE pull_requests SET merge_claim_id = NULL WHERE id = ?1 AND merge_claim_id = ?2",
        )
        .bind(id)
        .bind(claim_id)
        .execute(p)
        .await
        .map_err(|e| format!("release pull merge claim failed: {e}"))?
        .rows_affected(),
        DbPool::Postgres(p) => sqlx::query(
            "UPDATE pull_requests SET merge_claim_id = NULL WHERE id = $1 AND merge_claim_id = $2",
        )
        .bind(id)
        .bind(claim_id)
        .execute(p)
        .await
        .map_err(|e| format!("release pull merge claim failed: {e}"))?
        .rows_affected(),
        DbPool::MySql(p) => sqlx::query(
            "UPDATE pull_requests SET merge_claim_id = NULL WHERE id = ? AND merge_claim_id = ?",
        )
        .bind(id)
        .bind(claim_id)
        .execute(p)
        .await
        .map_err(|e| format!("release pull merge claim failed: {e}"))?
        .rows_affected(),
    };
    Ok(affected > 0)
}

pub async fn mark_merged(
    pool: &DbPool,
    id: &str,
    expected_head_sha: &str,
    merged_by: &str,
    merge_commit_sha: &str,
    merge_method: &str,
    merged_at: &str,
) -> Result<bool, String> {
    let affected = match pool {
        DbPool::Sqlite(p) => {
            sqlx::query(
                "UPDATE pull_requests SET state = 'merged', merged_by = ?1, merge_commit_sha = ?2,
                 merge_method = ?3, merged_at = ?4, closed_at = ?4, closed_by = ?1,
                 auto_merge_method = NULL, auto_merge_set_by = NULL,
                 auto_merge_commit_title = NULL, auto_merge_commit_message = NULL,
                 updated_at = strftime('%Y-%m-%d %H:%M:%S','now') WHERE id = ?5 AND state = 'open' AND head_sha = ?6 AND merge_claim_id IS NULL",
            )
            .bind(merged_by)
            .bind(merge_commit_sha)
            .bind(merge_method)
            .bind(merged_at)
            .bind(id)
            .bind(expected_head_sha)
            .execute(p)
            .await
            .map_err(|e| format!("mark merged failed: {e}"))?
            .rows_affected()
        }
        DbPool::Postgres(p) => {
            sqlx::query(
                "UPDATE pull_requests SET state = 'merged', merged_by = $1, merge_commit_sha = $2,
                 merge_method = $3, merged_at = $4::timestamptz, closed_at = $4::timestamptz, closed_by = $1,
                 auto_merge_method = NULL, auto_merge_set_by = NULL,
                 auto_merge_commit_title = NULL, auto_merge_commit_message = NULL,
                 updated_at = now() WHERE id = $5 AND state = 'open' AND head_sha = $6 AND merge_claim_id IS NULL",
            )
            .bind(merged_by)
            .bind(merge_commit_sha)
            .bind(merge_method)
            .bind(merged_at)
            .bind(id)
            .bind(expected_head_sha)
            .execute(p)
            .await
            .map_err(|e| format!("mark merged failed: {e}"))?
            .rows_affected()
        }
        DbPool::MySql(p) => {
            sqlx::query(
                "UPDATE pull_requests SET state = 'merged', merged_by = ?, merge_commit_sha = ?,
                 merge_method = ?,
                 merged_at = STR_TO_DATE(REPLACE(REPLACE(?, 'T', ' '), 'Z', ''), '%Y-%m-%d %H:%i:%s'),
                 closed_at = STR_TO_DATE(REPLACE(REPLACE(?, 'T', ' '), 'Z', ''), '%Y-%m-%d %H:%i:%s'),
                 closed_by = ?, auto_merge_method = NULL, auto_merge_set_by = NULL,
                 auto_merge_commit_title = NULL, auto_merge_commit_message = NULL,
                  updated_at = CURRENT_TIMESTAMP WHERE id = ? AND state = 'open' AND head_sha = ? AND merge_claim_id IS NULL",
            )
            .bind(merged_by)
            .bind(merge_commit_sha)
            .bind(merge_method)
            .bind(merged_at)
            .bind(merged_at)
            .bind(merged_by)
            .bind(id)
            .bind(expected_head_sha)
            .execute(p)
            .await
            .map_err(|e| format!("mark merged failed: {e}"))?
            .rows_affected()
        }
    };
    Ok(affected > 0)
}

#[allow(clippy::too_many_arguments)]
pub async fn mark_merged_claimed(
    pool: &DbPool,
    id: &str,
    expected_head_sha: &str,
    merged_by: &str,
    merge_commit_sha: &str,
    merge_method: &str,
    merged_at: &str,
    claim_id: &str,
) -> Result<bool, String> {
    let affected = match pool {
        DbPool::Sqlite(p) => {
            sqlx::query(
                "UPDATE pull_requests SET state = 'merged', merged_by = ?1, merge_commit_sha = ?2,
                 merge_method = ?3, merged_at = ?4, closed_at = ?4, closed_by = ?1,
                 auto_merge_method = NULL, auto_merge_set_by = NULL,
                 auto_merge_commit_title = NULL, auto_merge_commit_message = NULL, merge_claim_id = NULL,
                 updated_at = strftime('%Y-%m-%d %H:%M:%S','now') WHERE id = ?5 AND state = 'open' AND head_sha = ?6 AND merge_claim_id = ?7",
            )
            .bind(merged_by)
            .bind(merge_commit_sha)
            .bind(merge_method)
            .bind(merged_at)
            .bind(id)
            .bind(expected_head_sha)
            .bind(claim_id)
            .execute(p)
            .await
            .map_err(|e| format!("mark merged failed: {e}"))?
            .rows_affected()
        }
        DbPool::Postgres(p) => {
            sqlx::query(
                "UPDATE pull_requests SET state = 'merged', merged_by = $1, merge_commit_sha = $2,
                 merge_method = $3, merged_at = $4::timestamptz, closed_at = $4::timestamptz, closed_by = $1,
                 auto_merge_method = NULL, auto_merge_set_by = NULL,
                 auto_merge_commit_title = NULL, auto_merge_commit_message = NULL, merge_claim_id = NULL,
                 updated_at = now() WHERE id = $5 AND state = 'open' AND head_sha = $6 AND merge_claim_id = $7",
            )
            .bind(merged_by)
            .bind(merge_commit_sha)
            .bind(merge_method)
            .bind(merged_at)
            .bind(id)
            .bind(expected_head_sha)
            .bind(claim_id)
            .execute(p)
            .await
            .map_err(|e| format!("mark merged failed: {e}"))?
            .rows_affected()
        }
        DbPool::MySql(p) => {
            sqlx::query(
                "UPDATE pull_requests SET state = 'merged', merged_by = ?, merge_commit_sha = ?,
                 merge_method = ?,
                 merged_at = STR_TO_DATE(REPLACE(REPLACE(?, 'T', ' '), 'Z', ''), '%Y-%m-%d %H:%i:%s'),
                 closed_at = STR_TO_DATE(REPLACE(REPLACE(?, 'T', ' '), 'Z', ''), '%Y-%m-%d %H:%i:%s'),
                 closed_by = ?, auto_merge_method = NULL, auto_merge_set_by = NULL,
                 auto_merge_commit_title = NULL, auto_merge_commit_message = NULL, merge_claim_id = NULL,
                  updated_at = CURRENT_TIMESTAMP WHERE id = ? AND state = 'open' AND head_sha = ? AND merge_claim_id = ?",
            )
            .bind(merged_by)
            .bind(merge_commit_sha)
            .bind(merge_method)
            .bind(merged_at)
            .bind(merged_at)
            .bind(merged_by)
            .bind(id)
            .bind(expected_head_sha)
            .bind(claim_id)
            .execute(p)
            .await
            .map_err(|e| format!("mark merged failed: {e}"))?
            .rows_affected()
        }
    };
    Ok(affected > 0)
}

#[derive(Debug, Clone)]
pub struct PullCommentRow {
    pub id: String,
    pub pull_id: String,
    pub author_id: String,
    pub body: String,
    pub path: Option<String>,
    pub side: Option<String>,
    pub line: Option<i64>,
    pub start_line: Option<i64>,
    pub commit_sha: Option<String>,
    pub outdated: bool,
    pub resolved: bool,
    pub review_id: Option<String>,
    /// Server-persisted review draft — visible only to the author until a
    /// submitted review links it (clears the flag).
    pub pending: bool,
    pub created_at: String,
    pub updated_at: String,
}

macro_rules! map_pull_comment {
    ($row:expr) => {{
        let row = $row;
        PullCommentRow {
            id: row
                .try_get("id")
                .map_err(|e| format!("pull comment: {e}"))?,
            pull_id: row
                .try_get("pull_id")
                .map_err(|e| format!("pull comment: {e}"))?,
            author_id: row
                .try_get("author_id")
                .map_err(|e| format!("pull comment: {e}"))?,
            body: row
                .try_get("body")
                .map_err(|e| format!("pull comment: {e}"))?,
            path: row
                .try_get("path")
                .map_err(|e| format!("pull comment: {e}"))?,
            side: row
                .try_get("side")
                .map_err(|e| format!("pull comment: {e}"))?,
            line: row
                .try_get("line")
                .map_err(|e| format!("pull comment: {e}"))?,
            start_line: row
                .try_get("start_line")
                .map_err(|e| format!("pull comment: {e}"))?,
            commit_sha: row
                .try_get("commit_sha")
                .map_err(|e| format!("pull comment: {e}"))?,
            outdated: flag_col!(row, "outdated"),
            resolved: flag_col!(row, "resolved"),
            review_id: row
                .try_get("review_id")
                .map_err(|e| format!("pull comment: {e}"))?,
            pending: flag_col!(row, "pending"),
            created_at: row
                .try_get("created_at")
                .map_err(|e| format!("pull comment: {e}"))?,
            updated_at: row
                .try_get("updated_at")
                .map_err(|e| format!("pull comment: {e}"))?,
        }
    }};
}

const PC_SELECT_PG: &str =
    "SELECT id, pull_id, author_id, body, path, side, line, start_line, commit_sha,
       outdated, resolved, review_id, pending,
       to_char(created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"') AS created_at,
       to_char(updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"') AS updated_at
FROM pull_comments";

const PC_SELECT_MYSQL: &str =
    "SELECT id, pull_id, author_id, body, path, side, line, start_line, commit_sha,
       outdated, resolved, review_id, pending,
       DATE_FORMAT(created_at, '%Y-%m-%dT%H:%i:%sZ') AS created_at,
       DATE_FORMAT(updated_at, '%Y-%m-%dT%H:%i:%sZ') AS updated_at
FROM pull_comments";

const PC_SELECT_SQLITE: &str =
    "SELECT id, pull_id, author_id, body, path, side, line, start_line, commit_sha,
       outdated, resolved, review_id, pending,
       strftime('%Y-%m-%dT%H:%M:%SZ', created_at) AS created_at,
       strftime('%Y-%m-%dT%H:%M:%SZ', updated_at) AS updated_at
FROM pull_comments";

#[allow(clippy::too_many_arguments)]
pub async fn insert_pull_comment(
    pool: &DbPool,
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
    match pool {
        DbPool::Postgres(p) => {
            let mut tx = p
                .begin()
                .await
                .map_err(|e| format!("begin pull comment failed: {e}"))?;
            lock_pull_merge_gate_postgres(&mut tx, pull_id).await?;
            sqlx::query(
                "INSERT INTO pull_comments
 (id, pull_id, author_id, body, path, side, line, start_line, commit_sha, pending)
 VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10)",
            )
            .bind(id)
            .bind(pull_id)
            .bind(author_id)
            .bind(body)
            .bind(path)
            .bind(side)
            .bind(line)
            .bind(start_line)
            .bind(commit_sha)
            .bind(pending)
            .execute(&mut *tx)
            .await
            .map_err(|e| format!("insert pull comment failed: {e}"))?;
            tx.commit()
                .await
                .map_err(|e| format!("commit pull comment failed: {e}"))?;
        }
        DbPool::MySql(p) => {
            let mut tx = p
                .begin()
                .await
                .map_err(|e| format!("begin pull comment failed: {e}"))?;
            lock_pull_merge_gate_mysql(&mut tx, pull_id).await?;
            sqlx::query(
                "INSERT INTO pull_comments
 (id, pull_id, author_id, body, path, side, line, start_line, commit_sha, pending)
 VALUES (?,?,?,?,?,?,?,?,?,?)",
            )
            .bind(id)
            .bind(pull_id)
            .bind(author_id)
            .bind(body)
            .bind(path)
            .bind(side)
            .bind(line)
            .bind(start_line)
            .bind(commit_sha)
            .bind(pending)
            .execute(&mut *tx)
            .await
            .map_err(|e| format!("insert pull comment failed: {e}"))?;
            tx.commit()
                .await
                .map_err(|e| format!("commit pull comment failed: {e}"))?;
        }
        DbPool::Sqlite(p) => {
            let mut tx = p
                .begin()
                .await
                .map_err(|e| format!("begin pull comment failed: {e}"))?;
            lock_pull_merge_gate_sqlite(&mut tx, pull_id).await?;
            sqlx::query(
                "INSERT INTO pull_comments
 (id, pull_id, author_id, body, path, side, line, start_line, commit_sha, pending)
 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
            )
            .bind(id)
            .bind(pull_id)
            .bind(author_id)
            .bind(body)
            .bind(path)
            .bind(side)
            .bind(line)
            .bind(start_line)
            .bind(commit_sha)
            .bind(pending)
            .execute(&mut *tx)
            .await
            .map_err(|e| format!("insert pull comment failed: {e}"))?;
            tx.commit()
                .await
                .map_err(|e| format!("commit pull comment failed: {e}"))?;
        }
    }
    find_pull_comment_by_id(pool, id)
        .await?
        .ok_or_else(|| "insert pull comment failed: row missing".into())
}

pub async fn find_pull_comment_by_id(
    pool: &DbPool,
    id: &str,
) -> Result<Option<PullCommentRow>, String> {
    match pool {
        DbPool::Postgres(p) => {
            let q = format!("{PC_SELECT_PG} WHERE id = $1");
            let row = sqlx::query(sqlx::AssertSqlSafe(&*q))
                .bind(id)
                .fetch_optional(p)
                .await
                .map_err(|e| format!("find pull comment failed: {e}"))?;
            Ok(match row {
                Some(r) => Some(map_pull_comment!(&r)),
                None => None,
            })
        }
        DbPool::MySql(p) => {
            let q = format!("{PC_SELECT_MYSQL} WHERE id = ?");
            let row = sqlx::query(sqlx::AssertSqlSafe(&*q))
                .bind(id)
                .fetch_optional(p)
                .await
                .map_err(|e| format!("find pull comment failed: {e}"))?;
            Ok(match row {
                Some(r) => Some(map_pull_comment!(&r)),
                None => None,
            })
        }
        DbPool::Sqlite(p) => {
            let q = format!("{PC_SELECT_SQLITE} WHERE id = ?1");
            let row = sqlx::query(sqlx::AssertSqlSafe(&*q))
                .bind(id)
                .fetch_optional(p)
                .await
                .map_err(|e| format!("find pull comment failed: {e}"))?;
            Ok(match row {
                Some(r) => Some(map_pull_comment!(&r)),
                None => None,
            })
        }
    }
}

/// `viewer_id` gates pending drafts — only the author sees their pending
/// comments; everyone else (and anonymous viewers) sees submitted ones only.
pub async fn list_pull_comments(
    pool: &DbPool,
    pull_id: &str,
    viewer_id: Option<&str>,
) -> Result<Vec<PullCommentRow>, String> {
    match pool {
        DbPool::Postgres(p) => {
            let q = format!(
                "{PC_SELECT_PG} WHERE pull_id = $1 \
                 AND (pending = FALSE OR author_id = $2) \
                 ORDER BY created_at ASC, id ASC"
            );
            let rows = sqlx::query(sqlx::AssertSqlSafe(&*q))
                .bind(pull_id)
                .bind(viewer_id)
                .fetch_all(p)
                .await
                .map_err(|e| format!("list pull comments failed: {e}"))?;
            let mut out = Vec::with_capacity(rows.len());
            for r in rows {
                out.push(map_pull_comment!(&r));
            }
            Ok(out)
        }
        DbPool::MySql(p) => {
            let q = format!(
                "{PC_SELECT_MYSQL} WHERE pull_id = ? \
                 AND (pending = 0 OR author_id = ?) \
                 ORDER BY created_at ASC, id ASC"
            );
            let rows = sqlx::query(sqlx::AssertSqlSafe(&*q))
                .bind(pull_id)
                .bind(viewer_id)
                .fetch_all(p)
                .await
                .map_err(|e| format!("list pull comments failed: {e}"))?;
            let mut out = Vec::with_capacity(rows.len());
            for r in rows {
                out.push(map_pull_comment!(&r));
            }
            Ok(out)
        }
        DbPool::Sqlite(p) => {
            let q = format!(
                "{PC_SELECT_SQLITE} WHERE pull_id = ?1 \
                 AND (pending = 0 OR author_id = ?2) \
                 ORDER BY created_at ASC, id ASC"
            );
            let rows = sqlx::query(sqlx::AssertSqlSafe(&*q))
                .bind(pull_id)
                .bind(viewer_id)
                .fetch_all(p)
                .await
                .map_err(|e| format!("list pull comments failed: {e}"))?;
            let mut out = Vec::with_capacity(rows.len());
            for r in rows {
                out.push(map_pull_comment!(&r));
            }
            Ok(out)
        }
    }
}

/// Distinct comment author ids for a pull — participant fan-out needs only
/// the ids, not the comment bodies.
pub async fn list_pull_comment_author_ids(
    pool: &DbPool,
    pull_id: &str,
) -> Result<Vec<String>, String> {
    match pool {
        DbPool::Postgres(p) => sqlx::query_scalar::<_, String>(
            "SELECT DISTINCT author_id FROM pull_comments WHERE pull_id = $1",
        )
        .bind(pull_id)
        .fetch_all(p)
        .await
        .map_err(|e| format!("list pull comment author ids failed: {e}")),
        DbPool::MySql(p) => sqlx::query_scalar::<_, String>(
            "SELECT DISTINCT author_id FROM pull_comments WHERE pull_id = ?",
        )
        .bind(pull_id)
        .fetch_all(p)
        .await
        .map_err(|e| format!("list pull comment author ids failed: {e}")),
        DbPool::Sqlite(p) => sqlx::query_scalar::<_, String>(
            "SELECT DISTINCT author_id FROM pull_comments WHERE pull_id = ?1",
        )
        .bind(pull_id)
        .fetch_all(p)
        .await
        .map_err(|e| format!("list pull comment author ids failed: {e}")),
    }
}

pub(crate) async fn lock_repo_merge_gate_postgres(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    repo_id: &str,
) -> Result<(), String> {
    let locked =
        sqlx::query_scalar::<_, String>("SELECT id FROM repositories WHERE id = $1 FOR UPDATE")
            .bind(repo_id)
            .fetch_optional(&mut **tx)
            .await
            .map_err(|e| format!("lock repository merge gate failed: {e}"))?;
    if locked.is_none() {
        return Err("repository missing while locking merge gate".into());
    }
    Ok(())
}

pub(crate) async fn lock_repo_merge_gate_mysql(
    tx: &mut sqlx::Transaction<'_, sqlx::MySql>,
    repo_id: &str,
) -> Result<(), String> {
    let locked =
        sqlx::query_scalar::<_, String>("SELECT id FROM repositories WHERE id = ? FOR UPDATE")
            .bind(repo_id)
            .fetch_optional(&mut **tx)
            .await
            .map_err(|e| format!("lock repository merge gate failed: {e}"))?;
    if locked.is_none() {
        return Err("repository missing while locking merge gate".into());
    }
    Ok(())
}

pub(crate) async fn lock_repo_merge_gate_sqlite(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    repo_id: &str,
) -> Result<(), String> {
    let locked = sqlx::query("UPDATE repositories SET updated_at = updated_at WHERE id = ?")
        .bind(repo_id)
        .execute(&mut **tx)
        .await
        .map_err(|e| format!("lock repository merge gate failed: {e}"))?;
    if locked.rows_affected() != 1 {
        return Err("repository missing while locking merge gate".into());
    }
    Ok(())
}

/// Merge-publication lease cutoff — mirrors the 15-minute window
/// `recover_pending_publication` applies in oxidean-api-core. A claim whose
/// publication row is older than this with no saved merge SHA belongs to a
/// dead merge attempt and may be released by a gated write. Note this path
/// cannot run `oxidean_git::discard_prepared_merge` (db has no git dep), so
/// a `refs/oxidean/merge-prepared/{claim_id}` journal ref may linger until
/// the API-layer sweeper or next recovery collects it — harmless, since the
/// publication row that authorizes it is gone.
fn stale_merge_claim_cutoff() -> String {
    (chrono::Utc::now() - chrono::Duration::minutes(15))
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

/// Release `claim_id` on `pull_id` inside `tx` when its publication row is
/// stale (`merge_sha IS NULL`, `last_activity_at` older than `cutoff`).
/// Returns `true` when the claim was released — the caller may proceed as if
/// no claim existed. A missing publication row or a fresh/saved one keeps
/// the claim blocking.
async fn release_stale_merge_claim_postgres(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    pull_id: &str,
    claim_id: &str,
    cutoff: &str,
) -> Result<bool, String> {
    let deleted = sqlx::query(
        "DELETE FROM pull_merge_publications \
         WHERE pull_id = $1 AND claim_id = $2 AND merge_sha IS NULL AND last_activity_at < $3",
    )
    .bind(pull_id)
    .bind(claim_id)
    .bind(cutoff)
    .execute(&mut **tx)
    .await
    .map_err(|e| format!("delete stale pull merge publication failed: {e}"))?
    .rows_affected();
    if deleted == 0 {
        return Ok(false);
    }
    sqlx::query(
        "UPDATE pull_requests SET merge_claim_id = NULL WHERE id = $1 AND merge_claim_id = $2",
    )
    .bind(pull_id)
    .bind(claim_id)
    .execute(&mut **tx)
    .await
    .map_err(|e| format!("release stale pull merge claim failed: {e}"))?;
    Ok(true)
}

async fn release_stale_merge_claim_mysql(
    tx: &mut sqlx::Transaction<'_, sqlx::MySql>,
    pull_id: &str,
    claim_id: &str,
    cutoff: &str,
) -> Result<bool, String> {
    let deleted = sqlx::query(
        "DELETE FROM pull_merge_publications \
         WHERE pull_id = ? AND claim_id = ? AND merge_sha IS NULL AND last_activity_at < ?",
    )
    .bind(pull_id)
    .bind(claim_id)
    .bind(cutoff)
    .execute(&mut **tx)
    .await
    .map_err(|e| format!("delete stale pull merge publication failed: {e}"))?
    .rows_affected();
    if deleted == 0 {
        return Ok(false);
    }
    sqlx::query(
        "UPDATE pull_requests SET merge_claim_id = NULL WHERE id = ? AND merge_claim_id = ?",
    )
    .bind(pull_id)
    .bind(claim_id)
    .execute(&mut **tx)
    .await
    .map_err(|e| format!("release stale pull merge claim failed: {e}"))?;
    Ok(true)
}

async fn release_stale_merge_claim_sqlite(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    pull_id: &str,
    claim_id: &str,
    cutoff: &str,
) -> Result<bool, String> {
    let deleted = sqlx::query(
        "DELETE FROM pull_merge_publications \
         WHERE pull_id = ?1 AND claim_id = ?2 AND merge_sha IS NULL AND last_activity_at < ?3",
    )
    .bind(pull_id)
    .bind(claim_id)
    .bind(cutoff)
    .execute(&mut **tx)
    .await
    .map_err(|e| format!("delete stale pull merge publication failed: {e}"))?
    .rows_affected();
    if deleted == 0 {
        return Ok(false);
    }
    sqlx::query(
        "UPDATE pull_requests SET merge_claim_id = NULL WHERE id = ?1 AND merge_claim_id = ?2",
    )
    .bind(pull_id)
    .bind(claim_id)
    .execute(&mut **tx)
    .await
    .map_err(|e| format!("release stale pull merge claim failed: {e}"))?;
    Ok(true)
}

pub(crate) async fn lock_pull_merge_gate_postgres(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    pull_id: &str,
) -> Result<(), String> {
    let repo_id =
        sqlx::query_scalar::<_, String>("SELECT repo_id FROM pull_requests WHERE id = $1")
            .bind(pull_id)
            .fetch_optional(&mut **tx)
            .await
            .map_err(|e| format!("read pull repository for merge gate failed: {e}"))?;
    let Some(repo_id) = repo_id else {
        return Ok(());
    };
    lock_repo_merge_gate_postgres(tx, &repo_id).await?;
    let claim = sqlx::query_scalar::<_, Option<String>>(
        "SELECT merge_claim_id FROM pull_requests WHERE id = $1 FOR UPDATE",
    )
    .bind(pull_id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(|e| format!("lock pull merge gate failed: {e}"))?
    .flatten();
    if let Some(claim_id) = claim {
        // A stranded claim (merge attempt died before saving its merge SHA)
        // must not block writes forever — release it once its publication
        // lease has expired, inside this transaction.
        let cutoff = stale_merge_claim_cutoff();
        if !release_stale_merge_claim_postgres(tx, pull_id, &claim_id, &cutoff).await? {
            return Err(crate::PULL_MERGE_IN_PROGRESS.into());
        }
    }
    Ok(())
}

pub(crate) async fn lock_pull_merge_gate_mysql(
    tx: &mut sqlx::Transaction<'_, sqlx::MySql>,
    pull_id: &str,
) -> Result<(), String> {
    let repo_id = sqlx::query_scalar::<_, String>("SELECT repo_id FROM pull_requests WHERE id = ?")
        .bind(pull_id)
        .fetch_optional(&mut **tx)
        .await
        .map_err(|e| format!("read pull repository for merge gate failed: {e}"))?;
    let Some(repo_id) = repo_id else {
        return Ok(());
    };
    lock_repo_merge_gate_mysql(tx, &repo_id).await?;
    let claim = sqlx::query_scalar::<_, Option<String>>(
        "SELECT merge_claim_id FROM pull_requests WHERE id = ? FOR UPDATE",
    )
    .bind(pull_id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(|e| format!("lock pull merge gate failed: {e}"))?
    .flatten();
    if let Some(claim_id) = claim {
        let cutoff = stale_merge_claim_cutoff();
        if !release_stale_merge_claim_mysql(tx, pull_id, &claim_id, &cutoff).await? {
            return Err(crate::PULL_MERGE_IN_PROGRESS.into());
        }
    }
    Ok(())
}

pub(crate) async fn lock_pull_merge_gate_sqlite(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    pull_id: &str,
) -> Result<(), String> {
    sqlx::query(
        "UPDATE pull_requests SET merge_claim_id = merge_claim_id \
         WHERE id = ?1 AND merge_claim_id IS NULL",
    )
    .bind(pull_id)
    .execute(&mut **tx)
    .await
    .map_err(|e| format!("lock pull merge gate failed: {e}"))?;
    let repo_id =
        sqlx::query_scalar::<_, String>("SELECT repo_id FROM pull_requests WHERE id = ?1")
            .bind(pull_id)
            .fetch_optional(&mut **tx)
            .await
            .map_err(|e| format!("read pull repository for merge gate failed: {e}"))?;
    let Some(repo_id) = repo_id else {
        return Ok(());
    };
    lock_repo_merge_gate_sqlite(tx, &repo_id).await?;
    let claim = sqlx::query_scalar::<_, Option<String>>(
        "SELECT merge_claim_id FROM pull_requests WHERE id = ?1",
    )
    .bind(pull_id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(|e| format!("read pull merge gate failed: {e}"))?
    .flatten();
    if let Some(claim_id) = claim {
        let cutoff = stale_merge_claim_cutoff();
        if !release_stale_merge_claim_sqlite(tx, pull_id, &claim_id, &cutoff).await? {
            return Err(crate::PULL_MERGE_IN_PROGRESS.into());
        }
    }
    Ok(())
}

pub(crate) async fn lock_head_merge_gate_postgres(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    repo_id: &str,
    head_sha: &str,
) -> Result<(), String> {
    lock_repo_merge_gate_postgres(tx, repo_id).await?;
    let claims = sqlx::query_as::<_, (String, Option<String>)>(
        "SELECT id, merge_claim_id FROM pull_requests \
         WHERE repo_id = $1 AND state = 'open' AND head_sha = $2 FOR UPDATE",
    )
    .bind(repo_id)
    .bind(head_sha)
    .fetch_all(&mut **tx)
    .await
    .map_err(|e| format!("lock pull merge gates failed: {e}"))?;
    let cutoff = stale_merge_claim_cutoff();
    let mut blocked = false;
    for (pull_id, claim_id) in claims {
        match claim_id {
            Some(claim_id)
                if release_stale_merge_claim_postgres(tx, &pull_id, &claim_id, &cutoff).await? => {}
            Some(_) => blocked = true,
            None => {}
        }
    }
    if blocked {
        return Err(crate::PULL_MERGE_IN_PROGRESS.into());
    }
    Ok(())
}

pub(crate) async fn lock_head_merge_gate_mysql(
    tx: &mut sqlx::Transaction<'_, sqlx::MySql>,
    repo_id: &str,
    head_sha: &str,
) -> Result<(), String> {
    lock_repo_merge_gate_mysql(tx, repo_id).await?;
    let claims = sqlx::query_as::<_, (String, Option<String>)>(
        "SELECT id, merge_claim_id FROM pull_requests \
         WHERE repo_id = ? AND state = 'open' AND head_sha = ? FOR UPDATE",
    )
    .bind(repo_id)
    .bind(head_sha)
    .fetch_all(&mut **tx)
    .await
    .map_err(|e| format!("lock pull merge gates failed: {e}"))?;
    let cutoff = stale_merge_claim_cutoff();
    let mut blocked = false;
    for (pull_id, claim_id) in claims {
        match claim_id {
            Some(claim_id)
                if release_stale_merge_claim_mysql(tx, &pull_id, &claim_id, &cutoff).await? => {}
            Some(_) => blocked = true,
            None => {}
        }
    }
    if blocked {
        return Err(crate::PULL_MERGE_IN_PROGRESS.into());
    }
    Ok(())
}

pub(crate) async fn lock_head_merge_gate_sqlite(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    repo_id: &str,
    head_sha: &str,
) -> Result<(), String> {
    lock_repo_merge_gate_sqlite(tx, repo_id).await?;
    sqlx::query(
        "UPDATE pull_requests SET merge_claim_id = merge_claim_id \
         WHERE repo_id = ?1 AND state = 'open' AND head_sha = ?2",
    )
    .bind(repo_id)
    .bind(head_sha)
    .execute(&mut **tx)
    .await
    .map_err(|e| format!("lock pull merge gates failed: {e}"))?;
    let claims = sqlx::query_as::<_, (String, Option<String>)>(
        "SELECT id, merge_claim_id FROM pull_requests \
         WHERE repo_id = ?1 AND state = 'open' AND head_sha = ?2",
    )
    .bind(repo_id)
    .bind(head_sha)
    .fetch_all(&mut **tx)
    .await
    .map_err(|e| format!("read pull merge gates failed: {e}"))?;
    let cutoff = stale_merge_claim_cutoff();
    let mut blocked = false;
    for (pull_id, claim_id) in claims {
        match claim_id {
            Some(claim_id)
                if release_stale_merge_claim_sqlite(tx, &pull_id, &claim_id, &cutoff).await? => {}
            Some(_) => blocked = true,
            None => {}
        }
    }
    if blocked {
        return Err(crate::PULL_MERGE_IN_PROGRESS.into());
    }
    Ok(())
}

pub async fn set_pull_comment_resolved(
    pool: &DbPool,
    id: &str,
    resolved: bool,
) -> Result<PullCommentRow, String> {
    let comment = find_pull_comment_by_id(pool, id)
        .await?
        .ok_or_else(|| "resolve pull comment failed: row missing".to_string())?;
    let r = if resolved { 1i64 } else { 0 };
    match pool {
        DbPool::Postgres(p) => {
            let mut tx = p
                .begin()
                .await
                .map_err(|e| format!("begin resolve pull comment transaction failed: {e}"))?;
            lock_pull_merge_gate_postgres(&mut tx, &comment.pull_id).await?;
            sqlx::query("UPDATE pull_comments SET resolved = $2, updated_at = NOW() WHERE id = $1")
                .bind(id)
                .bind(resolved)
                .execute(&mut *tx)
                .await
                .map_err(|e| format!("resolve pull comment failed: {e}"))?;
            tx.commit()
                .await
                .map_err(|e| format!("commit resolve pull comment failed: {e}"))?;
        }
        DbPool::MySql(p) => {
            let mut tx = p
                .begin()
                .await
                .map_err(|e| format!("begin resolve pull comment transaction failed: {e}"))?;
            lock_pull_merge_gate_mysql(&mut tx, &comment.pull_id).await?;
            sqlx::query(
                "UPDATE pull_comments SET resolved = ?, updated_at = UTC_TIMESTAMP() WHERE id = ?",
            )
            .bind(r)
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(|e| format!("resolve pull comment failed: {e}"))?;
            tx.commit()
                .await
                .map_err(|e| format!("commit resolve pull comment failed: {e}"))?;
        }
        DbPool::Sqlite(p) => {
            let mut tx = p
                .begin()
                .await
                .map_err(|e| format!("begin resolve pull comment transaction failed: {e}"))?;
            lock_pull_merge_gate_sqlite(&mut tx, &comment.pull_id).await?;
            sqlx::query(
                "UPDATE pull_comments SET resolved = ?2,
 updated_at = strftime('%Y-%m-%d %H:%M:%S','now') WHERE id = ?1",
            )
            .bind(id)
            .bind(r)
            .execute(&mut *tx)
            .await
            .map_err(|e| format!("resolve pull comment failed: {e}"))?;
            tx.commit()
                .await
                .map_err(|e| format!("commit resolve pull comment failed: {e}"))?;
        }
    }
    find_pull_comment_by_id(pool, id)
        .await?
        .ok_or_else(|| "resolve pull comment failed: row missing".into())
}

pub async fn update_pull_comment_body(
    pool: &DbPool,
    id: &str,
    body: &str,
) -> Result<PullCommentRow, String> {
    match pool {
        DbPool::Postgres(p) => {
            sqlx::query("UPDATE pull_comments SET body = $2, updated_at = NOW() WHERE id = $1")
                .bind(id)
                .bind(body)
                .execute(p)
                .await
                .map_err(|e| format!("update pull comment failed: {e}"))?;
        }
        DbPool::MySql(p) => {
            sqlx::query(
                "UPDATE pull_comments SET body = ?, updated_at = UTC_TIMESTAMP() WHERE id = ?",
            )
            .bind(body)
            .bind(id)
            .execute(p)
            .await
            .map_err(|e| format!("update pull comment failed: {e}"))?;
        }
        DbPool::Sqlite(p) => {
            sqlx::query(
                "UPDATE pull_comments SET body = ?2,
 updated_at = strftime('%Y-%m-%d %H:%M:%S','now') WHERE id = ?1",
            )
            .bind(id)
            .bind(body)
            .execute(p)
            .await
            .map_err(|e| format!("update pull comment failed: {e}"))?;
        }
    }
    find_pull_comment_by_id(pool, id)
        .await?
        .ok_or_else(|| "update pull comment failed: row missing".into())
}

/// Deleting a pull comment cascades its `pull_comment_revisions` rows.
pub async fn delete_pull_comment(pool: &DbPool, id: &str) -> Result<(), String> {
    let comment = find_pull_comment_by_id(pool, id)
        .await?
        .ok_or_else(|| "delete pull comment failed: row missing".to_string())?;
    match pool {
        DbPool::Postgres(p) => {
            let mut tx = p
                .begin()
                .await
                .map_err(|e| format!("begin delete pull comment failed: {e}"))?;
            lock_pull_merge_gate_postgres(&mut tx, &comment.pull_id).await?;
            sqlx::query("DELETE FROM pull_comments WHERE id = $1")
                .bind(id)
                .execute(&mut *tx)
                .await
                .map_err(|e| format!("delete pull comment failed: {e}"))?;
            tx.commit()
                .await
                .map_err(|e| format!("commit delete pull comment failed: {e}"))?;
        }
        DbPool::MySql(p) => {
            let mut tx = p
                .begin()
                .await
                .map_err(|e| format!("begin delete pull comment failed: {e}"))?;
            lock_pull_merge_gate_mysql(&mut tx, &comment.pull_id).await?;
            sqlx::query("DELETE FROM pull_comments WHERE id = ?")
                .bind(id)
                .execute(&mut *tx)
                .await
                .map_err(|e| format!("delete pull comment failed: {e}"))?;
            tx.commit()
                .await
                .map_err(|e| format!("commit delete pull comment failed: {e}"))?;
        }
        DbPool::Sqlite(p) => {
            let mut tx = p
                .begin()
                .await
                .map_err(|e| format!("begin delete pull comment failed: {e}"))?;
            lock_pull_merge_gate_sqlite(&mut tx, &comment.pull_id).await?;
            sqlx::query("DELETE FROM pull_comments WHERE id = ?1")
                .bind(id)
                .execute(&mut *tx)
                .await
                .map_err(|e| format!("delete pull comment failed: {e}"))?;
            tx.commit()
                .await
                .map_err(|e| format!("commit delete pull comment failed: {e}"))?;
        }
    }
    Ok(())
}

macro_rules! map_pull_comment_revision {
    ($row:expr) => {{
        let row = $row;
        CommentRevisionRow {
            id: row
                .try_get("id")
                .map_err(|e| format!("pull comment revision row: {e}"))?,
            comment_id: row
                .try_get("comment_id")
                .map_err(|e| format!("pull comment revision row: {e}"))?,
            editor_id: row
                .try_get("editor_id")
                .map_err(|e| format!("pull comment revision row: {e}"))?,
            body: row
                .try_get("body")
                .map_err(|e| format!("pull comment revision row: {e}"))?,
            created_at: row
                .try_get("created_at")
                .map_err(|e| format!("pull comment revision row: {e}"))?,
        }
    }};
}

const PULL_COMMENT_REV_SELECT_PG: &str = "SELECT id, comment_id, editor_id, body,
       to_char(created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"') AS created_at
FROM pull_comment_revisions";

const PULL_COMMENT_REV_SELECT_MYSQL: &str = "SELECT id, comment_id, editor_id, body,
       DATE_FORMAT(created_at, '%Y-%m-%dT%H:%i:%sZ') AS created_at
FROM pull_comment_revisions";

const PULL_COMMENT_REV_SELECT_SQLITE: &str = "SELECT id, comment_id, editor_id, body,
       strftime('%Y-%m-%dT%H:%M:%SZ', created_at) AS created_at
FROM pull_comment_revisions";

pub async fn insert_pull_comment_revision(
    pool: &DbPool,
    id: &str,
    comment_id: &str,
    editor_id: &str,
    body: &str,
) -> Result<CommentRevisionRow, String> {
    match pool {
        DbPool::Postgres(p) => {
            sqlx::query(
                "INSERT INTO pull_comment_revisions (id, comment_id, editor_id, body, created_at)
VALUES ($1, $2, $3, $4, NOW())",
            )
            .bind(id)
            .bind(comment_id)
            .bind(editor_id)
            .bind(body)
            .execute(p)
            .await
            .map_err(|e| format!("insert pull comment revision failed: {e}"))?;
        }
        DbPool::MySql(p) => {
            sqlx::query(
                "INSERT INTO pull_comment_revisions (id, comment_id, editor_id, body, created_at)
VALUES (?, ?, ?, ?, UTC_TIMESTAMP(6))",
            )
            .bind(id)
            .bind(comment_id)
            .bind(editor_id)
            .bind(body)
            .execute(p)
            .await
            .map_err(|e| format!("insert pull comment revision failed: {e}"))?;
        }
        DbPool::Sqlite(p) => {
            // Fractional seconds so rapid edits stay oldest-first under ORDER BY created_at.
            sqlx::query(
                "INSERT INTO pull_comment_revisions (id, comment_id, editor_id, body, created_at)
VALUES (?1, ?2, ?3, ?4, strftime('%Y-%m-%d %H:%M:%f','now'))",
            )
            .bind(id)
            .bind(comment_id)
            .bind(editor_id)
            .bind(body)
            .execute(p)
            .await
            .map_err(|e| format!("insert pull comment revision failed: {e}"))?;
        }
    }
    list_pull_comment_revisions(pool, comment_id)
        .await?
        .into_iter()
        .find(|r| r.id == id)
        .ok_or_else(|| "insert pull comment revision failed: row missing after insert".into())
}

pub async fn list_pull_comment_revisions(
    pool: &DbPool,
    comment_id: &str,
) -> Result<Vec<CommentRevisionRow>, String> {
    match pool {
        DbPool::Postgres(p) => {
            let q = format!(
                "{PULL_COMMENT_REV_SELECT_PG} WHERE comment_id = $1 ORDER BY created_at ASC, id ASC"
            );
            let rows = sqlx::query(sqlx::AssertSqlSafe(&*q))
                .bind(comment_id)
                .fetch_all(p)
                .await
                .map_err(|e| format!("list pull comment revisions failed: {e}"))?;
            let mut out = Vec::with_capacity(rows.len());
            for r in rows {
                out.push(map_pull_comment_revision!(&r));
            }
            Ok(out)
        }
        DbPool::MySql(p) => {
            let q = format!(
                "{PULL_COMMENT_REV_SELECT_MYSQL} WHERE comment_id = ? ORDER BY created_at ASC, id ASC"
            );
            let rows = sqlx::query(sqlx::AssertSqlSafe(&*q))
                .bind(comment_id)
                .fetch_all(p)
                .await
                .map_err(|e| format!("list pull comment revisions failed: {e}"))?;
            let mut out = Vec::with_capacity(rows.len());
            for r in rows {
                out.push(map_pull_comment_revision!(&r));
            }
            Ok(out)
        }
        DbPool::Sqlite(p) => {
            let q = format!(
                "{PULL_COMMENT_REV_SELECT_SQLITE} WHERE comment_id = ?1 ORDER BY created_at ASC, rowid ASC"
            );
            let rows = sqlx::query(sqlx::AssertSqlSafe(&*q))
                .bind(comment_id)
                .fetch_all(p)
                .await
                .map_err(|e| format!("list pull comment revisions failed: {e}"))?;
            let mut out = Vec::with_capacity(rows.len());
            for r in rows {
                out.push(map_pull_comment_revision!(&r));
            }
            Ok(out)
        }
    }
}

pub async fn mark_pull_line_comments_outdated(pool: &DbPool, pull_id: &str) -> Result<(), String> {
    match pool {
        DbPool::Postgres(p) => {
            let mut tx = p
                .begin()
                .await
                .map_err(|e| format!("begin mark comments outdated failed: {e}"))?;
            lock_pull_merge_gate_postgres(&mut tx, pull_id).await?;
            sqlx::query(
                "UPDATE pull_comments SET outdated = TRUE, updated_at = NOW() WHERE pull_id = $1 AND path IS NOT NULL",
            )
            .bind(pull_id)
            .execute(&mut *tx)
            .await
            .map_err(|e| format!("mark outdated failed: {e}"))?;
            tx.commit()
                .await
                .map_err(|e| format!("commit mark comments outdated failed: {e}"))?;
        }
        DbPool::MySql(p) => {
            let mut tx = p
                .begin()
                .await
                .map_err(|e| format!("begin mark comments outdated failed: {e}"))?;
            lock_pull_merge_gate_mysql(&mut tx, pull_id).await?;
            sqlx::query(
                "UPDATE pull_comments SET outdated = 1, updated_at = UTC_TIMESTAMP() WHERE pull_id = ? AND path IS NOT NULL",
            )
            .bind(pull_id)
            .execute(&mut *tx)
            .await
            .map_err(|e| format!("mark outdated failed: {e}"))?;
            tx.commit()
                .await
                .map_err(|e| format!("commit mark comments outdated failed: {e}"))?;
        }
        DbPool::Sqlite(p) => {
            let mut tx = p
                .begin()
                .await
                .map_err(|e| format!("begin mark comments outdated failed: {e}"))?;
            lock_pull_merge_gate_sqlite(&mut tx, pull_id).await?;
            sqlx::query(
                "UPDATE pull_comments SET outdated = 1, updated_at = strftime('%Y-%m-%d %H:%M:%S','now') WHERE pull_id = ?1 AND path IS NOT NULL",
            )
            .bind(pull_id)
            .execute(&mut *tx)
            .await
            .map_err(|e| format!("mark outdated failed: {e}"))?;
            tx.commit()
                .await
                .map_err(|e| format!("commit mark comments outdated failed: {e}"))?;
        }
    }
    Ok(())
}

/// Set/clear a pull's milestone (`None` clears) — mirrors
/// `milestones::set_issue_milestone` for the pull_requests table.
pub async fn set_pull_milestone(
    pool: &DbPool,
    pull_id: &str,
    milestone_id: Option<&str>,
) -> Result<(), String> {
    match pool {
        DbPool::Postgres(p) => {
            sqlx::query(
                "UPDATE pull_requests SET milestone_id = $1, updated_at = CURRENT_TIMESTAMP WHERE id = $2",
            )
            .bind(milestone_id)
            .bind(pull_id)
            .execute(p)
            .await
            .map_err(|e| format!("set pull milestone failed: {e}"))?;
        }
        DbPool::MySql(p) => {
            sqlx::query(
                "UPDATE pull_requests SET milestone_id = ?, updated_at = CURRENT_TIMESTAMP WHERE id = ?",
            )
            .bind(milestone_id)
            .bind(pull_id)
            .execute(p)
            .await
            .map_err(|e| format!("set pull milestone failed: {e}"))?;
        }
        DbPool::Sqlite(p) => {
            sqlx::query(
                "UPDATE pull_requests SET milestone_id = ?1, updated_at = strftime('%Y-%m-%d %H:%M:%S','now') WHERE id = ?2",
            )
            .bind(milestone_id)
            .bind(pull_id)
            .execute(p)
            .await
            .map_err(|e| format!("set pull milestone failed: {e}"))?;
        }
    }
    Ok(())
}

/// Outcome of [`update_pull_head_sha`]. The head write is the only signal
/// that may drive head-move effects (synchronize fan-out, approval
/// dismissal, merge-queue dequeue) — callers must not infer it from the
/// resolved sha alone, since a delayed callback can resolve the sha another
/// writer already stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PullHeadUpdate {
    /// No write committed — the pull is missing, not open, or its stored
    /// head already equals the requested sha.
    Unchanged,
    /// The head write committed; `disarmed` reports whether an armed
    /// auto-merge was cleared by the move.
    Committed { disarmed: bool },
}

pub async fn update_pull_head_sha(
    pool: &DbPool,
    id: &str,
    head_sha: &str,
) -> Result<PullHeadUpdate, String> {
    match pool {
        DbPool::Postgres(pool) => {
            let mut tx = pool
                .begin()
                .await
                .map_err(|e| format!("begin pull head update: {e}"))?;
            let current = sqlx::query(
                "SELECT auto_merge_method, merge_claim_id, state, head_sha FROM pull_requests WHERE id = $1 FOR UPDATE",
            )
            .bind(id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(|e| format!("lock pull head update: {e}"))?;
            let Some(current) = current else {
                tx.commit()
                    .await
                    .map_err(|e| format!("commit missing pull head update: {e}"))?;
                return Ok(PullHeadUpdate::Unchanged);
            };
            if current
                .try_get::<Option<String>, _>("merge_claim_id")
                .map_err(|e| e.to_string())?
                .is_some()
            {
                tx.rollback()
                    .await
                    .map_err(|e| format!("rollback claimed pull head update: {e}"))?;
                return Err("pull merge publication is in progress".into());
            }
            if current
                .try_get::<String, _>("state")
                .map_err(|e| e.to_string())?
                != "open"
            {
                tx.commit()
                    .await
                    .map_err(|e| format!("commit closed pull head update: {e}"))?;
                return Ok(PullHeadUpdate::Unchanged);
            }
            if current
                .try_get::<String, _>("head_sha")
                .map_err(|e| e.to_string())?
                == head_sha
            {
                tx.commit()
                    .await
                    .map_err(|e| format!("commit unchanged pull head update: {e}"))?;
                return Ok(PullHeadUpdate::Unchanged);
            }
            let disarmed = current
                .try_get::<Option<String>, _>("auto_merge_method")
                .map_err(|e| e.to_string())?
                .is_some();
            let updated = sqlx::query(
                "UPDATE pull_requests SET head_sha = $2, auto_merge_method = NULL, \
                 auto_merge_set_by = NULL, auto_merge_commit_title = NULL, \
                 auto_merge_commit_message = NULL, updated_at = NOW() \
                  WHERE id = $1 AND merge_claim_id IS NULL AND state = 'open'",
            )
            .bind(id)
            .bind(head_sha)
            .execute(&mut *tx)
            .await
            .map_err(|e| format!("update head_sha failed: {e}"))?;
            if updated.rows_affected() != 1 {
                tx.rollback()
                    .await
                    .map_err(|e| format!("rollback pull head update: {e}"))?;
                return Err("pull merge publication is in progress".into());
            }
            tx.commit()
                .await
                .map_err(|e| format!("commit pull head update: {e}"))?;
            Ok(PullHeadUpdate::Committed { disarmed })
        }
        DbPool::MySql(pool) => {
            let mut tx = pool
                .begin()
                .await
                .map_err(|e| format!("begin pull head update: {e}"))?;
            let current = sqlx::query(
                "SELECT auto_merge_method, merge_claim_id, state, head_sha FROM pull_requests WHERE id = ? FOR UPDATE",
            )
            .bind(id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(|e| format!("lock pull head update: {e}"))?;
            let Some(current) = current else {
                tx.commit()
                    .await
                    .map_err(|e| format!("commit missing pull head update: {e}"))?;
                return Ok(PullHeadUpdate::Unchanged);
            };
            if current
                .try_get::<Option<String>, _>("merge_claim_id")
                .map_err(|e| e.to_string())?
                .is_some()
            {
                tx.rollback()
                    .await
                    .map_err(|e| format!("rollback claimed pull head update: {e}"))?;
                return Err("pull merge publication is in progress".into());
            }
            if current
                .try_get::<String, _>("state")
                .map_err(|e| e.to_string())?
                != "open"
            {
                tx.commit()
                    .await
                    .map_err(|e| format!("commit closed pull head update: {e}"))?;
                return Ok(PullHeadUpdate::Unchanged);
            }
            if current
                .try_get::<String, _>("head_sha")
                .map_err(|e| e.to_string())?
                == head_sha
            {
                tx.commit()
                    .await
                    .map_err(|e| format!("commit unchanged pull head update: {e}"))?;
                return Ok(PullHeadUpdate::Unchanged);
            }
            let disarmed = current
                .try_get::<Option<String>, _>("auto_merge_method")
                .map_err(|e| e.to_string())?
                .is_some();
            let updated = sqlx::query(
                "UPDATE pull_requests SET head_sha = ?, auto_merge_method = NULL, \
                 auto_merge_set_by = NULL, auto_merge_commit_title = NULL, \
                 auto_merge_commit_message = NULL, updated_at = UTC_TIMESTAMP() \
                  WHERE id = ? AND merge_claim_id IS NULL AND state = 'open'",
            )
            .bind(head_sha)
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(|e| format!("update head_sha failed: {e}"))?;
            if updated.rows_affected() != 1 {
                tx.rollback()
                    .await
                    .map_err(|e| format!("rollback pull head update: {e}"))?;
                return Err("pull merge publication is in progress".into());
            }
            tx.commit()
                .await
                .map_err(|e| format!("commit pull head update: {e}"))?;
            Ok(PullHeadUpdate::Committed { disarmed })
        }
        DbPool::Sqlite(pool) => {
            let mut tx = pool
                .begin()
                .await
                .map_err(|e| format!("begin pull head update: {e}"))?;
            let lock = sqlx::query(
                "UPDATE pull_requests SET updated_at = updated_at WHERE id = ? AND merge_claim_id IS NULL",
            )
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(|e| format!("lock pull head update: {e}"))?;
            if lock.rows_affected() != 1 {
                let claim = sqlx::query_scalar::<_, Option<String>>(
                    "SELECT merge_claim_id FROM pull_requests WHERE id = ?",
                )
                .bind(id)
                .fetch_optional(&mut *tx)
                .await
                .map_err(|e| format!("read pull merge claim: {e}"))?
                .flatten();
                tx.rollback()
                    .await
                    .map_err(|e| format!("rollback unavailable pull head update: {e}"))?;
                if claim.is_some() {
                    return Err("pull merge publication is in progress".into());
                }
                return Ok(PullHeadUpdate::Unchanged);
            }
            let current = sqlx::query(
                "SELECT auto_merge_method, state, head_sha FROM pull_requests WHERE id = ?",
            )
            .bind(id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(|e| format!("read pull head update state: {e}"))?;
            let Some(current) = current else {
                tx.commit()
                    .await
                    .map_err(|e| format!("commit missing pull head update: {e}"))?;
                return Ok(PullHeadUpdate::Unchanged);
            };
            if current
                .try_get::<String, _>("state")
                .map_err(|e| e.to_string())?
                != "open"
            {
                tx.commit()
                    .await
                    .map_err(|e| format!("commit closed pull head update: {e}"))?;
                return Ok(PullHeadUpdate::Unchanged);
            }
            if current
                .try_get::<String, _>("head_sha")
                .map_err(|e| e.to_string())?
                == head_sha
            {
                tx.commit()
                    .await
                    .map_err(|e| format!("commit unchanged pull head update: {e}"))?;
                return Ok(PullHeadUpdate::Unchanged);
            }
            let disarmed = current
                .try_get::<Option<String>, _>("auto_merge_method")
                .map_err(|e| e.to_string())?
                .is_some();
            let updated = sqlx::query(
                "UPDATE pull_requests SET head_sha = ?2, auto_merge_method = NULL, \
                 auto_merge_set_by = NULL, auto_merge_commit_title = NULL, \
                 auto_merge_commit_message = NULL, updated_at = strftime('%Y-%m-%d %H:%M:%S','now') \
                  WHERE id = ?1 AND merge_claim_id IS NULL AND state = 'open'",
            )
            .bind(id)
            .bind(head_sha)
            .execute(&mut *tx)
            .await
            .map_err(|e| format!("update head_sha failed: {e}"))?;
            if updated.rows_affected() != 1 {
                tx.rollback()
                    .await
                    .map_err(|e| format!("rollback pull head update: {e}"))?;
                return Err("pull merge publication is in progress".into());
            }
            tx.commit()
                .await
                .map_err(|e| format!("commit pull head update: {e}"))?;
            Ok(PullHeadUpdate::Committed { disarmed })
        }
    }
}

#[derive(Debug, Clone)]
pub struct PullReviewRow {
    pub id: String,
    pub pull_id: String,
    pub author_id: String,
    pub state: String,
    pub body: String,
    pub commit_sha: Option<String>,
    pub submitted_at: String,
    pub submission_order: Option<i64>,
    pub dismissed_at: Option<String>,
    pub dismiss_reason: Option<String>,
}

macro_rules! map_pull_review {
    ($row:expr) => {{
        let row = $row;
        PullReviewRow {
            id: row.try_get("id").map_err(|e| format!("pull review: {e}"))?,
            pull_id: row
                .try_get("pull_id")
                .map_err(|e| format!("pull review: {e}"))?,
            author_id: row
                .try_get("author_id")
                .map_err(|e| format!("pull review: {e}"))?,
            state: row
                .try_get("state")
                .map_err(|e| format!("pull review: {e}"))?,
            body: row
                .try_get("body")
                .map_err(|e| format!("pull review: {e}"))?,
            commit_sha: row
                .try_get("commit_sha")
                .map_err(|e| format!("pull review: {e}"))?,
            submitted_at: row
                .try_get("submitted_at")
                .map_err(|e| format!("pull review: {e}"))?,
            submission_order: row
                .try_get("submission_order")
                .map_err(|e| format!("pull review: {e}"))?,
            dismissed_at: row
                .try_get("dismissed_at")
                .map_err(|e| format!("pull review: {e}"))?,
            dismiss_reason: row
                .try_get("dismiss_reason")
                .map_err(|e| format!("pull review: {e}"))?,
        }
    }};
}

const PRV_SELECT_PG: &str = "SELECT id, pull_id, author_id, state, body, commit_sha, submission_order,
       to_char(submitted_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"') AS submitted_at,
       CASE WHEN dismissed_at IS NULL THEN NULL ELSE to_char(dismissed_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"') END AS dismissed_at,
       dismiss_reason
FROM pull_reviews";

const PRV_SELECT_MYSQL: &str = "SELECT id, pull_id, author_id, state, body, commit_sha, submission_order,
       DATE_FORMAT(submitted_at, '%Y-%m-%dT%H:%i:%sZ') AS submitted_at,
       CASE WHEN dismissed_at IS NULL THEN NULL ELSE DATE_FORMAT(dismissed_at, '%Y-%m-%dT%H:%i:%sZ') END AS dismissed_at,
       dismiss_reason
FROM pull_reviews";

const PRV_SELECT_SQLITE: &str = "SELECT id, pull_id, author_id, state, body, commit_sha, submission_order,
       strftime('%Y-%m-%dT%H:%M:%SZ', submitted_at) AS submitted_at,
       CASE WHEN dismissed_at IS NULL THEN NULL ELSE strftime('%Y-%m-%dT%H:%M:%SZ', dismissed_at) END AS dismissed_at,
       dismiss_reason
FROM pull_reviews";

pub async fn insert_pull_review(
    pool: &DbPool,
    id: &str,
    pull_id: &str,
    author_id: &str,
    state: &str,
    body: &str,
    commit_sha: Option<&str>,
) -> Result<PullReviewRow, String> {
    insert_pull_review_with_comments(pool, id, pull_id, author_id, state, body, commit_sha, &[])
        .await
}

#[expect(clippy::too_many_arguments)]
pub async fn insert_pull_review_with_comments(
    pool: &DbPool,
    id: &str,
    pull_id: &str,
    author_id: &str,
    state: &str,
    body: &str,
    commit_sha: Option<&str>,
    comment_ids: &[String],
) -> Result<PullReviewRow, String> {
    match pool {
        DbPool::Postgres(p) => {
            let mut tx = p
                .begin()
                .await
                .map_err(|e| format!("begin pull review transaction failed: {e}"))?;
            lock_pull_merge_gate_postgres(&mut tx, pull_id).await?;
            let submission_order = sqlx::query_scalar::<_, i64>(
                "UPDATE pull_review_submission_order SET last_order = last_order + 1 \
                 WHERE id = 1 RETURNING last_order",
            )
            .fetch_one(&mut *tx)
            .await
            .map_err(|e| format!("allocate pull review submission order failed: {e}"))?;
            sqlx::query(
                "INSERT INTO pull_reviews (id, pull_id, author_id, state, body, commit_sha, submission_order)
 VALUES ($1,$2,$3,$4,$5,$6,$7)",
            )
            .bind(id)
            .bind(pull_id)
            .bind(author_id)
            .bind(state)
            .bind(body)
            .bind(commit_sha)
            .bind(submission_order)
            .execute(&mut *tx)
            .await
            .map_err(|e| format!("insert pull review failed: {e}"))?;
            if !comment_ids.is_empty() {
                let linked = sqlx::query(
                    "UPDATE pull_comments SET review_id = $1, pending = FALSE \
                     WHERE pull_id = $2 AND author_id = $3 AND review_id IS NULL AND id = ANY($4)",
                )
                .bind(id)
                .bind(pull_id)
                .bind(author_id)
                .bind(comment_ids)
                .execute(&mut *tx)
                .await
                .map_err(|e| format!("link pull comments to review failed: {e}"))?;
                if linked.rows_affected() != comment_ids.len() as u64 {
                    return Err("review comments changed during submission".into());
                }
            }
            tx.commit()
                .await
                .map_err(|e| format!("commit pull review failed: {e}"))?;
        }
        DbPool::MySql(p) => {
            let mut tx = p
                .begin()
                .await
                .map_err(|e| format!("begin pull review transaction failed: {e}"))?;
            lock_pull_merge_gate_mysql(&mut tx, pull_id).await?;
            let last_order = sqlx::query_scalar::<_, i64>(
                "SELECT last_order FROM pull_review_submission_order WHERE id = 1 FOR UPDATE",
            )
            .fetch_one(&mut *tx)
            .await
            .map_err(|e| format!("allocate pull review submission order failed: {e}"))?;
            let submission_order = last_order
                .checked_add(1)
                .ok_or_else(|| "pull review submission order overflow".to_string())?;
            sqlx::query("UPDATE pull_review_submission_order SET last_order = ? WHERE id = 1")
                .bind(submission_order)
                .execute(&mut *tx)
                .await
                .map_err(|e| format!("allocate pull review submission order failed: {e}"))?;
            sqlx::query(
                "INSERT INTO pull_reviews (id, pull_id, author_id, state, body, commit_sha, submission_order)
 VALUES (?,?,?,?,?,?,?)",
            )
            .bind(id)
            .bind(pull_id)
            .bind(author_id)
            .bind(state)
            .bind(body)
            .bind(commit_sha)
            .bind(submission_order)
            .execute(&mut *tx)
            .await
            .map_err(|e| format!("insert pull review failed: {e}"))?;
            if !comment_ids.is_empty() {
                let in_list = crate::dialect::in_placeholders(
                    crate::dialect::Dialect::MySql,
                    4,
                    comment_ids.len(),
                );
                let query = format!(
                    "UPDATE pull_comments SET review_id = ?, pending = 0 \
                     WHERE pull_id = ? AND author_id = ? AND review_id IS NULL AND id IN ({in_list})"
                );
                let query = sqlx::query(sqlx::AssertSqlSafe(&*query))
                    .bind(id)
                    .bind(pull_id)
                    .bind(author_id);
                let query = comment_ids.iter().fold(query, |query, id| query.bind(id));
                let linked = query
                    .execute(&mut *tx)
                    .await
                    .map_err(|e| format!("link pull comments to review failed: {e}"))?;
                if linked.rows_affected() != comment_ids.len() as u64 {
                    return Err("review comments changed during submission".into());
                }
            }
            tx.commit()
                .await
                .map_err(|e| format!("commit pull review failed: {e}"))?;
        }
        DbPool::Sqlite(p) => {
            let mut tx = p
                .begin()
                .await
                .map_err(|e| format!("begin pull review transaction failed: {e}"))?;
            lock_pull_merge_gate_sqlite(&mut tx, pull_id).await?;
            let submission_order = sqlx::query_scalar::<_, i64>(
                "UPDATE pull_review_submission_order SET last_order = last_order + 1 \
                 WHERE id = 1 RETURNING last_order",
            )
            .fetch_one(&mut *tx)
            .await
            .map_err(|e| format!("allocate pull review submission order failed: {e}"))?;
            sqlx::query(
                "INSERT INTO pull_reviews (id, pull_id, author_id, state, body, commit_sha, submission_order)
 VALUES (?1,?2,?3,?4,?5,?6,?7)",
            )
            .bind(id)
            .bind(pull_id)
            .bind(author_id)
            .bind(state)
            .bind(body)
            .bind(commit_sha)
            .bind(submission_order)
            .execute(&mut *tx)
            .await
            .map_err(|e| format!("insert pull review failed: {e}"))?;
            if !comment_ids.is_empty() {
                let in_list = crate::dialect::in_placeholders(
                    crate::dialect::Dialect::Sqlite,
                    4,
                    comment_ids.len(),
                );
                let query = format!(
                    "UPDATE pull_comments SET review_id = ?1, pending = 0 \
                     WHERE pull_id = ?2 AND author_id = ?3 AND review_id IS NULL AND id IN ({in_list})"
                );
                let query = sqlx::query(sqlx::AssertSqlSafe(&*query))
                    .bind(id)
                    .bind(pull_id)
                    .bind(author_id);
                let query = comment_ids.iter().fold(query, |query, id| query.bind(id));
                let linked = query
                    .execute(&mut *tx)
                    .await
                    .map_err(|e| format!("link pull comments to review failed: {e}"))?;
                if linked.rows_affected() != comment_ids.len() as u64 {
                    return Err("review comments changed during submission".into());
                }
            }
            tx.commit()
                .await
                .map_err(|e| format!("commit pull review failed: {e}"))?;
        }
    }
    find_pull_review_by_id(pool, id)
        .await?
        .ok_or_else(|| "insert pull review failed: row missing".into())
}

pub async fn find_pull_review_by_id(
    pool: &DbPool,
    id: &str,
) -> Result<Option<PullReviewRow>, String> {
    match pool {
        DbPool::Postgres(p) => {
            let q = format!("{PRV_SELECT_PG} WHERE id = $1");
            let row = sqlx::query(sqlx::AssertSqlSafe(&*q))
                .bind(id)
                .fetch_optional(p)
                .await
                .map_err(|e| format!("find pull review failed: {e}"))?;
            Ok(match row {
                Some(r) => Some(map_pull_review!(&r)),
                None => None,
            })
        }
        DbPool::MySql(p) => {
            let q = format!("{PRV_SELECT_MYSQL} WHERE id = ?");
            let row = sqlx::query(sqlx::AssertSqlSafe(&*q))
                .bind(id)
                .fetch_optional(p)
                .await
                .map_err(|e| format!("find pull review failed: {e}"))?;
            Ok(match row {
                Some(r) => Some(map_pull_review!(&r)),
                None => None,
            })
        }
        DbPool::Sqlite(p) => {
            let q = format!("{PRV_SELECT_SQLITE} WHERE id = ?1");
            let row = sqlx::query(sqlx::AssertSqlSafe(&*q))
                .bind(id)
                .fetch_optional(p)
                .await
                .map_err(|e| format!("find pull review failed: {e}"))?;
            Ok(match row {
                Some(r) => Some(map_pull_review!(&r)),
                None => None,
            })
        }
    }
}

pub async fn list_pull_reviews(pool: &DbPool, pull_id: &str) -> Result<Vec<PullReviewRow>, String> {
    match pool {
        DbPool::Postgres(p) => {
            let q = format!(
                "{PRV_SELECT_PG} WHERE pull_id = $1 ORDER BY CASE WHEN submission_order IS NULL THEN 0 ELSE 1 END ASC, submission_order ASC, submitted_at ASC, id ASC"
            );
            let rows = sqlx::query(sqlx::AssertSqlSafe(&*q))
                .bind(pull_id)
                .fetch_all(p)
                .await
                .map_err(|e| format!("list pull reviews failed: {e}"))?;
            let mut out = Vec::with_capacity(rows.len());
            for r in rows {
                out.push(map_pull_review!(&r));
            }
            Ok(out)
        }
        DbPool::MySql(p) => {
            let q = format!(
                "{PRV_SELECT_MYSQL} WHERE pull_id = ? ORDER BY CASE WHEN submission_order IS NULL THEN 0 ELSE 1 END ASC, submission_order ASC, submitted_at ASC, id ASC"
            );
            let rows = sqlx::query(sqlx::AssertSqlSafe(&*q))
                .bind(pull_id)
                .fetch_all(p)
                .await
                .map_err(|e| format!("list pull reviews failed: {e}"))?;
            let mut out = Vec::with_capacity(rows.len());
            for r in rows {
                out.push(map_pull_review!(&r));
            }
            Ok(out)
        }
        DbPool::Sqlite(p) => {
            let q = format!(
                "{PRV_SELECT_SQLITE} WHERE pull_id = ?1 ORDER BY CASE WHEN submission_order IS NULL THEN 0 ELSE 1 END ASC, submission_order ASC, submitted_at ASC, id ASC"
            );
            let rows = sqlx::query(sqlx::AssertSqlSafe(&*q))
                .bind(pull_id)
                .fetch_all(p)
                .await
                .map_err(|e| format!("list pull reviews failed: {e}"))?;
            let mut out = Vec::with_capacity(rows.len());
            for r in rows {
                out.push(map_pull_review!(&r));
            }
            Ok(out)
        }
    }
}

/// Distinct review author ids for a pull — participant fan-out needs only
/// the ids, not the review rows.
pub async fn list_pull_review_author_ids(
    pool: &DbPool,
    pull_id: &str,
) -> Result<Vec<String>, String> {
    match pool {
        DbPool::Postgres(p) => sqlx::query_scalar::<_, String>(
            "SELECT DISTINCT author_id FROM pull_reviews WHERE pull_id = $1",
        )
        .bind(pull_id)
        .fetch_all(p)
        .await
        .map_err(|e| format!("list pull review author ids failed: {e}")),
        DbPool::MySql(p) => sqlx::query_scalar::<_, String>(
            "SELECT DISTINCT author_id FROM pull_reviews WHERE pull_id = ?",
        )
        .bind(pull_id)
        .fetch_all(p)
        .await
        .map_err(|e| format!("list pull review author ids failed: {e}")),
        DbPool::Sqlite(p) => sqlx::query_scalar::<_, String>(
            "SELECT DISTINCT author_id FROM pull_reviews WHERE pull_id = ?1",
        )
        .bind(pull_id)
        .fetch_all(p)
        .await
        .map_err(|e| format!("list pull review author ids failed: {e}")),
    }
}

/// Batch `list_pull_reviews` — one `IN (...)` round trip for many pulls.
pub async fn list_reviews_for_pulls(
    pool: &DbPool,
    pull_ids: &[String],
) -> Result<Vec<PullReviewRow>, String> {
    if pull_ids.is_empty() {
        return Ok(Vec::new());
    }
    macro_rules! run {
        ($rows:expr) => {{
            let mut out = Vec::with_capacity($rows.len());
            for r in $rows {
                out.push(map_pull_review!(&r));
            }
            Ok(out)
        }};
    }
    match pool {
        DbPool::Postgres(p) => {
            let q = format!(
                "{PRV_SELECT_PG} WHERE pull_id = ANY($1) ORDER BY pull_id ASC, CASE WHEN submission_order IS NULL THEN 0 ELSE 1 END ASC, submission_order ASC, submitted_at ASC, id ASC"
            );
            let rows = sqlx::query(sqlx::AssertSqlSafe(&*q))
                .bind(pull_ids)
                .fetch_all(p)
                .await
                .map_err(|e| format!("list reviews for pulls failed: {e}"))?;
            run!(rows)
        }
        DbPool::MySql(p) => {
            let in_list =
                crate::dialect::in_placeholders(crate::dialect::Dialect::MySql, 1, pull_ids.len());
            let q_str = format!(
                "{PRV_SELECT_MYSQL} WHERE pull_id IN ({in_list}) ORDER BY pull_id ASC, CASE WHEN submission_order IS NULL THEN 0 ELSE 1 END ASC, submission_order ASC, submitted_at ASC, id ASC"
            );
            let q = sqlx::query(sqlx::AssertSqlSafe(&*q_str));
            let q = pull_ids.iter().fold(q, |q, id| q.bind(id));
            let rows = q
                .fetch_all(p)
                .await
                .map_err(|e| format!("list reviews for pulls failed: {e}"))?;
            run!(rows)
        }
        DbPool::Sqlite(p) => {
            let in_list =
                crate::dialect::in_placeholders(crate::dialect::Dialect::Sqlite, 1, pull_ids.len());
            let q_str = format!(
                "{PRV_SELECT_SQLITE} WHERE pull_id IN ({in_list}) ORDER BY pull_id ASC, CASE WHEN submission_order IS NULL THEN 0 ELSE 1 END ASC, submission_order ASC, submitted_at ASC, id ASC"
            );
            let q = sqlx::query(sqlx::AssertSqlSafe(&*q_str));
            let q = pull_ids.iter().fold(q, |q, id| q.bind(id));
            let rows = q
                .fetch_all(p)
                .await
                .map_err(|e| format!("list reviews for pulls failed: {e}"))?;
            run!(rows)
        }
    }
}

pub async fn dismiss_pull_review(
    pool: &DbPool,
    id: &str,
    reason: Option<&str>,
    dismissed_at: &str,
) -> Result<PullReviewRow, String> {
    let review = find_pull_review_by_id(pool, id)
        .await?
        .ok_or_else(|| "dismiss review failed: row missing".to_string())?;
    match pool {
        DbPool::Postgres(p) => {
            let mut tx = p
                .begin()
                .await
                .map_err(|e| format!("begin dismiss review transaction failed: {e}"))?;
            lock_pull_merge_gate_postgres(&mut tx, &review.pull_id).await?;
            sqlx::query(
                "UPDATE pull_reviews SET state = 'dismissed', dismissed_at = $2::timestamptz, dismiss_reason = $3 WHERE id = $1",
            )
            .bind(id)
            .bind(dismissed_at)
            .bind(reason)
            .execute(&mut *tx)
            .await
            .map_err(|e| format!("dismiss review failed: {e}"))?;
            tx.commit()
                .await
                .map_err(|e| format!("commit dismiss review failed: {e}"))?;
        }
        DbPool::MySql(p) => {
            let mut tx = p
                .begin()
                .await
                .map_err(|e| format!("begin dismiss review transaction failed: {e}"))?;
            lock_pull_merge_gate_mysql(&mut tx, &review.pull_id).await?;
            sqlx::query(
                "UPDATE pull_reviews SET state = 'dismissed',
                 dismissed_at = STR_TO_DATE(REPLACE(REPLACE(?, 'T', ' '), 'Z', ''), '%Y-%m-%d %H:%i:%s'),
                 dismiss_reason = ? WHERE id = ?",
            )
            .bind(dismissed_at)
            .bind(reason)
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(|e| format!("dismiss review failed: {e}"))?;
            tx.commit()
                .await
                .map_err(|e| format!("commit dismiss review failed: {e}"))?;
        }
        DbPool::Sqlite(p) => {
            let mut tx = p
                .begin()
                .await
                .map_err(|e| format!("begin dismiss review transaction failed: {e}"))?;
            lock_pull_merge_gate_sqlite(&mut tx, &review.pull_id).await?;
            sqlx::query(
                "UPDATE pull_reviews SET state = 'dismissed', dismissed_at = ?2, dismiss_reason = ?3 WHERE id = ?1",
            )
            .bind(id)
            .bind(dismissed_at)
            .bind(reason)
            .execute(&mut *tx)
            .await
            .map_err(|e| format!("dismiss review failed: {e}"))?;
            tx.commit()
                .await
                .map_err(|e| format!("commit dismiss review failed: {e}"))?;
        }
    }
    find_pull_review_by_id(pool, id)
        .await?
        .ok_or_else(|| "dismiss review failed: row missing".into())
}

pub async fn upsert_review_request(
    pool: &DbPool,
    pull_id: &str,
    user_id: &str,
    requested_by: &str,
) -> Result<bool, String> {
    match pool {
        DbPool::Postgres(p) => sqlx::query(
            "INSERT INTO pull_review_requests (pull_id, user_id, requested_by)
 VALUES ($1,$2,$3) ON CONFLICT (pull_id, user_id) DO NOTHING",
        )
        .bind(pull_id)
        .bind(user_id)
        .bind(requested_by)
        .execute(p)
        .await
        .map(|result| result.rows_affected() > 0),
        DbPool::MySql(p) => sqlx::query(
            "INSERT IGNORE INTO pull_review_requests (pull_id, user_id, requested_by)
 VALUES (?,?,?)",
        )
        .bind(pull_id)
        .bind(user_id)
        .bind(requested_by)
        .execute(p)
        .await
        .map(|result| result.rows_affected() > 0),
        DbPool::Sqlite(p) => sqlx::query(
            "INSERT OR IGNORE INTO pull_review_requests (pull_id, user_id, requested_by)
 VALUES (?1,?2,?3)",
        )
        .bind(pull_id)
        .bind(user_id)
        .bind(requested_by)
        .execute(p)
        .await
        .map(|result| result.rows_affected() > 0),
    }
    .map_err(|e| format!("upsert review request failed: {e}"))
}

pub async fn delete_review_request(
    pool: &DbPool,
    pull_id: &str,
    user_id: &str,
) -> Result<(), String> {
    match pool {
        DbPool::Postgres(p) => {
            sqlx::query("DELETE FROM pull_review_requests WHERE pull_id = $1 AND user_id = $2")
                .bind(pull_id)
                .bind(user_id)
                .execute(p)
                .await
                .map_err(|e| format!("delete review request failed: {e}"))?;
        }
        DbPool::MySql(p) => {
            sqlx::query("DELETE FROM pull_review_requests WHERE pull_id = ? AND user_id = ?")
                .bind(pull_id)
                .bind(user_id)
                .execute(p)
                .await
                .map_err(|e| format!("delete review request failed: {e}"))?;
        }
        DbPool::Sqlite(p) => {
            sqlx::query("DELETE FROM pull_review_requests WHERE pull_id = ?1 AND user_id = ?2")
                .bind(pull_id)
                .bind(user_id)
                .execute(p)
                .await
                .map_err(|e| format!("delete review request failed: {e}"))?;
        }
    }
    Ok(())
}

pub async fn list_review_request_user_ids(
    pool: &DbPool,
    pull_id: &str,
) -> Result<Vec<String>, String> {
    match pool {
        DbPool::Postgres(p) => {
            let rows = sqlx::query("SELECT user_id FROM pull_review_requests WHERE pull_id = $1")
                .bind(pull_id)
                .fetch_all(p)
                .await
                .map_err(|e| format!("list review requests failed: {e}"))?;
            let mut out = Vec::new();
            for r in rows {
                out.push(
                    r.try_get("user_id")
                        .map_err(|e| format!("review request: {e}"))?,
                );
            }
            Ok(out)
        }
        DbPool::MySql(p) => {
            let rows = sqlx::query("SELECT user_id FROM pull_review_requests WHERE pull_id = ?")
                .bind(pull_id)
                .fetch_all(p)
                .await
                .map_err(|e| format!("list review requests failed: {e}"))?;
            let mut out = Vec::new();
            for r in rows {
                out.push(
                    r.try_get("user_id")
                        .map_err(|e| format!("review request: {e}"))?,
                );
            }
            Ok(out)
        }
        DbPool::Sqlite(p) => {
            let rows = sqlx::query("SELECT user_id FROM pull_review_requests WHERE pull_id = ?1")
                .bind(pull_id)
                .fetch_all(p)
                .await
                .map_err(|e| format!("list review requests failed: {e}"))?;
            let mut out = Vec::new();
            for r in rows {
                out.push(
                    r.try_get("user_id")
                        .map_err(|e| format!("review request: {e}"))?,
                );
            }
            Ok(out)
        }
    }
}

/// Whether a pull has a label matching `label` by id or name (case-insensitive name).
pub async fn pull_has_label(pool: &DbPool, pull_id: &str, label: &str) -> Result<bool, String> {
    match pool {
        DbPool::Postgres(p) => {
            let n: i64 = sqlx::query_scalar(
                r#"SELECT COUNT(*)::bigint FROM pull_labels pl
JOIN labels l ON l.id = pl.label_id
WHERE pl.pull_id = $1 AND (pl.label_id = $2 OR lower(l.name) = lower($2))"#,
            )
            .bind(pull_id)
            .bind(label)
            .fetch_one(p)
            .await
            .map_err(|e| format!("pull_has_label: {e}"))?;
            Ok(n > 0)
        }
        DbPool::MySql(p) => {
            let n: i64 = sqlx::query_scalar(
                r#"SELECT COUNT(*) FROM pull_labels pl
JOIN labels l ON l.id = pl.label_id
WHERE pl.pull_id = ? AND (pl.label_id = ? OR LOWER(l.name) = LOWER(?))"#,
            )
            .bind(pull_id)
            .bind(label)
            .bind(label)
            .fetch_one(p)
            .await
            .map_err(|e| format!("pull_has_label: {e}"))?;
            Ok(n > 0)
        }
        DbPool::Sqlite(p) => {
            let n: i64 = sqlx::query_scalar(
                r#"SELECT COUNT(*) FROM pull_labels pl
JOIN labels l ON l.id = pl.label_id
WHERE pl.pull_id = ?1 AND (pl.label_id = ?2 OR lower(l.name) = lower(?2))"#,
            )
            .bind(pull_id)
            .bind(label)
            .fetch_one(p)
            .await
            .map_err(|e| format!("pull_has_label: {e}"))?;
            Ok(n > 0)
        }
    }
}

/// Batch `pull_has_label` — returns the subset of `pull_ids` carrying a label
/// matching `label` by id or name (case-insensitive name).
pub async fn pull_ids_with_label(
    pool: &DbPool,
    pull_ids: &[String],
    label: &str,
) -> Result<Vec<String>, String> {
    if pull_ids.is_empty() {
        return Ok(Vec::new());
    }
    match pool {
        DbPool::Postgres(p) => {
            let rows = sqlx::query_scalar::<_, String>(
                r#"SELECT DISTINCT pl.pull_id FROM pull_labels pl
JOIN labels l ON l.id = pl.label_id
WHERE pl.pull_id = ANY($1) AND (pl.label_id = $2 OR lower(l.name) = lower($2))"#,
            )
            .bind(pull_ids)
            .bind(label)
            .fetch_all(p)
            .await
            .map_err(|e| format!("pull_ids_with_label: {e}"))?;
            Ok(rows)
        }
        DbPool::MySql(p) => {
            let in_list =
                crate::dialect::in_placeholders(crate::dialect::Dialect::MySql, 1, pull_ids.len());
            let q_str = format!(
                r#"SELECT DISTINCT pl.pull_id FROM pull_labels pl
JOIN labels l ON l.id = pl.label_id
WHERE pl.pull_id IN ({in_list}) AND (pl.label_id = ? OR LOWER(l.name) = LOWER(?))"#
            );
            let q = sqlx::query_scalar::<_, String>(sqlx::AssertSqlSafe(&*q_str));
            let q = pull_ids.iter().fold(q, |q, id| q.bind(id));
            let rows = q
                .bind(label)
                .bind(label)
                .fetch_all(p)
                .await
                .map_err(|e| format!("pull_ids_with_label: {e}"))?;
            Ok(rows)
        }
        DbPool::Sqlite(p) => {
            let in_list =
                crate::dialect::in_placeholders(crate::dialect::Dialect::Sqlite, 1, pull_ids.len());
            let label_pos = pull_ids.len() + 1;
            let q_str = format!(
                r#"SELECT DISTINCT pl.pull_id FROM pull_labels pl
JOIN labels l ON l.id = pl.label_id
WHERE pl.pull_id IN ({in_list}) AND (pl.label_id = ?{label_pos} OR lower(l.name) = lower(?{label_pos}))"#
            );
            let q = sqlx::query_scalar::<_, String>(sqlx::AssertSqlSafe(&*q_str));
            let q = pull_ids.iter().fold(q, |q, id| q.bind(id));
            let rows = q
                .bind(label)
                .fetch_all(p)
                .await
                .map_err(|e| format!("pull_ids_with_label: {e}"))?;
            Ok(rows)
        }
    }
}

/// Whether `user_id` is assigned to the pull.
pub async fn pull_has_assignee(
    pool: &DbPool,
    pull_id: &str,
    user_id: &str,
) -> Result<bool, String> {
    match pool {
        DbPool::Postgres(p) => {
            let n: i64 = sqlx::query_scalar(
                "SELECT COUNT(*)::bigint FROM pull_assignees WHERE pull_id = $1 AND user_id = $2",
            )
            .bind(pull_id)
            .bind(user_id)
            .fetch_one(p)
            .await
            .map_err(|e| format!("pull_has_assignee: {e}"))?;
            Ok(n > 0)
        }
        DbPool::MySql(p) => {
            let n: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM pull_assignees WHERE pull_id = ? AND user_id = ?",
            )
            .bind(pull_id)
            .bind(user_id)
            .fetch_one(p)
            .await
            .map_err(|e| format!("pull_has_assignee: {e}"))?;
            Ok(n > 0)
        }
        DbPool::Sqlite(p) => {
            let n: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM pull_assignees WHERE pull_id = ?1 AND user_id = ?2",
            )
            .bind(pull_id)
            .bind(user_id)
            .fetch_one(p)
            .await
            .map_err(|e| format!("pull_has_assignee: {e}"))?;
            Ok(n > 0)
        }
    }
}

/// Assignee row joined to users for pull list / detail.
#[derive(Debug, Clone)]
pub struct PullAssigneeRow {
    pub user_id: String,
    pub username: String,
    pub display_name: String,
}

/// Batch `list_pull_assignees` — one `IN (...)` round trip; `(pull_id, assignee)` pairs.
pub async fn list_pull_assignees_for_pulls(
    pool: &DbPool,
    pull_ids: &[String],
) -> Result<Vec<(String, PullAssigneeRow)>, String> {
    if pull_ids.is_empty() {
        return Ok(Vec::new());
    }
    macro_rules! map_pair {
        ($rows:expr) => {
            $rows
                .into_iter()
                .map(|row| {
                    Ok((
                        row.try_get("pull_id")
                            .map_err(|e| format!("assignee row: {e}"))?,
                        PullAssigneeRow {
                            user_id: row
                                .try_get("user_id")
                                .map_err(|e| format!("assignee row: {e}"))?,
                            username: row
                                .try_get("username")
                                .map_err(|e| format!("assignee row: {e}"))?,
                            display_name: row
                                .try_get("display_name")
                                .map_err(|e| format!("assignee row: {e}"))?,
                        },
                    ))
                })
                .collect::<Result<Vec<_>, String>>()
        };
    }
    match pool {
        DbPool::Postgres(p) => {
            let rows = sqlx::query(
                "SELECT a.pull_id, a.user_id, u.username, u.display_name
FROM pull_assignees a
JOIN users u ON u.id = a.user_id
WHERE a.pull_id = ANY($1)
ORDER BY lower(u.username)",
            )
            .bind(pull_ids)
            .fetch_all(p)
            .await
            .map_err(|e| format!("list pull assignees failed: {e}"))?;
            map_pair!(rows)
        }
        DbPool::MySql(p) => {
            let in_list =
                crate::dialect::in_placeholders(crate::dialect::Dialect::MySql, 1, pull_ids.len());
            let q_str = format!(
                "SELECT a.pull_id, a.user_id, u.username, u.display_name
FROM pull_assignees a
JOIN users u ON u.id = a.user_id
WHERE a.pull_id IN ({in_list})
ORDER BY LOWER(u.username)"
            );
            let q = sqlx::query(sqlx::AssertSqlSafe(&*q_str));
            let q = pull_ids.iter().fold(q, |q, id| q.bind(id));
            let rows = q
                .fetch_all(p)
                .await
                .map_err(|e| format!("list pull assignees failed: {e}"))?;
            map_pair!(rows)
        }
        DbPool::Sqlite(p) => {
            let in_list =
                crate::dialect::in_placeholders(crate::dialect::Dialect::Sqlite, 1, pull_ids.len());
            let q_str = format!(
                "SELECT a.pull_id, a.user_id, u.username, u.display_name
FROM pull_assignees a
JOIN users u ON u.id = a.user_id
WHERE a.pull_id IN ({in_list})
ORDER BY lower(u.username)"
            );
            let q = sqlx::query(sqlx::AssertSqlSafe(&*q_str));
            let q = pull_ids.iter().fold(q, |q, id| q.bind(id));
            let rows = q
                .fetch_all(p)
                .await
                .map_err(|e| format!("list pull assignees failed: {e}"))?;
            map_pair!(rows)
        }
    }
}

/// List assignees for a pull (username ascending).
pub async fn list_pull_assignees(
    pool: &DbPool,
    pull_id: &str,
) -> Result<Vec<PullAssigneeRow>, String> {
    match pool {
        DbPool::Postgres(p) => {
            let rows = sqlx::query(
                "SELECT a.user_id, u.username, u.display_name
FROM pull_assignees a
JOIN users u ON u.id = a.user_id
WHERE a.pull_id = $1
ORDER BY lower(u.username)",
            )
            .bind(pull_id)
            .fetch_all(p)
            .await
            .map_err(|e| format!("list pull assignees failed: {e}"))?;
            rows.into_iter()
                .map(|row| {
                    Ok(PullAssigneeRow {
                        user_id: row
                            .try_get("user_id")
                            .map_err(|e| format!("assignee row: {e}"))?,
                        username: row
                            .try_get("username")
                            .map_err(|e| format!("assignee row: {e}"))?,
                        display_name: row
                            .try_get("display_name")
                            .map_err(|e| format!("assignee row: {e}"))?,
                    })
                })
                .collect()
        }
        DbPool::MySql(p) => {
            let rows = sqlx::query(
                "SELECT a.user_id, u.username, u.display_name
FROM pull_assignees a
JOIN users u ON u.id = a.user_id
WHERE a.pull_id = ?
ORDER BY LOWER(u.username)",
            )
            .bind(pull_id)
            .fetch_all(p)
            .await
            .map_err(|e| format!("list pull assignees failed: {e}"))?;
            rows.into_iter()
                .map(|row| {
                    Ok(PullAssigneeRow {
                        user_id: row
                            .try_get("user_id")
                            .map_err(|e| format!("assignee row: {e}"))?,
                        username: row
                            .try_get("username")
                            .map_err(|e| format!("assignee row: {e}"))?,
                        display_name: row
                            .try_get("display_name")
                            .map_err(|e| format!("assignee row: {e}"))?,
                    })
                })
                .collect()
        }
        DbPool::Sqlite(p) => {
            let rows = sqlx::query(
                "SELECT a.user_id, u.username, u.display_name
FROM pull_assignees a
JOIN users u ON u.id = a.user_id
WHERE a.pull_id = ?1
ORDER BY lower(u.username)",
            )
            .bind(pull_id)
            .fetch_all(p)
            .await
            .map_err(|e| format!("list pull assignees failed: {e}"))?;
            rows.into_iter()
                .map(|row| {
                    Ok(PullAssigneeRow {
                        user_id: row
                            .try_get("user_id")
                            .map_err(|e| format!("assignee row: {e}"))?,
                        username: row
                            .try_get("username")
                            .map_err(|e| format!("assignee row: {e}"))?,
                        display_name: row
                            .try_get("display_name")
                            .map_err(|e| format!("assignee row: {e}"))?,
                    })
                })
                .collect()
        }
    }
}

/// Replace the label set on a pull (M:N via `pull_labels`, WI-0001).
pub async fn set_pull_labels(
    pool: &DbPool,
    pull_id: &str,
    label_ids: &[String],
) -> Result<(), String> {
    let (del, ins): (&str, &str) = match pool {
        DbPool::Postgres(_) => (
            "DELETE FROM pull_labels WHERE pull_id = $1",
            "INSERT INTO pull_labels (pull_id, label_id) VALUES ($1, $2)",
        ),
        DbPool::MySql(_) => (
            "DELETE FROM pull_labels WHERE pull_id = ?",
            "INSERT INTO pull_labels (pull_id, label_id) VALUES (?, ?)",
        ),
        DbPool::Sqlite(_) => (
            "DELETE FROM pull_labels WHERE pull_id = ?1",
            "INSERT INTO pull_labels (pull_id, label_id) VALUES (?1, ?2)",
        ),
    };
    match pool {
        DbPool::Postgres(p) => {
            let mut tx = p.begin().await.map_err(|e| e.to_string())?;
            sqlx::query(del)
                .bind(pull_id)
                .execute(&mut *tx)
                .await
                .map_err(|e| format!("clear pull labels failed: {e}"))?;
            for id in label_ids {
                sqlx::query(ins)
                    .bind(pull_id)
                    .bind(id)
                    .execute(&mut *tx)
                    .await
                    .map_err(|e| format!("insert pull label failed: {e}"))?;
            }
            tx.commit().await.map_err(|e| e.to_string())
        }
        DbPool::MySql(p) => {
            let mut tx = p.begin().await.map_err(|e| e.to_string())?;
            sqlx::query(del)
                .bind(pull_id)
                .execute(&mut *tx)
                .await
                .map_err(|e| format!("clear pull labels failed: {e}"))?;
            for id in label_ids {
                sqlx::query(ins)
                    .bind(pull_id)
                    .bind(id)
                    .execute(&mut *tx)
                    .await
                    .map_err(|e| format!("insert pull label failed: {e}"))?;
            }
            tx.commit().await.map_err(|e| e.to_string())
        }
        DbPool::Sqlite(p) => {
            let mut tx = p.begin().await.map_err(|e| e.to_string())?;
            sqlx::query(del)
                .bind(pull_id)
                .execute(&mut *tx)
                .await
                .map_err(|e| format!("clear pull labels failed: {e}"))?;
            for id in label_ids {
                sqlx::query(ins)
                    .bind(pull_id)
                    .bind(id)
                    .execute(&mut *tx)
                    .await
                    .map_err(|e| format!("insert pull label failed: {e}"))?;
            }
            tx.commit().await.map_err(|e| e.to_string())
        }
    }
}

/// Replace the assignee set on a pull (M:N via `pull_assignees`, WI-0001).
pub async fn set_pull_assignees(
    pool: &DbPool,
    pull_id: &str,
    user_ids: &[String],
) -> Result<(), String> {
    let (del, ins): (&str, &str) = match pool {
        DbPool::Postgres(_) => (
            "DELETE FROM pull_assignees WHERE pull_id = $1",
            "INSERT INTO pull_assignees (pull_id, user_id) VALUES ($1, $2)",
        ),
        DbPool::MySql(_) => (
            "DELETE FROM pull_assignees WHERE pull_id = ?",
            "INSERT INTO pull_assignees (pull_id, user_id) VALUES (?, ?)",
        ),
        DbPool::Sqlite(_) => (
            "DELETE FROM pull_assignees WHERE pull_id = ?1",
            "INSERT INTO pull_assignees (pull_id, user_id) VALUES (?1, ?2)",
        ),
    };
    match pool {
        DbPool::Postgres(p) => {
            let mut tx = p.begin().await.map_err(|e| e.to_string())?;
            sqlx::query(del)
                .bind(pull_id)
                .execute(&mut *tx)
                .await
                .map_err(|e| format!("clear pull assignees failed: {e}"))?;
            for id in user_ids {
                sqlx::query(ins)
                    .bind(pull_id)
                    .bind(id)
                    .execute(&mut *tx)
                    .await
                    .map_err(|e| format!("insert pull assignee failed: {e}"))?;
            }
            tx.commit().await.map_err(|e| e.to_string())
        }
        DbPool::MySql(p) => {
            let mut tx = p.begin().await.map_err(|e| e.to_string())?;
            sqlx::query(del)
                .bind(pull_id)
                .execute(&mut *tx)
                .await
                .map_err(|e| format!("clear pull assignees failed: {e}"))?;
            for id in user_ids {
                sqlx::query(ins)
                    .bind(pull_id)
                    .bind(id)
                    .execute(&mut *tx)
                    .await
                    .map_err(|e| format!("insert pull assignee failed: {e}"))?;
            }
            tx.commit().await.map_err(|e| e.to_string())
        }
        DbPool::Sqlite(p) => {
            let mut tx = p.begin().await.map_err(|e| e.to_string())?;
            sqlx::query(del)
                .bind(pull_id)
                .execute(&mut *tx)
                .await
                .map_err(|e| format!("clear pull assignees failed: {e}"))?;
            for id in user_ids {
                sqlx::query(ins)
                    .bind(pull_id)
                    .bind(id)
                    .execute(&mut *tx)
                    .await
                    .map_err(|e| format!("insert pull assignee failed: {e}"))?;
            }
            tx.commit().await.map_err(|e| e.to_string())
        }
    }
}

/// Upsert or delete a per-user "viewed" mark on a changed file (WI-0001).
pub async fn set_pull_file_view(
    pool: &DbPool,
    pull_id: &str,
    user_id: &str,
    path: &str,
    head_sha: &str,
    viewed: bool,
) -> Result<(), String> {
    if viewed {
        match pool {
            DbPool::Postgres(p) => sqlx::query(
                "INSERT INTO pull_file_views (pull_id, user_id, path, head_sha) \
                 VALUES ($1, $2, $3, $4) \
                 ON CONFLICT (pull_id, user_id, path) DO UPDATE SET head_sha = $4, viewed_at = now()",
            ).bind(pull_id).bind(user_id).bind(path).bind(head_sha).execute(p).await
                .map(|_| ()).map_err(|e| format!("mark pull file viewed failed: {e}")),
            DbPool::MySql(p) => sqlx::query(
                "INSERT INTO pull_file_views (pull_id, user_id, path, head_sha) \
                 VALUES (?, ?, ?, ?) \
                 ON DUPLICATE KEY UPDATE head_sha = VALUES(head_sha), viewed_at = CURRENT_TIMESTAMP",
            ).bind(pull_id).bind(user_id).bind(path).bind(head_sha).execute(p).await
                .map(|_| ()).map_err(|e| format!("mark pull file viewed failed: {e}")),
            DbPool::Sqlite(p) => sqlx::query(
                "INSERT INTO pull_file_views (pull_id, user_id, path, head_sha) \
                 VALUES (?1, ?2, ?3, ?4) \
                 ON CONFLICT (pull_id, user_id, path) DO UPDATE SET head_sha = ?4, viewed_at = strftime('%Y-%m-%d %H:%M:%S','now')",
            ).bind(pull_id).bind(user_id).bind(path).bind(head_sha).execute(p).await
                .map(|_| ()).map_err(|e| format!("mark pull file viewed failed: {e}")),
        }
    } else {
        match pool {
            DbPool::Postgres(p) => sqlx::query(
                "DELETE FROM pull_file_views WHERE pull_id = $1 AND user_id = $2 AND path = $3",
            )
            .bind(pull_id)
            .bind(user_id)
            .bind(path)
            .execute(p)
            .await
            .map(|_| ())
            .map_err(|e| format!("unmark pull file viewed failed: {e}")),
            DbPool::MySql(p) => sqlx::query(
                "DELETE FROM pull_file_views WHERE pull_id = ? AND user_id = ? AND path = ?",
            )
            .bind(pull_id)
            .bind(user_id)
            .bind(path)
            .execute(p)
            .await
            .map(|_| ())
            .map_err(|e| format!("unmark pull file viewed failed: {e}")),
            DbPool::Sqlite(p) => sqlx::query(
                "DELETE FROM pull_file_views WHERE pull_id = ?1 AND user_id = ?2 AND path = ?3",
            )
            .bind(pull_id)
            .bind(user_id)
            .bind(path)
            .execute(p)
            .await
            .map(|_| ())
            .map_err(|e| format!("unmark pull file viewed failed: {e}")),
        }
    }
}

/// Paths the user marked viewed on this pull (WI-0001).
pub async fn list_pull_file_views(
    pool: &DbPool,
    pull_id: &str,
    user_id: &str,
) -> Result<Vec<String>, String> {
    match pool {
        DbPool::Postgres(p) => sqlx::query_scalar(
            "SELECT path FROM pull_file_views WHERE pull_id = $1 AND user_id = $2",
        )
        .bind(pull_id)
        .bind(user_id)
        .fetch_all(p)
        .await
        .map_err(|e| format!("list pull file views failed: {e}")),
        DbPool::MySql(p) => {
            sqlx::query_scalar("SELECT path FROM pull_file_views WHERE pull_id = ? AND user_id = ?")
                .bind(pull_id)
                .bind(user_id)
                .fetch_all(p)
                .await
                .map_err(|e| format!("list pull file views failed: {e}"))
        }
        DbPool::Sqlite(p) => sqlx::query_scalar(
            "SELECT path FROM pull_file_views WHERE pull_id = ?1 AND user_id = ?2",
        )
        .bind(pull_id)
        .bind(user_id)
        .fetch_all(p)
        .await
        .map_err(|e| format!("list pull file views failed: {e}")),
    }
}

/// Attach pull comments to a review (`pull_comments.review_id`), scoped to
/// the pull and the review author — pending-review submission (WI-0001).
pub async fn link_pull_comments_to_review(
    pool: &DbPool,
    pull_id: &str,
    review_id: &str,
    author_id: &str,
    comment_ids: &[String],
) -> Result<(), String> {
    if comment_ids.is_empty() {
        return Ok(());
    }
    match pool {
        DbPool::Postgres(p) => {
            let mut tx = p
                .begin()
                .await
                .map_err(|e| format!("begin link review comments failed: {e}"))?;
            lock_pull_merge_gate_postgres(&mut tx, pull_id).await?;
            sqlx::query(
                "UPDATE pull_comments SET review_id = $1, pending = FALSE \
                 WHERE pull_id = $2 AND author_id = $3 AND review_id IS NULL AND id = ANY($4)",
            )
            .bind(review_id)
            .bind(pull_id)
            .bind(author_id)
            .bind(comment_ids)
            .execute(&mut *tx)
            .await
            .map_err(|e| format!("link pull comments to review failed: {e}"))?;
            tx.commit()
                .await
                .map_err(|e| format!("commit link review comments failed: {e}"))?;
        }
        DbPool::MySql(p) => {
            let mut tx = p
                .begin()
                .await
                .map_err(|e| format!("begin link review comments failed: {e}"))?;
            lock_pull_merge_gate_mysql(&mut tx, pull_id).await?;
            let in_list = crate::dialect::in_placeholders(
                crate::dialect::Dialect::MySql,
                4,
                comment_ids.len(),
            );
            let q_str = format!(
                "UPDATE pull_comments SET review_id = ?, pending = 0 \
                 WHERE pull_id = ? AND author_id = ? AND review_id IS NULL AND id IN ({in_list})"
            );
            let q = sqlx::query(sqlx::AssertSqlSafe(&*q_str))
                .bind(review_id)
                .bind(pull_id)
                .bind(author_id);
            let q = comment_ids.iter().fold(q, |q, id| q.bind(id));
            q.execute(&mut *tx)
                .await
                .map_err(|e| format!("link pull comments to review failed: {e}"))?;
            tx.commit()
                .await
                .map_err(|e| format!("commit link review comments failed: {e}"))?;
        }
        DbPool::Sqlite(p) => {
            let mut tx = p
                .begin()
                .await
                .map_err(|e| format!("begin link review comments failed: {e}"))?;
            lock_pull_merge_gate_sqlite(&mut tx, pull_id).await?;
            let in_list = crate::dialect::in_placeholders(
                crate::dialect::Dialect::Sqlite,
                4,
                comment_ids.len(),
            );
            let q_str = format!(
                "UPDATE pull_comments SET review_id = ?1, pending = 0 \
                 WHERE pull_id = ?2 AND author_id = ?3 AND review_id IS NULL AND id IN ({in_list})"
            );
            let q = sqlx::query(sqlx::AssertSqlSafe(&*q_str))
                .bind(review_id)
                .bind(pull_id)
                .bind(author_id);
            let q = comment_ids.iter().fold(q, |q, id| q.bind(id));
            q.execute(&mut *tx)
                .await
                .map_err(|e| format!("link pull comments to review failed: {e}"))?;
            tx.commit()
                .await
                .map_err(|e| format!("commit link review comments failed: {e}"))?;
        }
    }
    Ok(())
}

/// Latest non-dismissed review commit SHA for (pull, author) — backs
/// `pull.files` `since_review` ("changes since your last review").
pub async fn latest_review_commit_sha(
    pool: &DbPool,
    pull_id: &str,
    author_id: &str,
) -> Result<Option<String>, String> {
    match pool {
        DbPool::Postgres(p) => sqlx::query_scalar::<_, Option<String>>(
            "SELECT commit_sha FROM pull_reviews \
             WHERE pull_id = $1 AND author_id = $2 \
             AND state <> 'dismissed' AND commit_sha IS NOT NULL \
             ORDER BY CASE WHEN submission_order IS NULL THEN 1 ELSE 0 END ASC, submission_order DESC, submitted_at DESC, id DESC LIMIT 1",
        )
        .bind(pull_id)
        .bind(author_id)
        .fetch_optional(p)
        .await
        .map(|v| v.flatten())
        .map_err(|e| format!("latest review sha failed: {e}")),
        DbPool::MySql(p) => sqlx::query_scalar::<_, Option<String>>(
            "SELECT commit_sha FROM pull_reviews \
             WHERE pull_id = ? AND author_id = ? \
             AND state <> 'dismissed' AND commit_sha IS NOT NULL \
             ORDER BY CASE WHEN submission_order IS NULL THEN 1 ELSE 0 END ASC, submission_order DESC, submitted_at DESC, id DESC LIMIT 1",
        )
        .bind(pull_id)
        .bind(author_id)
        .fetch_optional(p)
        .await
        .map(|v| v.flatten())
        .map_err(|e| format!("latest review sha failed: {e}")),
        DbPool::Sqlite(p) => sqlx::query_scalar::<_, Option<String>>(
            "SELECT commit_sha FROM pull_reviews \
             WHERE pull_id = ?1 AND author_id = ?2 \
             AND state <> 'dismissed' AND commit_sha IS NOT NULL \
             ORDER BY CASE WHEN submission_order IS NULL THEN 1 ELSE 0 END ASC, submission_order DESC, submitted_at DESC, id DESC LIMIT 1",
        )
        .bind(pull_id)
        .bind(author_id)
        .fetch_optional(p)
        .await
        .map(|v| v.flatten())
        .map_err(|e| format!("latest review sha failed: {e}")),
    }
}

#[cfg(test)]
mod submission_order_tests {
    use super::insert_pull_review;
    use crate::pool::DbPool;
    use sqlx::{
        sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions},
        Row,
    };
    use std::{sync::Arc, time::Duration};
    use tokio::sync::Barrier;

    #[tokio::test]
    async fn concurrent_review_inserts_store_orders_in_row_insertion_order() {
        const REVIEW_COUNT: usize = 32;

        let file = tempfile::NamedTempFile::new().expect("create database file");
        let options = SqliteConnectOptions::new()
            .filename(file.path())
            .create_if_missing(true)
            .journal_mode(SqliteJournalMode::Wal)
            .busy_timeout(Duration::from_secs(30));
        let sqlite_pool = SqlitePoolOptions::new()
            .max_connections(8)
            .connect_with(options)
            .await
            .expect("connect database");
        sqlx::query("CREATE TABLE repositories (id TEXT PRIMARY KEY, updated_at TEXT)")
            .execute(&sqlite_pool)
            .await
            .expect("create repositories table");
        sqlx::query("INSERT INTO repositories (id, updated_at) VALUES ('repo', 'now')")
            .execute(&sqlite_pool)
            .await
            .expect("insert repository");
        sqlx::query(
            "CREATE TABLE pull_requests (
                id TEXT PRIMARY KEY,
                repo_id TEXT NOT NULL,
                merge_claim_id TEXT
            )",
        )
        .execute(&sqlite_pool)
        .await
        .expect("create pulls table");
        sqlx::query("INSERT INTO pull_requests (id, repo_id) VALUES ('pull', 'repo')")
            .execute(&sqlite_pool)
            .await
            .expect("insert pull");
        sqlx::query(
            "CREATE TABLE pull_reviews (
                id TEXT PRIMARY KEY,
                pull_id TEXT NOT NULL,
                author_id TEXT NOT NULL,
                state TEXT NOT NULL,
                body TEXT NOT NULL,
                commit_sha TEXT,
                submitted_at TEXT NOT NULL DEFAULT '2026-11-23T10:00:00Z',
                submission_order INTEGER UNIQUE,
                dismissed_at TEXT,
                dismiss_reason TEXT
            )",
        )
        .execute(&sqlite_pool)
        .await
        .expect("create reviews table");
        sqlx::query(
            "CREATE TABLE pull_review_submission_order (
                id INTEGER PRIMARY KEY CHECK (id = 1),
                last_order INTEGER NOT NULL
            )",
        )
        .execute(&sqlite_pool)
        .await
        .expect("create order table");
        sqlx::query("INSERT INTO pull_review_submission_order (id, last_order) VALUES (1, 0)")
            .execute(&sqlite_pool)
            .await
            .expect("initialize order");

        let pool = DbPool::Sqlite(sqlite_pool.clone());
        let barrier = Arc::new(Barrier::new(REVIEW_COUNT));
        let mut tasks = Vec::with_capacity(REVIEW_COUNT);
        for index in 0..REVIEW_COUNT {
            let pool = pool.clone();
            let barrier = barrier.clone();
            tasks.push(tokio::spawn(async move {
                let id = format!("review-{index}");
                barrier.wait().await;
                insert_pull_review(&pool, &id, "pull", "author", "commented", "", None).await
            }));
        }
        for task in tasks {
            task.await
                .expect("join review insert")
                .expect("insert review");
        }

        let rows = sqlx::query("SELECT submission_order FROM pull_reviews ORDER BY rowid")
            .fetch_all(&sqlite_pool)
            .await
            .expect("list inserted reviews");
        let orders = rows
            .iter()
            .map(|row| {
                row.try_get::<i64, _>("submission_order")
                    .expect("submission order")
            })
            .collect::<Vec<_>>();
        assert_eq!(orders, (1..=REVIEW_COUNT as i64).collect::<Vec<_>>());
        sqlite_pool.close().await;
    }
}
