import { spawnSync } from "node:child_process";
import path from "node:path";
import { fileURLToPath } from "node:url";

export const DEVELOPER_ID_PREFIX = "Developer ID Application:";
export const DEVELOPER_ID_G2_SHA1 = "5B45F61068B29FCC8FFFF1A7E99B78DA9E9C4635";
export const DEVELOPER_ID_G2_CERTIFICATE = path.join(
  path.dirname(fileURLToPath(import.meta.url)),
  "certs",
  "DeveloperIDG2CA.cer",
);

/**
 * Parses `security find-identity -v -p codesigning` output into
 * `{ hash, name }` entries, keeping only valid Developer ID Application
 * identities in keychain order.
 */
export function parseDeveloperIdIdentities(output) {
  const identities = [];
  for (const line of output.split("\n")) {
    const match = line.match(/^\s*\d+\)\s+([0-9A-F]{40})\s+"(.+)"\s*$/);
    if (!match) continue;
    const [, hash, name] = match;
    if (name.startsWith(DEVELOPER_ID_PREFIX)) identities.push({ hash, name });
  }
  return identities;
}

export function findDeveloperIdIdentities(keychain) {
  const args = ["find-identity", "-v", "-p", "codesigning"];
  if (keychain) args.push(keychain);
  const result = spawnSync("security", args, { encoding: "utf8" });
  if (result.error || result.status !== 0) return [];
  return parseDeveloperIdIdentities(result.stdout);
}

/**
 * Returns the identity used to sign macOS builds, or undefined when none is
 * available. `override` (a name or SHA-1 hash) always wins.
 */
export function resolveSigningIdentity(override, keychain) {
  if (override) return { hash: override, name: override };
  return findDeveloperIdIdentities(keychain)[0];
}
