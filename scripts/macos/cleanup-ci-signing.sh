#!/usr/bin/env bash

set -euo pipefail
set +x

source "$(dirname "${BASH_SOURCE[0]}")/ci-run-with-timeout.sh"

if [[ -n "${AQBOT_SIGNING_KEYCHAIN:-}" && -f "${AQBOT_SIGNING_KEYCHAIN}" ]]; then
  run_with_timeout 30 security delete-keychain "${AQBOT_SIGNING_KEYCHAIN}" >/dev/null 2>&1 \
    || echo "Warning: failed to delete signing keychain (non-fatal)." >&2
fi

# Also removes the App Store Connect API key written next to the keychain.
if [[ -n "${AQBOT_SIGNING_DIR:-}" && "${AQBOT_SIGNING_DIR}" == "${RUNNER_TEMP:-}/aqbot-macos-signing" ]]; then
  rm -rf "${AQBOT_SIGNING_DIR}"
fi
