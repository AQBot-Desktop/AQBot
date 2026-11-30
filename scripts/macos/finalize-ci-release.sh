#!/usr/bin/env bash
# Verifies the Developer ID signature and notarization of the macOS app built
# by Tauri, then notarizes and staples the DMG (Tauri only notarizes the .app)
# and replaces the DMG that tauri-action uploaded to the draft release.
#
# Usage: finalize-ci-release.sh <rust-target> <release-tag>

set -euo pipefail
set +x

target="${1:?rust target is required}"
tag="${2:?release tag is required}"
: "${APPLE_SIGNING_IDENTITY:?APPLE_SIGNING_IDENTITY is required}"
: "${APPLE_API_KEY_PATH:?APPLE_API_KEY_PATH is required}"
: "${APPLE_API_KEY:?APPLE_API_KEY is required}"
: "${APPLE_API_ISSUER:?APPLE_API_ISSUER is required}"
: "${GH_TOKEN:?GH_TOKEN is required}"

bundle_dir="src-tauri/target/${target}/release/bundle"
app_path="$(find "${bundle_dir}/macos" -maxdepth 1 -type d -name '*.app' -print -quit)"
dmg_path="$(find "${bundle_dir}/dmg" -maxdepth 1 -type f -name '*.dmg' -print -quit)"
test -n "${app_path}" || { echo "No .app bundle found in ${bundle_dir}/macos" >&2; exit 1; }
test -n "${dmg_path}" || { echo "No .dmg found in ${bundle_dir}/dmg" >&2; exit 1; }

echo "::group::Verify app signature and notarization"
codesign --verify --deep --strict --verbose=2 "${app_path}"
details="$(codesign --display --verbose=4 "${app_path}" 2>&1)"
grep -F "Authority=Developer ID Application:" <<<"${details}"
grep -E "flags=0x[0-9a-f]+\(runtime\)" <<<"${details}"
grep -E "^Timestamp=" <<<"${details}"
xcrun stapler validate "${app_path}"
spctl --assess --type execute --verbose=4 "${app_path}"
echo "::endgroup::"

echo "::group::Sign, notarize and staple DMG"
if ! codesign --verify --strict "${dmg_path}" 2>/dev/null; then
  codesign --force --sign "${APPLE_SIGNING_IDENTITY}" --timestamp "${dmg_path}"
fi
xcrun notarytool submit "${dmg_path}" \
  --key "${APPLE_API_KEY_PATH}" \
  --key-id "${APPLE_API_KEY}" \
  --issuer "${APPLE_API_ISSUER}" \
  --wait \
  --timeout 45m
xcrun stapler staple "${dmg_path}"
xcrun stapler validate "${dmg_path}"
spctl --assess --type open --context context:primary-signature --verbose=4 "${dmg_path}"
echo "::endgroup::"

dmg_name="$(basename "${dmg_path}")"
if ! gh release view "${tag}" --json assets --jq '.assets[].name' | grep -Fxq "${dmg_name}"; then
  echo "Release ${tag} has no asset named ${dmg_name}; refusing to upload a duplicate DMG." >&2
  exit 1
fi
gh release upload "${tag}" "${dmg_path}" --clobber
echo "Replaced ${dmg_name} on release ${tag} with the notarized DMG."
