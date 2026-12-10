# Oxidean

<p align="center">
  <img src="brand/oxidean-mark.png" alt="Oxidean" width="128" height="128" />
</p>

<p align="center">
  <a href="https://github.com/oxidean/oxidean/actions/workflows/ci.yml"><img src="https://github.com/oxidean/oxidean/actions/workflows/ci.yml/badge.svg" alt="CI" /></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue.svg" alt="License: MIT" /></a>
  <a href="crates/oxidean-api/Cargo.toml"><img src="https://img.shields.io/badge/dynamic/toml?url=https%3A%2F%2Fraw.githubusercontent.com%2Foxidean%2Foxidean%2Fmain%2Fcrates%2Foxidean-api%2FCargo.toml&amp;query=%24.package.version&amp;label=version&amp;color=informational" alt="Latest stable version" /></a>
</p>

## What it is

Oxidean is a self-hostable code forge: git hosting, pull requests, issues, CI actions, and package registries in **one product**. The same codebase runs Oxidean Cloud and installs on your own machines.

## Who it's for

- **Operators** who want a Compose-deployed forge under their own control
- **Teams** that want the full repository workflow without splitting cloud and self-host into different products
- **Contributors** improving the single codebase behind both deployments

## Cloud vs self-host

**Oxidean Cloud** and **self-hosted Oxidean** share the same images and application. Self-host with Docker Compose or Kubernetes today; Cloud is the hosted instance of that same stack. Self-hosters: start with [docs/SELF-HOSTING.md](docs/SELF-HOSTING.md) and the ready-to-run bundle in [`deploy/selfhost/`](deploy/selfhost/) — no source build — or install the Helm chart (`oci://ghcr.io/oxidean/charts/oxidean`, chart source [`deploy/helm/oxidean/`](deploy/helm/oxidean/)) per [docs/SELFHOST-KUBERNETES.md](docs/SELFHOST-KUBERNETES.md). See [docs/DEPLOYMENT.md](docs/DEPLOYMENT.md).

## Quick start

Prerequisites: Docker Engine with Compose v2, and a free host port **80** (Traefik). Git over SSH also publishes host port **2222** by default.

```bash
cp .env.example .env
make up
make smoke
```

Open [http://localhost](http://localhost). On a fresh install, `/setup` walks you through creating the admin account and choosing auth providers. Tear down with `make down`.

Other database dialects:

```bash
make up-mysql && make smoke-mysql
make up-sqlite && make smoke-sqlite
```

Full walkthrough (including host-side development): [docs/GETTING-STARTED.md](docs/GETTING-STARTED.md).  
Production-oriented Compose notes: [docs/DEPLOYMENT.md](docs/DEPLOYMENT.md).

## What's included

Shipped on the current mainline:

- **Git hosting** over HTTPS (Smart HTTP + PATs) and SSH — protocol v2, partial clone/filter, shallow clone — with commit signature verification (SSH and GPG), author recognition, deploy keys, and repo size quotas
- **Code browsing**: tree, blob, blame, commits, compare, branches, tags, a repo activity feed, contributor/commit insights, and Shiki syntax highlighting in files and markdown code fences
- **Pull requests** with reviews, suggested-change blocks, three merge strategies, a merge queue, auto-merge-when-green, a checks view, and **branch protection** rules (including required signed commits, CODEOWNERS reviews, and protected tags)
- **Issues** with comments, labels, assignees, milestones, reactions, comment attachments, templates, and pinning
- **Discussions**, a per-repo **wiki** with revision history, and repo-scoped **project boards**
- **CI actions** at near GitHub parity: cron / `workflow_run` / reusable workflows, `needs` / matrix / `concurrency`, artifacts and dependency caching, environments with protection rules, status badges, re-runs and debug logging, an OIDC issuer, and self-hosted runners (`oxidean-runner`, plus a stock `act_runner` bridge)
- **Package registries** for OCI, npm, and generic/raw artifacts
- **Git LFS** with quotas, **releases** with assets, repo archive flag, rename and transfer
- **Notifications** (in-app, with watch/follow controls and opt-in outbound email), Atom/RSS **feeds**, broad-event repo **webhooks**, and repository **forks** with sync-from-upstream
- **Search** across repos, code, issues, users, and orgs, plus an **explore** feed with stars, watchers, topics, and social lists
- **Organizations**, org **teams** with per-repo access lists, collaborators, invites, repository visibility / ACL, per-repo **unit toggles**, profile READMEs and contribution graphs
- **Repository mirroring** (push, pull, and two-way), **stack presets** and gitignore templates on `/new`, and in-browser **file editing** with a new-branch-PR flow
- **Auth**: local accounts, TOTP 2FA and WebAuthn/passkeys, SSO via OIDC or WorkOS AuthKit; fine-grained PATs and SSH keys in user settings
- **Integrations**: versioned REST API with an OpenAPI spec, OAuth apps ("sign in with Oxidean"), an instance **MCP** server plus WebMCP surface, and the **`ox` CLI** gated by a server-driven capability manifest
- **Admin console**: users, invites, auth providers, git, LFS, MCP, packages, repo templates, and runners — with a first-run setup wizard and factory reset
- **Deploy anywhere**: Docker Compose or a Helm chart for Kubernetes with bundled RustFS/SeaweedFS object stores and external S3-compatible endpoints — on **Postgres, MySQL, or SQLite**

What still separates Oxidean from established forges is tracked in [ROADMAP.md](ROADMAP.md).

## Docs

Canonical docs live under [`docs/`](docs/).

**Run & operate**

- [`docs/GETTING-STARTED.md`](docs/GETTING-STARTED.md) — first run (Compose or host)
- [`docs/SELF-HOSTING.md`](docs/SELF-HOSTING.md) — production Compose install from published images
- [`docs/SELFHOST-KUBERNETES.md`](docs/SELFHOST-KUBERNETES.md) — Helm-chart install on Kubernetes
- [`docs/SELFHOST-MIGRATE-TO-K8S.md`](docs/SELFHOST-MIGRATE-TO-K8S.md) — move a Compose deployment onto the Helm chart
- [`docs/DEPLOYMENT.md`](docs/DEPLOYMENT.md) — Compose images, Traefik, volumes, production knobs
- [`docs/CONFIGURATION.md`](docs/CONFIGURATION.md) — environment variables
- [`docs/database.md`](docs/database.md) — Postgres / MySQL / SQLite, migrations, dialect switching
- [`docs/FEATURE-FLAGS.md`](docs/FEATURE-FLAGS.md) — per-user experiment flags (e.g. `pr-new-ui`)
- [`docs/guides/administration.md`](docs/guides/administration.md) — sys-admin users, sessions, and invites
- [`docs/guides/collaboration.md`](docs/guides/collaboration.md) — org teams, CODEOWNERS, merge queue & auto-merge, suggested changes

**Product & API**

- [`ROADMAP.md`](ROADMAP.md) — remaining work toward functional forge parity
- [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) — system overview (git, SSH, LFS, orgs, packages)
- [`docs/API.md`](docs/API.md) — RPC + Smart HTTP / LFS / SSH / registry surfaces
- [`docs/openapi.yaml`](docs/openapi.yaml) — generated OpenAPI spec for the versioned REST API
- [`docs/GIT-PROTOCOL.md`](docs/GIT-PROTOCOL.md) — git wire-protocol audit (protocol v2, filters, shallow)
- [`docs/CLI.md`](docs/CLI.md) — `ox`, the companion command-line client
- [`docs/CLI-PARITY.md`](docs/CLI-PARITY.md) — `ox` ↔ `gh` command parity matrix
- [`docs/MCP.md`](docs/MCP.md) — instance MCP endpoint and auth model
- [`docs/WEBMCP.md`](docs/WEBMCP.md) — WebMCP surface in the web app
- [`docs/actions/compatibility.md`](docs/actions/compatibility.md) — GitHub Actions compatibility contract
- [`docs/guides/stack-presets.md`](docs/guides/stack-presets.md) — in-repo `/new` stack presets
- [`docs/guides/workflow-templates.md`](docs/guides/workflow-templates.md) — Actions workflow-template catalog (builtin / instance / org sources)
- [`docs/guides/actions-runtime.md`](docs/guides/actions-runtime.md) — job environment, `OXIDEAN_*`/`GITHUB_*` variables, `OXIDEAN_TOKEN`

**Develop**

- [`docs/DEVELOPMENT.md`](docs/DEVELOPMENT.md) — local API + Vite, RPC sync, monorepo layout
- [`docs/TESTING.md`](docs/TESTING.md) — nextest + Vitest + stack e2e
- [`docs/VERSIONING.md`](docs/VERSIONING.md) — per-component SemVer, commit grammar, release flow
- [`docs/dev-auth.md`](docs/dev-auth.md) — auth/email stubs without cloud secrets
- [`docs/CODE_PRACTICES.md`](docs/CODE_PRACTICES.md) — conventions for humans and agents

## Contributing

Bugs and feature requests go through the issue templates on this repository. To change the code, start with [CONTRIBUTING.md](CONTRIBUTING.md) and [docs/CODE_PRACTICES.md](docs/CODE_PRACTICES.md); agents also read [AGENTS.md](AGENTS.md) (Octane ≠ React). Security reports follow [SECURITY.md](SECURITY.md), not public issues.

## License

[MIT](LICENSE) © Oxidean contributors
