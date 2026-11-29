//! Reuse Registry npx Agents that the user already installed globally.
//!
//! `npm i -g pi-acp` (or `bun add -g`) puts a launcher next to the package
//! manager's global `node_modules`. When the Registry entry's package is found
//! there, AQBot starts that launcher instead of asking to install the pinned
//! version through npx. Like a local Grok CLI, the installed version is the
//! user's choice and is not compared with the Registry pin.

use crate::registry::{
    exact_npm_package_spec, read_json_file, select_npm_bin, NpxDist, ResolvedLaunch,
    GROK_NPM_MARKER,
};
use aqbot_process::command_path::find_executable;
use std::path::{Path, PathBuf};

/// Global package directories that own the launchers in `bin_dir`:
/// npm on Unix (`<prefix>/bin` → `<prefix>/lib/node_modules`), npm on Windows
/// (`%APPDATA%\npm` → `%APPDATA%\npm\node_modules`) and Bun
/// (`~/.bun/bin` → `~/.bun/install/global/node_modules`).
fn global_package_dirs(bin_dir: &Path, package: &str) -> Vec<PathBuf> {
    let mut dirs = vec![bin_dir.join("node_modules").join(package)];
    if let Some(prefix) = bin_dir.parent() {
        dirs.push(prefix.join("lib/node_modules").join(package));
        dirs.push(prefix.join("install/global/node_modules").join(package));
    }
    dirs
}

/// The launcher name a package manifest declares for `package`.
fn manifest_bin_name(manifest: &serde_json::Value, package: &str) -> Option<String> {
    if manifest
        .get("bin")
        .is_some_and(serde_json::Value::is_string)
    {
        return package.rsplit('/').next().map(str::to_string);
    }
    select_npm_bin(manifest, package).map(|(name, _)| name)
}

/// On Unix the launcher is a symlink into the package; refuse launchers that
/// resolve somewhere else so a same-named unrelated CLI is never picked up.
/// Windows npm writes `.cmd` shims that cannot be followed, so the owning
/// `node_modules` entry next to them is the evidence instead.
fn launcher_belongs_to_package(launcher: &Path, package_dir: &Path) -> bool {
    if cfg!(windows) {
        return true;
    }
    let (Ok(target), Ok(root)) = (
        std::fs::canonicalize(launcher),
        std::fs::canonicalize(package_dir),
    ) else {
        return false;
    };
    target.starts_with(root)
}

/// Find a global install of the Registry npx package in `bin_dirs`.
pub(crate) fn resolve_global_npm_bin(
    npx: &NpxDist,
    bin_dirs: &[PathBuf],
    pathext: Option<&str>,
) -> Option<ResolvedLaunch> {
    let (package, _) = exact_npm_package_spec(&npx.package)?;
    for bin_dir in bin_dirs {
        for package_dir in global_package_dirs(bin_dir, package) {
            let Some(manifest) = read_json_file(&package_dir.join("package.json")) else {
                continue;
            };
            if manifest.get("name").and_then(|value| value.as_str()) != Some(package) {
                continue;
            }
            let Some(bin_name) = manifest_bin_name(&manifest, package) else {
                continue;
            };
            let Some(launcher) = find_executable(&bin_name, std::slice::from_ref(bin_dir), pathext)
            else {
                continue;
            };
            if !launcher_belongs_to_package(&launcher, &package_dir) {
                continue;
            }
            let mut env = npx.env.clone();
            env.remove(GROK_NPM_MARKER);
            return Some(ResolvedLaunch {
                command: launcher.to_string_lossy().into_owned(),
                args: npx.args.clone(),
                env,
                kind: "binary".into(),
            });
        }
    }
    None
}

/// [`resolve_global_npm_bin`] against the login-shell PATH and well-known
/// install directories.
pub(crate) fn resolve_default_global_npm_bin(npx: &NpxDist) -> Option<ResolvedLaunch> {
    let pathext = cfg!(windows)
        .then(|| std::env::var("PATHEXT").ok())
        .flatten();
    resolve_global_npm_bin(
        npx,
        &crate::command_resolve::default_search_dirs(),
        pathext.as_deref(),
    )
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::os::unix::fs::PermissionsExt;

    struct GlobalPrefix {
        _root: tempfile::TempDir,
        bin: PathBuf,
        lib: PathBuf,
    }

    fn npm_prefix() -> GlobalPrefix {
        let root = tempfile::tempdir().unwrap();
        let bin = root.path().join("bin");
        let lib = root.path().join("lib/node_modules");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::create_dir_all(&lib).unwrap();
        GlobalPrefix {
            _root: root,
            bin,
            lib,
        }
    }

    fn install(prefix: &GlobalPrefix, package: &str, bin: serde_json::Value, link: &str) {
        let package_dir = prefix.lib.join(package);
        std::fs::create_dir_all(package_dir.join("dist")).unwrap();
        let manifest = serde_json::json!({ "name": package, "version": "0.0.1", "bin": bin });
        std::fs::write(package_dir.join("package.json"), manifest.to_string()).unwrap();
        let target = package_dir.join("dist/index.js");
        std::fs::write(&target, "#!/usr/bin/env node\n").unwrap();
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::os::unix::fs::symlink(&target, prefix.bin.join(link)).unwrap();
    }

    fn npx(package: &str) -> NpxDist {
        NpxDist {
            package: package.into(),
            args: vec!["--acp".into()],
            env: HashMap::from([("KEEP".into(), "1".into())]),
        }
    }

    #[test]
    fn globally_installed_npm_package_is_reused_with_registry_args() {
        let prefix = npm_prefix();
        install(
            &prefix,
            "pi-acp",
            serde_json::json!({ "pi-acp": "dist/index.js" }),
            "pi-acp",
        );

        let launch = resolve_global_npm_bin(&npx("pi-acp@0.0.33"), &[prefix.bin.clone()], None)
            .expect("global pi-acp");

        assert_eq!(launch.command, prefix.bin.join("pi-acp").to_string_lossy());
        assert_eq!(launch.args, ["--acp"]);
        assert_eq!(launch.env.get("KEEP").map(String::as_str), Some("1"));
        assert_eq!(launch.kind, "binary");
    }

    #[test]
    fn scoped_package_uses_the_declared_bin_name() {
        let prefix = npm_prefix();
        install(
            &prefix,
            "@scope/agent-cli",
            serde_json::json!({ "agent": "dist/index.js" }),
            "agent",
        );

        let launch =
            resolve_global_npm_bin(&npx("@scope/agent-cli@1.2.3"), &[prefix.bin.clone()], None)
                .expect("scoped global package");
        assert_eq!(launch.command, prefix.bin.join("agent").to_string_lossy());
    }

    #[test]
    fn string_bin_uses_the_package_name() {
        let prefix = npm_prefix();
        install(
            &prefix,
            "solo-agent",
            serde_json::json!("dist/index.js"),
            "solo-agent",
        );

        assert!(
            resolve_global_npm_bin(&npx("solo-agent@1.0.0"), &[prefix.bin.clone()], None).is_some()
        );
    }

    #[test]
    fn unrelated_launcher_with_the_same_name_is_ignored() {
        let prefix = npm_prefix();
        install(
            &prefix,
            "pi-acp",
            serde_json::json!({ "pi-acp": "dist/index.js" }),
            "other",
        );
        let impostor = prefix.bin.join("pi-acp");
        std::fs::write(&impostor, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&impostor, std::fs::Permissions::from_mode(0o755)).unwrap();

        assert!(
            resolve_global_npm_bin(&npx("pi-acp@0.0.33"), &[prefix.bin.clone()], None).is_none()
        );
    }

    #[test]
    fn missing_or_variable_spec_is_not_resolved() {
        let prefix = npm_prefix();
        assert!(
            resolve_global_npm_bin(&npx("pi-acp@0.0.33"), &[prefix.bin.clone()], None).is_none()
        );
        install(
            &prefix,
            "pi-acp",
            serde_json::json!({ "pi-acp": "dist/index.js" }),
            "pi-acp",
        );
        assert!(
            resolve_global_npm_bin(&npx("pi-acp@latest"), &[prefix.bin.clone()], None).is_none()
        );
    }
}
