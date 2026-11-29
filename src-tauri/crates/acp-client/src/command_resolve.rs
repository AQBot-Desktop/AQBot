//! Resolve ACP Agent commands to executables the way the Agent will be run.
//!
//! Registry planning, availability probes and process launches all go through
//! this module so they agree on whether a command exists. Lookups use the
//! login-shell PATH (GUI apps inherit a minimal PATH on macOS) plus the
//! install directories of common Agent CLIs, and apply Windows PATHEXT rules
//! so npm `.cmd` launchers such as `npx.cmd` can be started directly.

use aqbot_process::command_path::find_executable;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Minimum age before a user-initiated lookup re-reads the login-shell PATH.
const SHELL_PATH_REFRESH_MIN_AGE: Duration = Duration::from_secs(5);

/// Install directories used by Agent CLIs and Node.js package managers that
/// are frequently missing from the PATH a GUI app sees.
fn well_known_bin_dirs(home: Option<&Path>) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(home) = home {
        for relative in [
            ".grok/bin",
            ".opencode/bin",
            ".local/bin",
            ".cargo/bin",
            ".bun/bin",
            ".npm-global/bin",
            ".volta/bin",
            ".deno/bin",
        ] {
            dirs.push(home.join(relative));
        }
        if cfg!(target_os = "macos") {
            dirs.push(home.join("Library/pnpm"));
        } else if cfg!(target_os = "linux") {
            dirs.push(home.join(".local/share/pnpm"));
        } else if cfg!(windows) {
            dirs.push(home.join("scoop/shims"));
        }
    }
    if cfg!(windows) {
        if let Some(app_data) = std::env::var_os("APPDATA") {
            dirs.push(PathBuf::from(app_data).join("npm"));
        }
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            let local = PathBuf::from(local);
            dirs.push(local.join("pnpm"));
            dirs.push(local.join("Microsoft/WinGet/Links"));
        }
    } else {
        dirs.push(PathBuf::from("/opt/homebrew/bin"));
        dirs.push(PathBuf::from("/usr/local/bin"));
    }
    dirs
}

fn home_dir() -> Option<PathBuf> {
    dirs::home_dir().or_else(|| std::env::var_os("HOME").map(PathBuf::from))
}

/// PATH entries followed by the well-known install directories, deduplicated.
pub(crate) fn search_dirs_for(path_value: &str, home: Option<&Path>) -> Vec<PathBuf> {
    let mut seen = HashSet::new();
    std::env::split_paths(path_value)
        .filter(|dir| !dir.as_os_str().is_empty())
        .chain(well_known_bin_dirs(home))
        .filter(|dir| seen.insert(dir.clone()))
        .collect()
}

/// Search directories for the current login-shell PATH.
pub(crate) fn default_search_dirs() -> Vec<PathBuf> {
    search_dirs_for(&crate::shell_path::get_shell_path(), home_dir().as_deref())
}

fn env_value<'a>(env: &'a HashMap<String, String>, key: &str) -> Option<&'a str> {
    if cfg!(windows) {
        env.iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(key))
            .map(|(_, value)| value.as_str())
    } else {
        env.get(key).map(String::as_str)
    }
}

fn process_pathext() -> Option<String> {
    cfg!(windows)
        .then(|| std::env::var("PATHEXT").ok())
        .flatten()
}

/// Resolve `command` for a process whose environment is `env`.
///
/// An explicit `PATH` in `env` wins over the login-shell PATH, matching what
/// the launched process will see.
pub(crate) fn resolve_for_env(
    command: &str,
    env: &HashMap<String, String>,
    shell_path: &str,
) -> Option<PathBuf> {
    let path_value = env_value(env, "PATH").unwrap_or(shell_path);
    let pathext = env_value(env, "PATHEXT")
        .map(str::to_string)
        .or_else(process_pathext);
    find_executable(
        command,
        &search_dirs_for(path_value, home_dir().as_deref()),
        pathext.as_deref(),
    )
}

/// Resolve a CLI name to an absolute path using the cached login-shell PATH
/// and well-known install directories.
pub(crate) fn resolve_command_path(command: &str) -> Option<String> {
    find_executable(
        command,
        &default_search_dirs(),
        process_pathext().as_deref(),
    )
    .map(|path| path.to_string_lossy().into_owned())
}

/// Re-read the login-shell PATH so a CLI installed while AQBot is running is
/// found. Rate-limited; cheap to call before user-initiated lookups.
pub fn refresh_shell_path() {
    refreshed_shell_path();
}

/// Refresh the login-shell PATH (rate-limited) and return it.
pub(crate) fn refreshed_shell_path() -> String {
    crate::shell_path::refresh_shell_path(SHELL_PATH_REFRESH_MIN_AGE)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_executable(path: &Path) {
        std::fs::write(path, "#!/bin/sh\nexit 0\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
    }

    fn executable_name(command: &str) -> String {
        if cfg!(windows) {
            format!("{command}.cmd")
        } else {
            command.to_string()
        }
    }

    #[test]
    fn search_dirs_keep_path_order_and_append_install_dirs_once() {
        let home = PathBuf::from("/home/agent-user");
        let path_value = std::env::join_paths([
            PathBuf::from("/first"),
            home.join(".opencode/bin"),
            PathBuf::from("/second"),
        ])
        .unwrap();
        let dirs = search_dirs_for(path_value.to_str().unwrap(), Some(&home));

        assert_eq!(
            &dirs[..3],
            [
                PathBuf::from("/first"),
                home.join(".opencode/bin"),
                PathBuf::from("/second"),
            ]
        );
        assert_eq!(
            dirs.iter()
                .filter(|dir| **dir == home.join(".opencode/bin"))
                .count(),
            1
        );
        assert!(dirs.contains(&home.join(".bun/bin")));
        assert!(dirs.contains(&home.join(".npm-global/bin")));
    }

    #[test]
    fn explicit_agent_path_overrides_the_shell_path() {
        let shell_dir = tempfile::tempdir().unwrap();
        let agent_dir = tempfile::tempdir().unwrap();
        let command = format!("aqbot-resolve-{}", uuid::Uuid::new_v4());
        write_executable(&shell_dir.path().join(executable_name(&command)));
        let expected = agent_dir.path().join(executable_name(&command));
        write_executable(&expected);

        let env = HashMap::from([(
            "PATH".to_string(),
            agent_dir.path().to_string_lossy().into_owned(),
        )]);
        let shell_path = shell_dir.path().to_string_lossy().into_owned();

        assert_eq!(resolve_for_env(&command, &env, &shell_path), Some(expected));
        assert_eq!(
            resolve_for_env(&command, &HashMap::new(), &shell_path),
            Some(shell_dir.path().join(executable_name(&command)))
        );
    }

    #[test]
    fn missing_command_is_not_resolved() {
        let dir = tempfile::tempdir().unwrap();
        let command = format!("aqbot-missing-{}", uuid::Uuid::new_v4());
        assert_eq!(
            resolve_for_env(&command, &HashMap::new(), &dir.path().to_string_lossy()),
            None
        );
    }
}
