//! Community/portable-only `Shell_TrayWnd` forwarding spy.
//!
//! Creates a hidden forwarding `Shell_TrayWnd` spy window above Explorer's
//! `Shell_TrayWnd` in Z-order (same `ZBID_DESKTOP` band). Every incoming
//! `WM_COPYDATA` is parsed when `dwData == 1` (`SHELLTRAYDATA` / `NIM_*`) and
//! immediately forwarded to Explorer's real `Shell_TrayWnd` (discovered via
//! `opentaskbar_shell::native_tray::find()`, which skips our own PID), so
//! Explorer's native tray, `SHAppBarMessage`, and `Shell_NotifyIconGetRect`
//! continue working transparently.
//!
//! Because all updates arrive via `NIM_ADD` / `NIM_MODIFY` / `NIM_DELETE` /
//! `NIM_SETVERSION` and `TaskbarCreated`, there is zero background polling.
//!
//! The parent module only declares this file under
//! `#[cfg(not(feature = "store"))]`: Microsoft Store builds contain no fake
//! `Shell_TrayWnd` class, no `WM_COPYDATA` interception, no UIPI message-filter
//! change and no `TaskbarCreated` broadcast. `cargo xtask gate policy` keeps
//! those primitives confined to this file.

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::thread::JoinHandle;

use opentaskbar_shell::native_tray;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    ChangeWindowMessageFilterEx, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
    GetMessageW, GetWindowRect, GetWindowThreadProcessId, HWND_BROADCAST, HWND_TOPMOST, KillTimer,
    MSG, MSGFLT_ALLOW, PostMessageW, PostQuitMessage, RegisterClassExW, RegisterWindowMessageW,
    SMTO_ABORTIFHUNG, SMTO_NORMAL, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SendMessageTimeoutW,
    SendNotifyMessageW, SetTimer, SetWindowPos, TranslateMessage, UnregisterClassW, WM_COPYDATA,
    WM_DESTROY, WM_TIMER, WM_USER, WNDCLASSEXW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_POPUP,
};

use super::{
    LiveTrayIcon, LiveTrayStore, SHELL_TRAY_MIN_BYTES, is_live_icon_valid, parse_shell_tray_data,
    process_image_path,
};
use crate::win32_helpers::wide;

/// `COPYDATASTRUCT.dwData` value for `Shell_NotifyIconW` packets.
const COPYDATA_TRAY_NOTIFY: usize = 1;

/// Matches `opentaskbar_shell::taskbar::broadcast_wparam("self")`.
const SELF_BROADCAST_WPARAM: usize = 1;

/// Private message to cleanly shut down the spy thread.
const WM_STOP_SPY: u32 = WM_USER + 0x72;
/// One-shot timer ID for delayed `TaskbarCreated` re-broadcast after startup or Explorer restart.
const TIMER_REBROADCAST: usize = 1;
const REBROADCAST_DELAY_MS: u32 = 3_000;

#[repr(C)]
struct CopyDataStruct {
    tag: usize,
    size: u32,
    payload: *const c_void,
}

static STORE: OnceLock<Mutex<LiveTrayStore>> = OnceLock::new();
static TASKBAR_GENERATION: AtomicUsize = AtomicUsize::new(0);
static SPY_RUNNING: AtomicBool = AtomicBool::new(false);
static STOP_REQUESTED: AtomicBool = AtomicBool::new(false);
static SPY_HWND: AtomicUsize = AtomicUsize::new(0);
static TASKBAR_CREATED_MSG: AtomicUsize = AtomicUsize::new(0);
static SPY_THREAD: OnceLock<Mutex<Option<JoinHandle<()>>>> = OnceLock::new();

fn store() -> &'static Mutex<LiveTrayStore> {
    STORE.get_or_init(|| Mutex::new(LiveTrayStore::default()))
}

/// Returns the observed Explorer taskbar generation for cache invalidation.
#[must_use]
pub fn taskbar_generation() -> usize {
    TASKBAR_GENERATION.load(Ordering::Acquire)
}

fn mirror_explorer_rect(spy_hwnd: HWND) {
    let Some(explorer) = native_tray::find() else {
        return;
    };
    let mut rc = RECT::default();
    // SAFETY: `explorer.hwnd` is a validated Explorer `Shell_TrayWnd` handle.
    if unsafe { GetWindowRect(explorer.hwnd as HWND, &raw mut rc) } != 0 {
        let w = (rc.right - rc.left).max(1);
        let h = (rc.bottom - rc.top).max(1);
        // SAFETY: repositions our own hidden spy window above Explorer in Z-order
        // without activating or showing it.
        unsafe {
            SetWindowPos(
                spy_hwnd,
                HWND_TOPMOST,
                rc.left,
                rc.top,
                w,
                h,
                SWP_NOACTIVATE,
            );
        }
    } else {
        // SAFETY: ensures our hidden spy window stays topmost without showing it.
        unsafe {
            SetWindowPos(
                spy_hwnd,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }
}

unsafe extern "system" fn spy_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let taskbar_created = TASKBAR_CREATED_MSG.load(Ordering::Relaxed) as u32;

    if msg == WM_COPYDATA {
        if lparam != 0 {
            // SAFETY: `lparam` is a valid `COPYDATASTRUCT` pointer for the
            // duration of `WM_COPYDATA`.
            let cds = unsafe { &*(lparam as *const CopyDataStruct) };
            if cds.tag == COPYDATA_TRAY_NOTIFY
                && !cds.payload.is_null()
                && cds.size >= SHELL_TRAY_MIN_BYTES as u32
            {
                // SAFETY: `payload` holds `size` readable bytes for `WM_COPYDATA`.
                let bytes = unsafe {
                    std::slice::from_raw_parts(cds.payload.cast::<u8>(), cds.size as usize)
                };
                if let Some(event) = parse_shell_tray_data(bytes) {
                    let mut pid = 0u32;
                    if event.hwnd != 0 {
                        // SAFETY: Win32 validates the candidate HWND.
                        unsafe { GetWindowThreadProcessId(event.hwnd as HWND, &raw mut pid) };
                    }
                    // Skip our own hosted pinned-tray mirror icons so we never
                    // list OpenTaskbar's own duplicate icons.
                    if pid != std::process::id() {
                        let exe_path = process_image_path(pid);
                        store()
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner)
                            .apply(event, pid, exe_path);
                    }
                }
            }
        }
        // Always forward every `WM_COPYDATA` (AppBar, NotifyIcon, GetRect, etc.)
        // to Explorer's real `Shell_TrayWnd` with a bounded timeout so a hung
        // Explorer can never deadlock the spy thread or calling apps.
        if let Some(explorer) = native_tray::find()
            && explorer.hwnd != hwnd as usize
        {
            let mut result = 0usize;
            // SAFETY: forwarding the live `WM_COPYDATA` to Explorer's validated
            // `Shell_TrayWnd` with `SMTO_ABORTIFHUNG` and a 2 s cap.
            let ok = unsafe {
                SendMessageTimeoutW(
                    explorer.hwnd as HWND,
                    WM_COPYDATA,
                    wparam,
                    lparam,
                    SMTO_ABORTIFHUNG | SMTO_NORMAL,
                    2_000,
                    &raw mut result,
                )
            };
            if ok != 0 {
                return result as LRESULT;
            }
        }
        return 0;
    }

    if taskbar_created != 0 && msg == taskbar_created {
        // Explorer restarted when `wParam == 0` (not our own startup broadcast).
        if wparam == 0 {
            TASKBAR_GENERATION.fetch_add(1, Ordering::AcqRel);
            store()
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clear();
            mirror_explorer_rect(hwnd);
            // SAFETY: arms a one-shot timer on our own spy window so apps that
            // finish re-initializing after an Explorer restart register through us.
            unsafe {
                let _ = SetTimer(hwnd, TIMER_REBROADCAST, REBROADCAST_DELAY_MS, None);
            }
        }
        return 0;
    }

    match msg {
        WM_TIMER if wparam == TIMER_REBROADCAST => {
            // SAFETY: cancels our own one-shot timer.
            unsafe {
                let _ = KillTimer(hwnd, TIMER_REBROADCAST);
            }
            mirror_explorer_rect(hwnd);
            if taskbar_created != 0 {
                // SAFETY: asynchronous broadcast so late-starting tray apps
                // register their icons through our spy.
                unsafe {
                    SendNotifyMessageW(HWND_BROADCAST, taskbar_created, SELF_BROADCAST_WPARAM, 0);
                }
            }
            0
        }
        WM_STOP_SPY => {
            // SAFETY: destroying our own spy window on its owning thread.
            unsafe { DestroyWindow(hwnd) };
            0
        }
        WM_DESTROY => {
            // SAFETY: cancels any pending one-shot timer on teardown.
            unsafe {
                let _ = KillTimer(hwnd, TIMER_REBROADCAST);
            }
            SPY_HWND.store(0, Ordering::Release);
            opentaskbar_shell::appbar::set_shell_tray_spy_hwnd(0);
            // SAFETY: exits the spy thread's `GetMessageW` loop.
            unsafe { PostQuitMessage(0) };
            0
        }
        _ => {
            // SAFETY: default Win32 message processing for our hidden window.
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
    }
}

/// Starts the event-driven `Shell_TrayWnd` forwarding spy thread if not already
/// running, and broadcasts `TaskbarCreated` once so already-running apps
/// re-register their live tray icons.
pub fn start() -> bool {
    if SPY_RUNNING.swap(true, Ordering::AcqRel) {
        return true;
    }
    STOP_REQUESTED.store(false, Ordering::Release);
    let handle = std::thread::Builder::new()
        .name("opentaskbar-live-tray".to_owned())
        .spawn(run_spy_thread);
    if let Ok(thread) = handle {
        *SPY_THREAD
            .get_or_init(|| Mutex::new(None))
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(thread);
        true
    } else {
        SPY_RUNNING.store(false, Ordering::Release);
        false
    }
}

fn run_spy_thread() {
    let class_name = wide("Shell_TrayWnd");
    // SAFETY: `GetModuleHandleW(null)` returns the current executable's HINSTANCE.
    let hinstance = unsafe { GetModuleHandleW(std::ptr::null()) };
    let wc = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(spy_wnd_proc),
        hInstance: hinstance,
        lpszClassName: class_name.as_ptr(),
        ..unsafe { std::mem::zeroed() }
    };
    // SAFETY: registering a process-local `Shell_TrayWnd` class for our spy.
    let atom = unsafe { RegisterClassExW(&raw const wc) };

    let tc_name = wide("TaskbarCreated");
    // SAFETY: registers the standard shell restart broadcast message.
    let tc_msg = unsafe { RegisterWindowMessageW(tc_name.as_ptr()) };
    TASKBAR_CREATED_MSG.store(tc_msg as usize, Ordering::Relaxed);

    // SAFETY: creates a hidden, non-activating topmost window on this thread.
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class_name.as_ptr(),
            std::ptr::null(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinstance,
            std::ptr::null(),
        )
    };
    if hwnd.is_null() {
        if atom != 0 {
            // SAFETY: unregister class if window creation failed.
            unsafe { UnregisterClassW(class_name.as_ptr(), hinstance) };
        }
        SPY_RUNNING.store(false, Ordering::Release);
        return;
    }

    SPY_HWND.store(hwnd as usize, Ordering::Release);
    opentaskbar_shell::appbar::set_shell_tray_spy_hwnd(hwnd as usize);
    if STOP_REQUESTED.load(Ordering::Acquire) {
        // `stop()` raced ahead of `CreateWindowExW`; tear down immediately
        // instead of entering `GetMessageW` and deadlocking `thread.join()`.
        // SAFETY: destroying our own window on its owning thread.
        unsafe { DestroyWindow(hwnd) };
        SPY_HWND.store(0, Ordering::Release);
        opentaskbar_shell::appbar::set_shell_tray_spy_hwnd(0);
        if atom != 0 {
            // SAFETY: unregister our class after our window has been destroyed.
            unsafe { UnregisterClassW(class_name.as_ptr(), hinstance) };
        }
        SPY_RUNNING.store(false, Ordering::Release);
        return;
    }
    // Allow `WM_COPYDATA` across integrity levels (UIPI).
    // SAFETY: `hwnd` is our own live window.
    unsafe {
        ChangeWindowMessageFilterEx(hwnd, WM_COPYDATA, MSGFLT_ALLOW, std::ptr::null_mut());
    }
    mirror_explorer_rect(hwnd);

    // Ask already-running apps to re-register their tray icons through our spy
    // (which forwards every packet to Explorer so Explorer stays in sync).
    if tc_msg != 0 {
        // SAFETY: asynchronous broadcast so a hung window cannot block startup.
        unsafe {
            SendNotifyMessageW(HWND_BROADCAST, tc_msg, SELF_BROADCAST_WPARAM, 0);
            let _ = SetTimer(hwnd, TIMER_REBROADCAST, REBROADCAST_DELAY_MS, None);
        }
    }

    let mut msg: MSG = unsafe { std::mem::zeroed() };
    // SAFETY: standard Win32 message loop for this thread's window.
    unsafe {
        while GetMessageW(&raw mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&raw const msg);
            DispatchMessageW(&raw const msg);
        }
    }

    SPY_HWND.store(0, Ordering::Release);
    if atom != 0 {
        // SAFETY: unregister our class after our window has been destroyed.
        unsafe { UnregisterClassW(class_name.as_ptr(), hinstance) };
    }
    SPY_RUNNING.store(false, Ordering::Release);
}

/// Stops the forwarding spy window and waits for its thread to exit cleanly.
pub fn stop() {
    STOP_REQUESTED.store(true, Ordering::Release);
    let hwnd = SPY_HWND.load(Ordering::Acquire);
    if hwnd != 0 {
        // SAFETY: posting our private stop message to our own spy window.
        unsafe {
            PostMessageW(hwnd as HWND, WM_STOP_SPY, 0, 0);
        }
    }
    if let Some(lock) = SPY_THREAD.get()
        && let Some(thread) = lock.lock().unwrap_or_else(PoisonError::into_inner).take()
    {
        let _ = thread.join();
    }
    store()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clear();
    SPY_RUNNING.store(false, Ordering::Release);
}

/// Returns whether the live tray spy is currently active.
#[must_use]
pub fn is_running() -> bool {
    SPY_RUNNING.load(Ordering::Acquire) && SPY_HWND.load(Ordering::Acquire) != 0
}

/// Returns a validated snapshot of all currently active, visible live tray
/// icons, pruning any dead/recycled HWNDs or exited processes on demand.
#[must_use]
pub fn snapshot() -> Vec<LiveTrayIcon> {
    let mut guard = store().lock().unwrap_or_else(PoisonError::into_inner);
    guard.prune_invalid(is_live_icon_valid);
    guard.visible_icons()
}
