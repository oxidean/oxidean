//! Checks domain: the public Checks RPC surface — suites, runs,
//! annotations, `on: check_run`/`on: check_suite` triggers, webhook
//! fan-out, the Actions-job → check-run projection, branch-protection
//! context folding, and GITHUB_TOKEN non-recursion.

mod support;

use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use oxidean_api::email::{EmailSender, LogSink};
use oxidean_api::{build_cors, router_with_state, AppState};
use oxidean_db::Database;
use oxidean_git::{CliGitBackend, GitBackend};
use tower::ServiceExt;

async fn test_app(db: Database, repos_dir: std::path::PathBuf) -> axum::Router {
    let state = AppState::new(db, Arc::new(LogSink) as Arc<dyn EmailSender>, "development")
        .with_repos_dir(repos_dir);
    let cors = build_cors("development", None).expect("cors");
    router_with_state(state, cors)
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

fn rpc_req_with_cookie(body: &str, cookie: &str) -> Request<Body> {
    Request::builder()
        .method("POST")
        .uri("/api/rpc")
        .header("content-type", "application/json")
        .header("Oxidean-RPC-Version", "1")
        .header("cookie", cookie)
        .body(Body::from(body.to_owned()))
        .unwrap()
}

fn session_cookie_from_response(res: &axum::http::Response<Body>) -> String {
    let set_cookie = res
        .headers()
        .get("set-cookie")
        .expect("Set-Cookie")
        .to_str()
        .unwrap();
    set_cookie.split(';').next().unwrap().trim().to_string()
}

async fn signup_and_login(
    app: &axum::Router,
    email: &str,
    username: &str,
) -> (String, serde_json::Value) {
    let signup_body = format!(
        r#"{{"procedure":"auth.signup","input":{{"email":"{email}","username":"{username}","password":"password1"}}}}"#
    );
    let signup = app.clone().oneshot(rpc_req(&signup_body)).await.unwrap();
    assert_eq!(signup.status(), StatusCode::OK);
    let _ = signup.into_body().collect().await;

    let login_body = format!(
        r#"{{"procedure":"auth.login","input":{{"identifier":"{email}","password":"password1","remember_me":false}}}}"#
    );
    let login = app.clone().oneshot(rpc_req(&login_body)).await.unwrap();
    assert_eq!(login.status(), StatusCode::OK);
    let cookie = session_cookie_from_response(&login);
    let bytes = login.into_body().collect().await.unwrap().to_bytes();
    let v: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    (cookie, v)
}

async fn verify_user(db: &Database, user_id: &str) {
    let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    db.set_email_verified_at(user_id, &now)
        .await
        .expect("verify");
}

async fn rpc_json(app: &axum::Router, cookie: &str, body: &str) -> serde_json::Value {
    let res = app
        .clone()
        .oneshot(rpc_req_with_cookie(body, cookie))
        .await
        .unwrap();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&bytes).unwrap()
}

async fn create_repo(app: &axum::Router, cookie: &str, name: &str, visibility: &str) {
    let body = format!(
        r#"{{"procedure":"repo.create","input":{{"name":"{name}","visibility":"{visibility}","description":""}}}}"#
    );
    let res = app
        .clone()
        .oneshot(rpc_req_with_cookie(&body, cookie))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let v: serde_json::Value =
        serde_json::from_slice(&res.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(v["ok"], true, "repo.create — {v}");
}

/// Seed `{repos_dir}/{owner}/{name}.git` with a root commit on `main`.
async fn seed_repo_git(
    repos_dir: &std::path::Path,
    owner: &str,
    name: &str,
    files: &[(&str, &[u8])],
) -> (CliGitBackend, std::path::PathBuf, String) {
    let bare = repos_dir.join(owner).join(format!("{name}.git"));
    let git = CliGitBackend::new();
    git.init_bare(&bare, "main").await.expect("init bare");
    let owned: Vec<(String, Vec<u8>)> = files
        .iter()
        .map(|(p, c)| ((*p).to_string(), c.to_vec()))
        .collect();
    git.seed_commit(&bare, "main", "seed", &owned)
        .await
        .expect("seed commit");
    let tip = git.rev_parse(&bare, "refs/heads/main").await.expect("tip");
    (git, bare, tip)
}

async fn run_count(db: &Database, repo_id: &str) -> usize {
    db.list_action_runs_for_repo(repo_id, &Default::default(), 100, 0)
        .await
        .unwrap()
        .len()
}

/// Suite/run CRUD, annotations, filters, validation, ACL + isolation.
#[tokio::test]
async fn check_crud_annotations_and_acl() {
    let dir = tempfile::tempdir().expect("tempdir");
    let repos_dir = dir.path().join("repos");
    let url = format!("sqlite:{}", dir.path().join("chk_crud.db").display());
    let db = Database::connect(&url).await.expect("connect");
    db.migrate().await.expect("migrate");
    support::unlock_signup(&db).await;
    let app = test_app(db.clone(), repos_dir.clone()).await;

    let (cookie, login_v) = signup_and_login(&app, "chk1@ex.com", "chk1").await;
    verify_user(&db, login_v["data"]["id"].as_str().unwrap()).await;
    create_repo(&app, &cookie, "demo", "public").await;
    create_repo(&app, &cookie, "other", "public").await;
    let (_git, _bare, tip) = seed_repo_git(
        &repos_dir,
        "chk1",
        "demo",
        &[("README.md", b"hi".as_slice())],
    )
    .await;

    // check.suites.create — `api` app label, requested event fires.
    let suite = rpc_json(
        &app,
        &cookie,
        &format!(
            r#"{{"procedure":"check.suites.create","input":{{"owner":"chk1","name":"demo","head_sha":"{tip}"}}}}"#
        ),
    )
    .await;
    assert_eq!(suite["ok"], true, "check.suites.create — {suite}");
    assert_eq!(suite["data"]["app"], "api");
    assert_eq!(suite["data"]["status"], "queued");
    assert!(suite["data"]["run_id"].is_null());
    let suite_id = suite["data"]["id"].as_str().unwrap().to_string();

    // check.runs.create — auto-suite when none supplied? GitHub creates the
    // run under the app's suite for the commit; our explicit suite still
    // lists it once the run lands under the shared `api` suite.
    let run = rpc_json(
        &app,
        &cookie,
        &format!(
            r#"{{"procedure":"check.runs.create","input":{{"owner":"chk1","name":"demo","check_name":"ci/test","head_sha":"{tip}","external_id":"ext-1","details_url":"https://ci.example/1","output":{{"title":"t","summary":"s","annotations":[{{"path":"src/lib.rs","start_line":3,"end_line":4,"annotation_level":"warning","message":"watch it","title":"lint"}}]}}}}}}"#
        ),
    )
    .await;
    assert_eq!(run["ok"], true, "check.runs.create — {run}");
    assert_eq!(run["data"]["name"], "ci/test");
    assert_eq!(run["data"]["status"], "queued");
    assert_eq!(run["data"]["app"], "api");
    assert_eq!(run["data"]["output"]["annotations_count"], 1);
    let run_id = run["data"]["id"].as_str().unwrap().to_string();
    // Auto-suite shares the (repo, sha) `api` suite — same row as the
    // explicit create above.
    assert_eq!(run["data"]["check_suite_id"], suite_id);

    // annotations.list — the stored row round-trips.
    let ann = rpc_json(
        &app,
        &cookie,
        &format!(
            r#"{{"procedure":"check.annotations.list","input":{{"owner":"chk1","name":"demo","check_run_id":"{run_id}"}}}}"#
        ),
    )
    .await;
    assert_eq!(ann["ok"], true, "{ann}");
    let anns = ann["data"]["annotations"].as_array().unwrap();
    assert_eq!(anns.len(), 1);
    assert_eq!(anns[0]["path"], "src/lib.rs");
    assert_eq!(anns[0]["annotation_level"], "warning");
    assert_eq!(anns[0]["start_line"], 3);

    // Validation — completed requires conclusion; bad conclusion rejected;
    // conclusion without completed rejected.
    let bad = rpc_json(
        &app,
        &cookie,
        &format!(
            r#"{{"procedure":"check.runs.update","input":{{"owner":"chk1","name":"demo","id":"{run_id}","status":"completed"}}}}"#
        ),
    )
    .await;
    assert_eq!(bad["ok"], false);
    assert_eq!(bad["error"]["code"], "rpc.bad_input");
    let bad2 = rpc_json(
        &app,
        &cookie,
        &format!(
            r#"{{"procedure":"check.runs.update","input":{{"owner":"chk1","name":"demo","id":"{run_id}","conclusion":"bogus"}}}}"#
        ),
    )
    .await;
    assert_eq!(bad2["ok"], false);
    assert_eq!(bad2["error"]["code"], "rpc.bad_input");

    // update → in_progress + output fields, then completed+success.
    let upd = rpc_json(
        &app,
        &cookie,
        &format!(
            r#"{{"procedure":"check.runs.update","input":{{"owner":"chk1","name":"demo","id":"{run_id}","status":"in_progress","started_at":"2026-02-01T00:00:00Z"}}}}"#
        ),
    )
    .await;
    assert_eq!(upd["ok"], true, "{upd}");
    assert_eq!(upd["data"]["status"], "in_progress");
    assert_eq!(upd["data"]["started_at"], "2026-02-01T00:00:00Z");
    let done = rpc_json(
        &app,
        &cookie,
        &format!(
            r#"{{"procedure":"check.runs.update","input":{{"owner":"chk1","name":"demo","id":"{run_id}","status":"completed","conclusion":"success","completed_at":"2026-02-01T00:05:00Z","output":{{"summary":"all green"}}}}}}"#
        ),
    )
    .await;
    assert_eq!(done["ok"], true, "{done}");
    assert_eq!(done["data"]["conclusion"], "success");
    assert_eq!(done["data"]["output"]["summary"], "all green");

    // Suite rolled up completed+success.
    let suite2 = rpc_json(
        &app,
        &cookie,
        &format!(
            r#"{{"procedure":"check.suites.get","input":{{"owner":"chk1","name":"demo","id":"{suite_id}"}}}}"#
        ),
    )
    .await;
    assert_eq!(suite2["data"]["status"], "completed");
    assert_eq!(suite2["data"]["conclusion"], "success");
    assert_eq!(suite2["data"]["check_runs_count"], 1);

    // listForRef — ref resolves, `check_name`/`conclusion` filter.
    let lfr = rpc_json(
        &app,
        &cookie,
        r#"{"procedure":"check.runs.listForRef","input":{"owner":"chk1","name":"demo","ref":"main","check_name":"ci/test","conclusion":"success"}}"#,
    )
    .await;
    assert_eq!(lfr["ok"], true, "{lfr}");
    assert_eq!(lfr["data"]["check_runs"].as_array().unwrap().len(), 1);
    let lfr_none = rpc_json(
        &app,
        &cookie,
        r#"{"procedure":"check.runs.listForRef","input":{"owner":"chk1","name":"demo","ref":"main","check_name":"other"}}"#,
    )
    .await;
    assert_eq!(lfr_none["data"]["check_runs"].as_array().unwrap().len(), 0);

    // listForSuite — `status` filter.
    let lfs = rpc_json(
        &app,
        &cookie,
        &format!(
            r#"{{"procedure":"check.runs.listForSuite","input":{{"owner":"chk1","name":"demo","suite_id":"{suite_id}","status":"completed"}}}}"#
        ),
    )
    .await;
    assert_eq!(lfs["data"]["check_runs"].as_array().unwrap().len(), 1);

    // rerequest — emits the event; state unchanged.
    let rr = rpc_json(
        &app,
        &cookie,
        &format!(
            r#"{{"procedure":"check.runs.rerequest","input":{{"owner":"chk1","name":"demo","id":"{run_id}"}}}}"#
        ),
    )
    .await;
    assert_eq!(rr["ok"], true, "{rr}");
    assert_eq!(rr["data"]["status"], "completed");

    // Isolation — cross-repo id → not_found; unknown ref → ref_not_found.
    let cross = rpc_json(
        &app,
        &cookie,
        &format!(
            r#"{{"procedure":"check.runs.get","input":{{"owner":"chk1","name":"other","id":"{run_id}"}}}}"#
        ),
    )
    .await;
    assert_eq!(cross["ok"], false);
    assert_eq!(cross["error"]["code"], "check.run_not_found");
    let badref = rpc_json(
        &app,
        &cookie,
        r#"{"procedure":"check.runs.listForRef","input":{"owner":"chk1","name":"demo","ref":"refs/heads/nowhere"}}"#,
    )
    .await;
    assert_eq!(badref["ok"], false);
    assert_eq!(badref["error"]["code"], "check.ref_not_found");

    // Outsider on a public repo: read ok, write denied.
    let (cookie_b, login_b) = signup_and_login(&app, "out4@ex.com", "out4").await;
    verify_user(&db, login_b["data"]["id"].as_str().unwrap()).await;
    let read = rpc_json(
        &app,
        &cookie_b,
        &format!(
            r#"{{"procedure":"check.runs.get","input":{{"owner":"chk1","name":"demo","id":"{run_id}"}}}}"#
        ),
    )
    .await;
    assert_eq!(read["ok"], true, "{read}");
    let write = rpc_json(
        &app,
        &cookie_b,
        &format!(
            r#"{{"procedure":"check.runs.update","input":{{"owner":"chk1","name":"demo","id":"{run_id}","status":"completed","conclusion":"failure"}}}}"#
        ),
    )
    .await;
    assert_eq!(write["ok"], false);
    assert_eq!(write["error"]["code"], "repo.not_found");
}

/// `on: check_run` / `on: check_suite` triggers + webhook deliveries.
#[tokio::test]
async fn check_events_trigger_runs_and_webhooks() {
    let dir = tempfile::tempdir().expect("tempdir");
    let repos_dir = dir.path().join("repos");
    let url = format!("sqlite:{}", dir.path().join("chk_ev.db").display());
    let db = Database::connect(&url).await.expect("connect");
    db.migrate().await.expect("migrate");
    support::unlock_signup(&db).await;
    let app = test_app(db.clone(), repos_dir.clone()).await;

    let (cookie, login_v) = signup_and_login(&app, "chk2@ex.com", "chk2").await;
    verify_user(&db, login_v["data"]["id"].as_str().unwrap()).await;
    create_repo(&app, &cookie, "demo", "public").await;

    let workflow = br#"
name: CheckTrig
on:
  check_run: {}
  check_suite: {}
jobs:
  d:
    runs-on: ubuntu-latest
    steps:
      - run: echo checks
"#;
    let (_git, _bare, tip) = seed_repo_git(
        &repos_dir,
        "chk2",
        "demo",
        &[
            ("README.md", b"hi".as_slice()),
            (".github/workflows/checks.yml", workflow.as_slice()),
        ],
    )
    .await;

    let hook = rpc_json(
        &app,
        &cookie,
        r#"{"procedure":"webhook.create","input":{"owner":"chk2","name":"demo","url":"http://127.0.0.1:9/hook","secret":"s","events":["check_run","check_suite"]}}"#,
    )
    .await;
    assert_eq!(hook["ok"], true, "{hook}");
    let hook_id = hook["data"]["id"].as_str().unwrap().to_string();

    let repo_id = db
        .find_repository_by_owner_name(login_v["data"]["id"].as_str().unwrap(), "demo")
        .await
        .unwrap()
        .unwrap()
        .id;
    assert_eq!(run_count(&db, &repo_id).await, 0);

    // check.suites.create → `check_suite.requested` webhook + run.
    let suite = rpc_json(
        &app,
        &cookie,
        &format!(
            r#"{{"procedure":"check.suites.create","input":{{"owner":"chk2","name":"demo","head_sha":"{tip}"}}}}"#
        ),
    )
    .await;
    assert_eq!(suite["ok"], true, "{suite}");
    assert_eq!(run_count(&db, &repo_id).await, 1, "on: check_suite run");

    // check.runs.create → `check_run.created` webhook + run.
    let run = rpc_json(
        &app,
        &cookie,
        &format!(
            r#"{{"procedure":"check.runs.create","input":{{"owner":"chk2","name":"demo","check_name":"lint","head_sha":"{tip}","status":"in_progress"}}}}"#
        ),
    )
    .await;
    assert_eq!(run["ok"], true, "{run}");
    let run_id = run["data"]["id"].as_str().unwrap().to_string();
    assert_eq!(run_count(&db, &repo_id).await, 2, "on: check_run run");

    // Completed transition → `check_run.completed` + `check_suite.completed`
    // (suite rollup) — two more runs.
    let done = rpc_json(
        &app,
        &cookie,
        &format!(
            r#"{{"procedure":"check.runs.update","input":{{"owner":"chk2","name":"demo","id":"{run_id}","status":"completed","conclusion":"failure"}}}}"#
        ),
    )
    .await;
    assert_eq!(done["ok"], true, "{done}");
    assert_eq!(
        run_count(&db, &repo_id).await,
        4,
        "completed → check_run + check_suite runs"
    );

    let runs = db
        .list_action_runs_for_repo(&repo_id, &Default::default(), 100, 0)
        .await
        .unwrap();
    assert!(runs.iter().any(|r| r.event == "check_run"));
    assert!(runs.iter().any(|r| r.event == "check_suite"));

    // Deliveries — check_run created + completed, suite requested +
    // completed.
    let deliveries = db.list_webhook_deliveries(&hook_id, 50).await.unwrap();
    let events: Vec<&str> = deliveries.iter().map(|d| d.event.as_str()).collect();
    assert!(events.contains(&"check_run"), "deliveries: {events:?}");
    assert!(events.contains(&"check_suite"), "deliveries: {events:?}");

    // Payload shape — `created` action + GitHub check_run fields. The
    // triggered workflow's own job also projects a `created` run ("d"),
    // so filter to the API-created name.
    let cr_delivery = deliveries
        .iter()
        .find(|d| {
            d.event == "check_run"
                && d.payload_json.contains("\"action\":\"created\"")
                && d.payload_json.contains("\"name\":\"lint\"")
        })
        .expect("check_run created delivery");
    let payload: serde_json::Value =
        serde_json::from_str(&cr_delivery.payload_json).expect("payload json");
    assert_eq!(payload["action"], "created");
    assert_eq!(payload["check_run"]["name"], "lint");
    assert_eq!(payload["check_run"]["status"], "in_progress");
    assert_eq!(payload["check_run"]["app"]["slug"], "api");
    assert_eq!(payload["repository"]["name"], "demo");
    assert_eq!(payload["sender"]["login"], "chk2");

    let cs_delivery = deliveries
        .iter()
        .find(|d| {
            d.event == "check_suite"
                && d.payload_json.contains("\"action\":\"requested\"")
                && d.payload_json.contains("\"slug\":\"api\"")
        })
        .expect("check_suite requested delivery");
    let spayload: serde_json::Value =
        serde_json::from_str(&cs_delivery.payload_json).expect("payload json");
    assert_eq!(spayload["action"], "requested");
    assert_eq!(spayload["check_suite"]["app"]["slug"], "api");
}

/// Actions jobs project check runs/suites — created at emit, completed at
/// the terminal transition, suite rolled up, job annotations folded in.
#[tokio::test]
async fn check_actions_job_projection() {
    let dir = tempfile::tempdir().expect("tempdir");
    let url = format!("sqlite:{}", dir.path().join("chk_proj.db").display());
    let db = Database::connect(&url).await.expect("connect");
    db.migrate().await.expect("migrate");
    support::unlock_signup(&db).await;

    let owner = db
        .create_user(
            "u-chk-p",
            "chkp@example.com",
            "chkp",
            Some("h"),
            "P",
            "",
            None,
            oxidean_core::Role::User,
        )
        .await
        .expect("user");
    let repo = db
        .insert_repository("r-chk-p", &owner.id, "user", "demo", "private", "", "main")
        .await
        .expect("repo");

    let doc = oxidean_api::actions::parse_workflow_yaml(
        br#"
name: S
on: [push]
jobs:
  work:
    runs-on: ubuntu-latest
    steps:
      - run: echo hi
"#,
    )
    .expect("parse");
    let (run_id, job_ids) = oxidean_api::actions::dispatch::enqueue_run(
        &db,
        &repo.id,
        ".github/workflows/ci.yml",
        &doc,
        "push",
        "deadbeef",
        "refs/heads/main",
        Some(&owner.id),
        None,
        None,
        false,
        None,
    )
    .await
    .expect("enqueue");
    assert_eq!(job_ids.len(), 1);

    // enqueue emitted workflow_job(queued) → suite + check run projected.
    let suite = db
        .find_check_suite_for_run(&run_id)
        .await
        .unwrap()
        .expect("suite projected");
    assert_eq!(suite.app, "github-actions");
    assert_eq!(suite.run_id.as_deref(), Some(run_id.as_str()));
    assert_eq!(suite.head_sha, "deadbeef");
    assert_eq!(suite.status, "queued");

    let check = db
        .find_check_run_by_job(&job_ids[0])
        .await
        .unwrap()
        .expect("check run projected");
    assert_eq!(check.check_suite_id, suite.id);
    assert_eq!(check.name, "work");
    assert_eq!(check.status, "queued");
    assert_eq!(check.run_id.as_deref(), Some(run_id.as_str()));

    // Terminal transition → check completed + suite rollup.
    db.update_action_job_status(&job_ids[0], "success")
        .await
        .unwrap();
    oxidean_api::webhook::dispatch::notify_workflow_job(&db, &job_ids[0], "completed").await;

    let check2 = db.find_check_run(&check.id).await.unwrap().unwrap();
    assert_eq!(check2.status, "completed");
    assert_eq!(check2.conclusion.as_deref(), Some("success"));
    let suite2 = db.find_check_suite(&suite.id).await.unwrap().unwrap();
    assert_eq!(suite2.status, "completed");
    assert_eq!(suite2.conclusion.as_deref(), Some("success"));

    // Job annotations surface through check.annotations.list — a stored
    // `action_annotations` row (log-extracted `::error::`) folds in.
    db.insert_action_annotation(&oxidean_db::actions::ActionAnnotationRow {
        id: "ann-1".into(),
        run_id: run_id.clone(),
        job_id: job_ids[0].clone(),
        annotation_level: "error".into(),
        message: "boom".into(),
        path: Some("src/main.rs".into()),
        start_line: Some(10),
        end_line: Some(10),
        start_column: None,
        end_column: None,
        title: Some("compile".into()),
        created_at: "2026-01-01T00:00:00Z".into(),
    })
    .await
    .unwrap();
    let count = oxidean_api::check::annotation_count(&db, &check2).await;
    assert_eq!(count, 1);
}

#[tokio::test]
async fn actions_job_projection_handles_concurrency_attempt_reset_and_delayed_events() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("chk_proj_race.db");
    let url = format!("sqlite:{}", db_path.display());
    let db = Database::connect(&url).await.expect("connect");
    db.migrate().await.expect("migrate");
    support::unlock_signup(&db).await;

    let owner = db
        .create_user(
            "u-chk-race",
            "chkrace@example.com",
            "chkrace",
            Some("h"),
            "Race",
            "",
            None,
            oxidean_core::Role::User,
        )
        .await
        .expect("user");
    let repo = db
        .insert_repository(
            "r-chk-race",
            &owner.id,
            "user",
            "race",
            "private",
            "",
            "main",
        )
        .await
        .expect("repo");
    let workflow = oxidean_api::actions::parse_workflow_yaml(
        br#"
name: Race
on: [push]
jobs:
  work:
    runs-on: ubuntu-latest
    steps:
      - run: echo hi
"#,
    )
    .expect("parse");
    let (run_id, job_ids) = oxidean_api::actions::dispatch::enqueue_run(
        &db,
        &repo.id,
        ".github/workflows/ci.yml",
        &workflow,
        "push",
        "deadbeef",
        "refs/heads/main",
        Some(&owner.id),
        None,
        None,
        false,
        None,
    )
    .await
    .expect("enqueue");
    let job_id = &job_ids[0];

    // Recreate the first-projection race: no check row exists while several
    // queued/in-progress/completed notifications arrive for the same job.
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect(&url)
        .await
        .expect("connect raw sqlite pool");
    sqlx::query("DELETE FROM check_runs WHERE job_id = ?")
        .bind(job_id)
        .execute(&pool)
        .await
        .expect("remove initial projection");

    let mut tasks = tokio::task::JoinSet::new();
    for action in ["queued", "in_progress", "completed"]
        .into_iter()
        .cycle()
        .take(24)
    {
        let db = db.clone();
        let job_id = job_id.clone();
        tasks.spawn(async move {
            if action == "completed" {
                db.update_action_job_status(&job_id, "success")
                    .await
                    .unwrap();
            }
            oxidean_api::webhook::dispatch::notify_workflow_job(&db, &job_id, action).await;
        });
    }
    while let Some(result) = tasks.join_next().await {
        result.expect("projection task");
    }

    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM check_runs WHERE job_id = ?")
        .bind(job_id)
        .fetch_one(&pool)
        .await
        .expect("count projected check runs");
    assert_eq!(
        count, 1,
        "one Actions job must project exactly one check run"
    );
    let suite_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM check_suites WHERE run_id = ?")
        .bind(&run_id)
        .fetch_one(&pool)
        .await
        .expect("count projected check suites");
    assert_eq!(
        suite_count, 1,
        "one Actions run must project one check suite"
    );
    let check = db
        .find_check_run_by_job(job_id)
        .await
        .unwrap()
        .expect("check projection");
    assert_eq!(check.status, "completed");
    assert_eq!(check.conclusion.as_deref(), Some("success"));

    db.requeue_action_run(&run_id, false, None, false)
        .await
        .expect("requeue run");
    let superseded = db
        .list_check_run_gate_rows(&repo.id, "deadbeef", 500)
        .await
        .expect("read check attempt for merge gate");
    assert_eq!(superseded[0].actions_attempt, 1);
    assert_eq!(superseded[0].current_attempt, Some(2));
    oxidean_api::webhook::dispatch::notify_workflow_job(&db, job_id, "queued").await;
    oxidean_api::webhook::dispatch::notify_workflow_job(&db, job_id, "completed").await;
    let reset = db.find_check_run_by_job(job_id).await.unwrap().unwrap();
    assert_eq!(reset.status, "queued");
    assert_eq!(reset.conclusion, None);
    assert_eq!(reset.conclusion, None);
    assert_eq!(reset.actions_attempt, 2);

    let stale_attempt = oxidean_db::checks::NewCheckRun {
        id: "stale-attempt-check",
        repository_id: &repo.id,
        check_suite_id: &reset.check_suite_id,
        name: "work",
        head_sha: "deadbeef",
        status: "completed",
        conclusion: Some("failure"),
        details_url: None,
        external_id: None,
        output_title: None,
        output_summary: None,
        output_text: None,
        job_id: Some(job_id),
        run_id: Some(&run_id),
        creator_id: Some(&owner.id),
        started_at: None,
        completed_at: Some("2026-01-01T00:00:00Z"),
    };
    let rejected = db
        .project_action_check_run(&stale_attempt, 1)
        .await
        .expect("ignore stale attempt projection");
    assert_eq!(rejected.row.status, "queued");
    assert_eq!(rejected.row.actions_attempt, 2);
    assert!(!rejected.completed_transition);

    db.update_action_job_status(job_id, "success")
        .await
        .unwrap();
    oxidean_api::actions::statuses::publish_from_job_update(&db, job_id, "success", None)
        .await
        .expect("publish successful terminal status");
    oxidean_api::webhook::dispatch::notify_workflow_job(&db, job_id, "in_progress").await;
    let terminal = db.find_check_run_by_job(job_id).await.unwrap().unwrap();
    assert_eq!(terminal.status, "completed");
    assert_eq!(terminal.conclusion.as_deref(), Some("success"));

    // Scheduler-resolved failure, cancellation, and skip statuses pass through
    // this publisher too; it must not return before their check projection is
    // persisted for any subsequent merge-gate evaluation.
    for (status, conclusion) in [
        ("failure", "failure"),
        ("cancelled", "cancelled"),
        ("skipped", "skipped"),
    ] {
        db.requeue_action_run(&run_id, false, None, false)
            .await
            .expect("requeue next attempt");
        oxidean_api::webhook::dispatch::notify_workflow_job(&db, job_id, "queued").await;
        db.update_action_job_status(job_id, status)
            .await
            .expect("set terminal job status");
        oxidean_api::actions::statuses::publish_from_job_update(&db, job_id, status, None)
            .await
            .expect("publish terminal status");
        let projected = db.find_check_run_by_job(job_id).await.unwrap().unwrap();
        assert_eq!(projected.status, "completed", "status={status}");
        assert_eq!(
            projected.conclusion.as_deref(),
            Some(conclusion),
            "status={status}"
        );
    }
}

/// A check run satisfies a branch-protection `required_status_contexts`
/// name — merge unblocks without a commit status.
#[tokio::test]
async fn check_run_satisfies_required_context() {
    let dir = tempfile::tempdir().unwrap();
    let repos = dir.path().join("repos");
    let url = format!("sqlite:{}", dir.path().join("chk_bp.db").display());
    let db = Database::connect(&url).await.unwrap();
    db.migrate().await.unwrap();
    support::unlock_signup(&db).await;
    let app = test_app(db.clone(), repos).await;

    let (cookie, login) = signup_and_login(&app, "bpchk@ex.com", "bpchk").await;
    verify_user(&db, login["data"]["id"].as_str().unwrap()).await;
    let create = rpc_json(
        &app,
        &cookie,
        r#"{"procedure":"repo.create","input":{"name":"core","visibility":"public","stack_id":"rust","license_id":"MIT","gitignore_id":"Rust"}}"#,
    )
    .await;
    assert_eq!(create["ok"], true, "{create}");
    let br = rpc_json(
        &app,
        &cookie,
        r#"{"procedure":"repo.branchCreate","input":{"owner":"bpchk","name":"core","branch":"feature","start":"main"}}"#,
    )
    .await;
    assert_eq!(br["ok"], true, "{br}");
    let rule = rpc_json(
        &app,
        &cookie,
        r#"{"procedure":"repo.branchProtection.create","input":{"owner":"bpchk","name":"core","pattern":"main","require_reviews":false,"required_status_contexts":["ci/test"],"enforce_admins":true}}"#,
    )
    .await;
    assert_eq!(rule["ok"], true, "{rule}");

    let pr = rpc_json(
        &app,
        &cookie,
        r#"{"procedure":"pull.create","input":{"owner":"bpchk","name":"core","title":"CI","base_ref":"main","head_ref":"feature"}}"#,
    )
    .await;
    assert_eq!(pr["ok"], true, "{pr}");
    let n = pr["data"]["number"].as_i64().unwrap();
    let head = pr["data"]["head_sha"].as_str().unwrap().to_string();

    let merge = rpc_json(
        &app,
        &cookie,
        &format!(
            r#"{{"procedure":"pull.merge","input":{{"owner":"bpchk","name":"core","number":{n},"method":"merge"}}}}"#
        ),
    )
    .await;
    assert_eq!(merge["ok"], false, "{merge}");
    assert_eq!(merge["error"]["code"], "pull.merge_blocked");

    // A completed+success check run named `ci/test` on the head sha
    // satisfies the required context — no commit status needed.
    let run = rpc_json(
        &app,
        &cookie,
        &format!(
            r#"{{"procedure":"check.runs.create","input":{{"owner":"bpchk","name":"core","check_name":"ci/test","head_sha":"{head}","status":"completed","conclusion":"success"}}}}"#
        ),
    )
    .await;
    assert_eq!(run["ok"], true, "{run}");

    let merge2 = rpc_json(
        &app,
        &cookie,
        &format!(
            r#"{{"procedure":"pull.merge","input":{{"owner":"bpchk","name":"core","number":{n},"method":"merge"}}}}"#
        ),
    )
    .await;
    assert_eq!(merge2["ok"], true, "merge after check run — {merge2}");
}

/// GitHub's GITHUB_TOKEN non-recursion rule: a job-token caller can create
/// check runs, but the `on: check_run` dispatch it causes is suppressed.
#[tokio::test]
async fn check_job_token_does_not_recurse() {
    std::env::set_var("OXIDEAN_ACTIONS_SECRETS_KEY", "chk-jt-test-key");
    let dir = tempfile::tempdir().expect("tempdir");
    let repos_dir = dir.path().join("repos");
    let url = format!("sqlite:{}", dir.path().join("chk_jt.db").display());
    let db = Database::connect(&url).await.expect("connect");
    db.migrate().await.expect("migrate");
    support::unlock_signup(&db).await;
    let app = test_app(db.clone(), repos_dir.clone()).await;

    let owner = db
        .create_user(
            "u-chk-jt",
            "chkjt@example.com",
            "chkjt",
            Some("h"),
            "JT",
            "",
            None,
            oxidean_core::Role::User,
        )
        .await
        .expect("user");
    let repo = db
        .insert_repository("r-chk-jt", &owner.id, "user", "demo", "private", "", "main")
        .await
        .expect("repo");
    db.set_email_verified_at(&owner.id, "2026-01-01T00:00:00Z")
        .await
        .unwrap();

    let (_git, _bare, tip_sha) = seed_repo_git(
        &repos_dir,
        "chkjt",
        "demo",
        &[
            ("README.md", b"hi".as_slice()),
            (
                ".github/workflows/checks.yml",
                br#"
name: CheckTrig
on:
  check_run: {}
jobs:
  d:
    runs-on: ubuntu-latest
    steps:
      - run: echo checks
"#
                .as_slice(),
            ),
        ],
    )
    .await;

    // `checks: write` job → plaintext token for the RPC call.
    let doc = oxidean_api::actions::parse_workflow_yaml(
        br#"
name: S
on: [push]
jobs:
  work:
    runs-on: ubuntu-latest
    permissions:
      contents: read
      checks: write
    steps:
      - run: echo hi
"#,
    )
    .expect("parse");
    let (run_id, job_ids) = oxidean_api::actions::dispatch::enqueue_run(
        &db,
        &repo.id,
        ".github/workflows/ci.yml",
        &doc,
        "push",
        "deadbeef",
        "refs/heads/main",
        Some(&owner.id),
        None,
        None,
        false,
        None,
    )
    .await
    .expect("enqueue");
    let run = db.find_action_run_by_id(&run_id).await.unwrap().unwrap();
    let job = db
        .find_action_job_by_id(&job_ids[0])
        .await
        .unwrap()
        .unwrap();
    let payload_row = db
        .find_action_payload(job.payload_sha.as_deref().unwrap())
        .await
        .unwrap()
        .unwrap();
    let job_payload: serde_json::Value = serde_json::from_str(&payload_row.payload_json).unwrap();
    let requested = oxidean_api::actions::job_tokens::permissions_from_payload(&job_payload);
    let owner_ref = oxidean_api::repo::owner_ref_for_repo(&db, &repo)
        .await
        .unwrap()
        .unwrap();
    let minted = oxidean_api::actions::job_tokens::mint_job_token(
        &db,
        &run,
        &repo,
        &owner_ref,
        &job_ids[0],
        &requested,
    )
    .await
    .unwrap()
    .unwrap();
    let token = minted.plaintext.expect("checks:write injects plaintext");

    // check.runs.create with the job token — the row lands…
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/rpc")
                .header("content-type", "application/json")
                .header("Oxidean-RPC-Version", "1")
                .header("authorization", format!("Bearer {token}"))
                .body(Body::from(format!(
                    r#"{{"procedure":"check.runs.create","input":{{"owner":"chkjt","name":"demo","check_name":"tok","head_sha":"{tip_sha}"}}}}"#
                )))
                .unwrap(),
        )
        .await
        .unwrap();
    let v: serde_json::Value =
        serde_json::from_slice(&res.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(v["ok"], true, "check.runs.create via job token — {v}");

    // …but the `on: check_run` workflow did not enqueue (only the push run
    // that minted the token exists).
    let runs = db
        .list_action_runs_for_repo(&repo.id, &Default::default(), 100, 0)
        .await
        .unwrap();
    assert_eq!(
        runs.len(),
        1,
        "runs: {:?}",
        runs.iter().map(|r| &r.event).collect::<Vec<_>>()
    );
    assert_eq!(runs[0].event, "push");
}

/// GitHub-shaped Checks REST under `/api/v1/repos/{o}/{r}` — create/get/
/// patch/rerequest check runs, suite CRUD + ref listings, annotations.
#[tokio::test]
async fn checks_rest_github_surface() {
    let dir = tempfile::tempdir().unwrap();
    let db = Database::connect(&format!("sqlite:{}", dir.path().join("t.db").display()))
        .await
        .unwrap();
    db.migrate().await.unwrap();
    support::unlock_signup(&db).await;
    let app = test_app(db.clone(), dir.path().join("repos")).await;

    let (cookie, me) = signup_and_login(&app, "chkrest@ex.com", "chkrest").await;
    verify_user(&db, me["data"]["id"].as_str().unwrap()).await;
    create_repo(&app, &cookie, "demo", "public").await;
    let (_git, _bare, tip) = seed_repo_git(
        dir.path().join("repos").as_path(),
        "chkrest",
        "demo",
        &[("a.txt", b"x")],
    )
    .await;

    async fn rest(
        app: &axum::Router,
        method: &str,
        uri: &str,
        cookie: Option<&str>,
        body: Option<serde_json::Value>,
    ) -> (StatusCode, serde_json::Value) {
        let mut b = Request::builder().method(method).uri(uri.to_string());
        if let Some(c) = cookie {
            b = b.header("cookie", c.to_string());
        }
        let req = match body {
            Some(v) => b
                .header("content-type", "application/json")
                .body(Body::from(serde_json::to_vec(&v).unwrap()))
                .unwrap(),
            None => b.body(Body::empty()).unwrap(),
        };
        let res = app.clone().oneshot(req).await.unwrap();
        let status = res.status();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        let v: serde_json::Value =
            serde_json::from_slice(&bytes).unwrap_or(serde_json::json!(null));
        (status, v)
    }

    // POST /check-runs — GitHub `name` field maps to the RPC `check_name`;
    // response carries the flat ids plus nested check_suite/app objects.
    let (status, run) = rest(
        &app,
        "POST",
        "/api/v1/repos/chkrest/demo/check-runs",
        Some(&cookie),
        Some(serde_json::json!({
            "name": "ci/test",
            "head_sha": tip,
            "status": "completed",
            "conclusion": "success",
            "external_id": "ext-rest",
            "output": {
                "title": "t", "summary": "s",
                "annotations": [{
                    "path": "a.txt", "start_line": 1, "end_line": 1,
                    "annotation_level": "warning", "message": "watch it"
                }]
            }
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{run}");
    assert_eq!(run["name"], "ci/test");
    assert_eq!(run["conclusion"], "success");
    let run_id = run["id"].as_str().unwrap().to_string();
    let suite_id = run["check_suite_id"].as_str().unwrap().to_string();
    assert_eq!(run["check_suite"]["id"], suite_id);
    assert!(run["app"]["slug"].as_str().is_some_and(|s| !s.is_empty()));

    // GET /check-runs/{id}
    let (status, got) = rest(
        &app,
        "GET",
        &format!("/api/v1/repos/chkrest/demo/check-runs/{run_id}"),
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{got}");
    assert_eq!(got["id"], run_id);

    // PATCH /check-runs/{id} — `name` renames; explicit null clears.
    let (status, upd) = rest(
        &app,
        "PATCH",
        &format!("/api/v1/repos/chkrest/demo/check-runs/{run_id}"),
        Some(&cookie),
        Some(serde_json::json!({"name": "ci/renamed", "external_id": null})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{upd}");
    assert_eq!(upd["name"], "ci/renamed");
    assert!(upd["external_id"].is_null(), "{upd}");

    // GET …/annotations — bare array like GitHub.
    let (status, ann) = rest(
        &app,
        "GET",
        &format!("/api/v1/repos/chkrest/demo/check-runs/{run_id}/annotations"),
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{ann}");
    let ann = ann.as_array().expect("annotations array");
    assert_eq!(ann.len(), 1);
    assert_eq!(ann[0]["message"], "watch it");

    // GET /commits/{ref}/check-runs → {total_count, check_runs}.
    let (status, list) = rest(
        &app,
        "GET",
        &format!("/api/v1/repos/chkrest/demo/commits/{tip}/check-runs?status=completed"),
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{list}");
    assert_eq!(list["total_count"], 1);
    assert_eq!(list["check_runs"][0]["name"], "ci/renamed");

    // GET /check-suites/{id}/check-runs.
    let (status, list) = rest(
        &app,
        "GET",
        &format!("/api/v1/repos/chkrest/demo/check-suites/{suite_id}/check-runs"),
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{list}");
    assert_eq!(list["total_count"], 1);

    // POST /check-suites + GET it; POST rerequest on both levels → 201.
    let (status, suite) = rest(
        &app,
        "POST",
        "/api/v1/repos/chkrest/demo/check-suites",
        Some(&cookie),
        Some(serde_json::json!({"head_sha": tip})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{suite}");
    let s2 = suite["id"].as_str().unwrap().to_string();

    let (status, got) = rest(
        &app,
        "GET",
        &format!("/api/v1/repos/chkrest/demo/check-suites/{s2}"),
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{got}");
    assert_eq!(got["head_sha"], tip);

    let (status, _) = rest(
        &app,
        "POST",
        &format!("/api/v1/repos/chkrest/demo/check-suites/{s2}/rerequest"),
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);

    let (status, _) = rest(
        &app,
        "POST",
        &format!("/api/v1/repos/chkrest/demo/check-runs/{run_id}/rerequest"),
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);

    // GET /commits/{ref}/check-suites → {total_count, check_suites}.
    let (status, list) = rest(
        &app,
        "GET",
        &format!("/api/v1/repos/chkrest/demo/commits/{tip}/check-suites"),
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{list}");
    assert!(list["total_count"].as_i64().unwrap() >= 2, "{list}");

    // Anonymous read on the public repo → 200 (ACL is read-level).
    let (status, _) = rest(
        &app,
        "GET",
        &format!("/api/v1/repos/chkrest/demo/check-runs/{run_id}"),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // Unauthenticated write → 401/403, unknown run → 404.
    let (status, _) = rest(
        &app,
        "POST",
        "/api/v1/repos/chkrest/demo/check-runs",
        None,
        Some(serde_json::json!({"name": "x", "head_sha": tip})),
    )
    .await;
    assert!(
        matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN),
        "{status}"
    );
    let (status, _) = rest(
        &app,
        "GET",
        "/api/v1/repos/chkrest/demo/check-runs/nope",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}
