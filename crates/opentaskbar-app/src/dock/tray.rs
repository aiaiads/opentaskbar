//! Native Background Apps (System Tray) enumeration and shared `DockFlyout` integration.
//!
//! Compact icon-bearing rows, scrollable overflow, toggle-close on the tray button,
//! and right-click context menu to Open, Close Window, or End Process.
// Legacy lint debt in this module; new code must satisfy the workspace lints.
#![allow(clippy::ref_as_ptr)]
// Legacy Win32/DirectComposition/GPUI FFI glue; new unsafe blocks must carry SAFETY comments.
#![allow(clippy::borrow_as_ptr, clippy::undocumented_unsafe_blocks)]
// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_untyped)]
// Legacy lint debt in this module; new code must satisfy the workspace lints.
#![allow(clippy::map_unwrap_or)]

use opentaskbar_core::i18n as loc;
use opentaskbar_core::settings::DockSettings;

use std::collections::HashMap;
use std::path::Path;

use opentaskbar_shell::tracker::{self, RunningWindow};
use windows_sys::Win32::Foundation::{CloseHandle, HWND};
use windows_sys::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows_sys::Win32::System::Threading::{
    OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE, QueryFullProcessImageNameW,
    TerminateProcess,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GWL_EXSTYLE, GetWindowLongPtrW, GetWindowThreadProcessId, IsIconic, IsWindowVisible,
    MB_ICONWARNING, MB_OK, MessageBoxW, PostMessageW, SW_RESTORE, SW_SHOW, SetForegroundWindow,
    ShowWindow, WM_CLOSE, WS_EX_TOOLWINDOW,
};

use crate::platform::tray_host::{self, TrayIconInfo};
use crate::platform::{icon_cache, pins};
use crate::ui::flyout::{self, FlyoutAction, FlyoutBlock, FlyoutIcon, FlyoutOptions, FlyoutSpec};
use crate::ui::menu::{self, BorderStyle, MenuEntry, MenuIcon};

/// Remapped ids for the target app's own menu so its command ids (often `1`,
/// `2`, ...) cannot collide with tray row ids or the footer ButtonBar ids.
const NATIVE_MENU_COMMAND_BASE: u32 = 5000;

/// Pure id remapping for the target's native menu. Kept separate from Win32 so
/// the no-collision contract can be unit tested.
fn remap_native_menu_entries(entries: Vec<MenuEntry>) -> (Vec<(u32, u32)>, Vec<MenuEntry>) {
    let mut commands = Vec::new();
    let mut items = Vec::new();
    for (offset, entry) in entries.into_iter().enumerate() {
        let remapped = NATIVE_MENU_COMMAND_BASE + offset as u32;
        match entry {
            MenuEntry::Item {
                id,
                icon,
                label,
                shortcut,
                destructive,
            } => {
                commands.push((remapped, id));
                items.push(MenuEntry::Item {
                    id: remapped,
                    icon,
                    label,
                    shortcut,
                    destructive,
                });
            }
            other => items.push(other),
        }
    }
    (commands, items)
}

#[derive(Clone, Debug)]
pub struct BackgroundApp {
    pub name: String,
    pub exe_path: String,
    /// Actionable top-level window; `0` when the tray owner has no eligible window.
    pub hwnd: usize,
    /// Owning process; `0` when no live process could be matched.
    pub pid: u32,
    /// Canonical registry pin key, when this row came from `NotifyIconSettings`.
    pub key: Option<String>,
}

fn process_image_path(pid: u32) -> Option<String> {
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return None;
        }
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut len);
        CloseHandle(handle);
        (ok != 0 && len > 0).then(|| String::from_utf16_lossy(&buf[..len as usize]))
    }
}

#[link(name = "version")]
unsafe extern "system" {
    fn GetFileVersionInfoSizeW(path: *const u16, handle: *mut u32) -> u32;
    fn GetFileVersionInfoW(
        path: *const u16,
        handle: u32,
        size: u32,
        data: *mut std::ffi::c_void,
    ) -> i32;
    fn VerQueryValueW(
        data: *const std::ffi::c_void,
        key: *const u16,
        value: *mut *mut std::ffi::c_void,
        len: *mut u32,
    ) -> i32;
}

/// Reads the PE `VERSIONINFO` `FileDescription` (then `ProductName`) for an
/// executable, trying its own translation table before the en-US fallbacks.
fn version_name(path: &str) -> Option<String> {
    let path: Vec<u16> = path.encode_utf16().chain(Some(0)).collect();
    // SAFETY: `path` is a NUL-terminated UTF-16 buffer that outlives the call.
    let size = unsafe { GetFileVersionInfoSizeW(path.as_ptr(), std::ptr::null_mut()) };
    if size == 0 {
        return None;
    }
    // `u32` storage keeps the version block 4-byte aligned for `VerQueryValueW`.
    let mut data = vec![0u32; (size as usize).div_ceil(4)];
    // SAFETY: `data` holds at least `size` bytes.
    if unsafe { GetFileVersionInfoW(path.as_ptr(), 0, size, data.as_mut_ptr().cast()) } == 0 {
        return None;
    }
    let query = |key: &str| {
        let key: Vec<u16> = key.encode_utf16().chain(Some(0)).collect();
        let mut value = std::ptr::null_mut();
        let mut len = 0;
        // SAFETY: `data` is a valid version block; the returned pointer points into it.
        let ok =
            unsafe { VerQueryValueW(data.as_ptr().cast(), key.as_ptr(), &mut value, &mut len) };
        (ok != 0 && !value.is_null()).then_some((value.cast::<u16>(), len as usize))
    };
    let mut translations = Vec::new();
    if let Some((ptr, bytes)) = query(r"\VarFileInfo\Translation") {
        // SAFETY: the translation value is `bytes` long and lives inside `data`.
        for pair in unsafe { std::slice::from_raw_parts(ptr, bytes / 2) }
            .as_chunks::<2>()
            .0
        {
            translations.push((pair[0], pair[1]));
        }
    }
    translations.extend([(0x0409, 0x04b0), (0x0409, 0x04e4)]);
    select_version_name(|field| {
        translations.iter().find_map(|(lang, page)| {
            let key = format!(r"\StringFileInfo\{lang:04X}{page:04X}\{field}");
            let (ptr, len) = query(&key)?;
            // SAFETY: string values are `len` UTF-16 units inside `data`.
            let units = unsafe { std::slice::from_raw_parts(ptr, len) };
            let name = String::from_utf16_lossy(units)
                .trim_end_matches('\0')
                .trim()
                .to_owned();
            (!name.is_empty()).then_some(name)
        })
    })
}

/// `FileDescription` wins over `ProductName`; blank values are skipped.
fn select_version_name(mut lookup: impl FnMut(&str) -> Option<String>) -> Option<String> {
    ["FileDescription", "ProductName"]
        .into_iter()
        .find_map(|key| lookup(key).filter(|s| !s.trim().is_empty()))
}

/// Friendly app name for tray rows and pinned tray icons: the executable's PE
/// `FileDescription` / `ProductName`, cached per path, falling back to the
/// capitalized file stem.
pub(super) fn friendly_name(exe_path: &str) -> String {
    use std::sync::{Mutex, OnceLock, PoisonError};
    static NAMES: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();
    let names = NAMES.get_or_init(Default::default);
    let key = exe_path.to_lowercase();
    if let Some(name) = names
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&key)
    {
        return name.clone();
    }
    // Resolve outside the lock: version-info reads touch the disk.
    let name = version_name(exe_path).unwrap_or_else(|| stem_name(exe_path));
    names
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(key, name.clone());
    name
}

fn stem_name(exe_path: &str) -> String {
    let fallback = loc::t("TrayAppNameFallback");
    let stem = Path::new(exe_path)
        .file_stem()
        .and_then(|s| s.to_str())
        .map(str::to_owned)
        .unwrap_or_else(|| fallback.clone());
    let mut chars = stem.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => fallback,
    }
}

/// True for tool/helper windows and cloaked (hidden virtual-desktop) windows.
/// These are *never* background app rows: they are the invisible helper HWNDs
/// that the old enumeration mistook for tray icons.
fn is_utility_window(hwnd: HWND) -> bool {
    unsafe {
        if IsWindowVisible(hwnd) == 0 {
            return true;
        }
        let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as usize;
        if style & (WS_EX_TOOLWINDOW as usize) != 0 {
            return true;
        }
        let mut cloaked = 0u32;
        let hr = DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED as u32,
            (&mut cloaked as *mut u32).cast(),
            size_of::<u32>() as u32,
        );
        hr != 0 || cloaked != 0
    }
}

fn exe_lower(path: &str) -> String {
    path.trim().to_lowercase()
}

fn file_lower(path: &str) -> String {
    Path::new(path)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default()
        .to_lowercase()
}

/// Pure merge of the registry tray-icon snapshot with live top-level windows.
///
/// The registry is the primary source: icons are listed even when their process
/// has no eligible window (so they remain pinnable). Live windows only supply a
/// valid `hwnd`/`pid` for Open / Close actions; a visible window no longer
/// suppresses the icon. Window-derived rows are a fallback for the rare
/// registry-unavailable case, and skip known helper executables.
pub(crate) fn merge_background_apps(
    registry: Vec<TrayIconInfo>,
    windows: Vec<RunningWindow>,
) -> Vec<BackgroundApp> {
    let mut by_path: HashMap<String, &RunningWindow> = HashMap::new();
    let mut by_file: HashMap<String, &RunningWindow> = HashMap::new();
    for win in &windows {
        let path = win.exe_path.trim();
        if path.is_empty() || tray_host::is_helper_executable(path) {
            continue;
        }
        by_path.entry(exe_lower(path)).or_insert(win);
        by_file.entry(file_lower(path)).or_insert(win);
    }

    let mut apps = Vec::new();
    let mut seen: HashMap<String, usize> = HashMap::new();
    for icon in registry {
        let path = icon.executable_path.trim();
        if path.is_empty() {
            continue;
        }
        let lower = exe_lower(path);
        let win = by_path
            .get(&lower)
            .or_else(|| by_file.get(&file_lower(path)))
            .copied();
        let row = BackgroundApp {
            name: if icon.name.trim().is_empty() {
                friendly_name(path)
            } else {
                icon.name
            },
            exe_path: path.to_owned(),
            hwnd: win.map_or(0, |win| win.hwnd),
            pid: win.map_or(0, |win| win.pid),
            key: Some(icon.key),
        };
        seen.insert(lower.clone(), apps.len());
        apps.push(row);
    }

    if apps.is_empty() {
        // Registry snapshot unavailable/blocked: derive from real (already
        // utility/cloak filtered) application windows only.
        for win in windows {
            let path = win.exe_path.trim();
            if path.is_empty() || tray_host::is_helper_executable(path) {
                continue;
            }
            let lower = exe_lower(path);
            if seen.contains_key(&lower) {
                continue;
            }
            seen.insert(lower, apps.len());
            apps.push(BackgroundApp {
                name: if win.title.trim().is_empty() {
                    friendly_name(path)
                } else {
                    win.title.clone()
                },
                exe_path: path.to_owned(),
                hwnd: win.hwnd,
                pid: win.pid,
                key: None,
            });
        }
    }
    apps.sort_by_key(|app| app.name.to_lowercase());
    apps
}

/// Enumerates background apps from the real `NotifyIconSettings` snapshot,
/// merged with running windows for actionable handles/process ids.
pub fn enumerate_background_apps() -> Vec<BackgroundApp> {
    let windows: Vec<RunningWindow> = tracker::enumerate_windows()
        .into_iter()
        .filter(|win| !is_utility_window(win.hwnd as HWND))
        .collect();
    merge_background_apps(tray_host::enumerate_tray_icons(), windows)
}

fn activate_or_relaunch(app: &BackgroundApp) {
    let same_process =
        process_image_path(app.pid).is_some_and(|path| path.eq_ignore_ascii_case(&app.exe_path));
    let mut identity_window = None;
    if same_process {
        if let Some(window) = tracker::find_app_window(app.pid) {
            let hwnd = window as HWND;
            identity_window = Some(window);
            // SAFETY: The window was selected from the application's current top-level windows.
            let brought = unsafe {
                let show = if IsIconic(hwnd) != 0 {
                    SW_RESTORE
                } else {
                    SW_SHOW
                };
                ShowWindow(hwnd, show);
                SetForegroundWindow(hwnd) != 0 && IsWindowVisible(hwnd) != 0 && IsIconic(hwnd) == 0
            };
            if brought {
                return;
            }
        } else {
            let mut owner_pid = 0;
            // SAFETY: Windows validates the stored handle before returning its owning process.
            unsafe { GetWindowThreadProcessId(app.hwnd as HWND, &mut owner_pid) };
            if owner_pid == app.pid {
                identity_window = Some(app.hwnd);
            }
        }
    }
    pins::launch_app(app.exe_path.clone(), identity_window, false);
}

pub(super) fn open_pinned_app(owner_hwnd: usize, pin_key: &str) {
    let path = tray_host::resolve_pin_path(pin_key).unwrap_or_else(|| pin_key.trim().to_owned());
    if path.is_empty() {
        show_action_error(owner_hwnd, &loc::t("ErrorOpenBackgroundApp"));
        return;
    }
    if let Some(window) = tracker::enumerate_windows()
        .into_iter()
        .find(|window| window.exe_path.eq_ignore_ascii_case(&path))
    {
        activate_or_relaunch(&BackgroundApp {
            name: window.title,
            exe_path: window.exe_path,
            hwnd: window.hwnd,
            pid: window.pid,
            key: None,
        });
    } else if let Some(app) = enumerate_background_apps()
        .into_iter()
        .find(|app| tray_host::pin_key_matches_path(pin_key, &app.exe_path))
    {
        activate_or_relaunch(&app);
    } else {
        // Also covers AppsFolder / packaged targets, which are not files.
        pins::launch_app(path, None, false);
    }
}

/// Middle-click on a pinned tray icon closes that app (`PinnedTrayStrip` orientation/middle click).
pub(super) fn close_pinned_app(owner_hwnd: usize, pin_key: &str) {
    let path = tray_host::resolve_pin_path(pin_key).unwrap_or_else(|| pin_key.trim().to_owned());
    if let Some(app) = enumerate_background_apps()
        .into_iter()
        .find(|app| tray_host::pin_key_matches_path(pin_key, &app.exe_path))
    {
        close_background_app(owner_hwnd, &app);
    } else if let Some(window) = tracker::enumerate_windows()
        .into_iter()
        .find(|window| window.exe_path.eq_ignore_ascii_case(&path))
    {
        tracker::close_window(window.hwnd);
    }
}

pub(super) fn show_pinned_app_menu(
    owner_hwnd: usize,
    is_dark: bool,
    settings: &DockSettings,
    pin_key: &str,
    anchor: Option<menu::MenuAnchor>,
) -> bool {
    let path = tray_host::resolve_pin_path(pin_key).unwrap_or_else(|| pin_key.trim().to_owned());
    let entries = vec![
        MenuEntry::item(
            1,
            MenuIcon::Play,
            format!("{} · {}", loc::t("Open"), friendly_name(&path)),
        ),
        MenuEntry::item(2, MenuIcon::Pin, loc::t("UnpinTrayIcon")),
    ];
    // The pinned icon lives on the dock pill: anchor the menu to the visible
    // pill so it opens beside the dock instead of at the raw cursor position.
    match menu::show_popup_menu_with_anchor(
        owner_hwnd,
        is_dark,
        &entries,
        BorderStyle::from_menu_settings(is_dark, settings),
        anchor,
    ) {
        Some(1) => open_pinned_app(owner_hwnd, &path),
        Some(2) => return true,
        _ => {}
    }
    false
}

fn close_background_app(owner_hwnd: usize, app: &BackgroundApp) {
    if app.hwnd == 0 || app.pid == 0 {
        show_action_error(owner_hwnd, &loc::t("ErrorAppGracefulClose"));
        return;
    }
    let hwnd = app.hwnd as HWND;
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    let same_process = pid == app.pid
        && process_image_path(pid).is_some_and(|path| path.eq_ignore_ascii_case(&app.exe_path));
    if !same_process || unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) } == 0 {
        show_action_error(owner_hwnd, &loc::t("ErrorAppGracefulClose"));
    }
}

pub(super) fn show_action_error(owner_hwnd: usize, message: &str) {
    let message: Vec<u16> = message.encode_utf16().chain(Some(0)).collect();
    let title: Vec<u16> = "OpenTaskbar".encode_utf16().chain(Some(0)).collect();
    unsafe {
        MessageBoxW(
            owner_hwnd as HWND,
            message.as_ptr(),
            title.as_ptr(),
            MB_OK | MB_ICONWARNING,
        )
    };
}

fn terminate_pid(pid: u32, expected_exe: &str) {
    if pid == 0
        || pid == std::process::id()
        || process_image_path(pid).is_none_or(|path| !path.eq_ignore_ascii_case(expected_exe))
    {
        return;
    }
    unsafe {
        let handle = OpenProcess(PROCESS_TERMINATE, 0, pid);
        if !handle.is_null() {
            let _ = TerminateProcess(handle, 1);
            CloseHandle(handle);
        }
    }
}

/// Opens our shared `DockFlyout` for Background Apps with icons, scroll overflow, and right-click menu.
pub(super) fn open_background_apps_flyout(
    owner_hwnd: usize,
    is_dark: bool,
    settings: &DockSettings,
    anchor_center_x_px: i32,
    anchor_bottom_y_px: i32,
    edge: flyout::FlyoutEdge,
    pinned_paths: &[String],
) -> Option<(String, bool)> {
    let apps = enumerate_background_apps();
    // (displayed launch path, live app data, registry key) — pinned rows that
    // are not in the registry snapshot are kept with their original pin key so
    // unpinning still works after canonicalization.
    let mut rows: Vec<(String, Option<BackgroundApp>, Option<String>)> = apps
        .iter()
        .map(|app| (app.exe_path.clone(), Some(app.clone()), app.key.clone()))
        .collect();
    for pin in pinned_paths {
        let already_listed = rows.iter().any(|(path, _, key)| {
            tray_host::pin_key_matches_path(pin, path)
                || key
                    .as_deref()
                    .is_some_and(|key| tray_host::pin_keys_equal(pin, key))
        });
        if !already_listed && !pin.trim().is_empty() {
            let path = tray_host::resolve_pin_path(pin).unwrap_or_else(|| pin.trim().to_owned());
            rows.push((path, None, Some(pin.clone())));
        }
    }
    let pinned_spec_for = |index: usize, path: &str| -> Option<&str> {
        let key = rows.get(index).and_then(|(_, _, key)| key.as_deref());
        pinned_paths
            .iter()
            .find(|pin| {
                tray_host::pin_key_matches_path(pin, path)
                    || key.is_some_and(|key| tray_host::pin_keys_equal(pin, key))
            })
            .map(String::as_str)
    };
    let paths: Vec<String> = rows.iter().map(|(path, _, _)| path.clone()).collect();
    let icon_map: HashMap<String, FlyoutIcon> = icon_cache::resolve_batch_raw(&paths)
        .into_iter()
        .filter_map(|(path, raw)| {
            raw.map(|r| {
                (
                    path,
                    FlyoutIcon {
                        width: r.width,
                        height: r.height,
                        bgra: r.pixels.to_vec(),
                    },
                )
            })
        })
        .collect();

    let mut blocks = Vec::new();
    if rows.is_empty() {
        blocks.push(FlyoutBlock::Note(loc::t("TrayEmpty")));
    } else {
        for (i, (path, app, _)) in rows.iter().enumerate() {
            let id = 100 + i as u32 * 3;
            let has_process = app
                .as_ref()
                .is_some_and(|app| app.pid != 0 && app.hwnd != 0);
            blocks.push(FlyoutBlock::AppRow {
                id,
                title: app
                    .as_ref()
                    .map_or_else(|| friendly_name(path), |app| app.name.clone()),
                icon: icon_map.get(path).cloned(),
                pin_id: id + 1,
                pinned: pinned_spec_for(i, path).is_some(),
                close_id: has_process.then_some(id + 2),
            });
        }
    }
    // WS-C's `WindowsTray` is the canonical key; older catalogs still ship the
    // `TraySettings` translation, so keep it as a fallback until WS-F lands the
    // new key in all 14 locales (same pattern as `page_count_text`).
    let tray_settings_label = {
        let label = loc::t("WindowsTray");
        if label == "WindowsTray" {
            loc::t("TraySettings")
        } else {
            label
        }
    };
    blocks.push(FlyoutBlock::Separator);
    blocks.push(FlyoutBlock::ButtonBar(vec![
        (1, loc::t("TaskManager"), false),
        (2, tray_settings_label, false),
    ]));

    let apps_word = loc::t("LauncherApps").to_lowercase();
    let subtitle = if apps.len() == 1 {
        let label = loc::t("TrayAppsRunningOne");
        if label == "TrayAppsRunningOne" {
            format!("1 {apps_word}")
        } else {
            label
        }
    } else {
        const KEY: &str = "TrayAppsRunningMany";
        let template = loc::t(KEY);
        if template == KEY {
            format!("{} {apps_word}", apps.len())
        } else {
            loc::t_fmt(KEY, &[&apps.len().to_string()])
        }
    };
    let spec = FlyoutSpec {
        title: loc::t("TrayApps"),
        subtitle: Some(subtitle),
        width_dips: 336.0,
        blocks,
    };

    let mut open_from_menu: Option<BackgroundApp> = None;
    let mut handle_right_click = |id: u32| -> bool {
        if id < 100 {
            return false;
        }
        let Some((_, Some(app), _)) = rows.get(((id - 100) / 3) as usize) else {
            return false;
        };
        let mut entries = vec![
            MenuEntry::item(
                1,
                MenuIcon::Play,
                format!("{} · {}", loc::t("Open"), app.name),
            ),
            MenuEntry::item(2, MenuIcon::Close, loc::t("CloseWindow")),
            MenuEntry::Separator,
            MenuEntry::destructive(3, MenuIcon::Power, loc::t("Terminate")),
        ];
        // Expose the target's own `GetMenu` / `GetSystemMenu` commands (reference
        // `ApplicationWindowMenu`) as a submenu of this row's context menu.
        let (native_commands, native_items) =
            remap_native_menu_entries(menu::native_app_menu_entries(app.hwnd));
        if !native_items.is_empty() {
            entries.push(MenuEntry::Separator);
            entries.push(MenuEntry::submenu(
                MenuIcon::Terminal,
                loc::t("SystemMenu"),
                native_items,
            ));
        }
        // A row inside the flyout is not on the dock pill: `None` keeps this
        // menu cursor-anchored next to the row that was right-clicked.
        match menu::show_popup_menu_with_anchor(
            owner_hwnd,
            is_dark,
            &entries,
            BorderStyle::from_menu_settings(is_dark, settings),
            None,
        )
        .unwrap_or(0)
        {
            1 => {
                open_from_menu = Some(app.clone());
                true
            }
            2 => {
                close_background_app(owner_hwnd, app);
                true
            }
            3 => {
                terminate_pid(app.pid, &app.exe_path);
                false
            }
            id => {
                // Native commands must be sent to the *target* window, not to
                // our popup, and never keep a stale menu id after the click.
                if let Some((_, command)) = native_commands.iter().find(|(item, _)| *item == id) {
                    menu::invoke_native_app_command(app.hwnd, *command);
                }
                false
            }
        }
    };

    // `FlyoutOptions::tray()` arms the #32768 retention hook so the target
    // application's native context menu can stay open over this flyout.
    let action = flyout::show_flyout_interactive_with_options(
        "tray",
        owner_hwnd,
        is_dark,
        anchor_center_x_px,
        anchor_bottom_y_px,
        spec,
        Some(&mut handle_right_click),
        BorderStyle::from_menu_settings(is_dark, settings),
        FlyoutOptions::tray().with_edge(edge),
    );
    if let Some(app) = open_from_menu {
        activate_or_relaunch(&app);
        return None;
    }
    match action {
        Some(FlyoutAction::Primary(1)) => pins::launch("taskmgr.exe".to_owned()),
        Some(FlyoutAction::Primary(2)) => opentaskbar_shell::taskbar::open_tray_overflow(),
        Some(FlyoutAction::Primary(id)) if id >= 100 => {
            let offset = id - 100;
            let index = (offset / 3) as usize;
            if let Some((path, app, _)) = rows.get(index) {
                match offset % 3 {
                    0 => {
                        if let Some(app) = app {
                            activate_or_relaunch(app);
                        } else {
                            open_pinned_app(owner_hwnd, path);
                        }
                    }
                    1 => {
                        let existing = pinned_spec_for(index, path);
                        let pin_spec = existing.map_or_else(|| path.clone(), str::to_owned);
                        return Some((pin_spec, existing.is_none()));
                    }
                    _ => {
                        if let Some(app) = app {
                            close_background_app(owner_hwnd, app);
                        }
                    }
                }
            }
        }
        _ => {}
    }
    None
}

#[cfg(test)]
#[path = "../../tests/unit/dock/tray_tests.rs"]
mod tests;
