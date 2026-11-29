// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
use crate::ui::settings::*;

impl SettingsView {
    // ---- Settings feature panels --------------------------------------------
    pub(crate) fn sync_dock_pins(&mut self) {
        if let Ok(saved) = settings::try_load_from(&settings::settings_path()) {
            self.settings.user_pinned_apps = saved.user_pinned_apps;
            self.settings.user_unpinned_apps = saved.user_unpinned_apps;
            self.settings.user_pinned_background_apps = saved.user_pinned_background_apps;
            self.settings.pin_order = saved.pin_order;
        }
    }

    /// Flushes a debounced write before the window goes away so a quick close cannot lose changes.
    pub(crate) fn flush_pending_save(&mut self, cx: &mut Context<Self>) {
        if self.save_pending {
            self.save_pending = false;
            self.save_generation = self.save_generation.wrapping_add(1);
            self.sync_dock_pins();
            self.save_settings(cx);
        }
    }

    pub(crate) fn save_settings(&mut self, cx: &mut Context<Self>) {
        match settings::save_to(&settings::settings_path(), &self.settings) {
            Ok(()) => {
                self.save_error = None;
                self.saved_widget_state = (
                    self.settings.enabled_widgets.clone(),
                    self.settings.installed_widgets.clone(),
                    self.settings.show_clock_widget,
                    self.settings.show_system_stats_widget,
                    self.settings.show_media,
                );
                notify_docks_reload();
            }
            Err(err) => {
                opentaskbar_core::log::error(format!("Settings save failed: {err}"));
                self.save_error = Some(err.to_string());
            }
        }
        cx.notify();
    }

    pub(crate) fn window_hwnd(window: &Window) -> usize {
        let Ok(handle) = HasWindowHandle::window_handle(window) else {
            return 0;
        };
        match handle.as_raw() {
            RawWindowHandle::Win32(raw) => raw.hwnd.get() as usize,
            _ => 0,
        }
    }

    pub(crate) fn is_dark(&self) -> bool {
        match self.settings.theme {
            AppTheme::Dark => true,
            AppTheme::Light => false,
            AppTheme::System => win32::read_system_is_dark(),
        }
    }

    pub(crate) fn themes_root() -> std::path::PathBuf {
        paths::theme_root()
    }

    pub(crate) fn import_theme(&mut self, cx: &mut Context<Self>) {
        let title = loc::t("ThemePackChooseFile");
        let filter_name = loc::t("ThemePack");
        let Some(archive) = prompt::open_file(&title, &filter_name, "*.ottheme;*.zip") else {
            return;
        };
        if !archive.is_file() {
            self.theme_status = loc::t("ThemePackMissing");
            cx.notify();
            return;
        }
        self.theme_status = match theme_packs::import_theme(&Self::themes_root(), &archive) {
            Ok(id) => loc::t_fmt("ThemePackImported", &[&id]),
            Err(error) => error,
        };
        cx.notify();
    }

    pub(crate) fn export_theme(&mut self, id: &str, cx: &mut Context<Self>) {
        let title = loc::t("ThemePackSaveFile");
        let filter_name = loc::t("ThemePack");
        let default_name = format!("{id}.ottheme");
        let Some(path) = prompt::save_file(&title, &default_name, &filter_name, "*.ottheme") else {
            return;
        };
        self.theme_status = match theme_packs::export_theme(&Self::themes_root(), id, &path) {
            Ok(()) => loc::t("ThemePackExported"),
            Err(error) => error,
        };
        cx.notify();
    }

    pub(crate) fn delete_theme(
        &mut self,
        id: &str,
        window: Option<&Window>,
        cx: &mut Context<Self>,
    ) {
        if theme_packs::is_built_in(id) {
            return;
        }
        let was_active = self.settings.theme_pack.eq_ignore_ascii_case(id);
        match theme_packs::delete_theme(&Self::themes_root(), id) {
            Ok(()) => {
                self.theme_status = loc::t("ThemePackDeleted");
                if was_active {
                    self.settings.theme_pack.clear();
                    self.custom_theme_name.clear();
                    self.custom_theme_name_selection = 0..0;
                    self.apply_theme_change(window, true, cx);
                    return;
                }
            }
            Err(error) => {
                self.theme_status = error;
            }
        }
        cx.notify();
    }

    pub(crate) fn start_hotkey_recording(
        &mut self,
        slot: HotkeySlot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.recording_hotkey.is_some_and(|rec| rec.slot == slot) {
            return;
        }
        let hwnd = Self::window_hwnd(window) as isize;
        if self.recording_hotkey.is_some() {
            self.cancel_hotkey_recording(hwnd, cx);
        }
        self.hotkey_error = None;
        self.open_dropdown = None;
        self.recording_generation = self.recording_generation.wrapping_add(1);
        let generation = self.recording_generation;
        self.recording_hotkey = Some(HotkeyRecording {
            slot,
            modifiers: 0,
            generation,
        });
        hotkey_capture::begin(hwnd);
        cx.notify();

        cx.spawn_in(window, async move |this, cx| {
            let mut ticks: u32 = 0;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
                ticks = ticks.wrapping_add(1);
                let keep_going = this
                    .update(cx, |view, cx| {
                        let active = view.pump_hotkey_capture(generation, hwnd, cx);
                        if active && ticks.is_multiple_of(31) {
                            // ~496 ms watchdog heartbeat so the dock keeps global hotkeys
                            // suspended while Settings is alive and auto-recovers within 2 s on a crash.
                            hotkey_capture::heartbeat(true);
                        }
                        active
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        })
        .detach();
    }

    pub(crate) fn cancel_hotkey_recording(&mut self, hwnd: isize, cx: &mut Context<Self>) {
        if self.recording_hotkey.take().is_some() {
            self.recording_generation = self.recording_generation.wrapping_add(1);
            self.hotkey_error = None;
            hotkey_capture::end(hwnd);
            cx.notify();
        }
    }

    pub(crate) fn pump_hotkey_capture(
        &mut self,
        generation: u64,
        hwnd: isize,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(mut rec) = self.recording_hotkey else {
            return false;
        };
        if rec.generation != generation {
            return false;
        }
        let events = hotkey_capture::drain();
        if events.is_empty() {
            return true;
        }

        let mut dirty = false;
        for event in events {
            match event {
                CaptureEvent::Modifiers(mods) => {
                    if rec.modifiers != mods {
                        rec.modifiers = mods;
                        self.recording_hotkey = Some(rec);
                        dirty = true;
                    }
                }
                CaptureEvent::Cancel => {
                    self.recording_hotkey = None;
                    self.hotkey_error = None;
                    hotkey_capture::end(hwnd);
                    cx.notify();
                    return false;
                }
                CaptureEvent::Chord { modifiers, vk } => {
                    // Bare Esc cancels recording and keeps the previous binding intact.
                    if vk == 0x1B && modifiers == 0 {
                        self.recording_hotkey = None;
                        self.hotkey_error = None;
                        hotkey_capture::end(hwnd);
                        cx.notify();
                        return false;
                    }
                    // Bare Backspace or Delete clears the shortcut (Ctrl+Backspace / Ctrl+Delete
                    // fall through and record as normal chords).
                    if (vk == 0x08 || vk == 0x2E) && modifiers == 0 {
                        rec.slot
                            .set_value(&mut self.settings, "Disabled".to_owned());
                        self.recording_hotkey = None;
                        self.hotkey_error = None;
                        hotkey_capture::end(hwnd);
                        self.auto_save(cx);
                        return false;
                    }
                    match hotkey::HotkeyBinding::try_from_key_event(
                        hotkey::Modifiers(modifiers),
                        vk,
                    ) {
                        Err(err) => {
                            self.hotkey_error = Some((rec.slot, loc::t(err.error_key())));
                            rec.modifiers = modifiers;
                            self.recording_hotkey = Some(rec);
                            dirty = true;
                        }
                        Ok(binding) => {
                            if let Some(conflict_slot) = HotkeySlot::ALL.into_iter().find(|other| {
                                *other != rec.slot
                                    && hotkey::HotkeyBinding::equals_binding(
                                        other.binding(&self.settings).as_ref(),
                                        Some(&binding),
                                    )
                            }) {
                                self.hotkey_error = Some((
                                    rec.slot,
                                    loc::t_fmt(
                                        "HotkeyConflict",
                                        &[&loc::t(conflict_slot.title_key())],
                                    ),
                                ));
                                rec.modifiers = modifiers;
                                self.recording_hotkey = Some(rec);
                                dirty = true;
                            } else {
                                rec.slot.set_value(&mut self.settings, binding.display);
                                self.recording_hotkey = None;
                                self.hotkey_error = None;
                                hotkey_capture::end(hwnd);
                                self.auto_save(cx);
                                return false;
                            }
                        }
                    }
                }
            }
        }

        if dirty {
            cx.notify();
        }
        true
    }

    pub(crate) fn clear_hotkey(
        &mut self,
        slot: HotkeySlot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cancel_hotkey_recording(Self::window_hwnd(window) as isize, cx);
        slot.set_value(&mut self.settings, "Disabled".to_owned());
        if self.hotkey_error.as_ref().is_some_and(|(s, _)| *s == slot) {
            self.hotkey_error = None;
        }
        self.auto_save(cx);
    }

    pub(crate) fn sync_text_buffers_from_settings(&mut self) {}

    // ---- Theme brush picker value helpers -----------------------------------
    // The visual picker edits HSV directly; these helpers keep the preview hex, the
    // selected gradient stop and `design::brush` state in sync.
    pub(crate) fn brush_active_color(&self) -> crate::design::tokens::Rgba {
        if self.brush_mode == BrushMode::Gradient
            && let Some(stop) = self.brush_stops.get(self.brush_selected_stop)
        {
            *stop
        } else {
            self.brush_hsv.to_rgba(self.brush_alpha)
        }
    }

    pub(crate) fn brush_active_hsv(&self) -> Hsv {
        Hsv::from(self.brush_active_color())
    }

    pub(crate) fn set_brush_hsv(&mut self, hsv: Hsv, cx: &mut Context<Self>) {
        self.brush_hsv = hsv;
        let color = hsv.to_rgba(self.brush_alpha);
        if self.brush_mode == BrushMode::Gradient
            && let Some(stop) = self.brush_stops.get_mut(self.brush_selected_stop)
        {
            *stop = color;
        }
        self.brush_hex = color.hex();
        cx.notify();
    }

    pub(crate) fn set_brush_alpha(&mut self, alpha: u8, cx: &mut Context<Self>) {
        self.brush_alpha = alpha;
        self.brush_hex = self.brush_hsv.to_rgba(alpha).hex();
        cx.notify();
    }

    pub(crate) fn move_brush_stop(&mut self, from: usize, to: usize, cx: &mut Context<Self>) {
        let target = reorder_gradient_stop(&mut self.brush_stops, from, to);
        self.brush_selected_stop = target;
        if let Some(stop) = self.brush_stops.get(target).copied() {
            self.brush_hsv = Hsv::from(stop);
            self.brush_hex = stop.hex();
        }
        cx.notify();
    }

    pub(crate) fn add_brush_stop(&mut self, cx: &mut Context<Self>) {
        if self.brush_stops.len() >= MAX_GRADIENT_STOPS {
            return;
        }
        let color = self.brush_hsv.to_rgba(self.brush_alpha);
        let at = (self.brush_selected_stop + 1).min(self.brush_stops.len());
        self.brush_stops.insert(at, color);
        self.brush_selected_stop = at;
        cx.notify();
    }

    pub(crate) fn remove_brush_stop(&mut self, cx: &mut Context<Self>) {
        if self.brush_stops.len() <= 2 {
            return;
        }
        let at = self.brush_selected_stop.min(self.brush_stops.len() - 1);
        self.brush_stops.remove(at);
        self.brush_selected_stop = at.saturating_sub(1);
        if let Some(stop) = self.brush_stops.get(self.brush_selected_stop) {
            self.brush_hsv = Hsv::from(*stop);
        }
        cx.notify();
    }

    pub(crate) fn edit_border_color(&mut self, surface: usize, cx: &mut Context<Self>) {
        self.open_brush_picker(BrushPickerTarget::BorderSurface(surface), cx);
    }

    /// Edits the `DynamicIslandBackgroundColor` hex string. Reads go through the typed field
    /// with the legacy `extra` fallback so an older settings.json stays visible in this editor.
    pub(crate) fn edit_island_background_color(&mut self, cx: &mut Context<Self>) {
        let current = self
            .settings
            .dynamic_island_background_hex()
            .unwrap_or_default()
            .to_owned();
        let title = loc::t("DynamicIslandBackground");
        let hint = loc::t("DynamicIslandBackgroundDescription");
        let is_dark = self.is_dark();
        let Some(text) = prompt::ask_name(0, is_dark, &title, &hint, &current) else {
            return;
        };
        let text = text.trim().to_owned();
        if text.is_empty() {
            self.settings.dynamic_island_background_color = None;
            self.auto_save(cx);
            return;
        }
        let Some(parsed) = TokenRgba::from_hex(&text).filter(|_| parse_hex_color(&text).is_some())
        else {
            return;
        };
        let normalized = format!("#{:02X}{:02X}{:02X}", parsed.r, parsed.g, parsed.b);
        self.settings.dynamic_island_background_color = Some(normalized);
        self.auto_save(cx);
    }

    #[allow(clippy::too_many_arguments)] // merged WS-E settings row helper signature
    pub(crate) fn surface_row(
        &self,
        t: &UiTheme,
        cx: &mut Context<Self>,
        id: &str,
        row_id: &'static str,
        label: String,
        current: SurfaceBackground,
        apply: fn(&mut DockSettings, SurfaceBackground),
    ) -> AnyElement {
        let dd = self.enum_dropdown_win(
            id,
            t,
            vec![
                (loc::t("SurfaceGlass"), SurfaceBackground::Glass),
                (loc::t("SurfaceSolid"), SurfaceBackground::Solid),
                (loc::t("SurfaceNone"), SurfaceBackground::None),
                (loc::t("SurfaceTrueBlack"), SurfaceBackground::TrueBlack),
            ],
            current,
            move |this, background, win, cx| {
                apply(&mut this.settings, background);
                this.sync_settings_glass(win);
                this.auto_save(cx);
            },
            cx,
        );
        let glyph = match id {
            "surf-dock" => "\u{E90E}",
            "surf-menu" => "\u{E700}",
            "surf-widget" => "\u{F246}",
            "surf-settings" => "\u{E713}",
            _ => "\u{E81E}",
        };
        self.target_row(row_id, t, Some(glyph), label, dd)
    }

    /// One independent opacity row per surface (dock / menu / widget / settings).
    ///
    /// NOTE(WS-D): WS-B adds `SurfaceStyle::set_opacity(kind, f64)`. Until that API lands in
    /// this worktree, the live preview goes through the existing per-surface
    /// `ThemeManager::set_surface(kind, background, opacity)`; persistence uses the matching
    /// `DockSettings` typed opacity field read by `design::theme::style_from_settings`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn surface_opacity_row(
        &self,
        t: &UiTheme,
        cx: &mut Context<Self>,
        row_id: &'static str,
        slider_id: &'static str,
        kind: SurfaceKind,
        label: String,
        background: SurfaceBackground,
        current: f64,
    ) -> AnyElement {
        let glyph = match kind {
            SurfaceKind::Dock => "\u{E90E}",
            SurfaceKind::Menu => "\u{E700}",
            SurfaceKind::Widget => "\u{F246}",
            SurfaceKind::Settings => "\u{E713}",
        };
        self.target_row(
            row_id,
            t,
            Some(glyph),
            label,
            live_slider(
                slider_id,
                t,
                ((current as f32) - 0.2) / 0.8,
                17,
                {
                    let pct = (current * 100.0).round() as i32;
                    loc::t_fmt("OpacityPercent", &[&pct.to_string()])
                },
                move |i| {
                    let entity = cx.entity().downgrade();
                    std::rc::Rc::new(move |win, app| {
                        let _ = entity.update(app, |this, cx| {
                            let next = (0.20 + (i as f64) * 0.05).clamp(0.20, 1.0);
                            let (old, target) = match kind {
                                SurfaceKind::Dock => {
                                    (this.settings.dock_opacity, &mut this.settings.dock_opacity)
                                }
                                SurfaceKind::Menu => {
                                    (this.settings.menu_opacity, &mut this.settings.menu_opacity)
                                }
                                SurfaceKind::Widget => (
                                    this.settings.widget_opacity,
                                    &mut this.settings.widget_opacity,
                                ),
                                SurfaceKind::Settings => (
                                    this.settings.settings_opacity,
                                    &mut this.settings.settings_opacity,
                                ),
                            };
                            let changed = (old - next).abs() > 0.001;
                            *target = next;
                            let _ = ThemeManager::set_surface(kind, background, next);
                            if kind == SurfaceKind::Settings {
                                this.sync_settings_glass(win);
                            }
                            if changed {
                                this.auto_save(cx);
                            } else {
                                cx.notify();
                            }
                        });
                    })
                },
            ),
        )
    }

    pub(crate) fn check_updates(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.update_status = loc::t("QuickLoading");
        self.update_release = None;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async { update::find_newer_packaged_guard() })
                .await;
            let _ = this.update(cx, |view, cx| {
                match result {
                    Ok(Some(release)) => {
                        view.update_status = loc::t_fmt("UpdateAvailable", &[&release.version]);
                        view.update_release = Some(release);
                    }
                    Ok(None) => {
                        view.update_status =
                            loc::t_fmt("UpdateCurrent", &[update::DISPLAY_VERSION]);
                    }
                    Err(()) => view.update_status = loc::t("ErrorUpdateCheck"),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn download_update(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(release) = self.update_release.clone() else {
            return;
        };
        self.update_status = loc::t_fmt("UpdateDownloading", &[&release.version]);
        cx.notify();
        let task_release = release.clone();
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    update::apply_in_place(&update::DetailedRelease::from(&task_release))
                })
                .await;
            let _ = this.update(cx, |view, cx| {
                if result.success {
                    let title = loc::t("UpdateAvailableTitle");
                    let body = loc::t_fmt("UpdateToastBody", &[&release.version]);
                    let action = loc::t_fmt("UpdateDownload", &[&release.version]);
                    toast::show_update_toast(&title, &body, &action, &release.url);
                    // Release this process's lock so the updater can replace the executable.
                    std::process::exit(0);
                } else {
                    let key = result.error_key.unwrap_or("UpdateFailed");
                    view.update_status = if key.is_empty() {
                        loc::t("UpdateFailed")
                    } else {
                        loc::t(key)
                    };
                }
                cx.notify();
            });
        })
        .detach();
    }
}
