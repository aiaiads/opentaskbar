use crate::ui::settings::*;

impl SettingsView {
    pub(crate) fn apply_theme_preset(
        &mut self,
        preset_id: &str,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        match preset_id {
            "liquid_glass" => {
                self.settings.dock_background = SurfaceBackground::Glass;
                self.settings.menu_background = SurfaceBackground::Glass;
                self.settings.widget_background = SurfaceBackground::Glass;
                self.settings.settings_background = SurfaceBackground::Glass;
                self.settings.dock_opacity = 0.90;
                self.settings.menu_opacity = 0.90;
                self.settings.widget_opacity = 0.90;
                self.settings.settings_opacity = 0.90;
                self.settings.glass_blur_sigma = 9.0;
                self.settings.glass_saturation = 1.32;
                self.settings.glass_edge_glow = 0.88;
                self.settings.glass_pointer_light = true;
                self.settings.oled_reduce_glow_enabled = false;
            }
            "frosted_acrylic" => {
                self.settings.dock_background = SurfaceBackground::Glass;
                self.settings.menu_background = SurfaceBackground::Glass;
                self.settings.widget_background = SurfaceBackground::Glass;
                self.settings.settings_background = SurfaceBackground::Glass;
                self.settings.dock_opacity = 0.85;
                self.settings.menu_opacity = 0.85;
                self.settings.widget_opacity = 0.85;
                self.settings.settings_opacity = 0.85;
                self.settings.glass_blur_sigma = 24.0;
                self.settings.glass_saturation = 1.45;
                self.settings.glass_edge_glow = 0.48;
                self.settings.glass_pointer_light = true;
                self.settings.oled_reduce_glow_enabled = false;
            }
            "dark_mica" => {
                self.settings.dock_background = SurfaceBackground::Glass;
                self.settings.menu_background = SurfaceBackground::Glass;
                self.settings.widget_background = SurfaceBackground::Glass;
                self.settings.settings_background = SurfaceBackground::Glass;
                self.settings.dock_opacity = 0.95;
                self.settings.menu_opacity = 0.95;
                self.settings.widget_opacity = 0.95;
                self.settings.settings_opacity = 0.95;
                self.settings.glass_blur_sigma = 32.0;
                self.settings.glass_saturation = 1.12;
                self.settings.glass_edge_glow = 0.22;
                self.settings.glass_pointer_light = false;
                self.settings.oled_reduce_glow_enabled = false;
            }
            "oled_black" => {
                self.settings.dock_background = SurfaceBackground::TrueBlack;
                self.settings.menu_background = SurfaceBackground::TrueBlack;
                self.settings.widget_background = SurfaceBackground::TrueBlack;
                self.settings.settings_background = SurfaceBackground::TrueBlack;
                self.settings.dock_opacity = 1.0;
                self.settings.menu_opacity = 1.0;
                self.settings.widget_opacity = 1.0;
                self.settings.settings_opacity = 1.0;
                self.settings.oled_reduce_glow_enabled = true;
                self.settings.glass_edge_glow = 0.0;
                self.settings.glass_pointer_light = false;
            }
            "solid_flat" => {
                self.settings.dock_background = SurfaceBackground::Solid;
                self.settings.menu_background = SurfaceBackground::Solid;
                self.settings.widget_background = SurfaceBackground::Solid;
                self.settings.settings_background = SurfaceBackground::Solid;
                self.settings.dock_opacity = 1.0;
                self.settings.menu_opacity = 1.0;
                self.settings.widget_opacity = 1.0;
                self.settings.settings_opacity = 1.0;
                self.settings.dock_border_thickness = 1.0;
                self.settings.menu_border_thickness = 1.0;
                self.settings.widget_border_thickness = 1.0;
                self.settings.settings_border_thickness = 1.0;
                self.settings.oled_reduce_glow_enabled = false;
            }
            "minimal" => {
                self.settings.dock_background = SurfaceBackground::None;
                self.settings.widget_background = SurfaceBackground::None;
                self.settings.dock_opacity = 0.25;
                self.settings.widget_opacity = 0.25;
                self.settings.dock_border_thickness = 0.0;
                self.settings.widget_border_thickness = 0.0;
                self.settings.oled_reduce_glow_enabled = false;
            }
            "vibrant" => {
                self.settings.dock_background = SurfaceBackground::Glass;
                self.settings.menu_background = SurfaceBackground::Glass;
                self.settings.widget_background = SurfaceBackground::Glass;
                self.settings.settings_background = SurfaceBackground::Glass;
                self.settings.dock_opacity = 0.82;
                self.settings.menu_opacity = 0.82;
                self.settings.widget_opacity = 0.82;
                self.settings.settings_opacity = 0.82;
                self.settings.glass_blur_sigma = 14.0;
                self.settings.glass_saturation = 1.72;
                self.settings.glass_edge_glow = 1.0;
                self.settings.glass_pointer_light = true;
                self.settings.oled_reduce_glow_enabled = false;
            }
            "high_contrast" => {
                self.settings.dock_background = SurfaceBackground::Solid;
                self.settings.menu_background = SurfaceBackground::Solid;
                self.settings.widget_background = SurfaceBackground::Solid;
                self.settings.settings_background = SurfaceBackground::Solid;
                self.settings.dock_opacity = 1.0;
                self.settings.menu_opacity = 1.0;
                self.settings.widget_opacity = 1.0;
                self.settings.settings_opacity = 1.0;
                self.settings.dock_border_thickness = 2.0;
                self.settings.menu_border_thickness = 2.0;
                self.settings.widget_border_thickness = 2.0;
                self.settings.settings_border_thickness = 2.0;
                self.settings.oled_reduce_glow_enabled = false;
                let mut map = self
                    .settings
                    .extra
                    .get("ThemeTokens")
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                let is_dark = self.is_dark();
                map.insert(
                    "TextPrimary".to_owned(),
                    json!(if is_dark { "#FFFFFFFF" } else { "#FF000000" }),
                );
                map.insert(
                    "StrokeFocus".to_owned(),
                    json!(if is_dark { "#FFFFFF00" } else { "#FF0000CC" }),
                );
                map.insert(
                    "DockBorderMaterial".to_owned(),
                    json!(if is_dark { "#FFFFFFFF" } else { "#FF000000" }),
                );
                persist_theme_tokens(&mut self.settings, map);
            }
            _ => return,
        }
        self.apply_theme_change(Some(window), false, cx);
    }
}
