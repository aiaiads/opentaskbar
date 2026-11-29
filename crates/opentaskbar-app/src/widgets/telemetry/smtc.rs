// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
// Legacy lint debt in this module; new code must satisfy the workspace lints.
#![allow(clippy::map_unwrap_or, clippy::redundant_closure_for_method_calls)]
use crate::widgets::telemetry::*;

pub const PKEY_DEVICE_FRIENDLY_NAME: PROPERTYKEY = PROPERTYKEY {
    fmtid: windows::core::GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0),
    pid: 14,
};

/// Live Windows SMTC (System Media Transport Controls) session snapshot.
#[derive(Clone, Debug, Default)]
pub struct MediaSessionSnapshot {
    pub title: String,
    pub artist: String,
    /// SMTC `SourceAppUserModelId`; used by `media_ext::librewolf_timeline` to gate the UIA scan.
    pub source_app_id: String,
    pub playing: bool,
    pub position_secs: u64,
    pub duration_secs: u64,
    /// Raw SMTC `LastUpdatedTime.UniversalTime` (100ns ticks since 1601-01-01 UTC), or `None`
    /// for unstamped providers and UIA live readouts.
    pub timeline_updated_100ns: Option<i64>,
    /// Monotonic instant corresponding to `timeline_updated_100ns`, preserved across repeated
    /// polls of an unchanged SMTC timeline so `MediaTimeline` does not rewind on every refresh.
    pub timeline_updated_at: Option<Instant>,
    /// Decoded, downsampled (<= `widget_icons::ARTWORK_MAX_EDGE`) artwork shared by every
    /// consumer; cloning the snapshot only bumps the `Arc` refcount.
    pub cover_pixels: Option<Arc<(u32, u32, Vec<u8>)>>,
    /// Monotonic revision bumped whenever `cover_pixels` is replaced or cleared, so consumers can
    /// cheaply detect "same artwork" without comparing pixels.
    pub artwork_revision: u64,
    pub fetched_at: Option<Instant>,
    pub in_flight: bool,
    /// Consecutive polls that found no SMTC session. Drives the exponential poll backoff
    /// (3 s -> 10 s -> 30 s); reset to 0 by any live session or a forced refresh.
    pub(crate) empty_poll_streak: u32,
    pub(crate) artwork: ArtworkState,
    pub(crate) refresh_generation: u64,
}

pub type SmtcCoverPixels = Arc<(u32, u32, Vec<u8>)>;
pub type SmtcSession = windows::Media::Control::GlobalSystemMediaTransportControlsSession;

pub const ARTWORK_RECHECK_INTERVAL: Duration = Duration::from_secs(30);
pub const ARTWORK_MISSING_RETRY: Duration = Duration::from_secs(3);

#[derive(Clone, Debug, Default)]
pub struct ArtworkState {
    pub(crate) session: Option<Arc<SmtcSession>>,
    pub(crate) checked_at: Option<Instant>,
    pub(crate) thumbnail_hash: Option<u64>,
}

pub fn now_filetime_100ns() -> Option<i64> {
    const UNIX_EPOCH_FILETIME_100NS: i64 = 116_444_736_000_000_000;
    let since_unix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?;
    let ticks = i64::try_from(since_unix.as_nanos() / 100).ok()?;
    UNIX_EPOCH_FILETIME_100NS.checked_add(ticks)
}

pub fn smtc_updated_instant(
    last_updated_100ns: Option<i64>,
    now_ft_100ns: i64,
    now_mono: Instant,
) -> Option<Instant> {
    let ticks = last_updated_100ns.filter(|&t| t > 0)?;
    let age_100ns = now_ft_100ns.checked_sub(ticks)?;
    if age_100ns < 0 {
        return None;
    }
    let age_nanos = (age_100ns as u64).checked_mul(100)?;
    now_mono.checked_sub(Duration::from_nanos(age_nanos))
}

impl MediaSessionSnapshot {
    pub(crate) fn apply_artwork(&mut self, cover: Option<SmtcCoverPixels>, state: ArtworkState) {
        let same_pixels = match (&self.cover_pixels, &cover) {
            (None, None) => true,
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            _ => false,
        };
        if !same_pixels {
            self.cover_pixels = cover;
            self.artwork_revision = self.artwork_revision.saturating_add(1);
        }
        self.artwork = state;
    }

    pub(crate) fn publish(&mut self, next: Self) {
        let now = Instant::now();
        // An empty title means this poll found no SMTC session: grow the empty-session
        // backoff. Any live session resets it so playback is picked up at the fast cadence.
        let had_session = !next.title.is_empty();
        let same_timeline = self.title == next.title
            && self.artist == next.artist
            && self.source_app_id == next.source_app_id
            && self.position_secs == next.position_secs
            && self.duration_secs == next.duration_secs
            && self.timeline_updated_100ns == next.timeline_updated_100ns;
        self.apply_artwork(next.cover_pixels, next.artwork);
        self.title = next.title;
        self.artist = next.artist;
        self.source_app_id = next.source_app_id;
        self.playing = next.playing;
        self.position_secs = next.position_secs;
        self.duration_secs = next.duration_secs;
        if !same_timeline {
            self.timeline_updated_100ns = next.timeline_updated_100ns;
            self.timeline_updated_at = next.timeline_updated_at.or_else(|| {
                now_filetime_100ns()
                    .and_then(|ft| smtc_updated_instant(next.timeline_updated_100ns, ft, now))
            });
        }
        self.fetched_at = Some(now);
        self.empty_poll_streak = if had_session {
            0
        } else {
            self.empty_poll_streak.saturating_add(1)
        };
    }
}

pub fn clear_media_session(cache: &Mutex<MediaSessionSnapshot>) {
    let mut snapshot = cache.lock().unwrap_or_else(|e| e.into_inner());
    if !snapshot.in_flight && snapshot.fetched_at.is_none() && snapshot.cover_pixels.is_none() {
        return;
    }
    let empty = MediaSessionSnapshot {
        artwork_revision: snapshot
            .artwork_revision
            .saturating_add(u64::from(snapshot.cover_pixels.is_some())),
        refresh_generation: snapshot.refresh_generation.wrapping_add(1),
        in_flight: snapshot.in_flight,
        ..MediaSessionSnapshot::default()
    };
    let previous = std::mem::replace(&mut *snapshot, empty);
    drop(snapshot);
    drop(previous);
}

/// RAII reset of `in_flight`: runs on thread-spawn failure (closure dropped), early return and
/// panic unwinding, so the media refresh can never stay wedged.
pub struct MediaInFlightGuard(pub Arc<Mutex<MediaSessionSnapshot>>);

impl Drop for MediaInFlightGuard {
    fn drop(&mut self) {
        let mut guard = self.0.lock().unwrap_or_else(|e| e.into_inner());
        guard.in_flight = false;
    }
}

/// Minimum seconds between background SMTC polls. Grown exponentially while consecutive
/// polls find no session so an idle desktop stops paying the WinRT session-manager cost
/// (thread spawn + `GlobalSystemMediaTransportControlsSessionManager::RequestAsync`) every
/// 3 s. Any live session — or a forced refresh (media controls / `refresh_media_session`
/// with `force = true`) — resets the streak and with it the interval.
pub(crate) fn smtc_poll_interval_secs(empty_poll_streak: u32) -> u64 {
    match empty_poll_streak {
        0 => 3,
        1 => 10,
        _ => 30,
    }
}

/// Queries the active Windows SMTC media session on a background thread (non-blocking).
///
/// The worker computes the *entire* snapshot (SMTC, thumbnail decode and the LibreWolf UIA
/// fallback) without holding the cache mutex; the lock is taken only briefly to claim the
/// in-flight slot and to publish the result, so UI snapshot reads never wait on UIA walks.
pub fn refresh_media_session(cache: &Arc<Mutex<MediaSessionSnapshot>>, force: bool) {
    let (guard, previous) = {
        let mut snapshot = cache.lock().unwrap_or_else(|e| e.into_inner());
        if snapshot.in_flight
            || (!force
                && snapshot.fetched_at.is_some_and(|t| {
                    t.elapsed().as_secs() < smtc_poll_interval_secs(snapshot.empty_poll_streak)
                }))
        {
            return;
        }
        let previous = snapshot.clone();
        if force {
            // A user-visible action (media key, controls, explicit refresh) must observe
            // playback immediately; also reset the empty-session backoff so the following
            // background polls are due after the fast 3 s interval again.
            snapshot.empty_poll_streak = 0;
        }
        snapshot.in_flight = true;
        drop(snapshot);
        (MediaInFlightGuard(cache.clone()), previous)
    };

    // If spawn fails, dropping the closure also resets the slot.
    let _ = std::thread::Builder::new()
        .name("media-smtc".to_owned())
        .spawn(move || {
            let guard = guard;
            use windows::Media::Control::GlobalSystemMediaTransportControlsSessionManager;
            let next = match GlobalSystemMediaTransportControlsSessionManager::RequestAsync()
                .and_then(|op| op.join())
            {
                Ok(manager) => {
                    let session = manager.GetCurrentSession().ok();
                    let mut next = session
                        .as_ref()
                        .and_then(|session| query_smtc_session(session, &previous))
                        .unwrap_or_default();
                    // LibreWolf can publish a frozen SMTC timeline. Keep the UIA fallback and
                    // the final WinRT identity check off the snapshot mutex.
                    if !next.title.is_empty()
                        && let Some((pos, dur)) = crate::widgets::media_ext::librewolf_timeline(
                            &next.source_app_id,
                            &next.title,
                        )
                    {
                        next.position_secs = pos.round().max(0.0) as u64;
                        next.duration_secs = dur.round().max(0.0) as u64;
                        next.timeline_updated_100ns = None;
                        next.timeline_updated_at = None;
                    }
                    if manager.GetCurrentSession().ok() != session {
                        return;
                    }
                    next
                }
                Err(_) => MediaSessionSnapshot::default(),
            };
            let mut snapshot = guard.0.lock().unwrap_or_else(|e| e.into_inner());
            if snapshot.refresh_generation == previous.refresh_generation {
                // The worker holds an extra reference to the previous session until unlock.
                snapshot.publish(next);
            }
        });
}

/// Reads at most 5 MiB of compressed thumbnail data.
pub fn read_smtc_thumbnail(
    props: &windows::Media::Control::GlobalSystemMediaTransportControlsSessionMediaProperties,
) -> Option<Vec<u8>> {
    use windows::Storage::Streams::DataReader;
    let stream = props.Thumbnail().ok()?.OpenReadAsync().ok()?.join().ok()?;
    let size = stream.Size().ok()?;
    if size == 0 || size > 5 * 1024 * 1024 {
        return None;
    }
    let input = stream.GetInputStreamAt(0).ok()?;
    let reader = DataReader::CreateDataReader(&input).ok()?;
    let loaded = reader.LoadAsync(size as u32).ok()?.join().ok()?;
    if u64::from(loaded) != size {
        return None;
    }
    let mut bytes = vec![0; size as usize];
    reader.ReadBytes(&mut bytes).ok()?;
    Some(bytes)
}

pub fn query_smtc_session(
    session: &SmtcSession,
    previous: &MediaSessionSnapshot,
) -> Option<MediaSessionSnapshot> {
    use std::hash::{DefaultHasher, Hash, Hasher};
    use windows::Media::Control::GlobalSystemMediaTransportControlsSessionPlaybackStatus;
    let props = session.TryGetMediaPropertiesAsync().ok()?.join().ok()?;
    let title = props.Title().map(|s| s.to_string()).unwrap_or_default();
    let artist = props.Artist().map(|s| s.to_string()).unwrap_or_default();
    if title.is_empty() && artist.is_empty() {
        return None;
    }
    let source_app_id = session
        .SourceAppUserModelId()
        .map(|s| s.to_string())
        .unwrap_or_default();
    let same_track = title == previous.title
        && artist == previous.artist
        && source_app_id == previous.source_app_id
        && previous.artwork.session.as_deref() == Some(session);
    let recheck = if previous.artwork.thumbnail_hash.is_some() {
        ARTWORK_RECHECK_INTERVAL
    } else {
        ARTWORK_MISSING_RETRY
    };
    let (artwork, cover_pixels) = if same_track
        && previous
            .artwork
            .checked_at
            .is_some_and(|at| at.elapsed() < recheck)
    {
        (previous.artwork.clone(), previous.cover_pixels.clone())
    } else {
        let bytes = read_smtc_thumbnail(&props);
        let thumbnail_hash = bytes.as_ref().map(|bytes| {
            let mut hasher = DefaultHasher::new();
            bytes.hash(&mut hasher);
            hasher.finish()
        });
        let cover = if same_track && thumbnail_hash == previous.artwork.thumbnail_hash {
            previous.cover_pixels.clone()
        } else {
            bytes
                .as_deref()
                .and_then(crate::widgets::widget_icons::decode_artwork_bounded)
        };
        let session = if same_track {
            previous.artwork.session.clone()
        } else {
            Some(Arc::new(session.clone()))
        };
        (
            ArtworkState {
                session,
                checked_at: Some(Instant::now()),
                thumbnail_hash,
            },
            cover,
        )
    };
    let playing = session
        .GetPlaybackInfo()
        .ok()
        .and_then(|info| info.PlaybackStatus().ok())
        .is_some_and(|st| st == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing);
    let (pos_secs, dur_secs, timeline_updated_100ns) = session
        .GetTimelineProperties()
        .ok()
        .map(|tl| {
            let start = tl
                .StartTime()
                .map(|t| (t.Duration.max(0) / 10_000_000) as u64)
                .unwrap_or(0);
            let pos = tl
                .Position()
                .map(|t| (t.Duration.max(0) / 10_000_000) as u64)
                .unwrap_or(0);
            let end = tl
                .EndTime()
                .map(|t| (t.Duration.max(0) / 10_000_000) as u64)
                .unwrap_or(0);
            let dur = end.saturating_sub(start);
            let rel_pos = pos.saturating_sub(start).min(dur);
            let updated = tl
                .LastUpdatedTime()
                .ok()
                .map(|dt| dt.UniversalTime)
                .filter(|&ticks| ticks > 0);
            (rel_pos, dur, updated)
        })
        .unwrap_or((0, 0, None));
    Some(MediaSessionSnapshot {
        title,
        artist,
        source_app_id,
        playing,
        position_secs: pos_secs,
        duration_secs: dur_secs,
        timeline_updated_100ns,
        artwork,
        cover_pixels,
        ..MediaSessionSnapshot::default()
    })
}
