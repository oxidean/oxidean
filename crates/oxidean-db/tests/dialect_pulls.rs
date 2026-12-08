//! 12-02: `0016_pull_requests` schema presence + migrate (PR domain).

use oxidean_core::Role;
use oxidean_db::Database;

#[test]
fn dialect_pull_review_submission_order_migrations_use_serialized_counters() {
    for dialect in ["sqlite", "postgres", "mysql"] {
        let path = format!(
            "{}/migrations/{dialect}/0107_pull_review_submission_order.sql",
            env!("CARGO_MANIFEST_DIR")
        );
        let sql =
            std::fs::read_to_string(&path).unwrap_or_else(|_| panic!("{dialect}: missing {path}"));
        for needle in [
            "submission_order",
            "pull_review_submission_order",
            "last_order",
            "INSERT INTO pull_review_submission_order",
            "CREATE UNIQUE INDEX",
        ] {
            assert!(
                sql.contains(needle),
                "{dialect}: migration must contain {needle}"
            );
        }
    }
}

#[tokio::test]
async fn dialect_pulls_migrate_0016_schema_presence() {
    for (label, path) in [
        (
            "sqlite",
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/migrations/sqlite/0016_pull_requests.sql"
            ),
        ),
        (
            "postgres",
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/migrations/postgres/0016_pull_requests.sql"
            ),
        ),
        (
            "mysql",
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/migrations/mysql/0016_pull_requests.sql"
            ),
        ),
    ] {
        let sql = std::fs::read_to_string(path).unwrap_or_default();
        assert!(!sql.is_empty(), "{label} 0016_pull_requests.sql must exist");
        for needle in [
            "pull_requests",
            "pull_comments",
            "pull_reviews",
            "pull_review_requests",
            "pull_labels",
            "pull_assignees",
            "allow_merge_commit",
            "allow_squash_merge",
            "allow_rebase_merge",
            "forked_from_repo_id",
        ] {
            assert!(sql.contains(needle), "{label} 0016 must define {needle}");
        }
        assert!(
            sql.contains("'pr'")
                || sql.contains("\"pr\"")
                || sql.contains(", 'pr'")
                || sql.contains("pr'"),
            "{label} 0016 must expand issue_links kind to include pr"
        );
    }

    let dir = tempfile::tempdir().expect("tempdir");
    let url = format!("sqlite:{}", dir.path().join("pulls.db").display());
    let db = Database::connect(&url).await.expect("connect");
    db.migrate().await.expect("migrate 0016_pull_requests");

    let author = db
        .create_user(
            "u-pull-author",
            "pullauthor@example.com",
            "pullauthor",
            Some("hash"),
            "Pull Author",
            "",
            None,
            Role::User,
        )
        .await
        .expect("create author");

    let repo = db
        .insert_repository(
            "r-pulls-1",
            &author.id,
            "user",
            "pulls-demo",
            "private",
            "",
            "main",
        )
        .await
        .expect("insert repo");

    let settings = db
        .get_repo_merge_settings(&repo.id)
        .await
        .expect("merge settings defaults");
    assert!(settings.allow_merge_commit);
    assert!(settings.allow_squash_merge);
    assert!(settings.allow_rebase_merge);
    db.patch_repo_merge_settings(&repo.id, Some(false), None, None, Some(true))
        .await
        .expect("patch merge settings");
    let settings = db
        .get_repo_merge_settings(&repo.id)
        .await
        .expect("patched merge settings");
    assert!(!settings.allow_merge_commit);
    assert!(settings.allow_squash_merge);
    assert!(settings.allow_rebase_merge);
    assert!(settings.allow_auto_merge);

    let n = db
        .allocate_next_issue_number(&repo.id)
        .await
        .expect("allocate shared #N");
    let pull = db
        .insert_pull(
            "p-1", &repo.id, n, "First PR", "body", &author.id, "main", "abc", &repo.id, "feature",
            "def", false,
        )
        .await
        .expect("insert pull");
    assert_eq!(pull.number, n);
    assert_eq!(pull.state, "open");

    let first_review = db
        .insert_pull_review(
            "z-first",
            &pull.id,
            &author.id,
            "approved",
            "",
            Some("first-head"),
        )
        .await
        .expect("insert first review");
    let second_review = db
        .insert_pull_review(
            "a-second",
            &pull.id,
            &author.id,
            "changes_requested",
            "",
            Some("second-head"),
        )
        .await
        .expect("insert second review");
    assert!(first_review.submission_order.is_some());
    assert!(
        first_review.submission_order < second_review.submission_order,
        "review submissions must receive increasing order values"
    );
    let raw_sqlite = sqlx::SqlitePool::connect(&url)
        .await
        .expect("connect to force transaction-time inversion");
    for (id, submitted_at) in [
        (&first_review.id, "2026-11-23T11:00:02Z"),
        (&second_review.id, "2026-11-23T11:00:00Z"),
    ] {
        sqlx::query("UPDATE pull_reviews SET submitted_at = ?1 WHERE id = ?2")
            .bind(submitted_at)
            .bind(id)
            .execute(&raw_sqlite)
            .await
            .expect("set inverted transaction timestamps");
    }
    let ordered = db
        .list_pull_reviews(&pull.id)
        .await
        .expect("list ordered reviews");
    assert_eq!(
        ordered
            .iter()
            .map(|review| review.id.as_str())
            .collect::<Vec<_>>(),
        ["z-first", "a-second"]
    );
    let batched = db
        .list_reviews_for_pulls(std::slice::from_ref(&pull.id))
        .await
        .expect("list ordered reviews in batch");
    assert_eq!(
        batched
            .iter()
            .map(|review| review.id.as_str())
            .collect::<Vec<_>>(),
        ["z-first", "a-second"]
    );
    assert_eq!(
        db.latest_review_commit_sha(&pull.id, &author.id)
            .await
            .expect("latest review commit"),
        Some("second-head".into())
    );
    sqlx::query("UPDATE pull_reviews SET submission_order = NULL WHERE id = ?1")
        .bind(&first_review.id)
        .execute(&raw_sqlite)
        .await
        .expect("make first review a legacy row");
    assert_eq!(
        db.latest_review_commit_sha(&pull.id, &author.id)
            .await
            .expect("ordered review must outrank legacy row"),
        Some("second-head".into())
    );
    sqlx::query("UPDATE pull_reviews SET submission_order = NULL WHERE id = ?1")
        .bind(&second_review.id)
        .execute(&raw_sqlite)
        .await
        .expect("make second review a legacy row");
    assert_eq!(
        db.latest_review_commit_sha(&pull.id, &author.id)
            .await
            .expect("legacy timestamp fallback"),
        Some("first-head".into())
    );
    let legacy_ordered = db
        .list_pull_reviews(&pull.id)
        .await
        .expect("list legacy reviews by timestamp");
    assert_eq!(
        legacy_ordered
            .iter()
            .map(|review| review.id.as_str())
            .collect::<Vec<_>>(),
        ["a-second", "z-first"]
    );
    raw_sqlite.close().await;

    let found = db
        .find_pull_by_repo_number(&repo.id, n)
        .await
        .expect("find")
        .expect("present");
    assert_eq!(found.id, "p-1");

    let (list, total) = db
        .list_pulls_for_repo(&repo.id, Some("open"), 0, 20)
        .await
        .expect("list");
    assert_eq!(total, 1);
    assert_eq!(list.len(), 1);

    // Postgres maps TIMESTAMPTZ → String via PULL_COLS_PG; keep the cast list in sync.
    let pulls_src = include_str!("../src/pulls.rs");
    assert!(
        pulls_src.contains("PULL_COLS_PG"),
        "Postgres pull SELECTs must use PULL_COLS_PG (TIMESTAMPTZ → text)"
    );
    assert!(
        pulls_src.contains("to_char(created_at AT TIME ZONE 'UTC'")
            && pulls_src.contains("AS created_at"),
        "PULL_COLS_PG must cast created_at for sqlx String decode"
    );
}

/// Batch pull-list helpers: assignees, label filter, and reviews must cover a
/// whole page in one round trip each (N+1 regression guard).
#[tokio::test]
async fn dialect_pulls_batch_enrichment() {
    let dir = tempfile::tempdir().expect("tempdir");
    let url = format!("sqlite:{}", dir.path().join("pulls_batch.db").display());
    let db = Database::connect(&url).await.expect("connect");
    db.migrate().await.expect("migrate");

    let author = db
        .create_user(
            "u-pbatch-author",
            "pbatchauthor@example.com",
            "pbatchauthor",
            Some("hash"),
            "P Batch Author",
            "",
            None,
            Role::User,
        )
        .await
        .expect("create author");
    let reviewer = db
        .create_user(
            "u-pbatch-rev",
            "pbatchrev@example.com",
            "pbatchrev",
            Some("hash"),
            "P Batch Rev",
            "",
            None,
            Role::User,
        )
        .await
        .expect("create reviewer");

    let repo = db
        .insert_repository(
            "r-pbatch-1",
            &author.id,
            "user",
            "pbatch-demo",
            "private",
            "",
            "main",
        )
        .await
        .expect("insert repo");

    let p1 = db
        .insert_pull(
            "pb-1",
            &repo.id,
            db.allocate_next_issue_number(&repo.id).await.expect("n1"),
            "PR one",
            "b1",
            &author.id,
            "main",
            "abc",
            &repo.id,
            "f1",
            "def",
            false,
        )
        .await
        .expect("pull 1");
    let p2 = db
        .insert_pull(
            "pb-2",
            &repo.id,
            db.allocate_next_issue_number(&repo.id).await.expect("n2"),
            "PR two",
            "b2",
            &reviewer.id,
            "main",
            "abc",
            &repo.id,
            "f2",
            "ghi",
            false,
        )
        .await
        .expect("pull 2");

    // pull_assignees / pull_labels have no facade writers yet — insert directly.
    let pool = sqlx::SqlitePool::connect(&url).await.expect("raw pool");
    sqlx::query("INSERT INTO pull_assignees (pull_id, user_id) VALUES (?1, ?2)")
        .bind(&p1.id)
        .bind(&author.id)
        .execute(&pool)
        .await
        .expect("assignee p1");
    sqlx::query("INSERT INTO pull_assignees (pull_id, user_id) VALUES (?1, ?2)")
        .bind(&p2.id)
        .bind(&reviewer.id)
        .execute(&pool)
        .await
        .expect("assignee p2");

    let label = db
        .insert_label("plb-1", "bug", "d73a4a", "A bug", None, Some(&repo.id))
        .await
        .expect("insert label");
    sqlx::query("INSERT INTO pull_labels (pull_id, label_id) VALUES (?1, ?2)")
        .bind(&p1.id)
        .bind(&label.id)
        .execute(&pool)
        .await
        .expect("label p1");

    db.insert_pull_review("pr-1", &p1.id, &reviewer.id, "approved", "lgtm", None)
        .await
        .expect("review p1");
    pool.close().await;

    let pull_ids = vec![p1.id.clone(), p2.id.clone()];

    let assignee_pairs = db
        .list_pull_assignees_for_pulls(&pull_ids)
        .await
        .expect("batch assignees");
    assert_eq!(assignee_pairs.len(), 2);
    for (pull_id, want_user) in [(&p1.id, &author.id), (&p2.id, &reviewer.id)] {
        let row = assignee_pairs
            .iter()
            .find(|(pid, _)| pid == pull_id)
            .expect("pair present");
        assert_eq!(row.1.user_id, *want_user);
        assert!(!row.1.username.is_empty());
    }

    // Label filter — name or id, case-insensitive name.
    for needle in [label.id.as_str(), "BUG", "bug"] {
        let hit = db
            .pull_ids_with_label(&pull_ids, needle)
            .await
            .expect("label filter");
        assert_eq!(hit, vec![p1.id.clone()], "needle {needle}");
    }
    assert!(db
        .pull_ids_with_label(&pull_ids, "missing")
        .await
        .expect("no match")
        .is_empty());

    // Reviews batch.
    let reviews = db
        .list_reviews_for_pulls(&pull_ids)
        .await
        .expect("batch reviews");
    assert_eq!(reviews.len(), 1);
    assert_eq!(reviews[0].pull_id, p1.id);
    assert_eq!(reviews[0].state, "approved");

    // comment_count is carried on every pull row via PULL_COLS subquery.
    assert_eq!(p1.comment_count, 0);
    db.insert_pull_comment(
        "pc-1",
        &p1.id,
        &reviewer.id,
        "looks good",
        None,
        None,
        None,
        None,
        None,
        false,
    )
    .await
    .expect("insert pull comment");
    let reloaded = db
        .find_pull_by_repo_number(&repo.id, p1.number)
        .await
        .expect("find")
        .expect("present");
    assert_eq!(reloaded.comment_count, 1);
    let (listed, _) = db
        .list_pulls_for_repo(&repo.id, Some("open"), 0, 20)
        .await
        .expect("list");
    assert_eq!(
        listed
            .iter()
            .find(|r| r.id == p1.id)
            .expect("row")
            .comment_count,
        1
    );
    assert_eq!(
        listed
            .iter()
            .find(|r| r.id == p2.id)
            .expect("row")
            .comment_count,
        0
    );

    // Batch repo/user lookups used by pull list enrichment.
    let repos = db
        .find_repositories_by_ids(std::slice::from_ref(&repo.id))
        .await
        .expect("batch repos");
    assert_eq!(repos.len(), 1);
    let users = db
        .find_users_by_ids(&[author.id.clone(), reviewer.id.clone()])
        .await
        .expect("batch users");
    assert_eq!(users.len(), 2);

    // Empty inputs must not error.
    assert!(db
        .list_pull_assignees_for_pulls(&[])
        .await
        .expect("empty assignees")
        .is_empty());
    assert!(db
        .list_reviews_for_pulls(&[])
        .await
        .expect("empty reviews")
        .is_empty());
    assert!(db
        .pull_ids_with_label(&[], "bug")
        .await
        .expect("empty labels")
        .is_empty());
}

#[tokio::test]
async fn postgres_review_order_follows_insert_order_not_transaction_start() {
    use sqlx::{postgres::PgPoolOptions, Row};
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    let Ok(url) = std::env::var("DATABASE_URL") else {
        eprintln!("skipping: DATABASE_URL unset");
        return;
    };
    if !url.starts_with("postgres://") && !url.starts_with("postgresql://") {
        eprintln!("skipping: DATABASE_URL is not PostgreSQL");
        return;
    }

    let pool = PgPoolOptions::new()
        .max_connections(2)
        .connect(&url)
        .await
        .expect("connect PostgreSQL");
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let schema = format!("pull_review_order_{}_{}", std::process::id(), nonce);
    sqlx::query(sqlx::AssertSqlSafe(format!("CREATE SCHEMA {schema}")))
        .execute(&pool)
        .await
        .expect("create isolated schema");
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "CREATE TABLE {schema}.pull_review_submission_order (id SMALLINT PRIMARY KEY, last_order BIGINT NOT NULL)"
    )))
    .execute(&pool)
    .await
    .expect("create order table");
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "INSERT INTO {schema}.pull_review_submission_order (id, last_order) VALUES (1, 0)"
    )))
    .execute(&pool)
    .await
    .expect("seed order table");
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "CREATE TABLE {schema}.pull_reviews (state TEXT NOT NULL, submitted_at TIMESTAMPTZ NOT NULL DEFAULT now(), submission_order BIGINT NOT NULL)"
    )))
    .execute(&pool)
    .await
    .expect("create reviews table");

    let mut earlier = pool.begin().await.expect("begin earlier transaction");
    let earlier_started = sqlx::query_scalar::<_, chrono::DateTime<chrono::Utc>>("SELECT now()")
        .fetch_one(&mut *earlier)
        .await
        .expect("read earlier transaction timestamp");
    tokio::time::sleep(Duration::from_secs(2)).await;

    let mut later = pool.begin().await.expect("begin later transaction");
    let later_started = sqlx::query_scalar::<_, chrono::DateTime<chrono::Utc>>("SELECT now()")
        .fetch_one(&mut *later)
        .await
        .expect("read later transaction timestamp");
    let approval_order = sqlx::query_scalar::<_, i64>(sqlx::AssertSqlSafe(format!(
        "UPDATE {schema}.pull_review_submission_order SET last_order = last_order + 1 WHERE id = 1 RETURNING last_order"
    )))
    .fetch_one(&mut *later)
    .await
    .expect("allocate approval order");
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "INSERT INTO {schema}.pull_reviews (state, submission_order) VALUES ('approved', $1)"
    )))
    .bind(approval_order)
    .execute(&mut *later)
    .await
    .expect("insert approval");
    later.commit().await.expect("commit later transaction");

    let changes_order = sqlx::query_scalar::<_, i64>(sqlx::AssertSqlSafe(format!(
        "UPDATE {schema}.pull_review_submission_order SET last_order = last_order + 1 WHERE id = 1 RETURNING last_order"
    )))
    .fetch_one(&mut *earlier)
    .await
    .expect("allocate changes-requested order");
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "INSERT INTO {schema}.pull_reviews (state, submission_order) VALUES ('changes_requested', $1)"
    )))
    .bind(changes_order)
    .execute(&mut *earlier)
    .await
    .expect("insert changes-requested review");
    earlier.commit().await.expect("commit earlier transaction");

    let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
        "SELECT state, submitted_at, submission_order FROM {schema}.pull_reviews ORDER BY submission_order"
    )))
    .fetch_all(&pool)
    .await
    .expect("read reviews");
    assert_eq!(approval_order, 1);
    assert_eq!(changes_order, 2);
    assert_eq!(rows[0].get::<String, _>("state"), "approved");
    assert_eq!(rows[1].get::<String, _>("state"), "changes_requested");
    let approval_at = rows[0].get::<chrono::DateTime<chrono::Utc>, _>("submitted_at");
    let changes_at = rows[1].get::<chrono::DateTime<chrono::Utc>, _>("submitted_at");
    assert!(earlier_started < later_started);
    assert!(changes_at < approval_at);

    sqlx::query(sqlx::AssertSqlSafe(format!("DROP SCHEMA {schema} CASCADE")))
        .execute(&pool)
        .await
        .expect("drop isolated schema");
    pool.close().await;
}

#[tokio::test]
async fn mark_pull_merged_only_records_the_first_merge() {
    let dir = tempfile::tempdir().expect("tempdir");
    let url = format!("sqlite:{}", dir.path().join("pull_merge_cas.db").display());
    let db = Database::connect(&url).await.expect("connect");
    db.migrate().await.expect("migrate");

    let author = db
        .create_user(
            "u-merge-cas-author",
            "merge-cas-author@example.com",
            "mergecasauthor",
            Some("hash"),
            "Merge CAS Author",
            "",
            None,
            Role::User,
        )
        .await
        .expect("create author");
    let second_actor = db
        .create_user(
            "u-merge-cas-second",
            "merge-cas-second@example.com",
            "mergecassecond",
            Some("hash"),
            "Merge CAS Second",
            "",
            None,
            Role::User,
        )
        .await
        .expect("create second actor");
    let repo = db
        .insert_repository(
            "r-merge-cas",
            &author.id,
            "user",
            "merge-cas-demo",
            "private",
            "",
            "main",
        )
        .await
        .expect("insert repo");
    let number = db
        .allocate_next_issue_number(&repo.id)
        .await
        .expect("allocate pull number");
    let pull = db
        .insert_pull(
            "p-merge-cas",
            &repo.id,
            number,
            "Merge CAS",
            "body",
            &author.id,
            "main",
            "base-sha",
            &repo.id,
            "feature",
            "head-sha",
            false,
        )
        .await
        .expect("insert pull");
    let claim_id = "claim-merge-cas";
    assert!(db
        .claim_pull_merge(
            &pull.id,
            &pull.head_sha,
            &pull.base_ref,
            None,
            None,
            claim_id,
        )
        .await
        .expect("claim open pull"));
    assert!(!db
        .claim_pull_merge(
            &pull.id,
            &pull.head_sha,
            &pull.base_ref,
            None,
            None,
            "second-claim",
        )
        .await
        .expect("reject competing claim"));
    assert_eq!(
        db.close_pull_and_clear_auto_merge(&pull.id, "2026-12-07T00:00:00Z", &author.id,)
            .await
            .unwrap_err(),
        oxidean_db::PULL_MERGE_IN_PROGRESS
    );
    assert!(db
        .update_pull_head_sha(&pull.id, "racing-head")
        .await
        .is_err());
    assert!(!db
        .mark_pull_merged(
            &pull.id,
            &pull.head_sha,
            &author.id,
            "unclaimed-merge-sha",
            "squash",
            "2026-12-07T00:00:00Z",
        )
        .await
        .expect("unclaimed write cannot finalize claimed pull"));
    assert!(db
        .release_pull_merge_claim(&pull.id, claim_id)
        .await
        .expect("release merge claim"));

    assert!(db
        .set_pull_auto_merge(
            &pull.id,
            &pull.head_sha,
            &pull.base_ref,
            "squash",
            &author.id,
            None,
            None,
        )
        .await
        .expect("arm auto-merge"));
    let armed = db
        .list_armed_pulls_for_repo(&repo.id)
        .await
        .expect("list armed pulls for repo");
    assert_eq!(
        armed.iter().map(|row| row.id.as_str()).collect::<Vec<_>>(),
        [pull.id.as_str()]
    );

    assert_eq!(
        db.update_pull_head_sha(&pull.id, "new-head-sha")
            .await
            .expect("advance stored head and disarm auto-merge"),
        oxidean_db::PullHeadUpdate::Committed { disarmed: true }
    );
    assert!(!db
        .set_pull_auto_merge(
            &pull.id,
            &pull.head_sha,
            &pull.base_ref,
            "squash",
            &author.id,
            None,
            None,
        )
        .await
        .expect("reject stale auto-merge arm"));
    let stale_merge = db
        .mark_pull_merged(
            &pull.id,
            &pull.head_sha,
            &author.id,
            "stale-merge-sha",
            "squash",
            "2026-12-07T00:00:00Z",
        )
        .await
        .expect("stale-head merge attempt");
    assert!(!stale_merge);
    let still_open = db
        .find_pull_by_id(&pull.id)
        .await
        .expect("reload pull after stale attempt")
        .expect("pull exists");
    assert_eq!(still_open.state, "open");
    assert_eq!(still_open.head_sha, "new-head-sha");
    assert!(still_open.auto_merge_method.is_none());

    let closed_number = db
        .allocate_next_issue_number(&repo.id)
        .await
        .expect("allocate closed pull number");
    let closed_pull = db
        .insert_pull(
            "p-merge-cas-closed",
            &repo.id,
            closed_number,
            "Closed pull",
            "body",
            &author.id,
            "main",
            "base-sha",
            &repo.id,
            "closed-feature",
            "closed-head",
            false,
        )
        .await
        .expect("insert pull to close");
    assert!(db
        .close_pull_and_clear_auto_merge(&closed_pull.id, "2026-12-07T00:00:00Z", &author.id,)
        .await
        .expect("close before merge"));
    assert!(!db
        .mark_pull_merged(
            &closed_pull.id,
            "closed-head",
            &author.id,
            "late-merge-sha",
            "squash",
            "2026-12-07T00:01:00Z",
        )
        .await
        .expect("closed pull cannot be marked merged"));
    let still_closed = db
        .find_pull_by_id(&closed_pull.id)
        .await
        .expect("reload closed pull")
        .expect("closed pull exists");
    assert_eq!(still_closed.state, "closed");

    let claimed_number = db
        .allocate_next_issue_number(&repo.id)
        .await
        .expect("allocate claimed pull number");
    let claimed_pull = db
        .insert_pull(
            "p-merge-cas-claimed",
            &repo.id,
            claimed_number,
            "Claimed pull",
            "body",
            &author.id,
            "main",
            "base-sha",
            &repo.id,
            "claimed-feature",
            "claimed-head",
            false,
        )
        .await
        .expect("insert claimed pull");
    assert!(db
        .claim_pull_merge(
            &claimed_pull.id,
            &claimed_pull.head_sha,
            &claimed_pull.base_ref,
            None,
            None,
            "finalizer-claim",
        )
        .await
        .expect("claim finalizer pull"));
    assert!(db
        .mark_claimed_pull_merged(
            &claimed_pull.id,
            &claimed_pull.head_sha,
            &author.id,
            "claimed-merge-sha",
            "squash",
            "2026-12-07T00:02:00Z",
            "finalizer-claim",
        )
        .await
        .expect("finalize claimed pull"));
    assert!(!db
        .release_pull_merge_claim(&claimed_pull.id, "finalizer-claim")
        .await
        .expect("successful finalizer cleared claim"));
    let claimed_merged = db
        .find_pull_by_id(&claimed_pull.id)
        .await
        .expect("reload claimed merge")
        .expect("claimed pull exists");
    assert_eq!(claimed_merged.state, "merged");

    let first_merge = db
        .mark_pull_merged(
            &pull.id,
            "new-head-sha",
            &author.id,
            "first-merge-sha",
            "squash",
            "2026-12-07T00:00:00Z",
        )
        .await
        .expect("record first merge");
    assert!(first_merge);
    let second_merge = db
        .mark_pull_merged(
            &pull.id,
            "new-head-sha",
            &second_actor.id,
            "second-merge-sha",
            "merge",
            "2026-12-07T00:01:00Z",
        )
        .await
        .expect("second merge attempt is idempotent");
    assert!(!second_merge);

    let merged = db
        .find_pull_by_id(&pull.id)
        .await
        .expect("reload pull")
        .expect("pull exists");
    assert_eq!(merged.state, "merged");
    assert_eq!(merged.merged_by.as_deref(), Some(author.id.as_str()));
    assert_eq!(merged.merge_commit_sha.as_deref(), Some("first-merge-sha"));
    assert_eq!(merged.merge_method.as_deref(), Some("squash"));
    assert!(merged.auto_merge_method.is_none());
}

#[tokio::test]
async fn merge_queue_group_claim_is_all_or_none_and_terminal_state_is_conditional() {
    use oxidean_db::{QueueMergeClaim, QueueMergeFinalization};

    let dir = tempfile::tempdir().expect("tempdir");
    let url = format!("sqlite:{}", dir.path().join("mq-claims.db").display());
    let db = Database::connect(&url).await.expect("connect");
    db.migrate().await.expect("migrate");
    let raw = sqlx::SqlitePool::connect(&url)
        .await
        .expect("raw connection");
    let user = db
        .create_user(
            "mq-user",
            "mq-user@example.com",
            "mquser",
            Some("hash"),
            "Queue User",
            "",
            None,
            Role::User,
        )
        .await
        .expect("create user");
    let repo = db
        .insert_repository(
            "mq-repo",
            &user.id,
            "user",
            "mq-claims",
            "public",
            "",
            "main",
        )
        .await
        .expect("create repo");

    let mut pulls = Vec::new();
    let mut entries = Vec::new();
    for (index, head) in [(1_i64, "head-one"), (2_i64, "head-two")] {
        let number = db
            .allocate_next_issue_number(&repo.id)
            .await
            .expect("allocate number");
        let pull_id = format!("mq-pull-{index}");
        let pull = db
            .insert_pull(
                &pull_id,
                &repo.id,
                number,
                "Queue pull",
                "",
                &user.id,
                "main",
                "base-sha",
                &repo.id,
                &format!("feature-{index}"),
                head,
                false,
            )
            .await
            .expect("insert pull");
        let entry = db
            .insert_merge_queue_entry(
                &format!("mq-entry-{index}"),
                &repo.id,
                &pull.id,
                number,
                "main",
                &user.id,
            )
            .await
            .expect("insert queue entry");
        pulls.push(pull);
        entries.push(entry);
    }
    let group = db
        .insert_merge_group(
            "mq-group-claims",
            &repo.id,
            "main",
            "base-sha",
            "refs/heads/gh-readonly-queue/main/group-mq-group-claims",
            "group-head",
        )
        .await
        .expect("insert merge group");
    for entry in &entries {
        assert!(db
            .set_entry_group_and_chain(&entry.id, None, Some(&group.id), "chain-sha", "tested-head")
            .await
            .expect("attach entry to group"));
    }
    let requests = |prefix: &str| {
        entries
            .iter()
            .zip(&pulls)
            .map(|(entry, pull)| QueueMergeClaim {
                entry_id: entry.id.clone(),
                pull_id: pull.id.clone(),
                expected_head_sha: pull.head_sha.clone(),
                base_ref: pull.base_ref.clone(),
                claim_id: format!("{prefix}:{}", pull.id),
                publication_confirmed: false,
            })
            .collect::<Vec<_>>()
    };

    // If the second member is independently claimed, failure to claim the
    // group must roll back the first member rather than strand a partial set.
    assert!(db
        .claim_pull_merge(
            &pulls[1].id,
            &pulls[1].head_sha,
            "main",
            None,
            None,
            "other-owner"
        )
        .await
        .expect("claim competing pull"));
    let blocked = requests("group-owner-a");
    assert!(!db
        .claim_merge_queue_group(&group.id, &blocked)
        .await
        .expect("atomic group claim blocked"));
    assert_eq!(
        sqlx::query_scalar::<_, Option<String>>(
            "SELECT merge_claim_id FROM pull_requests WHERE id = ?1",
        )
        .bind(&pulls[0].id)
        .fetch_one(&raw)
        .await
        .expect("read first pull claim"),
        None,
        "failed all-or-none claim must not leave the first pull claimed"
    );
    db.release_pull_merge_claim(&pulls[1].id, "other-owner")
        .await
        .expect("release competing claim");

    let winner = requests("group-owner-a");
    assert!(db
        .claim_merge_queue_group(&group.id, &winner)
        .await
        .expect("claim whole group"));
    let competitor = requests("group-owner-b");
    assert!(!db
        .claim_merge_queue_group(&group.id, &competitor)
        .await
        .expect("competing claim rejected"));
    let recovery = requests("group-owner-a")
        .into_iter()
        .map(|mut claim| {
            claim.publication_confirmed = true;
            claim
        })
        .collect::<Vec<_>>();
    assert!(db
        .claim_merge_queue_group(&group.id, &recovery)
        .await
        .expect("published group claim can be recovered"));
    for (pull, expected) in pulls.iter().zip(&recovery) {
        let actual: Option<String> =
            sqlx::query_scalar("SELECT merge_claim_id FROM pull_requests WHERE id = ?1")
                .bind(&pull.id)
                .fetch_one(&raw)
                .await
                .expect("read claim");
        assert_eq!(actual.as_deref(), Some(expected.claim_id.as_str()));
    }
    for (pull, previous) in pulls.iter().zip(&winner) {
        assert!(db
            .release_pull_merge_claim(&pull.id, &previous.claim_id)
            .await
            .expect("release recovered claim"));
    }
    assert!(db
        .claim_pull_merge(
            &pulls[1].id,
            &pulls[1].head_sha,
            "main",
            None,
            None,
            "other-owner",
        )
        .await
        .expect("claim competing pull"));
    let foreign_recovery = requests("group-owner-c")
        .into_iter()
        .map(|mut claim| {
            claim.publication_confirmed = true;
            claim
        })
        .collect::<Vec<_>>();
    assert!(!db
        .claim_merge_queue_group(&group.id, &foreign_recovery)
        .await
        .expect("foreign publication claim must remain protected"));
    assert_eq!(
        sqlx::query_scalar::<_, Option<String>>(
            "SELECT merge_claim_id FROM pull_requests WHERE id = ?1",
        )
        .bind(&pulls[0].id)
        .fetch_one(&raw)
        .await
        .expect("read unclaimed first pull"),
        None
    );
    assert_eq!(
        sqlx::query_scalar::<_, Option<String>>(
            "SELECT merge_claim_id FROM pull_requests WHERE id = ?1",
        )
        .bind(&pulls[1].id)
        .fetch_one(&raw)
        .await
        .expect("read foreign claim"),
        Some("other-owner".to_string())
    );
    db.release_pull_merge_claim(&pulls[1].id, "other-owner")
        .await
        .expect("release competing pull");
    assert!(db
        .claim_merge_queue_group(&group.id, &winner)
        .await
        .expect("restore group claim"));

    let blocked_dequeue = db
        .set_merge_queue_entry_state(&entries[0].id, "dequeued", "removed")
        .await
        .expect("claimed queue entry cannot be detached")
        .expect("entry remains present");
    assert_eq!(blocked_dequeue.state, "queued");

    // A stale destroy cannot change the terminal result; an active publisher
    // also prevents destroy from winning while the base ref is in flight.
    assert!(!db
        .destroy_merge_group_if_unclaimed(&group.id)
        .await
        .expect("destroy blocked by active claims"));
    let finalizations = entries
        .iter()
        .zip(&pulls)
        .zip(&recovery)
        .map(|((entry, pull), claim)| QueueMergeFinalization {
            entry_id: entry.id.clone(),
            pull_id: pull.id.clone(),
            expected_head_sha: pull.head_sha.clone(),
            merge_commit_sha: "chain-sha".into(),
            merged_by: user.id.clone(),
            claim_id: claim.claim_id.clone(),
            publication_confirmed: claim.publication_confirmed,
        })
        .collect::<Vec<_>>();
    let mut invalid_finalizations = finalizations.clone();
    invalid_finalizations[1].claim_id = "not-the-owner".into();
    assert!(!db
        .finalize_merge_queue_group(&group.id, &invalid_finalizations, "2026-12-08T00:00:00Z")
        .await
        .expect("failed finalization rolls back"));
    assert_eq!(
        db.find_pull_by_repo_number(&repo.id, pulls[0].number)
            .await
            .expect("read first pull")
            .expect("first pull exists")
            .state,
        "open",
        "partial pull updates must roll back with the failed group finalization"
    );
    assert_eq!(
        db.find_merge_group(&group.id)
            .await
            .expect("read group after rollback")
            .expect("group exists")
            .state,
        "checking"
    );
    assert!(db
        .finalize_merge_queue_group(&group.id, &finalizations, "2026-12-08T00:00:00Z",)
        .await
        .expect("atomic finalization"));
    assert!(!db
        .destroy_merge_group_if_unclaimed(&group.id)
        .await
        .expect("stale destroy loses"));
    assert_eq!(
        db.find_merge_group(&group.id)
            .await
            .expect("read terminal group")
            .expect("group exists")
            .state,
        "merged"
    );
    assert_eq!(
        db.set_merge_group_state(&group.id, "destroyed")
            .await
            .expect("stale terminal transition")
            .expect("group exists")
            .state,
        "merged",
        "a stale destroy transition must not replace merged"
    );
    assert!(!db
        .finalize_merge_queue_group(&group.id, &finalizations, "2026-12-08T00:00:00Z",)
        .await
        .expect("idempotent finalization retry"));
}

#[tokio::test]
async fn merge_claim_blocks_review_and_check_gate_mutations() {
    let nonce = format!(
        "{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_nanos()
    );
    let dir = tempfile::tempdir().expect("tempdir");
    let url = std::env::var("DATABASE_URL")
        .unwrap_or_else(|_| format!("sqlite:{}", dir.path().join("merge-gate.db").display()));
    let db = Database::connect(&url).await.expect("connect");
    db.migrate().await.expect("migrate");
    let username = format!("mergegate{nonce}");
    let user = db
        .create_user(
            &format!("u-{nonce}"),
            &format!("{username}@example.com"),
            &username,
            Some("hash"),
            "Merge Gate User",
            "",
            None,
            Role::User,
        )
        .await
        .expect("create user");
    let repo = db
        .insert_repository(
            &format!("r-{nonce}"),
            &user.id,
            "user",
            &username,
            "private",
            "",
            "main",
        )
        .await
        .expect("insert repo");
    let number = db
        .allocate_next_issue_number(&repo.id)
        .await
        .expect("allocate pull number");
    let pull = db
        .insert_pull(
            &format!("p-{nonce}"),
            &repo.id,
            number,
            "Merge gate",
            "body",
            &user.id,
            "main",
            "base-sha",
            &repo.id,
            "feature",
            "head-sha",
            false,
        )
        .await
        .expect("insert pull");
    let review = db
        .insert_pull_review(
            &format!("review-{nonce}"),
            &pull.id,
            &user.id,
            "approved",
            "",
            Some(&pull.head_sha),
        )
        .await
        .expect("insert approval");
    let comment = db
        .insert_pull_comment(
            &format!("comment-{nonce}"),
            &pull.id,
            &user.id,
            "review thread",
            Some("src/lib.rs"),
            Some("RIGHT"),
            Some(1),
            None,
            Some(&pull.head_sha),
            false,
        )
        .await
        .expect("insert review thread");
    let pending_comment = db
        .insert_pull_comment(
            &format!("pc-{nonce}"),
            &pull.id,
            &user.id,
            "pending review comment",
            Some("src/lib.rs"),
            Some("RIGHT"),
            Some(2),
            None,
            Some(&pull.head_sha),
            true,
        )
        .await
        .expect("insert pending comment");
    let suite = db
        .insert_check_suite(&oxidean_db::checks::NewCheckSuite {
            id: &format!("suite-{nonce}"),
            repository_id: &repo.id,
            head_sha: &pull.head_sha,
            head_branch: Some("feature"),
            app: "api",
            run_id: None,
            status: "completed",
            conclusion: Some("success"),
            url: None,
            creator_id: Some(&user.id),
        })
        .await
        .expect("insert suite");
    let check = db
        .insert_check_run(&oxidean_db::checks::NewCheckRun {
            id: &format!("check-{nonce}"),
            repository_id: &repo.id,
            check_suite_id: &suite.id,
            name: "build",
            head_sha: &pull.head_sha,
            status: "completed",
            conclusion: Some("success"),
            details_url: None,
            external_id: None,
            output_title: None,
            output_summary: None,
            output_text: None,
            job_id: None,
            run_id: None,
            creator_id: Some(&user.id),
            started_at: None,
            completed_at: None,
        })
        .await
        .expect("insert check run");
    let stale_update = db
        .update_check_run(
            &check.id,
            &oxidean_db::checks::CheckRunPatch {
                status: Some("in_progress"),
                conclusion: Some(None),
                ..Default::default()
            },
        )
        .await
        .expect("apply stale check-run update");
    assert_eq!(stale_update.row.status, "in_progress");
    assert_eq!(stale_update.row.conclusion, None);
    assert_eq!(stale_update.previous_status, "completed");
    assert!(db
        .set_pull_auto_merge(
            &pull.id,
            &pull.head_sha,
            &pull.base_ref,
            "squash",
            &user.id,
            None,
            None,
        )
        .await
        .expect("arm pull"));
    assert_eq!(
        db.update_pull_head_sha(&pull.id, &pull.head_sha)
            .await
            .expect("repeat unchanged head"),
        oxidean_db::PullHeadUpdate::Unchanged
    );
    assert!(db
        .find_pull_by_id(&pull.id)
        .await
        .expect("read pull after unchanged head")
        .expect("pull remains")
        .auto_merge_method
        .is_some());
    assert!(db
        .update_pull_fields(
            &pull.id,
            &pull.title,
            &pull.body,
            Some(pull.draft),
            Some(("release", &pull.base_sha)),
        )
        .await
        .expect("retarget disarms auto-merge"));
    assert!(db
        .find_pull_by_id(&pull.id)
        .await
        .expect("read retargeted pull")
        .expect("pull remains")
        .auto_merge_method
        .is_none());
    db.update_pull_fields(
        &pull.id,
        &pull.title,
        &pull.body,
        Some(pull.draft),
        Some((&pull.base_ref, &pull.base_sha)),
    )
    .await
    .expect("restore pull base");
    db.upsert_commit_status(
        &format!("status-{nonce}"),
        &repo.id,
        &pull.head_sha,
        "ci/build",
        "success",
        "passed",
        None,
        Some(&user.id),
    )
    .await
    .expect("insert commit status");
    let before_attach = db
        .insert_merge_queue_entry(
            &format!("mqa-{nonce}"),
            &repo.id,
            &pull.id,
            pull.number,
            "race-before",
            &user.id,
        )
        .await
        .expect("insert before-attach entry");
    let claim_id = format!("claim-{nonce}");
    assert!(db
        .claim_pull_merge(
            &pull.id,
            &pull.head_sha,
            &pull.base_ref,
            None,
            None,
            &claim_id,
        )
        .await
        .expect("claim pull"));

    let review_id = format!("rs-{nonce}");
    assert_eq!(
        db.insert_pull_review_with_comments(
            &review_id,
            &pull.id,
            &user.id,
            "commented",
            "pending comment submission",
            Some(&pull.head_sha),
            std::slice::from_ref(&pending_comment.id),
        )
        .await
        .expect_err("review submission must be rejected during publication"),
        oxidean_db::PULL_MERGE_IN_PROGRESS
    );
    assert!(db
        .find_pull_review_by_id(&review_id)
        .await
        .expect("read rejected review")
        .is_none());
    let unchanged_comment = db
        .find_pull_comment_by_id(&pending_comment.id)
        .await
        .expect("read pending comment")
        .expect("pending comment remains");
    assert!(unchanged_comment.pending);
    assert!(unchanged_comment.review_id.is_none());

    assert_eq!(
        db.update_pull_fields(
            &pull.id,
            &pull.title,
            &pull.body,
            Some(pull.draft),
            Some((&pull.base_ref, &pull.base_sha)),
        )
        .await
        .expect_err("pull updates must be rejected during publication"),
        oxidean_db::PULL_MERGE_IN_PROGRESS
    );
    assert_eq!(
        db.insert_merge_queue_entry(
            &format!("queue-{nonce}"),
            &repo.id,
            &pull.id,
            number,
            "main",
            &user.id,
        )
        .await
        .expect_err("queue admission must be rejected during publication"),
        oxidean_db::PULL_MERGE_IN_PROGRESS
    );
    assert_eq!(
        db.insert_pull_review(
            &format!("nr-{nonce}"),
            &pull.id,
            &user.id,
            "changes_requested",
            "",
            Some(&pull.head_sha),
        )
        .await
        .expect_err("new reviews must be rejected during publication"),
        oxidean_db::PULL_MERGE_IN_PROGRESS
    );
    assert_eq!(
        db.insert_pull_comment(
            &format!("lc-{nonce}"),
            &pull.id,
            &user.id,
            "late review comment",
            Some("src/lib.rs"),
            Some("RIGHT"),
            Some(3),
            None,
            Some(&pull.head_sha),
            false,
        )
        .await
        .expect_err("new review comments must be rejected during publication"),
        oxidean_db::PULL_MERGE_IN_PROGRESS
    );
    assert_eq!(
        db.delete_pull_comment(&comment.id)
            .await
            .expect_err("thread deletion must be rejected during publication"),
        oxidean_db::PULL_MERGE_IN_PROGRESS
    );
    assert_eq!(
        db.link_pull_comments_to_review(
            &pull.id,
            &review.id,
            &user.id,
            std::slice::from_ref(&pending_comment.id),
        )
        .await
        .expect_err("pending review submission must be rejected during publication"),
        oxidean_db::PULL_MERGE_IN_PROGRESS
    );
    assert_eq!(
        db.dismiss_pull_review(&review.id, None, "2026-12-08T00:00:00Z")
            .await
            .expect_err("review dismissal must be rejected during publication"),
        oxidean_db::PULL_MERGE_IN_PROGRESS
    );
    assert_eq!(
        db.set_pull_comment_resolved(&comment.id, true)
            .await
            .expect_err("thread resolution must be rejected during publication"),
        oxidean_db::PULL_MERGE_IN_PROGRESS
    );
    assert_eq!(
        db.upsert_commit_status(
            &format!("ns-{nonce}"),
            &repo.id,
            &pull.head_sha,
            "ci/build",
            "failure",
            "failed",
            None,
            Some(&user.id),
        )
        .await
        .expect_err("commit status update must be rejected during publication"),
        oxidean_db::PULL_MERGE_IN_PROGRESS
    );
    assert_eq!(
        db.update_check_run(
            &check.id,
            &oxidean_db::checks::CheckRunPatch {
                status: Some("completed"),
                conclusion: Some(Some("failure")),
                ..Default::default()
            },
        )
        .await
        .expect_err("check run update must be rejected during publication"),
        oxidean_db::PULL_MERGE_IN_PROGRESS
    );
    assert_eq!(
        db.insert_check_run(&oxidean_db::checks::NewCheckRun {
            id: &format!("nc-{nonce}"),
            repository_id: &repo.id,
            check_suite_id: &suite.id,
            name: "late-check",
            head_sha: &pull.head_sha,
            status: "completed",
            conclusion: Some("failure"),
            details_url: None,
            external_id: None,
            output_title: None,
            output_summary: None,
            output_text: None,
            job_id: None,
            run_id: None,
            creator_id: Some(&user.id),
            started_at: None,
            completed_at: None,
        })
        .await
        .expect_err("new check runs must be rejected during publication"),
        oxidean_db::PULL_MERGE_IN_PROGRESS
    );

    assert_eq!(
        db.find_pull_review_by_id(&review.id)
            .await
            .expect("read approval")
            .expect("approval exists")
            .state,
        "approved"
    );
    assert!(
        db.find_pull_comment_by_id(&pending_comment.id)
            .await
            .expect("read pending comment")
            .expect("pending comment exists")
            .pending
    );
    assert!(db
        .find_pull_comment_by_id(&format!("lc-{nonce}"))
        .await
        .expect("read late comment")
        .is_none());
    assert!(
        !db.find_pull_comment_by_id(&comment.id)
            .await
            .expect("read comment")
            .expect("comment exists")
            .resolved
    );
    assert_eq!(
        db.list_commit_statuses(&repo.id, &pull.head_sha)
            .await
            .expect("read status")
            .first()
            .expect("status exists")
            .state,
        "success"
    );
    assert_eq!(
        db.find_check_run(&check.id)
            .await
            .expect("read check run")
            .expect("check exists")
            .conclusion,
        None
    );

    let before_group = db
        .insert_merge_group(
            &format!("mqbg-{nonce}"),
            &repo.id,
            "race-before",
            "base-sha",
            "refs/heads/queue/race-before",
            "head-sha",
        )
        .await
        .expect("insert before-attach group");
    assert!(db
        .set_entry_group_and_chain(
            &before_attach.id,
            None,
            Some(&before_group.id),
            "chain-sha",
            "tested-head"
        )
        .await
        .expect("attach before dequeue"));
    db.release_pull_merge_claim(&pull.id, &claim_id)
        .await
        .expect("release pull claim before dequeue");
    let dequeued = db
        .set_merge_queue_entry_state(&before_attach.id, "dequeued", "closed")
        .await
        .expect("dequeue attached entry")
        .expect("entry remains");
    assert_eq!(dequeued.state, "dequeued");
    assert_eq!(dequeued.group_id.as_deref(), Some(before_group.id.as_str()));

    let second_number = db
        .allocate_next_issue_number(&repo.id)
        .await
        .expect("allocate second queue number");
    let second_pull = db
        .insert_pull(
            &format!("pqr-{nonce}"),
            &repo.id,
            second_number,
            "Queue race",
            "body",
            &user.id,
            "main",
            "base-sha",
            &repo.id,
            "feature-queue-race",
            "queue-race-head",
            false,
        )
        .await
        .expect("insert second queue pull");
    let after_attach = db
        .insert_merge_queue_entry(
            &format!("mqaa-{nonce}"),
            &repo.id,
            &second_pull.id,
            second_pull.number,
            "race-after",
            &user.id,
        )
        .await
        .expect("insert after-attach entry");
    let after_group = db
        .insert_merge_group(
            &format!("mqag-{nonce}"),
            &repo.id,
            "race-after",
            "base-sha",
            "refs/heads/queue/race-after",
            "head-sha",
        )
        .await
        .expect("insert after-attach group");
    let dequeued = db
        .set_merge_queue_entry_state(&after_attach.id, "dequeued", "closed")
        .await
        .expect("dequeue unassigned entry")
        .expect("entry remains");
    assert!(dequeued.group_id.is_none());
    assert!(!db
        .set_entry_group_and_chain(
            &after_attach.id,
            None,
            Some(&after_group.id),
            "chain-sha",
            "tested-head"
        )
        .await
        .expect("reject attachment after dequeue"));
    assert!(db
        .find_merge_queue_entry(&after_attach.id)
        .await
        .expect("reload dequeued entry")
        .expect("entry remains")
        .group_id
        .is_none());

    let draft_entry = db
        .insert_merge_queue_entry(
            &format!("mdo-{nonce}"),
            &repo.id,
            &second_pull.id,
            second_pull.number,
            "draft-race",
            &user.id,
        )
        .await
        .expect("insert draft queue entry");
    db.update_pull_fields(
        &second_pull.id,
        &second_pull.title,
        &second_pull.body,
        Some(true),
        Some((&second_pull.base_ref, &second_pull.base_sha)),
    )
    .await
    .expect("mark pull draft");
    assert_eq!(
        db.dequeue_merge_queue_entry_for_draft_transition(
            &draft_entry.id,
            &second_pull.id,
            "draft",
        )
        .await
        .expect("dequeue draft entry")
        .expect("draft entry remains")
        .state,
        "dequeued"
    );
    db.update_pull_fields(
        &second_pull.id,
        &second_pull.title,
        &second_pull.body,
        Some(false),
        Some((&second_pull.base_ref, &second_pull.base_sha)),
    )
    .await
    .expect("mark pull ready");
    let requeued = db
        .insert_merge_queue_entry(
            &format!("mdn-{nonce}"),
            &repo.id,
            &second_pull.id,
            second_pull.number,
            "ready-again",
            &user.id,
        )
        .await
        .expect("insert ready queue entry");
    assert!(db
        .dequeue_merge_queue_entry_for_draft_transition(&draft_entry.id, &second_pull.id, "draft",)
        .await
        .expect("ignore stale draft entry")
        .is_none());
    assert!(db
        .dequeue_merge_queue_entry_for_draft_transition(&requeued.id, &second_pull.id, "draft",)
        .await
        .expect("ignore ready queue entry")
        .is_none());
    assert_eq!(
        db.find_queued_entry_for_pull(&second_pull.id)
            .await
            .expect("find ready queue entry")
            .expect("ready queue entry remains")
            .id,
        requeued.id
    );

    let stale_member = db
        .insert_merge_queue_entry(
            &format!("mst-{nonce}"),
            &repo.id,
            &pull.id,
            pull.number,
            "main",
            &user.id,
        )
        .await
        .expect("insert stale group member");
    let stale_group = db
        .insert_merge_group(
            &format!("msg-{nonce}"),
            &repo.id,
            "main",
            "base-sha",
            &format!("refs/heads/queue/stale-old-{nonce}"),
            "stale-head",
        )
        .await
        .expect("insert stale group");
    let current_group = db
        .insert_merge_group(
            &format!("mcg-{nonce}"),
            &repo.id,
            "release",
            "base-sha",
            &format!("refs/heads/queue/stale-new-{nonce}"),
            "current-head",
        )
        .await
        .expect("insert current group");
    assert!(db
        .set_entry_group_and_chain(
            &stale_member.id,
            None,
            Some(&stale_group.id),
            "stale-chain",
            &pull.head_sha,
        )
        .await
        .expect("attach stale group member"));
    assert!(db
        .set_entry_group_and_chain(&stale_member.id, Some(&stale_group.id), None, "", "",)
        .await
        .expect("detach stale group member"));
    assert!(db
        .set_entry_group_and_chain(
            &stale_member.id,
            None,
            Some(&current_group.id),
            "current-chain",
            &pull.head_sha,
        )
        .await
        .expect("attach member to current group"));
    assert!(db
        .dequeue_merge_queue_entry_for_group_member(
            &stale_member.id,
            &pull.id,
            &stale_group.id,
            "head_changed",
        )
        .await
        .expect("ignore stale group membership")
        .is_none());
    let current_member = db
        .find_merge_queue_entry(&stale_member.id)
        .await
        .expect("reload current group member")
        .expect("current group member remains");
    assert_eq!(current_member.state, "queued");
    assert_eq!(
        current_member.group_id.as_deref(),
        Some(current_group.id.as_str())
    );
}

#[test]
fn pull_merge_publication_migration_exists_for_every_dialect() {
    for dialect in ["sqlite", "postgres", "mysql"] {
        let path = format!(
            "{}/migrations/{dialect}/0110_pull_merge_publications.sql",
            env!("CARGO_MANIFEST_DIR")
        );
        let sql =
            std::fs::read_to_string(&path).unwrap_or_else(|_| panic!("{dialect}: missing {path}"));
        for needle in [
            "pull_merge_publications",
            "claim_id",
            "merge_sha",
            "base_sha",
            "head_sha",
            "last_activity_at",
        ] {
            assert!(
                sql.contains(needle),
                "{dialect}: migration must contain {needle}"
            );
        }
        let path = format!(
            "{}/migrations/{dialect}/0111_merge_queue_tested_head_sha.sql",
            env!("CARGO_MANIFEST_DIR")
        );
        let sql =
            std::fs::read_to_string(&path).unwrap_or_else(|_| panic!("{dialect}: missing {path}"));
        assert!(
            sql.contains("tested_head_sha"),
            "{dialect}: queue migration must add tested_head_sha"
        );
    }
}

#[tokio::test]
async fn pull_merge_publication_journal_is_recoverable() {
    use oxidean_db::pull_merge_publications::PullMergePublicationRow;

    let dir = tempfile::tempdir().expect("tempdir");
    let url = format!(
        "sqlite:{}",
        dir.path().join("merge-publication.db").display()
    );
    let db = Database::connect(&url).await.expect("connect");
    db.migrate().await.expect("migrate");
    let author = db
        .create_user(
            "u-merge-journal",
            "merge-journal@example.com",
            "mergejournal",
            Some("hash"),
            "Merge Journal",
            "",
            None,
            Role::User,
        )
        .await
        .expect("create author");
    let repo = db
        .insert_repository(
            "r-merge-journal",
            &author.id,
            "user",
            "merge-journal",
            "private",
            "",
            "main",
        )
        .await
        .expect("insert repo");
    let pull = db
        .insert_pull(
            "p-merge-journal",
            &repo.id,
            1,
            "Recoverable merge",
            "",
            &author.id,
            "main",
            "base-sha",
            &repo.id,
            "feature",
            "head-sha",
            false,
        )
        .await
        .expect("insert pull");
    let claim_id = "claim-merge-journal".to_string();
    let publication = PullMergePublicationRow {
        claim_id: claim_id.clone(),
        pull_id: pull.id.clone(),
        repository_id: repo.id.clone(),
        base_ref: "main".into(),
        base_sha: "base-sha".into(),
        head_sha: "head-sha".into(),
        merge_method: "squash".into(),
        merged_by: author.id.clone(),
        actor_login: author.username.clone(),
        commit_message: "Recoverable merge".into(),
        delete_branch: false,
        auto_merge: false,
        merge_sha: None,
        merged_at: "2026-01-01T00:00:00Z".into(),
        last_activity_at: "2026-01-01T00:00:00Z".into(),
    };
    assert!(db
        .claim_pull_merge_with_publication(&pull.id, "head-sha", "main", None, None, &publication,)
        .await
        .expect("atomically claim pull and persist publication"));
    assert!(db
        .set_pull_merge_publication_sha(&pull.id, &claim_id, "merge-sha")
        .await
        .expect("record publication SHA"));
    let stored = db
        .find_pull_merge_publication(&pull.id)
        .await
        .expect("load publication")
        .expect("publication exists");
    assert_eq!(stored.claim_id, claim_id);
    assert_eq!(stored.merge_sha.as_deref(), Some("merge-sha"));
    assert_eq!(stored.base_sha, "base-sha");
    assert!(db
        .discard_pull_merge_publication_and_release(&pull.id, &stored.claim_id)
        .await
        .expect("discard and release"));
    assert!(db
        .find_pull_merge_publication(&pull.id)
        .await
        .expect("load discarded publication")
        .is_none());
    assert!(db
        .claim_pull_merge(&pull.id, "head-sha", "main", None, None, "retry-claim")
        .await
        .expect("reclaim pull after recovery"));
    assert!(db
        .release_pull_merge_claim(&pull.id, "retry-claim")
        .await
        .expect("release retry claim"));
    let mut stale = publication;
    stale.claim_id = "stale-claim".into();
    assert!(db
        .claim_pull_merge_with_publication(&pull.id, "head-sha", "main", None, None, &stale)
        .await
        .expect("claim pull with stale publication"));
    assert!(db
        .discard_stale_pull_merge_publication_and_release(
            &pull.id,
            &stale.claim_id,
            "2026-01-02T00:00:00Z",
        )
        .await
        .expect("discard stale publication"));
    assert!(db
        .find_pull_merge_publication(&pull.id)
        .await
        .expect("find stale publication")
        .is_none());
}

#[tokio::test]
async fn list_open_pulls_for_head_repo_ref_returns_all_matches() {
    let dir = tempfile::tempdir().expect("tempdir");
    let url = format!("sqlite:{}", dir.path().join("pulls_head_ref.db").display());
    let db = Database::connect(&url).await.expect("connect");
    db.migrate().await.expect("migrate");
    let author = db
        .create_user(
            "u-head-ref",
            "head-ref@example.com",
            "headref",
            Some("hash"),
            "Head Ref",
            "",
            None,
            Role::User,
        )
        .await
        .expect("create author");
    let base = db
        .insert_repository(
            "r-head-base",
            &author.id,
            "user",
            "head-base",
            "public",
            "",
            "main",
        )
        .await
        .expect("create base repo");
    let head = db
        .insert_repository(
            "r-head-fork",
            &author.id,
            "user",
            "head-fork",
            "public",
            "",
            "main",
        )
        .await
        .expect("create head repo");
    for number in 1..=501 {
        db.insert_pull(
            &format!("p-head-{number}"),
            &base.id,
            number,
            "title",
            "",
            &author.id,
            "main",
            "base-sha",
            &head.id,
            "feature",
            "head-sha",
            false,
        )
        .await
        .expect("insert pull");
    }
    let pulls = db
        .list_open_pulls_for_head_repo_ref(&head.id, "feature")
        .await
        .expect("list open pulls");
    assert_eq!(pulls.len(), 501);
}
