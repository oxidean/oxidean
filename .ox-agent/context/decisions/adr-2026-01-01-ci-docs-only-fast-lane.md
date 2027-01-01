# ADR: CI docs-only fast lane (WI-0006)

Status: accepted
Date: 2027-01-01
Context: `ci.yml` runs all ~20 jobs / 44 required checks on every PR and main
push regardless of diff — measured ~35–45 min wall, with
`coverage-weighted` (27m) and `db-dialects` (22m) as long poles. A
docs/records-only PR (e.g. #305, 47 files of docs + `.ox-agent` records)
burned the full suite. `ox-cli.yml`/`ci-base.yml` already path-filter at
workflow level; `build-metrics` already gates internally.

## Decisions

1. **New `changes` job** in `ci.yml` classifies the event diff
   (`pull_request.base.sha..head.sha`, `push.before..after`,
   `workflow_dispatch` → always full). Emits `docs_only=true|false`.
   Unknown/zero-diff/edge cases resolve to full CI — the classifier can
   only ever over-run, never under-run.
2. **Docs-lane allowlist** (every changed path must match):
   `docs/**` except `docs/openapi.yaml` (generated; `rpc-sync` drift-checks
   it), `*.md`/`*.mdx`/`*.mdc` anywhere except `.ox-agent` materialized
   dirs (`skills`, `schemas`, `workflows`, `pipelines`, `lifecycle`,
   `integrations`), `.ox-agent/work/**`, `.ox-agent/context/**`,
   `LICENSE*`. `.github/**`, `scripts/**`, `crates/**`, `apps/**`,
   `packages/**`, `deploy/**`, `docker/**`, manifests, and everything else
   force full CI.
3. **Gate mechanism:** heavy lanes get
   `if: needs.changes.outputs.docs_only != 'true'` added to their `needs`.
   Skipped required checks report "skipped" → pass (rulesets treat skipped
   as success; the repo already relies on this for non-required jobs).
   `needs:` cascades do the rest: `rust-build` skip → api-rust (×5),
   db-dialects, vcs-server, e2e-stack, actions-e2e, rpc-sync,
   rust-artifacts-cleanup all skip; `docker-ci-images` skip →
   compose-smoke (×3), smoke-protocol, helm skip.
4. **Always-on set** (cheap, or consumes doc-adjacent inputs):
   makefile-lint, ci-image, commit-lint (PR title/body lint must run on
   `edited` regardless), rust-fmt, compose, selfhost-example (cross-checks
   env vars against `docs/CONFIGURATION.md`), route-coverage,
   browser-coverage.
5. **`changes` joins the ruleset required list in the same PR.** A
   classifier failure must block merges, not silently skip every gated
   lane — this is also the repo's standing rule for new ci.yml jobs.
6. **Hygiene bundle ships alongside:** `timeout-minutes` on every job
   (default 360 → bounded), and the six inline `rm -rf` disk-free blocks
   (e2e-stack, compose-smoke, smoke-protocol, helm, docker-ci-images,
   ci-base bake) replaced by `scripts/ci-free-disk.sh`.

## Consequences / rejected alternatives

- Tiered gating (rust/web/db) deferred — generated RPC types make most
  code PRs cross-cutting; revisit if the docs lane proves the pattern.
- coverage-weighted split and db-dialects gating deferred — separate PRs,
  needs data on whether docs-lane alone was enough.
- No `dorny/paths-filter` dependency — inline `git diff` + `case` classifier
  matches repo style (build-metrics, ci-image wait gate) and keeps the gate
  auditable in-repo.
