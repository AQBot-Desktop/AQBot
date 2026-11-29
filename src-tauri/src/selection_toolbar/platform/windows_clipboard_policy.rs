//! Gate for the Windows synthetic-copy selection fallback.
//!
//! The fallback injects Ctrl+C into the foreground application, so it is only
//! allowed for apps that are known not to publish their selection through UIA,
//! after a gesture that can actually create a selection (drag or multi-click),
//! while the pointer is still over that application, and only when the user's
//! app filter allows the toolbar there.

use aqbot_core::types::SelectionToolbarSettings;

/// Pointer travel (in physical pixels) that turns a press into a drag-select.
pub(super) const SELECTION_GESTURE_DISTANCE_THRESHOLD: f64 = 4.0;

/// Substring markers for WeChat-family processes whose custom-drawn message
/// lists expose no usable UIA TextPattern.
const WEAK_UIA_PROCESS_MARKERS: &[&str] = &["wechat", "weixin", "wxwork", "wework", "wechatappex"];

/// Exact executable basenames of office suites that paint documents on their
/// own canvas and do not publish the document selection through UIA. These are
/// matched exactly because short names such as `et.exe` would otherwise match
/// unrelated processes.
const WEAK_UIA_OFFICE_PROCESSES: &[&str] = &[
    // WPS Office: Writer and the integrated shell, Spreadsheets, Presentation, PDF.
    "wps.exe",
    "et.exe",
    "wpp.exe",
    "wpspdf.exe",
    // ONLYOFFICE Desktop Editors: launcher and the editor host process.
    "desktopeditors.exe",
    "editors.exe",
    // LibreOffice / Apache OpenOffice: the UI runs inside soffice.bin.
    "soffice.bin",
    "soffice.exe",
];

pub(super) fn is_weak_uia_process(process_name: &str) -> bool {
    let lowered = process_name.trim().to_ascii_lowercase();
    WEAK_UIA_OFFICE_PROCESSES.contains(&lowered.as_str())
        || WEAK_UIA_PROCESS_MARKERS
            .iter()
            .any(|marker| lowered.contains(marker))
}

pub(super) fn is_windows_copy_target_active(
    target_process_id: u32,
    foreground_process_id: Option<u32>,
) -> bool {
    target_process_id != 0 && foreground_process_id == Some(target_process_id)
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct GesturePoint {
    pub x: f64,
    pub y: f64,
}

impl GesturePoint {
    pub fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }

    fn distance_to(self, other: Self) -> f64 {
        (self.x - other.x).hypot(self.y - other.y)
    }
}

/// System double-click limits (`GetDoubleClickTime`, `SM_CXDOUBLECLK`,
/// `SM_CYDOUBLECLK`). Low-level mouse hooks only see button-down messages, so
/// multi-clicks have to be recognised with the same rules the system uses.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct DoubleClickLimits {
    interval_ms: u32,
    half_width: f64,
    half_height: f64,
}

impl DoubleClickLimits {
    pub fn new(interval_ms: u32, width: i32, height: i32) -> Self {
        Self {
            interval_ms,
            half_width: f64::from(width.max(1)) / 2.0,
            half_height: f64::from(height.max(1)) / 2.0,
        }
    }

    fn continues_click_chain(
        &self,
        previous: &LastClick,
        point: GesturePoint,
        time_ms: u32,
    ) -> bool {
        // Hook timestamps are the 32-bit tick count, so compare with wrapping.
        time_ms.wrapping_sub(previous.time_ms) <= self.interval_ms
            && (point.x - previous.point.x).abs() <= self.half_width
            && (point.y - previous.point.y).abs() <= self.half_height
    }
}

#[derive(Debug)]
struct ActivePress {
    origin: GesturePoint,
    max_displacement: f64,
    click_count: u32,
}

#[derive(Debug)]
struct LastClick {
    point: GesturePoint,
    time_ms: u32,
    click_count: u32,
}

/// Classifies left-button presses so that plain clicks (menus, cells, caret
/// placement) never trigger a synthetic copy.
#[derive(Debug)]
pub(super) struct SelectionGestureTracker {
    limits: DoubleClickLimits,
    press: Option<ActivePress>,
    last_click: Option<LastClick>,
}

impl SelectionGestureTracker {
    pub fn new(limits: DoubleClickLimits) -> Self {
        Self {
            limits,
            press: None,
            last_click: None,
        }
    }

    pub fn on_left_mouse_down(&mut self, point: GesturePoint, time_ms: u32) {
        let click_count = match self.last_click.as_ref() {
            Some(previous) if self.limits.continues_click_chain(previous, point, time_ms) => {
                previous.click_count.saturating_add(1)
            }
            _ => 1,
        };
        self.last_click = Some(LastClick {
            point,
            time_ms,
            click_count,
        });
        self.press = Some(ActivePress {
            origin: point,
            max_displacement: 0.0,
            click_count,
        });
    }

    pub fn on_mouse_move(&mut self, point: GesturePoint) {
        let Some(press) = self.press.as_mut() else {
            return;
        };
        press.max_displacement = press.max_displacement.max(press.origin.distance_to(point));
    }

    /// Returns whether the finished press could have created a text selection.
    pub fn on_left_mouse_up(&mut self, point: GesturePoint) -> bool {
        self.on_mouse_move(point);
        let Some(press) = self.press.take() else {
            return false;
        };
        let dragged = press.max_displacement >= SELECTION_GESTURE_DISTANCE_THRESHOLD;
        if dragged {
            // A drag ends any multi-click sequence.
            self.last_click = None;
        }
        dragged || press.click_count >= 2
    }

    pub fn on_other_mouse_down(&mut self) {
        self.press = None;
        self.last_click = None;
    }
}

const CF_TEXT: u32 = 1;
const CF_BITMAP: u32 = 2;
const CF_METAFILEPICT: u32 = 3;
const CF_OEMTEXT: u32 = 7;
const CF_DIB: u32 = 8;
const CF_PALETTE: u32 = 9;
const CF_UNICODETEXT: u32 = 13;
const CF_ENHMETAFILE: u32 = 14;
const CF_DIBV5: u32 = 17;
const CF_OWNERDISPLAY: u32 = 0x0080;
const CF_DSPBITMAP: u32 = 0x0082;
const CF_DSPMETAFILEPICT: u32 = 0x0083;
const CF_DSPENHMETAFILE: u32 = 0x008E;
const CF_PRIVATE_AND_GDIOBJ_RANGE: std::ops::RangeInclusive<u32> = 0x0200..=0x03FF;
/// OLE bookkeeping that points at the original owner's data object; once we
/// own the clipboard, OLE must fall back to the plain formats instead.
const OLE_OWNER_FORMAT_NAMES: &[&str] = &["DataObject", "Ole Private Data"];

/// Picks the clipboard formats a snapshot copies so the user's clipboard can be
/// put back after the synthetic copy.
///
/// Only formats whose handle is an `HGLOBAL` memory block can be copied as
/// bytes; GDI and owner-display handles are skipped. Within each group the
/// system synthesizes from one another (text, device-independent bitmaps),
/// only the first enumerated member — the one the owner placed — is kept,
/// and the system recreates the rest after restore.
#[derive(Debug, Default)]
pub(super) struct PreservedFormatSelector {
    text_kept: bool,
    dib_kept: bool,
}

impl PreservedFormatSelector {
    pub fn should_preserve(&mut self, format: u32, registered_name: Option<&str>) -> bool {
        match format {
            0 | CF_BITMAP | CF_METAFILEPICT | CF_PALETTE | CF_ENHMETAFILE | CF_OWNERDISPLAY
            | CF_DSPBITMAP | CF_DSPMETAFILEPICT | CF_DSPENHMETAFILE => false,
            format if CF_PRIVATE_AND_GDIOBJ_RANGE.contains(&format) => false,
            CF_TEXT | CF_OEMTEXT | CF_UNICODETEXT => !std::mem::replace(&mut self.text_kept, true),
            CF_DIB | CF_DIBV5 => !std::mem::replace(&mut self.dib_kept, true),
            _ => !registered_name.is_some_and(|name| OLE_OWNER_FORMAT_NAMES.contains(&name)),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ClipboardFallbackDecision {
    Allow,
    SkipNotCandidateGesture,
    SkipNotFirstAttempt,
    SkipNoForegroundTarget,
    SkipPointerOutsideTarget,
    SkipNotWeakUia,
    SkipAppFiltered,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct ClipboardFallbackCandidate<'a> {
    /// Zero-based UIA probe attempt that just missed.
    pub attempt: usize,
    /// Frozen at mouse-up by [`SelectionGestureTracker::on_left_mouse_up`].
    pub gesture_eligible: bool,
    pub target_process_id: Option<u32>,
    /// Lower-case executable basename of the foreground process.
    pub target_process_name: Option<&'a str>,
    /// Process owning the top-level window under the mouse-up point.
    pub pointer_process_id: Option<u32>,
}

pub(super) fn clipboard_fallback_decision(
    candidate: &ClipboardFallbackCandidate<'_>,
    settings: &SelectionToolbarSettings,
) -> ClipboardFallbackDecision {
    if !candidate.gesture_eligible {
        return ClipboardFallbackDecision::SkipNotCandidateGesture;
    }
    // This path synthesizes Ctrl+C, so it must never be a generic final probe.
    if candidate.attempt != 0 {
        return ClipboardFallbackDecision::SkipNotFirstAttempt;
    }
    let Some(target_process_id) = candidate.target_process_id.filter(|pid| *pid != 0) else {
        return ClipboardFallbackDecision::SkipNoForegroundTarget;
    };
    if candidate.pointer_process_id != Some(target_process_id) {
        return ClipboardFallbackDecision::SkipPointerOutsideTarget;
    }
    let Some(process_name) = candidate.target_process_name else {
        return ClipboardFallbackDecision::SkipNotWeakUia;
    };
    if !is_weak_uia_process(process_name) {
        return ClipboardFallbackDecision::SkipNotWeakUia;
    }
    if !settings.allows_source_app(process_name) {
        return ClipboardFallbackDecision::SkipAppFiltered;
    }
    ClipboardFallbackDecision::Allow
}

#[cfg(test)]
mod tests {
    use super::{
        clipboard_fallback_decision, is_weak_uia_process, is_windows_copy_target_active,
        ClipboardFallbackCandidate, ClipboardFallbackDecision, DoubleClickLimits, GesturePoint,
        PreservedFormatSelector, SelectionGestureTracker, SELECTION_GESTURE_DISTANCE_THRESHOLD,
    };
    use aqbot_core::types::{
        SelectionToolbarAppEntry, SelectionToolbarAppFilterMode, SelectionToolbarSettings,
    };

    const TARGET_PID: u32 = 42;
    const DOUBLE_CLICK_MS: u32 = 500;

    fn point(x: f64, y: f64) -> GesturePoint {
        GesturePoint::new(x, y)
    }

    fn tracker() -> SelectionGestureTracker {
        SelectionGestureTracker::new(DoubleClickLimits::new(DOUBLE_CLICK_MS, 4, 4))
    }

    fn candidate(process_name: &str) -> ClipboardFallbackCandidate<'_> {
        ClipboardFallbackCandidate {
            attempt: 0,
            gesture_eligible: true,
            target_process_id: Some(TARGET_PID),
            target_process_name: Some(process_name),
            pointer_process_id: Some(TARGET_PID),
        }
    }

    fn decide(candidate: &ClipboardFallbackCandidate<'_>) -> ClipboardFallbackDecision {
        clipboard_fallback_decision(candidate, &SelectionToolbarSettings::default())
    }

    fn filtered(mode: SelectionToolbarAppFilterMode, id: &str) -> SelectionToolbarSettings {
        let mut settings = SelectionToolbarSettings::default();
        settings.app_filter_mode = mode;
        settings.app_filter = vec![SelectionToolbarAppEntry {
            id: id.into(),
            name: id.into(),
        }];
        settings
    }

    #[test]
    fn office_suites_without_uia_selection_are_weak_uia_processes() {
        for name in [
            "wps.exe",
            "WPS.EXE",
            "et.exe",
            "wpp.exe",
            "wpspdf.exe",
            "DesktopEditors.exe",
            "editors.exe",
            "soffice.bin",
            "soffice.exe",
        ] {
            assert!(is_weak_uia_process(name), "{name}");
        }
    }

    #[test]
    fn wechat_family_stays_weak_uia() {
        for name in ["WeChat.exe", "Weixin.exe", "WXWork.exe", "WeChatAppEx.exe"] {
            assert!(is_weak_uia_process(name), "{name}");
        }
    }

    #[test]
    fn office_names_match_exactly_not_by_substring() {
        for name in [
            "WindowsTerminal.exe",
            "mintty.exe",
            "conhost.exe",
            "notepad.exe",
            "netflix.exe",
            "steam.exe",
            "wpscloudsvr.exe",
            "winword.exe",
            "",
        ] {
            assert!(!is_weak_uia_process(name), "{name}");
        }
    }

    #[test]
    fn plain_click_is_not_a_selection_gesture() {
        let mut tracker = tracker();
        tracker.on_left_mouse_down(point(100.0, 100.0), 1_000);
        assert!(!tracker.on_left_mouse_up(point(101.0, 100.0)));
    }

    #[test]
    fn drag_past_threshold_is_a_selection_gesture() {
        let mut tracker = tracker();
        tracker.on_left_mouse_down(point(10.0, 10.0), 1_000);
        tracker.on_mouse_move(point(10.0 + SELECTION_GESTURE_DISTANCE_THRESHOLD, 10.0));
        assert!(tracker.on_left_mouse_up(point(40.0, 10.0)));
    }

    #[test]
    fn drag_out_and_back_is_still_a_selection_gesture() {
        let mut tracker = tracker();
        tracker.on_left_mouse_down(point(0.0, 0.0), 1_000);
        tracker.on_mouse_move(point(SELECTION_GESTURE_DISTANCE_THRESHOLD + 2.0, 0.0));
        assert!(tracker.on_left_mouse_up(point(0.0, 0.0)));
    }

    #[test]
    fn jitter_within_threshold_is_not_a_selection_gesture() {
        let mut tracker = tracker();
        tracker.on_left_mouse_down(point(0.0, 0.0), 1_000);
        tracker.on_mouse_move(point(SELECTION_GESTURE_DISTANCE_THRESHOLD - 0.5, 0.0));
        assert!(!tracker.on_left_mouse_up(point(1.0, 0.0)));
    }

    #[test]
    fn double_and_triple_clicks_are_selection_gestures() {
        let mut tracker = tracker();
        tracker.on_left_mouse_down(point(50.0, 50.0), 1_000);
        assert!(!tracker.on_left_mouse_up(point(50.0, 50.0)));
        tracker.on_left_mouse_down(point(51.0, 50.0), 1_200);
        assert!(tracker.on_left_mouse_up(point(51.0, 50.0)));
        tracker.on_left_mouse_down(point(51.0, 51.0), 1_400);
        assert!(tracker.on_left_mouse_up(point(51.0, 51.0)));
    }

    #[test]
    fn slow_or_distant_second_click_is_not_a_double_click() {
        let mut tracker = tracker();
        tracker.on_left_mouse_down(point(50.0, 50.0), 1_000);
        tracker.on_left_mouse_up(point(50.0, 50.0));
        tracker.on_left_mouse_down(point(50.0, 50.0), 1_000 + DOUBLE_CLICK_MS + 1);
        assert!(!tracker.on_left_mouse_up(point(50.0, 50.0)));

        tracker.on_left_mouse_down(point(80.0, 50.0), 1_000 + DOUBLE_CLICK_MS + 100);
        assert!(!tracker.on_left_mouse_up(point(80.0, 50.0)));
    }

    #[test]
    fn double_click_survives_tick_count_wraparound() {
        let mut tracker = tracker();
        tracker.on_left_mouse_down(point(5.0, 5.0), u32::MAX - 100);
        tracker.on_left_mouse_up(point(5.0, 5.0));
        tracker.on_left_mouse_down(point(5.0, 5.0), 100);
        assert!(tracker.on_left_mouse_up(point(5.0, 5.0)));
    }

    #[test]
    fn click_right_after_a_drag_is_not_a_double_click() {
        let mut tracker = tracker();
        tracker.on_left_mouse_down(point(0.0, 0.0), 1_000);
        tracker.on_mouse_move(point(30.0, 0.0));
        assert!(tracker.on_left_mouse_up(point(30.0, 0.0)));
        tracker.on_left_mouse_down(point(0.0, 0.0), 1_100);
        assert!(!tracker.on_left_mouse_up(point(0.0, 0.0)));
    }

    #[test]
    fn other_buttons_and_missing_press_fail_closed() {
        let mut tracker = tracker();
        assert!(!tracker.on_left_mouse_up(point(0.0, 0.0)));

        tracker.on_left_mouse_down(point(0.0, 0.0), 1_000);
        tracker.on_mouse_move(point(30.0, 0.0));
        tracker.on_other_mouse_down();
        assert!(!tracker.on_left_mouse_up(point(30.0, 0.0)));

        tracker.on_left_mouse_down(point(0.0, 0.0), 2_000);
        tracker.on_left_mouse_up(point(0.0, 0.0));
        tracker.on_other_mouse_down();
        tracker.on_left_mouse_down(point(0.0, 0.0), 2_100);
        assert!(!tracker.on_left_mouse_up(point(0.0, 0.0)));
    }

    #[test]
    fn weak_uia_drag_selection_allows_clipboard_fallback() {
        for name in [
            "weixin.exe",
            "wps.exe",
            "desktopeditors.exe",
            "editors.exe",
            "soffice.bin",
        ] {
            assert_eq!(
                decide(&candidate(name)),
                ClipboardFallbackDecision::Allow,
                "{name}"
            );
        }
    }

    #[test]
    fn terminal_mouse_releases_never_request_clipboard_copy() {
        for name in ["windowsterminal.exe", "mintty.exe", "conhost.exe"] {
            assert_eq!(
                decide(&candidate(name)),
                ClipboardFallbackDecision::SkipNotWeakUia,
                "{name}"
            );
        }
        let unknown = ClipboardFallbackCandidate {
            target_process_name: None,
            ..candidate("wps.exe")
        };
        assert_eq!(decide(&unknown), ClipboardFallbackDecision::SkipNotWeakUia);
    }

    #[test]
    fn plain_click_in_office_never_requests_clipboard_copy() {
        let click = ClipboardFallbackCandidate {
            gesture_eligible: false,
            ..candidate("et.exe")
        };
        assert_eq!(
            decide(&click),
            ClipboardFallbackDecision::SkipNotCandidateGesture
        );
    }

    #[test]
    fn clipboard_fallback_runs_only_after_the_first_miss() {
        for attempt in 1..3 {
            let retry = ClipboardFallbackCandidate {
                attempt,
                ..candidate("wps.exe")
            };
            assert_eq!(
                decide(&retry),
                ClipboardFallbackDecision::SkipNotFirstAttempt
            );
        }
    }

    #[test]
    fn release_outside_the_foreground_app_never_copies() {
        let over_other_window = ClipboardFallbackCandidate {
            pointer_process_id: Some(7),
            ..candidate("wps.exe")
        };
        assert_eq!(
            decide(&over_other_window),
            ClipboardFallbackDecision::SkipPointerOutsideTarget
        );
        let unknown_window = ClipboardFallbackCandidate {
            pointer_process_id: None,
            ..candidate("wps.exe")
        };
        assert_eq!(
            decide(&unknown_window),
            ClipboardFallbackDecision::SkipPointerOutsideTarget
        );
        let no_foreground = ClipboardFallbackCandidate {
            target_process_id: None,
            ..candidate("wps.exe")
        };
        assert_eq!(
            decide(&no_foreground),
            ClipboardFallbackDecision::SkipNoForegroundTarget
        );
    }

    #[test]
    fn app_filter_blocks_clipboard_copy() {
        let blocked = filtered(SelectionToolbarAppFilterMode::Blocklist, "WPS.EXE");
        assert_eq!(
            clipboard_fallback_decision(&candidate("wps.exe"), &blocked),
            ClipboardFallbackDecision::SkipAppFiltered
        );
        let allow_other = filtered(SelectionToolbarAppFilterMode::Allowlist, "notepad.exe");
        assert_eq!(
            clipboard_fallback_decision(&candidate("wps.exe"), &allow_other),
            ClipboardFallbackDecision::SkipAppFiltered
        );
        let allow_wps = filtered(SelectionToolbarAppFilterMode::Allowlist, "wps.exe");
        assert_eq!(
            clipboard_fallback_decision(&candidate("wps.exe"), &allow_wps),
            ClipboardFallbackDecision::Allow
        );
    }

    #[test]
    fn snapshot_keeps_memory_formats_used_by_rich_copies() {
        let mut selector = PreservedFormatSelector::default();
        // CF_HDROP, CF_LOCALE and registered HTML / RTF / PNG formats.
        assert!(selector.should_preserve(15, None));
        assert!(selector.should_preserve(16, None));
        assert!(selector.should_preserve(0xC0A1, Some("HTML Format")));
        assert!(selector.should_preserve(0xC0A2, Some("Rich Text Format")));
        assert!(selector.should_preserve(0xC0A3, Some("PNG")));
    }

    #[test]
    fn snapshot_skips_handle_formats_and_ole_owner_bookkeeping() {
        let mut selector = PreservedFormatSelector::default();
        for format in [
            0, 2, 3, 9, 14, 0x0080, 0x0082, 0x0083, 0x008E, 0x0200, 0x02FF, 0x0300, 0x03FF,
        ] {
            assert!(
                !selector.should_preserve(format, None),
                "format {format:#06x}"
            );
        }
        assert!(!selector.should_preserve(0xC001, Some("DataObject")));
        assert!(!selector.should_preserve(0xC002, Some("Ole Private Data")));
    }

    #[test]
    fn snapshot_keeps_one_member_of_each_synthesized_group() {
        let mut selector = PreservedFormatSelector::default();
        assert!(selector.should_preserve(13, None));
        assert!(!selector.should_preserve(1, None));
        assert!(!selector.should_preserve(7, None));
        assert!(selector.should_preserve(17, None));
        assert!(!selector.should_preserve(8, None));

        let mut ansi_first = PreservedFormatSelector::default();
        assert!(ansi_first.should_preserve(1, None));
        assert!(!ansi_first.should_preserve(13, None));
    }

    #[test]
    fn clipboard_copy_stops_when_the_foreground_process_changes() {
        assert!(is_windows_copy_target_active(42, Some(42)));
        assert!(!is_windows_copy_target_active(42, Some(7)));
        assert!(!is_windows_copy_target_active(42, None));
        assert!(!is_windows_copy_target_active(0, Some(0)));
    }
}
