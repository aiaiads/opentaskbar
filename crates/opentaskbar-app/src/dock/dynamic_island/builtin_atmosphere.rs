//! Semantic moods and contrast-safe header colors for the static built-in flyouts.

use super::atmosphere::{SurfaceAtmosphere, lerp_rgb};
use crate::design::Rgb;
use crate::widgets::media_ambient::AmbientPalette;

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum AudioMood {
    Muted,
    Quiet,
    Balanced,
    Loud,
}

impl AudioMood {
    pub(crate) fn from_output(volume: u32, muted: bool) -> Self {
        match (muted, volume) {
            (true, _) | (_, 0) => Self::Muted,
            (_, 1..=35) => Self::Quiet,
            (_, 36..=75) => Self::Balanced,
            _ => Self::Loud,
        }
    }
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum NetworkMood {
    Offline,
    Idle,
    Active,
    HighThroughput,
}

impl NetworkMood {
    pub(crate) fn from_sample(download: Option<u64>, upload: Option<u64>, testing: bool) -> Self {
        // The network sampler reports bytes per second. Use decimal MB/s.
        let combined = download.unwrap_or(0).saturating_add(upload.unwrap_or(0));
        if testing || combined >= 25_000_000 {
            Self::HighThroughput
        } else if combined >= 1_000_000 {
            Self::Active
        } else if download.is_some() || upload.is_some() {
            Self::Idle
        } else {
            Self::Offline
        }
    }
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum StorageMood {
    Healthy,
    Filling,
    Critical,
}

impl StorageMood {
    pub(crate) fn from_usage(ratio: f64) -> Self {
        if ratio >= 0.90 {
            Self::Critical
        } else if ratio >= 0.75 {
            Self::Filling
        } else {
            Self::Healthy
        }
    }
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum FocusMood {
    Idle,
    Focusing,
    Break,
    Paused,
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum TimerMood {
    Idle,
    Running,
    Paused,
}

impl TimerMood {
    pub(crate) fn from_stopwatch(running: bool, has_elapsed: bool) -> Self {
        match (running, has_elapsed) {
            (true, _) => Self::Running,
            (false, true) => Self::Paused,
            (false, false) => Self::Idle,
        }
    }
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum CountdownMood {
    Idle,
    Running,
    FinalMinute,
    Finished,
}

impl CountdownMood {
    pub(crate) fn from_remaining(running: bool, remaining: u64, total: u64) -> Self {
        match (running, remaining) {
            (_, 0) if total > 0 => Self::Finished,
            (true, 1..=60) => Self::FinalMinute,
            (true, _) => Self::Running,
            (false, _) => Self::Idle,
        }
    }
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum DayArcPhase {
    Dawn,
    Morning,
    Midday,
    Sunset,
    Night,
}

impl DayArcPhase {
    pub(crate) fn from_hour(hour: u32) -> Self {
        match hour {
            5..=8 => Self::Dawn,
            9..=11 => Self::Morning,
            12..=16 => Self::Midday,
            17..=20 => Self::Sunset,
            _ => Self::Night,
        }
    }
}

impl SurfaceAtmosphere {
    /// Source colors double as the identity of each mood. The accent retains more
    /// chroma than the wash because the renderer keeps it in a dedicated pocket.
    pub(super) fn builtin_colors(self) -> Option<[u32; 3]> {
        use SurfaceAtmosphere::{
            Audio, Clock, ControlCenter, Countdown, DayProgress, Focus, Network, Prayer, Stopwatch,
            Storage, Weather,
        };
        Some(match self {
            Audio(AudioMood::Muted) => [0x0016_1b26, 0x0033_4155, 0x0064_748b],
            Audio(AudioMood::Quiet) => [0x000b_2832, 0x000e_7490, 0x0022_d3ee],
            Audio(AudioMood::Balanced) => [0x0018_143b, 0x004f_46e5, 0x0081_8cf8],
            Audio(AudioMood::Loud) => [0x003b_0d2c, 0x00db_2777, 0x00fb_7185],
            Network(NetworkMood::Offline) => [0x001a_1c24, 0x003b_4252, 0x0071_798c],
            Network(NetworkMood::Idle) => [0x000c_1b33, 0x001d_4ed8, 0x0060_a5fa],
            Network(NetworkMood::Active) => [0x0006_2c3d, 0x0002_84c7, 0x0038_bdf8],
            Network(NetworkMood::HighThroughput) => [0x0005_2e2b, 0x000d_9488, 0x002d_d4bf],
            Storage(StorageMood::Healthy) => [0x000a_2922, 0x0005_9669, 0x0034_d399],
            Storage(StorageMood::Filling) => [0x0033_2009, 0x00d9_7706, 0x00fb_bf24],
            Storage(StorageMood::Critical) => [0x003f_0c17, 0x00dc_2626, 0x00f8_7171],
            Focus(FocusMood::Idle) => [0x001b_1930, 0x0043_38ca, 0x00a5_b4fc],
            Focus(FocusMood::Focusing) => [0x0036_1019, 0x00be_123c, 0x00fb_7185],
            Focus(FocusMood::Break) => [0x0007_2c22, 0x0005_9669, 0x006e_e7b7],
            Focus(FocusMood::Paused) => [0x002d_220e, 0x00b4_5309, 0x00fc_d34d],
            Stopwatch(TimerMood::Idle) => [0x0013_1c2e, 0x0025_63eb, 0x0093_c5fd],
            Stopwatch(TimerMood::Running) => [0x0006_302d, 0x000d_9488, 0x005e_ead4],
            Stopwatch(TimerMood::Paused) => [0x002e_200c, 0x00d9_7706, 0x00fc_d34d],
            Countdown(CountdownMood::Idle) => [0x0017_1a30, 0x004f_46e5, 0x00a5_b4fc],
            Countdown(CountdownMood::Running) => [0x001a_133d, 0x007c_3aed, 0x00c4_b5fd],
            Countdown(CountdownMood::FinalMinute) => [0x0043_1407, 0x00ea_580c, 0x00fb_923c],
            Countdown(CountdownMood::Finished) => [0x003f_0d1c, 0x00e1_1d48, 0x00fb_bf24],
            DayProgress(DayArcPhase::Dawn) => [0x0033_1727, 0x00e1_1d48, 0x00fd_ba74],
            DayProgress(DayArcPhase::Morning) => [0x000c_2f4f, 0x0002_84c7, 0x007d_d3fc],
            DayProgress(DayArcPhase::Midday) => [0x000f_2e59, 0x0025_63eb, 0x00fd_e047],
            DayProgress(DayArcPhase::Sunset) => [0x002e_1233, 0x00c2_410c, 0x00fb_923c],
            DayProgress(DayArcPhase::Night) => [0x000b_1026, 0x0031_2e81, 0x0081_8cf8],
            // Focus takes priority for the wash. Both toggles still appear in the motif.
            ControlCenter { focus: true, .. } => [0x0021_1038, 0x006d_28d9, 0x00c0_84fc],
            ControlCenter {
                night_light: true, ..
            } => [0x002b_1b0e, 0x00b4_5309, 0x00fb_bf24],
            ControlCenter { .. } => [0x000f_172a, 0x001e_3a8a, 0x0038_bdf8],
            Prayer(_) | Clock(_) | Weather(..) => return None,
        })
    }

    pub(crate) fn has_builtin_header(self) -> bool {
        self.builtin_colors().is_some()
    }

    pub(crate) fn builtin_subtitle_ink(dark: bool) -> Rgb {
        if dark { (226, 233, 245) } else { (53, 61, 77) }
    }
}

pub(super) fn builtin_palette(source: [u32; 3], dark: bool) -> AmbientPalette {
    let [base, middle, accent] = source.map(|rgb| {
        let [_, r, g, b] = rgb.to_be_bytes();
        (r, g, b)
    });
    let (colors, accent) = if dark {
        let shadow = (10, 15, 28);
        (
            [
                base,
                lerp_rgb(middle, shadow, 0.45),
                lerp_rgb(accent, shadow, 0.62),
            ],
            lerp_rgb(accent, (255, 255, 255), 0.28),
        )
    } else {
        let paper = (252, 250, 248);
        (
            [
                lerp_rgb(base, paper, 0.91),
                lerp_rgb(middle, paper, 0.77),
                lerp_rgb(accent, paper, 0.62),
            ],
            lerp_rgb(middle, (20, 24, 40), 0.42),
        )
    };
    AmbientPalette {
        colors,
        accent,
        is_monochrome: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::widgets::media_ambient::wcag_contrast_ratio;

    #[test]
    fn all_builtin_headers_preserve_three_stops_and_aa_ink() {
        use SurfaceAtmosphere::{
            Audio, ControlCenter, Countdown, DayProgress, Focus, Network, Stopwatch, Storage,
        };
        let moods = [
            Audio(AudioMood::Muted),
            Audio(AudioMood::Quiet),
            Audio(AudioMood::Balanced),
            Audio(AudioMood::Loud),
            Network(NetworkMood::Offline),
            Network(NetworkMood::Idle),
            Network(NetworkMood::Active),
            Network(NetworkMood::HighThroughput),
            Storage(StorageMood::Healthy),
            Storage(StorageMood::Filling),
            Storage(StorageMood::Critical),
            Focus(FocusMood::Idle),
            Focus(FocusMood::Focusing),
            Focus(FocusMood::Break),
            Focus(FocusMood::Paused),
            Stopwatch(TimerMood::Idle),
            Stopwatch(TimerMood::Running),
            Stopwatch(TimerMood::Paused),
            Countdown(CountdownMood::Idle),
            Countdown(CountdownMood::Running),
            Countdown(CountdownMood::FinalMinute),
            Countdown(CountdownMood::Finished),
            DayProgress(DayArcPhase::Dawn),
            DayProgress(DayArcPhase::Morning),
            DayProgress(DayArcPhase::Midday),
            DayProgress(DayArcPhase::Sunset),
            DayProgress(DayArcPhase::Night),
            ControlCenter {
                night_light: false,
                focus: false,
            },
            ControlCenter {
                night_light: true,
                focus: false,
            },
            ControlCenter {
                night_light: false,
                focus: true,
            },
            ControlCenter {
                night_light: true,
                focus: true,
            },
        ];
        let mut distinct = [
            std::collections::HashSet::new(),
            std::collections::HashSet::new(),
        ];
        for scene in moods {
            assert!(scene.has_builtin_header());
            for dark in [false, true] {
                let sky = scene.palette(dark);
                assert!(!sky.is_monochrome);
                assert_ne!(sky.colors[0], sky.colors[1]);
                assert_ne!(sky.colors[1], sky.colors[2]);
                distinct[usize::from(dark)].insert(sky.colors);

                for pair in sky.colors.windows(2) {
                    for step in 0..=100 {
                        let bg = lerp_rgb(pair[0], pair[1], step as f32 / 100.0);
                        for ink in [
                            SurfaceAtmosphere::ink(dark),
                            SurfaceAtmosphere::builtin_subtitle_ink(dark),
                        ] {
                            assert!(
                                wcag_contrast_ratio(ink, bg) >= 4.5,
                                "{scene:?}, dark={dark}, ink={ink:?}, background={bg:?}",
                            );
                        }
                    }
                }
            }
        }
        // Both Focus combinations intentionally share the same palette.
        for palettes in distinct {
            assert_eq!(palettes.len(), moods.len() - 1);
        }
    }

    #[test]
    fn volume_network_and_storage_thresholds_follow_live_values() {
        for (volume, muted, expected) in [
            (95, true, AudioMood::Muted),
            (0, false, AudioMood::Muted),
            (1, false, AudioMood::Quiet),
            (35, false, AudioMood::Quiet),
            (36, false, AudioMood::Balanced),
            (75, false, AudioMood::Balanced),
            (76, false, AudioMood::Loud),
            (100, false, AudioMood::Loud),
        ] {
            assert_eq!(AudioMood::from_output(volume, muted), expected);
        }
        for (rx, tx, testing, expected) in [
            (None, None, false, NetworkMood::Offline),
            (None, Some(0), false, NetworkMood::Idle),
            (Some(999_999), None, false, NetworkMood::Idle),
            (Some(600_000), Some(400_000), false, NetworkMood::Active),
            (Some(24_999_999), None, false, NetworkMood::Active),
            (Some(25_000_000), None, false, NetworkMood::HighThroughput),
            (Some(u64::MAX), Some(1), false, NetworkMood::HighThroughput),
            (None, None, true, NetworkMood::HighThroughput),
        ] {
            assert_eq!(NetworkMood::from_sample(rx, tx, testing), expected);
        }
        for (ratio, expected) in [
            (0.0, StorageMood::Healthy),
            (0.7499, StorageMood::Healthy),
            (0.75, StorageMood::Filling),
            (0.8999, StorageMood::Filling),
            (0.90, StorageMood::Critical),
            (1.0, StorageMood::Critical),
        ] {
            assert_eq!(StorageMood::from_usage(ratio), expected);
        }
    }

    #[test]
    fn timer_and_local_hour_boundaries_select_moods() {
        for (running, remaining, expected) in [
            (false, 0, CountdownMood::Finished),
            (false, 60, CountdownMood::Idle),
            (false, 300, CountdownMood::Idle),
            (true, 61, CountdownMood::Running),
            (true, 60, CountdownMood::FinalMinute),
            (true, 1, CountdownMood::FinalMinute),
        ] {
            assert_eq!(
                CountdownMood::from_remaining(running, remaining, 300),
                expected
            );
        }
        assert_eq!(
            CountdownMood::from_remaining(false, 0, 0),
            CountdownMood::Idle
        );
        for (hour, expected) in [
            (0, DayArcPhase::Night),
            (4, DayArcPhase::Night),
            (5, DayArcPhase::Dawn),
            (8, DayArcPhase::Dawn),
            (9, DayArcPhase::Morning),
            (11, DayArcPhase::Morning),
            (12, DayArcPhase::Midday),
            (16, DayArcPhase::Midday),
            (17, DayArcPhase::Sunset),
            (20, DayArcPhase::Sunset),
            (21, DayArcPhase::Night),
            (23, DayArcPhase::Night),
        ] {
            assert_eq!(DayArcPhase::from_hour(hour), expected);
        }
    }
}
