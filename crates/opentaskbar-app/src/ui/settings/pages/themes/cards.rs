// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
// Legacy lint debt in this module; new code must satisfy the workspace lints.
#![allow(clippy::assigning_clones, clippy::redundant_closure_for_method_calls)]
use crate::ui::settings::*;

use crate::ui::settings::pages::themes::ThemeCardSpec;

impl SettingsView {
    pub(crate) fn render_theme_card(
        &self,
        t: &UiTheme,
        spec: ThemeCardSpec,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ThemeCardSpec {
            id,
            title,
            is_built_in,
            swatches,
            preserve_original_icons,
        } = spec;
        let active = match &id {
            None => self.settings.theme_pack.trim().is_empty(),
            Some(pack_id) => self.settings.theme_pack.eq_ignore_ascii_case(pack_id),
        };
        let card_id = id.as_deref().unwrap_or("windows-default").to_owned();
        let border_col = if active { t.accent } else { t.border };
        let card_hover = t.surface_hover;

        // Mini dock preview bar computed from the theme's 5 swatches
        let mini_dock = div()
            .w_full()
            .h(px(46.0))
            .rounded(px(9.0))
            .bg(rgba(swatches.card.to_gpui()))
            .border_1()
            .border_color(rgba(swatches.border.to_gpui()))
            .flex()
            .items_center()
            .justify_center()
            .px(px(10.0))
            .child(
                div()
                    .h(px(26.0))
                    .px(px(8.0))
                    .rounded(px(8.0))
                    .bg(rgba(swatches.surface.to_gpui()))
                    .border_1()
                    .border_color(rgba(swatches.border.to_gpui()))
                    .flex()
                    .items_center()
                    .gap(px(5.0))
                    .child(
                        div()
                            .size(px(10.0))
                            .rounded(px(3.0))
                            .bg(rgba(swatches.accent.to_gpui())),
                    )
                    .child(
                        div()
                            .size(px(10.0))
                            .rounded(px(3.0))
                            .bg(rgba(swatches.text.with_alpha(0x55).to_gpui())),
                    )
                    .child(
                        div()
                            .size(px(10.0))
                            .rounded(px(3.0))
                            .bg(rgba(swatches.text.with_alpha(0x33).to_gpui())),
                    )
                    .child(
                        div()
                            .w(px(1.0))
                            .h(px(12.0))
                            .bg(rgba(swatches.border.to_gpui())),
                    )
                    .child(
                        div()
                            .px(px(5.0))
                            .h(px(14.0))
                            .rounded(px(4.0))
                            .bg(rgba(swatches.card.to_gpui()))
                            .flex()
                            .items_center()
                            .child(
                                div()
                                    .w(px(18.0))
                                    .h(px(3.0))
                                    .rounded(px(1.5))
                                    .bg(rgba(swatches.text.to_gpui())),
                            ),
                    ),
            );

        // 5-color swatch strip
        let swatch_strip = div()
            .w_full()
            .h(px(7.0))
            .rounded(px(3.5))
            .overflow_hidden()
            .border_1()
            .border_color(rgba(t.border))
            .flex()
            .children(
                [
                    swatches.surface,
                    swatches.card,
                    swatches.accent,
                    swatches.text,
                    swatches.border,
                ]
                .into_iter()
                .map(|c| div().flex_1().h_full().bg(rgba(c.to_gpui()))),
            );

        // Direct one-click Apply / Active control
        let apply_control: AnyElement = if active {
            badge(t, format!("✓ {}", loc::t("ThemeActive")), true).into_any_element()
        } else {
            let apply_id = id.clone();
            let apply_title = title.clone();
            compact_card_button(
                SharedString::from(format!("theme-apply-{card_id}")),
                t,
                loc::t("ThemeApply"),
                true,
                cx.listener(move |this, _, win, cx| {
                    this.open_dropdown = None;
                    this.settings.theme_pack = apply_id.clone().unwrap_or_default();
                    if let Some(ref pid) = apply_id
                        && !theme_packs::is_built_in(pid)
                    {
                        this.custom_theme_name = apply_title.clone();
                        let len = this.custom_theme_name.encode_utf16().count();
                        this.custom_theme_name_selection = len..len;
                    } else {
                        this.custom_theme_name.clear();
                        this.custom_theme_name_selection = 0..0;
                    }
                    persist_theme_tokens(&mut this.settings, Map::new());
                    this.apply_theme_change(Some(win), true, cx);
                }),
            )
            .into_any_element()
        };

        // Compact `⋮` action menu for installed theme packs
        let menu_control: Option<AnyElement> = id.as_ref().map(|pack_id| {
            let entity = cx.entity().downgrade();
            let edit_action: DropdownSelectHandler = {
                let entity = entity.clone();
                let pid = pack_id.clone();
                let display_title = title.clone();
                std::rc::Rc::new(move |win, app| {
                    let _ = entity.update(app, |this, cx| {
                        this.open_dropdown = None;
                        if is_built_in {
                            let clone_name = loc::t_fmt("ThemeNewEditableName", &[&display_title]);
                            match theme_packs::create_theme_named(
                                &clone_name,
                                None,
                                Some(&pid),
                                true,
                            ) {
                                Ok(cloned) => {
                                    this.settings.theme_pack = cloned.id.clone();
                                    this.custom_theme_name = cloned.display_name().to_owned();
                                    let len = this.custom_theme_name.encode_utf16().count();
                                    this.custom_theme_name_selection = len..len;
                                    this.theme_status = loc::t("ThemePackCreated");
                                    this.apply_theme_change(Some(win), true, cx);
                                }
                                Err(err) => {
                                    this.theme_status = loc::t_fmt("ThemeCreationFailed", &[&err]);
                                    cx.notify();
                                }
                            }
                        } else {
                            this.settings.theme_pack = pid.clone();
                            this.custom_theme_name = display_title.clone();
                            let len = this.custom_theme_name.encode_utf16().count();
                            this.custom_theme_name_selection = len..len;
                            this.apply_theme_change(Some(win), true, cx);
                        }
                        this.custom_theme_name_focus.focus(win);
                    });
                })
            };
            let duplicate_action: DropdownSelectHandler = {
                let entity = entity.clone();
                let pid = pack_id.clone();
                std::rc::Rc::new(move |_win, app| {
                    let _ = entity.update(app, |this, cx| {
                        this.open_dropdown = None;
                        this.theme_status =
                            match theme_packs::create_theme(Some(&pid), preserve_original_icons) {
                                Ok(_) => loc::t("ThemePackDuplicated"),
                                Err(err) => loc::t_fmt("ThemeCreationFailed", &[&err]),
                            };
                        cx.notify();
                    });
                })
            };
            let export_action: DropdownSelectHandler = {
                let entity = entity.clone();
                let pid = pack_id.clone();
                std::rc::Rc::new(move |_win, app| {
                    let _ = entity.update(app, |this, cx| {
                        this.open_dropdown = None;
                        this.export_theme(&pid, cx);
                    });
                })
            };
            let mut options = vec![
                DropdownOption {
                    label: SharedString::from(loc::t("Edit")),
                    flag_path: None,
                    glyph: Some("\u{E70F}"),
                    selected: false,
                    on_select: edit_action,
                },
                DropdownOption {
                    label: SharedString::from(loc::t("ThemePackDuplicate")),
                    flag_path: None,
                    glyph: Some("\u{E8C8}"),
                    selected: false,
                    on_select: duplicate_action,
                },
                DropdownOption {
                    label: SharedString::from(loc::t("ThemePackExport")),
                    flag_path: None,
                    glyph: Some("\u{EDE1}"),
                    selected: false,
                    on_select: export_action,
                },
            ];
            if !is_built_in {
                let pid = pack_id.clone();
                let delete_action: DropdownSelectHandler = std::rc::Rc::new(move |win, app| {
                    let _ = entity.update(app, |this, cx| {
                        this.open_dropdown = None;
                        this.delete_theme(&pid, Some(win), cx);
                    });
                });
                options.push(DropdownOption {
                    label: SharedString::from(loc::t("ThemePackDelete")),
                    flag_path: None,
                    glyph: Some("\u{E74D}"),
                    selected: false,
                    on_select: delete_action,
                });
            }
            self.make_icon_action_menu(format!("theme-actions-{pack_id}"), t, options, cx)
                .into_any_element()
        });

        div()
            .id(SharedString::from(format!("theme-card-{card_id}")))
            .flex_1()
            .min_w_0()
            .p(px(11.0))
            .rounded(px(11.0))
            .bg(rgba(t.surface))
            .border_1()
            .border_color(rgba(border_col))
            .hover(move |s| s.bg(rgba(card_hover)))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(mini_dock)
            .child(swatch_strip)
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(6.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .text_size(px(fonts::scaled_size(12.5)))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(rgba(t.text_primary))
                                    .child(title),
                            )
                            .child(
                                div()
                                    .text_size(px(fonts::scaled_size(10.0)))
                                    .text_color(rgba(t.text_secondary))
                                    .child(loc::t(if is_built_in {
                                        "ThemeBuiltInBadge"
                                    } else {
                                        "ThemeCustomBadge"
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap(px(5.0))
                            .child(apply_control)
                            .when_some(menu_control, |row, menu| row.child(menu)),
                    ),
            )
            .into_any_element()
    }
}
