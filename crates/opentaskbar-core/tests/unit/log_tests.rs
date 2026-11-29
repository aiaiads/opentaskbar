use super::*;

#[test]
fn rust_log_rotation_uses_the_shared_backup_name() {
    let log = Path::new(r"C:\Users\Test\AppData\Local\OpenTaskbar\log.txt");
    assert_eq!(
        rotated_log_path(log),
        log.with_file_name(RUST_LOG_BACKUP_FILE_NAME)
    );
    // The alias and case differences resolve to the same backup name.
    let alias = log.with_file_name(crate::paths::LEGACY_RUST_LOG_FILE_NAME);
    assert_eq!(
        rotated_log_path(&alias),
        log.with_file_name(RUST_LOG_BACKUP_FILE_NAME)
    );
    // A relocated/custom log keeps its own name plus `.old`.
    let custom = Path::new(r"C:\Custom\app.log");
    assert_eq!(
        rotated_log_path(custom),
        Path::new(r"C:\Custom\app.log.old")
    );
}

#[test]
fn former_rust_only_log_is_migrated_to_the_shared_path_once() {
    let dir = std::env::temp_dir().join(format!(
        "ot-log-migration-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&dir).unwrap();
    let shared = dir.join(crate::paths::RUST_LOG_FILE_NAME);
    let former = dir.join(PRE_SHARED_LOG_FILE_NAME);
    fs::write(&former, b"diagnostics").unwrap();

    assert_eq!(migration_source(&shared), Some(former.clone()));
    fs::rename(migration_source(&shared).unwrap(), &shared).unwrap();
    assert!(!former.exists());
    assert_eq!(migration_source(&shared), None);

    // A custom path is never migrated.
    let custom = dir.join("custom.log");
    assert_eq!(migration_source(&custom), None);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn telemetry_sequence_never_starts_at_zero() {
    assert!(next_sequence() > 0);
    assert!(next_sequence() > 0);
}

#[test]
fn resolve_message_substitutes_indexed_arguments_and_falls_back_to_key() {
    assert_eq!(resolve_message("ErrorFile", &["C:\\x"]), "ErrorFile");
    assert_eq!(resolve_message("Error {0} {1}", &["a", "b"]), "Error a b");
    assert_eq!(resolve_message("", &[]), "");
}

#[test]
fn resolve_message_is_single_pass_like_i18n_t_fmt() {
    // Sequential `replace` calls would rewrite the `{1}` coming from argument 0.
    assert_eq!(resolve_message("{0} {1}", &["{1}", "b"]), "{1} b");
    // Multi-digit indices must not be parsed as index 1 followed by a literal '0'.
    let args: Vec<String> = (0..11).map(|i| format!("a{i}")).collect();
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    assert_eq!(resolve_message("{10} / {1}", &refs), "a10 / a1");
    assert_eq!(resolve_message("{0} {1}", &["{2}", "{3}"]), "{2} {3}");
}
