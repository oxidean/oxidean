# WI-0006 implementation plan — CI docs lane + hygiene

Spec: `artifacts/specification.md`. ADR:
`context/decisions/adr-2026-01-01-ci-docs-only-fast-lane.md`.

Single-branch change on `ci/docs-lane-hygiene` off `main`. Three commits
(squash-merged anyway — granularity is for review clarity).

## Stage 1 — `changes` job + gates (ci.yml)

- Add `changes` job after `makefile-lint`: checkout fetch-depth 0,
  classify per spec §1 (event→range resolution + per-file `case`
  classifier, fail-safe `docs_only=false` on any uncertainty).
- Add `changes` to `needs` + `if: needs.changes.outputs.docs_only != 'true'`
  on: rust-build, web-octane, web-browser, dead-code, coverage-weighted,
  build-metrics, docker-ci-images.
- Cascade check: api-rust, db-dialects, vcs-server, e2e-stack,
  actions-e2e, rpc-sync, rust-artifacts-cleanup, compose-smoke,
  smoke-protocol, helm need NO edits — skipped needs → skipped.
- Gate: `python3 -c 'import yaml; yaml.safe_load(...)'` on ci.yml;
  manual trace of needs graph (script: for each gated job print needs +
  if). Local classifier harness: feed synthetic file lists
  (docs-only, openapi.yaml, SKILL.md, crates/README.md, mixed) → assert
  docs_only.

## Stage 2 — Hygiene (ci.yml + ci-base.yml)

- Add `timeout-minutes` per spec §3 table to every job lacking one.
- Replace the six inline disk-free steps with `./scripts/ci-free-disk.sh`
  (keep step names; ordering stays before setup-*/build steps).
- Gate: `grep -n 'rm -rf /usr/share/dotnet' .github/workflows/*.yml` → 0
  hits; every job block has timeout-minutes (scripted check).

## Stage 3 — Docs + ship

- `docs/TESTING.md` required-checks section: document `changes` job,
  docs-lane allowlist summary, skipped=pass semantics, always-on set.
- Commit(s) conventional style (`ci:`/`chore(ci):` scope per
  semver-conventions — check skill for exact type).
- Push branch, open PR (title `ci: docs-only fast lane + job hygiene`).
- Update ruleset 22764294 required_status_checks += `changes`
  (integration_id 15368) via gh api — verify with the documented GET.
- Drive CodeRabbit loop per coderabbit-pr-loop skill; CI on this PR must
  be FULL (it touches .github/workflows/ → docs_only=false — AC2 live).
- Optional live AC1 proof post-merge: tiny docs-only PR shows gated jobs
  skipped.

## Risks

- Classifier false-positive (skips needed lane): mitigated by conservative
  allowlist + code-tree exclusion + fail-safe default; AC3/AC4 tests.
- `changes` job failure blocking merges: intended — it joins required
  checks same-change.
- ci-free-disk.sh docker prune on image-build jobs: runs before builds;
  only removes unused pre-pulled images.
- setup-node re-download in e2e-stack after toolcache clear: ~30 s cost,
  accepted for disk safety.
