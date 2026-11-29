use super::*;

#[test]
fn update_dir_matches_the_reference_temp_folder() {
    assert_eq!(
        update_dir(),
        std::env::temp_dir().join("OpenTaskbar").join("update")
    );
    assert_ne!(
        update_dir(),
        opentaskbar_core::paths::shared_app_data_dir().join("update")
    );
}

#[test]
fn parses_newer_release_and_selects_arch_asset() {
    let json = r#"{
          "tag_name":"v0.4.1-stable",
          "html_url":"https://github.com/alztrk/opentaskbar/releases/tag/v0.4.1-stable",
          "assets":[
            {"name":"OpenTaskbar-x86.exe","browser_download_url":"https://x/86.exe","size":123,"digest":"sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"},
            {"name":"OpenTaskbar-x64.exe","browser_download_url":"https://x/64.exe","size":456,"digest":"sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"}
          ]
        }"#;
    let release = parse_release(json).unwrap();
    assert_eq!(release.version, "v0.4.1-stable");
    assert_eq!(release.tag, "v0.4.1-stable");
    let expected = if cfg!(target_arch = "x86_64") {
        "https://x/64.exe"
    } else {
        "https://x/86.exe"
    };
    assert_eq!(release.download_url.as_deref(), Some(expected));
}

#[test]
fn channel_upgrade_rules_and_legacy_compatibility() {
    let dev = Version::parse("v0.3.5-dev").unwrap();
    let dev2 = Version::parse("v0.3.5-dev.2").unwrap();
    let stable = Version::parse("v0.3.5-stable").unwrap();
    let legacy = Version::parse("v0.3.5").unwrap();
    let legacy_old = Version::parse("v0.3.4").unwrap();
    let next_dev = Version::parse("v0.3.6-dev").unwrap();
    let next_stable = Version::parse("v0.3.6-stable").unwrap();

    assert_eq!(stable, legacy);
    assert!(dev2.is_update_for(dev));
    assert!(stable.is_update_for(dev));
    assert!(stable.is_update_for(dev2));
    assert!(next_dev.is_update_for(dev));
    assert!(!legacy_old.is_update_for(dev));
    assert!(!dev.is_update_for(dev));

    // Stable installs never switch to dev prereleases, even for a higher base version.
    assert!(!dev.is_update_for(stable));
    assert!(!next_dev.is_update_for(stable));
    assert!(!legacy.is_update_for(stable));
    assert!(next_stable.is_update_for(stable));
    assert!(stable.is_update_for(legacy_old));
    assert!(is_newer_for("v0.3.5-stable", dev));
    assert!(!is_newer_for("v0.3.6-dev", stable));
}

#[test]
fn dev_release_list_skips_drafts_and_picks_highest_candidate() {
    let current_dev = Version::parse("v0.3.5-dev").unwrap();
    let list = r#"[
          {"tag_name":"v0.3.7-dev","draft":true,"prerelease":true},
          {"tag_name":"v0.3.5-dev","draft":false,"prerelease":true},
          {"tag_name":"v0.3.5-stable","draft":false,"prerelease":false,"html_url":"https://example.com/stable"},
          {"tag_name":"v0.3.6-dev","draft":false,"prerelease":true,"html_url":"https://example.com/dev"}
        ]"#;
    let release = parse_releases_list(list, current_dev).unwrap();
    assert_eq!(release.version, "v0.3.6-dev");

    // Same list when only v0.3.5-stable is newer than v0.3.5-dev.
    let graduate = r#"[
          {"tag_name":"v0.3.5-stable","draft":false,"prerelease":false},
          {"tag_name":"v0.3.5-dev","draft":false,"prerelease":true}
        ]"#;
    let grad_release = parse_releases_list(graduate, current_dev).unwrap();
    assert_eq!(grad_release.version, "v0.3.5-stable");

    // Stable install ignores dev entries even if passed a list.
    let current_stable = Version::parse("v0.3.5-stable").unwrap();
    assert!(parse_releases_list(list, current_stable).is_none());
}

#[test]
fn ignores_older_or_invalid_versions() {
    assert!(parse_release(r#"{"tag_name":"v0.1.0"}"#).is_none());
    assert!(parse_release(r#"{"tag_name":"v0.3.5-"}"#).is_none());
    assert!(parse_release(r#"{"tag_name":"nightly"}"#).is_none());
}

#[test]
fn rejects_invalid_digests_and_batch_values() {
    assert!(!valid_digest(Some("sha256:abc")));
    assert!(!valid_digest(None));
    assert!(valid_digest(Some(
        "sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
    )));
    assert_eq!(
        escape_batch("C:\\path\\100%\\app.exe").unwrap(),
        "C:\\path\\100%%\\app.exe"
    );
    assert!(escape_batch("bad\"quote").is_err());
}
