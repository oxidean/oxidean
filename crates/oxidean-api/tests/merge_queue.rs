//! Merge queue — `required_merge_queue` protection, the `merge_queue.*`
//! RPC surface, and the group lifecycle (form → checks → land | destroy).
//!
//! Parity anchors:
//! - Direct `pull.merge` is rejected while a matching rule requires the
//!   queue (`pull.merge_queue_required`).
//! - Enqueue admits only protected, mergeable, open non-draft PRs; one live
//!   slot per pull.
//! - A formed group materializes a merge-commit chain on
//!   `refs/heads/gh-readonly-queue/{base}/group-{id}` — the exact sha
//!   `merge_group` runs check out.
//! - All-successful suites land the train: base fast-forwards, PRs merge on
//!   their chain links, entries flip `merged`.
//! - Any non-success destroys the group and dequeues members
//!   `failed_checks`; a base push destroys and re-forms on the new tip;
//!   head moves remove the entry `head_changed`.

mod support;

use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use oxidean_api::email::{EmailSender, LogSink};
use oxidean_api::merge_queue::{after_base_pushed, after_suite_completed, MqDeps};
use oxidean_api::{build_cors, router_with_state, AppState};
use oxidean_api_core::merge_queue::{repo_coords, resolve_group_after_base_push};
use oxidean_db::Database;
use oxidean_git::{CliGitBackend, FileChange, GitBackend};
use tower::ServiceExt;

struct T {
    app: axum::Router,
    db: Database,
    repos_dir: std::path::PathBuf,
    pages_dir: std::path::PathBuf,
    git: CliGitBackend,
    _dir: tempfile::TempDir,
}

async fn test_app() -> T {
    let dir = tempfile::tempdir().unwrap();
    let repos = dir.path().join("repos");
    let pages = dir.path().join("pages");
    let url = format!("sqlite:{}", dir.path().join("mq.db").display());
    let db = support::connect_test_db(&url).await.unwrap();
    db.migrate().await.unwrap();
    support::unlock_signup(&db).await;
    let state = AppState::new(
        db.clone(),
        Arc::new(LogSink) as Arc<dyn EmailSender>,
        "development",
    )
    .with_repos_dir(repos.clone())
    .with_pages_dir(pages.clone());
    let cors = build_cors("development", None).expect("cors");
    T {
        app: router_with_state(state, cors),
        db,
        repos_dir: repos,
        pages_dir: pages,
        git: CliGitBackend::new(),
        _dir: dir,
    }
}

impl T {
    fn deps(&self) -> MqDeps {
        MqDeps {
            db: self.db.clone(),
            git: Arc::new(CliGitBackend::new()),
            repos_dir: self.repos_dir.clone(),
            pages_dir: self.pages_dir.clone(),
            env_name: "development".into(),
            job_token_actor: false,
            actions_enabled: false,
        }
    }

    fn bare(&self, owner: &str, name: &str) -> std::path::PathBuf {
        self.repos_dir.join(owner).join(format!("{name}.git"))
    }
}

fn rpc_req(body: &str) -> Request<Body> {
    Request::builder()
        .method("POST")
        .uri("/api/rpc")
        .header("content-type", "application/json")
        .header("Oxidean-RPC-Version", "1")
        .body(Body::from(body.to_owned()))
        .unwrap()
}

fn rpc_req_cookie(body: &str, cookie: &str) -> Request<Body> {
    Request::builder()
        .method("POST")
        .uri("/api/rpc")
        .header("content-type", "application/json")
        .header("Oxidean-RPC-Version", "1")
        .header("cookie", cookie)
        .body(Body::from(body.to_owned()))
        .unwrap()
}

/// Error responses are 4xx with the `{ok:false,error}` envelope in the
/// body — callers assert `ok`/codes, not the HTTP status.
async fn rpc_json(app: &axum::Router, cookie: &str, body: &str) -> serde_json::Value {
    let res = app
        .clone()
        .oneshot(rpc_req_cookie(body, cookie))
        .await
        .unwrap();
    serde_json::from_slice(&res.into_body().collect().await.unwrap().to_bytes()).unwrap()
}

async fn signup_and_login(app: &axum::Router, email: &str, username: &str) -> (String, String) {
    let signup = app
        .clone()
        .oneshot(rpc_req(&format!(
            r#"{{"procedure":"auth.signup","input":{{"email":"{email}","username":"{username}","password": "test-password-123"}}}}"#
        )))
        .await
        .unwrap();
    let signup_status = signup.status();
    let signup_body = signup.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(
        signup_status,
        StatusCode::OK,
        "{}",
        String::from_utf8_lossy(&signup_body)
    );
    let login = app
        .clone()
        .oneshot(rpc_req(&format!(
            r#"{{"procedure":"auth.login","input":{{"identifier":"{email}","password": "test-password-123","remember_me":false}}}}"#
        )))
        .await
        .unwrap();
    assert_eq!(login.status(), StatusCode::OK);
    let cookie = login
        .headers()
        .get("set-cookie")
        .expect("Set-Cookie")
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .trim()
        .to_string();
    let v: serde_json::Value =
        serde_json::from_slice(&login.into_body().collect().await.unwrap().to_bytes()).unwrap();
    (cookie, v["data"]["id"].as_str().unwrap().to_string())
}

async fn verify_user(db: &Database, user_id: &str) {
    let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    db.set_email_verified_at(user_id, &now)
        .await
        .expect("verify");
}

/// Signup + verify + repo, then a `feature` branch carrying a commit `main`
/// lacks — the PR head must differ from base for merge-queue chaining.
async fn seed(t: &T, email: &str, username: &str, name: &str) -> (String, String) {
    let (cookie, uid) = signup_and_login(&t.app, email, username).await;
    verify_user(&t.db, &uid).await;
    let create = rpc_json(
        &t.app,
        &cookie,
        &format!(
            r#"{{"procedure":"repo.create","input":{{"name":"{name}","visibility":"public","description":"","stack_id":"rust","license_id":"MIT","gitignore_id":"Rust"}}}}"#
        ),
    )
    .await;
    assert_eq!(create["ok"], true, "{create}");
    let br = rpc_json(
        &t.app,
        &cookie,
        &format!(
            r#"{{"procedure":"repo.branchCreate","input":{{"owner":"{username}","name":"{name}","branch":"feature","start":"main"}}}}"#
        ),
    )
    .await;
    assert_eq!(br["ok"], true, "{br}");
    // A real head commit on feature — merge-queue chain links need it.
    t.git
        .commit_files(
            &t.bare(username, name),
            "feature",
            "feature",
            "feature change",
            &[FileChange::Upsert {
                path: "feature.txt".into(),
                content: b"feature\n".to_vec(),
            }],
            "T",
            "t@t",
            None,
            "admin",
        )
        .await
        .expect("seed feature commit");
    (cookie, uid)
}

async fn open_pr(t: &T, cookie: &str, username: &str, name: &str) -> i64 {
    let pr = rpc_json(
        &t.app,
        cookie,
        &format!(
            r#"{{"procedure":"pull.create","input":{{"owner":"{username}","name":"{name}","title":"Change","base_ref":"main","head_ref":"feature"}}}}"#
        ),
    )
    .await;
    assert_eq!(pr["ok"], true, "{pr}");
    pr["data"]["number"].as_i64().unwrap()
}

async fn require_queue(t: &T, cookie: &str, username: &str, name: &str) {
    let rule = rpc_json(
        &t.app,
        cookie,
        &format!(
            r#"{{"procedure":"repo.branchProtection.create","input":{{"owner":"{username}","name":"{name}","pattern":"main","required_merge_queue":true}}}}"#
        ),
    )
    .await;
    assert_eq!(rule["ok"], true, "{rule}");
    assert_eq!(rule["data"]["required_merge_queue"], true, "{rule}");
}

async fn suite(
    db: &Database,
    repo_id: &str,
    head_sha: &str,
    status: &str,
    conclusion: Option<&str>,
) {
    db.insert_check_suite(&oxidean_db::checks::NewCheckSuite {
        id: &uuid::Uuid::new_v4().to_string(),
        repository_id: repo_id,
        head_sha,
        head_branch: None,
        app: "test",
        run_id: None,
        status,
        conclusion,
        url: None,
        creator_id: None,
    })
    .await
    .expect("insert check suite");
}

#[tokio::test]
async fn merge_queue_waits_for_check_suites_past_listing_limit() {
    let t = test_app().await;
    let (cookie, uid) = seed(&t, "q-suite-cap@ex.com", "q-suite-cap", "suite-cap").await;
    let number = open_pr(&t, &cookie, "q-suite-cap", "suite-cap").await;
    require_queue(&t, &cookie, "q-suite-cap", "suite-cap").await;
    let enqueued = rpc_json(
        &t.app,
        &cookie,
        &format!(
            r#"{{"procedure":"merge_queue.enqueue","input":{{"owner":"q-suite-cap","name":"suite-cap","number":{number}}}}}"#
        ),
    )
    .await;
    assert_eq!(enqueued["ok"], true, "{enqueued}");
    let group_head = enqueued["data"]["group"]["head_sha"].as_str().unwrap();
    let repo =
        t.db.find_repository_by_owner_name(&uid, "suite-cap")
            .await
            .unwrap()
            .unwrap();

    suite(&t.db, &repo.id, group_head, "in_progress", None).await;
    for _ in 0..50 {
        suite(&t.db, &repo.id, group_head, "completed", Some("success")).await;
    }
    after_suite_completed(&t.deps(), &repo.id, group_head, "success").await;

    assert_eq!(
        t.db.find_checking_merge_group(&repo.id, "main")
            .await
            .unwrap()
            .unwrap()
            .head_sha,
        group_head
    );
}

#[tokio::test]
async fn stale_base_push_callback_does_not_land_an_untested_group() {
    let t = test_app().await;
    let (cookie, uid) = seed(&t, "q-base-rewind@ex.com", "q-base-rewind", "base-rewind").await;
    let number = open_pr(&t, &cookie, "q-base-rewind", "base-rewind").await;
    require_queue(&t, &cookie, "q-base-rewind", "base-rewind").await;
    let enqueued = rpc_json(
        &t.app,
        &cookie,
        &format!(
            r#"{{"procedure":"merge_queue.enqueue","input":{{"owner":"q-base-rewind","name":"base-rewind","number":{number}}}}}"#
        ),
    )
    .await;
    assert_eq!(enqueued["ok"], true, "{enqueued}");
    let group_id = enqueued["data"]["group"]["id"].as_str().unwrap();
    let group_head = enqueued["data"]["group"]["head_sha"].as_str().unwrap();
    let repo =
        t.db.find_repository_by_owner_name(&uid, "base-rewind")
            .await
            .unwrap()
            .unwrap();
    let group = t.db.find_merge_group(group_id).await.unwrap().unwrap();
    let bare = t.bare("q-base-rewind", "base-rewind");
    t.git
        .commit_files(
            &bare,
            "main",
            "main",
            "temporary base movement",
            &[FileChange::Upsert {
                path: "temporary.txt".into(),
                content: b"temporary\n".to_vec(),
            }],
            "T",
            "t@t",
            None,
            "admin",
        )
        .await
        .unwrap();
    t.git
        .update_ref(&bare, "refs/heads/main", &group.base_sha)
        .await
        .unwrap();

    after_base_pushed(&t.deps(), &repo.id, "main").await;

    assert_eq!(
        t.db.find_merge_group(group_id)
            .await
            .unwrap()
            .unwrap()
            .state,
        "checking"
    );
    assert_eq!(
        t.git.rev_parse(&bare, "refs/heads/main").await.unwrap(),
        group.base_sha
    );
    suite(&t.db, &repo.id, group_head, "completed", Some("success")).await;
    after_suite_completed(&t.deps(), &repo.id, group_head, "success").await;
    assert_eq!(
        t.db.find_merge_group(group_id)
            .await
            .unwrap()
            .unwrap()
            .state,
        "merged"
    );
}

#[tokio::test]
async fn stale_base_push_observation_cannot_publish_after_base_rewinds() {
    let t = test_app().await;
    let (cookie, uid) = seed(
        &t,
        "q-base-rewind-race@ex.com",
        "base-rewind-race",
        "base-rewind-race",
    )
    .await;
    let number = open_pr(&t, &cookie, "base-rewind-race", "base-rewind-race").await;
    require_queue(&t, &cookie, "base-rewind-race", "base-rewind-race").await;
    let enqueued = rpc_json(
        &t.app,
        &cookie,
        &format!(
            r#"{{"procedure":"merge_queue.enqueue","input":{{"owner":"base-rewind-race","name":"base-rewind-race","number":{number}}}}}"#
        ),
    )
    .await;
    assert_eq!(enqueued["ok"], true, "{enqueued}");
    let group_id = enqueued["data"]["group"]["id"].as_str().unwrap();
    let repo =
        t.db.find_repository_by_owner_name(&uid, "base-rewind-race")
            .await
            .unwrap()
            .unwrap();
    let group = t.db.find_merge_group(group_id).await.unwrap().unwrap();
    let bare = t.bare("base-rewind-race", "base-rewind-race");
    t.git
        .commit_files(
            &bare,
            "main",
            "main",
            "temporary base movement",
            &[FileChange::Upsert {
                path: "temporary.txt".into(),
                content: b"temporary\n".to_vec(),
            }],
            "T",
            "t@t",
            None,
            "admin",
        )
        .await
        .unwrap();
    let observed_tip = t.git.rev_parse(&bare, "refs/heads/main").await.unwrap();
    assert_ne!(observed_tip, group.base_sha);
    t.git
        .update_ref(&bare, "refs/heads/main", &group.base_sha)
        .await
        .unwrap();

    let scope = repo_coords(&t.db, &repo.id).await.unwrap();
    resolve_group_after_base_push(&t.deps(), &scope, &group)
        .await
        .unwrap();

    assert_eq!(
        t.git.rev_parse(&bare, "refs/heads/main").await.unwrap(),
        group.base_sha
    );
}

#[tokio::test]
async fn merge_queue_reforms_legacy_groups_without_dequeuing_entries() {
    let t = test_app().await;
    let (cookie, uid) = seed(&t, "qlegacy@ex.com", "qlegacy", "legacy").await;
    let number = open_pr(&t, &cookie, "qlegacy", "legacy").await;
    require_queue(&t, &cookie, "qlegacy", "legacy").await;
    let enqueued = rpc_json(
        &t.app,
        &cookie,
        &format!(
            r#"{{"procedure":"merge_queue.enqueue","input":{{"owner":"qlegacy","name":"legacy","number":{number}}}}}"#
        ),
    )
    .await;
    assert_eq!(enqueued["ok"], true, "{enqueued}");
    let group_id = enqueued["data"]["group"]["id"].as_str().unwrap();
    let group_head = enqueued["data"]["group"]["head_sha"].as_str().unwrap();
    let repo =
        t.db.find_repository_by_owner_name(&uid, "legacy")
            .await
            .unwrap()
            .unwrap();
    let pull =
        t.db.find_pull_by_repo_number(&repo.id, number)
            .await
            .unwrap()
            .unwrap();
    let entry =
        t.db.find_queued_entry_for_pull(&pull.id)
            .await
            .unwrap()
            .unwrap();
    let group = t.db.find_merge_group(group_id).await.unwrap().unwrap();
    assert!(t
        .db
        .set_entry_group_and_chain(&entry.id, Some(&group.id), None, &entry.chain_sha, "",)
        .await
        .unwrap());
    assert!(t
        .db
        .set_entry_group_and_chain(&entry.id, None, Some(&group.id), &entry.chain_sha, "")
        .await
        .unwrap());
    suite(&t.db, &repo.id, group_head, "completed", Some("success")).await;

    after_suite_completed(&t.deps(), &repo.id, group_head, "success").await;

    let updated_entry =
        t.db.find_queued_entry_for_pull(&pull.id)
            .await
            .unwrap()
            .unwrap();
    assert_eq!(updated_entry.state, "queued");
    assert_eq!(updated_entry.tested_head_sha, pull.head_sha);
    assert_ne!(updated_entry.group_id.as_deref(), Some(group_id));
    assert_eq!(
        t.db.find_merge_group(group_id)
            .await
            .unwrap()
            .unwrap()
            .state,
        "destroyed"
    );
}

/// Protection → enqueue → group forms → success lands the train.
#[tokio::test]
async fn merge_queue_required_enqueues_and_lands() {
    let t = test_app().await;
    let (cookie, uid) = seed(&t, "q1@ex.com", "q1", "train").await;
    let n = open_pr(&t, &cookie, "q1", "train").await;
    require_queue(&t, &cookie, "q1", "train").await;

    // Direct merge is rejected — GitHub hides the merge button for the same reason.
    let merge = rpc_json(
        &t.app,
        &cookie,
        &format!(
            r#"{{"procedure":"pull.merge","input":{{"owner":"q1","name":"train","number":{n},"method":"merge"}}}}"#
        ),
    )
    .await;
    assert_eq!(merge["ok"], false, "{merge}");
    assert_eq!(
        merge["error"]["code"], "pull.merge_queue_required",
        "{merge}"
    );

    let enq = rpc_json(
        &t.app,
        &cookie,
        &format!(
            r#"{{"procedure":"merge_queue.enqueue","input":{{"owner":"q1","name":"train","number":{n}}}}}"#
        ),
    )
    .await;
    assert_eq!(enq["ok"], true, "{enq}");
    assert_eq!(enq["data"]["entry"]["state"], "queued");
    assert_eq!(enq["data"]["entry"]["position"], 1);
    assert_eq!(enq["data"]["group"]["state"], "checking");

    // Duplicate enqueue — one live slot per pull.
    let dup = rpc_json(
        &t.app,
        &cookie,
        &format!(
            r#"{{"procedure":"merge_queue.enqueue","input":{{"owner":"q1","name":"train","number":{n}}}}}"#
        ),
    )
    .await;
    assert_eq!(dup["ok"], false, "{dup}");

    // get → entry + group + required, and the queue ref is materialized.
    let get = rpc_json(
        &t.app,
        &cookie,
        &format!(
            r#"{{"procedure":"merge_queue.get","input":{{"owner":"q1","name":"train","number":{n}}}}}"#
        ),
    )
    .await;
    assert_eq!(get["ok"], true, "{get}");
    assert_eq!(get["data"]["required"], true);
    let head_sha = get["data"]["group"]["head_sha"].as_str().unwrap();
    let head_ref = get["data"]["group"]["head_ref"].as_str().unwrap();
    assert!(
        head_ref.starts_with("refs/heads/gh-readonly-queue/main/"),
        "{head_ref}"
    );
    let resolved = t
        .git
        .rev_parse(&t.bare("q1", "train"), head_ref)
        .await
        .expect("queue ref resolves");
    assert_eq!(resolved, head_sha);

    // All-successful suites land the train: base fast-forwards, PR merges.
    let repo =
        t.db.find_repository_by_owner_name(&uid, "train")
            .await
            .unwrap()
            .unwrap();
    suite(&t.db, &repo.id, head_sha, "completed", Some("success")).await;
    let pull =
        t.db.find_pull_by_repo_number(&repo.id, n)
            .await
            .unwrap()
            .unwrap();
    let competing_claim = "competing-merge";
    assert!(t
        .db
        .claim_pull_merge(
            &pull.id,
            &pull.head_sha,
            &pull.base_ref,
            None,
            None,
            competing_claim,
        )
        .await
        .unwrap());
    after_suite_completed(&t.deps(), &repo.id, head_sha, "success").await;

    let base_sha = t
        .git
        .rev_parse(&t.bare("q1", "train"), "refs/heads/main")
        .await
        .unwrap();
    assert_ne!(base_sha, head_sha);
    assert_eq!(
        t.db.find_pull_by_repo_number(&repo.id, n)
            .await
            .unwrap()
            .unwrap()
            .state,
        "open"
    );
    assert!(t
        .db
        .release_pull_merge_claim(&pull.id, competing_claim)
        .await
        .unwrap());
    after_suite_completed(&t.deps(), &repo.id, head_sha, "success").await;

    let base_sha = t
        .git
        .rev_parse(&t.bare("q1", "train"), "refs/heads/main")
        .await
        .unwrap();
    assert_eq!(base_sha, head_sha, "base must fast-forward to group head");

    let pull =
        t.db.find_pull_by_repo_number(&repo.id, n)
            .await
            .unwrap()
            .unwrap();
    assert_eq!(pull.state, "merged");
    assert!(
        pull.merge_commit_sha
            .as_deref()
            .is_some_and(|s| !s.is_empty()),
        "chain link recorded as merge_commit_sha"
    );

    let entry =
        t.db.find_latest_merge_queue_entry_for_pull_number(&repo.id, n)
            .await
            .unwrap()
            .unwrap();
    assert_eq!(entry.state, "merged");
}

/// A manual merge rejected by `required_merge_queue` releases its claim and
/// re-resolves the checking group without waiting for another event.
#[tokio::test]
async fn merge_queue_manual_merge_rejection_retries_group_resolution() {
    let t = test_app().await;
    let (cookie, uid) = seed(&t, "qretry@ex.com", "qretry", "train").await;
    let n = open_pr(&t, &cookie, "qretry", "train").await;
    require_queue(&t, &cookie, "qretry", "train").await;

    let enq = rpc_json(
        &t.app,
        &cookie,
        &format!(
            r#"{{"procedure":"merge_queue.enqueue","input":{{"owner":"qretry","name":"train","number":{n}}}}}"#
        ),
    )
    .await;
    assert_eq!(enq["ok"], true, "{enq}");
    let head_sha = enq["data"]["group"]["head_sha"].as_str().unwrap();

    // The suite completed while a manual merge held the claim — its callback
    // lost the conflict, so no `after_suite_completed` ran for it.
    let repo =
        t.db.find_repository_by_owner_name(&uid, "train")
            .await
            .unwrap()
            .unwrap();
    suite(&t.db, &repo.id, head_sha, "completed", Some("success")).await;

    let merge = rpc_json(
        &t.app,
        &cookie,
        &format!(
            r#"{{"procedure":"pull.merge","input":{{"owner":"qretry","name":"train","number":{n},"method":"merge"}}}}"#
        ),
    )
    .await;
    assert_eq!(merge["ok"], false, "{merge}");
    assert_eq!(
        merge["error"]["code"], "pull.merge_queue_required",
        "{merge}"
    );

    // The released claim re-resolved the group: base fast-forwards, PR merges.
    let base_sha = t
        .git
        .rev_parse(&t.bare("qretry", "train"), "refs/heads/main")
        .await
        .unwrap();
    assert_eq!(base_sha, head_sha, "base must fast-forward to group head");
    let pull =
        t.db.find_pull_by_repo_number(&repo.id, n)
            .await
            .unwrap()
            .unwrap();
    assert_eq!(pull.state, "merged");
}

/// The claim-release retry must not destroy a checking group that has not
/// received any check suite yet.
#[tokio::test]
async fn merge_queue_manual_merge_rejection_keeps_suite_less_group() {
    let t = test_app().await;
    let (cookie, uid) = seed(&t, "qempty@ex.com", "qempty", "train").await;
    let n = open_pr(&t, &cookie, "qempty", "train").await;
    require_queue(&t, &cookie, "qempty", "train").await;

    let enq = rpc_json(
        &t.app,
        &cookie,
        &format!(
            r#"{{"procedure":"merge_queue.enqueue","input":{{"owner":"qempty","name":"train","number":{n}}}}}"#
        ),
    )
    .await;
    assert_eq!(enq["ok"], true, "{enq}");
    let group_id = enq["data"]["group"]["id"].as_str().unwrap();

    // No check suites exist for the group head when the merge is rejected.
    let merge = rpc_json(
        &t.app,
        &cookie,
        &format!(
            r#"{{"procedure":"pull.merge","input":{{"owner":"qempty","name":"train","number":{n},"method":"merge"}}}}"#
        ),
    )
    .await;
    assert_eq!(merge["ok"], false, "{merge}");
    assert_eq!(
        merge["error"]["code"], "pull.merge_queue_required",
        "{merge}"
    );

    let repo =
        t.db.find_repository_by_owner_name(&uid, "train")
            .await
            .unwrap()
            .unwrap();
    let group = t.db.find_merge_group(group_id).await.unwrap().unwrap();
    assert_eq!(group.state, "checking", "suite-less group must survive");
    let pull =
        t.db.find_pull_by_repo_number(&repo.id, n)
            .await
            .unwrap()
            .unwrap();
    assert_eq!(pull.state, "open");
}

/// A non-success suite conclusion destroys the group and dequeues its
/// members `failed_checks`.
#[tokio::test]
async fn merge_queue_failing_checks_destroy_group() {
    let t = test_app().await;
    let (cookie, uid) = seed(&t, "q2@ex.com", "q2", "failq").await;
    let n = open_pr(&t, &cookie, "q2", "failq").await;
    require_queue(&t, &cookie, "q2", "failq").await;
    let enq = rpc_json(
        &t.app,
        &cookie,
        &format!(
            r#"{{"procedure":"merge_queue.enqueue","input":{{"owner":"q2","name":"failq","number":{n}}}}}"#
        ),
    )
    .await;
    assert_eq!(enq["ok"], true, "{enq}");
    let head_sha = enq["data"]["group"]["head_sha"]
        .as_str()
        .unwrap()
        .to_string();
    let repo =
        t.db.find_repository_by_owner_name(&uid, "failq")
            .await
            .unwrap()
            .unwrap();

    suite(&t.db, &repo.id, &head_sha, "completed", Some("failure")).await;
    after_suite_completed(&t.deps(), &repo.id, &head_sha, "failure").await;

    let entry =
        t.db.find_latest_merge_queue_entry_for_pull_number(&repo.id, n)
            .await
            .unwrap()
            .unwrap();
    assert_eq!(entry.state, "dequeued");
    assert_eq!(entry.dequeue_reason, "failed_checks");
    let group =
        t.db.find_merge_group(enq["data"]["group"]["id"].as_str().unwrap())
            .await
            .unwrap()
            .unwrap();
    assert_eq!(group.state, "destroyed");
    // Base untouched by the failed train.
    let pull =
        t.db.find_pull_by_repo_number(&repo.id, n)
            .await
            .unwrap()
            .unwrap();
    assert_eq!(pull.state, "open");
}

/// The group waits for *every* suite on its head — an early success must
/// not land while siblings are still pending.
#[tokio::test]
async fn merge_queue_waits_for_all_suites() {
    let t = test_app().await;
    let (cookie, uid) = seed(&t, "q3@ex.com", "q3", "multi").await;
    let n = open_pr(&t, &cookie, "q3", "multi").await;
    require_queue(&t, &cookie, "q3", "multi").await;
    let enq = rpc_json(
        &t.app,
        &cookie,
        &format!(
            r#"{{"procedure":"merge_queue.enqueue","input":{{"owner":"q3","name":"multi","number":{n}}}}}"#
        ),
    )
    .await;
    assert_eq!(enq["ok"], true, "{enq}");
    let head_sha = enq["data"]["group"]["head_sha"]
        .as_str()
        .unwrap()
        .to_string();
    let repo =
        t.db.find_repository_by_owner_name(&uid, "multi")
            .await
            .unwrap()
            .unwrap();

    // Suite A completes success; suite B still in_progress → group waits.
    suite(&t.db, &repo.id, &head_sha, "completed", Some("success")).await;
    suite(&t.db, &repo.id, &head_sha, "in_progress", None).await;
    after_suite_completed(&t.deps(), &repo.id, &head_sha, "success").await;
    let group =
        t.db.find_merge_group(enq["data"]["group"]["id"].as_str().unwrap())
            .await
            .unwrap()
            .unwrap();
    assert_eq!(
        group.state, "checking",
        "pending sibling must hold the group"
    );

    // B completes success → lands.
    let suites =
        t.db.list_check_suites(&repo.id, Some(&head_sha), 50)
            .await
            .unwrap();
    for s in suites.iter().filter(|s| s.status != "completed") {
        t.db.update_check_suite_state(&s.id, "completed", Some("success"))
            .await
            .unwrap();
    }
    after_suite_completed(&t.deps(), &repo.id, &head_sha, "success").await;
    let group =
        t.db.find_merge_group(enq["data"]["group"]["id"].as_str().unwrap())
            .await
            .unwrap()
            .unwrap();
    assert_eq!(group.state, "merged");
}

#[tokio::test]
async fn concurrent_queue_suite_callbacks_finalize_group_once() {
    let t = test_app().await;
    let (cookie, uid) = seed(&t, "q-concurrent@ex.com", "q-concurrent", "concurrent").await;
    let number = open_pr(&t, &cookie, "q-concurrent", "concurrent").await;
    require_queue(&t, &cookie, "q-concurrent", "concurrent").await;
    let enqueued = rpc_json(
        &t.app,
        &cookie,
        &format!(
            r#"{{"procedure":"merge_queue.enqueue","input":{{"owner":"q-concurrent","name":"concurrent","number":{number}}}}}"#
        ),
    )
    .await;
    assert_eq!(enqueued["ok"], true, "{enqueued}");
    let group_id = enqueued["data"]["group"]["id"].as_str().unwrap();
    let group_head = enqueued["data"]["group"]["head_sha"].as_str().unwrap();
    let repo =
        t.db.find_repository_by_owner_name(&uid, "concurrent")
            .await
            .unwrap()
            .unwrap();
    let group = t.db.find_merge_group(group_id).await.unwrap().unwrap();
    suite(&t.db, &repo.id, group_head, "completed", Some("success")).await;

    let deps_a = t.deps();
    let deps_b = t.deps();
    tokio::join!(
        after_suite_completed(&deps_a, &repo.id, group_head, "success"),
        after_suite_completed(&deps_b, &repo.id, group_head, "success"),
    );

    let landed = t.db.find_merge_group(group_id).await.unwrap().unwrap();
    assert_eq!(landed.state, "merged");
    let entries =
        t.db.list_merge_queue_entries_for_group(&group.id)
            .await
            .unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].state, "merged");
    assert_eq!(
        t.git
            .rev_parse(&t.bare("q-concurrent", "concurrent"), "refs/heads/main")
            .await
            .unwrap(),
        group.head_sha
    );
}

#[tokio::test]
async fn merge_queue_lands_only_the_head_captured_by_the_group() {
    let t = test_app().await;
    let (cookie, uid) = seed(&t, "q3c@ex.com", "q3c", "captured").await;
    let number = open_pr(&t, &cookie, "q3c", "captured").await;
    require_queue(&t, &cookie, "q3c", "captured").await;
    let enqueued = rpc_json(
        &t.app,
        &cookie,
        &format!(
            r#"{{"procedure":"merge_queue.enqueue","input":{{"owner":"q3c","name":"captured","number":{number}}}}}"#
        ),
    )
    .await;
    assert_eq!(enqueued["ok"], true, "{enqueued}");
    let group_id = enqueued["data"]["group"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let group_head = enqueued["data"]["group"]["head_sha"]
        .as_str()
        .unwrap()
        .to_string();
    let repo =
        t.db.find_repository_by_owner_name(&uid, "captured")
            .await
            .unwrap()
            .unwrap();
    let pull =
        t.db.find_pull_by_repo_number(&repo.id, number)
            .await
            .unwrap()
            .unwrap();
    let entry =
        t.db.find_queued_entry_for_pull(&pull.id)
            .await
            .unwrap()
            .unwrap();
    assert_eq!(entry.tested_head_sha, pull.head_sha);

    t.git
        .commit_files(
            &t.bare("q3c", "captured"),
            "feature",
            "feature",
            "head advances while checking",
            &[FileChange::Upsert {
                path: "later.txt".into(),
                content: b"later\n".to_vec(),
            }],
            "T",
            "t@t",
            None,
            "admin",
        )
        .await
        .expect("advance feature head");
    let new_head = t
        .git
        .rev_parse(&t.bare("q3c", "captured"), "refs/heads/feature")
        .await
        .unwrap();
    t.db.update_pull_head_sha(&pull.id, &new_head)
        .await
        .unwrap();

    suite(&t.db, &repo.id, &group_head, "completed", Some("success")).await;
    after_suite_completed(&t.deps(), &repo.id, &group_head, "success").await;

    let group = t.db.find_merge_group(&group_id).await.unwrap().unwrap();
    assert_eq!(group.state, "destroyed");
    let entry =
        t.db.find_latest_merge_queue_entry_for_pull_number(&repo.id, number)
            .await
            .unwrap()
            .unwrap();
    assert_eq!(entry.state, "dequeued");
    assert_eq!(entry.dequeue_reason, "head_changed");
    let pull =
        t.db.find_pull_by_repo_number(&repo.id, number)
            .await
            .unwrap()
            .unwrap();
    assert_eq!(pull.state, "open");
    assert!(pull.merge_commit_sha.is_none());
}

#[tokio::test]
async fn merge_queue_finalizes_when_published_head_has_a_later_base_tip() {
    let t = test_app().await;
    let (cookie, uid) = seed(&t, "q3d@ex.com", "q3d", "published").await;
    let bare = t.bare("q3d", "published");
    let release_base = t.git.rev_parse(&bare, "refs/heads/main").await.unwrap();
    t.git
        .update_ref(&bare, "refs/heads/release", &release_base)
        .await
        .expect("create release branch");
    t.git
        .commit_files(
            &t.bare("q3d", "published"),
            "main",
            "main",
            "add push workflow",
            &[FileChange::Upsert {
                path: ".github/workflows/ci.yml".into(),
                content: b"name: CI\non:\n  push:\n    branches: [main]\njobs:\n  build:\n    runs-on: ubuntu-latest\n    steps:\n      - run: echo ok\n".to_vec(),
            }],
            "T",
            "t@t",
            None,
            "admin",
        )
        .await
        .expect("add push workflow");
    let sync_pull = rpc_json(
        &t.app,
        &cookie,
        r#"{"procedure":"pull.create","input":{"owner":"q3d","name":"published","title":"Track main in release","base_ref":"release","head_ref":"main"}}"#,
    )
    .await;
    assert_eq!(sync_pull["ok"], true, "{sync_pull}");
    let sync_pull_number = sync_pull["data"]["number"].as_i64().unwrap();
    let number = open_pr(&t, &cookie, "q3d", "published").await;
    require_queue(&t, &cookie, "q3d", "published").await;
    let enqueued = rpc_json(
        &t.app,
        &cookie,
        &format!(
            r#"{{"procedure":"merge_queue.enqueue","input":{{"owner":"q3d","name":"published","number":{number}}}}}"#
        ),
    )
    .await;
    assert_eq!(enqueued["ok"], true, "{enqueued}");
    let group_id = enqueued["data"]["group"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let group_head = enqueued["data"]["group"]["head_sha"]
        .as_str()
        .unwrap()
        .to_string();
    let repo =
        t.db.find_repository_by_owner_name(&uid, "published")
            .await
            .unwrap()
            .unwrap();
    let pull =
        t.db.find_pull_by_repo_number(&repo.id, number)
            .await
            .unwrap()
            .unwrap();
    let entry =
        t.db.find_queued_entry_for_pull(&pull.id)
            .await
            .unwrap()
            .unwrap();
    let landing_claim_id = group_id.clone();
    let claim = oxidean_db::QueueMergeClaim {
        entry_id: entry.id.clone(),
        pull_id: pull.id.clone(),
        expected_head_sha: entry.tested_head_sha.clone(),
        base_ref: entry.base_ref.clone(),
        claim_id: landing_claim_id.clone(),
        publication_confirmed: false,
    };
    assert!(t
        .db
        .claim_merge_queue_group(&group_id, &[claim])
        .await
        .unwrap());

    t.git
        .update_ref(&bare, "refs/heads/main", &group_head)
        .await
        .expect("publish the checked group head");
    t.git
        .commit_files(
            &bare,
            "main",
            "main",
            "advance base after group publication",
            &[FileChange::Upsert {
                path: "later-base.txt".into(),
                content: b"later base\n".to_vec(),
            }],
            "T",
            "t@t",
            None,
            "admin",
        )
        .await
        .expect("advance base after publication");
    let later_base = t.git.rev_parse(&bare, "refs/heads/main").await.unwrap();
    let mut deps = t.deps();
    deps.actions_enabled = true;
    after_base_pushed(&deps, &repo.id, "main").await;
    let runs =
        t.db.list_action_runs_for_repo(
            &repo.id,
            &oxidean_db::actions::ActionRunFilter {
                event: Some("push".into()),
                workflow_path: Some(".github/workflows/ci.yml".into()),
                ..Default::default()
            },
            50,
            0,
        )
        .await
        .unwrap();
    assert!(runs.iter().any(|run| run.head_sha == group_head));
    assert!(!runs.iter().any(|run| run.head_sha == later_base));
    let synchronized_pull =
        t.db.find_pull_by_repo_number(&repo.id, sync_pull_number)
            .await
            .unwrap()
            .unwrap();
    assert_eq!(synchronized_pull.head_sha, later_base);

    let group = t.db.find_merge_group(&group_id).await.unwrap().unwrap();
    assert_eq!(group.state, "merged");
    assert_eq!(
        t.git.rev_parse(&bare, "refs/heads/main").await.unwrap(),
        later_base
    );
    let merged_pull =
        t.db.find_pull_by_repo_number(&repo.id, number)
            .await
            .unwrap()
            .unwrap();
    assert_eq!(merged_pull.state, "merged");
    assert_eq!(merged_pull.head_sha, pull.head_sha);
    assert_eq!(
        merged_pull.merge_commit_sha.as_deref(),
        Some(entry.chain_sha.as_str())
    );
}

#[tokio::test]
async fn merge_queue_releases_claims_and_reforms_after_unpublished_base_movement() {
    let t = test_app().await;
    let (cookie, uid) = seed(&t, "q3e@ex.com", "q3e", "recovery").await;
    let number = open_pr(&t, &cookie, "q3e", "recovery").await;
    require_queue(&t, &cookie, "q3e", "recovery").await;
    let enqueued = rpc_json(
        &t.app,
        &cookie,
        &format!(
            r#"{{"procedure":"merge_queue.enqueue","input":{{"owner":"q3e","name":"recovery","number":{number}}}}}"#
        ),
    )
    .await;
    assert_eq!(enqueued["ok"], true, "{enqueued}");
    let group_id = enqueued["data"]["group"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let repo =
        t.db.find_repository_by_owner_name(&uid, "recovery")
            .await
            .unwrap()
            .unwrap();
    let pull =
        t.db.find_pull_by_repo_number(&repo.id, number)
            .await
            .unwrap()
            .unwrap();
    let entry =
        t.db.find_queued_entry_for_pull(&pull.id)
            .await
            .unwrap()
            .unwrap();
    let landing_claim_id = group_id.clone();
    let claim = oxidean_db::QueueMergeClaim {
        entry_id: entry.id.clone(),
        pull_id: pull.id.clone(),
        expected_head_sha: entry.tested_head_sha.clone(),
        base_ref: entry.base_ref.clone(),
        claim_id: landing_claim_id.clone(),
        publication_confirmed: false,
    };
    assert!(t
        .db
        .claim_merge_queue_group(&group_id, &[claim])
        .await
        .unwrap());
    t.git
        .commit_files(
            &t.bare("q3e", "recovery"),
            "main",
            "main",
            "independent base movement",
            &[FileChange::Upsert {
                path: "independent.txt".into(),
                content: b"independent\n".to_vec(),
            }],
            "T",
            "t@t",
            None,
            "admin",
        )
        .await
        .expect("move base without the queue group");
    let new_base = t
        .git
        .rev_parse(&t.bare("q3e", "recovery"), "refs/heads/main")
        .await
        .unwrap();
    after_base_pushed(&t.deps(), &repo.id, "main").await;

    assert_eq!(
        t.db.find_merge_group(&group_id)
            .await
            .unwrap()
            .unwrap()
            .state,
        "destroyed"
    );
    let next_group =
        t.db.find_checking_merge_group(&repo.id, "main")
            .await
            .unwrap()
            .expect("queue reforms on moved base");
    assert_eq!(next_group.base_sha, new_base);
    assert!(t
        .db
        .claim_pull_merge(
            &pull.id,
            &entry.tested_head_sha,
            &entry.base_ref,
            None,
            None,
            "claim-after-recovery",
        )
        .await
        .unwrap());
    assert!(t
        .db
        .release_pull_merge_claim(&pull.id, "claim-after-recovery")
        .await
        .unwrap());
}

#[tokio::test]
async fn merge_queue_reforms_after_landing_for_waiting_entries() {
    let t = test_app().await;
    let (cookie, uid) = seed(&t, "q3b@ex.com", "q3b", "waiting").await;
    let first = open_pr(&t, &cookie, "q3b", "waiting").await;
    require_queue(&t, &cookie, "q3b", "waiting").await;
    let branch = rpc_json(
        &t.app,
        &cookie,
        r#"{"procedure":"repo.branchCreate","input":{"owner":"q3b","name":"waiting","branch":"feature-two","start":"main"}}"#,
    )
    .await;
    assert_eq!(branch["ok"], true, "{branch}");
    t.git
        .commit_files(
            &t.bare("q3b", "waiting"),
            "feature-two",
            "feature-two",
            "second feature",
            &[FileChange::Upsert {
                path: "second.txt".into(),
                content: b"second\n".to_vec(),
            }],
            "T",
            "t@t",
            None,
            "admin",
        )
        .await
        .expect("seed second feature");
    let second = rpc_json(
        &t.app,
        &cookie,
        r#"{"procedure":"pull.create","input":{"owner":"q3b","name":"waiting","title":"Second","base_ref":"main","head_ref":"feature-two"}}"#,
    )
    .await;
    assert_eq!(second["ok"], true, "{second}");
    let second_number = second["data"]["number"].as_i64().unwrap();

    let first_enqueued = rpc_json(
        &t.app,
        &cookie,
        &format!(
            r#"{{"procedure":"merge_queue.enqueue","input":{{"owner":"q3b","name":"waiting","number":{first}}}}}"#
        ),
    )
    .await;
    assert_eq!(first_enqueued["ok"], true, "{first_enqueued}");
    let first_head = first_enqueued["data"]["group"]["head_sha"]
        .as_str()
        .unwrap()
        .to_string();
    let second_enqueued = rpc_json(
        &t.app,
        &cookie,
        &format!(
            r#"{{"procedure":"merge_queue.enqueue","input":{{"owner":"q3b","name":"waiting","number":{second_number}}}}}"#
        ),
    )
    .await;
    assert_eq!(second_enqueued["ok"], true, "{second_enqueued}");

    let repo =
        t.db.find_repository_by_owner_name(&uid, "waiting")
            .await
            .unwrap()
            .unwrap();
    suite(&t.db, &repo.id, &first_head, "completed", Some("success")).await;
    after_suite_completed(&t.deps(), &repo.id, &first_head, "success").await;

    let waiting_pull =
        t.db.find_pull_by_repo_number(&repo.id, second_number)
            .await
            .unwrap()
            .unwrap();
    let waiting_entry =
        t.db.find_queued_entry_for_pull(&waiting_pull.id)
            .await
            .unwrap()
            .unwrap();
    assert_eq!(waiting_entry.state, "queued");
    assert!(waiting_entry.group_id.is_some());
    let next_group =
        t.db.find_checking_merge_group(&repo.id, "main")
            .await
            .unwrap()
            .expect("waiting entry is re-formed after landing");
    assert_ne!(next_group.head_sha, first_head);
}

/// A push to the base branch invalidates the checking group; entries stay
/// queued and a fresh group forms on the new tip.
#[tokio::test]
async fn merge_queue_base_push_reforms_group() {
    let t = test_app().await;
    let (cookie, uid) = seed(&t, "q4@ex.com", "q4", "shift").await;
    let n = open_pr(&t, &cookie, "q4", "shift").await;
    require_queue(&t, &cookie, "q4", "shift").await;
    let enq = rpc_json(
        &t.app,
        &cookie,
        &format!(
            r#"{{"procedure":"merge_queue.enqueue","input":{{"owner":"q4","name":"shift","number":{n}}}}}"#
        ),
    )
    .await;
    assert_eq!(enq["ok"], true, "{enq}");
    let old_head = enq["data"]["group"]["head_sha"]
        .as_str()
        .unwrap()
        .to_string();
    let repo =
        t.db.find_repository_by_owner_name(&uid, "shift")
            .await
            .unwrap()
            .unwrap();

    // External push moves main.
    t.git
        .commit_files(
            &t.bare("q4", "shift"),
            "main",
            "main",
            "base move",
            &[FileChange::Upsert {
                path: "base.txt".into(),
                content: b"moved\n".to_vec(),
            }],
            "T",
            "t@t",
            None,
            "admin",
        )
        .await
        .expect("base move");
    oxidean_api::merge_queue::after_base_pushed(&t.deps(), &repo.id, "main").await;

    let old_group =
        t.db.find_merge_group(enq["data"]["group"]["id"].as_str().unwrap())
            .await
            .unwrap()
            .unwrap();
    assert_eq!(old_group.state, "destroyed");
    // Entry survives and a new group rides the new tip.
    let entry =
        t.db.find_queued_entry_for_pull(
            &t.db
                .find_pull_by_repo_number(&repo.id, n)
                .await
                .unwrap()
                .unwrap()
                .id,
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(entry.state, "queued");
    let new_group =
        t.db.find_checking_merge_group(&repo.id, "main")
            .await
            .unwrap()
            .expect("reformed group");
    assert_ne!(new_group.head_sha, old_head);
    let new_tip = t
        .git
        .rev_parse(&t.bare("q4", "shift"), "refs/heads/main")
        .await
        .unwrap();
    assert_eq!(new_group.base_sha, new_tip);
}

/// Head moves dequeue the PR `head_changed` and destroy its group; manual
/// dequeue marks `manual`.
#[tokio::test]
async fn merge_queue_head_move_and_manual_dequeue() {
    let t = test_app().await;
    let (cookie, uid) = seed(&t, "q5@ex.com", "q5", "moving").await;
    let n = open_pr(&t, &cookie, "q5", "moving").await;
    require_queue(&t, &cookie, "q5", "moving").await;
    let enq = rpc_json(
        &t.app,
        &cookie,
        &format!(
            r#"{{"procedure":"merge_queue.enqueue","input":{{"owner":"q5","name":"moving","number":{n}}}}}"#
        ),
    )
    .await;
    assert_eq!(enq["ok"], true, "{enq}");
    let repo =
        t.db.find_repository_by_owner_name(&uid, "moving")
            .await
            .unwrap()
            .unwrap();
    let pull =
        t.db.find_pull_by_repo_number(&repo.id, n)
            .await
            .unwrap()
            .unwrap();

    // A new commit lands on the PR head — the queued sha is stale.
    t.git
        .commit_files(
            &t.bare("q5", "moving"),
            "feature",
            "feature",
            "new head",
            &[FileChange::Upsert {
                path: "more.txt".into(),
                content: b"more\n".to_vec(),
            }],
            "T",
            "t@t",
            None,
            "admin",
        )
        .await
        .expect("head move");
    oxidean_api::merge_queue::after_pull_head_moved(&t.deps(), &repo.id, &pull, "q5", &uid).await;

    let entry =
        t.db.find_latest_merge_queue_entry_for_pull_number(&repo.id, n)
            .await
            .unwrap()
            .unwrap();
    assert_eq!(entry.state, "dequeued");
    assert_eq!(entry.dequeue_reason, "head_changed");
    let group =
        t.db.find_merge_group(enq["data"]["group"]["id"].as_str().unwrap())
            .await
            .unwrap()
            .unwrap();
    assert_eq!(group.state, "destroyed");

    // Re-enqueue on the fresh head, then a manual dequeue.
    let re_enq = rpc_json(
        &t.app,
        &cookie,
        &format!(
            r#"{{"procedure":"merge_queue.enqueue","input":{{"owner":"q5","name":"moving","number":{n}}}}}"#
        ),
    )
    .await;
    assert_eq!(re_enq["ok"], true, "{re_enq}");
    let deq = rpc_json(
        &t.app,
        &cookie,
        &format!(
            r#"{{"procedure":"merge_queue.dequeue","input":{{"owner":"q5","name":"moving","number":{n}}}}}"#
        ),
    )
    .await;
    assert_eq!(deq["ok"], true, "{deq}");
    assert_eq!(deq["data"]["entry"]["state"], "dequeued");
    assert_eq!(deq["data"]["entry"]["dequeue_reason"], "manual");
}

#[tokio::test]
async fn merge_queue_draft_member_is_dequeued_and_group_invalidated() {
    let t = test_app().await;
    let (cookie, uid) = seed(&t, "q5b@ex.com", "q5b", "drafting").await;
    let number = open_pr(&t, &cookie, "q5b", "drafting").await;
    require_queue(&t, &cookie, "q5b", "drafting").await;
    let enqueued = rpc_json(
        &t.app,
        &cookie,
        &format!(
            r#"{{"procedure":"merge_queue.enqueue","input":{{"owner":"q5b","name":"drafting","number":{number}}}}}"#
        ),
    )
    .await;
    assert_eq!(enqueued["ok"], true, "{enqueued}");
    let repo =
        t.db.find_repository_by_owner_name(&uid, "drafting")
            .await
            .unwrap()
            .unwrap();
    let group_id = enqueued["data"]["group"]["id"]
        .as_str()
        .unwrap()
        .to_string();

    let updated = rpc_json(
        &t.app,
        &cookie,
        &format!(
            r#"{{"procedure":"pull.update","input":{{"owner":"q5b","name":"drafting","number":{number},"draft":true}}}}"#
        ),
    )
    .await;
    assert_eq!(updated["ok"], true, "{updated}");
    let pull =
        t.db.find_pull_by_repo_number(&repo.id, number)
            .await
            .unwrap()
            .unwrap();
    let entry =
        t.db.find_latest_merge_queue_entry_for_pull_number(&repo.id, number)
            .await
            .unwrap()
            .unwrap();
    assert_eq!(entry.state, "dequeued");
    assert_eq!(entry.dequeue_reason, "draft");
    assert!(pull.draft);
    let group = t.db.find_merge_group(&group_id).await.unwrap().unwrap();
    assert_eq!(group.state, "destroyed");
}

/// GitHub `/repos/{o}/{r}/merge-queue/entries*` REST surface.
#[tokio::test]
async fn rest_merge_queue_entries_surface() {
    let t = test_app().await;
    let (cookie, _uid) = seed(&t, "rq@ex.com", "rq", "restq").await;
    let n = open_pr(&t, &cookie, "rq", "restq").await;
    require_queue(&t, &cookie, "rq", "restq").await;

    fn req(method: &str, uri: &str, cookie: &str, body: Option<String>) -> Request<Body> {
        Request::builder()
            .method(method)
            .uri(uri)
            .header("content-type", "application/json")
            .header("cookie", cookie)
            .body(Body::from(body.unwrap_or_else(|| "{}".into())))
            .unwrap()
    }

    // Enqueue → 201 entry.
    let res = t
        .app
        .clone()
        .oneshot(req(
            "POST",
            "/api/v1/repos/rq/restq/merge-queue/entries",
            &cookie,
            Some(format!(r#"{{"number":{n}}}"#)),
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::CREATED);
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    let entry: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(entry["pull_number"], n, "{entry}");
    assert_eq!(entry["state"], "queued", "{entry}");
    let entry_id = entry["id"].as_str().expect("entry id").to_string();

    // List contains the entry.
    let res = t
        .app
        .clone()
        .oneshot(req(
            "GET",
            "/api/v1/repos/rq/restq/merge-queue/entries",
            &cookie,
            None,
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    let list: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    let entries = list.as_array().expect("entries array");
    assert!(entries.iter().any(|e| e["id"] == entry_id), "{list}");

    // GET by entry id.
    let res = t
        .app
        .clone()
        .oneshot(req(
            "GET",
            &format!("/api/v1/repos/rq/restq/merge-queue/entries/{entry_id}"),
            &cookie,
            None,
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);

    // DELETE → 204, entry leaves the queue (state=dequeued stays listed
    // under `all`; queued list empties).
    let res = t
        .app
        .clone()
        .oneshot(req(
            "DELETE",
            &format!("/api/v1/repos/rq/restq/merge-queue/entries/{entry_id}"),
            &cookie,
            None,
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NO_CONTENT);
    let res = t
        .app
        .clone()
        .oneshot(req(
            "GET",
            "/api/v1/repos/rq/restq/merge-queue/entries",
            &cookie,
            None,
        ))
        .await
        .unwrap();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    let list: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert!(list.as_array().expect("entries").is_empty(), "{list}");

    // Unknown entry id → 404.
    let res = t
        .app
        .clone()
        .oneshot(req(
            "GET",
            "/api/v1/repos/rq/restq/merge-queue/entries/nope",
            &cookie,
            None,
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
}

/// A delayed head callback that resolves the sha another writer already
/// stored did not advance the head — it must not run head-move effects
/// (here: dequeuing the pull's live queue entry).
#[tokio::test]
async fn delayed_head_callback_does_not_dequeue_current_head() {
    let t = test_app().await;
    let (cookie, uid) = seed(&t, "q-stale-cb@ex.com", "q-stale-cb", "stale-cb").await;
    let number = open_pr(&t, &cookie, "q-stale-cb", "stale-cb").await;
    require_queue(&t, &cookie, "q-stale-cb", "stale-cb").await;
    let enqueued = rpc_json(
        &t.app,
        &cookie,
        &format!(
            r#"{{"procedure":"merge_queue.enqueue","input":{{"owner":"q-stale-cb","name":"stale-cb","number":{number}}}}}"#
        ),
    )
    .await;
    assert_eq!(enqueued["ok"], true, "{enqueued}");
    let repo =
        t.db.find_repository_by_owner_name(&uid, "stale-cb")
            .await
            .unwrap()
            .unwrap();
    let pull =
        t.db.find_pull_by_repo_number(&repo.id, number)
            .await
            .unwrap()
            .unwrap();
    // Stale snapshot from an older callback: its recorded head differs
    // from both the event sha and the live tip another writer stored.
    let mut stale = pull.clone();
    stale.head_sha = pull.base_sha.clone();
    oxidean_api::pull::synchronize_pull_after_head_move(
        &t.db,
        &t.repos_dir,
        &t.git,
        &stale,
        "q-stale-cb",
        "stale-cb",
        "q-stale-cb",
        "stale-cb",
        &pull.head_sha,
        "q-stale-cb",
        &uid,
        "development",
        false,
    )
    .await
    .unwrap();
    assert!(
        t.db.find_queued_entry_for_pull(&pull.id)
            .await
            .unwrap()
            .is_some(),
        "unchanged-head callback must not dequeue the queued entry"
    );
}
