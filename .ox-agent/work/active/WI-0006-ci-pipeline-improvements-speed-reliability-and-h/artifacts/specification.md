# WI-0006 CI improvements — spec

Work item: WI-0006 · Direction: D1 + D4
(`artifacts/brainstorm-directions.md`,
`context/decisions/adr-2026-01-01-ci-docs-only-fast-lane.md`)

## Context

`ci.yml` runs every job on every PR/push (~35–45 min wall, 44 required
checks). Docs/records-only PRs pay the full suite. Job-level `if:` skips
report "skipped" → pass required checks. This change adds a diff
classifier and gates the heavy lanes, plus a hygiene bundle.

## Changes

### 1. `changes` job (new, always runs)

```yaml
changes:
  name: changes
  runs-on: ubuntu-latest
  timeout-minutes: 10
  outputs:
    docs_only: ${{ steps.c.outputs.docs_only }}
  steps:
    - uses: actions/checkout@v7
      with: { fetch-depth: 0 }
    - name: classify diff
      id: c
      env: { PR_BASE, PR_HEAD, PUSH_BEFORE, PUSH_AFTER }
      run: |
        # resolve RANGE per event; non-diff events → docs_only=false
        # per-file classifier → docs_only=true only if EVERY file is docs-lane
```

Classifier (bash `case`, per changed file; first non-docs path →
`docs_only=false`):

| path | lane |
|---|---|
| `docs/openapi.yaml` | full (generated; rpc-sync drift-checks) |
| `docs/*` | docs |
| `.ox-agent/skills|schemas|workflows|pipelines|lifecycle|integrations/*`, `.ox-agent/assets.lock`, `.ox-agent/config.yaml`, `.ox-agent/framework.yaml`, `.ox-agent/policy.yaml` | full (materialized/functional) |
| `.ox-agent/*` (rest: `work/`, `context/`, `discussions/`, `state/input/`, root `*.md`) | docs |
| `crates/*`, `apps/*`, `packages/*`, `scripts/*`, `deploy/*`, `docker/*`, `.github/*`, `.config/*` | full — even `*.md` inside stays full CI (`crates/oxidean-cli/skill/SKILL.md` is `include_str!`'d) |
| `*.md`, `*.mdx`, `*.mdc` (root + dot-dirs like `.cursor/`) | docs |
| `LICENSE*`, `COPYING*`, `NOTICE*` | docs |
| everything else | full |

Events: `pull_request` → `base.sha..head.sha`; `push` with non-zero
`before` → `before..after`; branch-create/`workflow_dispatch`/empty diff
→ `docs_only=false` (fail-safe: classifier can only over-run).

### 2. Gate heavy lanes

Add `changes` to `needs` + `if: needs.changes.outputs.docs_only != 'true'`:

- `rust-build` → cascades: api-rust(×5), db-dialects, vcs-server,
  e2e-stack, actions-e2e, rpc-sync, rust-artifacts-cleanup
- `web-octane`, `web-browser`, `dead-code`, `coverage-weighted`,
  `build-metrics`
- `docker-ci-images` → cascades: compose-smoke(×3), smoke-protocol, helm

Always-on (cheap or doc-input consumers): makefile-lint, ci-image,
commit-lint, rust-fmt, compose, selfhost-example (reads
`docs/CONFIGURATION.md`), route-coverage, browser-coverage, `changes`.

### 3. Hygiene bundle

- `timeout-minutes` on every job lacking one: makefile-lint 10, changes
  10, commit-lint 15, rust-fmt 15, api-rust 30, web-octane 30,
  dead-code 45, web-browser 30, route-coverage 15, browser-coverage 15,
  e2e-stack 30, actions-e2e 20, rpc-sync 15, compose 10,
  selfhost-example 15, docker-ci-images 45, compose-smoke 30,
  smoke-protocol 30, helm 30, db-dialects 45, vcs-server 20,
  build-metrics 60, rust-artifacts-cleanup 10. (Existing: ci-image 50,
  rust-build 120, coverage-weighted 90.)
- Replace inline `sudo rm -rf` + `df -h` disk-free steps with
  `./scripts/ci-free-disk.sh` in: e2e-stack, compose-smoke, smoke-protocol,
  helm, docker-ci-images (ci.yml) and `bake` (ci-base.yml). Script is
  host-aware (toolcache + docker prune + FAT_DIRS); ordering stays before
  any setup-*/build steps.

### 4. Docs + ruleset

- `docs/TESTING.md`: document the docs lane (classifier contract, always-on
  set, skipped=pass semantics) in the required-checks section.
- `.ox-agent/context/decisions/adr-2026-01-01-ci-docs-only-fast-lane.md`
  already records the decision.
- **Ruleset 22764294**: add `changes` to required_status_checks
  (integration_id 15368) via `gh api` at ship time — same-change rule.

## Acceptance criteria

- [ ] AC1: A PR touching only docs-lane paths produces `changes` →
  `docs_only=true` and every gated job reports `skipped`; merge gate still
  passes (verify on this PR's own follow-up or a test PR).
- [ ] AC2: This PR (touches `.github/workflows/ci.yml`) runs FULL CI —
  classifier returns `docs_only=false`.
- [ ] AC3: `docs/openapi.yaml`-only change → full CI (rpc-sync runs).
- [ ] AC4: `crates/oxidean-cli/skill/SKILL.md`-only change → full CI.
- [ ] AC5: All jobs have `timeout-minutes`; no inline `rm -rf /usr/share/dotnet`
  blocks remain in ci.yml/ci-base.yml.
- [ ] AC6: `makefile-lint` passes; yaml valid; docs updated; ruleset lists
  `changes`.

## Out of scope (deferred per brainstorm)

Tiered rust/web/db gating, coverage-weighted split, db-dialects gating.
