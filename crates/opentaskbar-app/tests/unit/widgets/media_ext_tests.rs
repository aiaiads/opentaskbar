// Legacy lint debt in this module; new code must satisfy the workspace lints.
#![allow(clippy::cast_lossless)]
use super::*;
use crate::platform::core_audio::{AppAudioSession as CoreSession, AppAudioSessionState};

// --- Timeline clock parsing / reference parity helpers ---

#[test]
fn cover_art_uses_the_shared_art_folder() {
    assert_eq!(
        art_dir(),
        opentaskbar_core::paths::shared_app_data_dir().join("Art")
    );
    assert_eq!(art_dir().file_name().unwrap(), "Art");
    assert_eq!(
        art_dir().parent(),
        Some(opentaskbar_core::paths::shared_app_data_dir().as_path())
    );
}

#[test]
fn media_time_formatting() {
    assert_eq!(format_time(0), "0:00");
    assert_eq!(format_time(65), "1:05");
    assert_eq!(format_time(3661), "1:01:01");
}

#[test]
fn clock_labels_accept_minutes_seconds_and_hours() {
    assert_eq!(parse_clock("0:42"), Some(42.0));
    assert_eq!(parse_clock("1:23"), Some(83.0));
    assert_eq!(parse_clock("1:02:03"), Some(3723.0));
    assert_eq!(parse_clock("95"), Some(95.0));
    assert_eq!(parse_clock("1:99"), None);
    assert_eq!(parse_clock("1:02:99"), None);
    assert_eq!(parse_clock("n/a"), None);
}

#[test]
fn clock_formatting_round_trips() {
    assert_eq!(format_clock(83), "1:23");
    assert_eq!(format_clock(3723), "1:02:03");
    assert_eq!(parse_clock(&format_clock(3723)), Some(3723.0));
}

#[test]
fn seek_ratio_and_position_are_clamped() {
    assert!((progress_ratio(30.0, 120.0) - 0.25).abs() < f32::EPSILON);
    assert_eq!(progress_ratio(10.0, 0.0), 0.0);
    assert_eq!(progress_ratio(200.0, 100.0), 1.0);
    assert_eq!(seek_position(0.5, 200), 100);
    assert_eq!(seek_position(2.0, 100), 100);
    assert_eq!(seek_position(-1.0, 100), 0);
}

#[test]
fn playback_rate_is_clamped_to_a_safe_range() {
    assert_eq!(apply_rate(1.0), 1.0);
    assert_eq!(apply_rate(0.1), 0.25);
    assert_eq!(apply_rate(10.0), 4.0);
    assert_eq!(apply_rate(f64::NAN), 1.0);
}

#[test]
fn stale_samples_expire_after_the_time_to_live() {
    assert!(!is_stale(1000, 1200, 200));
    assert!(is_stale(1000, 1201, 200));
    assert!(!is_stale(2000, 1000, 200));
}

// --- LibreWolf UIA parser ---

#[test]
fn librewolf_timeline_extracts_title_and_progress() {
    let dump = "music.youtube.com|Bohemian Rhapsody|1:23 / 4:56|slider";
    let (title, position, duration) = parse_uia_dump(dump).expect("LibreWolf timeline must parse");
    assert_eq!(title, "Bohemian Rhapsody");
    assert_eq!(position, 83.0);
    assert_eq!(duration, 296.0);
    assert!((progress_ratio(position, duration) - 83.0 / 296.0).abs() < 0.001);
}

#[test]
fn librewolf_parser_rejects_foreign_sites_and_bad_labels() {
    assert!(parse_uia_dump("youtube.com|Song|1:00 / 2:00|slider").is_none());
    assert!(parse_uia_dump("music.youtube.com|Song|bad / 2:00|slider").is_none());
    assert!(parse_uia_dump("music.youtube.com|Song").is_none());
}

#[test]
fn only_exact_youtube_music_origin_uses_named_progress_bar() {
    assert_eq!(
        url_host("https://music.youtube.com/watch"),
        Some("music.youtube.com")
    );
    assert_eq!(
        url_host("https://music.youtube.com.example/watch"),
        Some("music.youtube.com.example")
    );
    assert_eq!(
        matches_document(
            "https://music.youtube.com.example/watch",
            "Artist | Track",
            "Track"
        ),
        Some(false)
    );
    assert!(url_host("https://music.youtube.com:444/watch").is_none());
    assert!(url_host("http://music.youtube.com/watch").is_none());
    assert_eq!(
        matches_document("https://music.youtube.com/watch", "Artist | Track", "Track"),
        Some(true)
    );
    assert_eq!(
        matches_document(
            "https://music.youtube.com/watch",
            "Different track",
            "Expected track"
        ),
        None
    );
    assert_eq!(
        matches_document("https://example.com/watch", "Artist | Track", "Track"),
        Some(false)
    );
}

#[test]
fn browser_range_and_clock_range_validation() {
    assert_eq!(read_range(0.0, 294.0, 281.0), Some((281.0, 294.0)));
    assert_eq!(read_range(0.0, 0.0, 0.0), None);
    assert_eq!(read_range(0.0, f64::INFINITY, 20.0), None);
    assert_eq!(read_range(0.0, 60.0, 70.0), None);
    assert_eq!(
        read_clock_range(0.0, 32.835, 10.62, "0:10 / 0:32"),
        read_range(0.0, 32.835, 10.62)
    );
    assert_eq!(
        read_clock_range(0.0, 64800.0, 12400.0, "0:12 / 1:04"),
        read_range(0.0, 64.8, 12.4)
    );
    assert_eq!(read_clock_range(0.0, 100.0, 38.0, "38%"), None);
    assert_eq!(read_clock_range(0.0, 30.0, 10.0, "0:27 / 0:30"), None);
    assert_eq!(
        librewolf_timeline_from_uia(
            "https://music.youtube.com/watch",
            "Artist | Track",
            "Track",
            "4:41 / 4:56"
        ),
        Some((281.0, 296.0))
    );
    assert_eq!(
        librewolf_timeline_from_uia(
            "https://example.com/watch",
            "Artist | Track",
            "Track",
            "4:41 / 4:56"
        ),
        None
    );
}

// --- MediaTimeline / confirm_seek: port of MediaVolumeChecks.cs:90-123 ---

fn sample(
    identity: &str,
    start: f64,
    end: f64,
    position: f64,
    updated: Option<f64>,
) -> TimelineSample {
    TimelineSample {
        identity: identity.to_owned(),
        start_secs: start,
        end_secs: end,
        position_secs: position,
        updated_at: updated,
    }
}

#[test]
fn timeline_anchors_and_rate_changes_like_reference() {
    let mut timeline = MediaTimeline::default();
    let unstamped = sample("song", 0.0, 60.0, 0.0, None);
    timeline.update(unstamped.clone(), 1.0, 0.0, 0.0);
    assert_eq!(
        timeline.position_at(0.0),
        0.0,
        "an unstamped timeline must not jump to the end"
    );
    timeline.update(unstamped.clone(), 1.0, 8.0, 8.0);
    assert_eq!(
        timeline.position_at(8.0),
        8.0,
        "polling the same timeline must not restart the clock"
    );
    timeline.update(unstamped.clone(), 0.0, 9.0, 9.0);
    assert_eq!(
        timeline.position_at(20.0),
        9.0,
        "pausing must freeze the last estimated position"
    );
    timeline.update(unstamped.clone(), 2.0, 20.0, 20.0);
    assert_eq!(
        timeline.position_at(22.0),
        13.0,
        "resume must exclude paused time and respect rate"
    );
    confirm_seek(&mut timeline, 40.0, 22.0);
    timeline.update(unstamped.clone(), 2.0, 24.0, 24.0);
    assert_eq!(
        timeline.position_at(24.0),
        44.0,
        "a confirmed seek must survive a repeated old sample"
    );
    assert_eq!(
        timeline.position_at(40.0),
        60.0,
        "progress must stop at the end of the item"
    );
}

#[test]
fn timeline_new_item_stale_and_future_timestamps() {
    let mut timeline = MediaTimeline::default();
    timeline.update(sample("first", 0.0, 60.0, 0.0, None), 1.0, 0.0, 0.0);
    let next = sample("second", 5.0, 30.0, 5.0, Some(41.0));
    timeline.update(next.clone(), 1.0, 43.0, 43.0);
    assert_eq!(timeline.duration(), 25.0);
    assert_eq!(
        timeline.position_at(43.0),
        2.0,
        "a new item starts from its own timestamp"
    );
    timeline.update(
        sample("second", 5.0, 30.0, 12.0, Some(-3600.0)),
        1.0,
        44.0,
        44.0,
    );
    assert_eq!(
        timeline.position_at(44.0),
        7.0,
        "a stale provider timestamp must not jump to the end"
    );
    timeline.update(
        sample("second", 5.0, 30.0, 25.0, Some(35.0)),
        1.0,
        45.0,
        45.0,
    );
    assert_eq!(
        timeline.position_at(45.0),
        20.0,
        "a future timestamp must not fake completion"
    );
    timeline.update(sample("second", 5.0, 5.0, 0.0, Some(46.0)), 0.0, 46.0, 46.0);
    assert_eq!(
        timeline.duration(),
        0.0,
        "duration 0 clears the previous item"
    );
    assert_eq!(timeline.position_at(46.0), 0.0);
}

#[test]
fn confirm_seek_rejects_stale_smtc_echo() {
    let mut timeline = MediaTimeline::default();
    let snapshot = sample("song", 0.0, 100.0, 0.0, Some(0.0));
    timeline.update(snapshot.clone(), 1.0, 0.0, 0.0);
    confirm_seek(&mut timeline, 40.0, 10.0);
    assert_eq!(timeline.position_at(10.0), 40.0);
    // Provider still reports the pre-seek position within the hold window,
    // and keeps echoing it on several consecutive ticks.
    for tick in 0..3 {
        let now = 11.0 + tick as f64 * 0.25;
        timeline.update(snapshot.clone(), 1.0, now, now);
        assert_eq!(
            timeline.position_at(now),
            40.0 + now - 10.0,
            "stale echo must not rewind the seek"
        );
    }
    // Real progress from the same item is accepted immediately afterwards.
    let progressed = sample("song", 0.0, 100.0, 44.0, Some(44.0));
    timeline.update(progressed.clone(), 1.0, 14.0, 14.0);
    assert_eq!(
        timeline.position_at(14.0),
        44.0,
        "real progress after a stale echo must not be treated as 'same'"
    );
    // A genuinely different item is accepted even inside the hold window.
    timeline.update(sample("other", 0.0, 100.0, 0.0, None), 1.0, 15.0, 15.0);
    assert_eq!(timeline.position_at(15.0), 0.0);
}

#[test]
fn pause_and_zero_duration_are_stable() {
    let mut timeline = MediaTimeline::default();
    let item = sample("song", 0.0, 120.0, 60.0, Some(0.0));
    timeline.update(item.clone(), 0.0, 0.0, 0.0);
    timeline.update(item.clone(), 0.0, 10.0, 10.0);
    assert_eq!(
        timeline.position_at(30.0),
        60.0,
        "rate 0 must freeze progress"
    );
    assert_eq!(timeline.rate(), 0.0);
    timeline.update(sample("song", 0.0, 0.0, 0.0, None), 1.0, 31.0, 31.0);
    assert_eq!(timeline.duration(), 0.0);
    assert_eq!(timeline.position_at(31.0), 0.0);
}

#[test]
fn snapshot_to_timeline_is_stable_across_frames() {
    let mut snap = MediaSessionSnapshot {
        title: "Song".into(),
        artist: "Artist".into(),
        playing: true,
        position_secs: 12,
        duration_secs: 100,
        ..Default::default()
    };
    let epoch = Instant::now();
    snap.timeline_updated_at = Some(epoch + std::time::Duration::from_millis(500));
    let first = timeline_from_snapshot(&snap, epoch);
    let second = timeline_from_snapshot(&snap, epoch);
    assert_eq!(
        first, second,
        "the same SMTC fetch must produce the same sample"
    );
    assert_eq!(first.updated_at, Some(0.5));
    assert_eq!(first.identity, "Song\u{1f}Artist");
}

#[test]
fn repeated_frozen_smtc_poll_does_not_rewind_timeline() {
    let epoch = Instant::now();
    let mut cache = MediaSessionSnapshot::default();
    let make_poll = || MediaSessionSnapshot {
        title: "Track".into(),
        artist: "Artist".into(),
        source_app_id: "Spotify.exe".into(),
        playing: true,
        position_secs: 10,
        duration_secs: 200,
        timeline_updated_100ns: Some(133_000_000_000_000_000),
        timeline_updated_at: Some(epoch + Duration::from_secs(1)),
        ..Default::default()
    };

    cache.publish(make_poll());
    let mut timeline = MediaTimeline::default();
    let first = timeline_from_snapshot(&cache, epoch);
    timeline.update(first, 1.0, 1.0, 1.0);
    assert!((timeline.position_at(6.0) - 15.0).abs() < 0.01);

    // Simulate a later SMTC poll returning the exact same frozen position & LastUpdatedTime.
    let mut second_poll = make_poll();
    second_poll.timeline_updated_at = Some(epoch + Duration::from_secs(6));
    cache.publish(second_poll);
    let second = timeline_from_snapshot(&cache, epoch);
    timeline.update(second, 1.0, 6.0, 6.0);
    assert!(
        (timeline.position_at(9.0) - 18.0).abs() < 0.01,
        "unchanged SMTC timeline must keep advancing instead of rewinding to 10s"
    );
}

// --- Existing helpers ---

#[test]
fn seek_ratio_clamps() {
    assert_eq!(seek_ratio(30, 120), 0.25);
    assert_eq!(seek_ratio(10, 0), 0.0);
    assert_eq!(seek_ratio(200, 100), 1.0);
}

#[test]
fn playing_glyph_switches() {
    assert_eq!(playing_glyph(true), "\u{E769}");
    assert_eq!(playing_glyph(false), "\u{E768}");
}

#[test]
fn wheel_remainder_accumulates() {
    let mut rem = 0;
    assert_eq!(volume_from_wheel(50, 5, &mut rem), 50);
    assert_eq!(rem, 5);
    assert_eq!(volume_from_wheel(50, 7, &mut rem), 51);
    assert_eq!(rem, 0);
}

#[test]
fn details_from_snapshot() {
    let snap = MediaSessionSnapshot {
        title: "Song".into(),
        artist: "Artist".into(),
        playing: true,
        position_secs: 10,
        duration_secs: 100,
        ..Default::default()
    };
    let d = get_details(&snap, 42, false);
    assert_eq!(d.title, "Song");
    assert!(d.playing);
    assert_eq!(d.volume, 42);
}

#[test]
fn ws4_session_adapter_maps_real_core_type() {
    let core = CoreSession {
        process_id: 4242,
        name: r"C:\Apps\spotify.exe".to_owned(),
        app_user_model_id: None,
        window_app_user_model_id: None,
        state: AppAudioSessionState::Active,
        volume: 0.73,
        muted: false,
    };
    let mapped = session_from_core(&core);
    assert_eq!(mapped.session_id, "4242:spotify");
    assert_eq!(mapped.volume, 73);
    assert!(!mapped.muted);
}

#[test]
fn waveform_bars_are_zero_when_not_playing_and_bounded_when_playing() {
    assert_eq!(sample_audio_waveform_bars(false), [0, 0, 0, 0]);
    assert_eq!(waveform_bars_from_peak(0.0, 1.5), [0, 0, 0, 0]);
    assert_eq!(waveform_bars_from_peak(f32::NAN, 1.5), [0, 0, 0, 0]);
    let bars = waveform_bars_from_peak(0.65, 2.0);
    assert!(bars.iter().all(|&b| b > 0 && b <= 100));
    let max_bars = waveform_bars_from_peak(1.0, 0.25);
    assert!(max_bars.iter().all(|&b| b <= 100));
}
