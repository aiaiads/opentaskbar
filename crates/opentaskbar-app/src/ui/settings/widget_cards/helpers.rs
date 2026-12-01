// Legacy lint debt in this module; new code must satisfy the workspace lints.
#![allow(clippy::ignored_unit_patterns, clippy::ref_option)]
use crate::ui::settings::*;

/// Circular progress ring drawn via GPUI `canvas` + `PathBuilder`, matching DComp's arc meters.
pub fn progress_ring(
    size_px: f32,
    stroke_px: f32,
    ratio: f32,
    track_color: u32,
    fill_color: u32,
) -> impl IntoElement {
    let clamped = ratio.clamp(0.0, 1.0);
    gpui::canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let cx = f32::from(bounds.origin.x) + f32::from(bounds.size.width) * 0.5;
            let cy = f32::from(bounds.origin.y) + f32::from(bounds.size.height) * 0.5;
            let rad = ((f32::from(bounds.size.width).min(f32::from(bounds.size.height))
                - stroke_px)
                * 0.5)
                .max(1.0);
            let arc = |start: f32, end: f32| {
                let mut pb = gpui::PathBuilder::stroke(px(stroke_px));
                pb.move_to(gpui::point(
                    px(cx + start.cos() * rad),
                    px(cy + start.sin() * rad),
                ));
                pb.arc_to(
                    gpui::point(px(rad), px(rad)),
                    px(0.0),
                    (end - start).abs() > std::f32::consts::PI,
                    true,
                    gpui::point(px(cx + end.cos() * rad), px(cy + end.sin() * rad)),
                );
                pb.build()
            };
            let top = -std::f32::consts::FRAC_PI_2;
            let bot = std::f32::consts::FRAC_PI_2;
            if let Ok(path) = arc(top, bot) {
                window.paint_path(path, rgba(track_color));
            }
            if let Ok(path) = arc(bot, top + std::f32::consts::TAU) {
                window.paint_path(path, rgba(track_color));
            }
            if clamped >= 0.995 {
                if let Ok(path) = arc(top, bot) {
                    window.paint_path(path, rgba(fill_color));
                }
                if let Ok(path) = arc(bot, top + std::f32::consts::TAU) {
                    window.paint_path(path, rgba(fill_color));
                }
            } else if clamped > 0.005 {
                let end = top + clamped * std::f32::consts::TAU;
                if let Ok(path) = arc(top, end) {
                    window.paint_path(path, rgba(fill_color));
                }
            }
        },
    )
    .size(px(size_px))
    .flex_shrink_0()
}

/// `Brand.xaml` provider ids, in the order the lazy logo cache is indexed by.
const BRAND_LOGO_IDS: [&str; 7] = [
    "aiusage_claude",
    "aiusage_codex",
    "aiusage_opencode",
    "aiusage_copilot",
    "aiusage_deepseek",
    "aiusage_openrouter",
    "aiusage_cursor",
];

/// One parsed provider silhouette in its own (screen-independent) path units.
struct BrandLogo {
    winding: bool,
    ops: Vec<crate::design::brand_paths::PathOp>,
    min_x: f32,
    min_y: f32,
    width: f32,
    height: f32,
}

static BRAND_LOGO_CACHE: [std::sync::OnceLock<Option<std::sync::Arc<BrandLogo>>>; 7] =
    [const { std::sync::OnceLock::new() }; 7];

/// Parses `Design/Icons/Brand.xaml` geometry once per provider. `None` when the released
/// catalog has no vector for the id, so the badge falls back to its monogram.
fn brand_logo(provider_id: &str) -> Option<std::sync::Arc<BrandLogo>> {
    let (index, id) = BRAND_LOGO_IDS
        .into_iter()
        .enumerate()
        .find(|(_, id)| id.eq_ignore_ascii_case(provider_id))?;
    BRAND_LOGO_CACHE[index]
        .get_or_init(|| {
            let data = crate::design::brand_paths::brand_path_data(id)?;
            let (winding, ops, _) = crate::design::brand_paths::parse_stream_geometry(data);
            let (mut min_x, mut min_y) = (f32::MAX, f32::MAX);
            let (mut max_x, mut max_y) = (f32::MIN, f32::MIN);
            let mut grow = |x: f32, y: f32| {
                min_x = min_x.min(x);
                min_y = min_y.min(y);
                max_x = max_x.max(x);
                max_y = max_y.max(y);
            };
            use crate::design::brand_paths::PathOp;
            for op in &ops {
                match *op {
                    PathOp::MoveTo(x, y) | PathOp::LineTo(x, y) => grow(x, y),
                    PathOp::CubicTo(x1, y1, x2, y2, x, y) => {
                        grow(x1, y1);
                        grow(x2, y2);
                        grow(x, y);
                    }
                    PathOp::QuadTo(x1, y1, x, y) => {
                        grow(x1, y1);
                        grow(x, y);
                    }
                    PathOp::ArcTo { x, y, .. } => grow(x, y),
                    PathOp::Close => {}
                }
            }
            if !(min_x.is_finite() && min_y.is_finite() && max_x.is_finite() && max_y.is_finite()) {
                return None;
            }
            let width = (max_x - min_x).max(0.01);
            let height = (max_y - min_y).max(0.01);
            Some(std::sync::Arc::new(BrandLogo {
                winding,
                ops,
                min_x,
                min_y,
                width,
                height,
            }))
        })
        .clone()
}

fn parse_brand_logo(data: &str) -> Option<std::sync::Arc<BrandLogo>> {
    let (winding, ops, _) = crate::design::brand_paths::parse_stream_geometry(data);
    if ops.is_empty() {
        return None;
    }
    let (mut min_x, mut min_y) = (f32::MAX, f32::MAX);
    let (mut max_x, mut max_y) = (f32::MIN, f32::MIN);
    let mut grow = |x: f32, y: f32| {
        min_x = min_x.min(x);
        min_y = min_y.min(y);
        max_x = max_x.max(x);
        max_y = max_y.max(y);
    };
    use crate::design::brand_paths::PathOp;
    for op in &ops {
        match *op {
            PathOp::MoveTo(x, y) | PathOp::LineTo(x, y) => grow(x, y),
            PathOp::CubicTo(x1, y1, x2, y2, x, y) => {
                grow(x1, y1);
                grow(x2, y2);
                grow(x, y);
            }
            PathOp::QuadTo(x1, y1, x, y) => {
                grow(x1, y1);
                grow(x, y);
            }
            PathOp::ArcTo { x, y, .. } => grow(x, y),
            PathOp::Close => {}
        }
    }
    if !(min_x.is_finite() && min_y.is_finite() && max_x.is_finite() && max_y.is_finite()) {
        return None;
    }
    let width = (max_x - min_x).max(0.01);
    let height = (max_y - min_y).max(0.01);
    Some(std::sync::Arc::new(BrandLogo {
        winding,
        ops,
        min_x,
        min_y,
        width,
        height,
    }))
}

/// Paints arbitrary `StreamGeometry` path data in GPUI at `size_px` using `tint`.
pub fn path_data_canvas(data: &str, tint: (u8, u8, u8), size_px: f32) -> Option<impl IntoElement> {
    parse_brand_logo(data).map(|logo| brand_logo_canvas(logo, tint, size_px))
}

/// Paints one provider silhouette, uniformly scaled and centred inside `size_px` at `tint`.
fn brand_logo_canvas(
    logo: std::sync::Arc<BrandLogo>,
    tint: (u8, u8, u8),
    size_px: f32,
) -> impl IntoElement {
    let color = crate::design::gpui_rgba(tint, 0xff);
    gpui::canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let ox = f32::from(bounds.origin.x);
            let oy = f32::from(bounds.origin.y);
            let box_w = f32::from(bounds.size.width);
            let box_h = f32::from(bounds.size.height);
            if box_w <= 0.0 || box_h <= 0.0 {
                return;
            }
            let scale = (box_w / logo.width).min(box_h / logo.height);
            let tx = ox + (box_w - logo.width * scale) * 0.5 - logo.min_x * scale;
            let ty = oy + (box_h - logo.height * scale) * 0.5 - logo.min_y * scale;
            let map = |x: f32, y: f32| gpui::point(px(tx + x * scale), px(ty + y * scale));

            use crate::design::brand_paths::PathOp;
            let mut pb = gpui::PathBuilder::fill().with_style(gpui::PathStyle::Fill(
                gpui::FillOptions::default().with_fill_rule(if logo.winding {
                    gpui::FillRule::NonZero
                } else {
                    gpui::FillRule::EvenOdd
                }),
            ));
            for op in &logo.ops {
                match *op {
                    PathOp::MoveTo(x, y) => pb.move_to(map(x, y)),
                    PathOp::LineTo(x, y) => pb.line_to(map(x, y)),
                    PathOp::CubicTo(x1, y1, x2, y2, x, y) => {
                        pb.cubic_bezier_to(map(x, y), map(x1, y1), map(x2, y2));
                    }
                    PathOp::QuadTo(x1, y1, x, y) => pb.curve_to(map(x, y), map(x1, y1)),
                    PathOp::ArcTo {
                        rx,
                        ry,
                        rot,
                        large,
                        sweep,
                        x,
                        y,
                    } => pb.arc_to(
                        gpui::point(px(rx * scale), px(ry * scale)),
                        px(rot),
                        large,
                        sweep,
                        map(x, y),
                    ),
                    PathOp::Close => pb.close(),
                }
            }
            if let Ok(path) = pb.build() {
                window.paint_path(path, rgba(color));
            }
        },
    )
    .size(px(size_px))
    .flex_shrink_0()
}

/// Crisp tinted brand badge for AI Usage preview cards and card headers.
///
/// Draws the real `Brand.xaml` vector silhouette through GPUI's own path builder, so the marks
/// stay sharp at any DPI instead of falling back to a monogram or a generic robot glyph. Only
/// providers without a bundled vector keep the monogram.
pub fn ai_brand_badge(provider_id: &str, brand_color: (u8, u8, u8), is_dark: bool) -> gpui::Div {
    let monogram = match provider_id {
        "aiusage_claude" => "C",
        "aiusage_codex" => "Cx",
        "aiusage_cursor" => "Cu",
        "aiusage_opencode" => "OC",
        "aiusage_copilot" => "Co",
        "aiusage_deepseek" => "DS",
        "aiusage_openrouter" => "OR",
        _ => "AI",
    };
    let tint = if !is_dark && brand_color == (0xf3, 0xf4, 0xf6) {
        (0x3f, 0x3f, 0x46)
    } else {
        brand_color
    };
    let badge = div()
        .size(px(20.0))
        .rounded(px(6.0))
        .bg(rgba(crate::design::gpui_rgba(tint, 0x26)))
        .border_1()
        .border_color(rgba(crate::design::gpui_rgba(tint, 0x7a)))
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0();
    match brand_logo(provider_id) {
        Some(logo) => badge.child(brand_logo_canvas(logo, tint, 13.0)),
        None => badge.child(
            div()
                .text_size(px(fonts::scaled_size(9.5)))
                .font_weight(gpui::FontWeight::BOLD)
                .text_color(rgba(crate::design::gpui_rgba(tint, 0xff)))
                .child(monogram),
        ),
    }
}

/// Reads a widget density override using its canonical PascalCase key (`"Clock"`, `"Weather"`,
/// `"SystemStats"`), falling back to any legacy casing stored before canonicalization.
pub fn read_density_override(settings: &DockSettings, canonical_id: &str) -> WidgetDensityMode {
    settings
        .widget_density_overrides
        .get(canonical_id)
        .copied()
        .or_else(|| {
            settings
                .widget_density_overrides
                .iter()
                .find(|(k, _)| settings::canonical_widget_setting_id(k) == canonical_id)
                .map(|(_, &v)| v)
        })
        .unwrap_or(WidgetDensityMode::Auto)
}

/// Persists a widget density override under its canonical PascalCase key, removing any stale
/// legacy-cased entry and omitting `Auto` entries so the map stays clean.
pub fn write_density_override(
    settings: &mut DockSettings,
    canonical_id: &str,
    mode: WidgetDensityMode,
) {
    settings
        .widget_density_overrides
        .retain(|k, _| settings::canonical_widget_setting_id(k) != canonical_id);
    if mode != WidgetDensityMode::Auto {
        settings
            .widget_density_overrides
            .insert(canonical_id.to_owned(), mode);
    }
}

/// Country/city data now comes from `platform::country_city` (offline fallback
/// catalogue plus the countriesnow.space API). No static UI-side copy remains.
pub fn city_list(country: &str) -> Vec<String> {
    country_city::cities(country)
}

/// Builds the persisted `"City, Country"` value for an automatic location fix. A saved city
/// (including one typed while the probe was running) is never overwritten.
pub fn location_auto_fill_value(
    saved_city: &str,
    detected: &Option<(String, String)>,
) -> Option<String> {
    if !country_city::should_auto_geolocate(saved_city, country_city::LocationAccess::Granted) {
        return None;
    }
    detected
        .as_ref()
        .map(|(country, city)| format!("{city}, {country}"))
}

/// Resolves an executable on `PATH` (`AiUsageService.FindExecutableOnPath`).
pub fn find_executable_on_path(command: &str) -> Option<std::path::PathBuf> {
    let paths = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&paths) {
        for extension in [".exe", ".cmd", ".bat"] {
            let candidate = dir.join(format!("{command}{extension}"));
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

/// CLI sign-in command per provider (`AiUsageService.CliSignInArguments`).
pub fn ai_cli_sign_in_command(provider_id: &str) -> Option<(&'static str, Vec<&'static str>)> {
    match provider_id {
        "aiusage_claude" => Some(("claude", vec!["claude", "auth", "login"])),
        "aiusage_codex" => Some(("codex", vec!["codex", "login"])),
        "aiusage_copilot" => Some(("gh", vec!["gh", "auth", "login"])),
        "aiusage_opencode" => Some(("opencode", vec!["opencode", "auth", "login"])),
        _ => None,
    }
}

/// Launches the provider's CLI sign-in in Windows Terminal when available,
/// otherwise in a visible `cmd.exe`. Returns `false` when the CLI is missing.
pub fn launch_ai_cli_sign_in(provider_id: &str) -> bool {
    let Some((executable, args)) = ai_cli_sign_in_command(provider_id) else {
        return false;
    };
    if find_executable_on_path(executable).is_none() {
        return false;
    }
    let mut command = if find_executable_on_path("wt").is_some() {
        let mut terminal = std::process::Command::new("wt");
        terminal.args(["-w", "new", "--", "cmd.exe", "/c"]);
        terminal
    } else {
        let mut shell = std::process::Command::new("cmd.exe");
        shell.arg("/c");
        shell
    };
    command.args(args.iter().copied()).arg("& pause");
    command.spawn().is_ok()
}
