# Deployment

Oxidean deploys as Docker images behind a single HTTP origin. The supported in-repo self-host paths are Docker Compose (default Postgres, optional MySQL/SQLite overlays) and the Helm chart for Kubernetes. Cloud hosting reuses the same images.

**Operators self-hosting a real instance:** the root `docker-compose.yml` is the *contributor/dev* stack (builds from source, `Host(localhost)` Traefik rules, dev secrets). Use the image-based bundle in [`deploy/selfhost/`](../deploy/selfhost/) instead — guide: [SELF-HOSTING.md](SELF-HOSTING.md).

Related docs: [CONFIGURATION.md](CONFIGURATION.md), [ARCHITECTURE.md](ARCHITECTURE.md), [database.md](database.md).

## Deployment targets

| Target | Config | Notes |
|--------|--------|-------|
| **Self-host Compose (operators)** | [`deploy/selfhost/`](../deploy/selfhost/) | Published GHCR images, no build — `web` is the single origin, optional `tls` (caddy) + `actions` (runner) profiles. Guide: [SELF-HOSTING.md](SELF-HOSTING.md) |
| **Self-host Kubernetes (operators)** | [`deploy/helm/oxidean/`](../deploy/helm/oxidean/) | OCI chart `oci://ghcr.io/oxidean/charts/oxidean` — `web` Ingress + api `Recreate` on RWO volumes, bundled-eval Postgres, SSH `LoadBalancer`, opt-in runner. Guide: [SELFHOST-KUBERNETES.md](SELFHOST-KUBERNETES.md) |
| Docker Compose (dev, default) | `docker-compose.yml` | Traefik `:80` + `web` + `api` + Postgres — source builds, `Host(localhost)` |
| MySQL overlay | `docker-compose.yml` + `docker-compose.mysql.yml` (`--profile mysql`) | Overrides API `DATABASE_URL` / dialect; Postgres service may still start |
| SQLite overlay | `docker-compose.yml` + `docker-compose.sqlite.yml` | No DB container; file under `${OXIDEAN_SQLITE_HOST_DIR:-./var}` → `/app/var` (Compose v2.24+ for `!reset`) |
| Dev-auth stubs (local only) | `docker-compose.dev-auth.yml` (`--profile dev-auth`) | Mailpit / OIDC mock / HTTP stubs — not a production stack |
| API image | `crates/oxidean-api/Dockerfile` | Multi-stage Rust release binary `oxidean-api`, listens `0.0.0.0:8080` |
| Web image | `apps/web/Dockerfile` | Bun build of `@oxidean/web`, served by `oxidean-web` (Rust) on `:3000` |
| Traefik extras | `deploy/traefik/` | Optional static YAML notes; default routing is Compose labels + Traefik CLI flags |
| Oxidean Cloud (Railway-class) | `.railway/railway.ts` + `deploy/cloud/` | GHCR images built by `images.yml`; managed Postgres; Caddy file gateway (no Docker socket) |

### Oxidean Cloud (Railway)

Cloud services pull **public GHCR images** — [`.github/workflows/images.yml`](../.github/workflows/images.yml) builds `oxidean-{api,web,runner,gateway}` in GitHub Actions from the same Dockerfiles Compose uses (D-CLOUD-01), gates pushes until every image is green, and publishes the all-or-nothing `sha-<commit>` tag set (oxidean#124). Railway never clones or builds the repo. Default database is **managed Postgres** (D-CLOUD-02). HTTP ingress is a **file-configured Caddy** gateway under `deploy/cloud/` — not Traefik’s Docker provider (D-CLOUD-03).

| Railway service | Role |
|-----------------|------|
| `postgres` | Managed Postgres plugin |
| `api` | Forge API + volumes under `/var/*` — `ghcr.io/oxidean/oxidean-api` |
| `web` | `oxidean-web` serving the Astro `dist` — private — `ghcr.io/oxidean/oxidean-web` |
| `runner` | Actions runner (host mode) — `ghcr.io/oxidean/oxidean-runner` |
| `gateway` | Public HTTPS edge (`deploy/cloud/Caddyfile`) — `ghcr.io/oxidean/oxidean-gateway` |

Image tags: `sha-<sha>` is the immutable deploy identity; `main` tracks main-tip; `staging`/`production` are channel aliases deploy tooling retags to each environment's live image (IaC seeds the env's channel tag, so `config apply` redeploys identical bits); `x.y.z`/`latest` are published on component tag lanes; `pr-<n>`/`pr-<n>-sha-<sha>` are same-repo PR builds.

#### Environments

| Environment | Role | Deploy trigger |
|-------------|------|----------------|
| `preview` | Base for Railway **PR Environments** (ephemeral per-PR copies) | Manual / IaC only |
| `staging` | Always-on integration | `images.yml` deploys the `sha-*` set on every `main` push |
| `production` | Live | Promote only via the **Production deploy** GitHub Action |

PR Environments inherit from **`preview`** (Project Settings → Environments). Image-sourced services carry no repo triggers, so Railway's GitHub app never sees PR events and never provisions the ephemeral environment itself — `images.yml`'s **bind-pr-env** job creates it instead: `scripts/railway-pr-env-ensure.sh` polls briefly for a Railway-provisioned env, then forks `preview` via `environmentCreate` (ephemeral, name `oxidean-pr-<n>`, no initial deploys). Railway-provisioned envs are matched on `meta.prNumber`; self-created envs on the `oxidean-pr-<n>` name (the API cannot set `meta.prNumber`). Railway project membership is only needed to *view* the envs in the dashboard — creation no longer depends on the author's Railway/GitHub linkage.

Each PR environment forks preview's service config including the `:main` image seed; **bind-pr-env** then repins every service to the PR's `pr-<n>-sha-<sha>` image once the build lands (CI-created envs skip initial deploys on the image-managed services, so their first roll is already the PR image; the ensure step first recreates any volume mounts the fork did not copy, then boots support services such as postgres via serviceInstanceDeployV2. Every subsequent push re-pins the new sha tag). Progress shows on the PR as a **Deployment** in `Oxidean / oxidean-pr-<n>` (`in_progress` → `success`/`failure` with the env URL); the same record is posted for staging deploys and production promotes since Railway only posts Deployments for git-triggered builds. Fork PRs publish nothing and are never bound. On PR close, **cleanup-pr** deletes the Railway environment, the `Oxidean / oxidean-pr-<n>` GitHub Environment, and the `pr-<n>` GHCR tags — all best-effort.

#### Operator steps (D-CLOUD-07 — human apply only)

Full runbook: [`.railway/README.md`](../.railway/README.md#operator-workflow-d-cloud-07). Summary:

1. On your machine only, authenticate the Railway CLI: `railway login`, or export `RAILWAY_TOKEN` (project token scoped to the target environment — preferred) / `RAILWAY_API_TOKEN` (account/workspace token). **Apply tokens never enter CI or the repo** — no workflow runs `railway config plan`/`apply`, and fork-PR jobs see no Railway credential. CI-held Railway credentials are deploy-scoped only: repo secrets `RAILWAY_API_TOKEN`/`RAILWAY_TOKEN` for `images.yml`'s staging deploys, PR-env binds, and CLI-feed repins, plus the human-gated promote/rollback token on the `Oxidean / production` GitHub Environment — never IaC apply.
2. Install IaC SDK: `cd .railway && npm ci` (isolated from the Bun monorepo).
3. For each of `preview`, `staging`, and `production`: `railway link --project <id> --environment <env>`, then preview with `scripts/railway-apply.sh --environment <env>` (or `make cloud-plan`). `config` commands take no `--project`/`--environment` flags — the link selects the target, and the script asserts it.
4. In the Railway dashboard, set per-environment vars:
   - `OXIDEAN_ENV=preview` \| `staging` \| `production`
   - **`web`:** no dashboard vars needed — `oxidean-web` serves the static shells and IaC already sets `OXIDEAN_API_ORIGIN`, `OXIDEAN_PUBLIC_ORIGIN`, `OXIDEAN_SSH_*`, and `OXIDEAN_WEB_BEHIND_PROXY=1` (the gateway sanitizes `X-Forwarded-*`). Host routing is the gateway's job — there is no Host allowlist to maintain. See [CONFIGURATION.md](CONFIGURATION.md).
   - Optional: `OXIDEAN_ADMIN_EMAIL` / `OXIDEAN_ADMIN_PASSWORD`, email/SSO keys
   - **`api`:** `OXIDEAN_ACTIONS_SECRETS_KEY` — unique per environment (AES-256-GCM for Actions secrets, mirror credentials, and inbound webhook secrets). Required; encrypt fails closed if unset. Generate with `openssl rand -base64 32`. PR Environments inherit this from **preview**, so set it on preview before opening PRs that exercise mirrors/Actions secrets.
   - **`api` (optional):** `OXIDEAN_SECRETS_KEY` — dedicated AES-256-GCM key for account 2FA TOTP secrets; falls back to `OXIDEAN_ACTIONS_SECRETS_KEY`/`OXIDEAN_SESSION_SECRET`. Set a unique value on environments that enable two-factor (rotating invalidates stored TOTP secrets — users re-enroll).
   - **`api` (optional):** `OXIDEAN_WEB_FLOW_PRIVATE_KEY` — OpenSSH private key (PEM, or `ssh-keygen -t ed25519 -N '' -f key` output piped through `base64 -w0`) that signs forge-authored seed commits (template/stack/license/gitignore initial commits). When unset, environments other than `production`/`cloud` auto-generate the keypair on first use — so preview, staging, and PR Environments work out of the box. Set it on **production** (auto-generation fails closed there) and optionally on `preview` for a stable identity across recreated volumes; PR Environments inherit it from preview either way.
   - IaC wires `OXIDEAN_PUBLIC_ORIGIN`, `OXIDEAN_CORS_ORIGINS`, and `OXIDEAN_SSH_HOST` from the **gateway** public domain (`https://${{gateway.RAILWAY_PUBLIC_DOMAIN}}`). Do not `preserve()` those on preview/PR copies — stale preview hosts break setup/CORS. Production custom domains still need the gateway service domain (or override) to match the browser URL. At runtime, a stale `*.up.railway.app` `OXIDEAN_PUBLIC_ORIGIN` is replaced with `RAILWAY_SERVICE_GATEWAY_URL` / `RAILWAY_PUBLIC_DOMAIN`; custom domains are not overridden.
5. Attach a Railway-provided (or custom) domain to **`gateway`** in each environment (required so PR Environments get automatic preview URLs).
6. Review the plan, then **only with explicit approval**: `scripts/railway-apply.sh --environment <env> --apply` (or `railway config apply` and answer the CLI confirmation prompt — the human-verify gate).
7. **Deploy policy after apply:** image-sourced services cannot carry GitHub deployment triggers — there is no Autodeploy to disable, and nothing to set post-apply. Production releases only via the manual **Production deploy** GitHub Action — never on merge to `main`. `make cloud-production-autodeploy-check` still guards against a repo source being re-added (expects zero production triggers for `api` / `web` / `runner` / `gateway`).
8. **Migrations:** IaC sets `OXIDEAN_AUTO_MIGRATE=true` on **all** environments (preview, staging, production, and PR Environments). Promoting production deploys a new `api` image; on boot it applies pending sqlx migrations before listening. A failed migration exits before `/health` passes, so Railway keeps the previous replica.
9. Confirm `GET https://<domain>/health` and browser `/`.

#### Promote / rollback production

Do **not** use Railway Environment Sync to promote: Sync copies service **variables** and can overwrite production origins (`OXIDEAN_PUBLIC_ORIGIN`, `OXIDEAN_CORS_ORIGINS`, `OXIDEAN_ENV`, etc.) with staging values.

**Primary path — GitHub Action “Production deploy”** ([`.github/workflows/production-deploy.yml`](../.github/workflows/production-deploy.yml)):

1. Validate the commit on **staging** (`images.yml` deploys every `main` push).
2. Repo → **Actions** → **Production deploy** → **Run workflow**:
   - `action=promote` — pins `ghcr.io/oxidean/oxidean-<svc>:sha-<sha>` on production `api`, `web`, and `gateway` (default SHA = newest `main` commit with a successful CI run and published `sha-*` images — an in-flight or failed HEAD merge is skipped; optional override) and moves the `:production` channel tag to the deployed images. `runner` is not part of the production set — it deploys to staging/preview/PR environments only. Requires a successful **CI** run on that SHA, then waits for all four `sha-*` manifests on GHCR (the stable cut's `chore(release):` bump commit gets its image set as a seconds-long release-layer retag by `images.yml`). Does not mutate Railway variables beyond the api CLI-feed pin. New `api` containers run pending sqlx migrations on boot (`OXIDEAN_AUTO_MIGRATE=true`). On a rolling release a failed migration keeps the previous replica serving; on a drained release (auto-detected `0112` or `--drain-api`) the previous api deployment is already stopped, so a failed migration leaves the api down — recover with `action=rollback` or by promoting the previous `sha-*` image. Releases that add drain-requiring migrations (currently `0112`) automatically stop the old `api` deployment first — the promote script detects the migration and the live api image (draining conservatively when either cannot be verified), or `scripts/railway-production-deploy.sh promote <sha> --drain-api` can force it.
   - `action=rollback` — Railway `deploymentRollback` to the previous `canRollback` deployment on each of those services (restores that deployment’s image; Railway may also restore that deployment’s custom variables).
   - `dry_run=true` — resolves SHA / CI / rollback targets and prints the plan only (no deploys, rollbacks, or health probe).
3. Confirm `GET https://app.oxidean.dev/health` (skipped when `dry_run=true`).

**One-time GitHub setup:** On Environment [`Oxidean / production`](https://github.com/oxidean/oxidean/settings/environments/22303549290/edit), add secret `RAILWAY_TOKEN` — a Railway **project token** scoped to the *production* environment (project Settings → Tokens). The deploy script sends it via the `Project-Access-Token` header; a project token passed as a `Bearer` credential is rejected. An account/workspace token works instead via `RAILWAY_API_TOKEN` (`Authorization: Bearer <token>`). Optionally enable required reviewers. Local dry-run: `scripts/railway-production-deploy.sh list` / `promote <sha> --dry-run` / `rollback --dry-run`. Confirm production keeps zero deployment triggers: `scripts/railway-production-autodeploy-check.sh` / `make cloud-production-autodeploy-check`. The stable cut additionally needs the release GitHub App — repo variable `RELEASE_APP_ID` and repo secret `RELEASE_APP_PRIVATE_KEY` for an org-owned App with **Contents: read/write** installed on this repo and listed as the sole bypass actor of the `Main` ruleset (`main` is PR-only; the cut pushes the `chore(release):` bump commit directly). `cut_release: false` promotes without it. The same App also supplies the admin-scoped token that deletes `Oxidean / oxidean-pr-<n>` GitHub Environments during PR teardown (`cleanup-pr` in `images.yml` and `pr-env-sweep.yml` via `scripts/pr-env-teardown.sh`). `DELETE /environments/{name}` is gated on **Administration: write** — Environments: write only manages env secrets/variables and cannot delete — so grant it Administration plus **Deployments: read/write** on the repo for full cleanup. The sweep and `cleanup-pr` mint per leg — one App token requesting Administration + Deployments for the environment leg, a second requesting Packages against the org installation (`owner:`) for the GHCR leg — so one missing grant degrades only its own leg instead of 422-ing the whole mint. Without Administration the env delete warns and falls back to marking the env's deployments inactive — the degraded inactivation rides the job's `GITHUB_TOKEN`, which the workflows grant Deployments: write, so it works even when the App mint is unavailable. GHCR `pr-<n>` tag deletes ride the job token first: granular package permissions grant the repo `admin` on packages its own workflow published, so `packages: write` on the job deletes them directly (verified — the org-scoped App mint 404s because Packages needs an org-wide installation). The App chain (`GH_PKG_TOKEN` → `GH_ADMIN_TOKEN`) stays as fallback for packages disconnected from the repo. Legs denied by missing grants degrade to `::warning`s plus a step-summary leak report rather than failing the run — red is reserved for unexpected errors; `OXIDEAN_TEARDOWN_STRICT=1` restores fail-on-degraded.

**Avoid:** Sync staging → production unless you carefully reject variable diffs in staged changes. **Avoid:** pointing any production service back at a repo source — image pins are the deploy identity; the autodeploy check fails on a re-added repo source.

**Volumes (D-CLOUD-04):** `forge-data` mounts at `/var` on `api` (repos, lfs, packages, release-assets, uploads, ssh host keys as subdirs — same paths as Compose). Each environment has its own volume and database.

**Git (D-CLOUD-08):** HTTPS Smart HTTP through the gateway is the always-on cloud clone path. Optional TCP publish for `OXIDEAN_SSH_PORT` (2222) on `api` when the host supports it — do not route SSH through the HTTP gateway.

See [`.railway/README.md`](../.railway/README.md) and [`deploy/cloud/README.md`](../deploy/cloud/README.md).

There is no `railway.json` / `railway.toml` (deprecated). Production tokens never land in this repository.

### Compose bring-up

```bash
# Default (Postgres)
make up
# or: docker compose -f docker-compose.yml up --build -d

# MySQL
make up-mysql
# or: docker compose -f docker-compose.yml -f docker-compose.mysql.yml --profile mysql up --build -d

# SQLite (writes .env.sqlite with OXIDEAN_SQLITE_HOST_DIR via scripts/sqlite-host-dir.sh)
make up-sqlite
# or: docker compose -f docker-compose.yml -f docker-compose.sqlite.yml up --build -d

make down          # default stack
make down-mysql
make down-sqlite
make logs          # follow default compose logs
```

### Actions runner (optional)

Oxidean does **not** run CI jobs inside the API. Operators attach compute via the official runner — `oxidean-runner` (Rust, `crates/oxidean-runner`), packaged by `docker/oxidean-runner`. The runner executes `run:` steps on the host or inside `docker://` job containers when the Docker socket is mounted, and implements `actions/checkout` as a git clone of the head SHA.

```bash
# Instance / Admin registration token — never commit real values
export OXIDEAN_RUNNER_REGISTRATION_TOKEN=...
# Prefer a hostname job containers can reach (not 127.0.0.1 from nested Docker)
export OXIDEAN_COMPOSE_PUBLIC_ORIGIN=http://localhost

docker compose --profile actions up -d --build runner
```

Standalone `docker run` instructions: [`docker/oxidean-runner/README.md`](../docker/oxidean-runner/README.md). Smoke: `bash scripts/smoke-actions.sh`.

Network name: `oxidean_oxidean`. Avatar uploads bind `./var/uploads` → `/var/uploads` on `api`.

### Forge volumes & ports

Default Compose publishes HTTP via Traefik and raw TCP for Git-over-SSH. Persist forge data on the host under `./var/` (create as needed; gitignored).

| Host | Container / role | Notes |
|------|------------------|--------|
| `:80` | Traefik → web + API | Browser origin `http://localhost` |
| `:2222` | API SSH (`OXIDEAN_SSH_PORT`) | Raw TCP — **not** routed through Traefik. Disable with `OXIDEAN_SSH_ENABLED=false` |
| `./var/repos` | `/var/repos` | Bare git repositories |
| `./var/lfs` | `/var/lfs` (`OXIDEAN_LFS_DIR`) | Git LFS object store |
| `./var/packages` | `/var/packages` (`OXIDEAN_PACKAGES_DIR`) | OCI / npm / generic blobs |
| `./var/vcs-objects` | `/var/vcs-objects` (`OXIDEAN_VCS_OBJECTS_DIR`) | Agentic VCS object store (distinct from repos/LFS/packages) |
| `./var/release-assets` | `/var/release-assets` (`OXIDEAN_RELEASE_ASSETS_DIR`) | Release asset files (distinct from LFS) |
| `./var/ssh` | `/var/ssh` (`OXIDEAN_SSH_HOST_KEY_DIR`) | SSH host keys (TOFU) + web-flow commit signing key (`web-flow` / `web-flow.pub`) |
| `./var/uploads` | `/var/uploads` | Avatars / uploads |
| `./var/actions-logs` | `/var/actions-logs` (`OXIDEAN_ACTIONS_LOG_DIR`) | Actions job logs (distinct from repos/LFS/packages) |

Env knobs: [CONFIGURATION.md](CONFIGURATION.md).

### Traefik routing

Traefik `v3.3` is configured in Compose (`--providers.docker=true`, `--providers.docker.exposedbydefault=false`, entrypoint `web` on `:80`). Dashboard is off.

| Router | Rule | Priority | Backend |
|--------|------|----------|---------|
| `api-git` | `Host(\`localhost\`) && PathRegexp(\`^/[^/]+/[^/]+\\.git\`)` | 110 | `api:8080` (Smart HTTP) |
| `api-packages` | `Host(\`localhost\`) && (PathPrefix(\`/v2\`) \|\| PathPrefix(\`/npm\`) \|\| PathPrefix(\`/generic\`))` | 110 | `api:8080` (registries) |
| `api` | `Host(\`localhost\`) && (PathPrefix(\`/api\`) \|\| PathPrefix(\`/uploads\`) \|\| Path(\`/health\`))` | 100 | `api:8080` |
| `web` | `Host(\`localhost\`)` | 1 | `web:3000` |

Both services set `traefik.enable=true` and `traefik.docker.network=oxidean_oxidean`. Browser traffic uses `http://localhost` (no TLS in default Compose). Git SSH stays on host `:2222` and does not use Traefik.

For **Oxidean Cloud**, path priorities are mirrored in [`deploy/cloud/Caddyfile`](../deploy/cloud/Caddyfile) with a public Host catch-all (platform TLS). Do not run Docker-socket Traefik on Railway.

### Dialect overlays

- **Postgres (default):** `DATABASE_URL=postgres://oxidean:oxidean@postgres:5432/oxidean`; volume `postgres_data`.
- **MySQL:** profile `mysql`, image `mysql:26.7`; API gets `MYSQL_DATABASE_URL` (default `mysql://oxidean:oxidean@mysql:3306/oxidean`) and `OXIDEAN_DB_DIALECT=mysql`. Default Postgres still starts unless stopped.
- **SQLite:** `postgres` moved to profile `postgres` (so it does not start); `depends_on` reset; `DATABASE_URL=sqlite:/app/var/oxidean.db`; host dir via `OXIDEAN_SQLITE_HOST_DIR` (WSL + `docker.exe` may need a Windows-native path from `scripts/sqlite-host-dir.sh`).

## Build pipeline

CI (`.github/workflows/ci.yml`, triggers: push to `main`, pull requests) **validates** Compose and builds/tests artifacts. Image publish + deploy lives in [`images.yml`](../.github/workflows/images.yml) (GHCR push + staging deploy on `main`); CI itself does not deploy.

1. `api-rust` — `cargo nextest run --workspace --profile ci`
2. `web-octane` — `bun install --frozen-lockfile`, Vitest, `bunx turbo run build --filter=@oxidean/web`
3. `e2e-stack` — `make test-e2e-stack` (API + Mailpit/OIDC/stubs + web)
4. `rpc-sync` — `make rpc-sync-check`
5. `compose` — `docker compose … config` for default, MySQL, SQLite, and dev-auth files
6. `db-matrix` — migrate + `dialect_probe` for postgres / mysql / sqlite

Local image build happens on `docker compose … up --build` (or `make up` / `up-mysql` / `up-sqlite`). API Dockerfile: `cargo build --release -p oxidean-api --bin oxidean-api`. Web Dockerfile: `bun run --filter @oxidean/web build`, then `oxidean-web`. Cloud pulls the same-Dockerfile artifacts from GHCR (`images.yml` publish); Railway never builds.

## Environment setup

Production-like Compose should copy [`.env.example`](../.env.example) to `.env` and set at least:

| Variable | Production guidance |
|----------|---------------------|
| `DATABASE_URL` | Real DB URL matching dialect |
| `OXIDEAN_ENV` | Not `development`/`dev` (Compose default is `compose`) |
| `OXIDEAN_CORS_ORIGINS` | Comma-separated public browser origins (**required** when env is not `development`/`dev`) |
| `OXIDEAN_AUTO_MIGRATE` | Cloud: `true` (schema on API boot / promote). Self-host prod-like Compose may still use `false` + `make db-migrate` |
| `OXIDEAN_PUBLIC_ORIGIN` | Browser-facing origin for SSO callbacks, magic links, and invite URLs |
| Auth / email secrets | `WORKOS_*`, `OXIDEAN_OIDC_*`, `OXIDEAN_RESEND_API_KEY` / `OXIDEAN_SMTP_URL` as needed |

Full variable table and defaults: [CONFIGURATION.md](CONFIGURATION.md). Cloud secrets live in the Railway dashboard / `preserve()` — see Oxidean Cloud section above. Day-one operator tasks (user administration, invites, session/audit inspection): [guides/administration.md](guides/administration.md).

## Smoke targets

`scripts/compose-smoke.sh` brings the stack up with `--wait`, then checks Traefik-facing URLs and RPC. Env knobs: `OXIDEAN_SMOKE_URL` (default `http://localhost`), `COMPOSE_FILES`, `COMPOSE_PROFILES`, `EXPECT_DIALECT`, optional `OXIDEAN_SQLITE_HOST_DIR`.

| Make target | Expectation |
|-------------|-------------|
| `make smoke` | Default Compose; `EXPECT_DIALECT=postgres` |
| `make smoke-mysql` | MySQL overlay + profile; dialect `mysql` |
| `make smoke-sqlite` | SQLite overlay; dialect `sqlite` |
| `make smoke-actions` | Runner Dockerfile/Compose + optional Docker build; `/api/actions` protocol reachability when stack up (skip-ok without Docker) |

Checks performed:

1. `docker compose … config`
2. `docker compose … up --build -d --wait`
3. `GET /` (web)
4. `GET /health` (API via Traefik)
5. RPC `system.health` (`Oxidean-RPC-Version: 1`)
6. RPC `system.db_probe` twice — dialect match and increasing `probe_count`

Trap runs `docker compose … down --remove-orphans` on exit.

## Rollback procedure

No automated rollback is defined in CI or platform config files.

1. Stop the current stack: `make down` (or the matching `down-mysql` / `down-sqlite`).
2. Redeploy a known-good revision: check out the previous git tag/commit, then `make up` (or rebuild with the prior image tags if you publish images externally).
3. Confirm with `make smoke` (or the dialect-specific smoke target) and `GET /health` / `system.health`.

**Oxidean Cloud:** use the **Production deploy** action (`action=rollback` — `deploymentRollback` restores the previous deployment's image ref on `api` / `web` / `gateway`), or re-promote a known-good `sha-*` tag after `make cloud-plan` review. `railway config apply` has no undo and does not roll back deployments: revert the `.railway/railway.ts` edit in git, re-plan, and re-apply to restore configuration.

## Monitoring

In-repo observability is health-oriented only — no Sentry, Datadog, New Relic, or OpenTelemetry packages detected.

| Signal | How |
|--------|-----|
| API process health | `GET /health` (Compose/Dockerfile healthchecks use `curl` to `127.0.0.1:8080/health`) |
| Web process health | `GET /` on `:3000` |
| Edge health | `GET http://localhost/health` through Traefik |
| DB reachability | RPC `system.db_probe` (used by smoke) |
| App status UI | Web `/status` surfaces API reachability (see product copy) |
| Logs | `make logs` / `docker compose logs -f` |
| Cloud logs | Railway service logs for `gateway` / `api` / `web` |

Platform metrics/alerting are operator-chosen (not defined in-repo).
