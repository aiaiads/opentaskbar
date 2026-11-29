// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_untyped)]
use crate::ui::menu::*;

pub fn to_app_icon(icon: MenuIcon) -> AppIcon {
    match icon {
        MenuIcon::Search => AppIcon::Search,
        MenuIcon::Settings => AppIcon::Settings,
        MenuIcon::Activity => AppIcon::Activity,
        MenuIcon::Folder => AppIcon::Folder,
        MenuIcon::Terminal => AppIcon::Terminal,
        MenuIcon::Shield => AppIcon::Shield,
        MenuIcon::Play => AppIcon::Play,
        MenuIcon::Monitor => AppIcon::Monitor,
        MenuIcon::Refresh => AppIcon::RefreshCw,
        MenuIcon::Power => AppIcon::Power,
        MenuIcon::Plus => AppIcon::Plus,
        MenuIcon::Pin => AppIcon::Pin,
        MenuIcon::Close => AppIcon::Close,
        MenuIcon::Trash => AppIcon::Trash2,
        MenuIcon::ChevronLeft => AppIcon::ChevronLeft,
        MenuIcon::ChevronRight => AppIcon::ChevronRight,
        MenuIcon::Layers => AppIcon::Layers,
        MenuIcon::Bell => AppIcon::Bell,
        MenuIcon::Focus => AppIcon::Moon,
    }
}

pub fn take_explicit_menu_origin() -> Option<MenuOrigin> {
    EXPLICIT_MENU_ORIGIN.with(|slot| slot.borrow_mut().take())
}

/// Runs `f` with popup menus anchored to an explicit screen point. Kept as a
/// scoped override because the menu-building wrappers in other modules call
/// [`show_popup_menu_with_anchor`] directly.
pub fn with_explicit_menu_origin<R>(
    point: POINT,
    anchor: Option<MenuAnchor>,
    f: impl FnOnce() -> R,
) -> R {
    EXPLICIT_MENU_ORIGIN.with(|slot| {
        let previous = slot.borrow_mut().replace(MenuOrigin { point, anchor });
        let result = f();
        *slot.borrow_mut() = previous;
        result
    })
}

/// Monitor/DPI probe point must be the *same* point used for menu alignment.
/// Historically the pill-anchor center was used here while the cursor supplied
/// the popup coordinates, which picked the wrong monitor on multi-DPI setups.
#[must_use]
pub fn menu_monitor_point(point: POINT, anchor: Option<MenuAnchor>) -> POINT {
    let _ = anchor;
    point
}

/// A pane must have either a D2D render target or a DComp glass foreground with
/// text formats before it is shown; otherwise it is an invisible blocking HWND.
#[must_use]
pub fn has_renderer(d2d_ready: bool, glass_formats_ready: bool) -> bool {
    d2d_ready || glass_formats_ready
}

/// High bit marks a command as `WM_SYSCOMMAND` (target application's system menu).
/// Consumed by `dock::tray` and the window picker through the public APIs below.
pub const NATIVE_SYS_COMMAND_FLAG: u32 = 0x8000_0000;

pub fn encode_native_command(id: u32, system: bool) -> u32 {
    if system {
        id | NATIVE_SYS_COMMAND_FLAG
    } else {
        id & !NATIVE_SYS_COMMAND_FLAG
    }
}

/// Reads the target window's own `GetMenu` / `GetSystemMenu` commands (reference
/// `ApplicationWindowMenu.cs`).
///
/// Public entry point used by `dock::tray`, the window picker and their tests.
pub fn native_app_menu_entries(target_hwnd: usize) -> Vec<MenuEntry> {
    if target_hwnd == 0 {
        return Vec::new();
    }
    let hwnd = target_hwnd as HWND;
    let mut out = Vec::new();
    // SAFETY: `hwnd` is a caller-supplied live window; menu handles belong to it.
    unsafe {
        for (menu, system) in [(GetMenu(hwnd), false), (GetSystemMenu(hwnd, 0), true)] {
            if menu.is_null() {
                continue;
            }
            let count = GetMenuItemCount(menu).max(0) as usize;
            for pos in 0..count.min(64) {
                let id = GetMenuItemID(menu, pos as i32);
                if id == u32::MAX {
                    // Separator or submenu entry: expose only separators for now.
                    let mut probe = [0u16; 2];
                    let len =
                        GetMenuStringW(menu, pos as u32, probe.as_mut_ptr(), 2, MF_BYPOSITION);
                    if len == 0 {
                        out.push(MenuEntry::Separator);
                    }
                    continue;
                }
                let mut label = vec![0u16; 128];
                let len = GetMenuStringW(
                    menu,
                    pos as u32,
                    label.as_mut_ptr(),
                    label.len() as i32,
                    MF_BYPOSITION,
                );
                if len <= 0 {
                    continue;
                }
                let text = String::from_utf16_lossy(&label[..len as usize])
                    .replace('&', "")
                    .trim()
                    .to_owned();
                if text.is_empty() {
                    continue;
                }
                out.push(MenuEntry::item(
                    encode_native_command(id, system),
                    MenuIcon::Terminal,
                    text,
                ));
            }
        }
    }
    out
}

/// Executes a native menu command on the target window via `WM_COMMAND` / `WM_SYSCOMMAND`.
/// Used by the same dock/window-picker call sites as [`native_app_menu_entries`].
pub fn invoke_native_app_command(target_hwnd: usize, command_id: u32) -> bool {
    if target_hwnd == 0 {
        return false;
    }
    let system = command_id & NATIVE_SYS_COMMAND_FLAG != 0;
    let command = command_id & !NATIVE_SYS_COMMAND_FLAG;
    // SAFETY: target window is owned by the caller; both messages are standard Win32 commands.
    unsafe {
        let result = if system {
            SendMessageW(target_hwnd as HWND, WM_SYSCOMMAND, command as usize, 0)
        } else {
            SendMessageW(target_hwnd as HWND, WM_COMMAND, command as usize, 0)
        };
        result == 0
    }
}

/// Translates a pane-local row rect into screen coordinates using the pane's
/// own stored rect — no `GetWindowRect`/`WindowFromPoint` round trip needed.
pub fn screen_row_rect(pane_rect: &RECT, row_rect: &RECT) -> RECT {
    RECT {
        left: pane_rect.left + row_rect.left,
        top: pane_rect.top + row_rect.top,
        right: pane_rect.left + row_rect.right,
        bottom: pane_rect.top + row_rect.bottom,
    }
}

/// Pure lifetime policy for a hover submenu. Returns `true` when the submenu
/// must be closed for the current pointer position.
///
/// The pointer is kept alive while it is over the parent submenu row or over
/// the submenu pane itself. While the short grace window is still running,
/// the whole parent pane is also considered "in transit" — this covers the
/// padding strip between the row rect and the submenu's left edge, where the
/// parent receives `WM_MOUSEMOVE` with no hovered row before the pointer ever
/// reaches the submenu HWND. Outside those rects the submenu closes promptly.
pub fn should_close_submenu(
    submenu_open: bool,
    elapsed_ms_since_open: Option<u64>,
    pointer_screen: Option<(i32, i32)>,
    parent_rect: Option<RECT>,
    parent_row_rect: Option<RECT>,
    submenu_rect: Option<RECT>,
    grace_ms: u64,
) -> bool {
    if !submenu_open {
        return false;
    }
    let Some((x, y)) = pointer_screen else {
        // Pointer position is unavailable (e.g. `GetCursorPos` failed): do not
        // keep an orphaned submenu alive without any hit-test information.
        return true;
    };
    if submenu_rect.is_some_and(|r| pt_in_rect(&r, x, y)) {
        return false;
    }
    if parent_row_rect.is_some_and(|r| pt_in_rect(&r, x, y)) {
        return false;
    }
    if elapsed_ms_since_open.is_some_and(|ms| ms <= grace_ms)
        && parent_rect.is_some_and(|r| pt_in_rect(&r, x, y))
    {
        return false;
    }
    true
}

/// Row indices that can receive keyboard selection. Separators are skipped so
/// arrow keys never park the highlight on dead space.
#[must_use]
pub fn selectable_indices(entries: &[MenuEntry]) -> Vec<usize> {
    entries
        .iter()
        .enumerate()
        .filter_map(|(index, entry)| match entry {
            MenuEntry::Separator => None,
            MenuEntry::Item { .. } | MenuEntry::Submenu { .. } => Some(index),
        })
        .collect()
}

/// Moves the keyboard cursor over selectable rows, wrapping at both ends.
/// `None` starts at the first row going down, or the last row going up.
#[must_use]
pub fn keyboard_step(entries: &[MenuEntry], current: Option<usize>, delta: isize) -> Option<usize> {
    let rows = selectable_indices(entries);
    if rows.is_empty() {
        return None;
    }
    let len = rows.len();
    let Some(current) = current else {
        // No cursor yet: down starts at the first row, up at the last one.
        return Some(if delta < 0 { rows[len - 1] } else { rows[0] });
    };
    let Some(position) = rows.iter().position(|&row| row == current) else {
        // Stale cursor on a separator: resume at the nearest selectable row in
        // the requested direction (no second step is applied).
        let insertion = rows.partition_point(|&row| row <= current);
        return Some(if delta < 0 {
            rows[insertion.saturating_sub(1)]
        } else {
            rows[insertion.min(len - 1)]
        });
    };
    Some(rows[step_index(position, len, delta, StepMode::Wrap)])
}

/// `WM_CLOSE` must never reach `DefWindowProcW` while the modal loop still owns
/// pane pointers; it ends the session so cleanup destroys every pane exactly once.
#[must_use]
pub fn menu_close_action(msg: u32) -> MenuCloseAction {
    if msg == WM_CLOSE {
        MenuCloseAction::EndSession
    } else {
        MenuCloseAction::None
    }
}
