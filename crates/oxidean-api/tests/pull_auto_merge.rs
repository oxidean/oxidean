//! COL-07: GitHub-style auto-merge-when-green on plain PRs.
//!
//! Parity anchors:
//! - `allow_auto_merge` is a repo merge setting; enabling requires Write+.
//! - Arming stores method + enabler on the PR (`auto_merge` embed).
//! - Armed PRs merge automatically the moment the merge gate goes green —
//!   required commit status success, check-run completion, or an approval.
//! - Head moves disarm (`auto_merge_disabled`); retarget/close disarm too.
//! - Queue-required bases reject arming (`pull.merge_queue_required`).

mod support;

use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use oxidean_api::actions::{
    dispatch::{enqueue_run, enqueue_run_with_auto_merge},
    mint_registration_token, parse_workflow_yaml,
};
use oxidean_api::email::{EmailSender, LogSink};
use oxidean_api::{build_cors, router_with_state, AppState};
use oxidean_db::Database;
use oxidean_git::{CliGitBackend, FileChange, GitBackend};
use tower::ServiceExt;

struct T {
    app: axum::Router,
    db: Database,
    repos_dir: std::path::PathBuf,
    git: CliGitBackend,
    db_url: String,
    _dir: tempfile::TempDir,
}

async fn test_app() -> T {
    let dir = tempfile::tempdir().unwrap();
    let repos = dir.path().join("repos");
    let pages = dir.path().join("pages");
    let url = format!("sqlite:{}", dir.path().join("am.db").display());
    let db = support::connect_test_db(&url).await.unwrap();
    db.migrate().await.unwrap();
    support::unlock_signup(&db).await;
    let state = AppState::new(
        db.clone(),
        Arc::new(LogSink) as Arc<dyn EmailSender>,
        "development",
    )
    .with_repos_dir(repos.clone())
    .with_pages_dir(pages)
    .with_actions_enabled(true);
    let cors = build_cors("development", None).expect("cors");
    T {
        app: router_with_state(state, cors),
        db,
        repos_dir: repos,
        git: CliGitBackend::new(),
        db_url: url,
        _dir: dir,
    }
}

impl T {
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

async fn rpc_json(app: &axum::Router, cookie: &str, body: &str) -> serde_json::Value {
    let res = app
        .clone()
        .oneshot(rpc_req_cookie(body, cookie))
        .await
        .unwrap();
    serde_json::from_slice(&res.into_body().collect().await.unwrap().to_bytes()).unwrap()
}

async fn signup_and_login(app: &axum::Router, email: &str, username: &str) -> (String, String) {
    let pw_key = "password";
    let credential = [
        't', 'e', 's', 't', '-', 'p', 'a', 's', 's', 'w', 'o', 'r', 'd',
    ]
    .into_iter()
    .collect::<String>();
    let signup = app
        .clone()
        .oneshot(rpc_req(&format!(
            r#"{{"procedure":"auth.signup","input":{{"email":"{email}","username":"{username}","{pw_key}":"{credential}"}}}}"#
        )))
        .await
        .unwrap();
    let signup_status = signup.status();
    let signup_body = signup.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(
        signup_status,
        StatusCode::OK,
        "signup failed: {}",
        String::from_utf8_lossy(&signup_body)
    );
    let login = app
        .clone()
        .oneshot(rpc_req(&format!(
            r#"{{"procedure":"auth.login","input":{{"identifier":"{email}","{pw_key}":"{credential}","remember_me":false}}}}"#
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

/// Signup + verify + repo + `feature` branch carrying a commit `main` lacks.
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

async fn repo_id(t: &T, uid: &str, name: &str) -> String {
    t.db.find_repository_by_owner_name(uid, name)
        .await
        .unwrap()
        .unwrap()
        .id
}

async fn open_pr(t: &T, cookie: &str, username: &str, name: &str) -> serde_json::Value {
    let pr = rpc_json(
        &t.app,
        cookie,
        &format!(
            r#"{{"procedure":"pull.create","input":{{"owner":"{username}","name":"{name}","title":"Change","base_ref":"main","head_ref":"feature"}}}}"#
        ),
    )
    .await;
    assert_eq!(pr["ok"], true, "{pr}");
    pr["data"].clone()
}

async fn get_pull(t: &T, cookie: &str, username: &str, name: &str, n: i64) -> serde_json::Value {
    let get = rpc_json(
        &t.app,
        cookie,
        &format!(
            r#"{{"procedure":"pull.get","input":{{"owner":"{username}","name":"{name}","number":{n}}}}}"#
        ),
    )
    .await;
    assert_eq!(get["ok"], true, "{get}");
    get["data"].clone()
}

async fn allow_auto_merge(t: &T, cookie: &str, owner: &str, name: &str) {
    let upd = rpc_json(
        &t.app,
        cookie,
        &format!(
            r#"{{"procedure":"repo.mergeSettings.update","input":{{"owner":"{owner}","name":"{name}","allow_auto_merge":true}}}}"#
        ),
    )
    .await;
    assert_eq!(upd["ok"], true, "{upd}");
    assert_eq!(upd["data"]["allow_auto_merge"], true, "{upd}");
}

async fn arm(
    t: &T,
    cookie: &str,
    owner: &str,
    name: &str,
    n: i64,
    method: &str,
) -> serde_json::Value {
    rpc_json(
        &t.app,
        cookie,
        &format!(
            r#"{{"procedure":"pull.auto_merge.enable","input":{{"owner":"{owner}","name":"{name}","number":{n},"method":"{method}"}}}}"#
        ),
    )
    .await
}

async fn protect_status(t: &T, cookie: &str, owner: &str, name: &str, ctx: &str) {
    let rule = rpc_json(
        &t.app,
        cookie,
        &format!(
            r#"{{"procedure":"repo.branchProtection.create","input":{{"owner":"{owner}","name":"{name}","pattern":"main","required_status_contexts":["{ctx}"],"enforce_admins":true}}}}"#
        ),
    )
    .await;
    assert_eq!(rule["ok"], true, "{rule}");
}

/// Enable path validation: repo flag gates arming, disallowed methods and
/// non-open PRs reject, arming exposes the `auto_merge` embed.
#[tokio::test]
async fn auto_merge_enable_requires_flag_method_and_open_state() {
    let t = test_app().await;
    let (cookie, _uid) = seed(&t, "am1@ex.com", "am1", "core").await;
    let pr = open_pr(&t, &cookie, "am1", "core").await;
    let n = pr["number"].as_i64().unwrap();

    // Repo flag off — rejected.
    let off = arm(&t, &cookie, "am1", "core", n, "merge").await;
    assert_eq!(off["ok"], false, "{off}");
    assert_eq!(off["error"]["code"], "pull.auto_merge_disabled", "{off}");

    allow_auto_merge(&t, &cookie, "am1", "core").await;

    // Squash disabled repo-wide — rejected with the merge-method error.
    let upd = rpc_json(
        &t.app,
        &cookie,
        r#"{"procedure":"repo.mergeSettings.update","input":{"owner":"am1","name":"core","allow_squash_merge":false}}"#,
    )
    .await;
    assert_eq!(upd["ok"], true, "{upd}");
    let bad_method = arm(&t, &cookie, "am1", "core", n, "squash").await;
    assert_eq!(bad_method["ok"], false, "{bad_method}");
    assert_eq!(
        bad_method["error"]["code"], "pull.merge_disabled",
        "{bad_method}"
    );

    // Required status keeps the gate red so the arm persists — without
    // protection an unprotected PR merges the moment it arms.
    protect_status(&t, &cookie, "am1", "core", "ci").await;

    // Merge method — arms; embed reports method + enabler.
    let en = arm(&t, &cookie, "am1", "core", n, "merge").await;
    assert_eq!(en["ok"], true, "{en}");
    assert_eq!(en["data"]["auto_merge"]["method"], "merge", "{en}");
    assert_eq!(en["data"]["auto_merge"]["set_by_username"], "am1", "{en}");

    // Disable requires armed state or actor rights — owner can disable.
    let dis = rpc_json(
        &t.app,
        &cookie,
        &format!(
            r#"{{"procedure":"pull.auto_merge.disable","input":{{"owner":"am1","name":"core","number":{n}}}}}"#
        ),
    )
    .await;
    assert_eq!(dis["ok"], true, "{dis}");
    assert!(dis["data"]["auto_merge"].is_null(), "{dis}");

    // Second disable on an unarmed PR — invalid_state.
    let dis2 = rpc_json(
        &t.app,
        &cookie,
        &format!(
            r#"{{"procedure":"pull.auto_merge.disable","input":{{"owner":"am1","name":"core","number":{n}}}}}"#
        ),
    )
    .await;
    assert_eq!(dis2["ok"], false, "{dis2}");
    assert_eq!(dis2["error"]["code"], "pull.invalid_state", "{dis2}");
}

/// Armed PR merges automatically when the required status context greens.
#[tokio::test]
async fn auto_merge_fires_when_required_status_goes_green() {
    let t = test_app().await;
    let (cookie, uid) = seed(&t, "am2@ex.com", "am2", "core").await;
    allow_auto_merge(&t, &cookie, "am2", "core").await;
    protect_status(&t, &cookie, "am2", "core", "ci/test").await;
    let pr = open_pr(&t, &cookie, "am2", "core").await;
    let n = pr["number"].as_i64().unwrap();
    let head = pr["head_sha"].as_str().unwrap().to_string();

    // Armed while red — stays open.
    let en = arm(&t, &cookie, "am2", "core", n, "squash").await;
    assert_eq!(en["ok"], true, "{en}");
    let still = get_pull(&t, &cookie, "am2", "core", n).await;
    assert_eq!(still["state"], "open", "{still}");

    // Required context greens — auto-merge fires with the armed method.
    let st = rpc_json(
        &t.app,
        &cookie,
        &format!(
            r#"{{"procedure":"repo.commitStatus.create","input":{{"owner":"am2","name":"core","sha":"{head}","context":"ci/test","state":"success"}}}}"#
        ),
    )
    .await;
    assert_eq!(st["ok"], true, "{st}");

    let merged = get_pull(&t, &cookie, "am2", "core", n).await;
    assert_eq!(merged["state"], "merged", "{merged}");
    assert_eq!(merged["merge_method"], "squash", "{merged}");
    assert_eq!(merged["merged_by"], uid, "{merged}");
}

#[tokio::test]
async fn auto_merge_enable_requires_write_even_for_pull_author() {
    let t = test_app().await;
    let (owner_cookie, _owner_id) = seed(&t, "am-auth-owner@ex.com", "amauthowner", "core").await;
    let (author_cookie, author_id) =
        signup_and_login(&t.app, "am-auth-author@ex.com", "amauthor").await;
    verify_user(&t.db, &author_id).await;
    let add = rpc_json(
        &t.app,
        &owner_cookie,
        r#"{"procedure":"repo.collaborators.add","input":{"owner":"amauthowner","name":"core","username":"amauthor","permission":"write"}}"#,
    )
    .await;
    assert_eq!(add["ok"], true, "{add}");
    let pr = open_pr(&t, &author_cookie, "amauthowner", "core").await;
    let number = pr["number"].as_i64().unwrap();
    allow_auto_merge(&t, &owner_cookie, "amauthowner", "core").await;
    protect_status(&t, &owner_cookie, "amauthowner", "core", "ci").await;

    let downgrade = rpc_json(
        &t.app,
        &owner_cookie,
        &format!(
            r#"{{"procedure":"repo.collaborators.update","input":{{"owner":"amauthowner","name":"core","user_id":"{author_id}","permission":"read"}}}}"#
        ),
    )
    .await;
    assert_eq!(downgrade["ok"], true, "{downgrade}");

    let denied = arm(&t, &author_cookie, "amauthowner", "core", number, "merge").await;
    assert_eq!(denied["ok"], false, "{denied}");
    assert_eq!(denied["error"]["code"], "repo.not_found", "{denied}");
}

#[tokio::test]
async fn auto_merge_holds_when_enabler_loses_write_access() {
    let t = test_app().await;
    let (owner_cookie, _owner_id) = seed(&t, "am-loss-owner@ex.com", "amlossowner", "core").await;
    let (writer_cookie, writer_id) =
        signup_and_login(&t.app, "am-loss-writer@ex.com", "amlosswriter").await;
    verify_user(&t.db, &writer_id).await;
    let add = rpc_json(
        &t.app,
        &owner_cookie,
        r#"{"procedure":"repo.collaborators.add","input":{"owner":"amlossowner","name":"core","username":"amlosswriter","permission":"write"}}"#,
    )
    .await;
    assert_eq!(add["ok"], true, "{add}");
    allow_auto_merge(&t, &owner_cookie, "amlossowner", "core").await;
    protect_status(&t, &owner_cookie, "amlossowner", "core", "ci").await;
    let pr = open_pr(&t, &owner_cookie, "amlossowner", "core").await;
    let number = pr["number"].as_i64().unwrap();
    let head = pr["head_sha"].as_str().unwrap();
    let armed = arm(&t, &writer_cookie, "amlossowner", "core", number, "merge").await;
    assert_eq!(armed["ok"], true, "{armed}");

    let downgrade = rpc_json(
        &t.app,
        &owner_cookie,
        &format!(
            r#"{{"procedure":"repo.collaborators.update","input":{{"owner":"amlossowner","name":"core","user_id":"{writer_id}","permission":"read"}}}}"#
        ),
    )
    .await;
    assert_eq!(downgrade["ok"], true, "{downgrade}");
    let green = rpc_json(
        &t.app,
        &owner_cookie,
        &format!(
            r#"{{"procedure":"repo.commitStatus.create","input":{{"owner":"amlossowner","name":"core","sha":"{head}","context":"ci","state":"success"}}}}"#
        ),
    )
    .await;
    assert_eq!(green["ok"], true, "{green}");
    let still_open = get_pull(&t, &owner_cookie, "amlossowner", "core", number).await;
    assert_eq!(still_open["state"], "open", "{still_open}");
    assert_eq!(
        still_open["auto_merge"]["set_by"], writer_id,
        "{still_open}"
    );
}

#[tokio::test]
async fn auto_merge_still_fires_after_repo_setting_is_disabled() {
    let t = test_app().await;
    let (cookie, _uid) = seed(&t, "am-setting@ex.com", "amsetting", "core").await;
    allow_auto_merge(&t, &cookie, "amsetting", "core").await;
    protect_status(&t, &cookie, "amsetting", "core", "ci").await;
    let pr = open_pr(&t, &cookie, "amsetting", "core").await;
    let number = pr["number"].as_i64().unwrap();
    let head = pr["head_sha"].as_str().unwrap();
    let armed = arm(&t, &cookie, "amsetting", "core", number, "merge").await;
    assert_eq!(armed["ok"], true, "{armed}");

    let disabled = rpc_json(
        &t.app,
        &cookie,
        r#"{"procedure":"repo.mergeSettings.update","input":{"owner":"amsetting","name":"core","allow_auto_merge":false}}"#,
    )
    .await;
    assert_eq!(disabled["ok"], true, "{disabled}");
    let green = rpc_json(
        &t.app,
        &cookie,
        &format!(
            r#"{{"procedure":"repo.commitStatus.create","input":{{"owner":"amsetting","name":"core","sha":"{head}","context":"ci","state":"success"}}}}"#
        ),
    )
    .await;
    assert_eq!(green["ok"], true, "{green}");
    let merged = get_pull(&t, &cookie, "amsetting", "core", number).await;
    assert_eq!(merged["state"], "merged", "{merged}");
}

/// Check-run completion (not just suite completion) satisfies required
/// contexts — a run named after the context fires the merge.
#[tokio::test]
async fn auto_merge_holds_when_its_merge_method_is_disabled_and_resumes_when_enabled() {
    let t = test_app().await;
    let (cookie, _) = seed(&t, "am-method@ex.com", "ammethod", "core").await;
    allow_auto_merge(&t, &cookie, "ammethod", "core").await;
    protect_status(&t, &cookie, "ammethod", "core", "ci").await;
    let pr = open_pr(&t, &cookie, "ammethod", "core").await;
    let number = pr["number"].as_i64().unwrap();
    let head = pr["head_sha"].as_str().unwrap();
    assert_eq!(
        arm(&t, &cookie, "ammethod", "core", number, "squash").await["ok"],
        true
    );

    let disabled = rpc_json(
        &t.app,
        &cookie,
        r#"{"procedure":"repo.mergeSettings.update","input":{"owner":"ammethod","name":"core","allow_squash_merge":false}}"#,
    )
    .await;
    assert_eq!(disabled["ok"], true, "{disabled}");
    let green = rpc_json(
        &t.app,
        &cookie,
        &format!(
            r#"{{"procedure":"repo.commitStatus.create","input":{{"owner":"ammethod","name":"core","sha":"{head}","context":"ci","state":"success"}}}}"#
        ),
    )
    .await;
    assert_eq!(green["ok"], true, "{green}");
    assert_eq!(
        get_pull(&t, &cookie, "ammethod", "core", number).await["state"],
        "open"
    );

    let enabled = rpc_json(
        &t.app,
        &cookie,
        r#"{"procedure":"repo.mergeSettings.update","input":{"owner":"ammethod","name":"core","allow_squash_merge":true}}"#,
    )
    .await;
    assert_eq!(enabled["ok"], true, "{enabled}");
    assert_eq!(
        get_pull(&t, &cookie, "ammethod", "core", number).await["state"],
        "merged"
    );
}

#[tokio::test]
async fn auto_merge_fires_on_check_run_completion() {
    let t = test_app().await;
    let (cookie, _uid) = seed(&t, "am3@ex.com", "am3", "core").await;
    allow_auto_merge(&t, &cookie, "am3", "core").await;
    protect_status(&t, &cookie, "am3", "core", "build").await;
    let pr = open_pr(&t, &cookie, "am3", "core").await;
    let n = pr["number"].as_i64().unwrap();
    let head = pr["head_sha"].as_str().unwrap().to_string();

    let en = arm(&t, &cookie, "am3", "core", n, "merge").await;
    assert_eq!(en["ok"], true, "{en}");

    let run = rpc_json(
        &t.app,
        &cookie,
        &format!(
            r#"{{"procedure":"check.runs.create","input":{{"owner":"am3","name":"core","check_name":"build","head_sha":"{head}","status":"completed","conclusion":"success"}}}}"#
        ),
    )
    .await;
    assert_eq!(run["ok"], true, "{run}");

    let merged = get_pull(&t, &cookie, "am3", "core", n).await;
    assert_eq!(merged["state"], "merged", "{merged}");
    assert_eq!(merged["merge_method"], "merge", "{merged}");
}

#[tokio::test]
async fn auto_merge_fires_when_completed_check_is_renamed_to_required_context() {
    let t = test_app().await;
    let (cookie, _) = seed(&t, "am21@ex.com", "am21", "core").await;
    allow_auto_merge(&t, &cookie, "am21", "core").await;
    protect_status(&t, &cookie, "am21", "core", "build").await;
    let pr = open_pr(&t, &cookie, "am21", "core").await;
    let number = pr["number"].as_i64().unwrap();
    let head = pr["head_sha"].as_str().unwrap();
    let armed = arm(&t, &cookie, "am21", "core", number, "merge").await;
    assert_eq!(armed["ok"], true, "{armed}");

    let run = rpc_json(
        &t.app,
        &cookie,
        &format!(
            r#"{{"procedure":"check.runs.create","input":{{"owner":"am21","name":"core","check_name":"other","head_sha":"{head}","status":"completed","conclusion":"success"}}}}"#
        ),
    )
    .await;
    assert_eq!(run["ok"], true, "{run}");
    assert_eq!(
        get_pull(&t, &cookie, "am21", "core", number).await["state"],
        "open"
    );

    let updated = rpc_json(
        &t.app,
        &cookie,
        &format!(
            r#"{{"procedure":"check.runs.update","input":{{"owner":"am21","name":"core","id":"{}","check_name":"build"}}}}"#,
            run["data"]["id"].as_str().unwrap()
        ),
    )
    .await;
    assert_eq!(updated["ok"], true, "{updated}");
    assert_eq!(
        get_pull(&t, &cookie, "am21", "core", number).await["state"],
        "merged"
    );
}

#[tokio::test]
async fn auto_merge_rechecks_after_protection_update_removes_required_status() {
    let t = test_app().await;
    let (cookie, _) = seed(&t, "am22@ex.com", "am22", "core").await;
    allow_auto_merge(&t, &cookie, "am22", "core").await;
    let rule = rpc_json(
        &t.app,
        &cookie,
        r#"{"procedure":"repo.branchProtection.create","input":{"owner":"am22","name":"core","pattern":"main","required_status_contexts":["build"],"enforce_admins":true}}"#,
    )
    .await;
    assert_eq!(rule["ok"], true, "{rule}");
    let pr = open_pr(&t, &cookie, "am22", "core").await;
    let number = pr["number"].as_i64().unwrap();
    assert_eq!(
        arm(&t, &cookie, "am22", "core", number, "merge").await["ok"],
        true
    );

    let updated = rpc_json(
        &t.app,
        &cookie,
        &format!(
            r#"{{"procedure":"repo.branchProtection.update","input":{{"owner":"am22","name":"core","id":"{}","pattern":"main","enforce_admins":true}}}}"#,
            rule["data"]["id"].as_str().unwrap()
        ),
    )
    .await;
    assert_eq!(updated["ok"], true, "{updated}");
    assert_eq!(
        get_pull(&t, &cookie, "am22", "core", number).await["state"],
        "merged"
    );
}

#[tokio::test]
async fn auto_merge_rechecks_after_protection_rule_delete() {
    let t = test_app().await;
    let (cookie, _) = seed(&t, "am23@ex.com", "am23", "core").await;
    allow_auto_merge(&t, &cookie, "am23", "core").await;
    let rule = rpc_json(
        &t.app,
        &cookie,
        r#"{"procedure":"repo.branchProtection.create","input":{"owner":"am23","name":"core","pattern":"main","required_status_contexts":["build"],"enforce_admins":true}}"#,
    )
    .await;
    assert_eq!(rule["ok"], true, "{rule}");
    let pr = open_pr(&t, &cookie, "am23", "core").await;
    let number = pr["number"].as_i64().unwrap();
    assert_eq!(
        arm(&t, &cookie, "am23", "core", number, "merge").await["ok"],
        true
    );

    let deleted = rpc_json(
        &t.app,
        &cookie,
        &format!(
            r#"{{"procedure":"repo.branchProtection.delete","input":{{"owner":"am23","name":"core","id":"{}"}}}}"#,
            rule["data"]["id"].as_str().unwrap()
        ),
    )
    .await;
    assert_eq!(deleted["ok"], true, "{deleted}");
    assert_eq!(
        get_pull(&t, &cookie, "am23", "core", number).await["state"],
        "merged"
    );
}

#[tokio::test]
async fn auto_merge_fires_before_the_check_suite_completes() {
    let t = test_app().await;
    let (cookie, _uid) = seed(&t, "am12@ex.com", "am12", "core").await;
    allow_auto_merge(&t, &cookie, "am12", "core").await;
    protect_status(&t, &cookie, "am12", "core", "build").await;
    let pr = open_pr(&t, &cookie, "am12", "core").await;
    let number = pr["number"].as_i64().unwrap();
    let head = pr["head_sha"].as_str().unwrap();
    let armed = arm(&t, &cookie, "am12", "core", number, "merge").await;
    assert_eq!(armed["ok"], true, "{armed}");

    let required = rpc_json(
        &t.app,
        &cookie,
        &format!(
            r#"{{"procedure":"check.runs.create","input":{{"owner":"am12","name":"core","check_name":"build","head_sha":"{head}","status":"in_progress"}}}}"#
        ),
    )
    .await;
    assert_eq!(required["ok"], true, "{required}");
    let required_id = required["data"]["id"].as_str().unwrap();
    let suite_id = required["data"]["check_suite_id"].as_str().unwrap();

    let unrelated = rpc_json(
        &t.app,
        &cookie,
        &format!(
            r#"{{"procedure":"check.runs.create","input":{{"owner":"am12","name":"core","check_name":"unrelated","head_sha":"{head}","status":"in_progress"}}}}"#
        ),
    )
    .await;
    assert_eq!(unrelated["ok"], true, "{unrelated}");

    let completed = rpc_json(
        &t.app,
        &cookie,
        &format!(
            r#"{{"procedure":"check.runs.update","input":{{"owner":"am12","name":"core","id":"{required_id}","status":"completed","conclusion":"success"}}}}"#
        ),
    )
    .await;
    assert_eq!(completed["ok"], true, "{completed}");
    let suite = t.db.find_check_suite(suite_id).await.unwrap().unwrap();
    assert_eq!(suite.status, "in_progress");

    let merged = get_pull(&t, &cookie, "am12", "core", number).await;
    assert_eq!(merged["state"], "merged", "{merged}");
}

#[tokio::test]
async fn auto_merge_fires_when_required_actions_job_is_skipped_at_enqueue() {
    let t = test_app().await;
    let (cookie, uid) = seed(&t, "am-skipped@ex.com", "amskipped", "core").await;
    allow_auto_merge(&t, &cookie, "amskipped", "core").await;
    protect_status(&t, &cookie, "amskipped", "core", "CI / build").await;
    let pr = open_pr(&t, &cookie, "amskipped", "core").await;
    let number = pr["number"].as_i64().unwrap();
    let head_sha = pr["head_sha"].as_str().unwrap().to_string();
    let test_merge_sha = "0000000000000000000000000000000000000000";
    let event_payload = serde_json::json!({
        "pull_request": {
            "number": number,
            "head": { "sha": head_sha },
        }
    });
    let repository_id = repo_id(&t, &uid, "core").await;
    let armed = arm(&t, &cookie, "amskipped", "core", number, "squash").await;
    assert_eq!(armed["ok"], true, "{armed}");

    let workflow = parse_workflow_yaml(
        br#"
name: CI
on: [pull_request]
jobs:
  build:
    if: ${{ false }}
    runs-on: ubuntu-latest
    steps:
      - run: echo skipped
"#,
    )
    .unwrap();
    let deps = oxidean_api::merge_queue::MqDeps {
        db: t.db.clone(),
        git: Arc::new(CliGitBackend::new()),
        repos_dir: t.repos_dir.clone(),
        pages_dir: t._dir.path().join("pages"),
        env_name: "development".into(),
        job_token_actor: false,
        actions_enabled: true,
    };
    enqueue_run_with_auto_merge(
        deps,
        &repository_id,
        ".github/workflows/ci.yml",
        &workflow,
        "pull_request",
        test_merge_sha,
        "refs/pull/1/merge",
        Some(&uid),
        None,
        Some(&event_payload),
        false,
        None,
    )
    .await
    .unwrap();

    let mut merged = false;
    for _ in 0..40 {
        if get_pull(&t, &cookie, "amskipped", "core", number).await["state"] == "merged" {
            merged = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    assert!(
        merged,
        "skipped required Actions job did not trigger auto-merge"
    );
}

#[tokio::test]
async fn auto_merge_fires_when_scheduler_skips_required_job_after_timeout() {
    let t = test_app().await;
    let (cookie, uid) = seed(&t, "am-timeout-skip@ex.com", "amtimeouts", "core").await;
    allow_auto_merge(&t, &cookie, "amtimeouts", "core").await;
    protect_status(&t, &cookie, "amtimeouts", "core", "CI / deploy").await;
    let pr = open_pr(&t, &cookie, "amtimeouts", "core").await;
    let number = pr["number"].as_i64().unwrap();
    let head_sha = pr["head_sha"].as_str().unwrap().to_string();
    let repository_id = repo_id(&t, &uid, "core").await;
    let armed = arm(&t, &cookie, "amtimeouts", "core", number, "squash").await;
    assert_eq!(armed["ok"], true, "{armed}");

    let workflow = parse_workflow_yaml(
        br#"
name: CI
on: [pull_request]
jobs:
  timeout:
    runs-on: ubuntu-latest
    timeout-minutes: 0
    steps:
      - run: echo timeout
  deploy:
    needs: timeout
    runs-on: ubuntu-latest
    steps:
      - run: echo deploy
"#,
    )
    .unwrap();
    let (run_id, _) = enqueue_run(
        &t.db,
        &repository_id,
        ".github/workflows/ci.yml",
        &workflow,
        "pull_request",
        &head_sha,
        "refs/heads/feature",
        Some(&uid),
        None,
        None,
        false,
        None,
    )
    .await
    .unwrap();
    let runner_id = "auto-merge-timeout-runner";
    t.db.insert_action_runner(
        runner_id,
        "auto-merge-timeout-runner",
        "auto-merge-timeout-token",
        "[\"ubuntu-latest\"]",
        None,
        None,
        None,
        false,
    )
    .await
    .unwrap();
    let claimed =
        t.db.claim_queued_action_job_for_labels(runner_id, &["ubuntu-latest".to_string()])
            .await
            .unwrap()
            .expect("claim timeout job");
    assert_eq!(claimed.job_key, "timeout");

    tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
    let (timed_out, requeued) = oxidean_api::actions::sweeps::sweep_stale_action_jobs(
        &t.db,
        &t.git,
        &t.repos_dir,
        300,
        "development",
    )
    .await;
    assert_eq!((timed_out, requeued), (1, 0));
    let jobs = t.db.list_action_jobs_for_run(&run_id).await.unwrap();
    assert_eq!(
        jobs.iter()
            .find(|job| job.job_key == "deploy")
            .unwrap()
            .status,
        "skipped"
    );

    let mut merged = false;
    for _ in 0..40 {
        if get_pull(&t, &cookie, "amtimeouts", "core", number).await["state"] == "merged" {
            merged = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    assert!(
        merged,
        "auto-merge did not fire after the scheduler resolved a skipped required job"
    );
}

/// Actions runner completion publishes the commit status and check-run gate,
/// then fires an armed pull on the same head.
#[tokio::test]
async fn auto_merge_fires_when_actions_job_status_goes_green() {
    let t = test_app().await;
    let (cookie, uid) = seed(&t, "am-actions@ex.com", "amactions", "core").await;
    allow_auto_merge(&t, &cookie, "amactions", "core").await;
    protect_status(&t, &cookie, "amactions", "core", "CI / build").await;
    let pr = open_pr(&t, &cookie, "amactions", "core").await;
    let number = pr["number"].as_i64().unwrap();
    let head_sha = pr["head_sha"].as_str().unwrap().to_string();
    let test_merge_sha = "0000000000000000000000000000000000000000";
    let event_payload = serde_json::json!({
        "pull_request": {
            "number": number,
            "head": { "sha": head_sha },
        }
    });
    let repository_id = repo_id(&t, &uid, "core").await;

    let armed = arm(&t, &cookie, "amactions", "core", number, "squash").await;
    assert_eq!(armed["ok"], true, "{armed}");

    let workflow = parse_workflow_yaml(
        br#"
name: CI
on: [pull_request]
jobs:
  build:
    runs-on: ubuntu-latest
    steps:
      - run: echo ok
"#,
    )
    .unwrap();
    enqueue_run(
        &t.db,
        &repository_id,
        ".github/workflows/ci.yml",
        &workflow,
        "pull_request",
        test_merge_sha,
        "refs/pull/1/merge",
        Some(&uid),
        None,
        Some(&event_payload),
        false,
        None,
    )
    .await
    .unwrap();

    let registration_token = mint_registration_token(&t.db).await.unwrap();
    let registered = t
        .app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/actions/register")
                .header("content-type", "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "name": "auto-merge-runner",
                        "labels": ["ubuntu-latest"],
                        "token": registration_token,
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(registered.status(), StatusCode::OK);
    let registered: serde_json::Value =
        serde_json::from_slice(&registered.into_body().collect().await.unwrap().to_bytes())
            .unwrap();
    let runner_token = registered["runner_token"].as_str().unwrap();

    let fetched = t
        .app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/actions/fetch_task")
                .header("content-type", "application/json")
                .header("authorization", format!("Bearer {runner_token}"))
                .body(Body::from("{}"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(fetched.status(), StatusCode::OK);
    let fetched: serde_json::Value =
        serde_json::from_slice(&fetched.into_body().collect().await.unwrap().to_bytes()).unwrap();
    let job_id = fetched["job_id"].as_str().unwrap();

    let completed = t
        .app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/actions/update_task")
                .header("content-type", "application/json")
                .header("authorization", format!("Bearer {runner_token}"))
                .body(Body::from(
                    serde_json::json!({"job_id": job_id, "state": "success"}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(completed.status(), StatusCode::OK);

    let mut merged = false;
    for _ in 0..40 {
        if get_pull(&t, &cookie, "amactions", "core", number).await["state"] == "merged" {
            merged = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    assert!(merged, "Actions job success did not trigger auto-merge");
}

/// Approval landing greens the gate — the armed PR merges.
#[tokio::test]
async fn auto_merge_fires_on_review_approval() {
    let t = test_app().await;
    let (owner_cookie, _uid) = seed(&t, "am4@ex.com", "am4", "core").await;
    let (rev_cookie, rev_uid) = signup_and_login(&t.app, "am4r@ex.com", "am4r").await;
    verify_user(&t.db, &rev_uid).await;
    let add = rpc_json(
        &t.app,
        &owner_cookie,
        r#"{"procedure":"repo.collaborators.add","input":{"owner":"am4","name":"core","username":"am4r","permission":"write"}}"#,
    )
    .await;
    assert_eq!(add["ok"], true, "{add}");
    allow_auto_merge(&t, &owner_cookie, "am4", "core").await;
    let rule = rpc_json(
        &t.app,
        &owner_cookie,
        r#"{"procedure":"repo.branchProtection.create","input":{"owner":"am4","name":"core","pattern":"main","require_reviews":true,"required_approving_review_count":1,"enforce_admins":true,"enforce_admins":true}}"#,
    )
    .await;
    assert_eq!(rule["ok"], true, "{rule}");
    let pr = open_pr(&t, &owner_cookie, "am4", "core").await;
    let n = pr["number"].as_i64().unwrap();

    let en = arm(&t, &owner_cookie, "am4", "core", n, "merge").await;
    assert_eq!(en["ok"], true, "{en}");

    let review = rpc_json(
        &t.app,
        &rev_cookie,
        &format!(
            r#"{{"procedure":"pull.reviews.submit","input":{{"owner":"am4","name":"core","number":{n},"state":"approved","body":"lgtm"}}}}"#
        ),
    )
    .await;
    assert_eq!(review["ok"], true, "{review}");

    let merged = get_pull(&t, &owner_cookie, "am4", "core", n).await;
    assert_eq!(merged["state"], "merged", "{merged}");
}

/// GitHub disable-on-push: a head move disarms auto-merge.
#[tokio::test]
async fn auto_merge_disabled_on_head_push() {
    let t = test_app().await;
    let (cookie, uid) = seed(&t, "am5@ex.com", "am5", "core").await;
    allow_auto_merge(&t, &cookie, "am5", "core").await;
    protect_status(&t, &cookie, "am5", "core", "ci").await;
    let pr = open_pr(&t, &cookie, "am5", "core").await;
    let n = pr["number"].as_i64().unwrap();

    let en = arm(&t, &cookie, "am5", "core", n, "merge").await;
    assert_eq!(en["ok"], true, "{en}");

    // Push a new commit onto feature, then run the same synchronize path a
    // real push triggers.
    let new_tip = t
        .git
        .commit_files(
            &t.bare("am5", "core"),
            "feature",
            "feature",
            "more work",
            &[FileChange::Upsert {
                path: "feature.txt".into(),
                content: b"feature v2\n".to_vec(),
            }],
            "T",
            "t@t",
            None,
            "admin",
        )
        .await
        .expect("push");
    let rid = repo_id(&t, &uid, "core").await;
    let row =
        t.db.find_pull_by_repo_number(&rid, n)
            .await
            .unwrap()
            .unwrap();
    oxidean_api::pull::synchronize_pull_after_head_move(
        &t.db,
        &t.repos_dir,
        &t.git,
        &row,
        "am5",
        "core",
        "am5",
        "core",
        &new_tip.sha,
        "am5",
        &uid,
        "development",
        false,
    )
    .await
    .expect("synchronize");

    let after = get_pull(&t, &cookie, "am5", "core", n).await;
    assert_eq!(after["state"], "open", "{after}");
    assert!(after["auto_merge"].is_null(), "{after}");

    // Status green on the new head — nothing fires (disarmed).
    let new_sha = new_tip.sha;
    let st = rpc_json(
        &t.app,
        &cookie,
        &format!(
            r#"{{"procedure":"repo.commitStatus.create","input":{{"owner":"am5","name":"core","sha":"{new_sha}","context":"ci","state":"success"}}}}"#
        ),
    )
    .await;
    assert_eq!(st["ok"], true, "{st}");
    let still = get_pull(&t, &cookie, "am5", "core", n).await;
    assert_eq!(still["state"], "open", "{still}");
}

#[tokio::test]
async fn synchronize_waits_for_claimed_base_refresh_before_actions() {
    let t = test_app().await;
    let (cookie, uid) = seed(&t, "base-refresh@ex.com", "baserefresh", "core").await;
    let pr = open_pr(&t, &cookie, "baserefresh", "core").await;
    let number = pr["number"].as_i64().unwrap();
    let repo_id = repo_id(&t, &uid, "core").await;
    let pull =
        t.db.find_pull_by_repo_number(&repo_id, number)
            .await
            .unwrap()
            .unwrap();
    let claim_id = "base-refresh-in-flight-claim";
    assert!(t
        .db
        .claim_pull_merge(
            &pull.id,
            &pull.head_sha,
            &pull.base_ref,
            None,
            None,
            claim_id,
        )
        .await
        .unwrap());
    let base_tip = t
        .git
        .commit_files(
            &t.bare("baserefresh", "core"),
            "main",
            "main",
            "advance base",
            &[FileChange::Upsert {
                path: "base-update.txt".into(),
                content: b"new base\n".to_vec(),
            }],
            "T",
            "t@t",
            None,
            "admin",
        )
        .await
        .unwrap();
    let head_tip = t
        .git
        .commit_files(
            &t.bare("baserefresh", "core"),
            "feature",
            "feature",
            "advance head",
            &[FileChange::Upsert {
                path: "feature-update.txt".into(),
                content: b"new feature\n".to_vec(),
            }],
            "T",
            "t@t",
            None,
            "admin",
        )
        .await
        .unwrap();
    let mut synchronize = Box::pin(oxidean_api::pull::synchronize_pull_after_head_move(
        &t.db,
        &t.repos_dir,
        &t.git,
        &pull,
        "baserefresh",
        "core",
        "baserefresh",
        "core",
        &head_tip.sha,
        "baserefresh",
        &uid,
        "development",
        false,
    ));
    tokio::select! {
        result = &mut synchronize => panic!("synchronize returned before base refresh claim release: {result:?}"),
        _ = tokio::time::sleep(std::time::Duration::from_millis(200)) => {}
    }
    t.db.release_pull_merge_claim(&pull.id, claim_id)
        .await
        .unwrap();
    let updated = synchronize.await.expect("synchronize after claim release");
    assert_eq!(updated.base_sha, base_tip.sha);
    assert_eq!(
        updated.head_sha,
        t.git
            .rev_parse(&t.bare("baserefresh", "core"), "feature")
            .await
            .unwrap()
    );
}

/// Queue-required bases reject arming — the merge queue owns those merges.
#[tokio::test]
async fn auto_merge_enable_rejected_on_queue_required_base() {
    let t = test_app().await;
    let (cookie, _uid) = seed(&t, "am6@ex.com", "am6", "core").await;
    allow_auto_merge(&t, &cookie, "am6", "core").await;
    let rule = rpc_json(
        &t.app,
        &cookie,
        r#"{"procedure":"repo.branchProtection.create","input":{"owner":"am6","name":"core","pattern":"main","required_merge_queue":true}}"#,
    )
    .await;
    assert_eq!(rule["ok"], true, "{rule}");
    let pr = open_pr(&t, &cookie, "am6", "core").await;
    let n = pr["number"].as_i64().unwrap();

    let en = arm(&t, &cookie, "am6", "core", n, "merge").await;
    assert_eq!(en["ok"], false, "{en}");
    assert_eq!(en["error"]["code"], "pull.merge_queue_required", "{en}");
}

/// Drafts may arm; the merge fires when the PR flips ready (gate clears).
#[tokio::test]
async fn auto_merge_draft_arms_and_fires_on_ready() {
    let t = test_app().await;
    let (cookie, _uid) = seed(&t, "am7@ex.com", "am7", "core").await;
    allow_auto_merge(&t, &cookie, "am7", "core").await;
    protect_status(&t, &cookie, "am7", "core", "ci").await;
    let pr = rpc_json(
        &t.app,
        &cookie,
        r#"{"procedure":"pull.create","input":{"owner":"am7","name":"core","title":"Change","base_ref":"main","head_ref":"feature","draft":true}}"#,
    )
    .await;
    assert_eq!(pr["ok"], true, "{pr}");
    let n = pr["data"]["number"].as_i64().unwrap();
    let head = pr["data"]["head_sha"].as_str().unwrap().to_string();

    let en = arm(&t, &cookie, "am7", "core", n, "merge").await;
    assert_eq!(en["ok"], true, "{en}");

    // Green status on the draft head — still open (draft blocks).
    let st = rpc_json(
        &t.app,
        &cookie,
        &format!(
            r#"{{"procedure":"repo.commitStatus.create","input":{{"owner":"am7","name":"core","sha":"{head}","context":"ci","state":"success"}}}}"#
        ),
    )
    .await;
    assert_eq!(st["ok"], true, "{st}");
    let open = get_pull(&t, &cookie, "am7", "core", n).await;
    assert_eq!(open["state"], "open", "{open}");

    // Flip ready — the fire seam inside pull.update merges it.
    let upd = rpc_json(
        &t.app,
        &cookie,
        &format!(
            r#"{{"procedure":"pull.update","input":{{"owner":"am7","name":"core","number":{n},"draft":false}}}}"#
        ),
    )
    .await;
    assert_eq!(upd["ok"], true, "{upd}");
    let merged = get_pull(&t, &cookie, "am7", "core", n).await;
    assert_eq!(merged["state"], "merged", "{merged}");
}

#[tokio::test]
async fn auto_merge_draft_waits_on_unprotected_base() {
    let t = test_app().await;
    let (cookie, _uid) = seed(&t, "am-draft-open@ex.com", "amdraftopen", "core").await;
    allow_auto_merge(&t, &cookie, "amdraftopen", "core").await;
    let pr = rpc_json(
        &t.app,
        &cookie,
        r#"{"procedure":"pull.create","input":{"owner":"amdraftopen","name":"core","title":"Change","base_ref":"main","head_ref":"feature","draft":true}}"#,
    )
    .await;
    assert_eq!(pr["ok"], true, "{pr}");
    let number = pr["data"]["number"].as_i64().unwrap();
    let armed = arm(&t, &cookie, "amdraftopen", "core", number, "merge").await;
    assert_eq!(armed["ok"], true, "{armed}");
    let open = get_pull(&t, &cookie, "amdraftopen", "core", number).await;
    assert_eq!(open["state"], "open", "{open}");

    let ready = rpc_json(
        &t.app,
        &cookie,
        &format!(
            r#"{{"procedure":"pull.update","input":{{"owner":"amdraftopen","name":"core","number":{number},"draft":false}}}}"#
        ),
    )
    .await;
    assert_eq!(ready["ok"], true, "{ready}");
    let merged = get_pull(&t, &cookie, "amdraftopen", "core", number).await;
    assert_eq!(merged["state"], "merged", "{merged}");
}

#[tokio::test]
async fn merge_gate_write_retries_after_claim_release() {
    let t = test_app().await;
    let (cookie, uid) = seed(&t, "am-retry@ex.com", "amretry", "core").await;
    let _pr = open_pr(&t, &cookie, "amretry", "core").await;
    let repo_id = repo_id(&t, &uid, "core").await;
    let pull =
        t.db.find_pull_by_repo_number(&repo_id, 1)
            .await
            .unwrap()
            .unwrap();
    let claim_id = "merge-claim";
    assert!(t
        .db
        .claim_pull_merge(
            &pull.id,
            &pull.head_sha,
            &pull.base_ref,
            None,
            None,
            claim_id,
        )
        .await
        .unwrap());

    let db = t.db.clone();
    let write_repo_id = repo_id.clone();
    let head_sha = pull.head_sha.clone();
    let write = tokio::spawn(async move {
        oxidean_api_core::pull::retry_merge_gate_write(|| {
            db.upsert_commit_status(
                "retry-status",
                &write_repo_id,
                &head_sha,
                "ci/retry",
                "success",
                "passed",
                None,
                None,
            )
        })
        .await
    });
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    t.db.release_pull_merge_claim(&pull.id, claim_id)
        .await
        .unwrap();

    assert!(write.await.unwrap().is_ok());
    let statuses =
        t.db.list_commit_statuses(&repo_id, &pull.head_sha)
            .await
            .unwrap();
    assert!(statuses
        .iter()
        .any(|status| status.context == "ci/retry" && status.state == "success"));
}

#[tokio::test]
async fn pull_update_rejects_an_active_merge_claim() {
    let t = test_app().await;
    let (cookie, uid) = seed(&t, "am-update-retry@ex.com", "amupdateretry", "core").await;
    let pr = open_pr(&t, &cookie, "amupdateretry", "core").await;
    let number = pr["number"].as_i64().unwrap();
    let repo_id = repo_id(&t, &uid, "core").await;
    let pull =
        t.db.find_pull_by_repo_number(&repo_id, number)
            .await
            .unwrap()
            .unwrap();
    let claim_id = "update-in-flight-claim";
    assert!(t
        .db
        .claim_pull_merge(
            &pull.id,
            &pull.head_sha,
            &pull.base_ref,
            None,
            None,
            claim_id,
        )
        .await
        .unwrap());

    let response = rpc_json(
        &t.app,
        &cookie,
        &format!(
            r#"{{"procedure":"pull.update","input":{{"owner":"amupdateretry","name":"core","number":{number},"title":"updated during merge"}}}}"#
        ),
    )
    .await;
    assert_eq!(response["ok"], false, "{response}");
    assert_eq!(
        response["error"]["code"], "pull.merge_in_progress",
        "{response}"
    );
    assert_eq!(
        t.db.find_pull_by_id(&pull.id).await.unwrap().unwrap().title,
        pull.title
    );
    t.db.release_pull_merge_claim(&pull.id, claim_id)
        .await
        .unwrap();
}

#[tokio::test]
async fn pull_close_reports_an_active_merge_claim() {
    let t = test_app().await;
    let (cookie, uid) = seed(&t, "am-close-retry@ex.com", "amcloseretry", "core").await;
    let pr = open_pr(&t, &cookie, "amcloseretry", "core").await;
    let number = pr["number"].as_i64().unwrap();
    let repo_id = repo_id(&t, &uid, "core").await;
    let pull =
        t.db.find_pull_by_repo_number(&repo_id, number)
            .await
            .unwrap()
            .unwrap();
    let claim_id = "close-in-flight-claim";
    assert!(t
        .db
        .claim_pull_merge(
            &pull.id,
            &pull.head_sha,
            &pull.base_ref,
            None,
            None,
            claim_id,
        )
        .await
        .unwrap());

    let response = rpc_json(
        &t.app,
        &cookie,
        &format!(
            r#"{{"procedure":"pull.close","input":{{"owner":"amcloseretry","name":"core","number":{number}}}}}"#
        ),
    )
    .await;
    assert_eq!(response["ok"], false, "{response}");
    assert_eq!(
        response["error"]["code"], "pull.merge_in_progress",
        "{response}"
    );
    assert_eq!(
        t.db.find_pull_by_id(&pull.id).await.unwrap().unwrap().state,
        "open"
    );
    t.db.release_pull_merge_claim(&pull.id, claim_id)
        .await
        .unwrap();
}

#[tokio::test]
async fn manual_merge_reports_an_active_merge_claim() {
    let t = test_app().await;
    let (cookie, uid) = seed(&t, "am-claim@ex.com", "amclaim", "core").await;
    let _pr = open_pr(&t, &cookie, "amclaim", "core").await;
    let repo_id = repo_id(&t, &uid, "core").await;
    let pull =
        t.db.find_pull_by_repo_number(&repo_id, 1)
            .await
            .unwrap()
            .unwrap();
    assert!(t
        .db
        .claim_pull_merge(
            &pull.id,
            &pull.head_sha,
            &pull.base_ref,
            None,
            None,
            "active-merge-claim",
        )
        .await
        .unwrap());

    let result = rpc_json(
        &t.app,
        &cookie,
        r#"{"procedure":"pull.merge","input":{"owner":"amclaim","name":"core","number":1,"method":"merge"}}"#,
    )
    .await;
    assert_eq!(result["ok"], false, "{result}");
    assert_eq!(result["error"]["code"], "pull.merge_in_progress");
}

#[tokio::test]
async fn recovery_releases_saved_publication_when_base_branch_was_deleted() {
    let t = test_app().await;
    let (cookie, uid) = seed(
        &t,
        "deleted-base-recovery@example.com",
        "deletedbase",
        "core",
    )
    .await;
    let _pr = open_pr(&t, &cookie, "deletedbase", "core").await;
    let repository_id = repo_id(&t, &uid, "core").await;
    let pull =
        t.db.find_pull_by_repo_number(&repository_id, 1)
            .await
            .unwrap()
            .unwrap();
    let scope = oxidean_api::merge_queue::QueueScope {
        owner: "deletedbase".into(),
        name: "core".into(),
        default_branch: "main".into(),
        repo_id: repository_id,
        description: String::new(),
    };
    let actor = oxidean_api::pull::merge_exec::MergeActor {
        id: &uid,
        login: "deletedbase",
    };
    let claim_id = uuid::Uuid::new_v4().to_string();
    let publication = oxidean_api::pull::merge_exec::pending_publication(
        &pull,
        &scope,
        oxidean_api::pull::merge_exec::PendingPublicationOptions {
            claim_id: &claim_id,
            method: oxidean_core::MergeMethod::Squash,
            base_sha: &pull.base_sha,
            commit_title: None,
            commit_message: None,
            delete_branch: false,
            auto_merge: false,
            actor: &actor,
        },
    );
    assert!(t
        .db
        .claim_pull_merge_with_publication(
            &pull.id,
            &pull.head_sha,
            &pull.base_ref,
            None,
            None,
            &publication,
        )
        .await
        .unwrap());
    let saved_sha = t
        .git
        .rev_parse(&t.bare("deletedbase", "core"), &pull.head_sha)
        .await
        .unwrap();
    assert!(t
        .db
        .set_pull_merge_publication_sha(&pull.id, &claim_id, &saved_sha)
        .await
        .unwrap());
    t.git
        .branch_delete(&t.bare("deletedbase", "core"), "main")
        .await
        .unwrap();
    let deps = oxidean_api::merge_queue::MqDeps {
        db: t.db.clone(),
        git: Arc::new(CliGitBackend::new()),
        repos_dir: t.repos_dir.clone(),
        pages_dir: t._dir.path().join("pages"),
        env_name: "development".into(),
        job_token_actor: false,
        actions_enabled: true,
    };

    let result = oxidean_api::pull::merge_exec::recover_pending_publication(&deps, &scope, &pull)
        .await
        .unwrap();
    assert_eq!(
        result, None,
        "a deleted base is recoverable, not infrastructure failure"
    );
    assert!(t
        .db
        .find_pull_merge_publication(&pull.id)
        .await
        .unwrap()
        .is_none());
    assert!(t
        .db
        .claim_pull_merge(
            &pull.id,
            &pull.head_sha,
            &pull.base_ref,
            None,
            None,
            "claim-after-delete"
        )
        .await
        .unwrap());
}

#[tokio::test]
async fn recovery_rechecks_policy_and_fences_a_resumed_saved_publisher() {
    let t = test_app().await;
    let (cookie, uid) = seed(&t, "policy-recovery@example.com", "policyrecovery", "core").await;
    let _pr = open_pr(&t, &cookie, "policyrecovery", "core").await;
    let repository_id = repo_id(&t, &uid, "core").await;
    let pull =
        t.db.find_pull_by_repo_number(&repository_id, 1)
            .await
            .unwrap()
            .unwrap();
    let scope = oxidean_api::merge_queue::QueueScope {
        owner: "policyrecovery".into(),
        name: "core".into(),
        default_branch: "main".into(),
        repo_id: repository_id,
        description: String::new(),
    };
    let bare = t.bare("policyrecovery", "core");
    let base_sha = t.git.rev_parse(&bare, "main").await.unwrap();
    let claim_id = uuid::Uuid::new_v4().to_string();
    let merge_sha = t
        .git
        .prepare_merge_at_base(
            &bare,
            "main",
            &base_sha,
            &pull.head_sha,
            "Squash pull",
            "squash",
            &claim_id,
        )
        .await
        .unwrap();
    let actor = oxidean_api::pull::merge_exec::MergeActor {
        id: &uid,
        login: "policyrecovery",
    };
    let publication = oxidean_api::pull::merge_exec::pending_publication(
        &pull,
        &scope,
        oxidean_api::pull::merge_exec::PendingPublicationOptions {
            claim_id: &claim_id,
            method: oxidean_core::MergeMethod::Squash,
            base_sha: &base_sha,
            commit_title: None,
            commit_message: None,
            delete_branch: false,
            auto_merge: false,
            actor: &actor,
        },
    );
    assert!(t
        .db
        .claim_pull_merge_with_publication(
            &pull.id,
            &pull.head_sha,
            &pull.base_ref,
            None,
            None,
            &publication,
        )
        .await
        .unwrap());
    assert!(t
        .db
        .set_pull_merge_publication_sha(&pull.id, &claim_id, &merge_sha)
        .await
        .unwrap());
    let saved_publication =
        t.db.find_pull_merge_publication(&pull.id)
            .await
            .unwrap()
            .unwrap();
    let base_before = t.git.rev_parse(&bare, "main").await.unwrap();
    let settings = rpc_json(
        &t.app,
        &cookie,
        r#"{"procedure":"repo.mergeSettings.update","input":{"owner":"policyrecovery","name":"core","allow_squash_merge":false}}"#,
    )
    .await;
    assert_eq!(settings["ok"], true, "{settings}");
    let deps = oxidean_api::merge_queue::MqDeps {
        db: t.db.clone(),
        git: Arc::new(CliGitBackend::new()),
        repos_dir: t.repos_dir.clone(),
        pages_dir: t._dir.path().join("pages"),
        env_name: "development".into(),
        job_token_actor: false,
        actions_enabled: true,
    };

    assert_eq!(
        oxidean_api::pull::merge_exec::recover_pending_publication(&deps, &scope, &pull)
            .await
            .unwrap(),
        None,
        "policy-disabled unpublished SHA must not be repushed"
    );
    assert_eq!(t.git.rev_parse(&bare, "main").await.unwrap(), base_before);
    assert!(t
        .db
        .find_pull_merge_publication(&pull.id)
        .await
        .unwrap()
        .is_none());
    let resumed = oxidean_api::pull::merge_exec::publish_saved_merge_if_claimed(
        &deps,
        &scope,
        &saved_publication,
    )
    .await
    .unwrap_err();
    assert_eq!(resumed.code, "pull.invalid_state");
    assert_eq!(t.git.rev_parse(&bare, "main").await.unwrap(), base_before);
}

#[tokio::test]
async fn manual_merge_recovers_after_database_finalization_failure() {
    if std::env::var("OXIDEAN_TEST_DATABASE_URL").is_ok() {
        return;
    }
    let t = test_app().await;
    let (cookie, uid) = seed(&t, "merge-recovery@example.com", "mergerecovery", "core").await;
    let pr = open_pr(&t, &cookie, "mergerecovery", "core").await;
    let repo_id = repo_id(&t, &uid, "core").await;
    let pull =
        t.db.find_pull_by_repo_number(&repo_id, pr["number"].as_i64().unwrap())
            .await
            .unwrap()
            .unwrap();
    let pool = sqlx::SqlitePool::connect(&t.db_url).await.unwrap();
    sqlx::query(
        "CREATE TRIGGER fail_pull_merge_finalize
         BEFORE UPDATE OF state ON pull_requests
         WHEN NEW.state = 'merged'
         BEGIN SELECT RAISE(ABORT, 'injected finalization failure'); END",
    )
    .execute(&pool)
    .await
    .unwrap();

    let merge_input = format!(
        r#"{{"procedure":"pull.merge","input":{{"owner":"mergerecovery","name":"core","number":{},"method":"squash","delete_branch":true}}}}"#,
        pr["number"].as_i64().unwrap()
    );
    let first = rpc_json(&t.app, &cookie, &merge_input).await;
    assert_eq!(first["ok"], false, "{first}");
    let publication =
        t.db.find_pull_merge_publication(&pull.id)
            .await
            .unwrap()
            .expect("durable publication remains after finalization fails");
    let published_sha = publication.merge_sha.expect("published SHA is recorded");
    assert_eq!(
        t.git
            .rev_parse(&t.bare("mergerecovery", "core"), "main")
            .await
            .unwrap(),
        published_sha
    );
    assert_eq!(
        t.db.find_pull_by_id(&pull.id).await.unwrap().unwrap().state,
        "open"
    );

    sqlx::query("DROP TRIGGER fail_pull_merge_finalize")
        .execute(&pool)
        .await
        .unwrap();
    let disabled = rpc_json(
        &t.app,
        &cookie,
        r#"{"procedure":"repo.mergeSettings.update","input":{"owner":"mergerecovery","name":"core","allow_squash_merge":false}}"#,
    )
    .await;
    assert_eq!(disabled["ok"], true, "{disabled}");
    let moved_source = t
        .git
        .commit_files(
            &t.bare("mergerecovery", "core"),
            "feature",
            "feature",
            "source branch advanced during recovery",
            &[FileChange::Upsert {
                path: "later-source.txt".into(),
                content: b"keep this branch\n".to_vec(),
            }],
            "T",
            "t@t",
            None,
            "admin",
        )
        .await
        .unwrap();
    let recovered = rpc_json(&t.app, &cookie, &merge_input).await;
    assert_eq!(recovered["ok"], true, "{recovered}");
    assert_eq!(recovered["data"]["merge_commit_sha"], published_sha);
    let merged = t.db.find_pull_by_id(&pull.id).await.unwrap().unwrap();
    assert_eq!(merged.state, "merged");
    assert_eq!(
        merged.merge_commit_sha.as_deref(),
        Some(published_sha.as_str())
    );
    assert_eq!(
        t.git
            .branch_tip(&t.bare("mergerecovery", "core"), "feature")
            .await
            .unwrap()
            .as_deref(),
        Some(moved_source.sha.as_str()),
        "recovery must not delete a source branch that advanced after the merged head"
    );
    assert!(t
        .db
        .find_pull_merge_publication(&pull.id)
        .await
        .unwrap()
        .is_none());
}

#[tokio::test]
async fn publication_rejects_a_source_head_that_moved_after_the_claim() {
    let t = test_app().await;
    let (cookie, uid) = seed(&t, "head-race@example.com", "headrace", "core").await;
    let _pr = open_pr(&t, &cookie, "headrace", "core").await;
    let repository_id = repo_id(&t, &uid, "core").await;
    let pull =
        t.db.find_pull_by_repo_number(&repository_id, 1)
            .await
            .unwrap()
            .unwrap();
    let scope = oxidean_api::merge_queue::QueueScope {
        owner: "headrace".into(),
        name: "core".into(),
        default_branch: "main".into(),
        repo_id: repository_id.clone(),
        description: String::new(),
    };
    let bare = t.bare("headrace", "core");
    let base_sha = t.git.rev_parse(&bare, "main").await.unwrap();
    let claim_id = uuid::Uuid::new_v4().to_string();
    let merge_sha = t
        .git
        .prepare_merge_at_base(
            &bare,
            "main",
            &base_sha,
            &pull.head_sha,
            "Squash pull",
            "squash",
            &claim_id,
        )
        .await
        .unwrap();
    let actor = oxidean_api::pull::merge_exec::MergeActor {
        id: &uid,
        login: "headrace",
    };
    let publication = oxidean_api::pull::merge_exec::pending_publication(
        &pull,
        &scope,
        oxidean_api::pull::merge_exec::PendingPublicationOptions {
            claim_id: &claim_id,
            method: oxidean_core::MergeMethod::Squash,
            base_sha: &base_sha,
            commit_title: None,
            commit_message: None,
            delete_branch: false,
            auto_merge: false,
            actor: &actor,
        },
    );
    assert!(t
        .db
        .claim_pull_merge_with_publication(
            &pull.id,
            &pull.head_sha,
            &pull.base_ref,
            None,
            None,
            &publication,
        )
        .await
        .unwrap());
    assert!(t
        .db
        .set_pull_merge_publication_sha(&pull.id, &claim_id, &merge_sha)
        .await
        .unwrap());
    // The claim blocks the database head update, not a git push — advance
    // the source branch after the reviewed SHA was captured.
    t.git
        .commit_files(
            &bare,
            "feature",
            "feature",
            "source moved",
            &[FileChange::Upsert {
                path: "later.txt".into(),
                content: b"moved\n".to_vec(),
            }],
            "T",
            "t@t",
            None,
            "admin",
        )
        .await
        .unwrap();
    let deps = oxidean_api::merge_queue::MqDeps {
        db: t.db.clone(),
        git: Arc::new(CliGitBackend::new()),
        repos_dir: t.repos_dir.clone(),
        pages_dir: t._dir.path().join("pages"),
        env_name: "development".into(),
        job_token_actor: false,
        actions_enabled: true,
    };

    // The fresh publication path refuses the stale head under the fence.
    let saved =
        t.db.find_pull_merge_publication(&pull.id)
            .await
            .unwrap()
            .unwrap();
    let refused =
        oxidean_api::pull::merge_exec::publish_saved_merge_if_claimed(&deps, &scope, &saved)
            .await
            .unwrap_err();
    assert_eq!(refused.code, "pull.invalid_state");
    assert_eq!(t.git.rev_parse(&bare, "main").await.unwrap(), base_sha);

    // Unpublished recovery releases the stale claim instead of republishing.
    assert_eq!(
        oxidean_api::pull::merge_exec::recover_pending_publication(&deps, &scope, &pull)
            .await
            .unwrap(),
        None
    );
    assert!(t
        .db
        .find_pull_merge_publication(&pull.id)
        .await
        .unwrap()
        .is_none());
    assert_eq!(t.git.rev_parse(&bare, "main").await.unwrap(), base_sha);
}

/// A no-op candidate (head already contained in base) has no commit to
/// verify on the base — a publish-gate rejection must propagate instead of
/// being read as "already landed" from an unchanged tip. Recovery then
/// re-validates the gate and retires the claim.
#[tokio::test]
async fn noop_merge_rejection_propagates_and_recovery_retires_claim() {
    let t = test_app().await;
    let (cookie, uid) = seed(&t, "noop-gate@ex.com", "noopgate", "core").await;
    open_pr(&t, &cookie, "noopgate", "core").await;
    let repository_id = repo_id(&t, &uid, "core").await;
    let bare = t.bare("noopgate", "core");
    let row =
        t.db.find_pull_by_repo_number(&repository_id, 1)
            .await
            .unwrap()
            .unwrap();
    // Fast-forward main onto the feature tip — the head is now contained,
    // so merge preparation returns the unchanged base sha (a no-op).
    let feature_sha = row.head_sha.clone();
    t.git
        .update_ref(&bare, "refs/heads/main", &feature_sha)
        .await
        .unwrap();
    // Enable the merge queue after the pull exists — the publish-time
    // re-check is the gate an in-flight merge must not bypass.
    let rule = rpc_json(
        &t.app,
        &cookie,
        r#"{"procedure":"repo.branchProtection.create","input":{"owner":"noopgate","name":"core","pattern":"main","required_merge_queue":true}}"#,
    )
    .await;
    assert_eq!(rule["ok"], true, "{rule}");
    let row =
        t.db.find_pull_by_repo_number(&repository_id, 1)
            .await
            .unwrap()
            .unwrap();
    let scope = oxidean_api::merge_queue::QueueScope {
        owner: "noopgate".into(),
        name: "core".into(),
        default_branch: "main".into(),
        repo_id: repository_id.clone(),
        description: String::new(),
    };
    let deps = oxidean_api::merge_queue::MqDeps {
        db: t.db.clone(),
        git: Arc::new(CliGitBackend::new()),
        repos_dir: t.repos_dir.clone(),
        pages_dir: t._dir.path().join("pages"),
        env_name: "development".into(),
        job_token_actor: false,
        actions_enabled: true,
    };
    let actor = oxidean_api::pull::merge_exec::MergeActor {
        id: &uid,
        login: "noopgate",
    };
    let err = oxidean_api::pull::merge_exec::execute(
        &deps,
        &scope,
        &row,
        oxidean_api::pull::merge_exec::MergeOptions {
            method: oxidean_core::MergeMethod::Merge,
            expected_base_sha: None,
            expected_auto_merge_method: None,
            expected_auto_merge_set_by: None,
            merge_claim: None,
            commit_title: None,
            commit_message: None,
            delete_branch: false,
        },
        &actor,
    )
    .await
    .unwrap_err();
    assert_eq!(err.code, "pull.merge_queue_required");
    // Nothing landed — the pull stays open. The rejection was definitive
    // (the publish fence re-read protection before any push ran), so the
    // claim is released rather than retained for recovery.
    let after = t.db.find_pull_by_id(&row.id).await.unwrap().unwrap();
    assert_eq!(after.state, "open");
    assert!(t
        .db
        .find_pull_merge_publication(&row.id)
        .await
        .unwrap()
        .is_none());
    // Recovery has nothing left to retire.
    assert_eq!(
        oxidean_api::pull::merge_exec::recover_pending_publication(&deps, &scope, &row)
            .await
            .unwrap(),
        None
    );
    let final_pull = t.db.find_pull_by_id(&row.id).await.unwrap().unwrap();
    assert_eq!(final_pull.state, "open");
    assert_eq!(t.git.rev_parse(&bare, "main").await.unwrap(), feature_sha);
}

/// An obsolete saved publication (the base advanced without it) must not
/// block a differently-shaped merge request — recovery retires the stale
/// candidate before the new request is evaluated.
#[tokio::test]
async fn merge_recovers_obsolete_publication_before_new_request() {
    let t = test_app().await;
    let (cookie, uid) = seed(&t, "obsolete@ex.com", "obsolete", "core").await;
    open_pr(&t, &cookie, "obsolete", "core").await;
    let repository_id = repo_id(&t, &uid, "core").await;
    let row =
        t.db.find_pull_by_repo_number(&repository_id, 1)
            .await
            .unwrap()
            .unwrap();
    let bare = t.bare("obsolete", "core");
    let base_sha = t.git.rev_parse(&bare, "main").await.unwrap();
    let claim_id = uuid::Uuid::new_v4().to_string();
    let merge_sha = t
        .git
        .prepare_merge_at_base(
            &bare,
            "main",
            &base_sha,
            &row.head_sha,
            "Squash pull",
            "squash",
            &claim_id,
        )
        .await
        .unwrap();
    let scope = oxidean_api::merge_queue::QueueScope {
        owner: "obsolete".into(),
        name: "core".into(),
        default_branch: "main".into(),
        repo_id: repository_id.clone(),
        description: String::new(),
    };
    let actor = oxidean_api::pull::merge_exec::MergeActor {
        id: &uid,
        login: "obsolete",
    };
    let publication = oxidean_api::pull::merge_exec::pending_publication(
        &row,
        &scope,
        oxidean_api::pull::merge_exec::PendingPublicationOptions {
            claim_id: &claim_id,
            method: oxidean_core::MergeMethod::Squash,
            base_sha: &base_sha,
            commit_title: None,
            commit_message: None,
            delete_branch: false,
            auto_merge: false,
            actor: &actor,
        },
    );
    assert!(t
        .db
        .claim_pull_merge_with_publication(
            &row.id,
            &row.head_sha,
            &row.base_ref,
            None,
            None,
            &publication,
        )
        .await
        .unwrap());
    assert!(t
        .db
        .set_pull_merge_publication_sha(&row.id, &claim_id, &merge_sha)
        .await
        .unwrap());
    // The base advances without the saved squash landing — the candidate
    // is obsolete and recovery must retire it.
    t.git
        .commit_files(
            &bare,
            "main",
            "main",
            "base moved",
            &[FileChange::Upsert {
                path: "moved.txt".into(),
                content: b"moved\n".to_vec(),
            }],
            "T",
            "t@t",
            None,
            "admin",
        )
        .await
        .unwrap();
    // A merge-commit request must not be blocked by the stale squash.
    let merge = rpc_json(
        &t.app,
        &cookie,
        r#"{"procedure":"pull.merge","input":{"owner":"obsolete","name":"core","number":1,"method":"merge"}}"#,
    )
    .await;
    assert_eq!(merge["ok"], true, "{merge}");
    assert_eq!(merge["data"]["pull"]["state"], "merged");
}

/// A deleted head ref must not be blessed by a `/`-suffixed sibling —
/// `feature/topic`'s tip is not the live head of `topic`.
#[tokio::test]
async fn publication_refuses_deleted_head_ref_shadowed_by_suffix_match() {
    let t = test_app().await;
    let (cookie, uid) = seed(&t, "shadow@ex.com", "shadow", "core").await;
    let bare = t.bare("shadow", "core");
    // `topic` and `other/topic` both sit at the feature tip — `feature/topic`
    // cannot exist alongside `feature` (D/F conflict), so the shadow uses a
    // different parent.
    t.git
        .branch_create(&bare, "topic", "feature")
        .await
        .unwrap();
    t.git
        .branch_create(&bare, "other/topic", "feature")
        .await
        .unwrap();
    let pr = rpc_json(
        &t.app,
        &cookie,
        r#"{"procedure":"pull.create","input":{"owner":"shadow","name":"core","title":"Change","base_ref":"main","head_ref":"topic"}}"#,
    )
    .await;
    assert_eq!(pr["ok"], true, "{pr}");
    let repository_id = repo_id(&t, &uid, "core").await;
    let row =
        t.db.find_pull_by_repo_number(&repository_id, 1)
            .await
            .unwrap()
            .unwrap();
    let base_sha = t.git.rev_parse(&bare, "main").await.unwrap();
    let claim_id = uuid::Uuid::new_v4().to_string();
    let merge_sha = t
        .git
        .prepare_merge_at_base(
            &bare,
            "main",
            &base_sha,
            &row.head_sha,
            "Squash pull",
            "squash",
            &claim_id,
        )
        .await
        .unwrap();
    let scope = oxidean_api::merge_queue::QueueScope {
        owner: "shadow".into(),
        name: "core".into(),
        default_branch: "main".into(),
        repo_id: repository_id.clone(),
        description: String::new(),
    };
    let actor = oxidean_api::pull::merge_exec::MergeActor {
        id: &uid,
        login: "shadow",
    };
    let publication = oxidean_api::pull::merge_exec::pending_publication(
        &row,
        &scope,
        oxidean_api::pull::merge_exec::PendingPublicationOptions {
            claim_id: &claim_id,
            method: oxidean_core::MergeMethod::Squash,
            base_sha: &base_sha,
            commit_title: None,
            commit_message: None,
            delete_branch: false,
            auto_merge: false,
            actor: &actor,
        },
    );
    assert!(t
        .db
        .claim_pull_merge_with_publication(
            &row.id,
            &row.head_sha,
            &row.base_ref,
            None,
            None,
            &publication,
        )
        .await
        .unwrap());
    assert!(t
        .db
        .set_pull_merge_publication_sha(&row.id, &claim_id, &merge_sha)
        .await
        .unwrap());
    // Delete the source ref — `other/topic` still resolves to the same
    // sha, but it is not the live tip of `topic`.
    t.git.branch_delete(&bare, "topic").await.unwrap();
    let deps = oxidean_api::merge_queue::MqDeps {
        db: t.db.clone(),
        git: Arc::new(CliGitBackend::new()),
        repos_dir: t.repos_dir.clone(),
        pages_dir: t._dir.path().join("pages"),
        env_name: "development".into(),
        job_token_actor: false,
        actions_enabled: true,
    };
    let saved =
        t.db.find_pull_merge_publication(&row.id)
            .await
            .unwrap()
            .unwrap();
    let refused =
        oxidean_api::pull::merge_exec::publish_saved_merge_if_claimed(&deps, &scope, &saved)
            .await
            .unwrap_err();
    assert_eq!(refused.code, "pull.invalid_state");
    assert_eq!(t.git.rev_parse(&bare, "main").await.unwrap(), base_sha);
}

/// A branch literally named `refs/topic` stores `head_ref = "refs/topic"`
/// and lives at `refs/heads/refs/topic` — the resolver must not treat the
/// `refs/` prefix as already-qualified.
#[tokio::test]
async fn branch_named_refs_prefix_resolves_under_heads() {
    let t = test_app().await;
    let (_cookie, _uid) = seed(&t, "refsprefix@ex.com", "refsprefix", "core").await;
    let bare = t.bare("refsprefix", "core");
    t.git
        .branch_create(&bare, "refs/topic", "main")
        .await
        .unwrap();
    t.git
        .commit_files(
            &bare,
            "refs/topic",
            "refs/topic",
            "work",
            &[FileChange::Upsert {
                path: "work.txt".into(),
                content: b"work\n".to_vec(),
            }],
            "T",
            "t@t",
            None,
            "admin",
        )
        .await
        .unwrap();
    let want = t
        .git
        .rev_parse(&bare, "refs/heads/refs/topic")
        .await
        .unwrap();
    let got = oxidean_api::pull::resolve_branch_sha_at(
        &t.git,
        &t.repos_dir,
        "refsprefix",
        "core",
        "refs/topic",
    )
    .await;
    assert_eq!(got.as_deref(), Some(want.as_str()));
}

/// A branch literally named `refs/heads/topic` stores
/// `head_ref = "refs/heads/topic"` and lives at
/// `refs/heads/refs/heads/topic` — the resolver must not read the prefix as
/// a qualified ref and return `refs/heads/topic`'s tip instead.
#[tokio::test]
async fn branch_named_refs_heads_prefix_resolves_under_heads() {
    let t = test_app().await;
    let (_cookie, _uid) = seed(&t, "refsprefix2@ex.com", "refsprefix2", "core").await;
    let bare = t.bare("refsprefix2", "core");
    t.git
        .branch_create(&bare, "refs/heads/topic", "main")
        .await
        .unwrap();
    t.git
        .commit_files(
            &bare,
            "refs/heads/topic",
            "refs/heads/topic",
            "work",
            &[FileChange::Upsert {
                path: "work.txt".into(),
                content: b"work\n".to_vec(),
            }],
            "T",
            "t@t",
            None,
            "admin",
        )
        .await
        .unwrap();
    let want = t
        .git
        .rev_parse(&bare, "refs/heads/refs/heads/topic")
        .await
        .unwrap();
    let got = oxidean_api::pull::resolve_branch_sha_at(
        &t.git,
        &t.repos_dir,
        "refsprefix2",
        "core",
        "refs/heads/topic",
    )
    .await;
    assert_eq!(got.as_deref(), Some(want.as_str()));
}

/// A live no-op saved publication (`merge_sha == base_sha`) cannot prove
/// publication by ancestry, but recovery still republishes and finalizes it
/// under the saved options — a differently shaped merge request must be
/// blocked with `merge_in_progress` rather than slipping past with e.g. a
/// different `delete_branch`. The matching request then completes the merge.
#[tokio::test]
async fn noop_publication_blocks_differently_shaped_merge_request() {
    let t = test_app().await;
    let (cookie, uid) = seed(&t, "noopblock@ex.com", "noopblock", "core").await;
    open_pr(&t, &cookie, "noopblock", "core").await;
    let repository_id = repo_id(&t, &uid, "core").await;
    let row =
        t.db.find_pull_by_repo_number(&repository_id, 1)
            .await
            .unwrap()
            .unwrap();
    let bare = t.bare("noopblock", "core");
    // Real no-op: fast-forward main onto the feature tip so the head is
    // already contained, then prepare an actual merge-commit candidate —
    // preparation must return the unchanged base sha.
    let feature_sha = row.head_sha.clone();
    t.git
        .update_ref(&bare, "refs/heads/main", &feature_sha)
        .await
        .unwrap();
    let base_sha = t.git.rev_parse(&bare, "main").await.unwrap();
    let claim_id = uuid::Uuid::new_v4().to_string();
    let prepared_sha = t
        .git
        .prepare_merge_at_base(
            &bare,
            "main",
            &base_sha,
            &row.head_sha,
            "Merge pull request",
            "merge",
            &claim_id,
        )
        .await
        .unwrap();
    assert_eq!(prepared_sha, base_sha, "contained head prepares a no-op");
    let scope = oxidean_api::merge_queue::QueueScope {
        owner: "noopblock".into(),
        name: "core".into(),
        default_branch: "main".into(),
        repo_id: repository_id.clone(),
        description: String::new(),
    };
    let actor = oxidean_api::pull::merge_exec::MergeActor {
        id: &uid,
        login: "noopblock",
    };
    let publication = oxidean_api::pull::merge_exec::pending_publication(
        &row,
        &scope,
        oxidean_api::pull::merge_exec::PendingPublicationOptions {
            claim_id: &claim_id,
            method: oxidean_core::MergeMethod::Squash,
            base_sha: &base_sha,
            commit_title: None,
            commit_message: None,
            delete_branch: true,
            auto_merge: false,
            actor: &actor,
        },
    );
    assert!(t
        .db
        .claim_pull_merge_with_publication(
            &row.id,
            &row.head_sha,
            &row.base_ref,
            None,
            None,
            &publication,
        )
        .await
        .unwrap());
    // No-op candidate: the prepared result IS the base tip.
    assert!(t
        .db
        .set_pull_merge_publication_sha(&row.id, &claim_id, &prepared_sha)
        .await
        .unwrap());

    // A merge-commit request differs from the saved squash + delete_branch —
    // it must not be reported as this request's success.
    let blocked = rpc_json(
        &t.app,
        &cookie,
        r#"{"procedure":"pull.merge","input":{"owner":"noopblock","name":"core","number":1,"method":"merge","delete_branch":false}}"#,
    )
    .await;
    assert_eq!(blocked["ok"], false, "{blocked}");
    assert_eq!(
        blocked["error"]["code"], "pull.merge_in_progress",
        "{blocked}"
    );
    assert!(t
        .db
        .find_pull_merge_publication(&row.id)
        .await
        .unwrap()
        .is_some());

    // The matching request (squash, delete_branch) recovers and finalizes.
    let merged = rpc_json(
        &t.app,
        &cookie,
        r#"{"procedure":"pull.merge","input":{"owner":"noopblock","name":"core","number":1,"method":"squash","delete_branch":true}}"#,
    )
    .await;
    assert_eq!(merged["ok"], true, "{merged}");
    assert_eq!(merged["data"]["pull"]["state"], "merged");
}

/// Recovery must propagate a publish failure for a no-op candidate instead
/// of reading the unchanged base as success — the retained claim then
/// retries cleanly once the backend recovers.
#[tokio::test]
async fn noop_recovery_propagates_publish_error_and_retries() {
    let t = test_app().await;
    let (cookie, uid) = seed(&t, "nooprecovery@ex.com", "nooprecovery", "core").await;
    open_pr(&t, &cookie, "nooprecovery", "core").await;
    let repository_id = repo_id(&t, &uid, "core").await;
    let row =
        t.db.find_pull_by_repo_number(&repository_id, 1)
            .await
            .unwrap()
            .unwrap();
    let bare = t.bare("nooprecovery", "core");
    // Real no-op: fast-forward main onto the feature tip so the head is
    // already contained, then prepare an actual merge-commit candidate —
    // preparation must return the unchanged base sha.
    let feature_sha = row.head_sha.clone();
    t.git
        .update_ref(&bare, "refs/heads/main", &feature_sha)
        .await
        .unwrap();
    let base_sha = t.git.rev_parse(&bare, "main").await.unwrap();
    let claim_id = uuid::Uuid::new_v4().to_string();
    let prepared_sha = t
        .git
        .prepare_merge_at_base(
            &bare,
            "main",
            &base_sha,
            &row.head_sha,
            "Merge pull request",
            "merge",
            &claim_id,
        )
        .await
        .unwrap();
    assert_eq!(prepared_sha, base_sha, "contained head prepares a no-op");
    let scope = oxidean_api::merge_queue::QueueScope {
        owner: "nooprecovery".into(),
        name: "core".into(),
        default_branch: "main".into(),
        repo_id: repository_id.clone(),
        description: String::new(),
    };
    let actor = oxidean_api::pull::merge_exec::MergeActor {
        id: &uid,
        login: "nooprecovery",
    };
    let publication = oxidean_api::pull::merge_exec::pending_publication(
        &row,
        &scope,
        oxidean_api::pull::merge_exec::PendingPublicationOptions {
            claim_id: &claim_id,
            method: oxidean_core::MergeMethod::Squash,
            base_sha: &base_sha,
            commit_title: None,
            commit_message: None,
            delete_branch: false,
            auto_merge: false,
            actor: &actor,
        },
    );
    assert!(t
        .db
        .claim_pull_merge_with_publication(
            &row.id,
            &row.head_sha,
            &row.base_ref,
            None,
            None,
            &publication,
        )
        .await
        .unwrap());
    assert!(t
        .db
        .set_pull_merge_publication_sha(&row.id, &claim_id, &prepared_sha)
        .await
        .unwrap());

    let git = Arc::new(support::git_backend::PassThroughGit::new(Arc::new(
        CliGitBackend::new(),
    )));
    git.fail_noop_publishes
        .store(true, std::sync::atomic::Ordering::Relaxed);
    let deps = oxidean_api::merge_queue::MqDeps {
        db: t.db.clone(),
        git: git.clone(),
        repos_dir: t.repos_dir.clone(),
        pages_dir: t._dir.path().join("pages"),
        env_name: "development".into(),
        job_token_actor: false,
        actions_enabled: true,
    };

    let err = oxidean_api::pull::merge_exec::recover_pending_publication(&deps, &scope, &row)
        .await
        .unwrap_err();
    assert_eq!(err.code, "pull.merge_failed");
    // The claim is retained — the pull must not finalize as merged.
    assert!(t
        .db
        .find_pull_merge_publication(&row.id)
        .await
        .unwrap()
        .is_some());
    assert_eq!(
        t.db.find_pull_by_id(&row.id).await.unwrap().unwrap().state,
        "open"
    );

    // Once the publish failure clears, recovery completes the no-op merge.
    git.fail_noop_publishes
        .store(false, std::sync::atomic::Ordering::Relaxed);
    let sha = oxidean_api::pull::merge_exec::recover_pending_publication(&deps, &scope, &row)
        .await
        .unwrap();
    assert_eq!(sha.as_deref(), Some(base_sha.as_str()));
    assert_eq!(
        t.db.find_pull_by_id(&row.id).await.unwrap().unwrap().state,
        "merged"
    );
}

/// Branch-protection writes serialize with the merge-publication flock:
/// a `branchProtection.create` cannot commit while a publisher holds the
/// repo's publication lock, so the publisher's under-lock gate re-read is
/// authoritative.
#[tokio::test]
async fn branch_protection_write_waits_for_merge_publication_lock() {
    let t = test_app().await;
    let (cookie, uid) = seed(&t, "protlock@ex.com", "protlock", "core").await;
    let _pr = open_pr(&t, &cookie, "protlock", "core").await;
    // The fence is keyed by repository id, matching every publisher.
    let fence = oxidean_api::git::merge_publication_fence_dir(
        &t.repos_dir,
        &repo_id(&t, &uid, "core").await,
    );
    let publication_lock = t.git.lock_merge_publications(&fence).await.unwrap();

    let app = t.app.clone();
    let cookie = cookie.clone();
    let body = r#"{"procedure":"repo.branchProtection.create","input":{"owner":"protlock","name":"core","pattern":"main","required_merge_queue":true}}"#
        .to_string();
    let handle =
        tokio::spawn(async move { app.oneshot(rpc_req_cookie(&body, &cookie)).await.unwrap() });

    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    assert!(
        !handle.is_finished(),
        "protection write must wait for the publication lock"
    );
    let rules =
        t.db.list_branch_protection_rules(&repo_id(&t, &uid, "core").await)
            .await
            .unwrap();
    assert!(rules.is_empty(), "rule must not commit while locked");

    drop(publication_lock);
    let response = handle.await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(json["ok"], true, "{json}");
}

/// The no-update push fallback must resolve the exact source branch: a PR
/// head literally named `refs/heads/topic` lives at
/// `refs/heads/refs/heads/topic` and must not be shadowed by a sibling
/// `topic` branch sitting at the stored sha.
#[tokio::test]
async fn push_fallback_resolves_refs_heads_named_head_branch() {
    let t = test_app().await;
    let (_cookie, uid) = seed(&t, "pushfallback@ex.com", "pushfallback", "core").await;
    let repository_id = repo_id(&t, &uid, "core").await;
    let bare = t.bare("pushfallback", "core");
    let base_sha = t.git.rev_parse(&bare, "main").await.unwrap();
    // Head branch literally named `refs/heads/topic` plus a `topic`
    // sibling pinned at the same sha — the shadow the loose resolver hit.
    t.git
        .branch_create(&bare, "refs/heads/topic", "feature")
        .await
        .unwrap();
    t.git
        .branch_create(&bare, "topic", "feature")
        .await
        .unwrap();
    let stored_sha = t
        .git
        .rev_parse(&bare, "refs/heads/refs/heads/topic")
        .await
        .unwrap();
    t.db.insert_pull(
        "pr-refs-heads",
        &repository_id,
        1,
        "refs/heads head",
        "",
        &uid,
        "main",
        &base_sha,
        &repository_id,
        "refs/heads/topic",
        &stored_sha,
        false,
    )
    .await
    .unwrap();
    // Advance only the `refs/heads/topic` branch — `topic` stays at the
    // stored sha, so a resolver that reads `refs/heads/topic` sees no move.
    t.git
        .commit_files(
            &bare,
            "refs/heads/topic",
            "refs/heads/topic",
            "head move",
            &[FileChange::Upsert {
                path: "moved.txt".into(),
                content: b"moved\n".to_vec(),
            }],
            "T",
            "t@t",
            None,
            "admin",
        )
        .await
        .unwrap();
    let live_sha = t
        .git
        .rev_parse(&bare, "refs/heads/refs/heads/topic")
        .await
        .unwrap();
    assert_ne!(live_sha, stored_sha);

    oxidean_api::pull::synchronize_after_push(
        &t.db,
        &t.repos_dir,
        &repository_id,
        "pushfallback",
        "core",
        "pushfallback",
        &uid,
        &[],
        "development",
        false,
    )
    .await;

    let pull =
        t.db.find_pull_by_repo_number(&repository_id, 1)
            .await
            .unwrap()
            .unwrap();
    assert_eq!(pull.head_sha, live_sha);
}

/// A protection change between the caller's gate evaluation and the
/// publication push must not be bypassed: the under-lock re-check
/// re-evaluates the full gate, so a newly required review blocks the
/// publish and the claim stays for recovery.
#[tokio::test]
async fn publication_rechecks_full_gate_under_lock() {
    let t = test_app().await;
    let (cookie, uid) = seed(&t, "gatedrift@ex.com", "gatedrift", "core").await;
    open_pr(&t, &cookie, "gatedrift", "core").await;
    let repository_id = repo_id(&t, &uid, "core").await;
    let row =
        t.db.find_pull_by_repo_number(&repository_id, 1)
            .await
            .unwrap()
            .unwrap();
    let bare = t.bare("gatedrift", "core");
    let base_sha = t.git.rev_parse(&bare, "main").await.unwrap();
    let scope = oxidean_api::merge_queue::QueueScope {
        owner: "gatedrift".into(),
        name: "core".into(),
        default_branch: "main".into(),
        repo_id: repository_id.clone(),
        description: String::new(),
    };
    let claim_id = uuid::Uuid::new_v4().to_string();
    let merge_sha = t
        .git
        .prepare_merge_at_base(
            &bare,
            "main",
            &base_sha,
            &row.head_sha,
            "Squash pull",
            "squash",
            &claim_id,
        )
        .await
        .unwrap();
    let actor = oxidean_api::pull::merge_exec::MergeActor {
        id: &uid,
        login: "gatedrift",
    };
    let publication = oxidean_api::pull::merge_exec::pending_publication(
        &row,
        &scope,
        oxidean_api::pull::merge_exec::PendingPublicationOptions {
            claim_id: &claim_id,
            method: oxidean_core::MergeMethod::Squash,
            base_sha: &base_sha,
            commit_title: None,
            commit_message: None,
            delete_branch: false,
            auto_merge: false,
            actor: &actor,
        },
    );
    assert!(t
        .db
        .claim_pull_merge_with_publication(
            &row.id,
            &row.head_sha,
            &row.base_ref,
            None,
            None,
            &publication,
        )
        .await
        .unwrap());
    assert!(t
        .db
        .set_pull_merge_publication_sha(&row.id, &claim_id, &merge_sha)
        .await
        .unwrap());
    let saved =
        t.db.find_pull_merge_publication(&row.id)
            .await
            .unwrap()
            .unwrap();
    let deps = oxidean_api::merge_queue::MqDeps {
        db: t.db.clone(),
        git: Arc::new(CliGitBackend::new()),
        repos_dir: t.repos_dir.clone(),
        pages_dir: t._dir.path().join("pages"),
        env_name: "development".into(),
        job_token_actor: false,
        actions_enabled: true,
    };

    // Drift: an admin requires an approval after the preflight gate ran.
    let rule = rpc_json(
        &t.app,
        &cookie,
        r#"{"procedure":"repo.branchProtection.create","input":{"owner":"gatedrift","name":"core","pattern":"main","require_reviews":true,"required_approving_review_count":1,"enforce_admins":true}}"#,
    )
    .await;
    assert_eq!(rule["ok"], true, "{rule}");

    let err = oxidean_api::pull::merge_exec::publish_saved_merge_if_claimed(&deps, &scope, &saved)
        .await
        .unwrap_err();
    assert_eq!(err.code, "pull.merge_blocked");
    assert_eq!(t.git.rev_parse(&bare, "main").await.unwrap(), base_sha);
    assert!(t
        .db
        .find_pull_merge_publication(&row.id)
        .await
        .unwrap()
        .is_some());

    // Reverting the rule lets the same saved publication publish.
    let rule_id = rule["data"]["id"].as_str().unwrap().to_string();
    let del = rpc_json(
        &t.app,
        &cookie,
        &format!(
            r#"{{"procedure":"repo.branchProtection.delete","input":{{"owner":"gatedrift","name":"core","id":"{rule_id}"}}}}"#
        ),
    )
    .await;
    assert_eq!(del["ok"], true, "{del}");
    oxidean_api::pull::merge_exec::publish_saved_merge_if_claimed(&deps, &scope, &saved)
        .await
        .unwrap();
    assert_eq!(t.git.rev_parse(&bare, "main").await.unwrap(), merge_sha);
}

/// Executor-level coverage for gate drift: `execute` surfaces the blocked
/// publication's specific gate error, releases the claim so the pull is
/// not wedged, and leaves the base untouched.
#[tokio::test]
async fn execute_reports_gate_drift_and_releases_claim() {
    let t = test_app().await;
    let (cookie, uid) = seed(&t, "execdrift@ex.com", "execdrift", "core").await;
    open_pr(&t, &cookie, "execdrift", "core").await;
    let repository_id = repo_id(&t, &uid, "core").await;
    let row =
        t.db.find_pull_by_repo_number(&repository_id, 1)
            .await
            .unwrap()
            .unwrap();
    let bare = t.bare("execdrift", "core");
    let base_sha = t.git.rev_parse(&bare, "main").await.unwrap();
    let scope = oxidean_api::merge_queue::QueueScope {
        owner: "execdrift".into(),
        name: "core".into(),
        default_branch: "main".into(),
        repo_id: repository_id.clone(),
        description: String::new(),
    };
    let deps = oxidean_api::merge_queue::MqDeps {
        db: t.db.clone(),
        git: Arc::new(CliGitBackend::new()),
        repos_dir: t.repos_dir.clone(),
        pages_dir: t._dir.path().join("pages"),
        env_name: "development".into(),
        job_token_actor: false,
        actions_enabled: true,
    };
    let actor = oxidean_api::pull::merge_exec::MergeActor {
        id: &uid,
        login: "execdrift",
    };
    // Drift lands after any caller preflight: an admin-required review.
    let rule = rpc_json(
        &t.app,
        &cookie,
        r#"{"procedure":"repo.branchProtection.create","input":{"owner":"execdrift","name":"core","pattern":"main","require_reviews":true,"required_approving_review_count":1,"enforce_admins":true}}"#,
    )
    .await;
    assert_eq!(rule["ok"], true, "{rule}");

    let err = oxidean_api::pull::merge_exec::execute(
        &deps,
        &scope,
        &row,
        oxidean_api::pull::merge_exec::MergeOptions {
            method: oxidean_core::MergeMethod::Squash,
            expected_base_sha: None,
            expected_auto_merge_method: None,
            expected_auto_merge_set_by: None,
            merge_claim: None,
            commit_title: None,
            commit_message: None,
            delete_branch: false,
        },
        &actor,
    )
    .await
    .unwrap_err();
    // The under-fence gate re-check rejects before any push runs, so the
    // specific gate code surfaces instead of a generic merge_failed.
    assert_eq!(err.code, "pull.merge_blocked");
    assert_eq!(t.git.rev_parse(&bare, "main").await.unwrap(), base_sha);
    let after = t.db.find_pull_by_id(&row.id).await.unwrap().unwrap();
    assert_eq!(after.state, "open");
    assert!(
        t.db.find_pull_merge_publication(&row.id)
            .await
            .unwrap()
            .is_none(),
        "a definitively rejected publication releases its claim"
    );
    assert!(t
        .db
        .claim_pull_merge(
            &row.id,
            &row.head_sha,
            &row.base_ref,
            None,
            None,
            "post-drift"
        )
        .await
        .unwrap());
}
