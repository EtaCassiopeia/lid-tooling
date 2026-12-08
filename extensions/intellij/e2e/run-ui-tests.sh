#!/usr/bin/env bash
# Run the real-IDE suite: start IntelliJ with the plugin on a fresh copy of
# the shared fixture, wait for the Remote Robot server, run `uiTest`, then
# shut the IDE down. Needs lid-lsp and lidc built (LID_BIN_DIR, default
# <repo>/target/debug). On Linux without a display, run under xvfb-run.
set -euo pipefail

here="$(cd "$(dirname "$0")/.." && pwd)"
fixture="$here/../test-fixtures/lid-project"
project="$(mktemp -d "${TMPDIR:-/tmp}/lid-ij-XXXXXX")"
project="$(cd "$project" && pwd -P)"
cp -R "$fixture/." "$project/"
log="${UI_IDE_LOG:-$project.ide.log}"

cd "$here"
./gradlew --no-daemon -q runIdeForUiTests -PlidProject="$project" >"$log" 2>&1 &
ide=$!
cleanup() {
  pkill -P "$ide" 2>/dev/null || true
  kill "$ide" 2>/dev/null || true
  # The IDE runs as a grandchild of Gradle.
  pkill -f "idea.paths.selector.*runIdeForUiTests|robot-server.port=8082" 2>/dev/null || true
}
trap cleanup EXIT

echo "waiting for the IDE (log: $log)"
for _ in $(seq 1 600); do
  if curl -sf http://127.0.0.1:8082 >/dev/null 2>&1; then break; fi
  if ! kill -0 "$ide" 2>/dev/null; then echo "IDE exited early"; tail -40 "$log"; exit 1; fi
  sleep 1
done
curl -sf http://127.0.0.1:8082 >/dev/null || { echo "robot server never came up"; tail -40 "$log"; exit 1; }

./gradlew --no-daemon uiTest -PlidProject="$project"
