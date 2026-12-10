# Oxidean databases

Operators choose **SQLite**, **PostgreSQL**, or **MySQL** for application data via `DATABASE_URL` (and optional `OXIDEAN_DB_DIALECT`). Canonical reference for Phase 2 multi-DB support.

Local Compose defaults use throwaway credentials `oxidean` / `oxidean`. **Do not** use those in production — set real credentials and do not expose an instance without auth.

## Supported dialects

| Dialect | Sample `DATABASE_URL` | Bring-up |
|---------|----------------------|----------|
| PostgreSQL (default) | `postgres://oxidean:oxidean@postgres:5432/oxidean` | `make up` then `make smoke` |
| MySQL | `mysql://oxidean:oxidean@mysql:3306/oxidean` | `make up-mysql` then `make smoke-mysql` |
| SQLite | `sqlite:./var/oxidean.db` | `make up-sqlite` then `make smoke-sqlite` |

Print sample URLs anytime with `make help`.

## How the dialect is chosen

- Inferred from the `DATABASE_URL` scheme: `postgres://` / `postgresql://`, `mysql://`, `sqlite:` (covers `sqlite://` and `sqlite::memory:`).
- Optional `OXIDEAN_DB_DIALECT=postgres|mysql|sqlite` must **agree** with the URL scheme, or the API exits at boot with `does not match DATABASE_URL scheme`.
- `mariadb://` is **not** supported.

## Migrations

- One hand-synced `.sql` set per dialect under `crates/oxidean-db/migrations/{postgres,mysql,sqlite}/`.
- Applied by the sqlx migrator with `_sqlx_migrations` bookkeeping.
- `OXIDEAN_AUTO_MIGRATE` defaults to `true` in Compose/dev. Set `false` for prod-like deploys and run `make db-migrate`.
- **Projection/backfill migrations need a writer drain.** Releases that change how rows are projected or backfilled (e.g. `0112_actions_check_projection_attempt`, which adds `check_runs.actions_attempt` and recomputes job-linked projections) assume every writer understands the new columns. During a rolling deploy the outgoing replicas keep serving until the new `api` is healthy, so an old writer can still land a job completion *after* the backfill without advancing `actions_attempt`; the new merge gate then reads that projection as a stale attempt and treats the check as pending until the next job event. For releases containing such migrations, scale the old `api` replicas to zero (or otherwise stop old writers) before the new binary applies migrations, or schedule a post-deploy reconciliation pass over job-linked check projections.
- **Migration `0112_actions_check_projection_attempt` requires the drain, not just reconciliation.** Its duplicate cleanup and `CREATE UNIQUE INDEX` statements are not safe against concurrent old writers: between the `DELETE` and the index creation an old writer can still insert a second job-linked `check_runs` row (or run-linked `check_suites` row), the index creation then fails, and an auto-migrating API exits before any post-deploy reconciliation can run. For releases containing 0112, old `api` writers must be stopped *before* the migration applies — reconciliation afterwards cannot repair a failed migration.
- **Managed Railway rollout drains for migration-bearing releases.** `scripts/railway-production-deploy.sh promote <sha>` auto-enables `--drain-api` (forwarded to `scripts/railway-image-deploy.sh --drain-api`) when the target commit adds a drain-requiring migration such as `0112` and the live api image predates it — and conservatively drains whenever either side cannot be inspected (missing git, unfetchable commit, unreadable live image); the flag remains available to force the drain. The drain stops the api service's live deployment before any image pin and aborts unless Railway confirms the deployment stopped, so the new binary is the only writer when migrations apply. Self-hosted/Kubernetes rollouts must apply the same ordering themselves — scale old `api` replicas to zero (or stop old writers) before the migration-bearing binary boots.

## SQLite specifics

- Default file: `./var/oxidean.db` (`var/` is gitignored runtime state).
- Parent directories are created automatically at connect.
- Every connection sets `journal_mode=WAL` and `foreign_keys=ON`.
- Compose bind-mounts host `./var` to `/app/var`; there is no SQLite database container.
- Treat SQLite as single-writer. Deeper tuning and multi-replica guidance are out of scope for now.

## Diagnostic probe

Proof entity table `instances` columns: `id`, `dialect`, `probe_count`, `probed_at`.

RPC `system.db_probe` upserts and reads back that row (unauthenticated in this phase; admin-only gating arrives with the system dashboard later):

```bash
curl -fsS \
  -H 'Content-Type: application/json' \
  -H 'Oxidean-RPC-Version: 0.1.0' \
  -d '{"procedure":"system.db_probe","input":{}}' \
  http://localhost/api/rpc
```

## Switching dialect on an empty database

Phase 2 supports switching only when the **target** database is empty. No data is copied between dialects.

1. Stop the stack (`make down` / matching down target).
2. Point `DATABASE_URL` at the new empty target (and optionally set agreeing `OXIDEAN_DB_DIALECT`).
3. Run `make db-switch-dialect` — refuses a non-empty target. Override with `make db-switch-dialect ARGS=--force-empty` only when you intentionally wipe.
4. Persist the URL in `.env`.
5. Bring the stack up with the matching `make up` / `make up-mysql` / `make up-sqlite`.

Migrating a populated database across dialects is **not** supported.

## Security note

Documented `oxidean`/`oxidean` passwords are **local-only**. Set real credentials and a non-public bind before exposing an instance.
