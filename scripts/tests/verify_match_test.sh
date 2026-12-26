#!/usr/bin/env bash
# Exercise the real stage bookkeeping without compiling Rust or touching shared results.
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
cd "$tmp"
mkdir scripts tests bin
cp "$root/scripts/verify.sh" scripts/
touch tests/example.rs
cat >bin/cargo <<'STUB'
#!/usr/bin/env bash
case "${!#}" in
  'matching subset') echo 'test result: ok. 1 passed; 0 failed; 1 filtered out' ;;
  absent) echo 'test result: ok. 0 passed; 0 failed; 2 filtered out' ;;
  *) echo 'original failure'; exit 1 ;;
esac
STUB
chmod +x bin/cargo
export PATH="$tmp/bin:$PATH"
verify() { bash scripts/verify.sh "$@"; }
if verify --only t:example; then exit 1; fi
verify --failed --match 'matching subset'
if verify --only t:example --match absent; then exit 1; fi
grep -qx FAIL target/verify-match/STATUS
grep -qx FAIL target/verify/STATUS
grep -qx 'original failure' target/verify/t_example/log
if verify --failed; then exit 1; fi
printf 'arch\tFAIL\t0\nt:haystack_search\tPASS\t1\n' >target/verify/summary.tsv
printf '%s\n' 'import sys' 'sys.exit(0)' >scripts/arch-check.py
verify --failed
grep -q '^t:haystack_search' target/verify/summary.tsv
grep -q '^arch.*PASS' target/verify/summary.tsv
echo 'PASS filtered verification isolation'
