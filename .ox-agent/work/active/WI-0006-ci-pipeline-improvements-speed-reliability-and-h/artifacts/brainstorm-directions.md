# WI-0006 brainstorm — CI improvement directions

Divergent pass over the discovery findings, then convergent pick. Self-driven
per requester instruction — no await_input; disagreement preserved below.

## D1 — Docs-only fast lane (recommended)

Add a `changes` job that classifies the PR/push diff; gate the heavy lanes
with `if: needs.changes.outputs.docs_only != 'true'`.

- Docs lane = every changed path matches: `docs/**` (except
  `docs/openapi.yaml` — generated, drift-checked by rpc-sync), `*.md`/`*.mdx`/
  `*.mdc` anywhere except `.ox-agent` materialized dirs (`skills`, `schemas`,
  `workflows`, `pipelines`, `lifecycle`, `integrations`), `.ox-agent/work/**`,
  `.ox-agent/context/**`, `LICENSE*`. Anything else → full CI.
- Skipped required checks report "skipped" → pass (repo already relies on
  this). `needs:` chains cascade: skipping `rust-build` auto-skips
  api-rust/db-dialects/vcs-server/e2e-stack/actions-e2e/rpc-sync; skipping
  `docker-ci-images` auto-skips compose-smoke/smoke-protocol/helm.
- Always-on set (cheap or doc-input-consuming): makefile-lint, ci-image,
  commit-lint, rust-fmt, compose, selfhost-example (reads
  docs/CONFIGURATION.md), route-coverage, browser-coverage.
- `workflow_dispatch` and zero-diff/unknown events → full CI (fail-safe).
- Tradeoffs: new `changes` job must join the ruleset required list in the
  same PR (repo rule; also prevents a classifier failure from silently
  green-lighting skipped lanes). False-negative direction is safe: uncertain
  paths run full CI. False-positive risk mitigated by conservative allowlist.
- Win: docs/records-only PRs drop from ~35–45 min / 44 checks to ~2–3 min /
  ~10 checks. #305-class PRs (docs + WI records) qualify.

## D2 — Tiered path gating beyond docs (deferred)

Split "code" into rust/web/db/ci-config tiers. Rejected for this PR:
RPC types are generated Rust→TS, so most code PRs legitimately touch both
sides; tier boundaries leak and misclassification risk is real. Revisit if
D1 proves the gate pattern and a concrete tier emerges.

## D3 — coverage-weighted parallel split (deferred)

Split rust llvm-cov collection and web coverage into parallel jobs + a
weighted-gate aggregator. Saves est. 5–8 min wall on the 27-min long pole.
Cost: new required check names → ruleset update, more moving parts, and the
rust instrumented build remains the dominant cost regardless. Better as a
follow-up if D1 lands cleanly.

## D4 — Job hygiene bundle (recommended, ships with D1)

- `timeout-minutes` on every job lacking one (default 360 → a hung lane
  burns 6 h). Generous bounds sized ~2–3× observed durations.
- Replace inline `sudo rm -rf` disk-free blocks in e2e-stack,
  compose-smoke, smoke-protocol, helm, docker-ci-images, and ci-base's bake
  with `scripts/ci-free-disk.sh` — the script already exists, does more
  (toolcache + docker prune), and its own comment acknowledges the inline
  duplication.

## D5 — db-dialects gating or split (deferred)

22-min job on every PR. Path-gating to `crates/**`-touching diffs buys
little (most PRs touch crates); splitting probe vs conformance adds a runner
for ~10 min wall. The docs lane already removes it from docs PRs. Revisit
with real data after D1.

## Convergent decision

Ship **D1 + D4** as one PR: "ci: docs-only fast lane + job hygiene". D2/D3/D5
recorded as deferred options — each is independently shippable later.
