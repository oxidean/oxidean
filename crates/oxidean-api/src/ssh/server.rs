//! In-process russh Git SSH listener (D-SSH-01 / D-SSH-03 / D-SSH-04 / D-SSH-07).

use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use oxidean_db::Database;
use russh::server::{
    Auth, ChannelOpenHandle, Handler, Msg, Server as RusshServer, Session, VerifiedPublicKey,
};
use russh::{Channel, ChannelId, MethodKind, MethodSet};
use tokio::net::TcpListener;
use tokio::sync::oneshot;

use super::auth;
use super::host_keys;
use super::pack::{self, AuthzDecision, PackCommand};
use super::rate_limit::SshAuthLimiter;

/// Shared state for all SSH connections.
#[derive(Clone)]
pub struct SshState {
    pub db: Database,
    pub repos_dir: PathBuf,
    pub auth_limiter: Arc<Mutex<SshAuthLimiter>>,
}

#[derive(Clone)]
struct SshServer {
    state: SshState,
}

struct SshHandler {
    state: SshState,
    peer: Option<SocketAddr>,
    user_id: Option<String>,
    key_id: Option<String>,
    /// Deploy-key principal (GIT-23): fingerprint authenticated, repo scope
    /// is re-checked per exec (auth completes before the repo is known).
    deploy_key_fingerprint: Option<String>,
    session_channel: Option<Channel<Msg>>,
    /// Allowlisted env accepted via `env` requests, per channel (GIT-27).
    channel_env: HashMap<ChannelId, Vec<(String, String)>>,
}

impl RusshServer for SshServer {
    type Handler = SshHandler;

    fn new_client(&mut self, peer: Option<SocketAddr>) -> Self::Handler {
        SshHandler {
            state: self.state.clone(),
            peer,
            user_id: None,
            key_id: None,
            deploy_key_fingerprint: None,
            session_channel: None,
            channel_env: HashMap::new(),
        }
    }
}

/// Env request names forwarded to the spawned pack service (GIT-27).
///
/// OpenSSH sends `GIT_PROTOCOL=version=2` as a channel `env` request so
/// upload-pack/receive-pack negotiate protocol v2. Only allowlisted names
/// reach the child env; everything else is refused with `channel_failure`.
const PACK_ENV_ALLOWLIST: &[&str] = &["GIT_PROTOCOL"];

/// Env values must be nonempty, short, and printable ASCII — protocol tokens
/// only, never arbitrary client-supplied content.
fn env_value_ok(v: &str) -> bool {
    !v.is_empty() && v.len() <= 256 && v.bytes().all(|b| (0x20..=0x7e).contains(&b))
}

impl Handler for SshHandler {
    type Error = russh::Error;

    async fn auth_publickey(
        &mut self,
        user: &str,
        key: VerifiedPublicKey<'_>,
    ) -> Result<Auth, Self::Error> {
        let public_key = key.public_key;
        let ip = self
            .peer
            .map(|p| p.ip().to_string())
            .unwrap_or_else(|| "unknown".into());
        let fp = auth::fingerprint_of(public_key);

        {
            let mut lim = self
                .state
                .auth_limiter
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if lim.check_ip(&ip).is_err() || lim.check_user(&fp).is_err() {
                return Ok(Auth::Reject {
                    proceed_with_methods: None,
                    partial_success: false,
                });
            }
        }

        if user != "git" {
            tracing::debug!(%user, "SSH reject: username must be git");
            let mut lim = self
                .state
                .auth_limiter
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            lim.record_ip(&ip);
            lim.record_user(&fp);
            return Ok(Auth::Reject {
                proceed_with_methods: None,
                partial_success: false,
            });
        }

        match auth::find_registered_key(&self.state.db, public_key).await {
            Ok(Some(row)) => {
                self.user_id = Some(row.user_id.clone());
                self.key_id = Some(row.id.clone());
                let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
                let _ = self
                    .state
                    .db
                    .touch_ssh_key_last_used(&row.id, &now, Some(&ip))
                    .await;
                {
                    let mut lim = self
                        .state
                        .auth_limiter
                        .lock()
                        .unwrap_or_else(|e| e.into_inner());
                    lim.clear_user(&fp);
                }
                Ok(Auth::Accept)
            }
            Ok(None) => {
                // Deploy-key fallback (GIT-23): a fingerprint attached to any
                // repo authenticates the transport; the repo binding is
                // enforced per pack exec. Deploy keys are not account
                // identities — they get no user_id, no session, no RPC/web.
                match auth::find_deploy_key(&self.state.db, public_key).await {
                    Ok(Some(row)) => {
                        self.deploy_key_fingerprint = Some(row.fingerprint.clone());
                        let mut lim = self
                            .state
                            .auth_limiter
                            .lock()
                            .unwrap_or_else(|e| e.into_inner());
                        lim.clear_user(&fp);
                        return Ok(Auth::Accept);
                    }
                    Ok(None) => {}
                    Err(e) => {
                        tracing::error!(error = %e, "SSH deploy key lookup failed");
                    }
                }
                let mut lim = self
                    .state
                    .auth_limiter
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                lim.record_ip(&ip);
                lim.record_user(&fp);
                Ok(Auth::Reject {
                    proceed_with_methods: None,
                    partial_success: false,
                })
            }
            Err(e) => {
                tracing::error!(error = %e, "SSH fingerprint lookup failed");
                let mut lim = self
                    .state
                    .auth_limiter
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                lim.record_ip(&ip);
                lim.record_user(&fp);
                Ok(Auth::Reject {
                    proceed_with_methods: None,
                    partial_success: false,
                })
            }
        }
    }

    async fn channel_open_session(
        &mut self,
        channel: Channel<Msg>,
        reply: ChannelOpenHandle,
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        self.session_channel = Some(channel);
        reply.accept().await;
        Ok(())
    }

    async fn exec_request(
        &mut self,
        channel: ChannelId,
        data: &[u8],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        let Some(cmd) = pack::parse_pack_exec(data) else {
            session.channel_failure(channel)?;
            return Ok(());
        };

        // Account keys authorize via the full capability ladder; deploy keys
        // authorize only the repos they are attached to (GIT-23).
        let decision = if let Some(user_id) = self.user_id.clone() {
            pack::authorize_pack(&self.state.db, &self.state.repos_dir, &user_id, &cmd).await
        } else if let Some(fp) = self.deploy_key_fingerprint.clone() {
            let ip = self
                .peer
                .map(|p| p.ip().to_string())
                .unwrap_or_else(|| "unknown".into());
            pack::authorize_deploy_key_pack(&self.state.db, &self.state.repos_dir, &fp, &cmd, &ip)
                .await
        } else {
            session.channel_failure(channel)?;
            return Ok(());
        };

        match decision {
            AuthzDecision::Deny { message } => {
                session.channel_success(channel)?;
                let handle = session.handle();
                tokio::spawn(async move {
                    pack::write_git_stderr_deny(&handle, channel, &message).await;
                });
                Ok(())
            }
            AuthzDecision::Allow {
                bare,
                repo_id,
                owner_slug,
                repo_name,
                is_wiki,
                is_push,
                capability,
                actor_user_id,
            } => {
                let program = match &cmd {
                    PackCommand::UploadPack { .. } => "upload-pack",
                    PackCommand::ReceivePack { .. } => "receive-pack",
                };
                session.channel_success(channel)?;
                // GIT-27: last GIT_PROTOCOL env on this channel wins (matches
                // OpenSSH `setenv` semantics for repeated names).
                let git_protocol = self.channel_env.remove(&channel).and_then(|vars| {
                    vars.into_iter()
                        .rev()
                        .find(|(k, _)| k == "GIT_PROTOCOL")
                        .map(|(_, v)| v)
                });
                let Some(mut ch) = self.session_channel.take() else {
                    session.channel_failure(channel)?;
                    return Ok(());
                };
                let handle = session.handle();
                let db = self.state.db.clone();
                let repos_dir = self.state.repos_dir.clone();
                let env_name =
                    std::env::var("OXIDEAN_ENV").unwrap_or_else(|_| "development".into());
                // Post-push hooks attribute to the account user, or to the
                // admin who attached the authorizing deploy key (GIT-23).
                let user_id = actor_user_id.clone();
                let actor_capability = crate::repo::capability_env_label(capability);
                tokio::spawn(async move {
                    let git: std::sync::Arc<dyn oxidean_git::GitBackend> =
                        std::sync::Arc::new(oxidean_git::CliGitBackend::new());
                    // Capture refs before receive-pack so we can synthesize update
                    // triples for webhooks / PR sync / Actions (SSH has no pkt-line body).
                    let before_refs = if is_push {
                        git.list_refs(&bare).await.unwrap_or_default()
                    } else {
                        Vec::new()
                    };
                    let writer = ch.make_writer();
                    let stderr_writer = ch.make_writer_ext(Some(1));
                    let reader = ch.make_reader();
                    // D-PKG-01: receive-pack gets helper/DB/repos/capability/ENV for hooks.
                    // GIT-27: upload-pack gets GIT_CONFIG_* allowFilter so it
                    // advertises the partial-clone `filter` capability.
                    let mut extra_env = if is_push {
                        let db_url = std::env::var("OXIDEAN_DATABASE_URL")
                            .or_else(|_| std::env::var("DATABASE_URL"))
                            .unwrap_or_default();
                        let helper = crate::protection::resolve_protection_helper();
                        let oxidean_env = std::env::var("OXIDEAN_ENV").ok();
                        if db_url.is_empty() {
                            Vec::new()
                        } else {
                            pack::receive_pack_protection_env(
                                &db_url,
                                &repos_dir,
                                actor_capability,
                                helper.as_deref(),
                                oxidean_env.as_deref(),
                            )
                        }
                    } else {
                        pack::upload_pack_config_env()
                    };
                    if let Some(v) = git_protocol {
                        extra_env.push(("GIT_PROTOCOL".into(), v));
                    }
                    let code = if is_push {
                        // API-06: scan receive-pack commands for refs/pull/*
                        // targets — the gate yields EOF to receive-pack so no
                        // ref update is applied (git applies refs only after
                        // the full command list + pack is read).
                        let mut pull_gate = pack::PullRefGate::new(reader);
                        let code = pack::run_pack_command(
                            program,
                            &bare,
                            &mut pull_gate,
                            writer,
                            stderr_writer,
                            Some(extra_env.as_slice()),
                        )
                        .await
                        .unwrap_or(1);
                        if let Some(bad) = pull_gate.forbidden_ref() {
                            let msg = format!(
                                "ERROR: denying push to {bad} — forge-reserved refs (refs/pull/*, refs/actions/*, refs/oxidean/*) are read-only.\n"
                            );
                            let _ = handle.extended_data(channel, 1, msg.into_bytes()).await;
                        }
                        code
                    } else {
                        pack::run_pack_command(
                            program,
                            &bare,
                            reader,
                            writer,
                            stderr_writer,
                            Some(extra_env.as_slice()),
                        )
                        .await
                        .unwrap_or(1)
                    };
                    if code == 0 && is_push {
                        if let Ok(Some(user)) = db.find_user_by_id(&user_id).await {
                            let after_refs = git.list_refs(&bare).await.unwrap_or_default();
                            let updates = ref_updates_from_lists(&before_refs, &after_refs);
                            if is_wiki {
                                // Wiki pushes emit `gollum`, never `push` —
                                // workflows still read from the main bare.
                                let row = db.find_repository_by_id(&repo_id).await.ok().flatten();
                                let main_bare =
                                    repos_dir.join(&owner_slug).join(format!("{repo_name}.git"));
                                let default_branch = row
                                    .map(|r| r.default_branch)
                                    .unwrap_or_else(|| "main".to_string());
                                crate::webhook::dispatch::notify_wiki_push(
                                    &db,
                                    git.as_ref(),
                                    &main_bare,
                                    &bare,
                                    &repo_id,
                                    &owner_slug,
                                    &repo_name,
                                    &default_branch,
                                    &user.username,
                                    &user.id,
                                    &updates,
                                    &env_name,
                                    // SSH transport can't mint job tokens.
                                    false,
                                    crate::actions::env_actions_enabled(),
                                )
                                .await;
                            } else {
                                // GIT-25: refresh cached size_bytes for UI/admin surfaces.
                                if let Err(e) =
                                    crate::git::quota::refresh_repo_size_bytes(&db, &repo_id, &bare)
                                        .await
                                {
                                    tracing::warn!(error = %e, "refresh repo size_bytes failed");
                                }
                                crate::repo::record_ref_updates(
                                    &db,
                                    &repo_id,
                                    &user.id,
                                    &updates,
                                    Some(git.clone()),
                                    Some(bare.as_path()),
                                )
                                .await;
                                crate::webhook::dispatch::notify_push(
                                    &db,
                                    &repo_id,
                                    &owner_slug,
                                    &repo_name,
                                    &user.username,
                                    &user.id,
                                    &updates,
                                    &env_name,
                                )
                                .await;
                                // API-04: create/delete refs fan out beside `push`.
                                crate::webhook::dispatch::notify_ref_events(
                                    &db,
                                    &repo_id,
                                    &owner_slug,
                                    &repo_name,
                                    &user.username,
                                    &user.id,
                                    &updates,
                                    &env_name,
                                    git.as_ref(),
                                    bare.as_path(),
                                    false,
                                )
                                .await;
                                crate::pull::synchronize_after_push(
                                    &db,
                                    &repos_dir,
                                    &repo_id,
                                    &owner_slug,
                                    &repo_name,
                                    &user.username,
                                    &user.id,
                                    &updates,
                                    &env_name,
                                    // SSH auth is deploy/user keys — job tokens
                                    // can't authenticate this transport.
                                    false,
                                )
                                .await;
                                // GitHub Pages parity: pushes to the
                                // configured legacy source branch rebuild
                                // the site + emit `page_build`.
                                let actions_enabled = crate::actions::env_actions_enabled();
                                crate::pages::rebuild_after_push(
                                    &db,
                                    git.as_ref(),
                                    &repos_dir,
                                    &crate::pages::resolve_pages_dir(),
                                    &env_name,
                                    &repo_id,
                                    &owner_slug,
                                    &user.id,
                                    &updates,
                                    false,
                                    actions_enabled,
                                )
                                .await;
                                // Merge queue: a base-branch move
                                // invalidates the checking group on that
                                // train (SSH auth is never a job token).
                                let mq_deps = crate::merge_queue::MqDeps {
                                    db: db.clone(),
                                    git: git.clone(),
                                    repos_dir: repos_dir.clone(),
                                    pages_dir: crate::pages::resolve_pages_dir(),
                                    env_name: env_name.clone(),
                                    job_token_actor: false,
                                    actions_enabled,
                                };
                                for (_before, after, refname) in &updates {
                                    if after.chars().all(|c| c == '0') {
                                        continue;
                                    }
                                    if let Some(branch) = refname.strip_prefix("refs/heads/") {
                                        crate::merge_queue::after_base_pushed(
                                            &mq_deps, &repo_id, branch,
                                        )
                                        .await;
                                    }
                                }
                                let git_mirror = git.clone();
                                crate::actions::notify_push_actions(
                                    &db,
                                    git,
                                    &repos_dir,
                                    &repo_id,
                                    &owner_slug,
                                    &repo_name,
                                    Some(&user.id),
                                    &updates,
                                    actions_enabled,
                                )
                                .await;
                                crate::mirror::notify_mirror_after_local_mutation(
                                    db.clone(),
                                    git_mirror,
                                    repos_dir.clone(),
                                    repo_id.clone(),
                                );
                            }
                        }
                    }
                    let _ = handle.exit_status_request(channel, code as u32).await;
                    let _ = handle.eof(channel).await;
                    let _ = handle.close(channel).await;
                });
                Ok(())
            }
        }
    }

    async fn env_request(
        &mut self,
        channel: ChannelId,
        variable_name: &str,
        variable_value: &str,
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        // GIT-27: accept only allowlisted names with sane values; exec_request
        // replays the stored list into the pack service's environment.
        let accept = PACK_ENV_ALLOWLIST.contains(&variable_name) && env_value_ok(variable_value);
        if accept {
            self.channel_env
                .entry(channel)
                .or_default()
                .push((variable_name.to_string(), variable_value.to_string()));
            session.channel_success(channel)?;
        } else {
            session.channel_failure(channel)?;
        }
        Ok(())
    }

    async fn channel_close(
        &mut self,
        channel: ChannelId,
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        self.channel_env.remove(&channel);
        Ok(())
    }

    async fn shell_request(
        &mut self,
        channel: ChannelId,
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        session.channel_failure(channel)?;
        Ok(())
    }

    async fn pty_request(
        &mut self,
        channel: ChannelId,
        _term: &str,
        _col_width: u32,
        _row_height: u32,
        _pix_width: u32,
        _pix_height: u32,
        _modes: &[(russh::Pty, u32)],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        session.channel_failure(channel)?;
        Ok(())
    }

    async fn subsystem_request(
        &mut self,
        channel: ChannelId,
        _name: &str,
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        session.channel_failure(channel)?;
        Ok(())
    }
}

/// Diff `list_refs` snapshots into `(before, after, refname)` triples for notify hooks.
fn ref_updates_from_lists(
    before: &[oxidean_git::GitRef],
    after: &[oxidean_git::GitRef],
) -> Vec<(String, String, String)> {
    use std::collections::HashMap;
    let before_map: HashMap<&str, &str> = before
        .iter()
        .map(|r| (r.name.as_str(), r.oid.as_str()))
        .collect();
    let mut out = Vec::new();
    for r in after {
        let prev = before_map.get(r.name.as_str()).copied().unwrap_or("0");
        if prev != r.oid {
            out.push((prev.to_string(), r.oid.clone(), r.name.clone()));
        }
    }
    // Deleted refs: present before, missing after.
    let after_names: std::collections::HashSet<&str> =
        after.iter().map(|r| r.name.as_str()).collect();
    for r in before {
        if !after_names.contains(r.name.as_str()) {
            out.push((r.oid.clone(), "0".repeat(40), r.name.clone()));
        }
    }
    out
}

/// True when `OXIDEAN_SSH_ENABLED` is `1`/`true`/`yes` (case-insensitive).
pub fn ssh_enabled_from_env() -> bool {
    std::env::var("OXIDEAN_SSH_ENABLED")
        .map(|v| {
            let v = v.trim().to_ascii_lowercase();
            v == "1" || v == "true" || v == "yes"
        })
        .unwrap_or(false)
}

pub fn ssh_port_from_env() -> u16 {
    std::env::var("OXIDEAN_SSH_PORT")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(2222)
}

/// Bind and serve SSH until stopped. Returns bound address.
pub async fn spawn_listener(
    state: SshState,
    bind: SocketAddr,
) -> Result<(SocketAddr, oneshot::Sender<()>), String> {
    let host_dir = host_keys::host_key_dir();
    let host_key = host_keys::load_or_generate(&host_dir).await?;

    let config = russh::server::Config {
        inactivity_timeout: Some(Duration::from_secs(300)),
        auth_rejection_time: Duration::from_millis(10),
        auth_rejection_time_initial: Some(Duration::from_millis(0)),
        keys: vec![host_key],
        methods: MethodSet::from(&[MethodKind::PublicKey][..]),
        ..Default::default()
    };
    let config = Arc::new(config);
    let listener = TcpListener::bind(bind)
        .await
        .map_err(|e| format!("SSH bind {bind}: {e}"))?;
    let local = listener
        .local_addr()
        .map_err(|e| format!("SSH local_addr: {e}"))?;

    let (stop_tx, stop_rx) = oneshot::channel::<()>();

    tokio::spawn(async move {
        let mut server = SshServer { state };
        let run = server.run_on_socket(config, &listener);
        let handle = run.handle();
        tokio::select! {
            _ = run => {}
            _ = stop_rx => {
                handle.shutdown("shutdown".into());
            }
        }
    });

    tokio::task::yield_now().await;
    tracing::info!(%local, "Git SSH listener ready");
    Ok((local, stop_tx))
}

/// Start SSH from env when enabled (production path).
pub async fn maybe_spawn_from_env(db: Database, repos_dir: PathBuf) -> Option<oneshot::Sender<()>> {
    if !ssh_enabled_from_env() {
        tracing::info!("OXIDEAN_SSH_ENABLED not set; SSH listener skipped");
        return None;
    }
    let port = ssh_port_from_env();
    let bind: SocketAddr = format!("0.0.0.0:{port}").parse().expect("SSH bind parse");
    let state = SshState {
        db,
        repos_dir,
        auth_limiter: Arc::new(Mutex::new(SshAuthLimiter::new())),
    };
    match spawn_listener(state, bind).await {
        Ok((_addr, stop)) => Some(stop),
        Err(e) => {
            tracing::error!(error = %e, "failed to start SSH listener");
            None
        }
    }
}
