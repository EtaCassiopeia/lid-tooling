#!/usr/bin/env bash
# Offline checks of install.sh's checksum handling and of its rollback.
#
# curl is replaced by a stub on PATH, so no network is used. STUB_MODE says
# what the stub serves as a .sha256 file, and STUB_FAILBIN which binary gets
# that answer (the others get a valid checksum). Each case starts with an
# existing lidc in the install directory and checks what the script left there.
# mv is replaced too, by one that fails to install the binary STUB_MV_FAIL names.
#
# Usage: bash scripts/test-install.sh

set -uo pipefail

here=$(cd "$(dirname "$0")" && pwd)
installer="$here/../install.sh"
stub=$(mktemp -d)
trap 'rm -rf "$stub"' EXIT

cat > "$stub/curl" <<'EOF'
#!/usr/bin/env bash
# Answers `curl -fsSL URL -o FILE` like a release download.
url="" out=""
while [[ $# -gt 0 ]]; do
  case "$1" in
    -o) out="$2"; shift 2 ;;
    -*) shift ;;
    *)  url="$1"; shift ;;
  esac
done
if [[ "$url" != *.sha256 ]]; then
  printf 'new binary' > "$out"
  exit 0
fi
asset=$(basename "${url%.sha256}")
mode=valid
if [[ -z "${STUB_FAILBIN:-}" || "$asset" == "${STUB_FAILBIN}-"* ]]; then mode=$STUB_MODE; fi
if command -v sha256sum >/dev/null 2>&1; then sum=$(sha256sum "${out%.sha256}"); else sum=$(shasum -a 256 "${out%.sha256}"); fi
sum=${sum%% *}
case "$mode" in
  missing)   echo "curl: (22) The requested URL returned error: 404" >&2; exit 22 ;;
  mismatch)  printf '%064d  %s\n' 0 "$asset" > "$out" ;;
  malformed) printf 'not-a-checksum  %s\n' "$asset" > "$out" ;;
  star)      printf '%s *%s\n' "$sum" "$asset" > "$out" ;;
  valid)     printf '%s  %s\n' "$sum" "$asset" > "$out" ;;
esac
EOF
cat > "$stub/mv" <<EOF
#!/usr/bin/env bash
# The real mv, except that installing \$STUB_MV_FAIL fails: the one move whose
# source and destination both have that name (a backup or a restore does not).
from="\${@: -2:1}" to="\${@: -1}"
if [[ -n "\${STUB_MV_FAIL:-}" && "\${from##*/}" == "\$STUB_MV_FAIL" && "\${to##*/}" == "\$STUB_MV_FAIL" ]]; then
  echo "mv: \$to: Operation not permitted" >&2
  exit 1
fi
exec "$(command -v mv)" "\$@"
EOF
chmod +x "$stub/curl" "$stub/mv"

failures=0

# report LABEL PROBLEMS...
report() {
  local label=$1
  shift
  if [[ $# -eq 0 ]]; then
    echo "ok   $label"
  else
    echo "FAIL $label - $*"
    failures=$((failures + 1))
  fi
}

# test_case MODE FAILBIN EXPECT ERROR_LIKE INSTALLER_FLAGS...
#   EXPECT is "install" (every requested binary installed) or "untouched"
#   (the script fails with ERROR_LIKE and the install directory is as before).
test_case() {
  local mode=$1 failbin=$2 expect=$3 error_like=$4
  shift 4
  local dir err status=0 problems=()
  dir=$(mktemp -d)
  printf 'old binary' > "$dir/lidc"
  err=$(PATH="$stub:$PATH" STUB_MODE="$mode" STUB_FAILBIN="$failbin" \
    bash "$installer" --version v9.9.9 --dir "$dir" "$@" 2>&1 >/dev/null) || status=$?

  local wanted=(lidc)
  for flag in "$@"; do
    case "$flag" in
      --mcp) wanted+=(lid-mcp) ;;
      --lsp) wanted+=(lid-lsp) ;;
    esac
  done

  if [[ "$expect" == install ]]; then
    [[ $status -eq 0 ]] || problems+=("failed ($status): $err")
    for bin in "${wanted[@]}"; do
      [[ -x "$dir/$bin" && "$(cat "$dir/$bin")" == "new binary" ]] || problems+=("$bin was not installed")
    done
  else
    if [[ $status -eq 0 ]]; then problems+=("did not fail")
    elif [[ "$err" != *$error_like* ]]; then problems+=("wrong error: $err")
    fi
    [[ "$(cat "$dir/lidc")" == "old binary" ]] || problems+=("lidc was replaced")
    local left
    left=$(cd "$dir" && ls)
    [[ "$left" == lidc ]] || problems+=("install dir holds: $(echo $left)")
  fi
  rm -rf "$dir"

  report "$mode${failbin:+ ($failbin)}${*:+ $*}" ${problems[@]+"${problems[@]}"}
}

# rollback_case FAILBIN EXISTING INSTALLER_FLAGS...
#   Installing FAILBIN fails; the EXISTING binaries (space-separated) must be as
#   they were, and nothing else left in the install directory.
rollback_case() {
  local failbin=$1 existing=$2
  shift 2
  local dir err status=0 problems=()
  dir=$(mktemp -d)
  for bin in $existing; do printf 'old %s' "$bin" > "$dir/$bin"; done
  err=$(PATH="$stub:$PATH" STUB_MODE=valid STUB_MV_FAIL="$failbin" \
    bash "$installer" --version v9.9.9 --dir "$dir" "$@" 2>&1 >/dev/null) || status=$?

  [[ $status -ne 0 ]] || problems+=("did not fail")
  [[ "$err" == *"Could not install $failbin"* ]] || problems+=("wrong error: $err")
  for bin in $existing; do
    [[ "$(cat "$dir/$bin" 2>&1)" == "old $bin" ]] || problems+=("$bin is not the previous one")
  done
  local left
  left=$(cd "$dir" && echo *)
  [[ "$left" == "$existing" ]] || problems+=("install dir holds: $left")
  rm -rf "$dir"
  report "failed install of $failbin over $existing" ${problems[@]+"${problems[@]}"}
}

# upgrade_case: replacing existing binaries leaves no backups behind.
upgrade_case() {
  local dir status=0 problems=()
  dir=$(mktemp -d)
  printf 'old lidc' > "$dir/lidc"
  printf 'old lid-mcp' > "$dir/lid-mcp"
  PATH="$stub:$PATH" STUB_MODE=valid bash "$installer" --version v9.9.9 --dir "$dir" --mcp >/dev/null 2>&1 || status=$?
  [[ $status -eq 0 ]] || problems+=("failed ($status)")
  [[ "$(cat "$dir/lidc" "$dir/lid-mcp")" == "new binarynew binary" ]] || problems+=("a binary was not replaced")
  local left
  left=$(cd "$dir" && echo *)
  [[ "$left" == "lid-mcp lidc" ]] || problems+=("install dir holds: $left")
  rm -rf "$dir"
  report "upgrade leaves no backups" ${problems[@]+"${problems[@]}"}
}

test_case valid     ""      install   ""
test_case star      ""      install   ""
test_case valid     ""      install   ""                    --mcp --lsp
test_case mismatch  ""      untouched "Checksum mismatch for lidc-"
test_case malformed ""      untouched "Malformed checksum file"
test_case missing   ""      untouched "404"
# All or nothing: a bad checksum for any requested binary installs none of them.
test_case mismatch  lid-mcp untouched "Checksum mismatch for lid-mcp-" --mcp
test_case missing   lid-lsp untouched "404"                 --mcp --lsp
test_case malformed lid-mcp untouched "Malformed checksum file" --mcp --lsp
# A binary that cannot be moved into place puts back the ones before it.
rollback_case lid-mcp "lid-mcp lidc" --mcp
rollback_case lid-lsp "lid-mcp lidc" --mcp --lsp
rollback_case lid-lsp "lidc"         --mcp --lsp
rollback_case lidc    "lidc"
upgrade_case

if [[ $failures -gt 0 ]]; then
  echo "$failures install.sh check(s) failed"
  exit 1
fi
echo "all install.sh checks passed"
