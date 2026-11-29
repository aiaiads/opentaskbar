//! Source-inspection guard tests for the modularized trees.
//!
//! Several unit tests read source text via `concat!(include_str!(...))`. When
//! a new module file is added, those lists must grow too; otherwise the guard
//! silently stops seeing part of the production code. These tests keep the
//! lists in sync with the actual module directories.

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};

    use crate::repo_root;

    fn rust_files(dir: &Path) -> Vec<PathBuf> {
        let mut files = Vec::new();
        let Ok(entries) = fs::read_dir(dir) else {
            return files;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                files.extend(rust_files(&path));
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                files.push(path);
            }
        }
        files.sort();
        files
    }

    fn assert_concat_covers(test_rel: &str, source_dir_rel: &str, prefix: &str, recursive: bool) {
        let root = repo_root();
        let test_text = fs::read_to_string(root.join(test_rel))
            .unwrap_or_else(|error| panic!("cannot read {test_rel}: {error}"));
        let source_dir = root.join(source_dir_rel);
        let files = if recursive {
            rust_files(&source_dir)
        } else {
            let mut files = Vec::new();
            for entry in fs::read_dir(&source_dir).expect("module directory") {
                let path = entry.expect("directory entry").path();
                if path.extension().is_some_and(|ext| ext == "rs") {
                    files.push(path);
                }
            }
            files.sort();
            files
        };
        assert!(
            !files.is_empty(),
            "module directory {source_dir_rel} has no Rust files"
        );
        for file in files {
            let relative = file
                .strip_prefix(&source_dir)
                .expect("file lives under source_dir");
            let needle = format!("{prefix}{}", relative.to_string_lossy().replace('\\', "/"));
            assert!(
                test_text.contains(&needle),
                "{test_rel} is missing include_str!(\"{needle}\"); update the concat! list"
            );
        }
    }

    #[test]
    fn settings_concat_lists_cover_every_settings_module() {
        assert_concat_covers(
            "crates/opentaskbar-app/tests/unit/ui/settings_tests.rs",
            "crates/opentaskbar-app/src/ui/settings",
            "../../../src/ui/settings/",
            true,
        );
        assert_concat_covers(
            "crates/opentaskbar-app/tests/unit/verification_suite.rs",
            "crates/opentaskbar-app/src/ui/settings",
            "../../src/ui/settings/",
            true,
        );
    }

    #[test]
    fn dock_concat_lists_cover_every_dock_module() {
        assert_concat_covers(
            "crates/opentaskbar-app/tests/unit/dock/mod_tests.rs",
            "crates/opentaskbar-app/src/dock",
            "../../../src/dock/",
            true,
        );
        assert_concat_covers(
            "crates/opentaskbar-app/tests/unit/dock/dynamic_island_tests.rs",
            "crates/opentaskbar-app/src/dock/dynamic_island",
            "../../../src/dock/dynamic_island/",
            false,
        );
    }

    #[test]
    fn flyout_concat_lists_cover_every_flyout_module() {
        assert_concat_covers(
            "crates/opentaskbar-app/tests/unit/ui/flyout_tests.rs",
            "crates/opentaskbar-app/src/ui/flyout",
            "../../../src/ui/flyout/",
            true,
        );
    }
}
