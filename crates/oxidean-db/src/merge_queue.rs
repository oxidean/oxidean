//! Merge queue — `merge_queue_entries` is the per-`base_ref` FIFO train
//! (`state` `queued` → `merged` | `dequeued`); `merge_groups` is the tested
//! batch materialized on `refs/heads/gh-readonly-queue/{base}/…` (a merge
//! commit per queued PR, in order). A checking group's `head_sha` fast-
//! forwards `base_ref` when its required checks pass — the tested chain
//! becomes history (GitHub parity).

use sqlx::Row;

use crate::pool::DbPool;

#[derive(Debug, Clone)]
pub struct QueueMergeClaim {
    pub entry_id: String,
    pub pull_id: String,
    pub expected_head_sha: String,
    pub base_ref: String,
    pub claim_id: String,
    pub publication_confirmed: bool,
}

#[derive(Debug, Clone)]
pub struct QueueMergeFinalization {
    pub entry_id: String,
    pub pull_id: String,
    pub expected_head_sha: String,
    pub merge_commit_sha: String,
    pub merged_by: String,
    pub claim_id: String,
    pub publication_confirmed: bool,
}

#[derive(Debug, Clone)]
pub struct MergeQueueEntryRow {
    pub id: String,
    pub repo_id: String,
    pub pull_id: String,
    pub pull_number: i64,
    pub base_ref: String,
    pub position: i64,
    /// `queued` | `merged` | `dequeued`.
    pub state: String,
    pub group_id: Option<String>,
    pub enqueued_by: String,
    pub tested_head_sha: String,
    /// The merge-commit link this PR produced in its group's chain — recorded
    /// on the PR as `merge_commit_sha` when the group lands.
    pub chain_sha: String,
    pub dequeue_reason: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone)]
pub struct MergeGroupRow {
    pub id: String,
    pub repo_id: String,
    /// Bare branch name (no `refs/heads/`).
    pub base_ref: String,
    /// Base tip the chain was built on.
    pub base_sha: String,
    /// `refs/heads/gh-readonly-queue/{base}/group-{id}`.
    pub head_ref: String,
    /// Chain tip — the sha Actions `on: merge_group` runs check out.
    pub head_sha: String,
    /// `checking` | `merged` | `destroyed`.
    pub state: String,
    pub created_at: String,
    pub updated_at: String,
}

macro_rules! map_entry {
    ($row:expr) => {{
        let row = $row;
        MergeQueueEntryRow {
            id: row
                .try_get("id")
                .map_err(|e| format!("mq entry row: {e}"))?,
            repo_id: row
                .try_get("repo_id")
                .map_err(|e| format!("mq entry row: {e}"))?,
            pull_id: row
                .try_get("pull_id")
                .map_err(|e| format!("mq entry row: {e}"))?,
            pull_number: row
                .try_get::<i64, _>("pull_number")
                .or_else(|_| row.try_get::<i32, _>("pull_number").map(i64::from))
                .map_err(|e| format!("mq entry row: {e}"))?,
            base_ref: row
                .try_get("base_ref")
                .map_err(|e| format!("mq entry row: {e}"))?,
            position: row
                .try_get::<i64, _>("position")
                .or_else(|_| row.try_get::<i32, _>("position").map(i64::from))
                .map_err(|e| format!("mq entry row: {e}"))?,
            state: row
                .try_get("state")
                .map_err(|e| format!("mq entry row: {e}"))?,
            group_id: row
                .try_get("group_id")
                .map_err(|e| format!("mq entry row: {e}"))?,
            enqueued_by: row
                .try_get("enqueued_by")
                .map_err(|e| format!("mq entry row: {e}"))?,
            tested_head_sha: row
                .try_get("tested_head_sha")
                .map_err(|e| format!("mq entry row: {e}"))?,
            chain_sha: row
                .try_get("chain_sha")
                .map_err(|e| format!("mq entry row: {e}"))?,
            dequeue_reason: row
                .try_get("dequeue_reason")
                .map_err(|e| format!("mq entry row: {e}"))?,
            created_at: row
                .try_get("created_at")
                .map_err(|e| format!("mq entry row: {e}"))?,
            updated_at: row
                .try_get("updated_at")
                .map_err(|e| format!("mq entry row: {e}"))?,
        }
    }};
}

macro_rules! map_group {
    ($row:expr) => {{
        let row = $row;
        MergeGroupRow {
            id: row
                .try_get("id")
                .map_err(|e| format!("mq group row: {e}"))?,
            repo_id: row
                .try_get("repo_id")
                .map_err(|e| format!("mq group row: {e}"))?,
            base_ref: row
                .try_get("base_ref")
                .map_err(|e| format!("mq group row: {e}"))?,
            base_sha: row
                .try_get("base_sha")
                .map_err(|e| format!("mq group row: {e}"))?,
            head_ref: row
                .try_get("head_ref")
                .map_err(|e| format!("mq group row: {e}"))?,
            head_sha: row
                .try_get("head_sha")
                .map_err(|e| format!("mq group row: {e}"))?,
            state: row
                .try_get("state")
                .map_err(|e| format!("mq group row: {e}"))?,
            created_at: row
                .try_get("created_at")
                .map_err(|e| format!("mq group row: {e}"))?,
            updated_at: row
                .try_get("updated_at")
                .map_err(|e| format!("mq group row: {e}"))?,
        }
    }};
}

const ENTRY_SELECT_PG: &str = "SELECT e.id, e.repo_id, e.pull_id, e.pull_number, e.base_ref, \
       e.position, e.state, e.group_id, e.enqueued_by, e.tested_head_sha, e.chain_sha, e.dequeue_reason, \
       to_char(e.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"') AS created_at, \
       to_char(e.updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"') AS updated_at \
FROM merge_queue_entries e";

const ENTRY_SELECT_MYSQL: &str = "SELECT e.id, e.repo_id, e.pull_id, e.pull_number, e.base_ref, \
       e.position, e.state, e.group_id, e.enqueued_by, e.tested_head_sha, e.chain_sha, e.dequeue_reason, \
       DATE_FORMAT(e.created_at, '%Y-%m-%dT%H:%i:%sZ') AS created_at, \
       DATE_FORMAT(e.updated_at, '%Y-%m-%dT%H:%i:%sZ') AS updated_at \
FROM merge_queue_entries e";

const ENTRY_SELECT_SQLITE: &str = "SELECT e.id, e.repo_id, e.pull_id, e.pull_number, e.base_ref, \
       e.position, e.state, e.group_id, e.enqueued_by, e.tested_head_sha, e.chain_sha, e.dequeue_reason, \
       strftime('%Y-%m-%dT%H:%M:%SZ', e.created_at) AS created_at, \
       strftime('%Y-%m-%dT%H:%M:%SZ', e.updated_at) AS updated_at \
FROM merge_queue_entries e";

const GROUP_SELECT_PG: &str = "SELECT g.id, g.repo_id, g.base_ref, g.base_sha, g.head_ref, \
       g.head_sha, g.state, \
       to_char(g.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"') AS created_at, \
       to_char(g.updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"') AS updated_at \
FROM merge_groups g";

const GROUP_SELECT_MYSQL: &str = "SELECT g.id, g.repo_id, g.base_ref, g.base_sha, g.head_ref, \
       g.head_sha, g.state, \
       DATE_FORMAT(g.created_at, '%Y-%m-%dT%H:%i:%sZ') AS created_at, \
       DATE_FORMAT(g.updated_at, '%Y-%m-%dT%H:%i:%sZ') AS updated_at \
FROM merge_groups g";

const GROUP_SELECT_SQLITE: &str = "SELECT g.id, g.repo_id, g.base_ref, g.base_sha, g.head_ref, \
       g.head_sha, g.state, \
       strftime('%Y-%m-%dT%H:%M:%SZ', g.created_at) AS created_at, \
       strftime('%Y-%m-%dT%H:%M:%SZ', g.updated_at) AS updated_at \
FROM merge_groups g";

/// `updated_at` stamp per dialect — a literal folded into the SET list.
fn now_expr(pool: &DbPool) -> &'static str {
    match pool {
        DbPool::Sqlite(_) => "strftime('%Y-%m-%d %H:%M:%S','now')",
        _ => "CURRENT_TIMESTAMP",
    }
}

// ---------------------------------------------------------------------------
// Entries
// ---------------------------------------------------------------------------

/// Append a pull to the queue tail — `position` derives `MAX(position)+1`
/// over the repo+base_ref train inside the INSERT (single statement; the
/// `(repo_id, base_ref, position)` unique index fails loudly on a race).
pub async fn insert_merge_queue_entry(
    pool: &DbPool,
    id: &str,
    repo_id: &str,
    pull_id: &str,
    pull_number: i64,
    base_ref: &str,
    enqueued_by: &str,
) -> Result<MergeQueueEntryRow, String> {
    match pool {
        DbPool::Postgres(p) => {
            let mut tx = p
                .begin()
                .await
                .map_err(|e| format!("begin insert merge_queue_entry failed: {e}"))?;
            crate::pulls::lock_pull_merge_gate_postgres(&mut tx, pull_id).await?;
            sqlx::query(
                "INSERT INTO merge_queue_entries
                   (id, repo_id, pull_id, pull_number, base_ref, position, state, enqueued_by)
                 SELECT $1, $2, $3, $4, $5,
                        COALESCE(MAX(q.position), 0) + 1, 'queued', $6
                 FROM merge_queue_entries q
                 WHERE q.repo_id = $2 AND q.base_ref = $5",
            )
            .bind(id)
            .bind(repo_id)
            .bind(pull_id)
            .bind(pull_number)
            .bind(base_ref)
            .bind(enqueued_by)
            .execute(&mut *tx)
            .await
            .map_err(|e| format!("insert merge_queue_entry failed: {e}"))?;
            tx.commit()
                .await
                .map_err(|e| format!("commit insert merge_queue_entry failed: {e}"))?;
        }
        DbPool::MySql(p) => {
            let mut tx = p
                .begin()
                .await
                .map_err(|e| format!("begin insert merge_queue_entry failed: {e}"))?;
            crate::pulls::lock_pull_merge_gate_mysql(&mut tx, pull_id).await?;
            // MySQL bars the target table in the INSERT…SELECT source — the
            // derived table materializes it first. `queued_pull` is a
            // maintained (not generated) column: generated expressions cannot
            // reference FK columns on MySQL (error 1215).
            sqlx::query(
                "INSERT INTO merge_queue_entries
                   (id, repo_id, pull_id, pull_number, base_ref, position, state, enqueued_by, queued_pull)
                 SELECT ?, ?, ?, ?, ?, COALESCE(m.pos, 0) + 1, 'queued', ?, ?
                 FROM (SELECT MAX(position) AS pos FROM merge_queue_entries
                       WHERE repo_id = ? AND base_ref = ?) m",
            )
            .bind(id)
            .bind(repo_id)
            .bind(pull_id)
            .bind(pull_number)
            .bind(base_ref)
            .bind(enqueued_by)
            .bind(pull_id)
            .bind(repo_id)
            .bind(base_ref)
            .execute(&mut *tx)
            .await
            .map_err(|e| format!("insert merge_queue_entry failed: {e}"))?;
            tx.commit()
                .await
                .map_err(|e| format!("commit insert merge_queue_entry failed: {e}"))?;
        }
        DbPool::Sqlite(p) => {
            let mut tx = p
                .begin()
                .await
                .map_err(|e| format!("begin insert merge_queue_entry failed: {e}"))?;
            crate::pulls::lock_repo_merge_gate_sqlite(&mut tx, repo_id).await?;
            crate::pulls::lock_pull_merge_gate_sqlite(&mut tx, pull_id).await?;
            sqlx::query(
                "INSERT INTO merge_queue_entries
                   (id, repo_id, pull_id, pull_number, base_ref, position, state, enqueued_by)
                 SELECT ?1, ?2, ?3, ?4, ?5,
                        COALESCE(MAX(q.position), 0) + 1, 'queued', ?6
                 FROM merge_queue_entries q
                 WHERE q.repo_id = ?2 AND q.base_ref = ?5",
            )
            .bind(id)
            .bind(repo_id)
            .bind(pull_id)
            .bind(pull_number)
            .bind(base_ref)
            .bind(enqueued_by)
            .execute(&mut *tx)
            .await
            .map_err(|e| format!("insert merge_queue_entry failed: {e}"))?;
            tx.commit()
                .await
                .map_err(|e| format!("commit insert merge_queue_entry failed: {e}"))?;
        }
    }
    find_merge_queue_entry(pool, id)
        .await?
        .ok_or_else(|| "merge_queue_entry row vanished after insert".to_string())
}

pub async fn find_merge_queue_entry(
    pool: &DbPool,
    id: &str,
) -> Result<Option<MergeQueueEntryRow>, String> {
    match pool {
        DbPool::Postgres(p) => {
            let sql = format!("{ENTRY_SELECT_PG} WHERE e.id = $1");
            match sqlx::query(sqlx::AssertSqlSafe(&*sql))
                .bind(id)
                .fetch_optional(p)
                .await
                .map_err(|e| format!("find merge_queue_entry failed: {e}"))?
            {
                Some(r) => Ok(Some(map_entry!(&r))),
                None => Ok(None),
            }
        }
        DbPool::MySql(p) => {
            let sql = format!("{ENTRY_SELECT_MYSQL} WHERE e.id = ?");
            match sqlx::query(sqlx::AssertSqlSafe(&*sql))
                .bind(id)
                .fetch_optional(p)
                .await
                .map_err(|e| format!("find merge_queue_entry failed: {e}"))?
            {
                Some(r) => Ok(Some(map_entry!(&r))),
                None => Ok(None),
            }
        }
        DbPool::Sqlite(p) => {
            let sql = format!("{ENTRY_SELECT_SQLITE} WHERE e.id = ?1");
            match sqlx::query(sqlx::AssertSqlSafe(&*sql))
                .bind(id)
                .fetch_optional(p)
                .await
                .map_err(|e| format!("find merge_queue_entry failed: {e}"))?
            {
                Some(r) => Ok(Some(map_entry!(&r))),
                None => Ok(None),
            }
        }
    }
}

/// The pull's live (`queued`) queue slot, if any — the partial unique index
/// keeps this a single row.
pub async fn find_queued_entry_for_pull(
    pool: &DbPool,
    pull_id: &str,
) -> Result<Option<MergeQueueEntryRow>, String> {
    match pool {
        DbPool::Postgres(p) => {
            let sql = format!("{ENTRY_SELECT_PG} WHERE e.pull_id = $1 AND e.state = 'queued'");
            match sqlx::query(sqlx::AssertSqlSafe(&*sql))
                .bind(pull_id)
                .fetch_optional(p)
                .await
                .map_err(|e| format!("find queued mq entry failed: {e}"))?
            {
                Some(r) => Ok(Some(map_entry!(&r))),
                None => Ok(None),
            }
        }
        DbPool::MySql(p) => {
            let sql = format!("{ENTRY_SELECT_MYSQL} WHERE e.pull_id = ? AND e.state = 'queued'");
            match sqlx::query(sqlx::AssertSqlSafe(&*sql))
                .bind(pull_id)
                .fetch_optional(p)
                .await
                .map_err(|e| format!("find queued mq entry failed: {e}"))?
            {
                Some(r) => Ok(Some(map_entry!(&r))),
                None => Ok(None),
            }
        }
        DbPool::Sqlite(p) => {
            let sql = format!("{ENTRY_SELECT_SQLITE} WHERE e.pull_id = ?1 AND e.state = 'queued'");
            match sqlx::query(sqlx::AssertSqlSafe(&*sql))
                .bind(pull_id)
                .fetch_optional(p)
                .await
                .map_err(|e| format!("find queued mq entry failed: {e}"))?
            {
                Some(r) => Ok(Some(map_entry!(&r))),
                None => Ok(None),
            }
        }
    }
}

/// The pull's queue slot by repo-visible number (dequeue resolves this way —
/// GitHub's "remove from queue" acts on the PR).
pub async fn find_merge_queue_entry_for_pull_number(
    pool: &DbPool,
    repo_id: &str,
    pull_number: i64,
    state: &str,
) -> Result<Option<MergeQueueEntryRow>, String> {
    match pool {
        DbPool::Postgres(p) => {
            let sql = format!(
                "{ENTRY_SELECT_PG} WHERE e.repo_id = $1 AND e.pull_number = $2 AND e.state = $3 \
                   ORDER BY e.position DESC LIMIT 1"
            );
            match sqlx::query(sqlx::AssertSqlSafe(&*sql))
                .bind(repo_id)
                .bind(pull_number)
                .bind(state)
                .fetch_optional(p)
                .await
                .map_err(|e| format!("find mq entry by number failed: {e}"))?
            {
                Some(r) => Ok(Some(map_entry!(&r))),
                None => Ok(None),
            }
        }
        DbPool::MySql(p) => {
            let sql = format!(
                "{ENTRY_SELECT_MYSQL} WHERE e.repo_id = ? AND e.pull_number = ? AND e.state = ? \
                   ORDER BY e.position DESC LIMIT 1"
            );
            match sqlx::query(sqlx::AssertSqlSafe(&*sql))
                .bind(repo_id)
                .bind(pull_number)
                .bind(state)
                .fetch_optional(p)
                .await
                .map_err(|e| format!("find mq entry by number failed: {e}"))?
            {
                Some(r) => Ok(Some(map_entry!(&r))),
                None => Ok(None),
            }
        }
        DbPool::Sqlite(p) => {
            let sql = format!(
                "{ENTRY_SELECT_SQLITE} WHERE e.repo_id = ?1 AND e.pull_number = ?2 AND e.state = ?3 \
                   ORDER BY e.position DESC LIMIT 1"
            );
            match sqlx::query(sqlx::AssertSqlSafe(&*sql))
                .bind(repo_id)
                .bind(pull_number)
                .bind(state)
                .fetch_optional(p)
                .await
                .map_err(|e| format!("find mq entry by number failed: {e}"))?
            {
                Some(r) => Ok(Some(map_entry!(&r))),
                None => Ok(None),
            }
        }
    }
}

/// The pull's newest queue row in any state — `merge_queue.get` uses it to
/// surface *why* an unqueued PR left the train (`dequeue_reason`).
pub async fn find_latest_merge_queue_entry_for_pull_number(
    pool: &DbPool,
    repo_id: &str,
    pull_number: i64,
) -> Result<Option<MergeQueueEntryRow>, String> {
    match pool {
        DbPool::Postgres(p) => {
            let sql = format!(
                "{ENTRY_SELECT_PG} WHERE e.repo_id = $1 AND e.pull_number = $2 \
                   ORDER BY e.created_at DESC, e.position DESC LIMIT 1"
            );
            match sqlx::query(sqlx::AssertSqlSafe(&*sql))
                .bind(repo_id)
                .bind(pull_number)
                .fetch_optional(p)
                .await
                .map_err(|e| format!("find latest mq entry failed: {e}"))?
            {
                Some(r) => Ok(Some(map_entry!(&r))),
                None => Ok(None),
            }
        }
        DbPool::MySql(p) => {
            let sql = format!(
                "{ENTRY_SELECT_MYSQL} WHERE e.repo_id = ? AND e.pull_number = ? \
                   ORDER BY e.created_at DESC, e.position DESC LIMIT 1"
            );
            match sqlx::query(sqlx::AssertSqlSafe(&*sql))
                .bind(repo_id)
                .bind(pull_number)
                .fetch_optional(p)
                .await
                .map_err(|e| format!("find latest mq entry failed: {e}"))?
            {
                Some(r) => Ok(Some(map_entry!(&r))),
                None => Ok(None),
            }
        }
        DbPool::Sqlite(p) => {
            let sql = format!(
                "{ENTRY_SELECT_SQLITE} WHERE e.repo_id = ?1 AND e.pull_number = ?2 \
                   ORDER BY e.created_at DESC, e.position DESC LIMIT 1"
            );
            match sqlx::query(sqlx::AssertSqlSafe(&*sql))
                .bind(repo_id)
                .bind(pull_number)
                .fetch_optional(p)
                .await
                .map_err(|e| format!("find latest mq entry failed: {e}"))?
            {
                Some(r) => Ok(Some(map_entry!(&r))),
                None => Ok(None),
            }
        }
    }
}

/// Train slice in position order — `state` filters (`"queued"` lists the
/// live queue). `base_ref` empty-string lists every queued train in the repo
/// (head-move dequeue scans this).
pub async fn list_merge_queue_entries(
    pool: &DbPool,
    repo_id: &str,
    base_ref: &str,
    state: &str,
) -> Result<Vec<MergeQueueEntryRow>, String> {
    match pool {
        DbPool::Postgres(p) => {
            let sql = format!(
                "{ENTRY_SELECT_PG} WHERE e.repo_id = $1 AND ($2 = '' OR e.base_ref = $2) \
                   AND ($3 = '' OR e.state = $3) ORDER BY e.position ASC"
            );
            let mut out = Vec::new();
            for row in sqlx::query(sqlx::AssertSqlSafe(&*sql))
                .bind(repo_id)
                .bind(base_ref)
                .bind(state)
                .fetch_all(p)
                .await
                .map_err(|e| format!("list merge_queue_entries failed: {e}"))?
            {
                out.push(map_entry!(&row));
            }
            Ok(out)
        }
        DbPool::MySql(p) => {
            // `?` placeholders are positional — unlike `?2`/`$2` each use
            // needs its own bind.
            let sql = format!(
                "{ENTRY_SELECT_MYSQL} WHERE e.repo_id = ? AND (? = '' OR e.base_ref = ?) \
                   AND (? = '' OR e.state = ?) ORDER BY e.position ASC"
            );
            let mut out = Vec::new();
            for row in sqlx::query(sqlx::AssertSqlSafe(&*sql))
                .bind(repo_id)
                .bind(base_ref)
                .bind(base_ref)
                .bind(state)
                .bind(state)
                .fetch_all(p)
                .await
                .map_err(|e| format!("list merge_queue_entries failed: {e}"))?
            {
                out.push(map_entry!(&row));
            }
            Ok(out)
        }
        DbPool::Sqlite(p) => {
            let sql = format!(
                "{ENTRY_SELECT_SQLITE} WHERE e.repo_id = ?1 AND (?2 = '' OR e.base_ref = ?2) \
                   AND (?3 = '' OR e.state = ?3) ORDER BY e.position ASC"
            );
            let mut out = Vec::new();
            for row in sqlx::query(sqlx::AssertSqlSafe(&*sql))
                .bind(repo_id)
                .bind(base_ref)
                .bind(state)
                .fetch_all(p)
                .await
                .map_err(|e| format!("list merge_queue_entries failed: {e}"))?
            {
                out.push(map_entry!(&row));
            }
            Ok(out)
        }
    }
}

/// Entries riding a specific group, in position order.
pub async fn list_merge_queue_entries_for_group(
    pool: &DbPool,
    group_id: &str,
) -> Result<Vec<MergeQueueEntryRow>, String> {
    match pool {
        DbPool::Postgres(p) => {
            let sql = format!("{ENTRY_SELECT_PG} WHERE e.group_id = $1 ORDER BY e.position ASC");
            let mut out = Vec::new();
            for row in sqlx::query(sqlx::AssertSqlSafe(&*sql))
                .bind(group_id)
                .fetch_all(p)
                .await
                .map_err(|e| format!("list group mq entries failed: {e}"))?
            {
                out.push(map_entry!(&row));
            }
            Ok(out)
        }
        DbPool::MySql(p) => {
            let sql = format!("{ENTRY_SELECT_MYSQL} WHERE e.group_id = ? ORDER BY e.position ASC");
            let mut out = Vec::new();
            for row in sqlx::query(sqlx::AssertSqlSafe(&*sql))
                .bind(group_id)
                .fetch_all(p)
                .await
                .map_err(|e| format!("list group mq entries failed: {e}"))?
            {
                out.push(map_entry!(&row));
            }
            Ok(out)
        }
        DbPool::Sqlite(p) => {
            let sql =
                format!("{ENTRY_SELECT_SQLITE} WHERE e.group_id = ?1 ORDER BY e.position ASC");
            let mut out = Vec::new();
            for row in sqlx::query(sqlx::AssertSqlSafe(&*sql))
                .bind(group_id)
                .fetch_all(p)
                .await
                .map_err(|e| format!("list group mq entries failed: {e}"))?
            {
                out.push(map_entry!(&row));
            }
            Ok(out)
        }
    }
}

async fn dequeue_entry_if_unclaimed(
    pool: &DbPool,
    id: &str,
    dequeue_reason: &str,
    expected_pull_id: Option<&str>,
    expected_group_id: Option<&str>,
    expected_draft: Option<bool>,
) -> Result<Option<MergeQueueEntryRow>, String> {
    let now = now_expr(pool);
    match pool {
        DbPool::Postgres(conn) => {
            let mut tx = conn
                .begin()
                .await
                .map_err(|e| format!("begin mq dequeue: {e}"))?;
            let entry = sqlx::query_as::<_, (String, Option<String>)>(
                "SELECT pull_id, group_id FROM merge_queue_entries WHERE id = $1 AND state = 'queued' FOR UPDATE",
            )
            .bind(id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(|e| format!("lock mq entry: {e}"))?;
            let Some((pull_id, group_id)) = entry else {
                tx.rollback()
                    .await
                    .map_err(|e| format!("rollback mq dequeue: {e}"))?;
                return Ok(None);
            };
            if expected_pull_id.is_some_and(|expected| expected != pull_id)
                || expected_group_id.is_some_and(|expected| group_id.as_deref() != Some(expected))
            {
                tx.rollback()
                    .await
                    .map_err(|e| format!("rollback stale mq dequeue: {e}"))?;
                return Ok(None);
            }
            let claim = sqlx::query_scalar::<_, Option<String>>(
                "SELECT merge_claim_id FROM pull_requests WHERE id = $1 FOR UPDATE",
            )
            .bind(&pull_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(|e| format!("lock pull for mq dequeue: {e}"))?;
            if claim.flatten().is_some() {
                tx.rollback()
                    .await
                    .map_err(|e| format!("rollback claimed mq dequeue: {e}"))?;
                return find_merge_queue_entry(pool, id).await;
            }
            if let Some(expected_draft) = expected_draft {
                let draft = sqlx::query_scalar::<_, bool>(
                    "SELECT draft FROM pull_requests WHERE id = $1 FOR UPDATE",
                )
                .bind(&pull_id)
                .fetch_optional(&mut *tx)
                .await
                .map_err(|e| format!("read pull draft for mq dequeue: {e}"))?
                .unwrap_or(false);
                if draft != expected_draft {
                    tx.rollback()
                        .await
                        .map_err(|e| format!("rollback stale mq dequeue: {e}"))?;
                    return Ok(None);
                }
            }
            let group_clause = if expected_group_id.is_some() {
                " AND group_id = $3"
            } else {
                ""
            };
            let mut update = sqlx::query(sqlx::AssertSqlSafe(&*format!("UPDATE merge_queue_entries SET state = 'dequeued', dequeue_reason = $1, updated_at = {now} WHERE id = $2 AND state = 'queued'{group_clause}")))
                .bind(dequeue_reason)
                .bind(id);
            if let Some(group_id) = expected_group_id {
                update = update.bind(group_id);
            }
            if update
                .execute(&mut *tx)
                .await
                .map_err(|e| format!("dequeue mq entry: {e}"))?
                .rows_affected()
                != 1
            {
                tx.rollback()
                    .await
                    .map_err(|e| format!("rollback stale mq dequeue: {e}"))?;
                return Ok(None);
            }
            tx.commit()
                .await
                .map_err(|e| format!("commit mq dequeue: {e}"))?;
        }
        DbPool::MySql(conn) => {
            let mut tx = conn
                .begin()
                .await
                .map_err(|e| format!("begin mq dequeue: {e}"))?;
            let entry = sqlx::query_as::<_, (String, Option<String>)>(
                "SELECT pull_id, group_id FROM merge_queue_entries WHERE id = ? AND state = 'queued' FOR UPDATE",
            )
            .bind(id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(|e| format!("lock mq entry: {e}"))?;
            let Some((pull_id, group_id)) = entry else {
                tx.rollback()
                    .await
                    .map_err(|e| format!("rollback mq dequeue: {e}"))?;
                return Ok(None);
            };
            if expected_pull_id.is_some_and(|expected| expected != pull_id)
                || expected_group_id.is_some_and(|expected| group_id.as_deref() != Some(expected))
            {
                tx.rollback()
                    .await
                    .map_err(|e| format!("rollback stale mq dequeue: {e}"))?;
                return Ok(None);
            }
            let claim = sqlx::query_scalar::<_, Option<String>>(
                "SELECT merge_claim_id FROM pull_requests WHERE id = ? FOR UPDATE",
            )
            .bind(&pull_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(|e| format!("lock pull for mq dequeue: {e}"))?;
            if claim.flatten().is_some() {
                tx.rollback()
                    .await
                    .map_err(|e| format!("rollback claimed mq dequeue: {e}"))?;
                return find_merge_queue_entry(pool, id).await;
            }
            if let Some(expected_draft) = expected_draft {
                let draft = sqlx::query_scalar::<_, bool>(
                    "SELECT draft FROM pull_requests WHERE id = ? FOR UPDATE",
                )
                .bind(&pull_id)
                .fetch_optional(&mut *tx)
                .await
                .map_err(|e| format!("read pull draft for mq dequeue: {e}"))?
                .unwrap_or(false);
                if draft != expected_draft {
                    tx.rollback()
                        .await
                        .map_err(|e| format!("rollback stale mq dequeue: {e}"))?;
                    return Ok(None);
                }
            }
            let group_clause = if expected_group_id.is_some() {
                " AND group_id = ?"
            } else {
                ""
            };
            let mut update = sqlx::query(sqlx::AssertSqlSafe(&*format!("UPDATE merge_queue_entries SET state = 'dequeued', dequeue_reason = ?, queued_pull = NULL, updated_at = {now} WHERE id = ? AND state = 'queued'{group_clause}")))
                .bind(dequeue_reason)
                .bind(id);
            if let Some(group_id) = expected_group_id {
                update = update.bind(group_id);
            }
            if update
                .execute(&mut *tx)
                .await
                .map_err(|e| format!("dequeue mq entry: {e}"))?
                .rows_affected()
                != 1
            {
                tx.rollback()
                    .await
                    .map_err(|e| format!("rollback stale mq dequeue: {e}"))?;
                return Ok(None);
            }
            tx.commit()
                .await
                .map_err(|e| format!("commit mq dequeue: {e}"))?;
        }
        DbPool::Sqlite(conn) => {
            let mut tx = conn
                .begin()
                .await
                .map_err(|e| format!("begin mq dequeue: {e}"))?;
            let locked = sqlx::query(
                "UPDATE merge_queue_entries SET state = state WHERE id = ? AND state = 'queued'",
            )
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(|e| format!("lock mq entry: {e}"))?;
            if locked.rows_affected() != 1 {
                tx.rollback()
                    .await
                    .map_err(|e| format!("rollback mq dequeue: {e}"))?;
                return Ok(None);
            }
            let entry = sqlx::query_as::<_, (String, Option<String>)>(
                "SELECT pull_id, group_id FROM merge_queue_entries WHERE id = ? AND state = 'queued'",
            )
            .bind(id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(|e| format!("read mq pull: {e}"))?;
            let Some((pull_id, group_id)) = entry else {
                tx.rollback()
                    .await
                    .map_err(|e| format!("rollback mq dequeue: {e}"))?;
                return Ok(None);
            };
            if expected_pull_id.is_some_and(|expected| expected != pull_id)
                || expected_group_id.is_some_and(|expected| group_id.as_deref() != Some(expected))
            {
                tx.rollback()
                    .await
                    .map_err(|e| format!("rollback stale mq dequeue: {e}"))?;
                return Ok(None);
            }
            let claim = sqlx::query_scalar::<_, Option<String>>(
                "SELECT merge_claim_id FROM pull_requests WHERE id = ?",
            )
            .bind(&pull_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(|e| format!("read pull claim: {e}"))?;
            if claim.flatten().is_some() {
                tx.rollback()
                    .await
                    .map_err(|e| format!("rollback claimed mq dequeue: {e}"))?;
                return find_merge_queue_entry(pool, id).await;
            }
            if let Some(expected_draft) = expected_draft {
                let draft =
                    sqlx::query_scalar::<_, bool>("SELECT draft FROM pull_requests WHERE id = ?")
                        .bind(&pull_id)
                        .fetch_optional(&mut *tx)
                        .await
                        .map_err(|e| format!("read pull draft for mq dequeue: {e}"))?
                        .unwrap_or(false);
                if draft != expected_draft {
                    tx.rollback()
                        .await
                        .map_err(|e| format!("rollback stale mq dequeue: {e}"))?;
                    return Ok(None);
                }
            }
            let group_clause = if expected_group_id.is_some() {
                " AND group_id = ?"
            } else {
                ""
            };
            let mut update = sqlx::query(sqlx::AssertSqlSafe(&*format!("UPDATE merge_queue_entries SET state = 'dequeued', dequeue_reason = ?, updated_at = {now} WHERE id = ? AND state = 'queued'{group_clause}")))
                .bind(dequeue_reason)
                .bind(id);
            if let Some(group_id) = expected_group_id {
                update = update.bind(group_id);
            }
            if update
                .execute(&mut *tx)
                .await
                .map_err(|e| format!("dequeue mq entry: {e}"))?
                .rows_affected()
                != 1
            {
                tx.rollback()
                    .await
                    .map_err(|e| format!("rollback stale mq dequeue: {e}"))?;
                return Ok(None);
            }
            tx.commit()
                .await
                .map_err(|e| format!("commit mq dequeue: {e}"))?;
        }
    }
    find_merge_queue_entry(pool, id).await
}

/// Terminal-state an entry — `merged` | `dequeued` (reason records why:
/// `removed`, `failed_checks`, `head_moved`, `closed`).
pub async fn dequeue_merge_queue_entry_for_draft_transition(
    pool: &DbPool,
    id: &str,
    pull_id: &str,
    dequeue_reason: &str,
) -> Result<Option<MergeQueueEntryRow>, String> {
    dequeue_entry_if_unclaimed(pool, id, dequeue_reason, Some(pull_id), None, Some(true)).await
}

pub async fn dequeue_merge_queue_entry_for_group_member(
    pool: &DbPool,
    id: &str,
    pull_id: &str,
    group_id: &str,
    dequeue_reason: &str,
) -> Result<Option<MergeQueueEntryRow>, String> {
    dequeue_entry_if_unclaimed(
        pool,
        id,
        dequeue_reason,
        Some(pull_id),
        Some(group_id),
        None,
    )
    .await
}

pub async fn set_merge_queue_entry_state(
    pool: &DbPool,
    id: &str,
    state: &str,
    dequeue_reason: &str,
) -> Result<Option<MergeQueueEntryRow>, String> {
    if state == "dequeued" {
        return dequeue_entry_if_unclaimed(pool, id, dequeue_reason, None, None, None).await;
    }
    let now = now_expr(pool);
    match pool {
        DbPool::Postgres(p) => {
            let sql = format!(
                "UPDATE merge_queue_entries SET state = $1, dequeue_reason = $2, \
                   updated_at = {now} WHERE id = $3 \
                   AND ($1 <> 'dequeued' OR NOT EXISTS (SELECT 1 FROM pull_requests p WHERE p.id = merge_queue_entries.pull_id AND p.merge_claim_id IS NOT NULL))"
            );
            sqlx::query(sqlx::AssertSqlSafe(&*sql))
                .bind(state)
                .bind(dequeue_reason)
                .bind(id)
                .execute(p)
                .await
                .map_err(|e| format!("set mq entry state failed: {e}"))?;
        }
        DbPool::MySql(p) => {
            // `queued_pull` is maintained (not generated — see insert): keep
            // the live-entry uniqueness guard in sync with state transitions.
            let sql = format!(
                "UPDATE merge_queue_entries SET state = ?, dequeue_reason = ?, \
                   queued_pull = IF(? = 'queued', pull_id, NULL), \
                   updated_at = {now} WHERE id = ? \
                   AND (? <> 'dequeued' OR NOT EXISTS (SELECT 1 FROM pull_requests p WHERE p.id = merge_queue_entries.pull_id AND p.merge_claim_id IS NOT NULL))"
            );
            sqlx::query(sqlx::AssertSqlSafe(&*sql))
                .bind(state)
                .bind(dequeue_reason)
                .bind(state)
                .bind(id)
                .bind(state)
                .execute(p)
                .await
                .map_err(|e| format!("set mq entry state failed: {e}"))?;
        }
        DbPool::Sqlite(p) => {
            let sql = format!(
                "UPDATE merge_queue_entries SET state = ?, dequeue_reason = ?, \
                   updated_at = {now} WHERE id = ? \
                   AND (? <> 'dequeued' OR NOT EXISTS (SELECT 1 FROM pull_requests p WHERE p.id = merge_queue_entries.pull_id AND p.merge_claim_id IS NOT NULL))"
            );
            sqlx::query(sqlx::AssertSqlSafe(&*sql))
                .bind(state)
                .bind(dequeue_reason)
                .bind(id)
                .bind(state)
                .execute(p)
                .await
                .map_err(|e| format!("set mq entry state failed: {e}"))?;
        }
    }
    find_merge_queue_entry(pool, id).await
}

/// Set (or clear) an entry's `group_id` + `chain_sha` — called once per
/// entry by group formation (chain link known only after its merge commit
/// materializes) and by group teardown (`None`, `""`).
pub async fn set_entry_group_and_chain(
    pool: &DbPool,
    entry_id: &str,
    expected_group_id: Option<&str>,
    group_id: Option<&str>,
    chain_sha: &str,
    tested_head_sha: &str,
) -> Result<bool, String> {
    match (expected_group_id, group_id) {
        (None, Some(group_id)) => match pool {
            DbPool::Postgres(p) => {
                let mut tx = p
                    .begin()
                    .await
                    .map_err(|e| format!("begin mq group attachment failed: {e}"))?;
                let checking = sqlx::query_scalar::<_, String>(
                    "SELECT state FROM merge_groups WHERE id = $1 FOR UPDATE",
                )
                .bind(group_id)
                .fetch_optional(&mut *tx)
                .await
                .map_err(|e| format!("lock mq group attachment failed: {e}"))?;
                if checking.as_deref() != Some("checking") {
                    tx.rollback()
                        .await
                        .map_err(|e| format!("rollback mq group attachment failed: {e}"))?;
                    return Ok(false);
                }
                let changed = sqlx::query(
                    "UPDATE merge_queue_entries SET group_id = $1, chain_sha = $2, tested_head_sha = $3, updated_at = now() \
                     WHERE id = $4 AND state = 'queued' AND group_id IS NULL",
                )
                .bind(group_id)
                .bind(chain_sha)
                .bind(tested_head_sha)
                .bind(entry_id)
                .execute(&mut *tx)
                .await
                .map_err(|e| format!("attach mq entry to group failed: {e}"))?;
                tx.commit()
                    .await
                    .map_err(|e| format!("commit mq group attachment failed: {e}"))?;
                Ok(changed.rows_affected() == 1)
            }
            DbPool::MySql(p) => {
                let mut tx = p
                    .begin()
                    .await
                    .map_err(|e| format!("begin mq group attachment failed: {e}"))?;
                let checking = sqlx::query_scalar::<_, String>(
                    "SELECT state FROM merge_groups WHERE id = ? FOR UPDATE",
                )
                .bind(group_id)
                .fetch_optional(&mut *tx)
                .await
                .map_err(|e| format!("lock mq group attachment failed: {e}"))?;
                if checking.as_deref() != Some("checking") {
                    tx.rollback()
                        .await
                        .map_err(|e| format!("rollback mq group attachment failed: {e}"))?;
                    return Ok(false);
                }
                let changed = sqlx::query(
                    "UPDATE merge_queue_entries SET group_id = ?, chain_sha = ?, tested_head_sha = ?, updated_at = CURRENT_TIMESTAMP \
                     WHERE id = ? AND state = 'queued' AND group_id IS NULL",
                )
                .bind(group_id)
                .bind(chain_sha)
                .bind(tested_head_sha)
                .bind(entry_id)
                .execute(&mut *tx)
                .await
                .map_err(|e| format!("attach mq entry to group failed: {e}"))?;
                tx.commit()
                    .await
                    .map_err(|e| format!("commit mq group attachment failed: {e}"))?;
                Ok(changed.rows_affected() == 1)
            }
            DbPool::Sqlite(p) => {
                let mut tx = p
                    .begin()
                    .await
                    .map_err(|e| format!("begin mq group attachment failed: {e}"))?;
                let checking = sqlx::query(
                    "UPDATE merge_groups SET updated_at = updated_at WHERE id = ? AND state = 'checking'",
                )
                .bind(group_id)
                .execute(&mut *tx)
                .await
                .map_err(|e| format!("lock mq group attachment failed: {e}"))?;
                if checking.rows_affected() != 1 {
                    tx.rollback()
                        .await
                        .map_err(|e| format!("rollback mq group attachment failed: {e}"))?;
                    return Ok(false);
                }
                let changed = sqlx::query(
                    "UPDATE merge_queue_entries SET group_id = ?, chain_sha = ?, tested_head_sha = ?, updated_at = strftime('%Y-%m-%d %H:%M:%S','now') \
                     WHERE id = ? AND state = 'queued' AND group_id IS NULL",
                )
                .bind(group_id)
                .bind(chain_sha)
                .bind(tested_head_sha)
                .bind(entry_id)
                .execute(&mut *tx)
                .await
                .map_err(|e| format!("attach mq entry to group failed: {e}"))?;
                tx.commit()
                    .await
                    .map_err(|e| format!("commit mq group attachment failed: {e}"))?;
                Ok(changed.rows_affected() == 1)
            }
        },
        (Some(expected_group_id), None) => {
            let changed = match pool {
                DbPool::Postgres(p) => {
                    sqlx::query(
                        "UPDATE merge_queue_entries SET group_id = NULL, chain_sha = '', tested_head_sha = '', updated_at = now() \
                         WHERE id = $1 AND group_id = $2",
                    )
                    .bind(entry_id)
                    .bind(expected_group_id)
                    .execute(p)
                    .await
                    .map_err(|e| format!("clear mq entry group failed: {e}"))?
                    .rows_affected()
                }
                DbPool::MySql(p) => {
                    sqlx::query(
                        "UPDATE merge_queue_entries SET group_id = NULL, chain_sha = '', tested_head_sha = '', updated_at = CURRENT_TIMESTAMP \
                         WHERE id = ? AND group_id = ?",
                    )
                    .bind(entry_id)
                    .bind(expected_group_id)
                    .execute(p)
                    .await
                    .map_err(|e| format!("clear mq entry group failed: {e}"))?
                    .rows_affected()
                }
                DbPool::Sqlite(p) => {
                    sqlx::query(
                        "UPDATE merge_queue_entries SET group_id = NULL, chain_sha = '', tested_head_sha = '', updated_at = strftime('%Y-%m-%d %H:%M:%S','now') \
                         WHERE id = ? AND group_id = ?",
                    )
                    .bind(entry_id)
                    .bind(expected_group_id)
                    .execute(p)
                    .await
                    .map_err(|e| format!("clear mq entry group failed: {e}"))?
                    .rows_affected()
                }
            };
            Ok(changed == 1)
        }
        _ => Err("invalid expected and target merge group ids".into()),
    }
}

// ---------------------------------------------------------------------------
// Groups
// ---------------------------------------------------------------------------

/// Create a `checking` group row — the materialization step fills
/// Insert the group atomically once the chain is materialized —
/// `base_sha`/`head_ref`/`head_sha` land in one row so no `checking`
/// group ever exists with a stub head. The `checking`-per-base unique
/// index is the race breaker for concurrent enqueues: the loser's INSERT
/// fails and its caller re-checks for the winner's group.
pub async fn insert_merge_group(
    pool: &DbPool,
    id: &str,
    repo_id: &str,
    base_ref: &str,
    base_sha: &str,
    head_ref: &str,
    head_sha: &str,
) -> Result<MergeGroupRow, String> {
    match pool {
        DbPool::Postgres(p) => {
            sqlx::query(
                "INSERT INTO merge_groups \
                   (id, repo_id, base_ref, base_sha, head_ref, head_sha, state) \
                 VALUES ($1, $2, $3, $4, $5, $6, 'checking')",
            )
            .bind(id)
            .bind(repo_id)
            .bind(base_ref)
            .bind(base_sha)
            .bind(head_ref)
            .bind(head_sha)
            .execute(p)
            .await
            .map_err(|e| format!("insert merge_group failed: {e}"))?;
        }
        DbPool::MySql(p) => {
            // `checking_key` is maintained (not generated — MySQL 1215 bars
            // generated expressions over FK columns): seed it with the
            // repo/base pair so the live-checking unique guard holds.
            sqlx::query(
                "INSERT INTO merge_groups \
                   (id, repo_id, base_ref, base_sha, head_ref, head_sha, state, checking_key) \
                 VALUES (?, ?, ?, ?, ?, ?, 'checking', CONCAT(?, '/', ?))",
            )
            .bind(id)
            .bind(repo_id)
            .bind(base_ref)
            .bind(base_sha)
            .bind(head_ref)
            .bind(head_sha)
            .bind(repo_id)
            .bind(base_ref)
            .execute(p)
            .await
            .map_err(|e| format!("insert merge_group failed: {e}"))?;
        }
        DbPool::Sqlite(p) => {
            sqlx::query(
                "INSERT INTO merge_groups \
                   (id, repo_id, base_ref, base_sha, head_ref, head_sha, state) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'checking')",
            )
            .bind(id)
            .bind(repo_id)
            .bind(base_ref)
            .bind(base_sha)
            .bind(head_ref)
            .bind(head_sha)
            .execute(p)
            .await
            .map_err(|e| format!("insert merge_group failed: {e}"))?;
        }
    }
    find_merge_group(pool, id)
        .await?
        .ok_or_else(|| "merge_group row vanished after insert".to_string())
}

/// Claim every queued pull in a live group in one transaction. Claim IDs are
/// stable across retries, so a published Git ref can be finalized after a
/// process restart without taking over another publisher's claim.
pub async fn claim_merge_queue_group(
    pool: &DbPool,
    group_id: &str,
    claims: &[QueueMergeClaim],
) -> Result<bool, String> {
    if claims.is_empty() {
        return Ok(false);
    }
    let mut entry_ids = std::collections::HashSet::new();
    if claims
        .iter()
        .any(|claim| !entry_ids.insert(&claim.entry_id))
    {
        return Ok(false);
    }
    match pool {
        DbPool::Postgres(pool) => {
            let mut tx = pool
                .begin()
                .await
                .map_err(|e| format!("begin mq claim: {e}"))?;
            let live = sqlx::query_scalar::<_, String>(
                "SELECT id FROM merge_groups WHERE id = $1 AND state = 'checking' FOR UPDATE",
            )
            .bind(group_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(|e| format!("lock merge group for claim: {e}"))?;
            if live.is_none() {
                tx.rollback()
                    .await
                    .map_err(|e| format!("rollback mq claim: {e}"))?;
                return Ok(false);
            }
            let live_entries = sqlx::query_scalar::<_, String>(
                "SELECT id FROM merge_queue_entries WHERE group_id = $1 AND state = 'queued' ORDER BY id FOR UPDATE",
            )
            .bind(group_id)
            .fetch_all(&mut *tx)
            .await
            .map_err(|e| format!("lock merge group entries: {e}"))?;
            if live_entries.len() != claims.len() {
                tx.rollback()
                    .await
                    .map_err(|e| format!("rollback mq claim: {e}"))?;
                return Ok(false);
            }
            for claim in claims {
                let changed = sqlx::query(
                    "UPDATE pull_requests SET merge_claim_id = $1 WHERE id = $2 \
                     AND (merge_claim_id IS NULL OR merge_claim_id = $1 OR $5) \
                     AND EXISTS (SELECT 1 FROM merge_queue_entries e WHERE e.id = $3 \
                       AND e.pull_id = pull_requests.id AND e.group_id = $4 AND e.state = 'queued') \
                     AND ($5 OR (state = 'open' AND draft = false AND head_sha = $6 AND base_ref = $7))",
                )
                .bind(&claim.claim_id).bind(&claim.pull_id).bind(&claim.entry_id).bind(group_id)
                .bind(claim.publication_confirmed).bind(&claim.expected_head_sha).bind(&claim.base_ref)
                .execute(&mut *tx).await.map_err(|e| format!("claim merge group pull: {e}"))?;
                let already_owned = if changed.rows_affected() == 1 {
                    true
                } else {
                    sqlx::query_scalar::<_, i64>(
                        "SELECT COUNT(*) FROM pull_requests WHERE id = $1 AND merge_claim_id = $2 AND EXISTS (SELECT 1 FROM merge_queue_entries e WHERE e.id = $3 AND e.pull_id = pull_requests.id AND e.group_id = $4 AND e.state = 'queued') AND ($5 OR (state = 'open' AND draft = false AND head_sha = $6 AND base_ref = $7))",
                    ).bind(&claim.pull_id).bind(&claim.claim_id).bind(&claim.entry_id).bind(group_id).bind(claim.publication_confirmed).bind(&claim.expected_head_sha).bind(&claim.base_ref)
                        .fetch_one(&mut *tx).await.map_err(|e| format!("verify existing group claim: {e}"))? == 1
                };
                if !already_owned {
                    tx.rollback()
                        .await
                        .map_err(|e| format!("rollback mq claim: {e}"))?;
                    return Ok(false);
                }
            }
            tx.commit()
                .await
                .map_err(|e| format!("commit mq claim: {e}"))?;
            Ok(true)
        }
        DbPool::MySql(pool) => {
            let mut tx = pool
                .begin()
                .await
                .map_err(|e| format!("begin mq claim: {e}"))?;
            let live = sqlx::query_scalar::<_, String>(
                "SELECT id FROM merge_groups WHERE id = ? AND state = 'checking' FOR UPDATE",
            )
            .bind(group_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(|e| format!("lock merge group for claim: {e}"))?;
            if live.is_none() {
                tx.rollback()
                    .await
                    .map_err(|e| format!("rollback mq claim: {e}"))?;
                return Ok(false);
            }
            let live_entries = sqlx::query_scalar::<_, String>(
                "SELECT id FROM merge_queue_entries WHERE group_id = ? AND state = 'queued' ORDER BY id FOR UPDATE",
            )
            .bind(group_id)
            .fetch_all(&mut *tx)
            .await
            .map_err(|e| format!("lock merge group entries: {e}"))?;
            if live_entries.len() != claims.len() {
                tx.rollback()
                    .await
                    .map_err(|e| format!("rollback mq claim: {e}"))?;
                return Ok(false);
            }
            for claim in claims {
                let changed = sqlx::query(
                    "UPDATE pull_requests SET merge_claim_id = ? WHERE id = ? \
                     AND (merge_claim_id IS NULL OR merge_claim_id = ? OR ?) \
                     AND EXISTS (SELECT 1 FROM merge_queue_entries e WHERE e.id = ? \
                       AND e.pull_id = pull_requests.id AND e.group_id = ? AND e.state = 'queued') \
                     AND (? OR (state = 'open' AND draft = 0 AND head_sha = ? AND base_ref = ?))",
                )
                .bind(&claim.claim_id)
                .bind(&claim.pull_id)
                .bind(&claim.claim_id)
                .bind(claim.publication_confirmed)
                .bind(&claim.entry_id)
                .bind(group_id)
                .bind(claim.publication_confirmed)
                .bind(&claim.expected_head_sha)
                .bind(&claim.base_ref)
                .execute(&mut *tx)
                .await
                .map_err(|e| format!("claim merge group pull: {e}"))?;
                let already_owned = if changed.rows_affected() == 1 {
                    true
                } else {
                    sqlx::query_scalar::<_, i64>(
                        "SELECT COUNT(*) FROM pull_requests WHERE id = ? AND merge_claim_id = ? AND EXISTS (SELECT 1 FROM merge_queue_entries e WHERE e.id = ? AND e.pull_id = pull_requests.id AND e.group_id = ? AND e.state = 'queued') AND (? OR (state = 'open' AND draft = 0 AND head_sha = ? AND base_ref = ?))",
                    ).bind(&claim.pull_id).bind(&claim.claim_id).bind(&claim.entry_id).bind(group_id).bind(claim.publication_confirmed).bind(&claim.expected_head_sha).bind(&claim.base_ref)
                        .fetch_one(&mut *tx).await.map_err(|e| format!("verify existing group claim: {e}"))? == 1
                };
                if !already_owned {
                    tx.rollback()
                        .await
                        .map_err(|e| format!("rollback mq claim: {e}"))?;
                    return Ok(false);
                }
            }
            tx.commit()
                .await
                .map_err(|e| format!("commit mq claim: {e}"))?;
            Ok(true)
        }
        DbPool::Sqlite(pool) => {
            let mut tx = pool
                .begin()
                .await
                .map_err(|e| format!("begin mq claim: {e}"))?;
            // The no-op write obtains SQLite's single-writer reservation before
            // checking rows, serializing competing group claim transactions.
            let live = sqlx::query(
                "UPDATE merge_groups SET updated_at = updated_at WHERE id = ? AND state = 'checking'",
            ).bind(group_id).execute(&mut *tx).await
                .map_err(|e| format!("lock merge group for claim: {e}"))?;
            if live.rows_affected() != 1 {
                tx.rollback()
                    .await
                    .map_err(|e| format!("rollback mq claim: {e}"))?;
                return Ok(false);
            }
            let count = sqlx::query_scalar::<_, i64>(
                "SELECT COUNT(*) FROM merge_queue_entries WHERE group_id = ? AND state = 'queued'",
            )
            .bind(group_id)
            .fetch_one(&mut *tx)
            .await
            .map_err(|e| format!("count merge group entries: {e}"))?;
            if count != claims.len() as i64 {
                tx.rollback()
                    .await
                    .map_err(|e| format!("rollback mq claim: {e}"))?;
                return Ok(false);
            }
            for claim in claims {
                let changed = sqlx::query(
                    "UPDATE pull_requests SET merge_claim_id = ? WHERE id = ? \
                     AND (merge_claim_id IS NULL OR merge_claim_id = ? OR ?) \
                     AND EXISTS (SELECT 1 FROM merge_queue_entries e WHERE e.id = ? \
                       AND e.pull_id = pull_requests.id AND e.group_id = ? AND e.state = 'queued') \
                     AND (? OR (state = 'open' AND draft = 0 AND head_sha = ? AND base_ref = ?))",
                )
                .bind(&claim.claim_id)
                .bind(&claim.pull_id)
                .bind(&claim.claim_id)
                .bind(claim.publication_confirmed)
                .bind(&claim.entry_id)
                .bind(group_id)
                .bind(claim.publication_confirmed)
                .bind(&claim.expected_head_sha)
                .bind(&claim.base_ref)
                .execute(&mut *tx)
                .await
                .map_err(|e| format!("claim merge group pull: {e}"))?;
                let already_owned = if changed.rows_affected() == 1 {
                    true
                } else {
                    sqlx::query_scalar::<_, i64>(
                        "SELECT COUNT(*) FROM pull_requests WHERE id = ? AND merge_claim_id = ? AND EXISTS (SELECT 1 FROM merge_queue_entries e WHERE e.id = ? AND e.pull_id = pull_requests.id AND e.group_id = ? AND e.state = 'queued') AND (? OR (state = 'open' AND draft = 0 AND head_sha = ? AND base_ref = ?))",
                    ).bind(&claim.pull_id).bind(&claim.claim_id).bind(&claim.entry_id).bind(group_id).bind(claim.publication_confirmed).bind(&claim.expected_head_sha).bind(&claim.base_ref)
                        .fetch_one(&mut *tx).await.map_err(|e| format!("verify existing group claim: {e}"))? == 1
                };
                if !already_owned {
                    tx.rollback()
                        .await
                        .map_err(|e| format!("rollback mq claim: {e}"))?;
                    return Ok(false);
                }
            }
            tx.commit()
                .await
                .map_err(|e| format!("commit mq claim: {e}"))?;
            Ok(true)
        }
    }
}

/// Atomically materialize all pull/entry rows and the group's merged terminal
/// state. A failed transaction leaves the stable claims intact for retry.
pub async fn finalize_merge_queue_group(
    pool: &DbPool,
    group_id: &str,
    finalizations: &[QueueMergeFinalization],
    merged_at: &str,
) -> Result<bool, String> {
    match pool {
        DbPool::Postgres(pool) => {
            let mut tx = pool
                .begin()
                .await
                .map_err(|e| format!("begin mq finalization: {e}"))?;
            let state = sqlx::query_scalar::<_, String>(
                "SELECT state FROM merge_groups WHERE id = $1 FOR UPDATE",
            )
            .bind(group_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(|e| format!("lock merge group finalization: {e}"))?;
            match state.as_deref() {
                Some("merged") => {
                    tx.commit()
                        .await
                        .map_err(|e| format!("commit idempotent finalization: {e}"))?;
                    return Ok(false);
                }
                Some("checking") => {}
                _ => {
                    tx.rollback()
                        .await
                        .map_err(|e| format!("rollback mq finalization: {e}"))?;
                    return Ok(false);
                }
            }
            let entries = sqlx::query_scalar::<_, String>(
                "SELECT id FROM merge_queue_entries WHERE group_id = $1 AND state = 'queued' \
                 ORDER BY id FOR UPDATE",
            )
            .bind(group_id)
            .fetch_all(&mut *tx)
            .await
            .map_err(|e| format!("lock merge group entries: {e}"))?;
            if entries.len() != finalizations.len() {
                tx.rollback()
                    .await
                    .map_err(|e| format!("rollback mq finalization: {e}"))?;
                return Ok(false);
            }
            for item in finalizations {
                let pull = sqlx::query("UPDATE pull_requests SET state = 'merged', merged_by = $1, merge_commit_sha = $2, merge_method = 'merge', merged_at = $3::timestamptz, closed_at = $3::timestamptz, closed_by = $1, auto_merge_method = NULL, auto_merge_set_by = NULL, auto_merge_commit_title = NULL, auto_merge_commit_message = NULL, merge_claim_id = NULL, updated_at = now() WHERE id = $4 AND merge_claim_id = $6 AND ($7 OR (state = 'open' AND head_sha = $5))")
                    .bind(&item.merged_by).bind(&item.merge_commit_sha).bind(merged_at).bind(&item.pull_id).bind(&item.expected_head_sha).bind(&item.claim_id).bind(item.publication_confirmed)
                    .execute(&mut *tx).await.map_err(|e| format!("finalize queue pull: {e}"))?;
                let entry = sqlx::query("UPDATE merge_queue_entries SET state = 'merged', dequeue_reason = '', updated_at = now() WHERE id = $1 AND group_id = $2 AND state = 'queued'")
                    .bind(&item.entry_id).bind(group_id).execute(&mut *tx).await.map_err(|e| format!("finalize queue entry: {e}"))?;
                if pull.rows_affected() != 1 || entry.rows_affected() != 1 {
                    tx.rollback()
                        .await
                        .map_err(|e| format!("rollback mq finalization: {e}"))?;
                    return Ok(false);
                }
            }
            let group = sqlx::query("UPDATE merge_groups SET state = 'merged', updated_at = now() WHERE id = $1 AND state = 'checking'").bind(group_id).execute(&mut *tx).await.map_err(|e| format!("finalize merge group: {e}"))?;
            if group.rows_affected() != 1 {
                tx.rollback()
                    .await
                    .map_err(|e| format!("rollback mq finalization: {e}"))?;
                return Ok(false);
            }
            tx.commit()
                .await
                .map_err(|e| format!("commit mq finalization: {e}"))?;
            Ok(true)
        }
        DbPool::MySql(pool) => {
            let mut tx = pool
                .begin()
                .await
                .map_err(|e| format!("begin mq finalization: {e}"))?;
            let state = sqlx::query_scalar::<_, String>(
                "SELECT state FROM merge_groups WHERE id = ? FOR UPDATE",
            )
            .bind(group_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(|e| format!("lock merge group finalization: {e}"))?;
            match state.as_deref() {
                Some("merged") => {
                    tx.commit()
                        .await
                        .map_err(|e| format!("commit idempotent finalization: {e}"))?;
                    return Ok(false);
                }
                Some("checking") => {}
                _ => {
                    tx.rollback()
                        .await
                        .map_err(|e| format!("rollback mq finalization: {e}"))?;
                    return Ok(false);
                }
            }
            let entries = sqlx::query_scalar::<_, String>(
                "SELECT id FROM merge_queue_entries WHERE group_id = ? AND state = 'queued' \
                 ORDER BY id FOR UPDATE",
            )
            .bind(group_id)
            .fetch_all(&mut *tx)
            .await
            .map_err(|e| format!("lock merge group entries: {e}"))?;
            if entries.len() != finalizations.len() {
                tx.rollback()
                    .await
                    .map_err(|e| format!("rollback mq finalization: {e}"))?;
                return Ok(false);
            }
            for item in finalizations {
                let pull = sqlx::query("UPDATE pull_requests SET state = 'merged', merged_by = ?, merge_commit_sha = ?, merge_method = 'merge', merged_at = STR_TO_DATE(REPLACE(REPLACE(?, 'T', ' '), 'Z', ''), '%Y-%m-%d %H:%i:%s'), closed_at = STR_TO_DATE(REPLACE(REPLACE(?, 'T', ' '), 'Z', ''), '%Y-%m-%d %H:%i:%s'), closed_by = ?, auto_merge_method = NULL, auto_merge_set_by = NULL, auto_merge_commit_title = NULL, auto_merge_commit_message = NULL, merge_claim_id = NULL, updated_at = CURRENT_TIMESTAMP WHERE id = ? AND (? OR (state = 'open' AND head_sha = ?)) AND merge_claim_id = ?")
                    .bind(&item.merged_by).bind(&item.merge_commit_sha).bind(merged_at).bind(merged_at).bind(&item.merged_by).bind(&item.pull_id).bind(item.publication_confirmed).bind(&item.expected_head_sha).bind(&item.claim_id)
                    .execute(&mut *tx).await.map_err(|e| format!("finalize queue pull: {e}"))?;
                let entry = sqlx::query("UPDATE merge_queue_entries SET state = 'merged', dequeue_reason = '', queued_pull = NULL, updated_at = CURRENT_TIMESTAMP WHERE id = ? AND group_id = ? AND state = 'queued'")
                    .bind(&item.entry_id).bind(group_id).execute(&mut *tx).await.map_err(|e| format!("finalize queue entry: {e}"))?;
                if pull.rows_affected() != 1 || entry.rows_affected() != 1 {
                    tx.rollback()
                        .await
                        .map_err(|e| format!("rollback mq finalization: {e}"))?;
                    return Ok(false);
                }
            }
            let group = sqlx::query("UPDATE merge_groups SET state = 'merged', checking_key = NULL, updated_at = CURRENT_TIMESTAMP WHERE id = ? AND state = 'checking'").bind(group_id).execute(&mut *tx).await.map_err(|e| format!("finalize merge group: {e}"))?;
            if group.rows_affected() != 1 {
                tx.rollback()
                    .await
                    .map_err(|e| format!("rollback mq finalization: {e}"))?;
                return Ok(false);
            }
            tx.commit()
                .await
                .map_err(|e| format!("commit mq finalization: {e}"))?;
            Ok(true)
        }
        DbPool::Sqlite(pool) => {
            let mut tx = pool
                .begin()
                .await
                .map_err(|e| format!("begin mq finalization: {e}"))?;
            let lock = sqlx::query(
                "UPDATE merge_groups SET updated_at = updated_at WHERE id = ? AND state = 'checking'",
            )
            .bind(group_id)
            .execute(&mut *tx)
            .await
            .map_err(|e| format!("lock merge group finalization: {e}"))?;
            let state =
                sqlx::query_scalar::<_, String>("SELECT state FROM merge_groups WHERE id = ?")
                    .bind(group_id)
                    .fetch_optional(&mut *tx)
                    .await
                    .map_err(|e| format!("read merge group finalization: {e}"))?;
            match state.as_deref() {
                Some("merged") if lock.rows_affected() == 0 => {
                    tx.commit()
                        .await
                        .map_err(|e| format!("commit idempotent finalization: {e}"))?;
                    return Ok(false);
                }
                Some("checking") if lock.rows_affected() == 1 => {}
                _ => {
                    tx.rollback()
                        .await
                        .map_err(|e| format!("rollback mq finalization: {e}"))?;
                    return Ok(false);
                }
            }
            let entries = sqlx::query_scalar::<_, String>(
                "SELECT id FROM merge_queue_entries WHERE group_id = ? AND state = 'queued' ORDER BY id",
            )
            .bind(group_id)
            .fetch_all(&mut *tx)
            .await
            .map_err(|e| format!("lock merge group entries: {e}"))?;
            if entries.len() != finalizations.len() {
                tx.rollback()
                    .await
                    .map_err(|e| format!("rollback mq finalization: {e}"))?;
                return Ok(false);
            }
            for item in finalizations {
                let pull = sqlx::query("UPDATE pull_requests SET state = 'merged', merged_by = ?, merge_commit_sha = ?, merge_method = 'merge', merged_at = ?, closed_at = ?, closed_by = ?, auto_merge_method = NULL, auto_merge_set_by = NULL, auto_merge_commit_title = NULL, auto_merge_commit_message = NULL, merge_claim_id = NULL, updated_at = strftime('%Y-%m-%d %H:%M:%S','now') WHERE id = ? AND (? OR (state = 'open' AND head_sha = ?)) AND merge_claim_id = ?")
                    .bind(&item.merged_by).bind(&item.merge_commit_sha).bind(merged_at).bind(merged_at).bind(&item.merged_by).bind(&item.pull_id).bind(item.publication_confirmed).bind(&item.expected_head_sha).bind(&item.claim_id)
                    .execute(&mut *tx).await.map_err(|e| format!("finalize queue pull: {e}"))?;
                let entry = sqlx::query("UPDATE merge_queue_entries SET state = 'merged', dequeue_reason = '', updated_at = strftime('%Y-%m-%d %H:%M:%S','now') WHERE id = ? AND group_id = ? AND state = 'queued'")
                    .bind(&item.entry_id).bind(group_id).execute(&mut *tx).await.map_err(|e| format!("finalize queue entry: {e}"))?;
                if pull.rows_affected() != 1 || entry.rows_affected() != 1 {
                    tx.rollback()
                        .await
                        .map_err(|e| format!("rollback mq finalization: {e}"))?;
                    return Ok(false);
                }
            }
            let group = sqlx::query("UPDATE merge_groups SET state = 'merged', updated_at = strftime('%Y-%m-%d %H:%M:%S','now') WHERE id = ? AND state = 'checking'").bind(group_id).execute(&mut *tx).await.map_err(|e| format!("finalize merge group: {e}"))?;
            if group.rows_affected() != 1 {
                tx.rollback()
                    .await
                    .map_err(|e| format!("rollback mq finalization: {e}"))?;
                return Ok(false);
            }
            tx.commit()
                .await
                .map_err(|e| format!("commit mq finalization: {e}"))?;
            Ok(true)
        }
    }
}

/// Destroy only a still-checking group with no active pull publisher. The
/// group row lock serializes this against atomic group claim/finalization.
pub async fn destroy_merge_group_if_unclaimed(
    pool: &DbPool,
    group_id: &str,
) -> Result<bool, String> {
    match pool {
        DbPool::Postgres(pool) => {
            let mut tx = pool
                .begin()
                .await
                .map_err(|e| format!("begin group destroy: {e}"))?;
            let live = sqlx::query_scalar::<_, String>(
                "SELECT id FROM merge_groups WHERE id = $1 AND state = 'checking' FOR UPDATE",
            )
            .bind(group_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(|e| format!("lock group destroy: {e}"))?;
            if live.is_none() {
                tx.rollback()
                    .await
                    .map_err(|e| format!("rollback group destroy: {e}"))?;
                return Ok(false);
            }
            let claimed = sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM merge_queue_entries e JOIN pull_requests p ON p.id = e.pull_id WHERE e.group_id = $1 AND p.merge_claim_id IS NOT NULL").bind(group_id).fetch_one(&mut *tx).await.map_err(|e| format!("check group claims: {e}"))?;
            if claimed != 0 {
                tx.rollback()
                    .await
                    .map_err(|e| format!("rollback group destroy: {e}"))?;
                return Ok(false);
            }
            let changed = sqlx::query("UPDATE merge_groups SET state = 'destroyed', updated_at = now() WHERE id = $1 AND state = 'checking'").bind(group_id).execute(&mut *tx).await.map_err(|e| format!("destroy merge group: {e}"))?;
            tx.commit()
                .await
                .map_err(|e| format!("commit group destroy: {e}"))?;
            Ok(changed.rows_affected() == 1)
        }
        DbPool::MySql(pool) => {
            let mut tx = pool
                .begin()
                .await
                .map_err(|e| format!("begin group destroy: {e}"))?;
            let live = sqlx::query_scalar::<_, String>(
                "SELECT id FROM merge_groups WHERE id = ? AND state = 'checking' FOR UPDATE",
            )
            .bind(group_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(|e| format!("lock group destroy: {e}"))?;
            if live.is_none() {
                tx.rollback()
                    .await
                    .map_err(|e| format!("rollback group destroy: {e}"))?;
                return Ok(false);
            }
            let claimed = sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM merge_queue_entries e JOIN pull_requests p ON p.id = e.pull_id WHERE e.group_id = ? AND p.merge_claim_id IS NOT NULL").bind(group_id).fetch_one(&mut *tx).await.map_err(|e| format!("check group claims: {e}"))?;
            if claimed != 0 {
                tx.rollback()
                    .await
                    .map_err(|e| format!("rollback group destroy: {e}"))?;
                return Ok(false);
            }
            let changed = sqlx::query("UPDATE merge_groups SET state = 'destroyed', checking_key = NULL, updated_at = CURRENT_TIMESTAMP WHERE id = ? AND state = 'checking'").bind(group_id).execute(&mut *tx).await.map_err(|e| format!("destroy merge group: {e}"))?;
            tx.commit()
                .await
                .map_err(|e| format!("commit group destroy: {e}"))?;
            Ok(changed.rows_affected() == 1)
        }
        DbPool::Sqlite(pool) => {
            let mut tx = pool
                .begin()
                .await
                .map_err(|e| format!("begin group destroy: {e}"))?;
            let lock = sqlx::query("UPDATE merge_groups SET updated_at = updated_at WHERE id = ? AND state = 'checking'").bind(group_id).execute(&mut *tx).await.map_err(|e| format!("lock group destroy: {e}"))?;
            if lock.rows_affected() != 1 {
                tx.rollback()
                    .await
                    .map_err(|e| format!("rollback group destroy: {e}"))?;
                return Ok(false);
            }
            let claimed = sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM merge_queue_entries e JOIN pull_requests p ON p.id = e.pull_id WHERE e.group_id = ? AND p.merge_claim_id IS NOT NULL").bind(group_id).fetch_one(&mut *tx).await.map_err(|e| format!("check group claims: {e}"))?;
            if claimed != 0 {
                tx.rollback()
                    .await
                    .map_err(|e| format!("rollback group destroy: {e}"))?;
                return Ok(false);
            }
            let changed = sqlx::query("UPDATE merge_groups SET state = 'destroyed', updated_at = strftime('%Y-%m-%d %H:%M:%S','now') WHERE id = ? AND state = 'checking'").bind(group_id).execute(&mut *tx).await.map_err(|e| format!("destroy merge group: {e}"))?;
            tx.commit()
                .await
                .map_err(|e| format!("commit group destroy: {e}"))?;
            Ok(changed.rows_affected() == 1)
        }
    }
}

/// Terminal-state flip for a group — `checking` → `merged` | `destroyed`.
/// Also releases the `checking`-per-base unique slot so the next train
/// batch can form.
pub async fn set_merge_group_state(
    pool: &DbPool,
    id: &str,
    state: &str,
) -> Result<Option<MergeGroupRow>, String> {
    let now = now_expr(pool);
    match pool {
        DbPool::Postgres(p) => {
            let sql = format!(
                "UPDATE merge_groups SET state = $1, updated_at = {now} WHERE id = $2 AND state = 'checking'"
            );
            sqlx::query(sqlx::AssertSqlSafe(&*sql))
                .bind(state)
                .bind(id)
                .execute(p)
                .await
                .map_err(|e| format!("set merge_group state failed: {e}"))?;
        }
        DbPool::MySql(p) => {
            // Clear the maintained `checking_key` on terminal transitions —
            // the unique key only guards live `checking` groups.
            let sql = format!(
                "UPDATE merge_groups SET state = ?, \
                   checking_key = IF(? = 'checking', checking_key, NULL), \
                   updated_at = {now} WHERE id = ? AND state = 'checking'"
            );
            sqlx::query(sqlx::AssertSqlSafe(&*sql))
                .bind(state)
                .bind(state)
                .bind(id)
                .execute(p)
                .await
                .map_err(|e| format!("set merge_group state failed: {e}"))?;
        }
        DbPool::Sqlite(p) => {
            let sql = format!(
                "UPDATE merge_groups SET state = ?, updated_at = {now} WHERE id = ? AND state = 'checking'"
            );
            sqlx::query(sqlx::AssertSqlSafe(&*sql))
                .bind(state)
                .bind(id)
                .execute(p)
                .await
                .map_err(|e| format!("set merge_group state failed: {e}"))?;
        }
    }
    find_merge_group(pool, id).await
}

pub async fn find_merge_group(pool: &DbPool, id: &str) -> Result<Option<MergeGroupRow>, String> {
    match pool {
        DbPool::Postgres(p) => {
            let sql = format!("{GROUP_SELECT_PG} WHERE g.id = $1");
            match sqlx::query(sqlx::AssertSqlSafe(&*sql))
                .bind(id)
                .fetch_optional(p)
                .await
                .map_err(|e| format!("find merge_group failed: {e}"))?
            {
                Some(r) => Ok(Some(map_group!(&r))),
                None => Ok(None),
            }
        }
        DbPool::MySql(p) => {
            let sql = format!("{GROUP_SELECT_MYSQL} WHERE g.id = ?");
            match sqlx::query(sqlx::AssertSqlSafe(&*sql))
                .bind(id)
                .fetch_optional(p)
                .await
                .map_err(|e| format!("find merge_group failed: {e}"))?
            {
                Some(r) => Ok(Some(map_group!(&r))),
                None => Ok(None),
            }
        }
        DbPool::Sqlite(p) => {
            let sql = format!("{GROUP_SELECT_SQLITE} WHERE g.id = ?1");
            match sqlx::query(sqlx::AssertSqlSafe(&*sql))
                .bind(id)
                .fetch_optional(p)
                .await
                .map_err(|e| format!("find merge_group failed: {e}"))?
            {
                Some(r) => Ok(Some(map_group!(&r))),
                None => Ok(None),
            }
        }
    }
}

/// The live (`checking`) group on a train — one at a time by construction.
pub async fn find_checking_merge_group(
    pool: &DbPool,
    repo_id: &str,
    base_ref: &str,
) -> Result<Option<MergeGroupRow>, String> {
    match pool {
        DbPool::Postgres(p) => {
            let sql = format!(
                "{GROUP_SELECT_PG} WHERE g.repo_id = $1 AND g.base_ref = $2 \
                   AND g.state = 'checking' ORDER BY g.created_at DESC LIMIT 1"
            );
            match sqlx::query(sqlx::AssertSqlSafe(&*sql))
                .bind(repo_id)
                .bind(base_ref)
                .fetch_optional(p)
                .await
                .map_err(|e| format!("find checking merge_group failed: {e}"))?
            {
                Some(r) => Ok(Some(map_group!(&r))),
                None => Ok(None),
            }
        }
        DbPool::MySql(p) => {
            let sql = format!(
                "{GROUP_SELECT_MYSQL} WHERE g.repo_id = ? AND g.base_ref = ? \
                   AND g.state = 'checking' ORDER BY g.created_at DESC LIMIT 1"
            );
            match sqlx::query(sqlx::AssertSqlSafe(&*sql))
                .bind(repo_id)
                .bind(base_ref)
                .fetch_optional(p)
                .await
                .map_err(|e| format!("find checking merge_group failed: {e}"))?
            {
                Some(r) => Ok(Some(map_group!(&r))),
                None => Ok(None),
            }
        }
        DbPool::Sqlite(p) => {
            let sql = format!(
                "{GROUP_SELECT_SQLITE} WHERE g.repo_id = ?1 AND g.base_ref = ?2 \
                   AND g.state = 'checking' ORDER BY g.created_at DESC LIMIT 1"
            );
            match sqlx::query(sqlx::AssertSqlSafe(&*sql))
                .bind(repo_id)
                .bind(base_ref)
                .fetch_optional(p)
                .await
                .map_err(|e| format!("find checking merge_group failed: {e}"))?
            {
                Some(r) => Ok(Some(map_group!(&r))),
                None => Ok(None),
            }
        }
    }
}

/// Resolve a `checking` group by its materialized head sha — the check-run /
/// commit-status writers call this to drive queue reconcile (`None` = the
/// sha isn't a live queue tip).
pub async fn find_checking_merge_group_for_head(
    pool: &DbPool,
    repo_id: &str,
    head_sha: &str,
) -> Result<Option<MergeGroupRow>, String> {
    match pool {
        DbPool::Postgres(p) => {
            let sql = format!(
                "{GROUP_SELECT_PG} WHERE g.repo_id = $1 AND g.head_sha = $2 \
                   AND g.state = 'checking' LIMIT 1"
            );
            match sqlx::query(sqlx::AssertSqlSafe(&*sql))
                .bind(repo_id)
                .bind(head_sha)
                .fetch_optional(p)
                .await
                .map_err(|e| format!("find mq group by head failed: {e}"))?
            {
                Some(r) => Ok(Some(map_group!(&r))),
                None => Ok(None),
            }
        }
        DbPool::MySql(p) => {
            let sql = format!(
                "{GROUP_SELECT_MYSQL} WHERE g.repo_id = ? AND g.head_sha = ? \
                   AND g.state = 'checking' LIMIT 1"
            );
            match sqlx::query(sqlx::AssertSqlSafe(&*sql))
                .bind(repo_id)
                .bind(head_sha)
                .fetch_optional(p)
                .await
                .map_err(|e| format!("find mq group by head failed: {e}"))?
            {
                Some(r) => Ok(Some(map_group!(&r))),
                None => Ok(None),
            }
        }
        DbPool::Sqlite(p) => {
            let sql = format!(
                "{GROUP_SELECT_SQLITE} WHERE g.repo_id = ?1 AND g.head_sha = ?2 \
                   AND g.state = 'checking' LIMIT 1"
            );
            match sqlx::query(sqlx::AssertSqlSafe(&*sql))
                .bind(repo_id)
                .bind(head_sha)
                .fetch_optional(p)
                .await
                .map_err(|e| format!("find mq group by head failed: {e}"))?
            {
                Some(r) => Ok(Some(map_group!(&r))),
                None => Ok(None),
            }
        }
    }
}

/// Group history for a train, newest first.
pub async fn list_merge_groups(
    pool: &DbPool,
    repo_id: &str,
    base_ref: &str,
    limit: i64,
) -> Result<Vec<MergeGroupRow>, String> {
    match pool {
        DbPool::Postgres(p) => {
            let sql = format!(
                "{GROUP_SELECT_PG} WHERE g.repo_id = $1 AND ($2 = '' OR g.base_ref = $2) \
                   ORDER BY g.created_at DESC LIMIT $3"
            );
            let mut out = Vec::new();
            for row in sqlx::query(sqlx::AssertSqlSafe(&*sql))
                .bind(repo_id)
                .bind(base_ref)
                .bind(limit)
                .fetch_all(p)
                .await
                .map_err(|e| format!("list merge_groups failed: {e}"))?
            {
                out.push(map_group!(&row));
            }
            Ok(out)
        }
        DbPool::MySql(p) => {
            let sql = format!(
                "{GROUP_SELECT_MYSQL} WHERE g.repo_id = ? AND (? = '' OR g.base_ref = ?) \
                   ORDER BY g.created_at DESC LIMIT ?"
            );
            let mut out = Vec::new();
            for row in sqlx::query(sqlx::AssertSqlSafe(&*sql))
                .bind(repo_id)
                .bind(base_ref)
                .bind(base_ref)
                .bind(limit)
                .fetch_all(p)
                .await
                .map_err(|e| format!("list merge_groups failed: {e}"))?
            {
                out.push(map_group!(&row));
            }
            Ok(out)
        }
        DbPool::Sqlite(p) => {
            let sql = format!(
                "{GROUP_SELECT_SQLITE} WHERE g.repo_id = ?1 AND (?2 = '' OR g.base_ref = ?2) \
                   ORDER BY g.created_at DESC LIMIT ?3"
            );
            let mut out = Vec::new();
            for row in sqlx::query(sqlx::AssertSqlSafe(&*sql))
                .bind(repo_id)
                .bind(base_ref)
                .bind(limit)
                .fetch_all(p)
                .await
                .map_err(|e| format!("list merge_groups failed: {e}"))?
            {
                out.push(map_group!(&row));
            }
            Ok(out)
        }
    }
}
