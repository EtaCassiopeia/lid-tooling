#!/usr/bin/env bash
# Re-test pass 1's missed mutants against the conformance harness only, so the
# result measures what the harness adds over each package's own tests.
set -euo pipefail
args=()
while IFS= read -r m; do
  [[ -z "$m" ]] && continue
  esc=$(printf '%s' "$m" | python3 -c 'import re,sys; print(re.escape(sys.stdin.read()))')
  args+=(--re "^${esc}\$")
done < "${1:-mutants.out/missed.txt}"
cp "${1:-mutants.out/missed.txt}" "${TMPDIR:-/tmp}/pass1-missed.txt"
exec cargo mutants -j 4 --test-package lid-conformance --timeout 300 "${args[@]}" --output "${TMPDIR:-/tmp}/mutants-pass2"
