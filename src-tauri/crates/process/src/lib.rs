//! Child-process construction helpers shared across AQBot crates.
//!
//! AQBot is a GUI application. On Windows, spawning a console-subsystem
//! executable (`git`, `where`, `hostname`, `node`, …) from a GUI process
//! allocates a fresh console, which flashes a black window on the desktop.
//! Passing `CREATE_NO_WINDOW` suppresses that console while keeping stdio
//! pipes fully functional.
//!
//! Use [`std_command`] / [`tokio_command`] instead of `Command::new` for every
//! child process AQBot launches in the background. When a `Command` is built
//! elsewhere, call [`HideConsoleWindow::hide_console_window`] on it before
//! spawning. On non-Windows platforms every helper here is a no-op.

use std::ffi::OsStr;

pub mod command_path;

/// `CREATE_NO_WINDOW` process creation flag from `winbase.h`.
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Suppress the console window a child process would otherwise get on Windows.
pub trait HideConsoleWindow {
    /// Mark the command so it starts without a console window on Windows.
    ///
    /// This sets the process creation flags, replacing any flags set earlier.
    fn hide_console_window(&mut self) -> &mut Self;
}

impl HideConsoleWindow for std::process::Command {
    fn hide_console_window(&mut self) -> &mut Self {
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            self.creation_flags(CREATE_NO_WINDOW);
        }
        self
    }
}

impl HideConsoleWindow for tokio::process::Command {
    fn hide_console_window(&mut self) -> &mut Self {
        #[cfg(windows)]
        {
            self.creation_flags(CREATE_NO_WINDOW);
        }
        self
    }
}

/// Create a blocking [`std::process::Command`] that never opens a console window.
pub fn std_command(program: impl AsRef<OsStr>) -> std::process::Command {
    let mut command = std::process::Command::new(program);
    command.hide_console_window();
    command
}

/// Create an async [`tokio::process::Command`] that never opens a console window.
pub fn tokio_command(program: impl AsRef<OsStr>) -> tokio::process::Command {
    let mut command = tokio::process::Command::new(program);
    command.hide_console_window();
    command
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    const ECHO: (&str, &[&str]) = ("sh", &["-c", "printf aqbot"]);
    #[cfg(windows)]
    const ECHO: (&str, &[&str]) = ("cmd", &["/C", "echo", "aqbot"]);

    #[test]
    fn std_command_keeps_stdout_pipe_working() {
        let output = std_command(ECHO.0).args(ECHO.1).output().expect("run echo");
        assert!(output.status.success());
        assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "aqbot");
    }

    #[tokio::test]
    async fn tokio_command_keeps_stdout_pipe_working() {
        let output = tokio_command(ECHO.0)
            .args(ECHO.1)
            .output()
            .await
            .expect("run echo");
        assert!(output.status.success());
        assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "aqbot");
    }

    #[test]
    fn hide_console_window_is_chainable_on_existing_commands() {
        let mut command = std::process::Command::new(ECHO.0);
        command.hide_console_window().args(ECHO.1);
        assert!(command.output().expect("run echo").status.success());
    }
}
