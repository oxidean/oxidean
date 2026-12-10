//! REST facade over the typed RPC domain (API-01).
//!
//! `/api/v1/**` is a companion surface to `POST /api/rpc` — every REST route
//! translates its path/query/body into the matching RPC procedure's input and
//! runs through `dispatch`, so ACLs, PAT scope gates (`authorize_rpc`),
//! the bootstrap lock, and notification/webhook side effects all behave
//! exactly as they do for RPC callers. No business logic is duplicated here.
//!
//! Response conventions differ from the RPC envelope:
//! - Success → the procedure's `data` payload directly (no `{ok,data}` wrap).
//!   `POST` create endpoints return 201.
//! - Failure → the `AppError` object (`{code, message, data?}`) with a mapped
//!   HTTP status (see `status_for_error`).
//!
//! Auth: the `oxidean_session` cookie wins; `Authorization: Bearer <pat>`
//! applies when no cookie is present — same as `/api/rpc` (API-02).

pub mod action_downloads;
mod actions;
mod admin;
mod checks;
pub mod github;
mod issues;
pub mod openapi;
mod orgs;
mod packages;
mod pages;
mod projects;
mod pulls;
mod releases;
mod repos;
pub mod spec;
mod statuses;
mod users;
mod wiki;

use axum::extract::State;
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use oxidean_core::{AppError, HealthResponse, RpcRequest, RpcResponse};
use schemars::SchemaGenerator;
use serde_json::{Map, Value};

use oxidean_api_core::app::{build_rpc_ctx, edge_credential, AppState};
use oxidean_api_core::pat::bearer::BearerRejection;
use oxidean_api_core::rpc::{self, RpcCtx};

use self::spec::{RespSpec, RouteDef};

pub use action_downloads::{authorize_read, lookup_repo, RepoLookup};

/// `/api/v1` route group — mounted in `app::router_with_state`, built from the
/// same `RouteDef` table that generates `openapi.json` (single source). When
/// `OXIDEAN_ACTIONS_REST_SHIM` is on (default) the GitHub-compat layer merges
/// meta routes (`/`, `/rate_limit`, `/zen`, `/_compat/stats`), rewrites
/// `per_page`/`page` pagination into `limit`/`offset`, and renders GitHub-exact
/// response envelopes (issue #160).
pub fn router() -> Router<AppState> {
    let router = spec::router_from_defs().merge(openapi::router());
    if oxidean_api_core::app::env_rest_shim_enabled() {
        router
            .merge(github::compat_router())
            .layer(axum::middleware::from_fn(github::githubify))
            .layer(axum::middleware::from_fn(github::compat_responses))
    } else {
        router
    }
}

/// Meta routes owned by `rest::mod` — just health for now.
const META_ROUTES: &[RouteDef] = &[RouteDef {
    method: "GET",
    path: "/health",
    tags: &["meta"],
    operation_id: "getHealth",
    summary: "Instance health/version (system.health)",
    procedure: "system.health",
    ok: StatusCode::OK,
    anonymous: true,
    path_fields: &[],
    query: None,
    body: None,
    response: Some(RespSpec::Schema(
        SchemaGenerator::subschema_for::<HealthResponse>,
    )),
    mount: || get(health),
}];

/// Instance health/version — thin alias over `system.health`.
async fn health(State(state): State<AppState>, headers: HeaderMap) -> Response {
    call(
        &state,
        &headers,
        "system.health",
        Value::Object(Map::new()),
        StatusCode::OK,
    )
    .await
}

/// Bearer auth failures surface as REST errors (401 + `WWW-Authenticate`, or
/// 429 + `Retry-After`) — same contract as the RPC edge, different body shape.
fn bearer_rejection_response(rejection: BearerRejection) -> Response {
    let status = rejection.status();
    let mut res = (status, Json(rejection.error)).into_response();
    if status == StatusCode::UNAUTHORIZED {
        if let Ok(v) = HeaderValue::from_str(r#"Bearer realm="Oxidean REST API""#) {
            res.headers_mut().insert(header::WWW_AUTHENTICATE, v);
        }
    }
    if let Some(secs) = rejection.retry_after {
        if let Ok(v) = HeaderValue::from_str(&secs.to_string()) {
            res.headers_mut().insert(header::RETRY_AFTER, v);
        }
    }
    res
}

#[allow(clippy::result_large_err)]
/// Resolve the edge credential (session cookie or PAT Bearer) into an `RpcCtx`
/// — identical to the `/api/rpc` HTTP edge.
async fn ctx_for(state: &AppState, headers: &HeaderMap) -> Result<RpcCtx, Response> {
    build_rpc_ctx(
        state,
        edge_credential(headers),
        rpc::ClientMeta::from_headers(headers),
        oxidean_api_core::app::two_factor_id_from_headers(headers),
    )
    .await
    .map_err(bearer_rejection_response)
}

/// Run one RPC procedure and render the REST response. Under the compat flag
/// (`AppState::rest_shim_enabled`) the response goes through `github::`
/// shaping — GitHub envelopes, `Link`/`ETag`/`X-RateLimit-*` headers — and the
/// observed-vs-covered counter records the procedure.
async fn call(
    state: &AppState,
    headers: &HeaderMap,
    procedure: &str,
    input: Value,
    ok_status: StatusCode,
) -> Response {
    let mut ctx = match ctx_for(state, headers).await {
        Ok(ctx) => ctx,
        Err(res) => return res,
    };
    let shim = state.rest_shim_enabled;
    if shim {
        github::record_observed(procedure, true);
    }
    let resp = dispatch(&mut ctx, procedure, input.clone()).await;
    if shim {
        return github::respond_compat(resp, ok_status, procedure, &input, headers);
    }
    respond(resp, ok_status)
}

/// `call` variant that transforms the success payload before responding
/// (e.g. filtering `repo.refs` down to branches only).
async fn call_map<F>(
    state: &AppState,
    headers: &HeaderMap,
    procedure: &str,
    input: Value,
    ok_status: StatusCode,
    f: F,
) -> Response
where
    F: FnOnce(Value) -> Value,
{
    let mut ctx = match ctx_for(state, headers).await {
        Ok(ctx) => ctx,
        Err(res) => return res,
    };
    let shim = state.rest_shim_enabled;
    if shim {
        github::record_observed(procedure, true);
    }
    let resp = dispatch(&mut ctx, procedure, input.clone()).await;
    if shim {
        return github::respond_compat_map(resp, ok_status, procedure, &input, headers, f);
    }
    match resp {
        RpcResponse::Ok { data, .. } => (ok_status, Json(f(data))).into_response(),
        RpcResponse::Err { error, .. } => (status_for_error(&error), Json(error)).into_response(),
    }
}

async fn dispatch(ctx: &mut RpcCtx, procedure: &str, input: Value) -> RpcResponse {
    let d = ctx.rpc_dispatch.clone();
    d(
        ctx,
        RpcRequest {
            procedure: procedure.to_string(),
            input,
        },
    )
    .await
}

fn respond(resp: RpcResponse, ok_status: StatusCode) -> Response {
    match resp {
        RpcResponse::Ok { data, .. } => (ok_status, Json(data)).into_response(),
        RpcResponse::Err { error, .. } => (status_for_error(&error), Json(error)).into_response(),
    }
}

/// Map `AppError.code` to a REST status. The RPC edge's `rpc_status` enumerates
/// specific codes; the REST surface maps by convention so every domain error
/// gets a sane status without a per-procedure table.
fn status_for_error(err: &AppError) -> StatusCode {
    let code = err.code.as_str();
    match code {
        "auth.unauthenticated" | "auth.token_expired" | "auth.token_revoked" => {
            StatusCode::UNAUTHORIZED
        }
        "auth.rate_limited" => StatusCode::TOO_MANY_REQUESTS,
        "auth.setup_required" | "auth.email_unverified" | "auth.pat_scope" | "auth.banned" => {
            StatusCode::FORBIDDEN
        }
        "db.not_configured" => StatusCode::SERVICE_UNAVAILABLE,
        "rpc.payload_too_large" => StatusCode::PAYLOAD_TOO_LARGE,
        "pull.empty_squash" => StatusCode::UNPROCESSABLE_ENTITY,
        "pull.merge_conflict"
        | "pull.merge_in_progress"
        | "merge_queue.conflict"
        | "release.tag_taken"
        | "auth.taken"
        | "email.taken" => StatusCode::CONFLICT,
        "repo.branch_protection" => StatusCode::FORBIDDEN,
        _ => {
            if code.ends_with("forbidden") {
                StatusCode::FORBIDDEN
            } else if code.contains("not_found") || code == "rpc.unknown_procedure" {
                StatusCode::NOT_FOUND
            } else if code.ends_with("internal") || code.ends_with("_failed") {
                StatusCode::INTERNAL_SERVER_ERROR
            } else {
                StatusCode::BAD_REQUEST
            }
        }
    }
}

/// Overlay identity/path fields onto a request body. Path fields always win —
/// the URL is the canonical identity for the resource.
fn merge_fields(fields: Value, body: Value) -> Value {
    let mut obj = match body {
        Value::Object(m) => m,
        _ => Map::new(),
    };
    if let Value::Object(extra) = fields {
        obj.extend(extra);
    }
    Value::Object(obj)
}

/// `{owner}/{repo}` path params → the RPC `{owner, name}` input convention.
fn repo_ref(owner: &str, repo: &str) -> Value {
    serde_json::json!({ "owner": owner, "name": repo })
}

#[cfg(test)]
mod tests {
    use super::{status_for_error, AppError, StatusCode};

    #[test]
    fn merge_queue_conflicts_map_to_conflict_status() {
        let error = AppError::new("merge_queue.conflict", "queue state changed");
        assert_eq!(status_for_error(&error), StatusCode::CONFLICT);
    }
}

/// Path params for `/{owner}/{repo}` routes.
#[derive(serde::Deserialize)]
struct RepoPath {
    owner: String,
    repo: String,
}

/// Path params for `/{owner}/{repo}/(issues|pulls)/{number}` routes.
#[derive(serde::Deserialize)]
struct RepoNumberPath {
    owner: String,
    repo: String,
    number: i64,
}

impl RepoNumberPath {
    /// `{owner, name, number}` — the shared `*RefRequest` shape.
    fn ref_input(&self) -> Value {
        serde_json::json!({
            "owner": self.owner,
            "name": self.repo,
            "number": self.number,
        })
    }
}

/// Path params for issue-comment routes (`{number}` is required because the
/// underlying RPC inputs key comments by issue number + comment id).
#[derive(serde::Deserialize)]
struct CommentPath {
    owner: String,
    repo: String,
    number: i64,
    comment_id: String,
}
