//! Guard against console windows flashing on Windows.
//!
//! Every child process AQBot starts on Windows must go through
//! `aqbot_process::std_command` / `aqbot_process::tokio_command` (or call
//! `HideConsoleWindow::hide_console_window`), otherwise each spawn of a
//! console program such as `where`, `git` or `node` pops up a terminal window.
//!
//! This test scans the workspace sources for raw `Command::new(` calls. The
//! only allowed ones are listed in [`ALLOWED`] together with the reason they
//! can never run on Windows (platform-gated or test-only code).

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

const PATTERN: &str = "Command::new(";

/// Files allowed to contain raw `Command::new(` calls, with the exact count.
const ALLOWED: &[(&str, usize, &str)] = &[
    ("src/diagnostics.rs", 1, "Linux-only crash dialog"),
    ("src/lib.rs", 1, "macOS-only osascript error dialog"),
    (
        "src/selection_toolbar/long_text_tests.rs",
        1,
        "test-only subprocess",
    ),
    (
        "src/selection_toolbar/capture/macos.rs",
        1,
        "macOS-only screencapture",
    ),
    ("src/commands/acp/git.rs", 1, "test-only git fixture"),
    (
        "crates/core/src/mcp_client.rs",
        3,
        "Unix-only login shell PATH probe and test-only commands",
    ),
    ("crates/core/src/repo/cli_config.rs", 1, "Linux-only which"),
    (
        "crates/acp-client/src/shell_path.rs",
        1,
        "Unix-only login shell PATH probe",
    ),
];

/// Directories that are not scanned (`build.rs` files are skipped as well).
/// - `target`: build output.
/// - `tests`: integration tests never ship in the app.
/// - `crates/process`: the helper itself.
/// - `crates/open-agent-sdk`: vendored SDK that hides console windows on its
///   own (see `tools/command_runner.rs` and `mcp/client.rs`) and must not
///   depend on internal crates.
fn is_skipped_dir(relative: &Path) -> bool {
    let name = relative.file_name().and_then(|n| n.to_str()).unwrap_or("");
    matches!(name, "target" | "tests" | "node_modules" | "gen")
        || relative == Path::new("crates/process")
        || relative == Path::new("crates/open-agent-sdk")
}

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("resolve src-tauri workspace root")
}

fn collect_rs_files(root: &Path, dir: &Path, out: &mut Vec<PathBuf>) {
    let entries = fs::read_dir(dir).unwrap_or_else(|e| panic!("read {}: {e}", dir.display()));
    for entry in entries {
        let path = entry.expect("read dir entry").path();
        let relative = path.strip_prefix(root).expect("path under root");
        if path.is_dir() {
            if !is_skipped_dir(relative) {
                collect_rs_files(root, &path, out);
            }
        } else if path.extension().is_some_and(|ext| ext == "rs")
            // Build scripts run at compile time and never ship in the app.
            && path.file_name().is_some_and(|name| name != "build.rs")
        {
            out.push(path);
        }
    }
}

#[test]
fn background_processes_use_console_hiding_helpers() {
    let root = workspace_root();
    let mut files = Vec::new();
    collect_rs_files(&root, &root, &mut files);
    assert!(
        files
            .iter()
            .any(|p| p.ends_with("crates/core/src/mcp_client.rs")),
        "scan did not reach crate sources under {}",
        root.display()
    );

    let found: BTreeMap<String, usize> = files
        .iter()
        .filter_map(|path| {
            let text = fs::read_to_string(path).ok()?;
            let count = text.matches(PATTERN).count();
            let relative = path.strip_prefix(&root).ok()?;
            let key = relative.to_string_lossy().replace('\\', "/");
            (count > 0).then_some((key, count))
        })
        .collect();

    let mut problems = Vec::new();
    for (file, count) in &found {
        match ALLOWED.iter().find(|(allowed, _, _)| allowed == file) {
            Some((_, allowed, _)) if count <= allowed => {}
            Some((_, allowed, _)) => problems.push(format!(
                "{file}: {count} raw `{PATTERN}` calls, only {allowed} allowed"
            )),
            None => problems.push(format!("{file}: {count} raw `{PATTERN}` calls")),
        }
    }

    assert!(
        problems.is_empty(),
        "Raw child-process construction would flash a console window on Windows.\n\
         Use aqbot_process::std_command / aqbot_process::tokio_command instead.\n\
         If the call can never run on Windows (cfg-gated or test-only), add it to \
         ALLOWED in {} with the reason.\n\n{}",
        file!(),
        problems.join("\n")
    );
}

#[test]
fn allow_list_has_no_stale_entries() {
    let root = workspace_root();
    let stale: Vec<String> = ALLOWED
        .iter()
        .filter_map(|(file, allowed, _)| {
            let text = fs::read_to_string(root.join(file)).unwrap_or_default();
            let count = text.matches(PATTERN).count();
            (count != *allowed).then(|| format!("{file}: expected {allowed}, found {count}"))
        })
        .collect();
    assert!(
        stale.is_empty(),
        "Update ALLOWED in {} to match the sources:\n{}",
        file!(),
        stale.join("\n")
    );
}
