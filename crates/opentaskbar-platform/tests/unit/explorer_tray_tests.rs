use super::*;

fn target<'a>(
    tooltip: Option<&'a str>,
    name: &'a str,
    exe_path: &'a str,
) -> ExplorerTrayTarget<'a> {
    ExplorerTrayTarget {
        tooltip,
        name,
        exe_path,
        pid: 0,
        hwnd: 0,
        uid: None,
        guid: None,
    }
}

fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
    RECT {
        left,
        top,
        right,
        bottom,
    }
}

fn button(label: &str, rect: RECT, offscreen: bool) -> TrayButton {
    TrayButton {
        notification_item: true,
        system_tray_control: false,
        label: label.to_owned(),
        rect,
        offscreen,
        kind: TrayHostKind::Xaml,
    }
}

#[test]
fn match_keys_normalize_and_drop_generic_or_duplicate_labels() {
    let keys = MatchKeys::new(&target(
        Some("  Steam\n  Online "),
        "Steam",
        r"C:\Program Files (x86)\Steam\steam.exe",
    ));
    assert_eq!(keys.tooltip.as_deref(), Some("steam online"));
    assert_eq!(keys.names, vec!["steam".to_owned()]);

    let generic = MatchKeys::new(&target(Some("ok"), "Go", r"C:\x\ab.exe"));
    assert!(generic.is_empty(), "short generic Latin labels never match");
}

#[test]
fn short_localized_tray_tooltip_matches_its_exact_label() {
    let keys = MatchKeys::new(&target(Some("微信"), "Weixin", r"C:\Apps\Weixin.exe"));
    assert_eq!(keys.rank(" 微信"), Some(MatchRank::Tooltip));
    assert_eq!(keys.rank("微"), None);
    assert_eq!(keys.rank("微信支付"), None);
    // A two-character CJK name is already app-specific (火绒, 迅雷, 微信),
    // so it matches as a name key too; ties are still rejected below.
    assert_eq!(
        MatchKeys::new(&target(None, "微信", "")).rank("微信"),
        Some(MatchRank::Name)
    );
    assert_eq!(
        select_unique_match(&[keys.rank("微信"), keys.rank("微信")]),
        None
    );
}

#[test]
fn rank_prefers_tooltip_then_name_then_word_prefix() {
    let keys = MatchKeys::new(&target(
        Some("Discord - 3 unread"),
        "Discord",
        r"C:\Users\u\AppData\Local\Discord\app-1.0\Discord.exe",
    ));
    assert_eq!(keys.rank("Discord - 3 unread"), Some(MatchRank::Tooltip));
    assert_eq!(keys.rank("DISCORD\r\n"), Some(MatchRank::Name));
    assert_eq!(keys.rank("Discord\nIdle"), Some(MatchRank::Name));
    assert_eq!(keys.rank("Discord: online"), Some(MatchRank::Prefix));
    // A longer word that merely starts with the key is a different app.
    assert_eq!(keys.rank("Discordia Sync"), None);
    assert_eq!(keys.rank("Speakers: 50%"), None);
    assert_eq!(keys.rank(""), None);
}

#[test]
fn rank_matches_cjk_two_char_names_and_whole_word_contains() {
    let huorong = MatchKeys::new(&target(None, "火绒", r"C:\Huorong\HipsTray.exe"));
    assert_eq!(huorong.rank("火绒安全软件"), Some(MatchRank::Prefix));
    assert_eq!(huorong.rank("运行中 - 火绒安全"), Some(MatchRank::Contains));

    let thunder = MatchKeys::new(&target(None, "迅雷", r"C:\Thunder\Thunder.exe"));
    assert_eq!(thunder.rank("迅雷12"), Some(MatchRank::Prefix));

    let powertoys = MatchKeys::new(&target(None, "PowerToys", r"C:\PowerToys\PowerToys.exe"));
    assert_eq!(
        powertoys.rank("Microsoft PowerToys"),
        Some(MatchRank::Contains)
    );
    assert_eq!(powertoys.rank("PowerToys 0.86"), Some(MatchRank::Prefix));
    // Substring inside a larger ASCII identifier must not match.
    assert_eq!(powertoys.rank("MyPowerToysClone"), None);

    let keepass = MatchKeys::new(&target(None, "KeePassXC", r"C:\KeePassXC\KeePassXC.exe"));
    assert_eq!(
        keepass.rank("Locked - KeePassXC"),
        Some(MatchRank::Contains)
    );

    // Ambiguous contains ties are still rejected so an unrelated icon is never clicked.
    assert_eq!(
        select_unique_match(&[Some(MatchRank::Contains), Some(MatchRank::Contains)]),
        None
    );
}

#[test]
fn unique_best_match_wins_and_ties_are_rejected() {
    use MatchRank::{Name, Prefix, Tooltip};
    assert_eq!(
        select_unique_match(&[None, Some(Prefix), Some(Name)]),
        Some(2)
    );
    assert_eq!(
        select_unique_match(&[Some(Tooltip), Some(Name), Some(Name)]),
        Some(0)
    );
    assert_eq!(select_unique_match(&[Some(Name), None, Some(Name)]), None);
    assert_eq!(select_unique_match(&[None, None]), None);
    assert_eq!(select_unique_match(&[]), None);
}

#[test]
fn preferred_button_picks_xaml_even_when_classic_toolbar_duplicates_the_label() {
    let keys = MatchKeys::new(&target(
        Some("Steam"),
        "Steam",
        r"C:\Program Files (x86)\Steam\steam.exe",
    ));
    let xaml_hidden = TrayButton {
        notification_item: true,
        system_tray_control: false,
        label: "Steam".to_owned(),
        rect: rect(0, 0, 0, 0),
        offscreen: true,
        kind: TrayHostKind::Xaml,
    };
    let classic_dup = TrayButton {
        notification_item: false,
        system_tray_control: false,
        label: "Steam".to_owned(),
        rect: rect(1700, 1040, 1732, 1080),
        offscreen: false,
        kind: TrayHostKind::Classic,
    };
    assert_eq!(
        select_preferred_button([&xaml_hidden, &classic_dup], &keys),
        Some(0)
    );
    // Falls back to Classic when no XAML button matches.
    assert_eq!(select_preferred_button([&classic_dup], &keys), Some(0));
    assert_eq!(
        select_preferred_button([&xaml_hidden, &xaml_hidden, &classic_dup], &keys),
        None,
        "ambiguous XAML matches must not fall through to a legacy duplicate"
    );
}

#[test]
fn registered_icons_match_localized_and_changing_labels_but_never_the_chevron() {
    let chevron = TrayButton {
        notification_item: false,
        system_tray_control: true,
        ..button("Show hidden icons", rect(0, 0, 48, 64), false)
    };
    let chat = button(" 微信", rect(48, 0, 104, 64), true);
    let traffic = button("↑460.7 KB/s", rect(104, 0, 160, 64), false);
    let buttons = [&chevron, &chat, &traffic];
    assert_eq!(registered_button(buttons.into_iter(), chat.rect), Some(1));
    assert_eq!(
        registered_button(buttons.into_iter(), traffic.rect),
        Some(2)
    );
    assert_eq!(registered_button(buttons.into_iter(), chevron.rect), None);
    assert_eq!(
        registered_button([&chat, &chat].into_iter(), chat.rect),
        None
    );
    assert_eq!(
        registered_button(buttons.into_iter(), rect(48, 0, 48, 0)),
        None
    );
}

#[test]
fn collapsed_registration_reveals_overflow_and_expanded_registration_picks_its_icon() {
    let chevron = TrayButton {
        notification_item: false,
        system_tray_control: true,
        ..button("顯示隱藏的圖示", rect(0, 100, 48, 148), false)
    };
    let empty = button("Disconnected", rect(0, 0, 0, 0), true);
    let collapsed = [&chevron, &empty];
    assert_eq!(registered_button(collapsed.into_iter(), chevron.rect), None);
    assert_eq!(
        overflow_button(collapsed.into_iter(), chevron.rect),
        Some(0)
    );
    assert_eq!(
        overflow_button(collapsed.into_iter(), rect(0, 100, 48, 147)),
        None
    );
    assert_eq!(
        overflow_button([&chevron, &chevron].into_iter(), chevron.rect),
        None
    );

    let icon = button("Disconnected", rect(0, 50, 48, 98), false);
    let expanded = [&chevron, &icon];
    assert_eq!(overflow_button(expanded.into_iter(), icon.rect), None);
    assert_eq!(registered_button(expanded.into_iter(), icon.rect), Some(1));
}

#[test]
fn temporary_overflow_retries_layout_miss_then_hides_once() {
    let mut attempts = 0;
    let mut hidden = false;
    let result = forward_in_overflow(
        true,
        || true,
        || {
            attempts += 1;
            if attempts == 1 {
                ExplorerTrayForward::NotFound
            } else {
                ExplorerTrayForward::ClickPosted
            }
        },
        || hidden = true,
    );
    assert_eq!(result, ExplorerTrayForward::ClickPosted);
    assert_eq!(attempts, 2);
    assert!(hidden);
}

#[test]
fn overflow_cleanup_respects_ownership_and_cancellation() {
    for (requested, still_visible, expected) in [
        (false, true, false),
        (true, false, false),
        (true, true, true),
    ] {
        let visible = std::cell::Cell::new(true);
        let mut hidden = false;
        let result = forward_in_overflow(
            requested,
            || visible.get(),
            || {
                visible.set(still_visible);
                ExplorerTrayForward::Unavailable
            },
            || hidden = true,
        );
        assert_eq!(result, ExplorerTrayForward::Unavailable);
        assert_eq!(hidden, expected);
    }
}

#[test]
fn native_mouse_coordinates_cover_the_virtual_desktop() {
    let desktop = rect(-1920, -100, 1920, 1080);
    for point in [
        POINT { x: -1920, y: -100 },
        POINT { x: -1, y: 0 },
        POINT { x: 1919, y: 1079 },
    ] {
        let (x, y) = absolute_mouse_position(point, desktop).unwrap();
        assert_eq!(desktop.left + x * 3840 / 65_536, point.x);
        assert_eq!(desktop.top + y * 1180 / 65_536, point.y);
    }
    assert!(absolute_mouse_position(POINT { x: 1921, y: 0 }, desktop).is_none());
}

#[test]
fn host_kinds_accept_only_their_own_tray_buttons() {
    assert!(TrayHostKind::Xaml.accepts_button("SystemTray.NormalButton"));
    // Taskbar app buttons share the XAML host but are never tray icons.
    assert!(!TrayHostKind::Xaml.accepts_button("Taskbar.TaskListButton"));
    assert!(!TrayHostKind::Xaml.accepts_button(""));
    assert!(TrayHostKind::Classic.accepts_button(""));
    assert!(!TrayHostKind::Classic.accepts_button("SystemTray.NormalButton"));
}

#[test]
fn hidden_or_empty_buttons_have_no_click_point() {
    let visible = button("Steam", rect(1700, 1040, 1732, 1080), false);
    assert_eq!(
        visible.visible_center().map(|p| (p.x, p.y)),
        Some((1716, 1060))
    );
    assert!(
        button("Steam", rect(1700, 1040, 1732, 1080), true)
            .visible_center()
            .is_none()
    );
    assert!(
        button("Steam", rect(0, 0, 0, 0), false)
            .visible_center()
            .is_none()
    );
    assert!(
        button("Steam", rect(10, 10, 5, 20), false)
            .visible_center()
            .is_none()
    );
}

#[test]
fn screen_points_convert_to_host_client_coordinates() {
    let host = rect(1600, 1032, 1800, 1080);
    let inside = screen_to_client(POINT { x: 1716, y: 1060 }, host).map(|p| (p.x, p.y));
    assert_eq!(inside, Some((116, 28)));
    assert!(screen_to_client(POINT { x: 1800, y: 1060 }, host).is_none());
    assert!(screen_to_client(POINT { x: 1599, y: 1060 }, host).is_none());
    // Secondary monitors left of the primary use negative screen coordinates.
    let left_host = rect(-400, 1032, -200, 1080);
    let local = screen_to_client(POINT { x: -300, y: 1040 }, left_host).map(|p| (p.x, p.y));
    assert_eq!(local, Some((100, 8)));
}

#[test]
fn client_lparam_packs_x_low_and_y_high() {
    assert_eq!(
        pack_client_lparam(POINT { x: 116, y: 28 }),
        (0x1C << 16) | 0x74
    );
    assert_eq!(pack_client_lparam(POINT { x: 0, y: 0 }), 0);
}

#[test]
fn forwarded_outcomes_suppress_the_caller_fallback() {
    assert!(ExplorerTrayForward::MenuRequested.is_forwarded());
    assert!(ExplorerTrayForward::ClickPosted.is_forwarded());
    assert!(ExplorerTrayForward::DispatchPending.is_forwarded());
    assert!(!ExplorerTrayForward::NotFound.is_forwarded());
    assert!(!ExplorerTrayForward::Unavailable.is_forwarded());
}

#[test]
fn timeout_gate_prevents_late_dispatch_from_competing_with_fallback() {
    let gate = AtomicU8::new(FORWARD_PENDING);
    assert!(!cancel_forward_or_detect_dispatch(&gate));
    assert!(!begin_forward_dispatch(&gate));

    let gate = AtomicU8::new(FORWARD_PENDING);
    assert!(begin_forward_dispatch(&gate));
    assert!(cancel_forward_or_detect_dispatch(&gate));
    assert!(ExplorerTrayForward::DispatchPending.is_forwarded());
}

#[test]
fn unmatchable_target_returns_without_touching_explorer() {
    let started = std::time::Instant::now();
    let outcome = forward_explorer_tray_context_menu(&target(None, "", ""));
    assert_eq!(outcome, ExplorerTrayForward::NotFound);
    assert!(started.elapsed() < FORWARD_TIMEOUT);
}

/// Read-only: lists what the UIA matcher would see on this desktop. Never
/// clicks or opens a menu.
#[test]
#[ignore = "live interactive Windows desktop diagnostic"]
fn live_explorer_tray_buttons_diagnostic() {
    let taskbar = find_explorer_taskbar();
    eprintln!(
        "explorer taskbar={:?} visible={:?}",
        taskbar.map(|(hwnd, pid)| (hwnd as usize, pid)),
        taskbar.map(|(hwnd, _)| is_visible(hwnd))
    );
    let Some(tray) = discover_explorer_tray() else {
        eprintln!("no visible Explorer tray host");
        return;
    };
    let _apartment = ComApartment::mta().unwrap();
    // SAFETY: COM is initialized on this test thread.
    let automation: IUIAutomation =
        unsafe { CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER) }.unwrap();
    let buttons = collect_buttons(&automation, &tray.hosts).unwrap_or_default();
    eprintln!(
        "explorer pid={} hosts={:?} toolbars={}",
        tray.pid,
        tray.hosts,
        tray.toolbars.len()
    );
    for (_, button) in &buttons {
        eprintln!(
            "  {:?} offscreen={} rect=({},{})-({},{}) label={:?}",
            button.kind,
            button.offscreen,
            button.rect.left,
            button.rect.top,
            button.rect.right,
            button.rect.bottom,
            button.label
        );
    }
}
