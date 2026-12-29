#!/usr/bin/env bash
# Check the TLA+ models under formal/ with TLC, each configuration against the
# result listed below. A mutant must fail for the property it is meant to
# break: any other result, a parse error or a timeout fails this script.
#
# Usage: TLA2TOOLS_JAR=<path to tla2tools.jar> scripts/check-models.sh [CONFIG...]
#   CONFIG  check only these, such as MC_fixed (default: all)
set -euo pipefail

# module | configuration | expected result
#   pass                     no error found
#   violates NAME            the invariant NAME is violated
#   violates-action NAME     the action property NAME is violated
#   violates-liveness        the temporal property is violated; TLC does not
#                            name it, so list only one in the configuration
MODELS='
LspReload  | MC_fixed                     | pass
LspReload  | MC_fixed5                    | pass
LspReload  | MC_current                   | violates NoOlderOverwrite
LspReload  | MC_mutant_no_gen_check       | violates NoOlderOverwrite
LspReload  | MC_mutant_quiescent          | violates QuiescentFresh
LspLoad    | MC_load_inside               | pass
LspLoad    | MC_load_inside_edit          | pass
LspLoad    | MC_load_above                | pass
LspLoad    | MC_load_none                 | pass
LspLoad    | MC_load_panic                | pass
LspLoad    | MC_load_panic_edit           | pass
LspLoad    | MC_load_answered             | pass
LspLoad    | MC_load_above_lost           | pass
LspLoad    | MC_load_none_lost            | pass
LspLoad    | MC_load_above_summary        | pass
LspLoad    | MC_load_outside_summary      | pass
LspLoad    | MC_load_outside_panic_inside | pass
LspLoad    | MC_load_outside_panic_above  | pass
LspLoad    | MC_load_outside_panic_none   | pass
LspLoad    | MC_load_mutant_reload_gen    | violates QuiescentConsistent
LspLoad    | MC_load_mutant_disc_gen      | violates QuiescentConsistent
LspLoad    | MC_load_mutant_disc_repo     | violates-action RepoNotRediscovered
LspLoad    | MC_load_mutant_panic         | violates PanicShown
LspLoad    | MC_load_mutant_root          | violates QuiescentConsistent
LspLoad    | MC_load_mutant_lost_drop     | violates NoLostDiscovery
LspLoad    | MC_load_mutant_lost_none     | violates NoLostDiscovery
LspLoad    | MC_load_mutant_lost_above    | violates NoLostDiscovery
LspLoad    | MC_load_mutant_outrun        | violates NoLostDiscovery
LspLoad    | MC_load_mutant_disc_known    | violates QuiescentConsistent
LspLoad    | MC_load_mutant_no_retry      | violates NavInSnapshot
LspLoad    | MC_load_mutant_same_gen      | violates-liveness
LspBuffers | MC_buffers                     | pass
LspBuffers | MC_buffers_discovery           | pass
LspBuffers | MC_buffers_panic_open          | pass
LspBuffers | MC_buffers_panic_edit          | pass
LspBuffers | MC_buffers_mutant_reread       | violates LastPublishOpen
LspBuffers | MC_buffers_mutant_close        | violates LastPublishClosed
LspBuffers | MC_buffers_mutant_fifo         | violates LastPublishOpen
LspBuffers | MC_buffers_mutant_first_load   | violates LastPublishOpen
LspBuffers | MC_buffers_mutant_live_error   | violates LastPublishOpen
LspBuffers | MC_buffers_mutant_live_failure | violates LastPublishOpen
'
LIMIT_SECONDS=120

fail() {
  echo "check-models: $*" >&2
  exit 1
}

table() { sed -e '/^$/d' -e 's/ *| */|/g' -e 's/ *$//' <<<"$MODELS"; }

[ -n "${TLA2TOOLS_JAR:-}" ] || fail "set TLA2TOOLS_JAR to the path of tla2tools.jar (see docs/contributing.md)"
[ -f "$TLA2TOOLS_JAR" ] || fail "no such file: $TLA2TOOLS_JAR"
jar=$(cd "$(dirname "$TLA2TOOLS_JAR")" && pwd)/$(basename "$TLA2TOOLS_JAR")

cd "$(dirname "${BASH_SOURCE[0]}")/../formal/lid-lsp"

listed=$(table | cut -d'|' -f2)
for cfg in *.cfg; do
  grep -qxF "${cfg%.cfg}" <<<"$listed" || fail "$cfg has no expected result in scripts/check-models.sh"
done
for name in "$@"; do
  grep -qxF "$name" <<<"$listed" || fail "$name is not a configuration in scripts/check-models.sh"
done

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

# TLC with a time limit; macOS has no `timeout`.
tlc() {
  perl -e 'alarm shift; exec @ARGV or die "cannot run $ARGV[0]: $!\n"' "$LIMIT_SECONDS" \
    java -XX:+UseParallelGC -cp "$jar" tlc2.TLC "$@"
}

failed=0
while IFS='|' read -r module cfg expected; do
  if [ $# -gt 0 ] && [[ " $* " != *" $cfg "* ]]; then
    continue
  fi
  name=${expected#* }
  # One worker where a violation is expected: the first one found is then
  # always the same.
  workers=1
  case $expected in
    pass) code=0 message='No error has been found' workers=auto ;;
    'violates '*) code=12 message="Invariant $name is violated" ;;
    'violates-action '*) code=13 message="Action property $name is violated" ;;
    violates-liveness) code=13 message='Temporal properties were violated' ;;
    *) fail "$cfg: unknown expected result '$expected'" ;;
  esac
  start=$SECONDS
  got=0
  tlc -workers "$workers" -metadir "$tmp/$cfg" -config "$cfg.cfg" "$module.tla" \
    >"$tmp/$cfg.log" 2>&1 </dev/null || got=$?
  if [ "$got" -eq "$code" ] && grep -qF "$message" "$tmp/$cfg.log"; then
    echo "ok    $module $cfg: $expected ($((SECONDS - start)) s)"
  else
    failed=1
    echo "FAIL  $module $cfg: expected $expected, TLC exited with $got"
    [ "$got" -ne 142 ] || echo "      stopped after $LIMIT_SECONDS s"
    sed 's/^/      /' "$tmp/$cfg.log"
  fi
done < <(table)
exit "$failed"
