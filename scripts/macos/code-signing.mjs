import { spawnSync } from "node:child_process";
import { chmodSync, copyFileSync, existsSync, mkdtempSync, rmSync } from "node:fs";
import os from "node:os";
import path from "node:path";

import {
  DEVELOPER_ID_G2_CERTIFICATE,
  DEVELOPER_ID_G2_SHA1,
  findDeveloperIdIdentities,
} from "./signing-identity.mjs";

const repository = "AQBot-Desktop/AQBot";
const requiredSecrets = [
  "MACOS_CERTIFICATE_P12_BASE64",
  "MACOS_CERTIFICATE_PASSWORD",
  "APPLE_API_ISSUER_ID",
  "APPLE_API_KEY_ID",
  "APPLE_API_KEY_P8",
];

function fail(message) {
  throw new Error(message);
}

function execute(command, args, options = {}) {
  const result = spawnSync(command, args, {
    encoding: "utf8",
    env: { ...process.env, ...options.env },
    stdio: options.inherit ? "inherit" : ["ignore", "pipe", "pipe"],
  });
  if (result.error) fail(`${command} failed: ${result.error.message}`);
  if (result.status !== 0 && !options.allowFailure) {
    const detail = `${result.stderr ?? ""}`.trim();
    fail(`${command} ${args[0] ?? ""} failed${detail ? `: ${detail}` : ""}`);
  }
  return result;
}

function loginKeychain() {
  const output = execute("security", ["default-keychain", "-d", "user"]).stdout.trim();
  return output.replace(/^"(.*)"$/, "$1");
}

function hasIntermediate(keychain) {
  const result = execute(
    "security",
    ["find-certificate", "-a", "-Z", "-c", "Developer ID Certification Authority", keychain],
    { allowFailure: true },
  );
  return result.status === 0 && result.stdout.includes(DEVELOPER_ID_G2_SHA1);
}

function ensureIntermediate(keychain) {
  if (hasIntermediate(keychain)) return;
  execute("security", ["import", DEVELOPER_ID_G2_CERTIFICATE, "-k", keychain, "-t", "cert"]);
  console.log("Imported Apple Developer ID Certification Authority (G2).");
}

function option(name) {
  const index = process.argv.indexOf(name);
  return index >= 0 ? process.argv[index + 1] : undefined;
}

async function readHiddenLine(prompt) {
  if (!process.stdin.isTTY) {
    fail("No TTY for the password prompt; set MACOS_CERTIFICATE_PASSWORD instead.");
  }
  process.stdout.write(prompt);
  process.stdin.setRawMode(true);
  process.stdin.resume();
  process.stdin.setEncoding("utf8");
  return new Promise((resolve, reject) => {
    let value = "";
    const onData = (chunk) => {
      for (const char of chunk) {
        if (char === "\r" || char === "\n") {
          cleanup();
          process.stdout.write("\n");
          resolve(value);
          return;
        }
        if (char === "\u0003") {
          cleanup();
          reject(new Error("Cancelled."));
          return;
        }
        if (char === "\u007f") value = value.slice(0, -1);
        else value += char;
      }
    };
    const cleanup = () => {
      process.stdin.off("data", onData);
      process.stdin.setRawMode(false);
      process.stdin.pause();
    };
    process.stdin.on("data", onData);
  });
}

async function importP12(keychain) {
  const p12 = option("--p12") ?? process.env.MACOS_CERTIFICATE_P12;
  if (!p12) {
    fail("Pass the Developer ID .p12 with --p12 <path> (or MACOS_CERTIFICATE_P12).");
  }
  if (!existsSync(p12)) fail(`Certificate file not found: ${p12}`);
  const password = process.env.MACOS_CERTIFICATE_PASSWORD
    ?? await readHiddenLine(`Password for ${path.basename(p12)}: `);

  execute("security", [
    "import",
    p12,
    "-k",
    keychain,
    "-f",
    "pkcs12",
    "-P",
    password,
    "-T",
    "/usr/bin/codesign",
    "-T",
    "/usr/bin/security",
  ]);
  console.log(`Imported ${path.basename(p12)} into the login keychain.`);
}

function verifyIdentity(identity) {
  const temporary = mkdtempSync(path.join(os.tmpdir(), "aqbot-codesign-check-"));
  const executable = path.join(temporary, "codesign-check");
  try {
    copyFileSync("/usr/bin/true", executable);
    chmodSync(executable, 0o755);
    execute("codesign", [
      "--force",
      "--sign",
      identity.hash,
      "--identifier",
      "top.aqbot.desktop.codesign-check",
      "--timestamp=none",
      executable,
    ]);
    execute("codesign", ["--verify", "--strict", "--verbose=2", executable]);
  } finally {
    rmSync(temporary, { force: true, recursive: true });
  }
}

function verifySecrets() {
  const auth = execute("gh", ["auth", "status"], { allowFailure: true });
  if (auth.status !== 0) {
    console.warn("gh is not authenticated; skipped the GitHub Actions secret check.");
    return;
  }
  const output = execute("gh", ["secret", "list", "--repo", repository]).stdout;
  const names = new Set(output.trim().split("\n").filter(Boolean).map((line) => line.split(/\s+/)[0]));
  const missing = requiredSecrets.filter((name) => !names.has(name));
  if (missing.length) fail(`GitHub Actions secrets missing in ${repository}: ${missing.join(", ")}`);
  console.log(`GitHub Actions signing secrets are present in ${repository}.`);
}

function verify() {
  const keychain = loginKeychain();
  const [identity] = findDeveloperIdIdentities(keychain);
  if (!identity) {
    fail("No valid Developer ID Application identity in the login keychain. Run `pnpm macos:signing:setup`.");
  }
  verifyIdentity(identity);
  console.log(`Developer ID signing identity is valid: ${identity.name} (${identity.hash})`);
  verifySecrets();
}

async function setup() {
  const keychain = loginKeychain();
  ensureIntermediate(keychain);
  if (findDeveloperIdIdentities(keychain).length === 0) await importP12(keychain);
  verify();
}

try {
  if (process.platform !== "darwin") fail("macOS code signing can only be configured on macOS.");
  const command = process.argv[2];
  if (command === "setup") await setup();
  else if (command === "verify") verify();
  else fail("Usage: code-signing.mjs <setup [--p12 <path>]|verify>");
} catch (error) {
  console.error(error instanceof Error ? error.message : String(error));
  process.exit(1);
}
