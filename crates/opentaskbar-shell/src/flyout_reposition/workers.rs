//! Reposition workers and the open-flyout monitor loop (including UIA panel measurement).
#![allow(clippy::borrow_as_ptr)] // windows-rs out-params intentionally take `&mut`/`&` receivers
#![allow(clippy::undocumented_unsafe_blocks)] // legacy Win32 wrappers; new unsafe blocks must carry SAFETY comments

use std::sync::atomic::Ordering;
use std::thread;
use std::time::{Duration, Instant};

use opentaskbar_core::log;
use opentaskbar_core::settings::{DockEdge, load_from, settings_path};
use windows::Win32::Foundation::HWND as WinHwnd;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    CoUninitialize,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, TreeScope_Descendants, UIA_PaneControlTypeId,
};
use windows_sys::Win32::Foundation::{HWND, RECT};
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;

use super::discovery::{
    apply_position, find_control_center_window, find_search_windows, find_start_window,
    is_valid_hwnd, is_window_live, largest_window, rect_area, window_pid, window_rect, work_area,
};
use super::geometry::{
    compute_flyout_target, compute_target, is_full_screen_canvas, taskbar_left_aligned,
    visible_panel_target,
};
use super::model::{
    ANCHOR_ATTEMPT, ANCHOR_VALID, ANCHORED, ANCHORED_HWND, ATTEMPT_DELAY_MS, ATTEMPTS, Anchor,
    CONTROL_CENTER_ATTEMPTS, CONTROL_CENTER_DELAY_MS, CONTROL_CENTER_REASSERT_MS, FlyoutKind,
    PANEL_REANCHOR_CHECK_INTERVAL, SEARCH_ATTEMPTS, SEARCH_DELAY_MS,
    SEARCH_REANCHOR_CHECK_INTERVAL, SEARCH_REANCHOR_RETRY_INTERVAL, SEARCH_SETTLE_DELAY_MS,
    SEARCH_SETTLE_FRAMES, SETTLE_DELAY_MS, SETTLE_FRAMES,
};
use super::state::{
    bump_generation, cancelled, clear_anchor_state, generation_for, is_enabled, mark_closed,
    set_anchored, token_is_current,
};
use crate::flyout_writer;

// ---- Public entry points -------------------------------------------------------

/// Schedules a native flyout reposition on a background worker for `kind`.
///
/// Returns `false` only when nothing could be scheduled (disabled feature,
/// invalid anchor or thread creation failure). The real result is reported
/// asynchronously via [`is_anchored`] for Start, so the UI thread never blocks
/// on shell animation frames. A new call cancels any in-flight worker for the
/// *same* flyout via its generation token, and journal restore cancels all.
pub fn reposition_flyout(kind: FlyoutKind, anchor: Anchor, hwnd_hint: usize) -> bool {
    if !is_enabled() {
        log::info(format!(
            "{}Anchor disabled by the native flyout flag.",
            kind.label()
        ));
        return false;
    }
    if !anchor.is_valid() {
        log::warn(format!(
            "{}Anchor rejected an empty anchor rect.",
            kind.label()
        ));
        if kind == FlyoutKind::Start {
            mark_closed();
        }
        return false;
    }
    let token = bump_generation(kind);
    if kind == FlyoutKind::Start {
        ANCHORED.store(false, Ordering::Release);
        ANCHOR_VALID.store(true, Ordering::Release);
        ANCHORED_HWND.store(0, Ordering::Release);
        ANCHOR_ATTEMPT.store(true, Ordering::Release);
    }
    let writer_token = flyout_writer::generation();
    let edge = load_from(&settings_path()).edge;
    let name = format!("opentaskbar-{}-anchor", kind.label().to_ascii_lowercase());
    let spawned = thread::Builder::new()
        .name(name)
        .spawn(move || flyout_worker(kind, anchor, hwnd_hint, edge, token, writer_token));
    if spawned.is_err() {
        log::error(format!(
            "{}Anchor could not spawn its reposition worker.",
            kind.label()
        ));
        if kind == FlyoutKind::Start {
            mark_closed();
        }
        return false;
    }
    log::info(format!(
        "{}Anchor scheduled [{},{}-{},{}], edge {edge:?}, hint {hwnd_hint:#x}.",
        kind.label(),
        anchor.left,
        anchor.top,
        anchor.right,
        anchor.bottom
    ));
    true
}

/// Back-compatible Start entry point. Kept for the app's UNCLOAKED callback.
pub fn reposition_start(anchor: Anchor, hwnd_hint: usize) -> bool {
    reposition_flyout(FlyoutKind::Start, anchor, hwnd_hint)
}
/// Clears the Start pending flag on every worker exit path, but never steals it
/// from a newer attempt (or from a close/open transition that bumped the token).
struct PendingGuard {
    token: u64,
    kind: FlyoutKind,
}

impl Drop for PendingGuard {
    fn drop(&mut self) {
        if self.kind == FlyoutKind::Start
            && token_is_current(self.token, generation_for(FlyoutKind::Start))
        {
            ANCHOR_ATTEMPT.store(false, Ordering::Release);
        }
    }
}

/// Journals a settled original rect. The second sample prevents an entrance
/// animation frame from being recorded; `flyout_writer::remember` enforces the
/// >= 100x100 size gate.
fn journal_original(hwnd: usize, pid: u32, canvas: bool, work: Anchor) {
    thread::sleep(Duration::from_millis(30));
    let Some(rect) = window_rect(hwnd) else {
        return;
    };
    let width = rect.right - rect.left;
    let height = rect.bottom - rect.top;
    let (left, top) = if canvas {
        (work.left, work.top)
    } else {
        (rect.left, rect.top)
    };
    flyout_writer::remember(hwnd, pid, left, top, width, height);
}
fn flyout_worker(
    kind: FlyoutKind,
    anchor: Anchor,
    hwnd_hint: usize,
    edge: DockEdge,
    token: u64,
    writer_token: u64,
) {
    let work = work_area(anchor);
    match kind {
        FlyoutKind::Start => start_worker(anchor, hwnd_hint, edge, token, writer_token, work),
        FlyoutKind::Search => search_worker(anchor, edge, token, writer_token, work),
        FlyoutKind::ControlCenter => control_center_worker(anchor, edge, token, writer_token, work),
    }
}
fn dpi_for(hwnd: usize) -> u32 {
    // SAFETY: DPI query on a handle validated by the caller.
    let dpi = unsafe { GetDpiForWindow(hwnd as HWND) };
    if dpi == 0 { 96 } else { dpi }
}
fn start_worker(
    anchor: Anchor,
    hwnd_hint: usize,
    edge: DockEdge,
    token: u64,
    writer_token: u64,
    work: Anchor,
) {
    let _pending = PendingGuard {
        token,
        kind: FlyoutKind::Start,
    };
    let mut previous_rect = None;
    for _ in 0..ATTEMPTS {
        thread::sleep(Duration::from_millis(ATTEMPT_DELAY_MS));
        if cancelled(FlyoutKind::Start, token, writer_token) {
            return;
        }
        // A cloak-event HWND can be recycled; revalidate every round, then
        // fall back to PID + class/title discovery.
        let hwnd = if is_valid_hwnd(hwnd_hint) {
            hwnd_hint
        } else {
            let Some(found) = find_start_window() else {
                continue;
            };
            found
        };
        if !is_valid_hwnd(hwnd) {
            continue;
        }
        let Some(rect) = window_rect(hwnd) else {
            continue;
        };
        let width = rect.right - rect.left;
        let height = rect.bottom - rect.top;
        if width <= 0 || height <= 0 {
            continue;
        }
        let observed_rect = (rect.left, rect.top, rect.right, rect.bottom);
        if previous_rect.replace(observed_rect) != Some(observed_rect) {
            continue;
        }
        let mut pid = 0u32;
        // SAFETY: reading the PID of a window validated just above.
        unsafe { GetWindowThreadProcessId(hwnd as HWND, &mut pid) };
        let canvas = is_full_screen_canvas(width, work.width());
        // Journal the *original* settled position before the first move. The
        // writer rejects rects smaller than 100x100 (animation frames).
        journal_original(hwnd, pid, canvas, work);

        let dpi = unsafe { GetDpiForWindow(hwnd as HWND) };
        let dpi = if dpi == 0 { 96 } else { dpi };
        let (x, y) = compute_target(anchor, width, height, work, edge, dpi);
        if cancelled(FlyoutKind::Start, token, writer_token) || !is_valid_hwnd(hwnd) {
            return;
        }
        if !apply_position(hwnd, x, y) {
            continue;
        }
        for _ in 0..SETTLE_FRAMES {
            thread::sleep(Duration::from_millis(SETTLE_DELAY_MS));
            if cancelled(FlyoutKind::Start, token, writer_token) || !is_valid_hwnd(hwnd) {
                return;
            }
            apply_position(hwnd, x, y);
        }
        // Explorer can re-assert its own Z-order/position right after the
        // entrance transition; one final move wins that race.
        if cancelled(FlyoutKind::Start, token, writer_token)
            || !is_valid_hwnd(hwnd)
            || !apply_position(hwnd, x, y)
        {
            return;
        }
        if !set_anchored(hwnd, token, writer_token) {
            return;
        }
        log::result(
            "StartAnchor",
            "anchored",
            true,
            true,
            &[
                ("hwnd", format!("{hwnd:#x}")),
                ("x", x.to_string()),
                ("y", y.to_string()),
                (
                    "anchor",
                    format!(
                        "{},{},{},{}",
                        anchor.left, anchor.top, anchor.right, anchor.bottom
                    ),
                ),
                (
                    "work",
                    format!("{},{},{},{}", work.left, work.top, work.right, work.bottom),
                ),
                (
                    "window",
                    format!("{},{},{},{}", width, height, rect.left, rect.top),
                ),
                ("dpi", dpi.to_string()),
                ("canvas", canvas.to_string()),
                (
                    "panel_source",
                    if canvas {
                        "nominal".to_owned()
                    } else {
                        "window".to_owned()
                    },
                ),
            ],
        );
        monitor_while_open(hwnd, token, writer_token, anchor, edge, work, (x, y));
        return;
    }
    log::result("StartAnchor", "window-not-found", false, false, &[]);
    ANCHORED.store(false, Ordering::Release);
    ANCHOR_VALID.store(false, Ordering::Release);
    ANCHORED_HWND.store(0, Ordering::Release);
}
struct AutomationApartment(bool);

impl AutomationApartment {
    fn initialize() -> Option<Self> {
        // SAFETY: This monitor thread owns its COM apartment for its lifetime.
        let result = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        result.is_ok().then_some(Self(true))
    }
}

impl Drop for AutomationApartment {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: paired with the successful CoInitializeEx on this thread.
            unsafe { CoUninitialize() };
        }
    }
}

fn visible_start_panel_rect(automation: &IUIAutomation, hwnd: usize, work: Anchor) -> Option<RECT> {
    // SAFETY: hwnd is checked by the caller and all returned COM interfaces are scoped locally.
    let root = unsafe { automation.ElementFromHandle(WinHwnd(hwnd as *mut _)) }.ok()?;
    let condition = unsafe { automation.CreateTrueCondition() }.ok()?;
    let descendants = unsafe { root.FindAll(TreeScope_Descendants, &condition) }.ok()?;
    let count = unsafe { descendants.Length() }.ok()?.clamp(0, 512);
    let host = window_rect(hwnd)?;
    if !is_full_screen_canvas(host.right - host.left, work.width()) {
        return None;
    }
    let host_area = rect_area(host);
    let mut best: Option<(RECT, i64)> = None;

    for index in 0..count {
        // SAFETY: index is bounded by the valid array length above.
        let Ok(element) = (unsafe { descendants.GetElement(index) }) else {
            continue;
        };
        // SAFETY: CurrentControlType and CurrentBoundingRectangle are UIA read-only properties.
        let Ok(control_type) = (unsafe { element.CurrentControlType() }) else {
            continue;
        };
        if control_type != UIA_PaneControlTypeId {
            continue;
        }
        if !unsafe { element.CurrentIsOffscreen() }.is_ok_and(|value| value.0 == 0) {
            continue;
        }
        let Ok(uia_rect) = (unsafe { element.CurrentBoundingRectangle() }) else {
            continue;
        };
        let rect = RECT {
            left: uia_rect.left,
            top: uia_rect.top,
            right: uia_rect.right,
            bottom: uia_rect.bottom,
        };
        let width = rect.right.saturating_sub(rect.left);
        let height = rect.bottom.saturating_sub(rect.top);
        if width <= 0 || height <= 0 {
            continue;
        }
        let area = i64::from(width) * i64::from(height);
        if area >= host_area || area < host_area / 16 {
            continue;
        }
        if best.is_none_or(|(_, best_area)| area > best_area) {
            best = Some((rect, area));
        }
    }
    best.map(|(rect, _)| rect)
}
/// Keeps `is_anchored()` honest: once the Start flyout closes (or its handle is
/// recycled), the flag drops without needing a callback from the app crate.
fn monitor_while_open(
    hwnd: usize,
    token: u64,
    writer_token: u64,
    anchor: Anchor,
    edge: DockEdge,
    work: Anchor,
    target: (i32, i32),
) {
    let _apartment = AutomationApartment::initialize();
    let automation = _apartment.as_ref().and_then(|_| {
        // SAFETY: COM is initialized on this monitor thread.
        unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) }.ok()
    });
    let left_aligned = taskbar_left_aligned();
    let mut misses = 0u8;
    let mut last_search_hwnd = 0usize;
    let mut last_search_reanchor = None;
    let mut next_search_check = Instant::now();
    let mut next_panel_check = Instant::now();
    loop {
        thread::sleep(Duration::from_millis(100));
        if cancelled(FlyoutKind::Start, token, writer_token) {
            return;
        }
        if is_valid_hwnd(hwnd) {
            misses = 0;
            let now = Instant::now();
            let panel_check_due = now >= next_panel_check;
            let measured_panel = if panel_check_due {
                next_panel_check = now + PANEL_REANCHOR_CHECK_INTERVAL;
                automation
                    .as_ref()
                    .and_then(|uia| visible_start_panel_rect(uia, hwnd, work))
            } else {
                None
            };
            if let (Some(panel), Some(host)) = (measured_panel, window_rect(hwnd)) {
                let panel_width = panel.right.saturating_sub(panel.left);
                let panel_height = panel.bottom.saturating_sub(panel.top);
                let desired = visible_panel_target(
                    anchor,
                    panel_width,
                    panel_height,
                    work,
                    edge,
                    dpi_for(hwnd),
                    left_aligned,
                );
                let host_target = (
                    host.left
                        .saturating_add(desired.0.saturating_sub(panel.left)),
                    host.top.saturating_add(desired.1.saturating_sub(panel.top)),
                );
                if (host.left, host.top) != host_target {
                    apply_position(hwnd, host_target.0, host_target.1);
                }
            } else if (automation.is_none() || panel_check_due)
                && let Some(rect) = window_rect(hwnd)
                && (rect.left, rect.top) != target
            {
                apply_position(hwnd, target.0, target.1);
            }

            if now >= next_search_check {
                next_search_check = now + SEARCH_REANCHOR_CHECK_INTERVAL;
                let search_hwnd = largest_window(find_search_windows()).unwrap_or(0);
                if search_hwnd == 0 {
                    last_search_hwnd = 0;
                    last_search_reanchor = None;
                    continue;
                }

                let Some(rect) = window_rect(search_hwnd) else {
                    continue;
                };
                let width = rect.right - rect.left;
                let height = rect.bottom - rect.top;
                if width < 100 || height < 100 {
                    continue;
                }
                let target = compute_flyout_target(
                    FlyoutKind::Search,
                    anchor,
                    width,
                    height,
                    work,
                    edge,
                    dpi_for(search_hwnd),
                );
                let moved_from_target = (rect.left, rect.top) != target;
                let newly_opened = search_hwnd != last_search_hwnd;
                last_search_hwnd = search_hwnd;
                let retry_due = last_search_reanchor.is_none_or(|at: Instant| {
                    now.saturating_duration_since(at) >= SEARCH_REANCHOR_RETRY_INTERVAL
                });
                if moved_from_target
                    && (newly_opened || retry_due)
                    && reposition_flyout(FlyoutKind::Search, anchor, search_hwnd)
                {
                    last_search_reanchor = Some(now);
                }
            }
        } else {
            misses += 1;
            if misses >= 2 {
                clear_anchor_state();
                log::info("StartAnchor cleared: Start window closed.");
                return;
            }
        }
    }
}
/// `RepositionSearchAsync` parity: bounded discovery, journal the original
/// rect, re-assert across settle frames. Search uses its own generation, so it
/// never cancels a Start worker running at the same time.
fn search_worker(anchor: Anchor, edge: DockEdge, token: u64, writer_token: u64, work: Anchor) {
    for _ in 0..SEARCH_ATTEMPTS {
        thread::sleep(Duration::from_millis(SEARCH_DELAY_MS));
        if cancelled(FlyoutKind::Search, token, writer_token) {
            return;
        }
        let Some(hwnd) = largest_window(find_search_windows()) else {
            continue;
        };
        let Some(rect) = window_rect(hwnd) else {
            continue;
        };
        let width = rect.right - rect.left;
        let height = rect.bottom - rect.top;
        // A search flyout smaller than this is an entrance animation frame.
        if width < 100 || height < 100 {
            continue;
        }
        journal_original(hwnd, window_pid(hwnd), false, work);
        let dpi = dpi_for(hwnd);
        let (x, y) =
            compute_flyout_target(FlyoutKind::Search, anchor, width, height, work, edge, dpi);
        if cancelled(FlyoutKind::Search, token, writer_token) || !is_window_live(hwnd) {
            return;
        }
        if !apply_position(hwnd, x, y) {
            continue;
        }
        for _ in 0..SEARCH_SETTLE_FRAMES {
            thread::sleep(Duration::from_millis(SEARCH_SETTLE_DELAY_MS));
            if cancelled(FlyoutKind::Search, token, writer_token) || !is_window_live(hwnd) {
                return;
            }
            apply_position(hwnd, x, y);
        }
        log::result(
            "SearchAnchor",
            "anchored",
            true,
            true,
            &[
                ("hwnd", format!("{hwnd:#x}")),
                ("x", x.to_string()),
                ("y", y.to_string()),
            ],
        );
        return;
    }
    log::result("SearchAnchor", "window-not-found", false, false, &[]);
}
/// `RepositionControlCenterAsync` parity: class + PID discovery, one
/// re-assert after the shell finishes its entrance animation, and the same
/// journal remember/restore path as the other flyouts.
fn control_center_worker(
    anchor: Anchor,
    edge: DockEdge,
    token: u64,
    writer_token: u64,
    work: Anchor,
) {
    for _ in 0..CONTROL_CENTER_ATTEMPTS {
        thread::sleep(Duration::from_millis(CONTROL_CENTER_DELAY_MS));
        if cancelled(FlyoutKind::ControlCenter, token, writer_token) {
            return;
        }
        let Some(hwnd) = find_control_center_window() else {
            continue;
        };
        let Some(rect) = window_rect(hwnd) else {
            continue;
        };
        let width = rect.right - rect.left;
        let height = rect.bottom - rect.top;
        if width < 80 || height < 80 {
            continue;
        }
        journal_original(hwnd, window_pid(hwnd), false, work);
        let dpi = dpi_for(hwnd);
        let (x, y) = compute_flyout_target(
            FlyoutKind::ControlCenter,
            anchor,
            width,
            height,
            work,
            edge,
            dpi,
        );
        if cancelled(FlyoutKind::ControlCenter, token, writer_token)
            || !is_window_live(hwnd)
            || !apply_position(hwnd, x, y)
        {
            return;
        }
        // One real re-assert after the entrance animation (reference line: 75 ms).
        thread::sleep(Duration::from_millis(CONTROL_CENTER_REASSERT_MS));
        if cancelled(FlyoutKind::ControlCenter, token, writer_token) || !is_window_live(hwnd) {
            return;
        }
        apply_position(hwnd, x, y);
        log::result(
            "ControlCenterAnchor",
            "anchored",
            true,
            true,
            &[
                ("hwnd", format!("{hwnd:#x}")),
                ("x", x.to_string()),
                ("y", y.to_string()),
            ],
        );
        return;
    }
    log::result("ControlCenterAnchor", "window-not-found", false, false, &[]);
}
