use super::*;

#[test]
fn tray_flyout_options_arm_external_native_menu_retention() {
    use crate::ui::flyout::FlyoutOptions;
    let default = FlyoutOptions::default();
    let tray = FlyoutOptions::tray();
    assert!(!default.retain_for_external_context_menu);
    assert!(tray.retain_for_external_context_menu);
    assert!(!tray.stays_open);
}

#[test]
fn version_name_prefers_description_then_product() {
    assert_eq!(
        select_version_name(|k| Some(k.to_owned())).as_deref(),
        Some("FileDescription")
    );
    assert_eq!(
        select_version_name(|k| Some(
            if k == "FileDescription" {
                " "
            } else {
                "VMware Tools"
            }
            .to_owned()
        ))
        .as_deref(),
        Some("VMware Tools")
    );
}

#[test]
fn missing_version_name_uses_capitalized_stem() {
    assert_eq!(select_version_name(|_| None), None);
    assert_eq!(friendly_name(r"Z:\missing\vmtoolsd.exe"), "Vmtoolsd");
    // Cached per path (case-insensitively) without changing the answer.
    assert_eq!(friendly_name(r"Z:\MISSING\VMTOOLSD.EXE"), "Vmtoolsd");
    assert_eq!(stem_name(""), "App");
}

fn icon(path: &str, name: &str, guid: Option<&str>) -> TrayIconInfo {
    TrayIconInfo {
        key: tray_host::pin_key(guid, Some(path), None),
        name: name.to_owned(),
        executable_path: path.to_owned(),
        guid: guid.map(str::to_owned),
        uid: None,
    }
}

fn window(path: &str, pid: u32, hwnd: usize) -> RunningWindow {
    RunningWindow {
        hwnd,
        pid,
        title: "Visible Window".to_owned(),
        exe_path: path.to_owned(),
        aumid: String::new(),
        is_foreground: false,
    }
}

#[test]
fn registry_icons_are_listed_even_when_the_app_has_a_visible_window() {
    let apps = merge_background_apps(
        vec![icon(r"C:\Apps\Tray.exe", "Tray App", None)],
        vec![window(r"C:\Apps\Tray.EXE", 4242, 99)],
    );
    assert_eq!(apps.len(), 1, "a visible window must not suppress the icon");
    assert_eq!(apps[0].name, "Tray App");
    assert_eq!(apps[0].exe_path, r"C:\Apps\Tray.exe");
    assert_eq!((apps[0].pid, apps[0].hwnd), (4242, 99));
}

#[test]
fn registry_icon_without_a_live_process_is_still_pinnable() {
    let apps = merge_background_apps(
        vec![icon(r"C:\Apps\Tray.exe", "Tray", Some("guid-key"))],
        vec![],
    );
    assert_eq!(apps.len(), 1);
    assert_eq!(apps[0].pid, 0);
    assert_eq!(apps[0].hwnd, 0);
    assert!(apps[0].key.is_some());
}

#[test]
fn window_fallback_skips_helper_executables() {
    let apps = merge_background_apps(
        vec![],
        vec![
            window(r"C:\Windows\System32\rundll32.exe", 1, 10),
            window(r"C:\Apps\Real.exe", 2, 20),
        ],
    );
    assert_eq!(apps.len(), 1);
    assert_eq!(apps[0].exe_path, r"C:\Apps\Real.exe");
    assert_eq!(apps[0].hwnd, 20);
}

#[test]
fn native_menu_commands_are_remapped_without_colliding_with_rows() {
    let entries = vec![
        MenuEntry::item(1, MenuIcon::Terminal, "Restore".to_owned()),
        MenuEntry::Separator,
        MenuEntry::item(0xF020, MenuIcon::Close, "Minimize".to_owned()),
    ];
    let (commands, items) = remap_native_menu_entries(entries);
    assert_eq!(
        commands,
        vec![
            (NATIVE_MENU_COMMAND_BASE, 1),
            (NATIVE_MENU_COMMAND_BASE + 2, 0xF020),
        ]
    );
    assert!(matches!(items[1], MenuEntry::Separator));
    let MenuEntry::Item { id, .. } = items[0] else {
        panic!("first native entry must stay selectable");
    };
    assert_eq!(id, NATIVE_MENU_COMMAND_BASE);
    assert!(id >= 5000);
    // Native command ids must never collide with a widget row id (100..).
    assert!(
        items
            .iter()
            .all(|entry| !matches!(entry, MenuEntry::Item { id: 1..=99, .. }))
    );
}
