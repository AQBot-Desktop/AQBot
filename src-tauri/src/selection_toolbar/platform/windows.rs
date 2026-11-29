use std::{
    cell::RefCell,
    collections::hash_map::DefaultHasher,
    hash::{Hash, Hasher},
    thread,
    time::{Duration, Instant},
};

use aqbot_core::types::SelectionToolbarSettings;
use tokio::sync::{mpsc::UnboundedSender, watch};
use uiautomation::{
    events::{
        CustomEventHandlerFn, CustomFocusChangedEventHandlerFn, UIEventHandler, UIEventType,
        UIFocusChangedEventHandler,
    },
    patterns::{UITextPattern, UITextRange},
    types::{Point, TreeScope},
    variants::SafeArray,
    UIAutomation, UIElement,
};
use windows::core::PWSTR;
use windows::Win32::{
    Foundation::{CloseHandle, HANDLE, HWND, LPARAM, LRESULT, POINT, WPARAM},
    System::{
        Threading::{GetCurrentThreadId, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
        Variant::VT_R8,
    },
    UI::{
        Input::KeyboardAndMouse::{
            GetAsyncKeyState, GetDoubleClickTime, MapVirtualKeyW, SendInput, INPUT, INPUT_0,
            INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP, KEYEVENTF_SCANCODE,
            MAPVK_VK_TO_VSC, VIRTUAL_KEY, VK_C, VK_CONTROL, VK_ESCAPE, VK_LWIN, VK_MENU, VK_RWIN,
            VK_SHIFT,
        },
        WindowsAndMessaging::{
            CallNextHookEx, GetAncestor, GetForegroundWindow, GetMessageW, GetSystemMetrics,
            GetWindowThreadProcessId, PeekMessageW, PostThreadMessageW, SendMessageW,
            SetWindowsHookExW, UnhookWindowsHookEx, WindowFromPoint, GA_ROOT, KBDLLHOOKSTRUCT, MSG,
            MSLLHOOKSTRUCT, PM_NOREMOVE, SM_CXDOUBLECLK, SM_CYDOUBLECLK, WH_KEYBOARD_LL,
            WH_MOUSE_LL, WM_COPY, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN,
            WM_MOUSEMOVE, WM_QUIT, WM_RBUTTONDOWN,
        },
    },
};

use super::windows_clipboard_policy::{
    clipboard_fallback_decision, is_windows_copy_target_active, ClipboardFallbackCandidate,
    ClipboardFallbackDecision, DoubleClickLimits, GesturePoint, SelectionGestureTracker,
};
use super::{DismissReason, PlatformEvent, PlatformMonitorHandle, PlatformStartError};
use crate::selection_toolbar::{
    is_actionable_selection_text, PermissionSettingsOutcome, PermissionState, RuntimeError,
    ScreenPoint, ScreenRect, SelectionAnchorKind, SelectionObservation,
};

#[path = "windows_clipboard.rs"]
mod clipboard;
use clipboard::{ClipboardSnapshot, SnapshotError};

const SELECTION_PROBE_DELAYS_MS: [u64; 3] = [80, 150, 400];
const CLIPBOARD_FALLBACK_INTERVAL_MS: u64 = 5;
const CLIPBOARD_FALLBACK_TIMEOUT_MS: u64 = 350;

/// State owned by the low-level hook thread; hook callbacks run on that
/// thread's message loop, so a thread-local needs no locking.
struct GlobalHookContext {
    sender: UnboundedSender<PlatformEvent>,
    settings: watch::Receiver<SelectionToolbarSettings>,
    gesture: SelectionGestureTracker,
}

thread_local! {
    static GLOBAL_HOOK_CONTEXT: RefCell<Option<GlobalHookContext>> = const { RefCell::new(None) };
}

pub fn start_monitor(
    sender: UnboundedSender<PlatformEvent>,
    settings: watch::Receiver<SelectionToolbarSettings>,
) -> Result<PlatformMonitorHandle, PlatformStartError> {
    let (stop_sender, stop_receiver) = std::sync::mpsc::channel();
    let (ready_sender, ready_receiver) = std::sync::mpsc::sync_channel(1);
    let uia_sender = sender.clone();
    let thread = thread::Builder::new()
        .name("selection-toolbar-uia".into())
        .spawn(move || {
            let automation = match UIAutomation::new() {
                Ok(automation) => automation,
                Err(error) => {
                    let _ = ready_sender.send(Err(error.to_string()));
                    return;
                }
            };
            let root = match automation.get_root_element() {
                Ok(root) => root,
                Err(error) => {
                    let _ = ready_sender.send(Err(error.to_string()));
                    return;
                }
            };

            let event_sender = uia_sender.clone();
            let event_handler_fn: Box<CustomEventHandlerFn> = Box::new(move |element, _| {
                publish_selection(element, &event_sender);
                Ok(())
            });
            let event_handler = UIEventHandler::from(event_handler_fn);
            if let Err(error) = automation.add_automation_event_handler(
                UIEventType::Text_TextSelectionChanged,
                &root,
                TreeScope::Subtree,
                None,
                &event_handler,
            ) {
                let _ = ready_sender.send(Err(error.to_string()));
                return;
            }

            let focus_sender = uia_sender;
            let focus_handler_fn: Box<CustomFocusChangedEventHandlerFn> =
                Box::new(move |element| {
                    publish_selection(element, &focus_sender);
                    Ok(())
                });
            let focus_handler = UIFocusChangedEventHandler::from(focus_handler_fn);
            if let Err(error) = automation.add_focus_changed_event_handler(None, &focus_handler) {
                let _ = automation.remove_automation_event_handler(
                    UIEventType::Text_TextSelectionChanged,
                    &root,
                    &event_handler,
                );
                let _ = ready_sender.send(Err(error.to_string()));
                return;
            }
            let _ = ready_sender.send(Ok(()));

            let _ = stop_receiver.recv();
            let _ = automation.remove_focus_changed_event_handler(&focus_handler);
            let _ = automation.remove_automation_event_handler(
                UIEventType::Text_TextSelectionChanged,
                &root,
                &event_handler,
            );
        })
        .map_err(|error| start_error("uia_thread_failed", error.to_string()))?;

    match ready_receiver.recv() {
        Ok(Ok(())) => {
            let (global_stop, global_thread) = match start_global_dismiss_listener(sender, settings)
            {
                Ok(listener) => listener,
                Err(error) => {
                    let _ = stop_sender.send(());
                    let _ = thread.join();
                    return Err(error);
                }
            };
            Ok(PlatformMonitorHandle::new(move || {
                let _ = stop_sender.send(());
                global_stop();
                let _ = thread.join();
                let _ = global_thread.join();
            }))
        }
        Ok(Err(message)) => {
            let _ = thread.join();
            Err(start_error("uia_unavailable", message))
        }
        Err(error) => {
            let _ = thread.join();
            Err(start_error("uia_start_failed", error.to_string()))
        }
    }
}

fn start_global_dismiss_listener(
    sender: UnboundedSender<PlatformEvent>,
    settings: watch::Receiver<SelectionToolbarSettings>,
) -> Result<(impl FnOnce() + Send + 'static, thread::JoinHandle<()>), PlatformStartError> {
    let (ready_sender, ready_receiver) = std::sync::mpsc::sync_channel(1);
    let thread = thread::Builder::new()
        .name("selection-toolbar-global-events".into())
        .spawn(move || {
            let double_click = unsafe {
                DoubleClickLimits::new(
                    GetDoubleClickTime(),
                    GetSystemMetrics(SM_CXDOUBLECLK),
                    GetSystemMetrics(SM_CYDOUBLECLK),
                )
            };
            GLOBAL_HOOK_CONTEXT.with(|slot| {
                *slot.borrow_mut() = Some(GlobalHookContext {
                    sender,
                    settings,
                    gesture: SelectionGestureTracker::new(double_click),
                });
            });
            let keyboard_hook =
                match unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_hook), None, 0) } {
                    Ok(hook) => hook,
                    Err(error) => {
                        let _ = ready_sender.send(Err(error.to_string()));
                        return;
                    }
                };
            let mouse_hook =
                match unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_hook), None, 0) } {
                    Ok(hook) => hook,
                    Err(error) => {
                        let _ = unsafe { UnhookWindowsHookEx(keyboard_hook) };
                        let _ = ready_sender.send(Err(error.to_string()));
                        return;
                    }
                };
            let mut message = MSG::default();
            unsafe {
                let _ = PeekMessageW(&mut message, None, 0, 0, PM_NOREMOVE);
            }
            let thread_id = unsafe { GetCurrentThreadId() };
            let _ = ready_sender.send(Ok(thread_id));
            while unsafe { GetMessageW(&mut message, None, 0, 0) }.0 > 0 {}
            let _ = unsafe { UnhookWindowsHookEx(mouse_hook) };
            let _ = unsafe { UnhookWindowsHookEx(keyboard_hook) };
            GLOBAL_HOOK_CONTEXT.with(|slot| {
                *slot.borrow_mut() = None;
            });
        })
        .map_err(|error| start_error("windows_global_event_thread_failed", error.to_string()))?;
    let thread_id = ready_receiver
        .recv()
        .map_err(|error| start_error("windows_global_event_start_failed", error.to_string()))?
        .map_err(|message| start_error("windows_global_event_unavailable", message))?;
    let stop = move || unsafe {
        let _ = PostThreadMessageW(thread_id, WM_QUIT, WPARAM(0), LPARAM(0));
    };
    Ok((stop, thread))
}

unsafe extern "system" fn keyboard_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 && wparam.0 as u32 == WM_KEYDOWN {
        let event = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
        if event.vkCode == u32::from(VK_ESCAPE.0) {
            GLOBAL_HOOK_CONTEXT.with(|slot| {
                if let Some(context) = slot.borrow().as_ref() {
                    let _ = context
                        .sender
                        .send(PlatformEvent::Dismiss(DismissReason::Escape));
                }
            });
        }
    }
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

unsafe extern "system" fn mouse_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 {
        let event = unsafe { &*(lparam.0 as *const MSLLHOOKSTRUCT) };
        let message = wparam.0 as u32;
        GLOBAL_HOOK_CONTEXT.with(|slot| {
            if let Some(context) = slot.borrow_mut().as_mut() {
                handle_mouse_event(context, message, event);
            }
        });
    }
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

/// Runs inside the low-level hook, which the system times out if it blocks:
/// only bookkeeping and channel sends happen here.
fn handle_mouse_event(context: &mut GlobalHookContext, message: u32, event: &MSLLHOOKSTRUCT) {
    let point = ScreenPoint {
        x: f64::from(event.pt.x),
        y: f64::from(event.pt.y),
    };
    let gesture_point = GesturePoint::new(point.x, point.y);
    match message {
        WM_MOUSEMOVE => context.gesture.on_mouse_move(gesture_point),
        WM_LBUTTONDOWN => {
            context
                .gesture
                .on_left_mouse_down(gesture_point, event.time);
            let _ = context.sender.send(PlatformEvent::GlobalPointerDown(point));
        }
        WM_RBUTTONDOWN | WM_MBUTTONDOWN => {
            context.gesture.on_other_mouse_down();
            let _ = context.sender.send(PlatformEvent::GlobalPointerDown(point));
        }
        WM_LBUTTONUP => {
            let gesture_eligible = context.gesture.on_left_mouse_up(gesture_point);
            schedule_selection_probe(
                context.sender.clone(),
                context.settings.clone(),
                point,
                gesture_eligible,
            );
        }
        _ => {}
    }
}

fn schedule_selection_probe(
    sender: UnboundedSender<PlatformEvent>,
    settings: watch::Receiver<SelectionToolbarSettings>,
    point: ScreenPoint,
    gesture_eligible: bool,
) {
    thread::spawn(move || {
        let started = Instant::now();
        for (attempt, delay_ms) in SELECTION_PROBE_DELAYS_MS.iter().copied().enumerate() {
            thread::sleep(Duration::from_millis(delay_ms));
            tracing::debug!(
                platform = "windows",
                attempt = attempt + 1,
                delay_ms,
                elapsed_ms = started.elapsed().as_millis(),
                "[selection-toolbar-diagnostics] mouse_probe_attempt"
            );
            match probe_selection_at(point) {
                Some(observation) => {
                    let _ = sender.send(PlatformEvent::Selection(observation));
                    return;
                }
                None => {
                    // WeChat and office suites (WPS, ONLYOFFICE, LibreOffice)
                    // never expose their selection to UIA — escalate to the
                    // clipboard after the first miss instead of waiting ~630ms.
                    let target_process_id = foreground_process_id();
                    let target_process_name = target_process_id.and_then(process_image_basename);
                    let candidate = ClipboardFallbackCandidate {
                        attempt,
                        gesture_eligible,
                        target_process_id,
                        target_process_name: target_process_name.as_deref(),
                        pointer_process_id: root_window_process_id_at(point),
                    };
                    let decision = clipboard_fallback_decision(&candidate, &settings.borrow());
                    tracing::debug!(
                        platform = "windows",
                        attempt = attempt + 1,
                        gesture_eligible,
                        process = target_process_name.as_deref().unwrap_or_default(),
                        ?decision,
                        "[selection-toolbar-diagnostics] clipboard_fallback_decision"
                    );
                    if decision == ClipboardFallbackDecision::Allow {
                        let clipboard_started = Instant::now();
                        if let Some(observation) = try_clipboard_selection_fallback(
                            point,
                            target_process_id.unwrap_or_default(),
                        ) {
                            tracing::debug!(
                                platform = "windows",
                                attempt = attempt + 1,
                                outcome = "success",
                                chars = observation.text.chars().count(),
                                elapsed_ms = clipboard_started.elapsed().as_millis(),
                                "[selection-toolbar-diagnostics] clipboard_read"
                            );
                            let _ = sender.send(PlatformEvent::Selection(observation));
                            return;
                        }
                        tracing::debug!(
                            platform = "windows",
                            attempt = attempt + 1,
                            outcome = "empty",
                            elapsed_ms = clipboard_started.elapsed().as_millis(),
                            "[selection-toolbar-diagnostics] clipboard_read"
                        );
                    }
                }
            }
        }
        tracing::debug!(
            platform = "windows",
            attempts = SELECTION_PROBE_DELAYS_MS.len(),
            elapsed_ms = started.elapsed().as_millis(),
            "[selection-toolbar-diagnostics] mouse_probe_exhausted"
        );
    });
}

fn probe_selection_at(point: ScreenPoint) -> Option<SelectionObservation> {
    let started = Instant::now();
    let automation = UIAutomation::new()
        .inspect_err(|error| {
            tracing::debug!(
                platform = "windows",
                trigger = "mouse",
                outcome = "failed",
                stage = "uia_init",
                error_code = error.code(),
                elapsed_ms = started.elapsed().as_millis(),
                "[selection-toolbar-diagnostics] native_read"
            );
        })
        .ok()?;
    let element = automation
        .element_from_point(Point::new(point.x as i32, point.y as i32))
        .inspect_err(|error| {
            tracing::debug!(
                platform = "windows",
                trigger = "mouse",
                outcome = "failed",
                stage = "element_at_pointer",
                error_code = error.code(),
                elapsed_ms = started.elapsed().as_millis(),
                "[selection-toolbar-diagnostics] native_read"
            );
        })
        .ok()?;
    match read_selection_with_pointer(&element, Some(point)) {
        Ok(observation) => {
            tracing::debug!(
                platform = "windows",
                trigger = "mouse",
                outcome = if observation.is_some() {
                    "success"
                } else {
                    "empty"
                },
                chars = observation.as_ref().map(|value| value.text.chars().count()),
                elapsed_ms = started.elapsed().as_millis(),
                "[selection-toolbar-diagnostics] native_read"
            );
            observation
        }
        Err(error) => {
            tracing::debug!(
                platform = "windows",
                trigger = "mouse",
                outcome = "failed",
                stage = "selection",
                error_code = error.code(),
                elapsed_ms = started.elapsed().as_millis(),
                "[selection-toolbar-diagnostics] native_read"
            );
            None
        }
    }
}

pub fn open_permission_settings() -> Result<PermissionSettingsOutcome, String> {
    Ok(PermissionSettingsOutcome::PermissionPaneOpened)
}

pub fn permission_state() -> PermissionState {
    PermissionState::NotRequired
}

pub fn request_permission() -> Result<PermissionState, String> {
    Ok(PermissionState::NotRequired)
}

fn publish_selection(element: &UIElement, sender: &UnboundedSender<PlatformEvent>) {
    let started = Instant::now();
    tracing::debug!(
        platform = "windows",
        trigger = "event",
        "[selection-toolbar-diagnostics] native_read_started"
    );
    match read_selection_with_pointer(element, None) {
        Ok(Some(observation)) => {
            tracing::debug!(
                platform = "windows",
                trigger = "event",
                outcome = "success",
                chars = observation.text.chars().count(),
                elapsed_ms = started.elapsed().as_millis(),
                "[selection-toolbar-diagnostics] native_read"
            );
            let _ = sender.send(PlatformEvent::Selection(observation));
        }
        Ok(None) => {
            tracing::debug!(
                platform = "windows",
                trigger = "event",
                outcome = "empty",
                elapsed_ms = started.elapsed().as_millis(),
                "[selection-toolbar-diagnostics] native_read"
            );
            let _ = sender.send(PlatformEvent::Clear);
        }
        Err(error) => {
            tracing::debug!(
                platform = "windows",
                trigger = "event",
                outcome = "failed",
                stage = "selection",
                error_code = error.code(),
                elapsed_ms = started.elapsed().as_millis(),
                "[selection-toolbar-diagnostics] native_read"
            );
            let _ = sender.send(PlatformEvent::Error(RuntimeError {
                code: "uia_selection_failed".into(),
                message: error.to_string(),
            }));
        }
    }
}

fn read_selection_with_pointer(
    element: &UIElement,
    pointer: Option<ScreenPoint>,
) -> uiautomation::Result<Option<SelectionObservation>> {
    let pattern = match element.get_pattern::<UITextPattern>() {
        Ok(pattern) => pattern,
        Err(_) => {
            tracing::debug!(
                platform = "windows",
                reason = "text_pattern_unavailable",
                "[selection-toolbar-diagnostics] native_read_skipped"
            );
            return Ok(None);
        }
    };
    let Some(range) = pattern.get_selection()?.into_iter().next() else {
        tracing::debug!(
            platform = "windows",
            reason = "no_selection_range",
            "[selection-toolbar-diagnostics] native_read_skipped"
        );
        return Ok(None);
    };
    let text = range.get_text(-1)?;
    tracing::debug!(
        platform = "windows",
        chars = text.chars().count(),
        "[selection-toolbar-diagnostics] native_text_received"
    );
    if !is_actionable_selection_text(&text) {
        tracing::debug!(
            platform = "windows",
            reason = "non_actionable_text",
            "[selection-toolbar-diagnostics] native_read_skipped"
        );
        return Ok(None);
    }
    // Prefer mouse-up pointer placement; otherwise use UIA bounds when present.
    // WeChat-like UIs may omit bounding rects while still exposing text.
    let (anchor, anchor_kind) = if let Some(pointer) = pointer {
        (
            ScreenRect {
                x: pointer.x,
                y: pointer.y,
                width: 1.0,
                height: 1.0,
            },
            SelectionAnchorKind::Pointer,
        )
    } else if let Some(anchor) = first_bounding_rect(&range)? {
        (anchor, SelectionAnchorKind::SelectionRect)
    } else {
        (
            ScreenRect {
                x: 0.0,
                y: 0.0,
                width: 1.0,
                height: 1.0,
            },
            SelectionAnchorKind::SelectionRect,
        )
    };
    let process_id = element.get_process_id()?;
    let source_window = element
        .get_name()
        .ok()
        .filter(|name| !name.trim().is_empty())
        .unwrap_or_else(|| format!("window:{process_id}"));
    let runtime_id = element
        .get_runtime_id()?
        .into_iter()
        .map(|part| part.to_string())
        .collect::<Vec<_>>()
        .join(".");
    let source_app =
        process_image_basename(process_id).unwrap_or_else(|| format!("process:{process_id}"));

    Ok(Some(SelectionObservation {
        text,
        source_app,
        source_window,
        range_signature: runtime_id,
        anchor,
        anchor_kind,
    }))
}

fn try_clipboard_selection_fallback(
    pointer: ScreenPoint,
    target_process_id: u32,
) -> Option<SelectionObservation> {
    if modifier_keys_down() {
        tracing::debug!(
            platform = "windows",
            reason = "modifier_keys_down",
            "[selection-toolbar-diagnostics] clipboard_fallback_skipped"
        );
        return None;
    }
    // The user's clipboard must survive the synthetic copy; if it cannot be
    // captured completely, leave it untouched and skip the fallback.
    let snapshot = match ClipboardSnapshot::capture() {
        Ok(snapshot) => snapshot,
        Err(error) => {
            tracing::debug!(
                platform = "windows",
                reason = match error {
                    SnapshotError::Busy => "clipboard_busy",
                    SnapshotError::TooLarge => "clipboard_too_large",
                },
                "[selection-toolbar-diagnostics] clipboard_fallback_skipped"
            );
            return None;
        }
    };

    // Prefer Ctrl+C (works for most custom UIs). Try virtual-key then scan-code
    // forms, then WM_COPY for classic edit controls.
    let mut text = None;
    for use_scancode in [false, true] {
        if !is_copy_target_active(target_process_id) {
            break;
        }
        let sequence_before = clipboard::sequence_number();
        if !post_control_copy(target_process_id, use_scancode) {
            continue;
        }
        text = wait_for_clipboard_text(sequence_before);
        if text.is_some() {
            break;
        }
    }
    if text.is_none() {
        let sequence_before_wm = clipboard::sequence_number();
        if post_wm_copy(target_process_id) {
            text = wait_for_clipboard_text(sequence_before_wm);
        }
    }

    if !snapshot.restore_if_changed() {
        tracing::warn!(
            platform = "windows",
            "[selection-toolbar-diagnostics] clipboard_restore_incomplete"
        );
    }
    let text = text?;
    if !is_actionable_selection_text(&text) {
        return None;
    }
    let source_app = process_image_basename(target_process_id)
        .unwrap_or_else(|| format!("process:{target_process_id}"));
    let mut hasher = DefaultHasher::new();
    text.hash(&mut hasher);
    Some(SelectionObservation {
        text,
        source_app,
        source_window: format!("window:{target_process_id}"),
        range_signature: format!("clipboard:{:016x}", hasher.finish()),
        anchor: ScreenRect {
            x: pointer.x,
            y: pointer.y,
            width: 1.0,
            height: 1.0,
        },
        anchor_kind: SelectionAnchorKind::Pointer,
    })
}

fn foreground_process_id() -> Option<u32> {
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.0.is_null() {
            return None;
        }
        let mut process_id = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut process_id));
        (process_id != 0).then_some(process_id)
    }
}

fn is_copy_target_active(target_process_id: u32) -> bool {
    is_windows_copy_target_active(target_process_id, foreground_process_id())
}

fn post_control_copy(target_process_id: u32, use_scancode: bool) -> bool {
    if !is_copy_target_active(target_process_id) || modifier_keys_down() {
        return false;
    }
    // Virtual-key and scan-code forms: some apps only honour one of the two.
    let mut inputs = [
        keyboard_input(VK_CONTROL, false, use_scancode),
        keyboard_input(VK_C, false, use_scancode),
        keyboard_input(VK_C, true, use_scancode),
        keyboard_input(VK_CONTROL, true, use_scancode),
    ];
    unsafe { SendInput(&mut inputs, std::mem::size_of::<INPUT>() as i32) == inputs.len() as u32 }
}

fn post_wm_copy(target_process_id: u32) -> bool {
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.0.is_null() {
            return false;
        }
        let mut foreground_process_id = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut foreground_process_id));
        if !is_windows_copy_target_active(target_process_id, Some(foreground_process_id)) {
            return false;
        }
        // WM_COPY is handled by standard edit controls; custom UIs may ignore it.
        // windows 0.62+ takes Option for unused WPARAM/LPARAM (None == 0).
        let _ = SendMessageW(hwnd, WM_COPY, None, None);
        true
    }
}

fn keyboard_input(vk: VIRTUAL_KEY, key_up: bool, use_scancode: bool) -> INPUT {
    let scan = unsafe { MapVirtualKeyW(u32::from(vk.0), MAPVK_VK_TO_VSC) as u16 };
    let mut flags = if key_up {
        KEYEVENTF_KEYUP
    } else {
        KEYBD_EVENT_FLAGS(0)
    };
    if use_scancode {
        flags |= KEYEVENTF_SCANCODE;
    }
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: if use_scancode { VIRTUAL_KEY(0) } else { vk },
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn wait_for_clipboard_text(sequence_before: u32) -> Option<String> {
    let mut elapsed = 0u64;
    while elapsed < CLIPBOARD_FALLBACK_TIMEOUT_MS {
        thread::sleep(Duration::from_millis(CLIPBOARD_FALLBACK_INTERVAL_MS));
        elapsed = elapsed.saturating_add(CLIPBOARD_FALLBACK_INTERVAL_MS);
        if clipboard::sequence_number() == sequence_before {
            continue;
        }
        let Some(text) = clipboard::read_text() else {
            continue;
        };
        if is_actionable_selection_text(&text) {
            return Some(text);
        }
    }
    None
}

/// A held modifier would turn the injected Ctrl+C into another shortcut — for
/// example Ctrl+Alt+C after an Alt+drag block selection inserts © in Word.
fn modifier_keys_down() -> bool {
    [VK_SHIFT, VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN]
        .iter()
        .any(|key| unsafe { GetAsyncKeyState(i32::from(key.0)) } < 0)
}

/// Process owning the top-level window under `point`, so a release over
/// another window (including our own toolbar) never copies from the
/// foreground app.
fn root_window_process_id_at(point: ScreenPoint) -> Option<u32> {
    unsafe {
        let hit = WindowFromPoint(POINT {
            x: point.x as i32,
            y: point.y as i32,
        });
        if hit.0.is_null() {
            return None;
        }
        let root = GetAncestor(hit, GA_ROOT);
        let window: HWND = if root.0.is_null() { hit } else { root };
        let mut process_id = 0u32;
        GetWindowThreadProcessId(window, Some(&mut process_id));
        (process_id != 0).then_some(process_id)
    }
}

/// Stable filter key for Windows: lower-case executable basename (e.g. `notepad.exe`).
fn process_image_basename(process_id: u32) -> Option<String> {
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, process_id).ok()?;
        let path = process_image_path(handle);
        let _ = CloseHandle(handle);
        let path = path?;
        std::path::Path::new(&path)
            .file_name()
            .and_then(|name| name.to_str())
            .map(|name| name.to_ascii_lowercase())
    }
}

fn process_image_path(handle: HANDLE) -> Option<String> {
    use windows::Win32::System::Threading::QueryFullProcessImageNameW;
    unsafe {
        let mut buffer = vec![0u16; 1024];
        let mut size = buffer.len() as u32;
        QueryFullProcessImageNameW(
            handle,
            Default::default(),
            PWSTR(buffer.as_mut_ptr()),
            &mut size,
        )
        .ok()?;
        if size == 0 {
            return None;
        }
        Some(String::from_utf16_lossy(&buffer[..size as usize]))
    }
}

fn first_bounding_rect(range: &UITextRange) -> uiautomation::Result<Option<ScreenRect>> {
    let raw = unsafe { range.as_ref().GetBoundingRectangles()? };
    let values: Vec<f64> = SafeArray::from(raw).into_vector(VT_R8)?;
    tracing::debug!(
        platform = "windows",
        value_count = values.len(),
        width = values.get(2).copied(),
        height = values.get(3).copied(),
        anchor_valid = values.chunks_exact(4).next().is_some_and(|rect| {
            rect.iter().all(|value| value.is_finite()) && rect[2] > 0.0 && rect[3] > 0.0
        }),
        "[selection-toolbar-diagnostics] native_anchor"
    );
    Ok(values.chunks_exact(4).next().and_then(|rect| {
        (rect[2] > 0.0 && rect[3] > 0.0).then_some(ScreenRect {
            x: rect[0],
            y: rect[1],
            width: rect[2],
            height: rect[3],
        })
    }))
}

fn start_error(code: &str, message: String) -> PlatformStartError {
    PlatformStartError {
        permission: PermissionState::NotRequired,
        error: RuntimeError {
            code: code.into(),
            message,
        },
    }
}
