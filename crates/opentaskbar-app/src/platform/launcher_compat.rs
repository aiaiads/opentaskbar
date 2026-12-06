//! Seamless coexistence with external Command Palette and launcher apps on Windows.
//!
//! Identifies foreground Command Palette / launcher windows (PowerToys Command Palette,
//! PowerToys Run, Flow Launcher, Raycast, Fluent Search, Listary, ueli, Keypirinha,
//! Wox, Everything) by executable basename and Win32 window-class heuristics, and
//! exposes pure policy functions governing topmost Z-order yielding, edge-reveal
//! suppression, and automatic popup dismissal.

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, Ordering};

use windows_sys::Win32::Foundation::{CloseHandle, HWND};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcessId, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetClassNameW, GetForegroundWindow, GetWindowThreadProcessId, IsIconic, IsWindowVisible,
};

/// Known external Command Palette / launcher process executable basenames (matched case-insensitively).
pub const KNOWN_LAUNCHER_EXES: &[&str] = &[
    "Microsoft.CmdPal.UI.exe",
    "PowerToys.PowerLauncher.exe",
    "Flow.Launcher.exe",
    "Raycast.exe",
    "FluentSearch.exe",
    "Listary.exe",
    "ueli.exe",
    "Keypirinha.exe",
    "Wox.exe",
    "Everything.exe",
];

/// Window class prefixes that unambiguously identify external launcher windows even when
/// full process image querying is unavailable (e.g. elevated launcher processes).
const KNOWN_LAUNCHER_CLASS_PREFIXES: &[&str] = &["Listary_WidgetWin", "Keypirinha"];

/// Specific substrings embedded in WPF/WinUI launcher `HwndWrapper[...]` window classes.
const KNOWN_LAUNCHER_CLASS_SUBSTRINGS: &[&str] = &[
    "Microsoft.CmdPal",
    "PowerToys.PowerLauncher",
    "Flow.Launcher",
    "FluentSearch",
];

/// Process-wide mirror of `DockSettings::command_palette_compat_enabled` (default `true`).
static COMPAT_ENABLED: AtomicBool = AtomicBool::new(true);

thread_local! {
    /// Tiny per-thread cache `(hwnd, pid, is_launcher)` to keep repeated foreground checks
    /// on the UI thread O(1) without redundant `OpenProcess` calls.
    static LAST_FOREGROUND_PROBE: Cell<(usize, u32, bool)> = const { Cell::new((0, 0, false)) };
}

/// Updates the global Command Palette compatibility toggle from `DockSettings`.
pub fn set_enabled(enabled: bool) {
    COMPAT_ENABLED.store(enabled, Ordering::Relaxed);
}

/// Returns whether Command Palette compatibility is currently enabled.
#[must_use]
pub fn is_enabled() -> bool {
    COMPAT_ENABLED.load(Ordering::Relaxed)
}

/// Extracts the executable basename from a Windows or POSIX path (stripping whitespace/quotes).
#[must_use]
pub fn exe_basename(path_or_name: &str) -> &str {
    let trimmed = path_or_name.trim().trim_matches('"');
    trimmed.rsplit(['\\', '/']).next().unwrap_or(trimmed).trim()
}

/// Returns `true` when `path_or_name` matches one of the known external Command Palette /
/// launcher executable basenames (case-insensitive).
#[must_use]
pub fn is_known_launcher_exe(path_or_name: &str) -> bool {
    let basename = exe_basename(path_or_name);
    if basename.is_empty() {
        return false;
    }
    KNOWN_LAUNCHER_EXES
        .iter()
        .any(|known| basename.eq_ignore_ascii_case(known))
}

/// Returns `true` when `class_name` matches a specific external Command Palette / launcher
/// Win32 window class heuristic (case-insensitive, avoiding broad generic classes).
#[must_use]
pub fn is_known_launcher_class(class_name: &str) -> bool {
    let trimmed = class_name.trim();
    if trimmed.is_empty() {
        return false;
    }
    if trimmed.eq_ignore_ascii_case("EVERYTHING") {
        return true;
    }
    if KNOWN_LAUNCHER_CLASS_PREFIXES.iter().any(|prefix| {
        trimmed
            .get(..prefix.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(prefix))
    }) {
        return true;
    }
    let lower = trimmed.to_ascii_lowercase();
    KNOWN_LAUNCHER_CLASS_SUBSTRINGS
        .iter()
        .any(|needle| lower.contains(&needle.to_ascii_lowercase()))
}

/// Pure matcher combining process executable path/basename and Win32 window class heuristics.
#[must_use]
pub fn is_known_launcher_window(exe_path: Option<&str>, class_name: Option<&str>) -> bool {
    exe_path.is_some_and(is_known_launcher_exe) || class_name.is_some_and(is_known_launcher_class)
}

/// Pure policy: skip dock/island `HWND_TOPMOST` re-assertion while a known launcher is foreground.
#[must_use]
pub const fn should_yield_topmost(compat_enabled: bool, launcher_foreground: bool) -> bool {
    compat_enabled && launcher_foreground
}

/// Pure policy: suppress hover/edge-peek auto-show while the user is interacting with a launcher.
#[must_use]
pub const fn should_suppress_edge_reveal(compat_enabled: bool, launcher_foreground: bool) -> bool {
    compat_enabled && launcher_foreground
}

/// Pure policy: auto-dismiss open OpenTaskBar flyouts and context menus when a launcher takes focus.
#[must_use]
pub const fn should_dismiss_popups_on_foreground(
    compat_enabled: bool,
    launcher_foreground: bool,
) -> bool {
    compat_enabled && launcher_foreground
}

fn query_process_image_path(pid: u32) -> Option<String> {
    if pid == 0 {
        return None;
    }
    // SAFETY: read-only process image query using `PROCESS_QUERY_LIMITED_INFORMATION`;
    // the handle is always closed before returning.
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return None;
        }
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &raw mut len);
        CloseHandle(handle);
        if ok == 0 || len == 0 {
            None
        } else {
            Some(String::from_utf16_lossy(&buf[..len as usize]))
        }
    }
}

fn query_window_class(hwnd: HWND) -> Option<String> {
    if hwnd.is_null() {
        return None;
    }
    let mut buf = [0u16; 128];
    // SAFETY: `buf` is valid for `buf.len()` UTF-16 code units.
    let len = unsafe { GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
    if len <= 0 {
        None
    } else {
        Some(String::from_utf16_lossy(
            &buf[..(len as usize).min(buf.len())],
        ))
    }
}

/// Inspects a live Win32 `HWND` and returns `true` when it belongs to a known external
/// Command Palette / launcher window.
#[must_use]
pub fn is_launcher_hwnd(hwnd: HWND) -> bool {
    if hwnd.is_null() {
        return false;
    }
    // SAFETY: read-only Win32 window queries.
    let pid = unsafe {
        if IsWindowVisible(hwnd) == 0 || IsIconic(hwnd) != 0 {
            return false;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &raw mut pid);
        if pid == 0 || pid == GetCurrentProcessId() {
            return false;
        }
        pid
    };

    let hwnd_key = hwnd as usize;
    if let Some(cached) = LAST_FOREGROUND_PROBE.with(|cell| {
        let (cached_hwnd, cached_pid, cached_result) = cell.get();
        (cached_hwnd == hwnd_key && cached_pid == pid).then_some(cached_result)
    }) {
        return cached;
    }

    let class_name = query_window_class(hwnd);
    let exe_path = query_process_image_path(pid);
    let matched = is_known_launcher_window(exe_path.as_deref(), class_name.as_deref());
    LAST_FOREGROUND_PROBE.with(|cell| cell.set((hwnd_key, pid, matched)));
    matched
}

/// Returns `true` when the current foreground window belongs to a known external Command
/// Palette / launcher application.
#[must_use]
pub fn is_launcher_foreground() -> bool {
    // SAFETY: `GetForegroundWindow` is a side-effect-free read of the foreground HWND.
    let hwnd = unsafe { GetForegroundWindow() };
    is_launcher_hwnd(hwnd)
}

/// Convenience policy check: `true` when compatibility is enabled and a known launcher is foreground.
#[must_use]
pub fn should_yield_to_foreground_launcher() -> bool {
    should_yield_topmost(is_enabled(), is_launcher_foreground())
}

/// Convenience policy check for suppressing hover/edge reveal while a launcher is foreground.
#[must_use]
pub fn should_suppress_foreground_edge_reveal() -> bool {
    should_suppress_edge_reveal(is_enabled(), is_launcher_foreground())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_all_known_launcher_executables_case_insensitively() {
        for exe in [
            "Microsoft.CmdPal.UI.exe",
            "microsoft.cmdpal.ui.exe",
            r"C:\Program Files\PowerToys\WinUI3Apps\PowerToys.PowerLauncher.exe",
            r"C:\Users\alice\AppData\Local\FlowLauncher\app-1.18\Flow.Launcher.exe",
            r"C:\Program Files\Raycast\RAYCAST.EXE",
            r"C:\Program Files\FluentSearch\FluentSearch.exe",
            r"C:\Program Files\Listary\listary.exe",
            r"C:\Users\alice\AppData\Local\Programs\ueli\Ueli.exe",
            r"D:\Tools\Keypirinha\keypirinha.exe",
            r"C:\Users\alice\AppData\Local\Wox\WOX.exe",
            r"C:\Program Files\Everything\Everything.exe",
            "\"C:\\Program Files\\Raycast\\Raycast.exe\"",
            "C:/Program Files/PowerToys/PowerToys.PowerLauncher.exe",
        ] {
            assert!(is_known_launcher_exe(exe), "expected launcher match: {exe}");
        }
    }

    #[test]
    fn rejects_non_launcher_executables() {
        for exe in [
            "",
            "   ",
            "explorer.exe",
            r"C:\Windows\System32\notepad.exe",
            r"C:\Program Files\OpenTaskBar\OpenTaskBar.exe",
            r"C:\Program Files\PowerToys\PowerToys.exe",
            "chrome.exe",
            "Code.exe",
            "WindowsTerminal.exe",
            "RaycastHelper.exe",
        ] {
            assert!(
                !is_known_launcher_exe(exe),
                "unexpected launcher match: {exe}"
            );
        }
    }

    #[test]
    fn matches_launcher_window_classes_without_generic_false_positives() {
        for cls in [
            "Listary_WidgetWin_0",
            "Listary_WidgetWin_2",
            "listary_widgetwin_1",
            "KeypirinhaWindow",
            "EVERYTHING",
            "Everything",
            "HwndWrapper[Flow.Launcher;;abc-123]",
            "HwndWrapper[PowerToys.PowerLauncher;;xyz]",
            "HwndWrapper[FluentSearch;;123]",
            "WinUIDesktopWin32WindowClass_Microsoft.CmdPal",
        ] {
            assert!(is_known_launcher_class(cls), "expected class match: {cls}");
        }

        for cls in [
            "",
            "Chrome_WidgetWin_1",
            "ApplicationFrameWindow",
            "CabinetWClass",
            "Shell_TrayWnd",
            "Progman",
            "HwndWrapper[VisualStudio;;123]",
            "Notepad",
        ] {
            assert!(
                !is_known_launcher_class(cls),
                "unexpected class match: {cls}"
            );
        }
    }

    #[test]
    fn combined_window_matcher_accepts_exe_or_class() {
        assert!(is_known_launcher_window(Some("Raycast.exe"), None));
        assert!(is_known_launcher_window(None, Some("Listary_WidgetWin_2")));
        assert!(is_known_launcher_window(
            Some(r"C:\Windows\System32\unknown.exe"),
            Some("HwndWrapper[Flow.Launcher;;000]")
        ));
        assert!(!is_known_launcher_window(
            Some(r"C:\Windows\explorer.exe"),
            Some("CabinetWClass")
        ));
        assert!(!is_known_launcher_window(None, None));
    }

    #[test]
    fn yielding_and_dismissal_policies_respect_compat_toggle() {
        assert!(should_yield_topmost(true, true));
        assert!(!should_yield_topmost(false, true));
        assert!(!should_yield_topmost(true, false));

        assert!(should_suppress_edge_reveal(true, true));
        assert!(!should_suppress_edge_reveal(false, true));
        assert!(!should_suppress_edge_reveal(true, false));

        assert!(should_dismiss_popups_on_foreground(true, true));
        assert!(!should_dismiss_popups_on_foreground(false, true));
        assert!(!should_dismiss_popups_on_foreground(true, false));
    }
}
