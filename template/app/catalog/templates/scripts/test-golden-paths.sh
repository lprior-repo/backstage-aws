#!/usr/bin/env bash
# End-to-end verification of every golden-path template, offline:
#   1. render each template with the real scaffolder (Jest dry-run)
#   2. in each rendered repo: lint, unit tests, arm64 package, Terraform
#      fmt/validate/test, actionlint, shellcheck
#   3. optionally (MOTO=1, needs moto_server on :5055) apply/destroy the stacks
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
app="$(cd "$here/../../.." && pwd)"
out="${GOLDEN_PATH_RENDER_DIR:-$(mktemp -d)}"
export GOLDEN_PATH_RENDER_DIR="$out"

(cd "$app" && CI=true node .yarn/releases/yarn-4.13.0.cjs workspace backend backstage-cli package test src/templates)

for repo in "$out"/*/; do
  echo "== $(basename "$repo")" >&2
  (
    cd "$repo"
    [[ -f Cargo.toml && ! -f Cargo.lock ]] && cargo generate-lockfile
    make check
    command -v actionlint >/dev/null && actionlint -no-color .github/workflows/*.yml
    command -v shellcheck >/dev/null && shellcheck scripts/*.sh
  )
done
echo "golden paths ok: $out" >&2
