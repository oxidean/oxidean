# WI-0006 discovery — CI pipeline survey

Scope: `.github/workflows/*.yml`, `docker/ci-base/Dockerfile`, `scripts/ci-*.sh`,
`scripts/ci-image-tag.sh`, `.config/nextest.toml`, `docs/TESTING.md`,
dependabot config, and live run data from `gh api`.

## Architecture summary

- **ci.yml** (1219 lines, 20 jobs) is the merge gate. Required checks = every
  ci.yml job + `images.yml`'s `meta` (ruleset 22764294). No path filtering —
  every PR and every main push runs the full suite.
- **ci-base.yml** builds/publishes 4 content-tagged images
  (`dev|release|cov|tools`-`<hash>`) to GHCR on hashed-input changes + weekly
  cron. `ci-image` job resolves tags → `@sha256` digests; waits up to 40 min
  when the diff touches image inputs.
- **images.yml** publishes release images per tag/PR env; `ox-cli.yml` is
  path-filtered (only ox-relevant diffs). `pr-env-sweep` hourly cleans stale
  PR environments.
- Rust lanes share one compile: `rust-build` produces `rust-bins` +
  `nextest-archive` artifacts consumed by `api-rust` (5 shards),
  `db-dialects`, `vcs-server`, `e2e-stack`, `actions-e2e`, `rpc-sync`.
  `rust-artifacts-cleanup` deletes them after consumers finish.
- `docker-ci-images` builds api/web(/runner compile-gate) images once;
  `compose-smoke` (3 dialects), `smoke-protocol`, `helm` consume the tarball.
- `coverage-weighted` runs the full instrumented llvm-cov suite + web coverage
  + weighted gate (floor 0.70) — the only coverage gate.

## Measured timing (main run 50154512919, head cac1f721 — a docs-only merge)

| job | duration |
|---|---|
| coverage-weighted | 27 min |
| db-dialects | 22 min |
| build-metrics | 17 min (push-only baseline; PR-gated internally) |
| rust-build | 11 min |
| api-rust shards | 4–9 min each |
| docker-ci-images | 8 min |
| dead-code | 8 min |
| web-octane | 5 min |
| e2e-stack | 4 min |
| web-browser | 2 min |
| everything else | ≤3 min |

Critical path ≈ ci-image → rust-build (11m) → db-dialects (22m) ≈ 33+ min;
coverage-weighted (27m) runs parallel but is the single longest job.

Run health (last 50 ci.yml runs): 26 success / 21 cancelled (superseded
pushes, expected with cancel-in-progress) / 3 failure.

## Candidate improvement areas (input to brainstorm)

1. **Path-aware gating / docs-only fast lane.** ci.yml has zero path
   awareness: a docs-only PR burns all 44 checks (~35–45 min wall, full
   runner spend). Job-level `if:` skips report "skipped" → count as passing
   for required checks (repo docs already rely on this for
   rust-artifacts-cleanup). Precedent: build-metrics' internal gate,
   ox-cli.yml/images.yml path filters. Needs careful path→job mapping
   (scripts/**, .github/**, Cargo.* must stay full-CI; .ox-agent skill
   materialization feeds rpc-sync's skill-sync-check).
2. **coverage-weighted is the long pole (27 min).** Options: split rust-cov
   and web-cov collection into parallel jobs + aggregator; risk-gate it to
   coverage-relevant diffs; or reduce frequency (changes a required gate —
   product decision). Docs-only skip falls out of (1) for free.
3. **db-dialects (22 min)** runs dialect probes + workflow_conformance on
   real pg/mysql every PR. Candidate for path-gating to DB/API-touching
   diffs, or splitting probe vs conformance.
4. **Job hygiene.** Most jobs lack `timeout-minutes` (default 360 — a hung
   job burns 6 h). Several host jobs inline the `rm -rf` FAT_DIRS disk-free
   step while `scripts/ci-free-disk.sh` does more (toolcache, docker
   prune) — e2e-stack/compose-smoke/smoke-protocol/helm/docker-ci-images/
   ci-base bake could unify on the script.
5. **Considered and likely rejected:** matrix-ifying web-octane's serial
   vitest shards / web-browser shards (jobs already 5 min/2 min — matrix
   overhead exceeds gain); splitting the `edited` trigger (rare event);
   baking e2e-stack's Playwright+apt into an image (host-job docker/localhost
   constraint is deliberate); compressing the docker-ci-images tarball
   (marginal).

## Constraints / facts that bound the design

- Required-check semantics: ruleset requires every ci.yml job name + images
  `meta`; matrix legs required by expanded name. Any job/matrix rename or
  removal MUST update ruleset 22764294 in the same change (documented
  procedure in docs/TESTING.md).
- Squash-only merges, linear history; commit subjects SemVer-prefixed;
  no AI attribution.
- ci-base content hash covers Cargo.*/crates manifests/bun manifests/
  docker/ci-base/scripts/ci-image-tag.sh — image-input PRs serialize behind
  a bake leg (up to 40 min ci-image wait).
- Fork PRs: read-only token — no publishes, no artifact cleanup, no wait.
