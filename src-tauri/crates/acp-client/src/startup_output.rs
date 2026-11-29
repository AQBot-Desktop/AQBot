//! Keep the last lines an Agent prints outside the ACP protocol.
//!
//! When an Agent never answers `initialize` — typically because the command
//! starts an interactive UI instead of ACP mode (`opencode` without `acp`, or
//! `pi` instead of `pi-acp`) — the timeout alone says nothing useful. The tail
//! of its stderr and non-JSON stdout usually shows what it is actually doing,
//! so it is attached to the startup error.

use agent_client_protocol::LineDirection;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// How long an Agent may take to finish the ACP `initialize` handshake. The
/// first npx launch downloads the package, so this stays generous.
pub(crate) const STARTUP_TIMEOUT: Duration = Duration::from_secs(120);

/// Stable prefix the UI matches to explain a handshake timeout.
pub(crate) const STARTUP_TIMEOUT_MARKER: &str = "agent initialize timed out";

const MAX_LINES: usize = 12;
const MAX_LINE_CHARS: usize = 300;

/// Bounded, shareable record of an Agent's non-protocol output.
#[derive(Clone, Default)]
pub(crate) struct StartupOutput(Arc<Mutex<VecDeque<String>>>);

impl StartupOutput {
    /// Record one line seen on the Agent's stdio. Requests AQBot sends and
    /// JSON-RPC traffic are ignored; everything else is diagnostic output.
    pub(crate) fn record(&self, line: &str, direction: LineDirection) {
        let keep = match direction {
            LineDirection::Stderr => true,
            LineDirection::Stdout => !line.trim_start().starts_with('{'),
            LineDirection::Stdin => false,
        };
        if !keep {
            return;
        }
        let cleaned = clean_line(line);
        if cleaned.is_empty() {
            return;
        }
        let mut lines = self
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if lines.len() == MAX_LINES {
            lines.pop_front();
        }
        lines.push_back(cleaned);
    }

    pub(crate) fn tail(&self) -> Vec<String> {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .iter()
            .cloned()
            .collect()
    }

    /// Error reported when the handshake does not finish in time.
    pub(crate) fn timeout_message(&self) -> String {
        let mut message = format!(
            "{STARTUP_TIMEOUT_MARKER} after {}s without an ACP response; \
             check that the command starts the Agent in ACP mode",
            STARTUP_TIMEOUT.as_secs()
        );
        let tail = self.tail();
        if !tail.is_empty() {
            message.push_str("\nLast output:\n");
            message.push_str(&tail.join("\n"));
        }
        message
    }
}

/// Drop terminal escape sequences and control characters, then trim and
/// bound the line so a TUI redraw cannot flood the error message.
fn clean_line(line: &str) -> String {
    let mut cleaned = String::with_capacity(line.len());
    let mut chars = line.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\u{1b}' {
            match chars.next() {
                // CSI: ESC [ params… final byte in @..~
                Some('[') => {
                    for next in chars.by_ref() {
                        if ('@'..='~').contains(&next) {
                            break;
                        }
                    }
                }
                // OSC: ESC ] … terminated by BEL or ESC \
                Some(']') => {
                    while let Some(next) = chars.next() {
                        if next == '\u{7}' {
                            break;
                        }
                        if next == '\u{1b}' && chars.peek() == Some(&'\\') {
                            chars.next();
                            break;
                        }
                    }
                }
                _ => {}
            }
            continue;
        }
        if ch == '\t' {
            cleaned.push(' ');
        } else if !ch.is_control() {
            cleaned.push(ch);
        }
    }
    let trimmed = cleaned.trim();
    if trimmed.chars().count() > MAX_LINE_CHARS {
        format!(
            "{}…",
            trimmed.chars().take(MAX_LINE_CHARS).collect::<String>()
        )
    } else {
        trimmed.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_stderr_and_plain_stdout_but_not_protocol_traffic() {
        let output = StartupOutput::default();
        output.record(r#"{"jsonrpc":"2.0","id":0}"#, LineDirection::Stdout);
        output.record(
            r#"{"jsonrpc":"2.0","method":"initialize"}"#,
            LineDirection::Stdin,
        );
        output.record("Usage: opencode [command]", LineDirection::Stdout);
        output.record("warning: missing config", LineDirection::Stderr);
        output.record("   ", LineDirection::Stderr);

        assert_eq!(
            output.tail(),
            ["Usage: opencode [command]", "warning: missing config"]
        );
    }

    #[test]
    fn strips_terminal_sequences_and_bounds_lines() {
        let output = StartupOutput::default();
        output.record(
            "\u{1b}[2J\u{1b}[1;32mready\u{1b}[0m\u{1b}]0;title\u{7}\tnow",
            LineDirection::Stdout,
        );
        output.record(&"x".repeat(MAX_LINE_CHARS + 10), LineDirection::Stderr);

        let tail = output.tail();
        assert_eq!(tail[0], "ready now");
        assert_eq!(tail[1].chars().count(), MAX_LINE_CHARS + 1);
        assert!(tail[1].ends_with('…'));
    }

    #[test]
    fn keeps_only_the_most_recent_lines() {
        let output = StartupOutput::default();
        for index in 0..MAX_LINES + 3 {
            output.record(&format!("line {index}"), LineDirection::Stderr);
        }
        let tail = output.tail();
        assert_eq!(tail.len(), MAX_LINES);
        assert_eq!(tail[0], "line 3");
    }

    #[test]
    fn timeout_message_starts_with_the_marker_and_includes_output() {
        let output = StartupOutput::default();
        assert!(output.timeout_message().starts_with(STARTUP_TIMEOUT_MARKER));
        assert!(!output.timeout_message().contains("Last output"));

        output.record("Welcome to the TUI", LineDirection::Stdout);
        let message = output.timeout_message();
        assert!(message.starts_with(STARTUP_TIMEOUT_MARKER));
        assert!(message.ends_with("Last output:\nWelcome to the TUI"));
    }
}
