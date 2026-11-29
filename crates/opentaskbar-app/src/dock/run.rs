// Legacy Win32/DirectComposition/GPUI FFI glue; new unsafe blocks must carry SAFETY comments.
#![allow(clippy::borrow_as_ptr, clippy::undocumented_unsafe_blocks)]
// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
// Legacy lint debt in this module; new code must satisfy the workspace lints.
#![allow(clippy::cast_lossless)]
use crate::dock::*;

/// Releases every global hotkey id this process may have registered on `hwnd`.
pub fn unregister_global_hotkeys(hwnd: HWND) {
    for id in ALL_HOTKEY_IDS {
        // SAFETY: unregistering an id that is not registered is a harmless no-op.
        unsafe {
            UnregisterHotKey(hwnd, id);
        }
    }
}

/// Re-registers the launcher/dock hotkeys plus the optional island toggle, Smart OCR,
/// quick screenshot and clipboard hotkeys for the primary dock window. Bindings that
/// fail (another app owns the combination) stay pending and retry on the next reload.
pub fn register_global_hotkeys(hwnd: HWND, settings: &DockSettings) {
    let previous = HOTKEY_OWNER.replace(hwnd as usize);
    if previous != 0 && previous != hwnd as usize {
        unregister_global_hotkeys(previous as HWND);
    }
    unregister_global_hotkeys(hwnd);
    if HOTKEYS_SUSPENDED.get() {
        return;
    }
    unsafe {
        let launcher = settings.launcher_binding();
        let dock = settings.dock_binding();
        let no_repeat = opentaskbar_core::hotkey::MOD_NOREPEAT;
        if let Some(binding) = &launcher
            && RegisterHotKey(
                hwnd,
                HOTKEY_LAUNCHER_ID,
                binding.modifiers | no_repeat,
                binding.virtual_key,
            ) == 0
        {
            opentaskbar_core::log::warn(format!(
                "RegisterHotKey launcher ({}) failed: {}",
                binding.display,
                windows_sys::Win32::Foundation::GetLastError()
            ));
        }
        if let Some(binding) = &dock
            && launcher.as_ref() != Some(binding)
            && RegisterHotKey(
                hwnd,
                HOTKEY_DOCK_ID,
                binding.modifiers | no_repeat,
                binding.virtual_key,
            ) == 0
        {
            opentaskbar_core::log::warn(format!(
                "RegisterHotKey dock ({}) failed: {}",
                binding.display,
                windows_sys::Win32::Foundation::GetLastError()
            ));
        }

        let mut taken: Vec<opentaskbar_core::hotkey::HotkeyBinding> =
            launcher.into_iter().chain(dock).collect();
        for (id, key) in EXTRA_HOTKEYS {
            let Some(binding) = settings.extra_hotkey_binding(key) else {
                continue;
            };
            if taken.contains(&binding) {
                opentaskbar_core::log::warn(format!(
                    "Hotkey {key} ({}) conflicts with another OpenTaskbar hotkey; skipped",
                    binding.display
                ));
                continue;
            }
            if RegisterHotKey(hwnd, id, binding.modifiers | no_repeat, binding.virtual_key) == 0 {
                opentaskbar_core::log::warn(format!(
                    "RegisterHotKey {key} ({}) failed: {}",
                    binding.display,
                    windows_sys::Win32::Foundation::GetLastError()
                ));
            } else {
                taken.push(binding);
            }
        }
    }
}

/// Localized string with an English fallback while a catalog lacks the key.
pub fn localized_or(key: &str, fallback: &str) -> String {
    let text = loc::t(key);
    if text == key || text.trim().is_empty() {
        fallback.to_owned()
    } else {
        text
    }
}

/// Caption of an alerting window (bounded; empty when it has none).
pub fn window_title_text(hwnd: isize) -> String {
    let mut buffer = [0u16; 256];
    // SAFETY: `buffer` is valid for `buffer.len()` UTF-16 units.
    let len = unsafe { GetWindowTextW(hwnd as HWND, buffer.as_mut_ptr(), buffer.len() as i32) };
    if len <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buffer[..(len as usize).min(buffer.len())])
}

/// Reconciles the background WinRT radio state monitor with the Quick Settings widget:
/// starts it only when `quicksettings` is enabled and stops it immediately otherwise.
pub fn sync_radio_state_monitor(settings: &DockSettings) {
    if settings.is_widget_enabled("quicksettings") {
        crate::platform::radio::install_state_monitor();
    } else {
        crate::platform::radio::stop_state_monitor();
    }
}

/// Enables the EVENT_SYSTEM_ALERT -> island forwarding queue only while island
/// notifications can show (the hook itself is shared with the dock badges).
pub fn sync_island_alert_forwarding(settings: &DockSettings) {
    let enabled = settings.dynamic_island_enable && settings.island_notifications_enabled();
    ISLAND_ALERTS_ENABLED.store(enabled, Ordering::Relaxed);
    if !enabled && let Ok(mut queue) = ISLAND_ALERTS.lock() {
        queue.clear();
    }
}

/// Installs or removes the global `WH_KEYBOARD_LL` hook on the dock UI thread so
/// Windows only routes system-wide keystrokes through `OpenTaskBar.exe` when
/// Win-key dock reveal is actually enabled (`reveal_dock_on_win_key && auto_hide != Disabled`).
pub fn sync_keyboard_hook(enabled: bool) {
    KEYBOARD_HOOK.with(|slot| {
        let current = slot.get();
        if enabled {
            if current.is_null() {
                WIN_KEY_ALONE.with(|flag| flag.set(false));
                let hinstance = unsafe { GetModuleHandleW(std::ptr::null()) };
                let hook =
                    unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(win_key_hook), hinstance, 0) };
                slot.set(hook);
            }
        } else {
            WIN_KEY_ALONE.with(|flag| flag.set(false));
            if !current.is_null() {
                unsafe {
                    let _ = UnhookWindowsHookEx(current);
                }
                slot.set(std::ptr::null_mut());
            }
        }
    });
}

#[repr(C)]
pub struct KbdLlHookStruct {
    pub(crate) vk_code: u32,
    pub(crate) scan_code: u32,
    pub(crate) flags: u32,
    pub(crate) time: u32,
    pub(crate) extra_info: usize,
}

/// Detects a standalone Windows-key tap (Win up with no intervening key) and asks
/// every dock window to reveal itself. Mirrors `WinKeyRevealMonitor` (#164).
pub unsafe extern "system" fn win_key_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let msg = wparam as u32;
    if code >= 0
        && lparam != 0
        && matches!(msg, WM_KEYDOWN | WM_KEYUP | WM_SYSKEYDOWN | WM_SYSKEYUP)
    {
        let info = unsafe { &*(lparam as *const KbdLlHookStruct) };
        // Read the previous tap state, then clear it unconditionally BEFORE the
        // injected/modifier/gate checks: a rejected key must never leave a
        // stale "Win alone" flag behind (including while the gate is off).
        let was_alone = WIN_KEY_ALONE.with(std::cell::Cell::get);
        WIN_KEY_ALONE.with(|flag| flag.set(false));
        // SAFETY: GetAsyncKeyState takes a virtual-key code and is safe to call
        // from a low-level hook; the high bit marks a held modifier.
        let ctrl_down = unsafe { GetAsyncKeyState(VK_CONTROL as i32) };
        let shift_down = unsafe { GetAsyncKeyState(VK_SHIFT as i32) };
        let modifier = win_key_modifier_pressed(info.flags, ctrl_down, shift_down);
        let injected = is_injected_key_event(info.flags);
        let gate = WIN_KEY_REVEAL_GATE.load(Ordering::Relaxed);
        if !win_key_reveal_allowed(gate, injected, modifier) {
            return unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) };
        }
        // Alt is covered by LLKHF_ALTDOWN in `info.flags`.
        let is_win = info.vk_code == VK_LWIN as u32 || info.vk_code == VK_RWIN as u32;
        match msg {
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                WIN_KEY_ALONE.with(|flag| flag.set(is_win));
            }
            _ => {
                if is_win && was_alone {
                    DOCK_HWNDS.with(|list| {
                        for hwnd in list.borrow().iter() {
                            unsafe {
                                let _ = PostMessageW(*hwnd as HWND, WM_APP_WINKEY_REVEAL, 0, 0);
                            }
                        }
                    });
                }
            }
        }
    }
    unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) }
}

pub type WinEventProc = unsafe extern "system" fn(HANDLE, u32, HWND, i32, i32, u32, u32);

pub static NOTIFICATION_ALERTS: Mutex<Vec<(String, usize)>> = Mutex::new(Vec::new());
pub static NOTIFICATION_COUNTS: Mutex<Vec<(String, u32)>> = Mutex::new(Vec::new());
/// `(executable path, alerting window)` for the Dynamic Island notification pills; filled
/// only while `ISLAND_ALERTS_ENABLED` and bounded by `MAX_ISLAND_ALERTS`.
pub static ISLAND_ALERTS: Mutex<Vec<(String, isize)>> = Mutex::new(Vec::new());
pub static ISLAND_ALERTS_ENABLED: AtomicBool = AtomicBool::new(false);
pub const MAX_ISLAND_ALERTS: usize = 16;

/// Resolves the executable behind an alert window once, on the hook thread.
pub fn exe_path_from_hwnd(hwnd: HWND) -> String {
    let mut pid = 0u32;
    unsafe {
        if hwnd.is_null() || GetWindowThreadProcessId(hwnd, &mut pid) == 0 || pid == 0 {
            return String::new();
        }
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return String::new();
        }
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut len);
        CloseHandle(handle);
        if ok == 0 || len == 0 {
            String::new()
        } else {
            String::from_utf16_lossy(&buf[..len as usize])
        }
    }
}

pub unsafe extern "system" fn notification_alert_hook(
    _hook: HANDLE,
    _event: u32,
    hwnd: HWND,
    id_object: i32,
    _id_child: i32,
    _id_event_thread: u32,
    _time_ms: u32,
) {
    if id_object != OBJID_WINDOW || hwnd.is_null() {
        return;
    }
    if unsafe { GetForegroundWindow() } == hwnd {
        return;
    }
    let path = exe_path_from_hwnd(hwnd);
    if path.is_empty() {
        return;
    }
    if let Ok(mut counts) = NOTIFICATION_COUNTS.lock() {
        if let Some(entry) = counts
            .iter_mut()
            .find(|(exe, _)| exe.eq_ignore_ascii_case(&path))
        {
            entry.1 = layout::notification_badge_count(entry.1, 1);
        } else {
            counts.push((path.clone(), 1));
        }
    }
    if ISLAND_ALERTS_ENABLED.load(Ordering::Relaxed)
        && let Ok(mut queue) = ISLAND_ALERTS.lock()
    {
        if queue.len() >= MAX_ISLAND_ALERTS {
            queue.remove(0);
        }
        queue.push((path.clone(), hwnd as isize));
    }
    if let Ok(mut queue) = NOTIFICATION_ALERTS.lock() {
        queue.push((path, hwnd as usize));
    }
    DOCK_HWNDS.with(|list| {
        for dock in list.borrow().iter() {
            unsafe {
                let _ = PostMessageW(*dock as HWND, WM_APP_NOTIFICATION_BADGE, 0, 0);
            }
        }
    });
}

pub fn install_notification_alert_hook() -> HANDLE {
    unsafe {
        SetWinEventHook(
            EVENT_SYSTEM_ALERT,
            EVENT_SYSTEM_ALERT,
            std::ptr::null_mut(),
            Some(notification_alert_hook),
            0,
            0,
            WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
        )
    }
}

/// Routes `WM_MOUSEWHEEL` / `WM_MOUSEHWHEEL` to unfocused `WS_EX_NOACTIVATE` dock windows
/// when the pointer is directly over a dock pill, preventing wheel events from leaking to
/// background windows behind the dock.
pub unsafe extern "system" fn mouse_wheel_hook(
    code: i32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let msg = wparam as u32;
    if code >= 0 && (msg == WM_MOUSEWHEEL || msg == WM_MOUSEHWHEEL) && lparam != 0 {
        // Low-level hooks must not call WindowFromPoint (cross-thread / DPI
        // ambiguity). Post the raw coordinates + delta and let the UI thread
        // hit-test its own dock rects in the normal message pump.
        let info = unsafe { &*(lparam as *const MSLLHOOKSTRUCT) };
        let delta = ((info.mouseData >> 16) & 0xffff) as u16;
        let payload = ((delta as usize) << 1) | usize::from(msg == WM_MOUSEHWHEEL);
        let point = layout::pack_cursor_point(info.pt.x, info.pt.y);
        DOCK_HWNDS.with(|list| {
            for hwnd in list.borrow().iter() {
                unsafe {
                    let _ =
                        PostMessageW(*hwnd as HWND, WM_APP_WHEEL_ROUTE, payload, point as LPARAM);
                }
            }
        });
        ISLAND_WHEEL_HWNDS.with(|list| {
            for hwnd in list.borrow().iter() {
                unsafe {
                    let _ = PostMessageW(
                        *hwnd as HWND,
                        dynamic_island::WM_APP_ISLAND_WHEEL_ROUTE,
                        payload,
                        point as LPARAM,
                    );
                }
            }
        });
    }
    unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) }
}

/// Private UI-thread reveal message posted by [`edge_reveal_hook`]. `WM_APP + 9`
/// is the window-picker's close message and `0x20/0x22` are taken by the island
/// and folder snapshots, so this uses the next free slot.
pub(crate) const WM_APP_EDGE_REVEAL: u32 = WM_APP + 0x21;

/// A hidden dock is `HTTRANSPARENT` (including the bottom edge strip), so it
/// never receives `WM_MOUSEMOVE` to reveal itself. This low-level hook watches
/// pointer motion, packs the screen point and posts it to every dock window;
/// the UI thread hit-tests the point against its own monitor/edge and reveals
/// only when the pointer is inside the trigger band. No cross-thread window
/// queries are made from the hook.
pub unsafe extern "system" fn edge_reveal_hook(
    code: i32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let msg = wparam as u32;
    // No hidden dock => no reveal work, and a 1000 Hz mouse must not flood the UI
    // thread with messages while a hidden dock is waiting at the screen edge.
    if code >= 0 && msg == WM_MOUSEMOVE && lparam != 0 && super::autohide::hidden_dock_count() > 0 {
        thread_local! {
            static LAST_REVEAL_POST: std::cell::Cell<Option<Instant>> =
                const { std::cell::Cell::new(None) };
        }
        let now = Instant::now();
        let due = LAST_REVEAL_POST.with(|last| {
            let due = last.get().is_none_or(|previous| {
                now.duration_since(previous) >= std::time::Duration::from_millis(16)
            });
            if due {
                last.set(Some(now));
            }
            due
        });
        if due {
            let info = unsafe { &*(lparam as *const MSLLHOOKSTRUCT) };
            let point = layout::pack_cursor_point(info.pt.x, info.pt.y);
            DOCK_HWNDS.with(|list| {
                for hwnd in list.borrow().iter() {
                    unsafe {
                        let _ = PostMessageW(*hwnd as HWND, WM_APP_EDGE_REVEAL, 0, point as LPARAM);
                    }
                }
            });
        }
    }
    unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) }
}

pub fn external_file_drag_active() -> bool {
    unsafe { IsClipboardFormatAvailable(CF_HDROP) != 0 }
}

pub const FO_DELETE: u32 = 3;
pub const FOF_SILENT: u16 = 0x0004;
pub const FOF_NOCONFIRMATION: u16 = 0x0010;
pub const FOF_ALLOWUNDO: u16 = 0x0040;
pub const FOF_NOERRORUI: u16 = 0x0400;

#[repr(C)]
pub struct ShFileOpStructW {
    pub(crate) hwnd: HWND,
    pub(crate) w_func: u32,
    pub(crate) p_from: *const u16,
    pub(crate) p_to: *const u16,
    pub(crate) f_flags: u16,
    pub(crate) f_any_operations_aborted: i32,
    pub(crate) h_name_mappings: *mut std::ffi::c_void,
    pub(crate) lpsz_progress_title: *const u16,
}

pub fn delete_files_to_recycle_bin(owner_hwnd: usize, paths: &[String]) -> bool {
    let mut from: Vec<u16> = Vec::new();
    for path in paths {
        from.extend(path.encode_utf16());
        from.push(0);
    }
    from.push(0); // SHFileOperationW requires a second NUL terminator.
    let mut op = ShFileOpStructW {
        hwnd: owner_hwnd as HWND,
        w_func: FO_DELETE,
        p_from: from.as_ptr(),
        p_to: std::ptr::null(),
        f_flags: FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI,
        f_any_operations_aborted: 0,
        h_name_mappings: std::ptr::null_mut(),
        lpsz_progress_title: std::ptr::null(),
    };
    unsafe { SHFileOperationW(&mut op) == 0 && op.f_any_operations_aborted == 0 }
}

/// RAII guard for the dock UI thread's COM STA apartment and thread-local
/// COM/WinRT/D2D/WARP caches.
///
/// Releasing these caches *before* `CoUninitialize()` and *before* `main()` calls
/// `std::process::exit()` guarantees no `ID2D1DCRenderTarget` (WARP/D3D11),
/// `DispatcherQueueController`, `IVirtualDesktopManager`, or `IAudioMeterInformation`
/// is dropped inside `LdrShutdownProcess`'s TLS teardown (where `d3d10warp.dll`
/// faults in `ntdll!TpReleaseTimer` with `0xC000000D` / `STATUS_INVALID_PARAMETER`).
struct DockUiComGuard {
    com_initialized: bool,
}

impl DockUiComGuard {
    fn init() -> Self {
        // SAFETY: initializes COM STA on the dock UI thread; `Drop` balances
        // `CoUninitialize` only when this call succeeded (not `RPC_E_CHANGED_MODE`).
        let com_initialized = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
        Self { com_initialized }
    }
}

impl Drop for DockUiComGuard {
    fn drop(&mut self) {
        crate::design::d2d::release_thread_resources();
        crate::widgets::media_ext::release_audio_meter_cache();
        opentaskbar_shell::tracker::release_thread_resources();
        crate::design::spatial_glass::release_thread_resources();
        crate::design::spatial_glass::release_shared_resources();
        if self.com_initialized {
            // SAFETY: balances the successful `CoInitializeEx` in `init`, after
            // all UI-thread COM/WinRT/D2D objects have been released.
            unsafe {
                CoUninitialize();
            }
        }
    }
}

pub fn run(mut settings: DockSettings) {
    let _com_guard = DockUiComGuard::init();

    let class_name = wide("OpenTaskBarDock");
    let hinstance = unsafe { GetModuleHandleW(std::ptr::null()) };
    let wc = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        style: CS_DBLCLKS,
        lpfnWndProc: Some(wnd_proc),
        hInstance: hinstance,
        hCursor: unsafe { LoadCursorW(std::ptr::null_mut(), IDC_ARROW) },
        lpszClassName: class_name.as_ptr(),
        ..unsafe { std::mem::zeroed() }
    };
    unsafe {
        RegisterClassExW(&wc);
    }

    let reload_msg = unsafe { RegisterWindowMessageW(wide(settings_ui::RELOAD_MSG_NAME).as_ptr()) };
    RELOAD_MSG.store(reload_msg, Ordering::Relaxed);
    let hotkey_capture_msg = unsafe {
        RegisterWindowMessageW(wide(crate::ui::hotkey_capture::HOTKEY_CAPTURE_MSG_NAME).as_ptr())
    };
    HOTKEY_CAPTURE_MSG.store(hotkey_capture_msg, Ordering::Relaxed);
    let shellhook_msg = unsafe { RegisterWindowMessageW(wide("SHELLHOOK").as_ptr()) };
    SHELLHOOK_MSG.store(shellhook_msg, Ordering::Relaxed);

    REBUILD_DOCKS.store(false, Ordering::SeqCst);
    super::autohide::reset_hidden_dock_count();
    let ex_style = WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP;

    loop {
        let startup_t0 = Instant::now();
        window_picker::set_picker_enabled(settings.previews_enabled);
        set_win_key_reveal_gate(&settings);
        // Host pinned tray icons from the first frame; live pin changes are reconciled in
        // `reload_settings_live()`. Without this, icons only appeared after a settings edit.
        if !settings.user_pinned_background_apps.is_empty() {
            crate::platform::tray_host::start_host(&settings.user_pinned_background_apps);
        }

        let auto_hide = settings.auto_hide != AutoHideMode::Disabled;
        let initial_pins = load_effective_pins(&settings);
        let mut initial_running = tracker::enumerate_windows();
        if settings.current_desktop_only {
            initial_running.retain(|window| tracker::is_on_current_desktop(window.hwnd));
        }
        let initial_slots = build_slots_for(&initial_pins, &initial_running, &[], &settings);
        let t_pins_ms = startup_t0.elapsed().as_millis();

        let all_monitors = win32::enumerate_monitors();
        let target_monitors = resolve_dock_monitors(&all_monitors, &settings);

        let mut created: Vec<(HWND, *mut DockState)> = Vec::new();

        for (monitor, is_main) in target_monitors {
            let dpi_scale = monitor.dpi_scale;
            let mon_handle = monitor.handle;
            let monitor_is_primary = monitor.is_primary;
            let dock_layout = layout::secondary_dock_layout(&settings, is_main);
            let light_strip = dock_layout == layout::SecondaryLayout::LightStrip;
            let initial_count = if light_strip { 0 } else { initial_slots.len() };
            let monitor_effective = EffectiveMetrics::for_monitor(
                &settings,
                monitor.width() as f32 / dpi_scale,
                dpi_scale,
            );
            let rect = compute_window_rect_with(
                &settings,
                initial_count,
                monitor.clone(),
                &monitor_effective,
            );
            let create_param: *const std::ffi::c_void = if is_main {
                std::ptr::dangling::<std::ffi::c_void>()
            } else {
                std::ptr::null()
            };
            let hwnd = unsafe {
                CreateWindowExW(
                    ex_style,
                    class_name.as_ptr(),
                    wide("OpenTaskBar").as_ptr(),
                    WS_POPUP | WS_VISIBLE,
                    rect.0,
                    rect.1,
                    rect.2,
                    rect.3,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    hinstance,
                    create_param,
                )
            };
            if hwnd.is_null() {
                continue;
            }
            let hwnd_val = hwnd as usize;
            let monitor_width_dips = monitor.width() as f32 / dpi_scale;
            win32::configure_native_dock_hwnd(hwnd_val);
            let power_notify = unsafe {
                DragAcceptFiles(hwnd, 1);
                let _ = WTSRegisterSessionNotification(hwnd, 0);
                if reload_msg != 0 {
                    ChangeWindowMessageFilterEx(
                        hwnd,
                        reload_msg,
                        MSGFLT_ALLOW,
                        std::ptr::null_mut(),
                    );
                }
                RegisterPowerSettingNotification(
                    hwnd as HANDLE,
                    &GUID_SESSION_DISPLAY_STATUS,
                    DEVICE_NOTIFY_WINDOW_HANDLE,
                )
            };

            // Paint and commit the first DirectComposition frame immediately BEFORE synchronous
            // Explorer AppBar RPCs so the dock appears on screen without waiting on shell IPC.
            match DockState::new(
                hwnd_val,
                monitor,
                reload_msg,
                settings.clone(),
                initial_pins.clone(),
                if light_strip {
                    Vec::new()
                } else {
                    initial_slots.clone()
                },
                if light_strip {
                    Vec::new()
                } else {
                    initial_running.clone()
                },
                rect,
                !is_main,
                light_strip,
            ) {
                Ok(mut state) => {
                    let main_desired_total_px = if is_main {
                        let desired_total_dips = if settings.dock_height_mode
                            == DockHeightMode::Fill
                        {
                            EffectiveMetrics::for_monitor(&settings, monitor_width_dips, dpi_scale)
                                .height_dips
                                .unwrap_or_else(|| pill_height_dips(&settings))
                        } else {
                            pill_height_dips(&settings)
                                + settings::effective_bottom_gap(&settings).max(0) as f32
                                + VERTICAL_EDGE_GAP
                        };
                        (desired_total_dips * dpi_scale).ceil() as i32
                    } else {
                        0
                    };
                    if light_strip && !auto_hide {
                        // Reuse Explorer's existing shelf when it is tall enough;
                        // otherwise register an AppBar for the profile's secondary
                        // shelf (52/60/68 DIP) and let Explorer trim the rect.
                        let shelf_dips = layout::size_profile(&settings).secondary_shelf;
                        let existing_px = if monitor_is_primary {
                            opentaskbar_shell::taskbar::native_bottom_taskbar_height_px()
                        } else {
                            0
                        };
                        if layout::needs_own_shelf(existing_px, dpi_scale, shelf_dips) {
                            let edge =
                                layout::appbar_position_flags(layout::effective_edge(&settings));
                            opentaskbar_shell::appbar::register(
                                hwnd_val,
                                0,
                                "secondary-light-strip",
                            );
                            let missing =
                                layout::missing_shelf_pixels(shelf_dips, existing_px, dpi_scale);
                            let top = rect.1 - missing.min(rect.3.max(0));
                            let requested = RECT {
                                left: rect.0,
                                top,
                                right: rect.0 + rect.2,
                                bottom: rect.1 + rect.3,
                            };
                            opentaskbar_shell::appbar::set_position(
                                hwnd_val,
                                edge,
                                requested,
                                true,
                                "secondary-light-strip",
                            );
                            state.appbar_registered = true;
                        }
                    } else if !is_main && settings.mirror_main_dock && !auto_hide {
                        // #178: a mirror dock is a full-size secondary taskbar, so
                        // Explorer must reserve its edge too. Without this the
                        // mirrored strip overlaps maximised windows on that monitor.
                        let reason = "secondary-mirror-dock";
                        let registered = opentaskbar_shell::appbar::register(hwnd_val, 0, reason);
                        if registered != 0 {
                            let edge =
                                layout::appbar_position_flags(layout::effective_edge(&settings));
                            let requested = RECT {
                                left: rect.0,
                                top: rect.1,
                                right: rect.0 + rect.2,
                                bottom: rect.1 + rect.3,
                            };
                            opentaskbar_shell::appbar::set_position_pinned(
                                hwnd_val, edge, requested, reason,
                            );
                            state.appbar_registered = true;
                            state.appbar_reason = reason;
                        }
                    } else if is_main && !monitor_is_primary && !auto_hide {
                        // Main dock placed on a non-primary target display: reserve a
                        // per-monitor AppBar on that display's edge instead of Monitor 1.
                        let reason = "main-target-display";
                        let registered = opentaskbar_shell::appbar::register(hwnd_val, 0, reason);
                        if registered != 0 {
                            let edge_kind = layout::effective_edge(&settings);
                            let edge = layout::appbar_position_flags(edge_kind);
                            let requested = match edge_kind {
                                DockEdge::Left => RECT {
                                    left: state.monitor.left,
                                    top: state.monitor.top,
                                    right: state.monitor.left + rect.2,
                                    bottom: state.monitor.bottom,
                                },
                                DockEdge::Right => RECT {
                                    left: state.monitor.right - rect.2,
                                    top: state.monitor.top,
                                    right: state.monitor.right,
                                    bottom: state.monitor.bottom,
                                },
                                DockEdge::Bottom => RECT {
                                    left: state.monitor.left,
                                    top: (state.monitor.bottom - main_desired_total_px)
                                        .max(state.monitor.top),
                                    right: state.monitor.right,
                                    bottom: state.monitor.bottom,
                                },
                            };
                            opentaskbar_shell::appbar::set_position_pinned(
                                hwnd_val, edge, requested, reason,
                            );
                            state.appbar_registered = true;
                            state.appbar_reason = reason;
                        }
                    }
                    state.power_notify = power_notify;
                    state.shell_hook_registered = is_main;
                    state.sync_window_close_timer();
                    let ptr = Box::into_raw(Box::new(state));
                    unsafe {
                        set_window_long_ptr(hwnd, GWLP_USERDATA, ptr as isize);
                        SetTimer(hwnd, TIMER_POLL, 800, None);
                        SetTimer(hwnd, TIMER_WIDGETS, 2000, None);
                    }
                    created.push((hwnd, ptr));
                    if is_main {
                        let replacement_appbar_px = if monitor_is_primary {
                            main_desired_total_px
                        } else {
                            // Main dock lives on a non-primary monitor; its own per-monitor
                            // AppBar was registered above (when !auto_hide), so pass 0 to
                            // avoid reserving a bottom AppBar on Monitor 1.
                            0
                        };
                        opentaskbar_shell::taskbar::begin_replacement(
                            hwnd_val,
                            auto_hide,
                            replacement_appbar_px,
                        );
                    }
                }
                Err(err) => {
                    opentaskbar_core::log::error(format!(
                        "Failed to initialize DirectComposition on monitor {mon_handle}: {err}",
                    ));
                    unsafe {
                        WTSUnRegisterSessionNotification(hwnd);
                        if power_notify != 0 {
                            let _ = UnregisterPowerSettingNotification(power_notify);
                        }
                        if is_main {
                            let _ = DeregisterShellHookWindow(hwnd);
                        }
                        DestroyWindow(hwnd);
                    }
                }
            }
        }

        opentaskbar_core::log::info(format!(
            "Dock ready in {} ms (pins+windows: {} ms, monitors: {}).",
            startup_t0.elapsed().as_millis(),
            t_pins_ms,
            created.len()
        ));

        if created.is_empty() {
            opentaskbar_core::log::error("No dock windows could be created.");
            break;
        }

        win32::trim_working_set();

        DOCK_HWNDS.with(|list| {
            let mut guard = list.borrow_mut();
            guard.clear();
            guard.extend(created.iter().map(|(hwnd, _)| *hwnd as usize));
        });
        if let Some((main_hwnd, _)) = created.first() {
            register_global_hotkeys(*main_hwnd as HWND, &settings);
        }
        let wheel_hook: HHOOK =
            unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_wheel_hook), hinstance, 0) };
        let edge_hook: HHOOK =
            unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(edge_reveal_hook), hinstance, 0) };
        sync_keyboard_hook(win_key_reveal_enabled(
            settings.reveal_dock_on_win_key,
            settings.auto_hide,
        ));
        let alert_hook = install_notification_alert_hook();

        let mut msg: MSG = unsafe { std::mem::zeroed() };
        loop {
            let ret = unsafe { GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) };
            if ret <= 0 {
                break;
            }
            unsafe {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }

        let rebuilding = REBUILD_DOCKS.swap(false, Ordering::SeqCst);
        if !rebuilding {
            // The Settings UI is a separate `--settings` process; quitting the dock from the Exit
            // menu must close it as reference MainWindow.Window_Closed does with
            // SettingsWindow.CloseForShutdown(), otherwise its window stays on screen.
            settings_ui::close_spawned_settings_windows();
        }

        if !wheel_hook.is_null() {
            unsafe {
                let _ = UnhookWindowsHookEx(wheel_hook);
            }
        }
        if !edge_hook.is_null() {
            unsafe {
                let _ = UnhookWindowsHookEx(edge_hook);
            }
        }
        sync_keyboard_hook(false);
        if !alert_hook.is_null() {
            unsafe {
                let _ = UnhookWinEvent(alert_hook);
            }
        }
        HOTKEYS_SUSPENDED.set(false);
        let owner = HOTKEY_OWNER.take();
        if owner != 0 {
            unregister_global_hotkeys(owner as HWND);
        }
        if !rebuilding {
            tray_host::stop_host();
            crate::platform::radio::stop_state_monitor();
        }
        DOCK_HWNDS.with(|list| list.borrow_mut().clear());
        if let Ok(mut anchors) = SHELL_BUTTON_ANCHORS.lock() {
            anchors.clear();
        }
        if rebuilding {
            opentaskbar_shell::taskbar::clear_appbar_registration();
        }

        for (hwnd, ptr) in created {
            unsafe {
                if (*ptr).appbar_registered {
                    opentaskbar_shell::appbar::unregister(hwnd as usize, (*ptr).appbar_reason);
                }
                if (*ptr).shell_hook_registered {
                    let _ = DeregisterShellHookWindow(hwnd);
                    (*ptr).shell_hook_registered = false;
                }
                WTSUnRegisterSessionNotification(hwnd);
                set_window_long_ptr(hwnd, GWLP_USERDATA, 0);
                DestroyWindow(hwnd);
                drop(Box::from_raw(ptr));
            }
        }

        if !rebuilding {
            break;
        }
        opentaskbar_core::log::info("Rebuilding dock windows after display topology change.");
        settings = settings::load_from(&settings::settings_path());
        loc::set_language(&settings.language);
        design::fonts::apply_settings(&settings);
    }
}
