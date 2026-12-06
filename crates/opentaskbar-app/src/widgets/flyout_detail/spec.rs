// Legacy lint debt in this module; new code must satisfy the workspace lints.
#![allow(clippy::map_unwrap_or)]
use crate::dock::dynamic_island::{
    BatteryMood, BluetoothMood, SkyTime, SurfaceAtmosphere, ThermalLoad,
};
use crate::widgets::*;

fn battery_fluent_glyph(info: &telemetry::BatteryInfo) -> u16 {
    if !info.has_battery {
        return 0xE83F;
    }
    let step = (info.percent.min(100) / 10) as u16;
    if info.charging {
        if step >= 8 { 0xE83E } else { 0xE85A + step }
    } else if info.power_saver {
        0xE863 + step.min(8)
    } else if step >= 10 {
        0xE83F
    } else {
        0xE850 + step
    }
}

fn format_battery_remaining(life_secs: Option<u32>) -> Option<String> {
    let secs = life_secs.filter(|&s| s >= 60)?;
    let hours = secs / 3600;
    let mins = (secs % 3600) / 60;
    if hours > 0 {
        Some(loc::t_fmt(
            "StatsUptimeHoursFormat",
            &[&hours.to_string(), &format!("{mins:02}")],
        ))
    } else {
        Some(loc::t_fmt("StatsUptimeMinutesFormat", &[&mins.to_string()]))
    }
}

impl WidgetRuntime {
    pub(crate) fn weather_spec(
        snap: &telemetry::WeatherCache,
        settings: &DockSettings,
        is_dark: bool,
    ) -> FlyoutSpec {
        let dash_or = |s: &str| {
            if s.is_empty() {
                "—".to_owned()
            } else {
                s.to_owned()
            }
        };
        let city = if snap.city.is_empty() {
            settings.weather_city.clone()
        } else {
            snap.city.clone()
        };
        // Chip, flyout and tooltip all use the same effective unit / formatting.
        let (temp, feels, today_range) = weather_display(snap, settings);
        let unit = weather_unit(settings);
        let wind = snap.formatted_wind(unit);
        let atmosphere = (!snap.temp_c.is_empty()).then(|| {
            SurfaceAtmosphere::Weather(
                snap.kind,
                SkyTime::from_minutes(telemetry::local_minutes_of_day()),
            )
        });
        let dark_icon = is_dark
            || (atmosphere.is_some()
                && settings.widget_background
                    == opentaskbar_core::settings::SurfaceBackground::TrueBlack);
        let mut blocks = vec![
            FlyoutBlock::HeroHeader {
                glyph: if atmosphere.is_some_and(SurfaceAtmosphere::is_clear_night) {
                    0xe708
                } else {
                    weather_icon_glyph(snap.kind)
                },
                glyph_color: weather_icon_color(snap.kind, dark_icon),
                title: if city.is_empty() {
                    loc::t("WidgetWeather")
                } else {
                    city.clone()
                },
                subtitle: Some(if snap.condition.is_empty() {
                    loc::t("WidgetWeather")
                } else {
                    snap.condition.clone()
                }),
                right_value: Some(if snap.temp_c.is_empty() {
                    "—".to_owned()
                } else {
                    temp
                }),
            },
            // Balanced 2×2 metric grid (Feels Like, Humidity, Wind, Today Hi/Lo).
            FlyoutBlock::MetricTiles(vec![
                (
                    loc::t("FeelsLikeLabel"),
                    if snap.feels_like.is_empty() {
                        "—".to_owned()
                    } else {
                        feels
                    },
                ),
                (loc::t("WeatherHumidity"), dash_or(&snap.humidity)),
                (loc::t("WeatherWind"), dash_or(&wind)),
                (loc::t("WeatherToday"), dash_or(&today_range)),
            ]),
            FlyoutBlock::StatRow {
                label: loc::t("WeatherSource"),
                value: "Open-Meteo".to_owned(),
            },
        ];
        if !snap.forecast_days.is_empty() {
            blocks.push(FlyoutBlock::Separator);
            blocks.push(FlyoutBlock::StatRow {
                label: loc::t("WeatherForecast3Days"),
                value: String::new(),
            });
            for (i, (day, condition, high_low)) in snap.forecast_days.iter().take(3).enumerate() {
                let value = if let Some((Some(hi), Some(lo))) = snap.forecast_hi_lo_c.get(i) {
                    format!(
                        "{} / {}",
                        telemetry::format_temperature(*hi, unit),
                        telemetry::format_temperature(*lo, unit)
                    )
                } else {
                    high_low.clone()
                };
                let kind = snap
                    .forecast_kinds
                    .get(i)
                    .copied()
                    .unwrap_or(WeatherKind::Cloudy);
                blocks.push(FlyoutBlock::GlyphStatRow {
                    glyph: weather_icon_glyph(kind),
                    glyph_color: weather_icon_color(kind, dark_icon),
                    icon: None,
                    label: day.clone(),
                    detail: Some(condition.clone()),
                    value,
                });
            }
        }
        blocks.push(FlyoutBlock::Separator);
        blocks.push(FlyoutBlock::ButtonBar(vec![(
            1,
            loc::t("AiUsageRefresh"),
            false,
        )]));
        FlyoutSpec {
            atmosphere,
            title: String::new(),
            subtitle: None,
            width_dips: 312.0,
            blocks,
        }
    }

    pub(crate) fn prayer_flyout(&self, settings: &DockSettings) -> FlyoutSpec {
        let mut blocks = Vec::new();
        let mut buttons = Vec::new();
        if let Some(cache) = self.prayer_cache(settings)
            && let Some(moment) = self.prayer_moment(settings)
        {
            let day = &cache.days[moment.next_day_index];
            let format = |period| {
                let (utc, offset) = day.event(period);
                telemetry::format_prayer_time(utc, offset, settings.clock_24_hour)
            };
            blocks.push(FlyoutBlock::Hero {
                value: format(moment.next),
                caption: Some(format!(
                    "{} · {}",
                    loc::t("PrayerNext"),
                    moment.next.localized()
                )),
                right_meta: Some(telemetry::prayer_remaining_text(
                    settings,
                    moment.remaining_min,
                )),
                centered: false,
                large: true,
            });
            let day_label = loc::t(if moment.next_day_index == 0 {
                "Today"
            } else {
                "WeatherTomorrow"
            });
            blocks.push(FlyoutBlock::Note(format!("{day_label} · {}", day.d)));
            for period in telemetry::PrayerPeriod::ALL {
                blocks.push(FlyoutBlock::StatRow {
                    label: period.localized(),
                    value: format(period),
                });
            }
            if let Some(key) = telemetry::prayer_method_key(cache.m) {
                blocks.push(FlyoutBlock::StatRow {
                    label: loc::t("PrayerMethodLabel"),
                    value: loc::t(key),
                });
            }
        }
        if settings.prayer_location().is_some() {
            let status = if self.prayer_fetching() {
                Some("PrayerStatusFetching")
            } else if self.prayer_error_status_key().is_some() && !blocks.is_empty() {
                Some("PrayerStatusCached")
            } else if blocks.is_empty() {
                Some("PrayerUnavailable")
            } else if self
                .prayer
                .lock()
                .ok()
                .and_then(|g| g.cooldown_until)
                .is_some_and(|at| at > std::time::Instant::now())
            {
                Some("PrayerStatusCooldown")
            } else {
                None
            };
            if let Some(key) = status {
                blocks.push(FlyoutBlock::Note(loc::t(key)));
            }
            buttons.push((1, loc::t("AiUsageRefresh"), true));
            buttons.push((2, loc::t("Settings"), false));
        } else {
            buttons.push((2, loc::t("PrayerChooseCity"), true));
        }
        blocks.push(FlyoutBlock::ButtonBar(buttons));
        FlyoutSpec {
            atmosphere: self.prayer_period(settings).map(SurfaceAtmosphere::Prayer),
            title: widget_name("prayer"),
            subtitle: Some(settings.prayer_city.clone()),
            width_dips: 320.0,
            blocks,
        }
    }

    /// Maps a clicked calendar grid cell (`day_id_base + cell`, `0..42`) to a date.
    /// The leading blanks come from the culture's first day of week, matching the
    /// flyout grid; a hard-coded Monday offset silently shifted every click in
    /// Sunday-first (en-US) and Saturday-first (Arabic) cultures.
    pub(crate) fn calendar_cell_date(
        year: i32,
        month: u32,
        cell: i32,
        first_day_of_week: u32,
    ) -> (i32, u32, u32) {
        let first_wd = telemetry::weekday_of(year, month, 1);
        let leading = telemetry::calendar_leading_blanks(first_day_of_week, first_wd) as i32;
        let prev_m = if month == 1 { 12 } else { month - 1 };
        let prev_y = if month == 1 { year - 1 } else { year };
        let prev_days = telemetry::days_in_month(prev_y, prev_m) as i32;
        let cur_days = telemetry::days_in_month(year, month) as i32;
        let next_m = if month == 12 { 1 } else { month + 1 };
        let next_y = if month == 12 { year + 1 } else { year };
        let d_idx = cell - leading + 1;
        if d_idx < 1 {
            (prev_y, prev_m, (prev_days + d_idx) as u32)
        } else if d_idx > cur_days {
            (next_y, next_m, (d_idx - cur_days) as u32)
        } else {
            (year, month, d_idx as u32)
        }
    }

    pub(crate) fn compact_tz_badge(tz_name: &str, tz_label: &str) -> String {
        let offset = tz_label.trim();
        if !offset.is_empty() {
            return offset.to_owned();
        }
        let name = tz_name.trim();
        if !name.is_empty() && name.chars().count() <= 10 {
            name.to_owned()
        } else {
            "UTC".to_owned()
        }
    }

    pub(crate) fn friendly_app_session_name(app_name: &str) -> String {
        let trimmed = app_name.trim();
        if trimmed.is_empty()
            || trimmed.eq_ignore_ascii_case("SystemSounds")
            || trimmed.eq_ignore_ascii_case("System Sounds")
        {
            loc::t("SystemSounds")
        } else {
            trimmed.to_owned()
        }
    }

    pub(crate) fn build_calendar_spec(
        shown_y: i32,
        shown_m: u32,
        selected: Option<(i32, u32, u32)>,
    ) -> FlyoutSpec {
        let info = telemetry::local_clock_info();
        let today = (info.year, info.month, info.day);
        FlyoutSpec {
            atmosphere: Some(SurfaceAtmosphere::Clock(SkyTime::from_minutes(
                info.hour * 60 + info.minute,
            ))),
            title: String::new(),
            subtitle: None,
            width_dips: 316.0,
            blocks: vec![
                FlyoutBlock::Hero {
                    value: info.time_hm,
                    caption: Some(info.full_date.clone()),
                    centered: false,
                    large: false,
                    right_meta: Some(Self::compact_tz_badge(&info.tz_name, &info.tz_label)),
                },
                FlyoutBlock::Separator,
                FlyoutBlock::CalendarGrid {
                    year: shown_y,
                    month: shown_m,
                    today,
                    selected,
                    prev_year_id: 1,
                    prev_month_id: 2,
                    title_id: 3,
                    next_month_id: 4,
                    next_year_id: 5,
                    day_id_base: 100,
                },
                FlyoutBlock::Separator,
                FlyoutBlock::StatRow {
                    label: loc::t_fmt("TodayDate", &[&info.full_date]),
                    value: String::new(),
                },
                FlyoutBlock::ButtonBar(vec![
                    (10, loc::t("GoToToday"), false),
                    (11, loc::t("LauncherDateTime"), false),
                ]),
            ],
        }
    }

    pub(crate) fn build_audio_mixer_spec(&self) -> FlyoutSpec {
        self.build_audio_mixer_spec_with_picker(None)
    }

    pub(crate) fn build_audio_mixer_spec_with_picker(&self, picker: Option<bool>) -> FlyoutSpec {
        let (out_vol, out_muted) = get_audio_state();
        let out_name =
            telemetry::default_audio_device_name(false).unwrap_or_else(|| loc::t("Speakers"));
        let mic = telemetry::get_mic_state();
        let (in_vol, in_muted) = mic.unwrap_or((0, true));
        let in_name =
            telemetry::default_audio_device_name(true).unwrap_or_else(|| loc::t("NoMicDevice"));

        let mut blocks = vec![
            FlyoutBlock::AudioSliderSection {
                label: loc::t("AudioOutput"),
                device_name: out_name.clone(),
                value_text: if out_muted {
                    format_percent(0)
                } else {
                    format_percent(out_vol)
                },
                ratio: out_vol as f32 / 100.0,
                muted: out_muted,
                mute_id: 1,
                slider_id: 2,
                icon: None,
                compact: false,
            },
            FlyoutBlock::AudioSliderSection {
                label: loc::t("AudioInput"),
                device_name: in_name.clone(),
                value_text: if mic.is_none() {
                    "-".to_owned()
                } else if in_muted {
                    format_percent(0)
                } else {
                    format_percent(in_vol)
                },
                ratio: if mic.is_some() {
                    in_vol as f32 / 100.0
                } else {
                    0.0
                },
                muted: in_muted || mic.is_none(),
                mute_id: 3,
                slider_id: 4,
                icon: None,
                compact: false,
            },
        ];
        if let Some(input) = picker {
            let (devices, base, glyph, active, position) = if input {
                (audio_input_devices(), 300, "\u{E720}", &in_name, 2)
            } else {
                (audio_output_devices(), 200, "\u{E7F5}", &out_name, 1)
            };
            let choices =
                devices
                    .iter()
                    .take(100)
                    .enumerate()
                    .map(|(i, (_, name))| FlyoutBlock::BadgeRow {
                        id: base + i as u32,
                        code: glyph.to_owned(),
                        title: name.clone(),
                        active: name.eq_ignore_ascii_case(active),
                    });
            blocks.splice(position..position, choices);
        }
        // Per-app rows are deduplicated in `diagnostics` and rendered as compact cards with real
        // process icons under a single section header.
        let sessions = media_ext::list_app_sessions();
        if !sessions.is_empty() {
            blocks.push(FlyoutBlock::Separator);
            blocks.push(FlyoutBlock::StatRow {
                label: loc::t("AudioApps"),
                value: String::new(),
            });
            for (index, session) in sessions.iter().take(6).enumerate() {
                let icon = session
                    .exe_path
                    .as_deref()
                    .and_then(crate::platform::icon_cache::process_flyout_icon);
                blocks.push(FlyoutBlock::AudioSliderSection {
                    label: String::new(),
                    device_name: Self::friendly_app_session_name(&session.app_name),
                    value_text: if session.muted {
                        loc::t("AudioMuted")
                    } else {
                        format_percent(session.volume)
                    },
                    ratio: session.volume as f32 / 100.0,
                    muted: session.muted,
                    mute_id: 100 + index as u32 * 2,
                    slider_id: 101 + index as u32 * 2,
                    icon,
                    compact: true,
                });
            }
            if sessions.len() > 6 {
                blocks.push(FlyoutBlock::Note(format!("+{}", sessions.len() - 6)));
            }
        }
        FlyoutSpec {
            atmosphere: None,
            title: loc::t("WidgetAudio"),
            subtitle: None,
            width_dips: 314.0,
            blocks,
        }
    }

    pub(crate) fn build_stopwatch_spec(&self) -> FlyoutSpec {
        let mut blocks = vec![
            FlyoutBlock::Hero {
                value: format_mm_ss_cs(self.stopwatch_secs, self.stopwatch_cs),
                caption: Some(loc::t("StopwatchQuickAction")),
                centered: true,
                large: true,
                right_meta: None,
            },
            FlyoutBlock::ButtonBar(vec![(3, loc::t("StopwatchLap"), false)]),
        ];
        if self.stopwatch_laps.is_empty() {
            blocks.push(FlyoutBlock::Note(loc::t("StopwatchNoLaps")));
        } else {
            for (i, &(lap_secs, lap_cs)) in self.stopwatch_laps.iter().rev().take(6).enumerate() {
                let num = self.stopwatch_laps.len() - i;
                blocks.push(FlyoutBlock::StatRow {
                    label: format!("{num:02}"),
                    value: format_mm_ss_cs(lap_secs, lap_cs),
                });
            }
        }
        blocks.push(FlyoutBlock::Separator);
        blocks.push(FlyoutBlock::ButtonBar(vec![
            (
                1,
                if self.stopwatch_running {
                    loc::t("TimedWidgetPause")
                } else {
                    loc::t("TimedWidgetStart")
                },
                true,
            ),
            (2, loc::t("Reset"), false),
        ]));
        FlyoutSpec {
            atmosphere: None,
            title: loc::t("WidgetStopwatch"),
            subtitle: None,
            width_dips: 300.0,
            blocks,
        }
    }

    pub(crate) fn build_countdown_spec(&self) -> FlyoutSpec {
        let ratio = if self.countdown_total_secs > 0 {
            (self.countdown_remaining_secs as f32 / self.countdown_total_secs as f32)
                .clamp(0.0, 1.0)
        } else {
            0.0
        };
        let mins = self.countdown_total_secs / 60;
        FlyoutSpec {
            atmosphere: None,
            title: loc::t("WidgetCountdown"),
            subtitle: None,
            width_dips: 300.0,
            blocks: vec![
                FlyoutBlock::Hero {
                    value: format_mm_secs(self.countdown_remaining_secs),
                    caption: None,
                    centered: true,
                    large: true,
                    right_meta: None,
                },
                FlyoutBlock::ProgressBar {
                    label: String::new(),
                    value_text: String::new(),
                    ratio,
                    tone: BarTone::Accent,
                },
                FlyoutBlock::ButtonBar(vec![
                    (5, loc::t_fmt("CountdownMinutesShort", &["5"]), mins == 5),
                    (10, loc::t_fmt("CountdownMinutesShort", &["10"]), mins == 10),
                ]),
                FlyoutBlock::ButtonBar(vec![
                    (15, loc::t_fmt("CountdownMinutesShort", &["15"]), mins == 15),
                    (30, loc::t_fmt("CountdownMinutesShort", &["30"]), mins == 30),
                ]),
                // `TimedWidgetPanel` custom duration (C2 TextInput, validated 1-1440 minutes).
                FlyoutBlock::TextInput {
                    id: 50,
                    label: loc::t("CountdownCustomMinutes"),
                    value: format!("{mins}"),
                    numeric: true,
                    min: 1.0,
                    max: 1440.0,
                },
                FlyoutBlock::Separator,
                FlyoutBlock::ButtonBar(vec![
                    (
                        1,
                        if self.countdown_running {
                            loc::t("TimedWidgetPause")
                        } else {
                            loc::t("TimedWidgetStart")
                        },
                        true,
                    ),
                    (2, loc::t("Reset"), false),
                ]),
            ],
        }
    }

    /// Reactive Battery flyout: state-reactive atmosphere, hero charge header,
    /// mood-toned charge bar, 2×2 power metric tiles, and Windows Power Settings action.
    pub(crate) fn build_battery_spec(info: &telemetry::BatteryInfo, is_dark: bool) -> FlyoutSpec {
        let mood = if info.has_battery {
            BatteryMood::from_telemetry(info.percent, info.charging, info.power_saver)
        } else {
            BatteryMood::Healthy
        };
        let atmosphere = SurfaceAtmosphere::Battery(mood);
        let accent = atmosphere.palette(is_dark).accent;
        let remaining_duration = if info.has_battery {
            format_battery_remaining(info.life_secs)
        } else {
            None
        };
        let hero_subtitle = if !info.has_battery {
            loc::t("WidgetDetailNoBattery")
        } else if info.charging {
            if let Some(dur) = &remaining_duration {
                format!(
                    "{} · {}",
                    loc::t("WirelessBatteryCharging"),
                    loc::t_fmt("BatteryTimeLeft", &[dur])
                )
            } else {
                loc::t("WirelessBatteryCharging")
            }
        } else if info.on_ac {
            loc::t("BatteryStatusPluggedIn")
        } else if let Some(dur) = &remaining_duration {
            format!("{} · {dur}", loc::t("WidgetDetailOnBattery"))
        } else {
            loc::t("WidgetDetailOnBattery")
        };
        let bar_tone = match mood {
            BatteryMood::Critical => BarTone::Danger,
            BatteryMood::Low => BarTone::Warn,
            BatteryMood::Charging | BatteryMood::Healthy | BatteryMood::PowerSaver => {
                BarTone::Normal
            }
        };
        let power_source = if !info.has_battery || info.on_ac {
            loc::t("BatteryPowerSourceAc")
        } else {
            loc::t("WidgetBattery")
        };
        let charge_status = if !info.has_battery {
            loc::t("WidgetDetailNoBattery")
        } else if info.charging {
            loc::t("WirelessBatteryCharging")
        } else if info.on_ac && info.percent >= 99 {
            loc::t("BatteryStatusFull")
        } else if info.on_ac {
            loc::t("BatteryStatusPluggedIn")
        } else if info.percent < 20 {
            loc::t("BatteryStatusCritical")
        } else if info.percent < 50 {
            loc::t("BatteryStatusLow")
        } else {
            loc::t("BatteryStatusDischarging")
        };

        FlyoutSpec {
            atmosphere: Some(atmosphere),
            title: String::new(),
            subtitle: None,
            width_dips: 312.0,
            blocks: vec![
                FlyoutBlock::HeroHeader {
                    glyph: battery_fluent_glyph(info),
                    glyph_color: accent,
                    title: loc::t("WidgetBattery"),
                    subtitle: Some(hero_subtitle),
                    right_value: Some(if info.has_battery {
                        format_percent(info.percent)
                    } else {
                        "AC".to_owned()
                    }),
                },
                FlyoutBlock::ProgressBar {
                    label: loc::t("WidgetDetailCharge"),
                    value_text: if info.has_battery {
                        format_percent(info.percent)
                    } else {
                        "—".to_owned()
                    },
                    ratio: if info.has_battery {
                        (info.percent.min(100) as f32) / 100.0
                    } else {
                        1.0
                    },
                    tone: bar_tone,
                },
                FlyoutBlock::MetricTiles(vec![
                    (loc::t("BatteryPowerSource"), power_source),
                    (
                        loc::t("BatteryRemainingTime"),
                        remaining_duration.unwrap_or_else(|| "—".to_owned()),
                    ),
                    (
                        loc::t("BatterySaver"),
                        loc::t(if info.power_saver {
                            "RadioOn"
                        } else {
                            "RadioOff"
                        }),
                    ),
                    (loc::t("BatteryChargeStatus"), charge_status),
                ]),
                FlyoutBlock::Separator,
                FlyoutBlock::ButtonBar(vec![(1, loc::t("BatteryPowerSettings"), false)]),
            ],
        }
    }

    /// Unified `SystemStatsWidget` flyout: reactive thermal atmosphere, card-based
    /// CPU / RAM / GPU metrics (GPU temperature shown numerically without a progress bar),
    /// live performance charts, cached top processes, and Task Manager actions.
    pub(crate) fn build_stats_spec(&self, settings: &DockSettings, is_dark: bool) -> FlyoutSpec {
        let pal = design::palette(is_dark);
        let top = self
            .stats_top
            .lock()
            .map(|guard| guard.clone())
            .unwrap_or_default();
        let (_, used_gib, total_gib) = telemetry::sample_ram_info();
        let cores = std::thread::available_parallelism()
            .map(|n| n.get() as u64)
            .unwrap_or(1);
        let gpu_visible = gpu_metrics_visible(self.gpu_samples, self.gpu_misses);
        let thermal_load = ThermalLoad::from_metrics(self.cpu_pct, self.gpu_pct, self.gpu_temp_c);
        let cpu_col = threshold_color(&pal, self.cpu_pct, pal.widget_blue);
        let ram_col = threshold_color(&pal, self.ram_pct, pal.widget_accent);
        let temp_unit = weather_unit(settings);

        let mut metric_tiles = vec![
            (
                loc::t("StatsCpuShort"),
                format!(
                    "{} · {}",
                    format_percent(self.cpu_pct),
                    loc::t_fmt("StatsLogicalCores", &[&cores.to_string()])
                ),
            ),
            (
                loc::t("StatsRamShort"),
                format!(
                    "{} · {used_gib:.1}/{total_gib:.0} GiB",
                    format_percent(self.ram_pct)
                ),
            ),
        ];
        if gpu_visible {
            metric_tiles.push((loc::t("StatsGpuShort"), format_percent(self.gpu_pct)));
        }
        if let Some(temp) = self.gpu_temp_c {
            metric_tiles.push((
                loc::t("GpuTemperature"),
                telemetry::format_temperature(f64::from(temp), temp_unit),
            ));
        } else if gpu_visible && !self.gpu_engine_name.is_empty() {
            metric_tiles.push((loc::t("GpuEngine"), self.gpu_engine_name.clone()));
        }

        let mut blocks = vec![
            FlyoutBlock::Hero {
                value: self.stats_uptime.clone(),
                caption: Some(loc::t("StatsUptime")),
                centered: false,
                large: false,
                right_meta: None,
            },
            FlyoutBlock::MetricTiles(metric_tiles),
            // Live CPU / RAM performance charts.
            FlyoutBlock::Chart {
                label: loc::t("StatsCpuShort"),
                series: vec![(loc::t("StatsCpuShort"), self.stats.cpu_history.as_vec())],
                accent: cpu_col,
            },
            FlyoutBlock::Chart {
                label: loc::t_fmt(
                    "StatsMemoryChart",
                    &[&format!("{used_gib:.1}"), &format!("{total_gib:.0}")],
                ),
                series: vec![(loc::t("StatsRamShort"), self.stats.ram_history.as_vec())],
                accent: ram_col,
            },
        ];
        if gpu_visible {
            let gpu_history = if self.stats.gpu_history.as_vec().is_empty() {
                vec![self.gpu_pct as f32 / 100.0; 45]
            } else {
                self.stats.gpu_history.as_vec()
            };
            blocks.push(FlyoutBlock::Chart {
                label: loc::t("StatsGpuShort"),
                series: vec![(loc::t("StatsGpuShort"), gpu_history)],
                accent: threshold_color(&pal, self.gpu_pct, pal.success),
            });
        }
        blocks.push(FlyoutBlock::Separator);
        if top.is_empty() {
            // Wait for the background sampler; never do disk/process I/O on the UI thread.
            let sampling = self.stats_top_in_flight.load(Ordering::Relaxed)
                || self
                    .last_stats_top
                    .is_some_and(|t| t.elapsed() < Duration::from_secs(10));
            blocks.push(FlyoutBlock::Note(loc::t(if sampling {
                "StatsSamplingProcesses"
            } else {
                "StatsTopProcessesEmpty"
            })));
        } else {
            blocks.push(FlyoutBlock::StatRow {
                label: loc::t("StatsTopProcesses"),
                value: String::new(),
            });
            for (name, icon, bytes) in top {
                blocks.push(FlyoutBlock::GlyphStatRow {
                    glyph: 0xE7FC,
                    glyph_color: pal.accent,
                    icon,
                    label: name,
                    detail: None,
                    value: telemetry::format_bytes(bytes),
                });
            }
        }
        blocks.push(FlyoutBlock::Separator);
        blocks.push(FlyoutBlock::ButtonBar(vec![
            (1, loc::t("TaskManager"), false),
            (2, loc::t("ResourceMonitor"), false),
            (3, loc::t("AiUsageRefresh"), false),
        ]));
        blocks.push(FlyoutBlock::Note(loc::t("StatsAvailabilityNote")));
        FlyoutSpec {
            atmosphere: Some(SurfaceAtmosphere::Thermal(thermal_load)),
            title: loc::t("WidgetSystemStats"),
            subtitle: None,
            width_dips: 320.0,
            blocks,
        }
    }

    /// Compact Day Progress flyout: current date, elapsed/remaining breakdown, and
    /// Day / Week / Month / Year progress bars.
    pub(crate) fn build_day_progress_spec() -> FlyoutSpec {
        let info = telemetry::local_clock_info();
        let detail = telemetry::day_progress_detail();
        let fmt_hm = |h: u32, m: u32| {
            loc::t_fmt(
                "StatsUptimeHoursFormat",
                &[&h.to_string(), &format!("{m:02}")],
            )
        };
        let elapsed_label = loc::t("WidgetDetailElapsed");
        let remaining_label = loc::t("WidgetDetailRemaining");
        let month_name = telemetry::month_name(info.month);
        let year_label = info.year.to_string();
        FlyoutSpec {
            atmosphere: None,
            title: loc::t("WidgetDayProgress"),
            subtitle: Some(info.full_date.clone()),
            width_dips: 292.0,
            blocks: vec![
                FlyoutBlock::Hero {
                    value: day_progress_percent_text(detail.day_ratio),
                    caption: Some(info.full_date),
                    centered: false,
                    large: false,
                    right_meta: Some(loc::t_fmt(
                        "DayProgressRemaining",
                        &[&detail.remaining_hours.to_string()],
                    )),
                },
                FlyoutBlock::MetricTiles(vec![
                    (
                        elapsed_label,
                        fmt_hm(detail.elapsed_hours, detail.elapsed_mins),
                    ),
                    (
                        remaining_label,
                        fmt_hm(detail.remaining_hours, detail.remaining_mins),
                    ),
                    (
                        month_name.clone(),
                        format!("{}/{}", detail.day_of_month, detail.days_in_month),
                    ),
                    (
                        year_label,
                        format!("{}/{}", detail.day_of_year, detail.days_in_year),
                    ),
                ]),
                FlyoutBlock::Separator,
                FlyoutBlock::ProgressBar {
                    label: loc::t("DayProgressDay"),
                    value_text: day_progress_percent_text(detail.day_ratio),
                    ratio: detail.day_ratio,
                    tone: BarTone::Accent,
                },
                FlyoutBlock::ProgressBar {
                    label: loc::t("DayProgressWeek"),
                    value_text: format!(
                        "{} · {}/7",
                        day_progress_percent_text(detail.week_ratio),
                        detail.week_day_index
                    ),
                    ratio: detail.week_ratio,
                    tone: BarTone::Accent,
                },
                FlyoutBlock::ProgressBar {
                    label: month_name,
                    value_text: format!(
                        "{} · {}/{}",
                        day_progress_percent_text(detail.month_ratio),
                        detail.day_of_month,
                        detail.days_in_month
                    ),
                    ratio: detail.month_ratio,
                    tone: BarTone::Accent,
                },
                FlyoutBlock::ProgressBar {
                    label: loc::t("DayProgressYear"),
                    value_text: format!(
                        "{} · {}/{}",
                        day_progress_percent_text(detail.year_ratio),
                        detail.day_of_year,
                        detail.days_in_year
                    ),
                    ratio: detail.year_ratio,
                    tone: BarTone::Accent,
                },
            ],
        }
    }

    /// Reactive Bluetooth Battery flyout: RF atmosphere, Bluetooth hero header,
    /// per-device color-coded battery progress bars with device type labels,
    /// empty state note, and Refresh + Bluetooth Settings actions.
    pub(crate) fn build_bluetooth_battery_spec(
        &self,
        cfg: &DockSettings,
        devices: &[BluetoothBatteryDevice],
        feedback: Option<&str>,
        is_dark: bool,
    ) -> FlyoutSpec {
        let interval = wireless_poll_secs(cfg);
        let loading = self.bt_battery.lock().is_ok_and(|g| g.loading);
        let kind_overrides = telemetry::parse_bluetooth_kind_overrides(
            setting_value(cfg, "WirelessBatteryKindOverrides").as_ref(),
        );
        let percents: Vec<u32> = devices.iter().map(|d| d.percent).collect();
        let mood = BluetoothMood::from_percents(&percents);
        let atmosphere = SurfaceAtmosphere::Bluetooth(mood);
        let accent = atmosphere.palette(is_dark).accent;
        let alias_for = |d: &BluetoothBatteryDevice| -> String {
            setting_value(cfg, "WirelessDeviceAliases")
                .and_then(|v| {
                    let map = v.as_object()?.clone();
                    map.iter()
                        .find(|(key, _)| key.eq_ignore_ascii_case(&d.id))
                        .or_else(|| map.iter().find(|(key, _)| key.as_str() == d.name))
                        .and_then(|(_, alias)| alias.as_str().map(str::to_owned))
                })
                .unwrap_or_else(|| d.name.clone())
        };

        let subtitle = if devices.is_empty() {
            loc::t("BluetoothNoDevices")
        } else {
            loc::t_fmt(
                "WirelessBatteryConnectedCount",
                &[&devices.len().to_string()],
            )
        };
        let mut blocks: Vec<FlyoutBlock> = vec![FlyoutBlock::HeroHeader {
            glyph: 0xE702,
            glyph_color: accent,
            title: loc::t("BluetoothBattery"),
            subtitle: Some(subtitle),
            right_value: (!devices.is_empty()).then(|| devices.len().to_string()),
        }];

        if devices.is_empty() {
            blocks.push(FlyoutBlock::Note(loc::t("WirelessBatteryNoDevices")));
        } else {
            for d in devices {
                let shown = alias_for(d);
                let stale = !d.is_live()
                    || d.sampled_at
                        .is_none_or(|t| t.elapsed().as_secs() > interval * 2);
                let charging = d.charging && !stale;
                let pct_str = format_percent(d.percent);
                let manual_kind = telemetry::lookup_bluetooth_kind_override(d, &kind_overrides);
                let effective_kind = manual_kind.unwrap_or(d.kind);
                let type_label = telemetry::bluetooth_kind_label(effective_kind);
                let tone = if d.percent < 20 {
                    BarTone::Danger
                } else if d.percent < 40 {
                    BarTone::Warn
                } else {
                    BarTone::Normal
                };
                blocks.push(FlyoutBlock::ProgressBar {
                    label: format!("{shown} · {type_label}"),
                    value_text: if stale {
                        loc::t_fmt("WirelessBatteryStale", &[&pct_str])
                    } else {
                        format!("{pct_str}{}", if charging { " ⚡" } else { "" })
                    },
                    ratio: (d.percent.min(100) as f32) / 100.0,
                    tone,
                });
            }
        }
        if let Some(note) = feedback {
            blocks.push(FlyoutBlock::Note(note.to_owned()));
        } else if loading {
            blocks.push(FlyoutBlock::Note(loc::t("WirelessBatteryRefresh")));
        }
        blocks.push(FlyoutBlock::Separator);
        blocks.push(FlyoutBlock::ButtonBar(vec![
            (1, loc::t("WirelessBatteryRefresh"), false),
            (8, loc::t("QuickBluetoothSettings"), true),
        ]));
        FlyoutSpec {
            atmosphere: Some(atmosphere),
            title: String::new(),
            subtitle: None,
            width_dips: 312.0,
            blocks,
        }
    }

    /// WS-1: `open_widget_flyout`'s return value means "persist settings and reload
    /// them live". Only a real `LiveEvent::Click` / `TextCommit` that actually
    /// changed a setting may return `true`; opening a flyout on hover must never
    /// do so (on the dock UI thread that chain blocks the WH_MOUSE_LL hook owner).
    pub(crate) fn flyout_settings_changed(id: &str, live_change: bool) -> bool {
        live_change && matches!(id, "quicksettings" | "bluetoothbattery" | "media")
    }
}
