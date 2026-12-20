#!/usr/bin/env bash
# verify.sh stage `explorer-bundle`: the 3D explorer's TypeScript viewer (web/explorer) must typecheck,
# pass its unit tests, have no known-vulnerable runtime dependency, and its committed build output
# (src/api/explorer_assets/) must equal a fresh build and fit the size budget (build.mjs --check).
# No Node, or no network to install the pinned deps, prints `SKIPPED explorer-bundle: ...` and exits 0
# (verify.sh lists it in skips.txt); drift or a failing check exits 1. The Rust build never needs Node.
set -uo pipefail
cd "$(dirname "$0")/../web/explorer"
skip() { echo "SKIPPED explorer-bundle: $1"; exit 0; }
command -v node >/dev/null 2>&1 || skip "node not installed"
command -v npm >/dev/null 2>&1 || skip "npm not installed"
node -e 'process.exit(+process.versions.node.split(".")[0] >= 22 ? 0 : 1)' || skip "node >= 22 needed (built-in TypeScript test runner)"
if [ ! -d node_modules/.bin ]; then
  npm ci --ignore-scripts --no-audit --no-fund >/dev/null 2>&1 || skip "npm ci failed (offline?)"
fi
rc=0
npx tsc --noEmit || rc=1
node --test test/ || rc=1
node build.mjs --check || rc=1
# Licence check: the shipped runtime dependency must stay MIT and be credited in the bundle.
[ "$(node -p 'require("./node_modules/three/package.json").license')" = "MIT" ] || { echo "three.js licence changed"; rc=1; }
head -c 200 ../../src/api/explorer_assets/explorer.js | grep -q 'three.js .*MIT' || { echo "three.js notice missing from the bundle"; rc=1; }
audit=$(npm audit --omit=dev 2>&1); arc=$?
if [ $arc -ne 0 ]; then
  if printf '%s' "$audit" | grep -qiE 'ENOTFOUND|EAI_AGAIN|network|ECONNREFUSED|ETIMEDOUT'; then echo "SKIPPED explorer-bundle audit: registry unreachable"; else printf '%s\n' "$audit"; rc=1; fi
fi
exit $rc
