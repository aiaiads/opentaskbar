// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
// Legacy lint debt in this module; new code must satisfy the workspace lints.
#![allow(clippy::map_unwrap_or)]
use crate::ui::settings::*;

impl SettingsView {
    pub(crate) fn new(settings: DockSettings, window: &mut Window, cx: &mut Context<Self>) -> Self {
        fonts::apply_settings(&settings);
        sync_from_settings(&settings);
        let focus = cx.focus_handle();
        focus.focus(window);
        let mut widget_runtime = widgets::WidgetRuntime::default();
        widget_runtime.tick(&settings);
        let is_dark = match settings.theme {
            AppTheme::Dark => true,
            AppTheme::Light => false,
            AppTheme::System => win32::read_system_is_dark(),
        };
        let (tint_rgb, rim_rgb) = theme_surface_tint("SettingsBackground", "AccentBrush");
        let glass_cfg = SpatialGlassConfig::from_settings(
            &settings,
            settings.settings_background,
            settings.settings_opacity,
            is_dark,
            false,
        )
        .with_theme_tint(tint_rgb, rim_rgb);
        let hwnd = configure_settings_glass_hwnd(window, is_dark, glass_cfg.enabled);
        // Rounded Win11 chrome / no phantom NC skirt (after the backdrop margins are set),
        // the real app icon and the cross-process single-instance marker.
        window_chrome::apply_window_chrome(hwnd);
        window_chrome::apply_app_icon(hwnd);
        window_chrome::mark_settings_window(hwnd);
        let initial_glass_hwnd_state = Some((is_dark, glass_cfg.enabled));
        let mut spatial_glass = if glass_cfg.enabled {
            SpatialGlassHost::attach(hwnd, false, glass_cfg)
        } else {
            None
        };
        if let Some(ref mut g) = spatial_glass {
            let dpi = win32::dpi_scale(hwnd);
            let vp = window.viewport_size();
            // The window may be clamped below WIN_W×WIN_H to fit the work area: use the
            // real viewport so the glass rim matches the visible window edge.
            let w_px = (f32::from(vp.width) * dpi).max(2.0);
            let h_px = (f32::from(vp.height) * dpi).max(2.0);
            let radius_px = (settings_corner_radius(window_chrome::is_windows_11()) * dpi).round();
            g.sync_rect(0.0, 0.0, w_px, h_px, radius_px, dpi, 0.0, 0.0);
        }
        let installed_fonts = fonts::installed_fonts().to_vec();
        let saved_city = settings.weather_city.clone();
        let weather_city = if saved_city.trim().is_empty() {
            weather_fallback_city().to_owned()
        } else {
            saved_city.clone()
        };
        let weather_country = weather_country_for(&weather_city);
        let weather_cities = city_list(&weather_country);
        let city_name = weather_city.split(", ").next().unwrap_or(&weather_city);
        let weather_city_index = weather_cities
            .iter()
            .position(|c| c.eq_ignore_ascii_case(city_name))
            .unwrap_or(0);
        let accent = crate::design::active_palette(is_dark).accent;
        let brush_color = crate::design::tokens::Rgba::from_rgb(accent.0, accent.1, accent.2);
        let (startup_enabled, startup_error) = startup_registration::read();
        let mut ai_secret_focus = HashMap::new();
        for meta in widgets::telemetry::AI_PROVIDERS {
            ai_secret_focus.insert(meta.id, cx.focus_handle());
        }
        let initial_theme_name = if !settings.theme_pack.trim().is_empty()
            && !theme_packs::is_built_in(&settings.theme_pack)
        {
            theme_packs::ThemePack::load(&Self::themes_root().join(&settings.theme_pack))
                .map(|p| p.display_name().to_owned())
                .unwrap_or_else(|_| settings.theme_pack.clone())
        } else {
            String::new()
        };
        let initial_theme_name_len = initial_theme_name.encode_utf16().count();
        let saved_widget_state = (
            settings.enabled_widgets.clone(),
            settings.installed_widgets.clone(),
            settings.show_clock_widget,
            settings.show_system_stats_widget,
            settings.show_media,
        );
        let mut view = Self {
            page: SettingsPage::Dock,
            focus,
            search_text: String::new(),
            search_selection: 0..0,
            search_focus: cx.focus_handle(),
            custom_theme_name: initial_theme_name,
            custom_theme_name_selection: initial_theme_name_len..initial_theme_name_len,
            custom_theme_name_focus: cx.focus_handle(),
            advanced_tokens_open: false,
            ai_secret_buffers: HashMap::new(),
            ai_secret_selections: HashMap::new(),
            ai_secret_focus,
            ai_test_status: HashMap::new(),
            ai_testing: HashSet::new(),
            settings,
            widget_runtime,
            expanded_widget: None,
            open_dropdown: None,
            startup_enabled,
            startup_status: startup_error.map(loc::t).unwrap_or_default(),
            scroll_handle: ScrollHandle::new(),
            highlight_row: None,
            scroll_anchor: None,
            save_error: None,
            installed_fonts,
            font_picker: SearchableDropdownState::new(),
            font_picker_focus: cx.focus_handle(),
            recording_hotkey: None,
            recording_generation: 0,
            hotkey_error: None,
            theme_status: String::new(),
            save_pending: false,
            save_generation: 0,
            saved_widget_state,
            update_status: String::new(),
            update_release: None,
            widget_panel: None,
            panel_opened_at: None,
            flyout_preview: true,
            backup_status: String::new(),
            backup_preview: None,
            weather_country,
            weather_cities,
            weather_city_index,
            country_picker: SearchableDropdownState::new(),
            city_picker: SearchableDropdownState::new(),
            country_picker_focus: cx.focus_handle(),
            city_picker_focus: cx.focus_handle(),
            weather_auto_applied: false,
            theme_category: 0,
            token_name: "AccentBrush".to_owned(),
            token_apply_status: loc::t("TokenApplyHint"),
            brush_picker_open: false,
            brush_picker_target: BrushPickerTarget::ThemeToken,
            brush_hex_focus: cx.focus_handle(),
            brush_mode: BrushMode::Solid,
            brush_hsv: Hsv::from(brush_color),
            brush_alpha: brush_color.a,
            brush_angle: 90.0,
            brush_stops: GradientSpec::from_endpoints(brush_color.darken(0.35), brush_color, 90.0)
                .stops,
            brush_selected_stop: 0,
            brush_hex: brush_color.hex(),
            spatial_glass,
            last_glass_hwnd_state: initial_glass_hwnd_state,
            ai_status: loc::t(if cursor_auth::has_session() {
                "AiCursorSignedIn"
            } else {
                "AiCursorNotSignedIn"
            }),
        };
        // Populate countries and the selected country's cities in the background; flags are
        // bundled, so the picker needs no network for images.
        view.refresh_weather_countries(cx);
        view.refresh_weather_cities(cx);
        if saved_city.trim().is_empty() {
            view.auto_detect_location(cx);
        }
        view
    }

    pub(crate) fn focused_text_field(&self, window: &Window) -> ActiveTextField {
        if self.custom_theme_name_focus.is_focused(window) {
            return ActiveTextField::CustomThemeName;
        }
        for (&provider_id, handle) in &self.ai_secret_focus {
            if handle.is_focused(window) {
                return ActiveTextField::AiSecret(provider_id);
            }
        }
        ActiveTextField::Search
    }

    pub(crate) fn text_field_ref(&self, field: ActiveTextField) -> (&str, Range<usize>) {
        match field {
            ActiveTextField::Search => (self.search_text.as_str(), self.search_selection.clone()),
            ActiveTextField::CustomThemeName => (
                self.custom_theme_name.as_str(),
                self.custom_theme_name_selection.clone(),
            ),
            ActiveTextField::AiSecret(pid) => {
                let text = self
                    .ai_secret_buffers
                    .get(pid)
                    .map(String::as_str)
                    .unwrap_or("");
                let len = text.encode_utf16().count();
                let sel = self
                    .ai_secret_selections
                    .get(pid)
                    .cloned()
                    .unwrap_or(len..len);
                (text, sel)
            }
        }
    }

    pub(crate) fn replace_text_field_range(
        &mut self,
        field: ActiveTextField,
        range: Range<usize>,
        text: &str,
    ) {
        // Strip newlines from single-line inputs (e.g. pasted API keys or theme names).
        let clean: String = text
            .chars()
            .filter(|ch| !matches!(ch, '\r' | '\n'))
            .collect();
        let (buf, sel) = match field {
            ActiveTextField::Search => (&mut self.search_text, &mut self.search_selection),
            ActiveTextField::CustomThemeName => (
                &mut self.custom_theme_name,
                &mut self.custom_theme_name_selection,
            ),
            ActiveTextField::AiSecret(pid) => {
                let buf = self.ai_secret_buffers.entry(pid).or_default();
                let len = buf.encode_utf16().count();
                let sel = self.ai_secret_selections.entry(pid).or_insert(len..len);
                (buf, sel)
            }
        };
        let len = buf.encode_utf16().count();
        let start = range.start.min(len);
        let end = range.end.clamp(start, len);
        let start_byte = Self::byte_index_for_utf16(buf, start);
        let end_byte = Self::byte_index_for_utf16(buf, end);

        let mut next = String::with_capacity(buf.len() + clean.len());
        next.push_str(&buf[..start_byte]);
        next.push_str(&clean);
        next.push_str(&buf[end_byte..]);

        let cursor = start + clean.encode_utf16().count();
        *buf = next;
        *sel = cursor..cursor;
        if field == ActiveTextField::Search {
            // Any edit means the user is searching again; the previous jump marker is stale.
            self.highlight_row = None;
            self.scroll_anchor = None;
        }
    }

    pub(crate) fn handle_text_field_key_down(
        &mut self,
        field: ActiveTextField,
        event: &KeyDownEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = event.keystroke.key.as_str();
        if event.keystroke.modifiers.control {
            if key.eq_ignore_ascii_case("v") {
                if let Some(pasted) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    let (_, sel) = self.text_field_ref(field);
                    self.replace_text_field_range(field, sel, &pasted);
                    cx.notify();
                }
                return true;
            }
            if key.eq_ignore_ascii_case("a") {
                let (text, _) = self.text_field_ref(field);
                let len = text.encode_utf16().count();
                match field {
                    ActiveTextField::Search => self.search_selection = 0..len,
                    ActiveTextField::CustomThemeName => self.custom_theme_name_selection = 0..len,
                    ActiveTextField::AiSecret(pid) => {
                        self.ai_secret_selections.insert(pid, 0..len);
                    }
                }
                cx.notify();
                return true;
            }
        }
        match key {
            "backspace" => {
                let (text, sel) = self.text_field_ref(field);
                let len = text.encode_utf16().count();
                let end = sel.end.min(len);
                if end > sel.start {
                    self.replace_text_field_range(field, sel.start..end, "");
                } else if end > 0 {
                    self.replace_text_field_range(field, end - 1..end, "");
                }
                cx.notify();
                true
            }
            "delete" => {
                let (text, sel) = self.text_field_ref(field);
                let len = text.encode_utf16().count();
                let start = sel.start.min(len);
                let end = sel.end.clamp(start, len);
                if end > start {
                    self.replace_text_field_range(field, start..end, "");
                } else if start < len {
                    self.replace_text_field_range(field, start..start + 1, "");
                }
                cx.notify();
                true
            }
            _ => false,
        }
    }

    pub(crate) fn byte_index_for_utf16(text: &str, offset: usize) -> usize {
        let mut units = 0;
        for (index, ch) in text.char_indices() {
            if units >= offset {
                return index;
            }
            units += ch.len_utf16();
        }
        text.len()
    }

    pub(crate) fn clear_search(&mut self) {
        self.search_text.clear();
        self.search_selection = 0..0;
    }

    /// Render a searchable setting row. The stable `id` is shared with the search catalog;
    /// highlight and scroll anchor are attached only while this row is the active target.
    pub(crate) fn target_row(
        &self,
        id: &'static str,
        t: &UiTheme,
        icon: Option<&'static str>,
        title: impl Into<SharedString>,
        control: impl IntoElement,
    ) -> AnyElement {
        if let Some(desc_key) = setting_description_key(id) {
            return self.target_row_desc(id, t, icon, title, loc::t(desc_key), control);
        }
        let highlighted = self.highlight_row.as_deref() == Some(id);
        let anchor = if highlighted {
            self.scroll_anchor.clone()
        } else {
            None
        };
        setting_row_with_id(id, t, anchor, highlighted, icon, title, control).into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn target_row_desc(
        &self,
        id: &'static str,
        t: &UiTheme,
        icon: Option<&'static str>,
        title: impl Into<SharedString>,
        description: impl Into<SharedString>,
        control: impl IntoElement,
    ) -> AnyElement {
        let highlighted = self.highlight_row.as_deref() == Some(id);
        let anchor = if highlighted {
            self.scroll_anchor.clone()
        } else {
            None
        };
        setting_row_with_id_desc(
            id,
            t,
            anchor,
            highlighted,
            icon,
            title,
            description,
            control,
        )
        .into_any_element()
    }
}

impl SettingsView {
    /// Resolved once per render; `AppTheme::System` reads the registry, so widget preview cards
    /// must reuse this value instead of re-reading it for every card.
    pub(crate) fn resolve_is_dark(&self) -> bool {
        match self.settings.theme {
            AppTheme::Dark => true,
            AppTheme::Light => false,
            AppTheme::System => win32::read_system_is_dark(),
        }
    }

    /// `WidgetPanelHost`: Escape/focus return plus 300 ms suppress after close.
    pub(crate) fn close_widget_panel(&mut self, window: &mut Window) {
        if self.widget_panel.take().is_some() {
            self.panel_opened_at = Some(Instant::now());
            self.focus.focus(window);
        }
    }

    pub(crate) fn auto_save(&mut self, cx: &mut Context<Self>) {
        let current_widget_state = (
            self.settings.enabled_widgets.clone(),
            self.settings.installed_widgets.clone(),
            self.settings.show_clock_widget,
            self.settings.show_system_stats_widget,
            self.settings.show_media,
        );
        if current_widget_state == self.saved_widget_state
            && let Ok(saved) = settings::try_load_from(&settings::settings_path())
        {
            self.settings.enabled_widgets = saved.enabled_widgets;
            self.settings.installed_widgets = saved.installed_widgets;
            self.settings.show_clock_widget = saved.show_clock_widget;
            self.settings.show_system_stats_widget = saved.show_system_stats_widget;
            self.settings.show_media = saved.show_media;
        }
        self.widget_runtime.tick(&self.settings);
        self.save_pending = true;
        self.save_generation = self.save_generation.wrapping_add(1);
        let generation = self.save_generation;
        cx.notify();
        cx.spawn(async move |this, cx| {
            // True trailing-edge debounce: only the final generation after a 250 ms quiet window flushes.
            cx.background_executor()
                .timer(Duration::from_millis(250))
                .await;
            let _ = this.update(cx, |view, cx| {
                if view.save_pending && view.save_generation == generation {
                    view.save_pending = false;
                    view.sync_dock_pins();
                    view.save_settings(cx);
                }
            });
        })
        .detach();
    }

    pub(crate) fn save_immediately(&mut self, cx: &mut Context<Self>) {
        self.widget_runtime.tick(&self.settings);
        self.save_pending = false;
        self.save_generation = self.save_generation.wrapping_add(1);
        self.sync_dock_pins();
        self.save_settings(cx);
    }

    // ---- WidgetPanelHost -----------------------------------------------------
    pub(crate) fn preview_flyout(&self, id: &str, owner_hwnd: usize) {
        if !self.flyout_preview {
            return;
        }
        use crate::ui::flyout::{FlyoutBlock, FlyoutSpec, show_flyout};
        let is_dark = self.resolve_is_dark();
        let (anchor_x, anchor_y) =
            window_chrome::window_flyout_anchor(owner_hwnd).unwrap_or((0, 0));
        let spec = FlyoutSpec {
            title: loc::t_fmt("FlyoutDemoTitle", &[id]),
            subtitle: Some(loc::t("FlyoutDemoSubtitle")),
            width_dips: 320.0,
            blocks: vec![
                FlyoutBlock::Hero {
                    value: loc::t("UiFontPreview"),
                    caption: Some(loc::t("FlyoutDemoCaption")),
                    centered: false,
                    large: true,
                    right_meta: None,
                },
                FlyoutBlock::SeekSlider {
                    id: 1,
                    label: loc::t("Position"),
                    position_secs: 42,
                    duration_secs: 180,
                    ratio: 42.0 / 180.0,
                },
                FlyoutBlock::Chart {
                    label: loc::t("FlyoutDemoTrend"),
                    series: vec![(loc::t("FlyoutDemoLive"), vec![0.2, 0.5, 0.35, 0.8, 0.6])],
                    accent: (0x2d, 0xd4, 0xbf),
                },
                FlyoutBlock::IconBar {
                    buttons: vec![(2, loc::t("Reset"), 0xE72C, false)],
                },
            ],
        };
        // Own modal message loop: run it off the GPUI thread to avoid nesting loops.
        std::thread::spawn(move || {
            let _ = show_flyout(owner_hwnd, is_dark, anchor_x, anchor_y, spec);
        });
    }

    pub(crate) fn preview_widget_flyout(&mut self, id: &str, owner_hwnd: usize) {
        let is_dark = self.resolve_is_dark();
        let (anchor_x, anchor_y) =
            window_chrome::window_flyout_anchor(owner_hwnd).unwrap_or((0, 0));
        self.widget_runtime.tick(&self.settings);
        let spec = self.widget_runtime.live_spec(id, &self.settings, is_dark);
        std::thread::spawn(move || {
            let _ = crate::ui::flyout::show_flyout(owner_hwnd, is_dark, anchor_x, anchor_y, spec);
        });
    }

    pub(crate) fn render_widget_panel_overlay(
        &self,
        t: &UiTheme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let id = self.widget_panel?;
        let accent = t.accent;
        Some(
            div()
                .id("widget-panel-host")
                .absolute()
                .inset_0()
                // Keep the scrim inside the rounded window outline.
                .rounded(px(settings_corner_radius(window_chrome::is_windows_11())))
                .flex()
                .items_center()
                .justify_center()
                .bg(rgba(0x9900_0000))
                .child(
                    div()
                        .w(px(460.0))
                        .max_w_full()
                        .p(px(18.0))
                        .flex()
                        .flex_col()
                        .gap(px(14.0))
                        .rounded(px(14.0))
                        .bg(rgba(t.surface))
                        .border_1()
                        .border_color(rgba(accent))
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_size(px(fonts::scaled_size(16.0)))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .child(widgets::widget_name(id)),
                                )
                                .child(button(
                                    "btn-panel-close",
                                    t,
                                    loc::t("Close"),
                                    ButtonVariant::Secondary,
                                    cx.listener(|this, _, window, cx| {
                                        this.close_widget_panel(window);
                                        cx.notify();
                                    }),
                                )),
                        )
                        .child(
                            div()
                                .text_size(px(fonts::scaled_size(12.0)))
                                .text_color(rgba(t.text_secondary))
                                .child(loc::t("WidgetPanelHint")),
                        ),
                )
                .into_any_element(),
        )
    }
}
