#!/usr/bin/env bash
# Imports the Developer ID Application certificate and the App Store Connect
# API key used for notarization into an ephemeral CI keychain, then exports
# APPLE_SIGNING_IDENTITY and APPLE_API_KEY_PATH for the Tauri bundler.

set -euo pipefail
set +x

: "${MACOS_CERTIFICATE_P12_BASE64:?MACOS_CERTIFICATE_P12_BASE64 is required}"
: "${MACOS_CERTIFICATE_PASSWORD:?MACOS_CERTIFICATE_PASSWORD is required}"
: "${APPLE_API_KEY_P8:?APPLE_API_KEY_P8 is required}"
: "${RUNNER_TEMP:?RUNNER_TEMP is required}"
: "${GITHUB_ENV:?GITHUB_ENV is required}"

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
intermediate_cer="${script_dir}/certs/DeveloperIDG2CA.cer"
intermediate_sha1="5B45F61068B29FCC8FFFF1A7E99B78DA9E9C4635"

signing_dir="${RUNNER_TEMP}/aqbot-macos-signing"
keychain_path="${signing_dir}/aqbot-signing.keychain-db"
certificate_p12="${signing_dir}/developer-id.p12"
api_key_path="${signing_dir}/AuthKey.p8"
keychain_password="$(openssl rand -hex 32)"

{
  echo "AQBOT_SIGNING_DIR=${signing_dir}"
  echo "AQBOT_SIGNING_KEYCHAIN=${keychain_path}"
} >> "${GITHUB_ENV}"

mkdir -p "${signing_dir}"
chmod 700 "${signing_dir}"

printf '%s' "${MACOS_CERTIFICATE_P12_BASE64}" | tr -d '\r\n ' | base64 -D > "${certificate_p12}"
chmod 600 "${certificate_p12}"

# The API key secret is stored base64-encoded; accept a raw PEM as well.
if [[ "${APPLE_API_KEY_P8}" == *"-----BEGIN PRIVATE KEY-----"* ]]; then
  printf '%s\n' "${APPLE_API_KEY_P8}" > "${api_key_path}"
else
  printf '%s' "${APPLE_API_KEY_P8}" | tr -d '\r\n ' | base64 -D > "${api_key_path}"
fi
chmod 600 "${api_key_path}"
if ! grep -q -- "-----BEGIN PRIVATE KEY-----" "${api_key_path}"; then
  echo "APPLE_API_KEY_P8 did not decode to a PEM private key." >&2
  exit 1
fi

security create-keychain -p "${keychain_password}" "${keychain_path}"
security set-keychain-settings -lut 21600 "${keychain_path}"
security unlock-keychain -p "${keychain_password}" "${keychain_path}"
security import "${certificate_p12}" \
  -k "${keychain_path}" \
  -f pkcs12 \
  -P "${MACOS_CERTIFICATE_PASSWORD}" \
  -T /usr/bin/codesign \
  -T /usr/bin/security
rm -f "${certificate_p12}"

# codesign needs the full chain; the .p12 may not carry the intermediate.
if ! security find-certificate -a -Z -c "Developer ID Certification Authority" "${keychain_path}" \
  | grep -q "${intermediate_sha1}"; then
  security import "${intermediate_cer}" -k "${keychain_path}" -t cert
fi

security set-key-partition-list \
  -S apple-tool:,apple:,codesign: \
  -s \
  -k "${keychain_password}" \
  "${keychain_path}" >/dev/null

current_keychains=()
while IFS= read -r item; do
  item="${item#"${item%%[![:space:]]*}"}"
  item="${item%"${item##*[![:space:]]}"}"
  item="${item#\"}"
  item="${item%\"}"
  [[ -n "${item}" ]] && current_keychains+=("${item}")
done < <(security list-keychains -d user)
security list-keychains -d user -s "${keychain_path}" "${current_keychains[@]}"

identities="$(
  security find-identity -v -p codesigning "${keychain_path}" \
    | sed -n 's/^ *[0-9][0-9]*) [0-9A-F]\{40\} "\(Developer ID Application: .*\)"$/\1/p'
)"
identity_count="$(printf '%s' "${identities}" | grep -c . || true)"
if [[ "${identity_count}" != "1" ]]; then
  echo "Expected exactly one valid Developer ID Application identity, found ${identity_count}." >&2
  security find-identity -p codesigning "${keychain_path}" >&2 || true
  exit 1
fi

{
  echo "APPLE_SIGNING_IDENTITY=${identities}"
  echo "APPLE_API_KEY_PATH=${api_key_path}"
} >> "${GITHUB_ENV}"

echo "Imported ${identities} into an ephemeral CI keychain."
