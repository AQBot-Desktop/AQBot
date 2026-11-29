//! Locate executables on a PATH-style search list.
//!
//! `std::process::Command` only appends `.exe` when it looks up an
//! extension-less program on Windows, so npm/pnpm launchers such as
//! `npx.cmd` or `opencode.cmd` are never found by name. These helpers apply
//! the PATHEXT rules explicitly so callers can hand an absolute path to
//! `Command`, and they keep Unix lookups free of a `which` subprocess.
//!
//! The candidate builders are platform-neutral so both layouts can be unit
//! tested on any host; only [`find_executable`] consults the current OS.

use std::path::{Path, PathBuf};

/// Default `PATHEXT` used when the environment does not define one.
pub const DEFAULT_WINDOWS_PATHEXT: &str = ".COM;.EXE;.BAT;.CMD";

/// Whether `command` is a bare program name that needs PATH/PATHEXT lookup on
/// Windows: no directory separator and no extension of its own.
pub fn is_bare_windows_command(command: &str) -> bool {
    !command.trim().is_empty()
        && !command.contains(['/', '\\'])
        && Path::new(command).extension().is_none()
}

/// Extensions to try for an extension-less Windows command, in priority order.
///
/// `npx`/`npm` prefer `.cmd`: Node.js ships both `npx` (a POSIX shell script)
/// and `npx.cmd`, and only the latter is runnable from a Windows process.
pub fn windows_executable_extensions(command: &str, pathext: Option<&str>) -> Vec<String> {
    let mut extensions: Vec<String> = Vec::new();
    let mut push = |raw: &str| {
        let mut normalized = raw.trim().to_ascii_lowercase();
        if normalized.is_empty() {
            return;
        }
        if !normalized.starts_with('.') {
            normalized.insert(0, '.');
        }
        if !extensions.contains(&normalized) {
            extensions.push(normalized);
        }
    };

    if matches!(command.to_ascii_lowercase().as_str(), "npx" | "npm") {
        push(".cmd");
    }
    for ext in pathext.unwrap_or(DEFAULT_WINDOWS_PATHEXT).split(';') {
        push(ext);
    }
    extensions
}

/// Candidate files for a bare Windows command across `dirs`, following PATH
/// order first and PATHEXT order within each directory.
pub fn windows_command_candidates<I>(command: &str, dirs: I, pathext: Option<&str>) -> Vec<PathBuf>
where
    I: IntoIterator<Item = PathBuf>,
{
    if !is_bare_windows_command(command) {
        return Vec::new();
    }
    let extensions = windows_executable_extensions(command, pathext);
    dirs.into_iter()
        .filter(|dir| !dir.as_os_str().is_empty())
        .flat_map(|dir| {
            extensions
                .iter()
                .map(move |ext| dir.join(format!("{command}{ext}")))
        })
        .collect()
}

/// Find `command` in `dirs` using the current platform's executable rules.
///
/// A command that already contains a directory separator is returned as-is
/// when it points to an executable file. Unix requires an execute bit;
/// Windows expands extension-less names with `pathext` (or the default).
pub fn find_executable(command: &str, dirs: &[PathBuf], pathext: Option<&str>) -> Option<PathBuf> {
    let command = command.trim();
    if command.is_empty() {
        return None;
    }
    if command.contains(['/', '\\']) {
        let path = PathBuf::from(command);
        return is_executable_file(&path).then_some(path);
    }

    if cfg!(windows) && is_bare_windows_command(command) {
        return windows_command_candidates(command, dirs.iter().cloned(), pathext)
            .into_iter()
            .find(|candidate| is_executable_file(candidate));
    }

    dirs.iter()
        .filter(|dir| !dir.as_os_str().is_empty())
        .map(|dir| dir.join(command))
        .find(|candidate| is_executable_file(candidate))
}

/// Whether `path` is a regular file the current user may execute.
pub fn is_executable_file(path: &Path) -> bool {
    let Ok(metadata) = std::fs::metadata(path) else {
        return false;
    };
    if !metadata.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        metadata.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bare_command_detection_ignores_paths_and_extensions() {
        assert!(is_bare_windows_command("npx"));
        assert!(!is_bare_windows_command("npx.cmd"));
        assert!(!is_bare_windows_command(r"C:\nodejs\npx"));
        assert!(!is_bare_windows_command("./opencode"));
        assert!(!is_bare_windows_command("  "));
    }

    #[test]
    fn npx_prefers_cmd_before_pathext_order() {
        assert_eq!(
            windows_executable_extensions("NPX", Some(".EXE;.CMD")),
            [".cmd", ".exe"]
        );
        assert_eq!(
            windows_executable_extensions("pi-acp", Some("EXE; .Cmd ;;")),
            [".exe", ".cmd"]
        );
        assert_eq!(
            windows_executable_extensions("opencode", None),
            [".com", ".exe", ".bat", ".cmd"]
        );
    }

    #[test]
    fn windows_candidates_follow_path_then_pathext_order() {
        let candidates = windows_command_candidates(
            "opencode",
            [
                PathBuf::from("first"),
                PathBuf::new(),
                PathBuf::from("second"),
            ],
            Some(".EXE;.CMD"),
        );
        assert_eq!(
            candidates,
            [
                PathBuf::from("first").join("opencode.exe"),
                PathBuf::from("first").join("opencode.cmd"),
                PathBuf::from("second").join("opencode.exe"),
                PathBuf::from("second").join("opencode.cmd"),
            ]
        );
        assert!(windows_command_candidates("opencode.exe", [PathBuf::from("x")], None).is_empty());
    }

    #[test]
    fn find_executable_searches_directories_in_order() {
        let first = tempfile::tempdir().unwrap();
        let second = tempfile::tempdir().unwrap();
        let name = if cfg!(windows) { "agent.cmd" } else { "agent" };
        let expected = second.path().join(name);
        write_executable(&expected);

        let dirs = [first.path().to_path_buf(), second.path().to_path_buf()];
        assert_eq!(
            find_executable("agent", &dirs, None),
            Some(expected.clone())
        );
        assert_eq!(
            find_executable(expected.to_str().unwrap(), &[], None),
            Some(expected)
        );
        assert_eq!(find_executable("missing-agent", &dirs, None), None);
    }

    #[cfg(unix)]
    #[test]
    fn find_executable_skips_files_without_execute_bit() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("agent");
        std::fs::write(&path, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();

        assert_eq!(
            find_executable("agent", &[dir.path().to_path_buf()], None),
            None
        );
    }

    fn write_executable(path: &Path) {
        std::fs::write(path, "#!/bin/sh\nexit 0\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
    }
}
