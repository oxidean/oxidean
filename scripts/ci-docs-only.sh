#!/usr/bin/env bash
# Docs-lane classifier for ci.yml's `changes` job.
#
# Reads changed repo paths on stdin (one per line). Exit 0 when EVERY path
# is documentation/records — the caller may skip the heavy CI lanes.
# Exit 1 on the first non-docs path, on empty input, or on any uncertainty:
# the classifier can only ever over-run (full CI), never under-run.
#
# Lane contract: docs/TESTING.md "docs lane" +
# .ox-agent/context/decisions/adr-2026-01-01-ci-docs-only-fast-lane.md.
set -euo pipefail

saw=0
while IFS= read -r f; do
  [ -z "$f" ] && continue
  saw=1
  case "$f" in
    # Validated by checks that live in gated lanes — a docs-only edit must
    # still run them: docs/openapi.yaml → rpc-sync openapi-sync;
    # docs/CLI-PARITY.md → rpc-sync check-cli-parity;
    # docs/FEATURE-FLAGS.md → oxidean-core experiment_docs test (api-rust);
    # docs/actions/compatibility.md → oxidean-api actions_compat_doc test.
    docs/openapi.yaml|docs/CLI-PARITY.md|docs/FEATURE-FLAGS.md|\
docs/actions/compatibility.md) exit 1 ;;
    # ox-agent materialized/functional assets — skills, schemas, workflows,
    # pipelines, lifecycle, integrations, lock + config files, and dotfiles
    # (.gitignore/.gitattributes control what git tracks under .ox-agent/).
    .ox-agent/.*|.ox-agent/skills/*|.ox-agent/schemas/*|.ox-agent/workflows/*|\
.ox-agent/pipelines/*|.ox-agent/lifecycle/*|.ox-agent/integrations/*|\
.ox-agent/assets.lock|.ox-agent/config.yaml|.ox-agent/framework.yaml|\
.ox-agent/policy.yaml) exit 1 ;;
    # Everything else under .ox-agent/ is records: work items, context docs,
    # discussions, durable input requests, root markdown.
    .ox-agent/*) ;;
    docs/*) ;;
    # Code trees — even *.md inside stays full CI
    # (crates/oxidean-cli/skill/SKILL.md is include_str!'d into binaries).
    crates/*|apps/*|packages/*|scripts/*|deploy/*|docker/*|.github/*|.config/*) exit 1 ;;
    *.md|*.mdx|*.mdc) ;;
    LICENSE*|COPYING*|NOTICE*) ;;
    *) exit 1 ;;
  esac
done

# Empty diff = nothing proven docs-only → full CI.
[ "$saw" = 1 ]
