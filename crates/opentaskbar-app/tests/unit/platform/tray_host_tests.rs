use super::*;

const GUID: &str = "6D2B4F40-1234-4ABC-9DEF-0123456789AB";

#[test]
fn pin_key_prefers_canonical_guid() {
    let key = pin_key(
        Some(&format!("{{{GUID}}}")),
        Some(r"C:\Apps\Tray.EXE"),
        Some(7),
    );
    assert_eq!(key, "guid:6d2b4f40-1234-4abc-9def-0123456789ab");
}

#[test]
fn pin_key_falls_back_to_lowercase_path() {
    assert_eq!(
        pin_key(None, Some(r"C:\Apps\Tray.EXE"), Some(7)),
        r"path:c:\apps\tray.exe"
    );
    assert_eq!(pin_key(None, None, None), "");
    assert_eq!(
        pin_key(Some("not-a-guid"), Some("  X:\\A.EXE "), None),
        "path:x:\\a.exe"
    );
}

#[test]
fn matches_pin_supports_guid_path_and_legacy_uid() {
    let info = TrayIconInfo {
        key: pin_key(Some(GUID), Some(r"C:\Apps\Tray.exe"), Some(7)),
        name: "Tray".to_owned(),
        executable_path: r"C:\Apps\Tray.exe".to_owned(),
        guid: Some(GUID.to_lowercase()),
        uid: Some(7),
        is_promoted: false,
    };
    assert!(matches_pin(
        &info,
        "guid:6d2b4f40-1234-4abc-9def-0123456789ab"
    ));
    assert!(matches_pin(&info, r"path:c:\apps\tray.exe"));
    assert!(matches_pin(
        &info,
        "GUID:6D2B4F40-1234-4ABC-9DEF-0123456789AB"
    ));
    assert!(matches_pin(&info, r"path:c:\apps\tray.exe|7"));
    assert!(matches_pin(&info, r"path:c:\apps\tray.exe|*"));
    assert!(!matches_pin(&info, r"path:c:\apps\other.exe"));
    assert!(!matches_pin(&info, r"path:c:\apps\tray.exe|8"));
    assert!(!matches_pin(&info, "  "));
}

#[test]
fn path_only_icon_does_not_match_guid_key() {
    let info = TrayIconInfo {
        key: pin_key(None, Some(r"C:\Apps\Tray.exe"), None),
        name: "Tray".to_owned(),
        executable_path: r"C:\Apps\Tray.exe".to_owned(),
        guid: None,
        uid: None,
        is_promoted: false,
    };
    assert!(matches_pin(&info, r"path:c:\apps\tray.exe"));
    assert!(!matches_pin(
        &info,
        "guid:6d2b4f40-1234-4abc-9def-0123456789ab"
    ));
}

#[test]
fn normalize_guid_rejects_junk() {
    assert!(normalize_guid("1234").is_none());
    assert!(normalize_guid("zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz").is_none());
    assert!(normalize_guid(GUID).is_some());
}

#[test]
fn clean_title_takes_first_line_and_removes_bidi_marks() {
    let title = clean_title(
        Some("\u{202a} My App \u{202c}\r\nsecond line"),
        r"C:\Apps\fallback.exe",
    );
    assert_eq!(title, "My App");
    assert_eq!(
        clean_title(Some(" \n "), r"C:\Apps\fallback.exe"),
        "fallback"
    );
}

#[test]
fn expand_env_keeps_unknown_variables() {
    assert_eq!(expand_env(r"C:\Apps\Tool.exe"), r"C:\Apps\Tool.exe");
    assert_eq!(
        expand_env(r"%OT_TEST_UNKNOWN_12345%\x"),
        r"%OT_TEST_UNKNOWN_12345%\x"
    );
}

#[test]
fn resolve_path_handles_known_folders_and_unresolved_guids() {
    let mut folders = HashMap::new();
    folders.insert(
        "{aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee}".to_owned(),
        r"C:\Users\Me\AppData".to_owned(),
    );
    assert_eq!(
        resolve_path(
            r"{AAAAAAAA-BBBB-CCCC-DDDD-EEEEEEEEEEEE}\Local\app.exe",
            &folders
        ),
        r"C:\Users\Me\AppData\Local\app.exe"
    );
    assert_eq!(
        resolve_path(r"{11111111-2222-3333-4444-555555555555}\x.exe", &folders),
        ""
    );
}

#[test]
fn canonical_pin_key_unifies_raw_paths_and_legacy_keys() {
    let expected = r"path:c:\apps\tray.exe";
    assert_eq!(canonical_pin_key(r"C:\Apps\Tray.EXE"), expected);
    assert_eq!(canonical_pin_key(r"path:C:\Apps\Tray.exe"), expected);
    assert_eq!(canonical_pin_key(r"path:c:\apps\tray.exe|7"), expected);
    assert_eq!(canonical_pin_key(r"path:c:\apps\tray.exe|*"), expected);
    assert_eq!(
        canonical_pin_key(&format!("uid:7|{{{GUID}}}")),
        format!("guid:{}", GUID.to_lowercase())
    );
    assert_eq!(canonical_pin_key("  "), "");
}

#[test]
fn new_raw_path_pin_resolves_to_its_hosted_icon() {
    let info = TrayIconInfo {
        key: pin_key(Some(GUID), Some(r"C:\Apps\Tray.exe"), Some(9)),
        name: "Tray".to_owned(),
        executable_path: r"C:\Apps\Tray.exe".to_owned(),
        guid: Some(GUID.to_lowercase()),
        uid: Some(9),
        is_promoted: true,
    };
    // Raw paths are what DockSettings stores for new pins.
    assert!(matches_pin(&info, r"C:\Apps\Tray.EXE"));
    assert!(pin_key_matches_path(
        r"C:\Apps\Tray.exe",
        r"c:\apps\TRAY.exe"
    ));
    assert!(pin_keys_equal(
        r"path:c:\apps\tray.exe|9",
        r"C:\Apps\Tray.exe"
    ));
    assert!(!matches_pin(&info, r"C:\Apps\Other.exe"));
}

#[test]
fn registry_icon_record_keeps_system32_apps_but_drops_helpers() {
    let folders = HashMap::new();
    let record = registry_icon_record(
        Some(r"C:\Windows\System32\SecurityHealthSystray.exe"),
        Some("Windows Security"),
        Some(GUID),
        Some(3),
        true,
        &folders,
    )
    .expect("System32 tray icons are legitimate");
    assert_eq!(record.name, "Windows Security");
    assert_eq!(record.key, format!("guid:{}", GUID.to_lowercase()));
    assert!(record.is_promoted);

    let unpromoted = registry_icon_record(
        Some(r"C:\Apps\Discord.exe"),
        Some("Discord"),
        None,
        None,
        false,
        &folders,
    )
    .expect("normal tray app");
    assert!(!unpromoted.is_promoted);

    for helper in [
        r"C:\Windows\explorer.exe",
        r"C:\Windows\System32\rundll32.exe",
        r"C:\Apps\OpenTaskBar.exe",
        r"C:\Windows\SystemApps\Microsoft.Windows.Cortana_cw5n1h2txyewy\SearchHost.exe",
    ] {
        assert!(registry_icon_record(Some(helper), None, None, None, false, &folders).is_none());
    }
    assert!(registry_icon_record(None, None, None, None, false, &folders).is_none());
    assert!(
        registry_icon_record(
            Some(r"{11111111-2222-3333-4444-555555555555}\app.exe"),
            None,
            None,
            None,
            false,
            &folders
        )
        .is_none()
    );
}

#[test]
fn legacy_uid_mismatch_does_not_match_icon() {
    let info = TrayIconInfo {
        key: pin_key(None, Some(r"C:\Apps\Tray.exe"), Some(7)),
        name: "Tray".to_owned(),
        executable_path: r"C:\Apps\Tray.exe".to_owned(),
        guid: None,
        uid: Some(7),
        is_promoted: false,
    };
    assert!(matches_pin(&info, r"path:c:\apps\tray.exe|*"));
    assert!(!matches_pin(&info, r"path:c:\apps\tray.exe|8"));
}
