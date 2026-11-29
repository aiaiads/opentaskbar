//! Synced LRC lyrics parser and opt-in LRCLIB LRU cache (N6).
//!
//! Zero-overhead when disabled:
//! - [`LyricsCache::poll_for_track`] returns `None` immediately with zero HTTP, disk, or heap
//!   allocations whenever `enabled == false` or `title` is empty.
//! - Keeps at most [`MAX_CACHED_TRACKS`] (8) tracks in memory (`< 32 KB` RAM) via LRU eviction.
//! - Persists fetched `.lrc` files under `%LOCALAPPDATA%\OpenTaskbar\Lyrics\<hash>.lrc`.
// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
// Legacy lint debt in this module; new code must satisfy the workspace lints.
#![allow(clippy::format_push_string)]

use std::collections::{HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::thread;

use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::platform::http::{HttpCfg, get_body};

/// Maximum number of parsed tracks kept in memory simultaneously.
pub const MAX_CACHED_TRACKS: usize = 8;

const MAX_LRCLIB_RESPONSE_BYTES: usize = 128 * 1024;
const MAX_DISK_LRC_BYTES: u64 = 128 * 1024;
const MAX_NEGATIVE_CACHE_KEYS: usize = 128;

/// One timestamped lyric line from an LRC document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LyricLine {
    pub time_ms: u64,
    pub text: String,
}

/// Parsed, time-sorted synced lyrics for a single track.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncedLyrics {
    pub track_key: String,
    pub lines: Vec<LyricLine>,
}

impl SyncedLyrics {
    /// Parses an LRC string into a sorted [`SyncedLyrics`] value.
    #[must_use]
    pub fn from_lrc(track_key: impl Into<String>, lrc: &str) -> Self {
        Self {
            track_key: track_key.into(),
            lines: Self::parse_lrc(lrc),
        }
    }

    /// Parses standard and extended LRC timestamps (`[mm:ss.xx]`, `[mm:ss.xxx]`, multi-timestamp
    /// lines `[00:12.00][01:12.00] Chorus`), trims empty/metadata lines, and sorts by `time_ms`.
    #[must_use]
    pub fn parse_lrc(lrc: &str) -> Vec<LyricLine> {
        parse_lrc(lrc)
    }

    /// Binary-search lookup (`O(log N)`) returning `(index, line)` active at `pos_ms`.
    #[must_use]
    pub fn line_at(&self, pos_ms: u64) -> Option<(usize, &LyricLine)> {
        let idx = self.lines.partition_point(|line| line.time_ms <= pos_ms);
        if idx == 0 {
            None
        } else {
            let active = idx - 1;
            Some((active, &self.lines[active]))
        }
    }

    /// Returns a slice window `(index, line, is_current)` around the lyric active at `pos_ms`,
    /// suitable for displaying clickable seekable lines in an expanded Media panel or flyout.
    #[must_use]
    pub fn window_around(
        &self,
        pos_ms: u64,
        before: usize,
        after: usize,
    ) -> Vec<(usize, &LyricLine, bool)> {
        if self.lines.is_empty() {
            return Vec::new();
        }
        if let Some((cur, _)) = self.line_at(pos_ms) {
            let start = cur.saturating_sub(before);
            let end = cur
                .saturating_add(after)
                .saturating_add(1)
                .min(self.lines.len());
            (start..end)
                .map(|i| (i, &self.lines[i], i == cur))
                .collect()
        } else {
            let end = after.saturating_add(1).min(self.lines.len());
            (0..end).map(|i| (i, &self.lines[i], false)).collect()
        }
    }
}

/// Parses an LRC document into sorted [`LyricLine`] entries.
#[must_use]
pub fn parse_lrc(lrc: &str) -> Vec<LyricLine> {
    let mut lines = Vec::new();
    for raw_line in lrc.lines() {
        let mut rest = raw_line.trim();
        if rest.is_empty() {
            continue;
        }
        let mut timestamps = Vec::new();
        while rest.starts_with('[') {
            let Some(close) = rest.find(']') else {
                break;
            };
            let tag = &rest[1..close];
            if let Some(ms) = parse_lrc_timestamp(tag) {
                timestamps.push(ms);
                rest = rest[close + 1..].trim_start();
            } else {
                // Metadata tag such as [ar:Artist], [ti:Title], [offset:0] -> skip whole tag.
                rest = rest[close + 1..].trim_start();
            }
        }
        let text = rest.trim();
        if timestamps.is_empty() || text.is_empty() {
            continue;
        }
        for time_ms in timestamps {
            lines.push(LyricLine {
                time_ms,
                text: text.to_owned(),
            });
        }
    }
    lines.sort_by_key(|line| line.time_ms);
    lines
}

fn parse_lrc_timestamp(tag: &str) -> Option<u64> {
    let (mins_str, sec_part) = tag.trim().split_once(':')?;
    if mins_str.is_empty() || !mins_str.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let mins = mins_str.parse::<u64>().ok()?;
    let (secs_str, frac_ms) = if let Some((s, frac)) = sec_part.split_once('.') {
        (s, parse_fraction_ms(frac)?)
    } else if let Some((s, frac)) = sec_part.split_once(':') {
        (s, parse_fraction_ms(frac)?)
    } else {
        (sec_part, 0)
    };
    if secs_str.is_empty() || !secs_str.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let secs = secs_str.parse::<u64>().ok()?;
    if secs >= 60 {
        return None;
    }
    mins.checked_mul(60_000)?
        .checked_add(secs.checked_mul(1000)?)?
        .checked_add(frac_ms)
}

fn parse_fraction_ms(frac: &str) -> Option<u64> {
    if frac.is_empty() || frac.len() > 3 || !frac.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let raw = frac.parse::<u64>().ok()?;
    let ms = match frac.len() {
        1 => raw * 100,
        2 => raw * 10,
        _ => raw,
    };
    Some(ms)
}

enum FetchResult {
    Found(SyncedLyrics),
    Miss(String),
}

/// Bounded 8-track LRU cache with local `.lrc` disk cache and opt-in non-blocking LRCLIB lookup.
pub struct LyricsCache {
    entries: VecDeque<SyncedLyrics>,
    negative_misses: HashSet<String>,
    in_flight: Option<(String, Receiver<FetchResult>)>,
}

impl Default for LyricsCache {
    fn default() -> Self {
        Self::new()
    }
}

impl LyricsCache {
    #[must_use]
    pub fn new() -> Self {
        Self {
            entries: VecDeque::with_capacity(MAX_CACHED_TRACKS),
            negative_misses: HashSet::new(),
            in_flight: None,
        }
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    #[must_use]
    pub fn contains(&self, track_key: &str) -> bool {
        self.entries.iter().any(|e| e.track_key == track_key)
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.negative_misses.clear();
        self.in_flight = None;
    }

    /// Inserts `lyrics` at the MRU front, evicting the oldest entry if [`MAX_CACHED_TRACKS`] is reached.
    pub fn insert(&mut self, lyrics: SyncedLyrics) {
        if let Some(pos) = self
            .entries
            .iter()
            .position(|e| e.track_key == lyrics.track_key)
        {
            self.entries.remove(pos);
        } else if self.entries.len() >= MAX_CACHED_TRACKS {
            self.entries.pop_back();
        }
        self.entries.push_front(lyrics);
    }

    /// Non-blocking lyrics lookup:
    /// 1. Returns `None` immediately (0 HTTP, 0 disk, 0 allocations) when `!enabled` or `title` is empty.
    /// 2. Checks in-memory 8-track LRU cache.
    /// 3. Checks `%LOCALAPPDATA%\OpenTaskbar\Lyrics\<hash>.lrc`.
    /// 4. Spawns at most 1 background WinHTTP GET to `lrclib.net` (`<= 128 KB` response cap).
    pub fn poll_for_track(
        &mut self,
        enabled: bool,
        title: &str,
        artist: &str,
        duration_secs: Option<u64>,
    ) -> Option<&SyncedLyrics> {
        if !enabled || title.trim().is_empty() {
            return None;
        }
        self.drain_in_flight();

        let key = track_key(title, artist);
        if self.promote_if_present(&key) {
            return self.entries.front();
        }
        if self.negative_misses.contains(&key) {
            return None;
        }

        if let Some(disk_lyrics) = load_from_disk_cache(&key) {
            self.insert(disk_lyrics);
            return self.entries.front();
        }

        if self.in_flight.is_none() {
            self.spawn_lrclib_fetch(
                key,
                title.trim().to_owned(),
                artist.trim().to_owned(),
                duration_secs,
            );
        }
        None
    }

    fn promote_if_present(&mut self, key: &str) -> bool {
        let Some(pos) = self.entries.iter().position(|e| e.track_key == key) else {
            return false;
        };
        if pos > 0
            && let Some(item) = self.entries.remove(pos)
        {
            self.entries.push_front(item);
        }
        true
    }

    fn record_miss(&mut self, key: String) {
        if self.negative_misses.len() >= MAX_NEGATIVE_CACHE_KEYS {
            self.negative_misses.clear();
        }
        self.negative_misses.insert(key);
    }

    fn drain_in_flight(&mut self) {
        let Some((_key, rx)) = &self.in_flight else {
            return;
        };
        match rx.try_recv() {
            Ok(FetchResult::Found(lyrics)) => {
                self.in_flight = None;
                self.insert(lyrics);
            }
            Ok(FetchResult::Miss(miss_key)) => {
                self.in_flight = None;
                self.record_miss(miss_key);
            }
            Err(mpsc::TryRecvError::Empty) => {}
            Err(mpsc::TryRecvError::Disconnected) => {
                if let Some((miss_key, _)) = self.in_flight.take() {
                    self.record_miss(miss_key);
                }
            }
        }
    }

    fn spawn_lrclib_fetch(
        &mut self,
        key: String,
        title: String,
        artist: String,
        duration_secs: Option<u64>,
    ) {
        let (tx, rx) = mpsc::sync_channel::<FetchResult>(1);
        let key_for_thread = key.clone();
        if thread::Builder::new()
            .name("lyrics-lrclib".to_owned())
            .spawn(move || {
                let outcome =
                    match fetch_lrclib_synced(&key_for_thread, &title, &artist, duration_secs) {
                        Some(lyrics) => {
                            save_to_disk_cache(&lyrics);
                            FetchResult::Found(lyrics)
                        }
                        None => FetchResult::Miss(key_for_thread),
                    };
                let _ = tx.send(outcome);
            })
            .is_ok()
        {
            self.in_flight = Some((key, rx));
        } else {
            self.record_miss(key);
        }
    }
}

/// Canonical normalized cache key for `(title, artist)`.
#[must_use]
pub fn track_key(title: &str, artist: &str) -> String {
    format!(
        "{}\u{1f}{}",
        artist.trim().to_ascii_lowercase(),
        title.trim().to_ascii_lowercase()
    )
}

fn lyrics_cache_dir() -> PathBuf {
    opentaskbar_core::paths::shared_app_data_dir().join("Lyrics")
}

fn disk_cache_path(key: &str) -> PathBuf {
    let digest = Sha256::digest(key.as_bytes());
    let mut hex = String::with_capacity(32);
    for byte in &digest[..16] {
        use std::fmt::Write;
        let _ = write!(hex, "{byte:02x}");
    }
    lyrics_cache_dir().join(format!("{hex}.lrc"))
}

fn load_from_disk_cache(key: &str) -> Option<SyncedLyrics> {
    let path = disk_cache_path(key);
    let meta = std::fs::metadata(&path).ok()?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_DISK_LRC_BYTES {
        return None;
    }
    let raw = std::fs::read_to_string(&path).ok()?;
    let lines = parse_lrc(&raw);
    (!lines.is_empty()).then(|| SyncedLyrics {
        track_key: key.to_owned(),
        lines,
    })
}

fn save_to_disk_cache(lyrics: &SyncedLyrics) {
    let dir = lyrics_cache_dir();
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let path = disk_cache_path(&lyrics.track_key);
    let mut content = String::new();
    for line in &lyrics.lines {
        let total_secs = line.time_ms / 1000;
        let mins = total_secs / 60;
        let secs = total_secs % 60;
        let ms = line.time_ms % 1000;
        use std::fmt::Write;
        let _ = writeln!(content, "[{mins:02}:{secs:02}.{ms:03}] {}", line.text);
    }
    let _ = std::fs::write(path, content);
}

fn fetch_lrclib_synced(
    key: &str,
    title: &str,
    artist: &str,
    duration_secs: Option<u64>,
) -> Option<SyncedLyrics> {
    let mut url = format!(
        "https://lrclib.net/api/get?track_name={}&artist_name={}",
        percent_encode(title),
        percent_encode(artist),
    );
    if let Some(dur) = duration_secs.filter(|d| *d > 0) {
        url.push_str(&format!("&duration={dur}"));
    }

    let mut cfg = HttpCfg::new("OpenTaskbar");
    cfg.timeouts = [4_000, 4_000, 5_000, 6_000];
    cfg.max_response_bytes = Some(MAX_LRCLIB_RESPONSE_BYTES);
    cfg.headers
        .push(("Accept".to_owned(), "application/json".to_owned()));

    let (status, body) = get_body(&cfg, &url)?;
    if status != 200 || body.is_empty() || body.len() > MAX_LRCLIB_RESPONSE_BYTES {
        return None;
    }
    let json: Value = serde_json::from_slice(&body).ok()?;
    let synced_lrc = json.get("syncedLyrics").and_then(Value::as_str)?;
    let lines = parse_lrc(synced_lrc);
    (!lines.is_empty()).then(|| SyncedLyrics {
        track_key: key.to_owned(),
        lines,
    })
}

fn percent_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char);
            }
            b' ' => out.push_str("%20"),
            b => {
                use std::fmt::Write;
                let _ = write!(out, "%{b:02X}");
            }
        }
    }
    out
}

#[cfg(test)]
#[path = "../../tests/unit/widgets/lyrics_tests.rs"]
mod tests;
