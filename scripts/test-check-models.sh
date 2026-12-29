#!/usr/bin/env bash
# Tests of check-models.sh: it must reject every result but the listed one.
#
# Usage: TLA2TOOLS_JAR=<path to tla2tools.jar> scripts/test-check-models.sh
set -euo pipefail

repo=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
failed=0

# case_ NAME EXIT TEXT EDIT [CONFIG...]: run a copy of the script and the
# models, changed by EDIT, and expect its exit status and TEXT in its output.
case_() {
  local name=$1 want=$2 text=$3 edit=$4 got=0 out
  shift 4
  rm -rf "$tmp/repo"
  mkdir -p "$tmp/repo/scripts"
  cp "$repo/scripts/check-models.sh" "$tmp/repo/scripts/"
  cp -R "$repo/formal" "$tmp/repo/formal"
  (cd "$tmp/repo" && eval "$edit")
  out=$(bash "$tmp/repo/scripts/check-models.sh" "$@" 2>&1) || got=$?
  if [ "$got" -eq "$want" ] && grep -qF "$text" <<<"$out"; then
    echo "ok    $name"
  else
    failed=1
    printf 'FAIL  %s: exit %s, expected %s with "%s"\n%s\n' "$name" "$got" "$want" "$text" "$out"
  fi
}

# relist CONFIG RESULT: change the listed result of a configuration.
# shellcheck disable=SC2329  # called through eval
relist() {
  sed "s/\(| $1 *|\).*/\1 $2/" scripts/check-models.sh >s && mv s scripts/check-models.sh
}

case_ "a listed result passes" 0 "ok    LspReload MC_fixed: pass" true MC_fixed
case_ "a listed violation passes" 0 "ok    LspReload MC_mutant_quiescent" true MC_mutant_quiescent
case_ "a violation of another invariant fails" 1 "expected violates QuiescentFresh, TLC exited with 12" \
  'relist MC_current "violates QuiescentFresh"' MC_current
case_ "a violation listed as a pass fails" 1 "expected pass, TLC exited with 12" \
  'relist MC_current pass' MC_current
case_ "a pass listed as a violation fails" 1 "expected violates NoOlderOverwrite, TLC exited with 0" \
  'relist MC_fixed "violates NoOlderOverwrite"' MC_fixed
case_ "an unknown invariant fails" 1 "FAIL  LspReload MC_fixed" \
  'echo "INVARIANT NoSuchInvariant" >>formal/lid-lsp/MC_fixed.cfg' MC_fixed
case_ "a syntax error fails" 1 "FAIL  LspReload MC_mutant_quiescent" \
  'echo "Broken ==" >formal/lid-lsp/LspReload.tla' MC_mutant_quiescent
case_ "a timeout fails" 1 "stopped after 1 s" \
  'sed "s/^LIMIT_SECONDS=.*/LIMIT_SECONDS=1/" scripts/check-models.sh >s && mv s scripts/check-models.sh
   sed "s/MaxEvents = 5/MaxEvents = 9/" formal/lid-lsp/MC_fixed5.cfg >c && mv c formal/lid-lsp/MC_fixed5.cfg' MC_fixed5
case_ "an unlisted configuration fails" 1 "MC_extra.cfg has no expected result" \
  'cp formal/lid-lsp/MC_fixed.cfg formal/lid-lsp/MC_extra.cfg' MC_fixed
case_ "a listed configuration without a file fails" 1 "FAIL  LspReload MC_fixed" \
  'rm formal/lid-lsp/MC_fixed.cfg' MC_fixed
case_ "an unknown name fails" 1 "MC_typo is not a configuration" true MC_typo

# The path of the jar is relative to the caller's directory.
cd "$(dirname "$TLA2TOOLS_JAR")"
TLA2TOOLS_JAR=$(basename "$TLA2TOOLS_JAR")
case_ "a relative jar path works" 0 "ok    LspReload MC_fixed: pass" true MC_fixed
exit "$failed"
