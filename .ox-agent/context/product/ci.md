# CI pipeline reference

Merge gate: `.github/workflows/ci.yml` — every job is a required check
(ruleset 22764294) plus `images.yml`'s `meta`. A `changes` job classifies
each event diff (`scripts/ci-docs-only.sh`): docs/records-only changes
skip the heavy lanes (skipped required checks count as passing — see
`docs/TESTING.md` "Docs lane" and
`context/decisions/adr-2026-01-01-ci-docs-only-fast-lane.md`); everything
else runs the full suite (~35–45 min wall; measured 2026-12-17).

Long poles (main run 50154512919): `coverage-weighted` 27m (llvm-cov
instrumented suite + web coverage, floor 0.70), `db-dialects` 22m (pg/mysql
service probes + workflow_conformance), `build-metrics` 17m (push baseline,
PR-gated internally), `rust-build` 11m → feeds `api-rust`×5, `db-dialects`,
`vcs-server`, `e2e-stack`, `actions-e2e`, `rpc-sync` via same-run artifacts.

Rust lanes run in content-tagged self-owned images
(`ghcr.io/<owner>/oxidean-ci:{dev,release,cov,tools}-<hash>`) built by
`ci-base.yml` from `docker/ci-base/Dockerfile`; `ci-image` resolves tags to
@sha256 digests and waits ≤40 min when image inputs changed. No cross-run
Rust cache by design — the image is the immutable dep cache; only
`type=gha` BuildKit layers persist (for image builds themselves).

Job-level `if:` skips report "skipped" and count as passing for required
checks (see `rust-artifacts-cleanup`). Path-filtered *workflows* are
deliberately excluded from the ruleset — a required check that never runs
blocks forever.

Adding/renaming/removing a ci.yml job or matrix value requires updating
the ruleset's check list in the same change — procedure in
docs/TESTING.md#required-status-checks-merge-gate.
