use super::{
    BorderStyle, MENU_LABEL_SHORTCUT_GAP_DIPS, MENU_MAX_W_DIPS, MENU_W_DIPS, MenuAnchor,
    MenuCloseAction, MenuEdge, MenuEntry, MenuIcon, MenuKeyAction, MenuWndProcGuard,
    NATIVE_SYS_COMMAND_FLAG, PAD_X_DIPS, SUBMENU_HOVER_GRACE_MS, compute_menu_width_dips,
    compute_menu_width_dips_with, compute_popup_origin, create_menu_formats, encode_native_command,
    estimate_text_width_dips, has_renderer, keyboard_step, measure_entries,
    measure_text_width_dwrite, menu_close_action, menu_key_action, menu_max_width_dips,
    menu_monitor_point, pt_in_rect, screen_row_rect, selectable_indices, should_close_submenu,
    show_popup_menu_at_point, take_explicit_menu_origin, to_app_icon, with_explicit_menu_origin,
};
use crate::design::icons::AppIcon;
use crate::platform::win32::MonitorInfo;
use opentaskbar_core::placement::ScreenRect;
use windows::Win32::Foundation::RECT as WinRect;

use windows_sys::Win32::Foundation::{POINT, RECT};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    VK_DOWN, VK_END, VK_ESCAPE, VK_LEFT, VK_RETURN, VK_RIGHT, VK_SPACE, VK_UP,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{WM_CLOSE, WM_KEYDOWN, WM_PAINT};

fn test_work_area(monitor: &MonitorInfo) -> ScreenRect {
    ScreenRect {
        left: monitor.left,
        top: monitor.top,
        right: monitor.right,
        bottom: monitor.bottom,
    }
}

#[test]
fn pointer_hover_does_not_hide_keyboard_focus() {
    assert_eq!(super::menu_row_emphasis(0, Some(0), Some(1)), (true, false));
    assert_eq!(super::menu_row_emphasis(1, Some(0), Some(1)), (true, true));
    assert_eq!(
        super::menu_row_emphasis(2, Some(0), Some(1)),
        (false, false)
    );
    assert_eq!(super::menu_row_emphasis(0, Some(0), None), (true, false));
}

#[test]
fn wndproc_guard_rejects_same_hwnd_reentry_and_allows_others() {
    let first = MenuWndProcGuard::try_enter(0x1234).expect("first entry");
    assert!(MenuWndProcGuard::try_enter(0x1234).is_none());
    let other = MenuWndProcGuard::try_enter(0x5678).expect("different HWND");
    drop(first);
    let again = MenuWndProcGuard::try_enter(0x1234).expect("released HWND");
    drop(other);
    drop(again);
}

#[test]
fn measure_entries_marks_separators_and_hit_testing_is_half_open() {
    use super::MenuEntry;
    let (w, h, rects) = measure_entries(
        &[
            MenuEntry::item(1, super::MenuIcon::Search, "a"),
            MenuEntry::Separator,
        ],
        256.0,
        1.0,
    );
    assert_eq!(w, 256);
    assert!(h > 32);
    assert_eq!(rects.len(), 2);
    assert!(rects[0].is_some());
    assert!(rects[1].is_none());
    let rc = rects[0].unwrap();
    assert!(pt_in_rect(&rc, rc.left, rc.top));
    assert!(!pt_in_rect(&rc, rc.right, rc.top));
    assert!(!pt_in_rect(&rc, rc.left, rc.bottom));
}

#[test]
fn native_commands_encode_system_flag_without_losing_the_id() {
    let app = encode_native_command(42, false);
    let sys = encode_native_command(0xF020, true);
    assert_eq!(app, 42);
    assert_ne!(sys & NATIVE_SYS_COMMAND_FLAG, 0);
    assert_eq!(sys & !NATIVE_SYS_COMMAND_FLAG, 0xF020);
}

#[test]
fn native_menu_nested_popups_become_submenus_and_keep_system_flag() {
    use super::{NativeMenuNode, build_native_entries};
    let nodes = vec![
        NativeMenuNode::Command {
            id: 1,
            label: "Open".into(),
            system: false,
        },
        NativeMenuNode::Separator,
        NativeMenuNode::Popup {
            label: "File".into(),
            children: vec![
                NativeMenuNode::Command {
                    id: 7,
                    label: "Save".into(),
                    system: false,
                },
                NativeMenuNode::Popup {
                    label: "Recent".into(),
                    children: vec![NativeMenuNode::Command {
                        id: 0xF060,
                        label: "Close".into(),
                        system: true,
                    }],
                },
            ],
        },
    ];
    let entries = build_native_entries(nodes);
    assert_eq!(entries.len(), 3);
    assert!(matches!(entries[1], MenuEntry::Separator));
    let MenuEntry::Item { id, .. } = entries[0] else {
        panic!("flat command must stay an item");
    };
    assert_eq!(id, encode_native_command(1, false));
    let MenuEntry::Submenu { label, items, .. } = &entries[2] else {
        panic!("popup must become a submenu");
    };
    assert_eq!(label, "File");
    assert_eq!(items.len(), 2);
    let MenuEntry::Submenu { items: nested, .. } = &items[1] else {
        panic!("nested popup must become a nested submenu");
    };
    let MenuEntry::Item { id, .. } = nested[0] else {
        panic!("nested command must stay an item");
    };
    assert_eq!(id, encode_native_command(0xF060, true));
}

#[test]
fn native_menu_item_budget_is_bounded() {
    use super::{NATIVE_MENU_MAX_ITEMS, NativeMenuNode, build_native_entries};
    let nodes = (0..NATIVE_MENU_MAX_ITEMS + 40)
        .map(|i| NativeMenuNode::Command {
            id: i as u32,
            label: format!("Item {i}"),
            system: false,
        })
        .collect();
    let entries = build_native_entries(nodes);
    assert_eq!(entries.len(), NATIVE_MENU_MAX_ITEMS);
}

#[test]
fn native_menu_depth_cap_hoists_deep_commands() {
    use super::{NATIVE_MENU_MAX_DEPTH, NativeMenuNode, build_native_entries};
    let mut node = NativeMenuNode::Command {
        id: 9,
        label: "Deep".into(),
        system: false,
    };
    for level in 0..NATIVE_MENU_MAX_DEPTH + 2 {
        node = NativeMenuNode::Popup {
            label: format!("Level {level}"),
            children: vec![node],
        };
    }
    let entries = build_native_entries(vec![node]);
    // Once the depth cap is reached the nested popups are hoisted rather than
    // dropped, so the command is still reachable.
    let mut current = &entries;
    loop {
        if current.len() != 1 {
            break;
        }
        match &current[0] {
            MenuEntry::Submenu { items, .. } => current = items,
            MenuEntry::Item { id, .. } => {
                assert_eq!(*id, 9);
                return;
            }
            MenuEntry::Separator => panic!("unexpected separator"),
        }
    }
    panic!("deep native command was lost");
}

#[test]
fn submenu_lifetime_keeps_pointer_on_parent_row_or_submenu() {
    let parent = RECT {
        left: 100,
        top: 100,
        right: 356,
        bottom: 400,
    };
    let row = RECT {
        left: 105,
        top: 132,
        right: 351,
        bottom: 164,
    };
    let submenu = RECT {
        left: 354,
        top: 132,
        right: 586,
        bottom: 400,
    };
    let close = |elapsed, pointer| {
        should_close_submenu(
            true,
            elapsed,
            pointer,
            Some(parent),
            Some(row),
            Some(submenu),
            SUBMENU_HOVER_GRACE_MS,
        )
    };

    // Parent row and submenu pane are always safe, regardless of grace.
    assert!(!close(None, Some((200, 148))));
    assert!(!close(None, Some((400, 148))));
    // Half-open rect boundaries: submenu.left is inclusive, row.right is not.
    assert!(!close(None, Some((354, 148))));
    assert!(close(None, Some((351, 148))));
    // Outside both rects closes immediately, even during grace.
    assert!(close(Some(0), Some((700, 148))));
    // No pointer information cannot keep an orphaned submenu alive.
    assert!(close(Some(0), None));
    // Not open: nothing to close.
    assert!(!should_close_submenu(
        false,
        None,
        Some((700, 148)),
        Some(parent),
        Some(row),
        Some(submenu),
        SUBMENU_HOVER_GRACE_MS,
    ));
}

#[test]
fn submenu_lifetime_grace_covers_parent_padding_gap() {
    let parent = RECT {
        left: 100,
        top: 100,
        right: 356,
        bottom: 400,
    };
    let row = RECT {
        left: 105,
        top: 132,
        right: 351,
        bottom: 164,
    };
    let submenu = RECT {
        left: 354,
        top: 132,
        right: 586,
        bottom: 400,
    };
    // The 3px strip between the row rect and the submenu's left edge is
    // inside the parent pane but in neither hit-test rect.
    let gap = (352, 148);
    assert!(pt_in_rect(&parent, gap.0, gap.1));
    assert!(!pt_in_rect(&row, gap.0, gap.1));
    assert!(!pt_in_rect(&submenu, gap.0, gap.1));
    let close = |elapsed| {
        should_close_submenu(
            true,
            Some(elapsed),
            Some(gap),
            Some(parent),
            Some(row),
            Some(submenu),
            SUBMENU_HOVER_GRACE_MS,
        )
    };
    assert!(!close(0));
    assert!(!close(SUBMENU_HOVER_GRACE_MS));
    assert!(close(SUBMENU_HOVER_GRACE_MS + 1));
}

#[test]
fn wm_close_ends_the_menu_session_instead_of_destroying_one_pane() {
    assert_eq!(menu_close_action(WM_CLOSE), MenuCloseAction::EndSession);
    assert_eq!(menu_close_action(WM_PAINT), MenuCloseAction::None);
    assert_eq!(menu_close_action(WM_KEYDOWN), MenuCloseAction::None);
}

#[test]
fn keyboard_navigation_skips_separators_and_wraps() {
    let entries = vec![
        MenuEntry::item(1, MenuIcon::Search, "a"),
        MenuEntry::Separator,
        MenuEntry::item(2, MenuIcon::Settings, "b"),
        MenuEntry::submenu(MenuIcon::Folder, "more", vec![]),
    ];
    assert_eq!(selectable_indices(&entries), vec![0, 2, 3]);
    assert_eq!(keyboard_step(&entries, None, 1), Some(0));
    assert_eq!(keyboard_step(&entries, Some(0), 1), Some(2));
    assert_eq!(keyboard_step(&entries, Some(3), 1), Some(0));
    assert_eq!(keyboard_step(&entries, Some(0), -1), Some(3));
    assert_eq!(keyboard_step(&entries, Some(2), -1), Some(0));
    // A stale cursor on a separator is normalised to the nearest row.
    assert_eq!(keyboard_step(&entries, Some(1), 1), Some(2));
    assert_eq!(keyboard_step(&[MenuEntry::Separator], None, 1), None);
}

#[test]
fn keyboard_action_accepts_arrows_enter_space_and_escape() {
    assert_eq!(
        menu_key_action(WM_KEYDOWN, VK_DOWN as usize),
        MenuKeyAction::Down
    );
    assert_eq!(
        menu_key_action(WM_KEYDOWN, VK_UP as usize),
        MenuKeyAction::Up
    );
    assert_eq!(
        menu_key_action(WM_KEYDOWN, VK_LEFT as usize),
        MenuKeyAction::Left
    );
    assert_eq!(
        menu_key_action(WM_KEYDOWN, VK_RIGHT as usize),
        MenuKeyAction::Right
    );
    assert_eq!(
        menu_key_action(WM_KEYDOWN, VK_RETURN as usize),
        MenuKeyAction::Confirm
    );
    assert_eq!(
        menu_key_action(WM_KEYDOWN, VK_SPACE as usize),
        MenuKeyAction::Confirm
    );
    assert_eq!(
        menu_key_action(WM_KEYDOWN, VK_ESCAPE as usize),
        MenuKeyAction::Escape
    );
    assert_eq!(
        menu_key_action(WM_KEYDOWN, VK_END as usize),
        MenuKeyAction::Other
    );
    assert_eq!(
        menu_key_action(WM_PAINT, VK_DOWN as usize),
        MenuKeyAction::Other
    );
}

#[test]
fn screen_row_rect_translates_pane_local_rows() {
    let pane = RECT {
        left: -120,
        top: 40,
        right: 136,
        bottom: 340,
    };
    let row = RECT {
        left: 5,
        top: 32,
        right: 251,
        bottom: 64,
    };
    let screen = screen_row_rect(&pane, &row);
    assert_eq!(screen.left, -115);
    assert_eq!(screen.top, 72);
    assert_eq!(screen.right, 131);
    assert_eq!(screen.bottom, 104);
    assert!(pt_in_rect(&screen, -115, 72));
    assert!(!pt_in_rect(&screen, 131, 72));
}

#[test]
fn new_menu_icons_map_to_expected_app_icons() {
    assert_eq!(to_app_icon(MenuIcon::Bell), AppIcon::Bell);
    assert_eq!(to_app_icon(MenuIcon::Focus), AppIcon::Moon);
}

#[test]
fn dynamic_menu_width_expands_for_long_labels_and_shortcuts_without_exceeding_cap() {
    let short = vec![MenuEntry::item(1, MenuIcon::Settings, "Settings")];
    let short_w = compute_menu_width_dips_with(
        &short,
        MENU_W_DIPS,
        MENU_MAX_W_DIPS,
        |t| estimate_text_width_dips(t, 13.0),
        |t| estimate_text_width_dips(t, 11.0),
    );
    assert_eq!(short_w, MENU_W_DIPS);

    let long_tr = vec![
        MenuEntry::item(2, MenuIcon::Refresh, "Windows görev çubuğunu geri yükle"),
        MenuEntry::with_shortcut(3, MenuIcon::Activity, "Görev Yöneticisi", "Ctrl+Shift+Esc"),
    ];
    let long_w = compute_menu_width_dips_with(
        &long_tr,
        MENU_W_DIPS,
        MENU_MAX_W_DIPS,
        |t| estimate_text_width_dips(t, 13.0),
        |t| estimate_text_width_dips(t, 11.0),
    );
    assert!(
        long_w > MENU_W_DIPS && long_w <= MENU_MAX_W_DIPS,
        "expected dynamic width in ({MENU_W_DIPS}, {MENU_MAX_W_DIPS}], got {long_w}"
    );

    let huge = vec![MenuEntry::item(
        4,
        MenuIcon::Settings,
        "An extraordinarily long localized context menu item label that must cap cleanly",
    )];
    let huge_w = compute_menu_width_dips_with(
        &huge,
        MENU_W_DIPS,
        MENU_MAX_W_DIPS,
        |t| estimate_text_width_dips(t, 13.0),
        |t| estimate_text_width_dips(t, 11.0),
    );
    assert_eq!(huge_w, MENU_MAX_W_DIPS);
}

#[test]
fn popup_origin_anchors_above_bottom_dock_with_exact_8dip_gap() {
    let monitor = MonitorInfo {
        handle: 1,
        device_name: "DISPLAY1".to_owned(),
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1080,
        dpi_scale: 1.0,
        is_primary: true,
    };
    let dock_rect = WinRect {
        left: 400,
        top: 1004,
        right: 1520,
        bottom: 1072,
    };
    let menu_w = 280;
    let menu_h = 380;
    let (x, y) = compute_popup_origin(
        POINT { x: 960, y: 1038 },
        menu_w,
        menu_h,
        test_work_area(&monitor),
        1.0,
        Some(MenuAnchor {
            visible_rect: dock_rect,
            edge: Some(MenuEdge::Bottom),
        }),
    );
    assert_eq!(x, 960);
    assert_eq!(
        y + menu_h,
        dock_rect.top - 8,
        "menu bottom {} must sit exactly 8px above dock top {}",
        y + menu_h,
        dock_rect.top
    );

    // High-DPI monitor: gap scales cleanly with canonical DPI.
    let hidpi_monitor = MonitorInfo {
        dpi_scale: 1.5,
        ..monitor.clone()
    };
    let (_, hy) = compute_popup_origin(
        POINT { x: 960, y: 1038 },
        menu_w,
        menu_h,
        test_work_area(&hidpi_monitor),
        1.5,
        Some(MenuAnchor {
            visible_rect: dock_rect,
            edge: Some(MenuEdge::Bottom),
        }),
    );
    assert_eq!(
        hy + menu_h,
        dock_rect.top - 12,
        "HiDPI menu bottom {} must sit exactly 12px above dock top {}",
        hy + menu_h,
        dock_rect.top
    );

    // Top, left, and right edge docks anchor outside their respective edges.
    let top_dock = WinRect {
        left: 400,
        top: 8,
        right: 1520,
        bottom: 76,
    };
    let (_, top_y) = compute_popup_origin(
        POINT { x: 960, y: 40 },
        menu_w,
        menu_h,
        test_work_area(&monitor),
        1.0,
        Some(MenuAnchor {
            visible_rect: top_dock,
            edge: Some(MenuEdge::Top),
        }),
    );
    assert_eq!(top_y, top_dock.bottom + 8);

    let left_dock = WinRect {
        left: 8,
        top: 200,
        right: 76,
        bottom: 880,
    };
    let (left_x, _) = compute_popup_origin(
        POINT { x: 40, y: 540 },
        menu_w,
        menu_h,
        test_work_area(&monitor),
        1.0,
        Some(MenuAnchor {
            visible_rect: left_dock,
            edge: Some(MenuEdge::Left),
        }),
    );
    assert_eq!(left_x, left_dock.right + 8);

    let right_dock = WinRect {
        left: 1844,
        top: 200,
        right: 1912,
        bottom: 880,
    };
    let (right_x, _) = compute_popup_origin(
        POINT { x: 1878, y: 540 },
        menu_w,
        menu_h,
        test_work_area(&monitor),
        1.0,
        Some(MenuAnchor {
            visible_rect: right_dock,
            edge: Some(MenuEdge::Right),
        }),
    );
    assert_eq!(right_x + menu_w, right_dock.left - 8);
}

#[test]
fn popup_origin_compact_bottom_left_dock_across_dpis_never_jumps_right() {
    for dpi in [1.0_f32, 1.25, 1.5, 2.0] {
        let monitor = MonitorInfo {
            handle: 1,
            device_name: "DISPLAY1".to_owned(),
            left: 0,
            top: 0,
            right: (1920.0 * dpi).round() as i32,
            bottom: (1080.0 * dpi).round() as i32,
            dpi_scale: dpi,
            is_primary: true,
        };
        let dock_w = (220.0 * dpi).round() as i32;
        let dock_h = (56.0 * dpi).round() as i32;
        let margin_edge = (8.0 * dpi).round() as i32;
        let visible_rect = WinRect {
            left: margin_edge,
            top: monitor.bottom - margin_edge - dock_h,
            right: margin_edge + dock_w,
            bottom: monitor.bottom - margin_edge,
        };
        let menu_w = (280.0 * dpi).round() as i32;
        let menu_h = (320.0 * dpi).round() as i32;
        let expected_gap = (8.0 * dpi).round() as i32;
        let anchor = Some(MenuAnchor {
            visible_rect,
            edge: Some(MenuEdge::Bottom),
        });

        // Cursor near the left end of the compact dock: x stays at cursor and never jumps
        // to `dock_rect.right + gap`.
        let cursor_left = POINT {
            x: margin_edge + (60.0 * dpi).round() as i32,
            y: visible_rect.top + dock_h / 2,
        };
        let (x, y) = compute_popup_origin(
            cursor_left,
            menu_w,
            menu_h,
            test_work_area(&monitor),
            dpi,
            anchor,
        );
        assert_eq!(x, cursor_left.x, "dpi={dpi}: x must stay at cursor");
        assert_ne!(
            x,
            visible_rect.right + expected_gap,
            "dpi={dpi}: bottom-left dock must never jump to dock_rect.right + gap"
        );
        assert_eq!(
            visible_rect.top - (y + menu_h),
            expected_gap,
            "dpi={dpi}: gap above visible_rect.top must equal 8 * dpi"
        );

        // Cursor near the right monitor edge: flips left to `cursor.x - menu_w`.
        let cursor_right = POINT {
            x: monitor.right - (40.0 * dpi).round() as i32,
            y: visible_rect.top + dock_h / 2,
        };
        let (rx, ry) = compute_popup_origin(
            cursor_right,
            menu_w,
            menu_h,
            test_work_area(&monitor),
            dpi,
            anchor,
        );
        assert_eq!(
            rx,
            cursor_right.x - menu_w,
            "dpi={dpi}: x must flip left when cursor + menu_w exceeds work_right - margin"
        );
        assert_eq!(
            visible_rect.top - (ry + menu_h),
            expected_gap,
            "dpi={dpi}: gap above visible_rect.top must equal 8 * dpi on right-edge flip"
        );
    }
}

#[test]
fn popup_origin_without_anchor_opens_at_cursor_and_flips_near_edges() {
    let monitor = MonitorInfo {
        handle: 1,
        device_name: "DISPLAY1".to_owned(),
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1080,
        dpi_scale: 1.0,
        is_primary: true,
    };
    let menu_w = 280;
    let menu_h = 340;

    let cursor = POINT { x: 520, y: 310 };
    assert_eq!(
        compute_popup_origin(cursor, menu_w, menu_h, test_work_area(&monitor), 1.0, None),
        (520, 310)
    );

    let no_edge_anchor = Some(MenuAnchor {
        visible_rect: WinRect {
            left: 0,
            top: 1000,
            right: 1920,
            bottom: 1080,
        },
        edge: None,
    });
    assert_eq!(
        compute_popup_origin(
            cursor,
            menu_w,
            menu_h,
            test_work_area(&monitor),
            1.0,
            no_edge_anchor,
        ),
        (520, 310)
    );

    let corner = POINT { x: 1850, y: 980 };
    assert_eq!(
        compute_popup_origin(corner, menu_w, menu_h, test_work_area(&monitor), 1.0, None),
        (1850 - menu_w, 980 - menu_h)
    );

    // Narrow/short monitor smaller than menu: clamps safely without panicking.
    let tiny = MonitorInfo {
        right: 200,
        bottom: 200,
        ..monitor
    };
    assert_eq!(
        compute_popup_origin(
            POINT { x: 150, y: 150 },
            menu_w,
            menu_h,
            test_work_area(&tiny),
            1.0,
            None,
        ),
        (8, 8)
    );
}

#[test]
fn explicit_menu_origin_uses_one_point_for_monitor_and_alignment() {
    let anchor = MenuAnchor {
        visible_rect: WinRect {
            left: -100,
            top: 1000,
            right: 400,
            bottom: 1060,
        },
        edge: Some(MenuEdge::Bottom),
    };
    // A pill on another monitor must not decide which work area we query:
    // the clicked point does.
    let point = POINT { x: 2500, y: 320 };
    let probed = menu_monitor_point(point, Some(anchor));
    assert_eq!((probed.x, probed.y), (point.x, point.y));
    assert_eq!(
        (
            menu_monitor_point(point, None).x,
            menu_monitor_point(point, None).y
        ),
        (point.x, point.y)
    );
}

#[test]
fn explicit_menu_origin_is_scoped_and_consumed_by_one_menu() {
    let point = POINT { x: 123, y: 456 };
    let anchor = MenuAnchor {
        visible_rect: WinRect {
            left: 100,
            top: 900,
            right: 360,
            bottom: 968,
        },
        edge: Some(MenuEdge::Bottom),
    };
    with_explicit_menu_origin(point, Some(anchor), || {
        let origin = take_explicit_menu_origin().expect("explicit origin");
        assert_eq!((origin.point.x, origin.point.y), (123, 456));
        assert_eq!(origin.anchor.map(|a| a.edge), Some(Some(MenuEdge::Bottom)));
        assert!(
            take_explicit_menu_origin().is_none(),
            "a menu consumes the pending origin exactly once"
        );
    });
    assert!(
        take_explicit_menu_origin().is_none(),
        "scoped override must not leak to later menus"
    );
}

#[test]
fn explicit_point_show_api_keeps_the_legacy_anchor_wrapper_signature() {
    type ShowAt =
        fn(usize, bool, &[MenuEntry], BorderStyle, Option<MenuAnchor>, POINT) -> Option<u32>;
    type ShowWithAnchor =
        fn(usize, bool, &[MenuEntry], BorderStyle, Option<MenuAnchor>) -> Option<u32>;
    let _show_at: ShowAt = show_popup_menu_at_point;
    let _show_with_anchor: ShowWithAnchor = super::show_popup_menu_with_anchor;
}

#[test]
fn blank_pane_is_rejected_without_a_renderer() {
    assert!(!has_renderer(false, false));
    assert!(has_renderer(true, false));
    assert!(has_renderer(false, true));
    assert!(has_renderer(true, true));

    let src = include_str!("../../../src/ui/menu/input.rs");
    assert!(
        src.contains("monitor_work_area_at(monitor_point.x, monitor_point.y)"),
        "monitor selection must use the explicit menu point"
    );
    assert!(
        !src.contains("anchor.visible_rect.left + anchor.visible_rect.right"),
        "work area must no longer come from the pill anchor center"
    );
    assert!(
        src.contains("if !has_renderer(") && src.contains("DestroyWindow(hwnd)"),
        "a pane without D2D/DWrite must be destroyed instead of shown"
    );
}

#[test]
fn turkish_menu_strings_fit_with_zero_truncation() {
    let entries = vec![
        MenuEntry::item(1, MenuIcon::Refresh, "Windows görev çubuğunu geri yükle"),
        MenuEntry::with_shortcut(2, MenuIcon::Activity, "Görev Yöneticisi", "Ctrl+Shift+Esc"),
        MenuEntry::with_shortcut(3, MenuIcon::Monitor, "Masaüstünü göster", "Win+D"),
    ];
    let max_w = menu_max_width_dips();
    let width = compute_menu_width_dips(&entries, MENU_W_DIPS, max_w);
    assert!(
        width >= MENU_W_DIPS && width <= max_w,
        "width {width} out of [{MENU_W_DIPS}, {max_w}]"
    );

    if let Some(fmts) = create_menu_formats() {
        let content_w = width - PAD_X_DIPS * 2.0 - 36.0 - 10.0;
        for entry in &entries {
            if let MenuEntry::Item {
                label, shortcut, ..
            } = entry
            {
                let label_w = measure_text_width_dwrite(&fmts.dwrite, &fmts.text_fmt, label)
                    .expect("DirectWrite label measurement");
                let needed = match shortcut.as_deref() {
                    Some(sc) if !sc.is_empty() => {
                        let sc_w = measure_text_width_dwrite(&fmts.dwrite, &fmts.hint_fmt, sc)
                            .expect("DirectWrite shortcut measurement");
                        label_w + MENU_LABEL_SHORTCUT_GAP_DIPS + sc_w
                    }
                    _ => label_w,
                };
                assert!(
                    needed <= content_w,
                    "Turkish entry {label:?} ({shortcut:?}) needs {needed} DIPs > available {content_w} DIPs (menu width {width})"
                );
            }
        }
    }
}
