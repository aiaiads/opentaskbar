//! 100% offline Quick Notes / Scratchpad storage under `%LOCALAPPDATA%\OpenTaskbar\quick_notes.json`.
//!
//! Uses atomic temp-file + rename writes, bounded to 32 notes of up to 500 Unicode characters each.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// Maximum number of saved quick notes kept on disk.
pub const MAX_QUICK_NOTES: usize = 32;
/// Maximum Unicode scalar characters per quick note.
pub const MAX_QUICK_NOTE_CHARS: usize = 500;
/// Maximum file size read from disk (prevents unbounded allocations from corrupted files).
const MAX_QUICK_NOTES_FILE_BYTES: u64 = 128 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuickNote {
    pub id: u64,
    pub text: String,
    #[serde(default)]
    pub created_unix: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct QuickNotesDocument {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    next_id: u64,
    #[serde(default)]
    notes: Vec<QuickNote>,
}

/// Bounded in-memory store backed by an atomic JSON file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct QuickNotesStore {
    next_id: u64,
    notes: Vec<QuickNote>,
}

impl QuickNotesStore {
    #[must_use]
    pub fn notes(&self) -> &[QuickNote] {
        &self.notes
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.notes.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.notes.is_empty()
    }

    /// Sanitizes and appends a new note, enforcing `MAX_QUICK_NOTE_CHARS` and `MAX_QUICK_NOTES`.
    /// Returns `Some(note_id)` when added, or `None` for empty/whitespace-only input.
    pub fn add_note(&mut self, raw: &str) -> Option<u64> {
        let sanitized = sanitize_note_text(raw)?;
        let id = self.next_id.max(1);
        self.next_id = id.saturating_add(1);
        let created_unix = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        self.notes.push(QuickNote {
            id,
            text: sanitized,
            created_unix,
        });
        self.enforce_bounds();
        Some(id)
    }

    /// Removes the most recently added note. Returns `true` if a note was removed.
    pub fn delete_last(&mut self) -> bool {
        self.notes.pop().is_some()
    }

    /// Removes all saved notes. Returns `true` if any notes were cleared.
    pub fn clear(&mut self) -> bool {
        if self.notes.is_empty() {
            return false;
        }
        self.notes.clear();
        true
    }

    /// Loads notes from `path`, gracefully falling back to an empty store on missing or invalid files.
    #[must_use]
    pub fn load_from(path: &Path) -> Self {
        let Ok(meta) = fs::metadata(path) else {
            return Self::default();
        };
        if meta.len() > MAX_QUICK_NOTES_FILE_BYTES {
            return Self::default();
        }
        let Ok(raw) = fs::read_to_string(path) else {
            return Self::default();
        };
        let Ok(doc) = serde_json::from_str::<QuickNotesDocument>(&raw) else {
            return Self::default();
        };
        let mut store = Self {
            next_id: doc.next_id,
            notes: doc
                .notes
                .into_iter()
                .filter_map(|mut note| {
                    note.text = sanitize_note_text(&note.text)?;
                    Some(note)
                })
                .collect(),
        };
        store.enforce_bounds();
        let max_existing = store.notes.iter().map(|n| n.id).max().unwrap_or(0);
        if store.next_id <= max_existing {
            store.next_id = max_existing.saturating_add(1);
        }
        store
    }

    /// Atomically saves notes to `path` using a sibling temp file + rename.
    pub fn save_to(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let doc = QuickNotesDocument {
            version: 1,
            next_id: self.next_id,
            notes: self.notes.clone(),
        };
        let payload = serde_json::to_vec_pretty(&doc)
            .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))?;

        let tmp_name = format!(
            "{}.tmp.{}",
            path.file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("quick_notes.json"),
            std::process::id()
        );
        let tmp_path = path.with_file_name(tmp_name);
        {
            let mut file = fs::File::create(&tmp_path)?;
            file.write_all(&payload)?;
            file.sync_all()?;
        }
        if let Err(err) = fs::rename(&tmp_path, path) {
            let _ = fs::remove_file(&tmp_path);
            return Err(err);
        }
        Ok(())
    }

    fn enforce_bounds(&mut self) {
        if self.notes.len() > MAX_QUICK_NOTES {
            let overflow = self.notes.len() - MAX_QUICK_NOTES;
            self.notes.drain(..overflow);
        }
    }
}

/// Trims whitespace, collapses control characters (except spaces) into single spaces,
/// and truncates cleanly on a Unicode character boundary at [`MAX_QUICK_NOTE_CHARS`].
#[must_use]
pub fn sanitize_note_text(raw: &str) -> Option<String> {
    let cleaned: String = raw
        .trim()
        .chars()
        .filter(|&c| !c.is_control() || c == '\n' || c == '\t')
        .map(|c| if c == '\n' || c == '\t' { ' ' } else { c })
        .take(MAX_QUICK_NOTE_CHARS)
        .collect();
    let trimmed = cleaned.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

/// Default on-disk location: `%LOCALAPPDATA%\OpenTaskbar\quick_notes.json`.
#[must_use]
pub fn quick_notes_path() -> PathBuf {
    if let Ok(local) = std::env::var("LOCALAPPDATA")
        && !local.trim().is_empty()
    {
        return PathBuf::from(local)
            .join("OpenTaskbar")
            .join("quick_notes.json");
    }
    opentaskbar_core::settings::settings_path()
        .parent()
        .map_or_else(
            || PathBuf::from("quick_notes.json"),
            |dir| dir.join("quick_notes.json"),
        )
}
