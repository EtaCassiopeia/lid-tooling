#!/usr/bin/env bash
# Check that JETBRAINS_MARKETPLACE_TOKEN (passed as TOKEN) is accepted by the
# JetBrains Marketplace upload endpoint, without uploading anything.
#
#   TOKEN=... scripts/check-jetbrains-token.sh
#
# The request carries no plugin file, so nothing can be uploaded. A rejected
# token answers 401 or 403; an accepted one fails validation of the missing
# file instead (400, 415 or 422). Any other answer, or no answer, fails: the
# token was not shown to work.
#
# Observed against the real endpoint: a valid token gets HTTP 400 (the
# release-credentials run 49438329662, 2026-12-15, logged it). A bogus token
# gets 403 "Authentication Failed: token is invalid", and a missing
# Authorization header gets 403 "Access Denied". So 400 vs 403 tells the cases
# apart; 415 and 422 stay accepted in case the Marketplace moves the
# missing-file refusal to another validation status. The body is not parsed.
# JETBRAINS_UPLOAD_URL overrides the endpoint
# (for scripts/test-check-jetbrains-token.sh).
set -euo pipefail

url=${JETBRAINS_UPLOAD_URL:-https://plugins.jetbrains.com/api/updates/upload}

if [ -z "${TOKEN:-}" ]; then
  echo "::error::JETBRAINS_MARKETPLACE_TOKEN is not set"; exit 1
fi

# Bounded, so an endpoint that never answers fails in seconds, not when the
# runner's job limit hits.
status=$(curl -s -o /dev/null -w '%{http_code}' \
  --connect-timeout 10 --max-time 30 \
  -H "Authorization: Bearer ${TOKEN}" \
  -X POST "${url}") || {
  echo "::error::cannot reach the JetBrains upload endpoint"; exit 1
}
echo "upload endpoint answered HTTP ${status}"

case "${status}" in
  401|403)
    echo "::error::JETBRAINS_MARKETPLACE_TOKEN was rejected (HTTP ${status})"; exit 1 ;;
  400|415|422)
    echo "the token was accepted (the missing file was refused with HTTP ${status})" ;;
  *)
    echo "::error::cannot verify JETBRAINS_MARKETPLACE_TOKEN: unexpected HTTP ${status}"; exit 1 ;;
esac
