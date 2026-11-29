//! Win32 clipboard access for the synthetic-copy selection fallback.

use std::{thread, time::Duration};

use windows::Win32::{
    Foundation::{GlobalFree, HANDLE, HGLOBAL},
    System::{
        DataExchange::{
            CloseClipboard, EmptyClipboard, EnumClipboardFormats, GetClipboardData,
            GetClipboardFormatNameW, GetClipboardSequenceNumber, IsClipboardFormatAvailable,
            OpenClipboard, SetClipboardData,
        },
        Memory::{GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE},
    },
};

use super::super::windows_clipboard_policy::PreservedFormatSelector;

const CF_UNICODETEXT: u32 = 13;
/// Registered (named) clipboard formats live in this range.
const FIRST_REGISTERED_FORMAT: u32 = 0xC000;
/// Upper bound for one snapshot; larger clipboards are left untouched because
/// they could not be restored after the synthetic copy.
const MAX_SNAPSHOT_BYTES: usize = 64 * 1024 * 1024;
const OPEN_ATTEMPTS: usize = 20;
const OPEN_RETRY_MS: u64 = 10;
const MAX_TEXT_UNITS: usize = 1_000_000;

pub(super) fn sequence_number() -> u32 {
    unsafe { GetClipboardSequenceNumber() }
}

/// The clipboard is shared by every process; keep it open only while needed.
struct OpenClipboardGuard;

impl OpenClipboardGuard {
    fn open(attempts: usize) -> Option<Self> {
        for attempt in 0..attempts {
            if unsafe { OpenClipboard(None) }.is_ok() {
                return Some(Self);
            }
            if attempt + 1 < attempts {
                thread::sleep(Duration::from_millis(OPEN_RETRY_MS));
            }
        }
        None
    }
}

impl Drop for OpenClipboardGuard {
    fn drop(&mut self) {
        let _ = unsafe { CloseClipboard() };
    }
}

struct SavedFormat {
    format: u32,
    bytes: Vec<u8>,
}

/// Every memory-backed format on the clipboard before the synthetic copy, so
/// images and rich text the user copied survive the fallback.
pub(super) struct ClipboardSnapshot {
    sequence: u32,
    formats: Vec<SavedFormat>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SnapshotError {
    Busy,
    TooLarge,
}

impl ClipboardSnapshot {
    pub fn capture() -> Result<Self, SnapshotError> {
        let _clipboard = OpenClipboardGuard::open(OPEN_ATTEMPTS).ok_or(SnapshotError::Busy)?;
        let mut selector = PreservedFormatSelector::default();
        let mut formats = Vec::new();
        let mut total_bytes = 0usize;
        let mut format = 0;
        loop {
            format = unsafe { EnumClipboardFormats(format) };
            if format == 0 {
                break;
            }
            let name = registered_format_name(format);
            if !selector.should_preserve(format, name.as_deref()) {
                continue;
            }
            // A delayed-render format the owner fails to render is unavailable
            // to every reader, so there is nothing to preserve.
            let Some(bytes) =
                (unsafe { read_global_bytes(format, MAX_SNAPSHOT_BYTES - total_bytes) })?
            else {
                continue;
            };
            total_bytes += bytes.len();
            formats.push(SavedFormat { format, bytes });
        }
        // Read after enumeration: rendering delayed formats is not a change
        // the restore step should undo.
        let sequence = sequence_number();
        Ok(Self { sequence, formats })
    }

    /// Puts the snapshot back if anything replaced the clipboard since capture.
    pub fn restore_if_changed(&self) -> bool {
        if sequence_number() == self.sequence {
            return true;
        }
        let Some(_clipboard) = OpenClipboardGuard::open(OPEN_ATTEMPTS) else {
            return false;
        };
        if unsafe { EmptyClipboard() }.is_err() {
            return false;
        }
        let mut restored = true;
        for saved in &self.formats {
            restored &= unsafe { write_global_bytes(saved.format, &saved.bytes) };
        }
        restored
    }
}

pub(super) fn read_text() -> Option<String> {
    let _clipboard = OpenClipboardGuard::open(1)?;
    unsafe {
        IsClipboardFormatAvailable(CF_UNICODETEXT).ok()?;
        let handle = GetClipboardData(CF_UNICODETEXT).ok()?;
        let memory = HGLOBAL(handle.0);
        let locked = GlobalLock(memory);
        if locked.is_null() {
            return None;
        }
        let capacity = (GlobalSize(memory) / 2).min(MAX_TEXT_UNITS);
        let wide = std::slice::from_raw_parts(locked as *const u16, capacity);
        let len = wide.iter().position(|unit| *unit == 0).unwrap_or(capacity);
        let text = String::from_utf16_lossy(&wide[..len]);
        let _ = GlobalUnlock(memory);
        Some(text)
    }
}

fn registered_format_name(format: u32) -> Option<String> {
    if format < FIRST_REGISTERED_FORMAT {
        return None;
    }
    let mut buffer = [0u16; 256];
    let len = unsafe { GetClipboardFormatNameW(format, &mut buffer) };
    (len > 0).then(|| String::from_utf16_lossy(&buffer[..len as usize]))
}

/// Copies one memory-backed format. Must be called with the clipboard open.
unsafe fn read_global_bytes(format: u32, budget: usize) -> Result<Option<Vec<u8>>, SnapshotError> {
    let Ok(handle) = (unsafe { GetClipboardData(format) }) else {
        return Ok(None);
    };
    let memory = HGLOBAL(handle.0);
    let size = unsafe { GlobalSize(memory) };
    if size == 0 {
        return Ok(None);
    }
    if size > budget {
        return Err(SnapshotError::TooLarge);
    }
    let locked = unsafe { GlobalLock(memory) };
    if locked.is_null() {
        return Ok(None);
    }
    let bytes = unsafe { std::slice::from_raw_parts(locked as *const u8, size) }.to_vec();
    let _ = unsafe { GlobalUnlock(memory) };
    Ok(Some(bytes))
}

/// Hands one format to the clipboard. Must be called after `EmptyClipboard`.
unsafe fn write_global_bytes(format: u32, bytes: &[u8]) -> bool {
    let Ok(memory) = (unsafe { GlobalAlloc(GMEM_MOVEABLE, bytes.len()) }) else {
        return false;
    };
    let locked = unsafe { GlobalLock(memory) };
    if locked.is_null() {
        let _ = unsafe { GlobalFree(Some(memory)) };
        return false;
    }
    unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), locked as *mut u8, bytes.len()) };
    let _ = unsafe { GlobalUnlock(memory) };
    if unsafe { SetClipboardData(format, Some(HANDLE(memory.0))) }.is_err() {
        // Ownership only transfers to the system on success.
        let _ = unsafe { GlobalFree(Some(memory)) };
        return false;
    }
    true
}
