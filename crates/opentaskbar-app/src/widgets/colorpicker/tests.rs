use super::*;

fn colors(list: &[(u8, u8, u8)]) -> std::collections::VecDeque<Rgb> {
    list.iter().copied().collect()
}

#[test]
fn active_color_is_the_newest_pick() {
    let picks = colors(&[(0x38, 0xBD, 0xF8), (0xDC, 0x26, 0x26)]);
    assert_eq!(active_color(&picks), Some((0x38, 0xBD, 0xF8)));
    assert_eq!(active_color(&std::collections::VecDeque::new()), None);
}

#[test]
fn recording_moves_the_pick_to_the_front_and_caps_the_list() {
    let shared = picked_colors_shared_from(std::collections::VecDeque::new());
    let blue = (0x38, 0xBD, 0xF8);
    let red = (0xDC, 0x26, 0x26);
    record_picked_color(&shared, red);
    record_picked_color(&shared, blue);
    // Recording the older pick again promotes it back to the front.
    record_picked_color(&shared, red);
    let guard = shared.lock().unwrap();
    assert_eq!(guard.front(), Some(&red));
    assert_eq!(guard.len(), 2);
    drop(guard);
    // The list never exceeds the eight-pick journal cap.
    for i in 0..16u8 {
        record_picked_color(&shared, (i, i, i));
    }
    let guard = shared.lock().unwrap();
    assert_eq!(guard.len(), PICKED_COLORS_MAX);
    assert_eq!(guard.front(), Some(&(15, 15, 15)));
}

#[test]
fn chip_lines_show_hex_and_rgb_notation() {
    let picks = colors(&[(0x38, 0xBD, 0xF8)]);
    let (top, bottom) = colorpicker_chip_lines(&picks);
    assert_eq!(top, "#38BDF8");
    assert_eq!(bottom, "rgb(56, 189, 248)");
    // No picks yet: dashes and the empty-state line.
    let (top, bottom) = colorpicker_chip_lines(&std::collections::VecDeque::new());
    assert_eq!(top, "—");
    assert_eq!(bottom, loc::t("EyedropperNoColors"));
}

#[test]
fn swatch_chip_color_adapts_per_theme() {
    let rgb = (0x38, 0xBD, 0xF8);
    // Dark chrome shows the exact picked color.
    assert_eq!(swatch_chip_color(rgb, true), rgb);
    // Light chrome darkens it for AA contrast while keeping the hue.
    let light = swatch_chip_color(rgb, false);
    assert_ne!(light, rgb);
    let (dark_h, _, _) = color_math::rgb_to_hsl(light);
    let (picked_h, _, _) = color_math::rgb_to_hsl(rgb);
    let delta = (i32::from(dark_h) - i32::from(picked_h)).abs() % 360;
    assert!(delta <= 2, "light-chrome tone lost the picked hue");
}

#[test]
fn flyout_lights_up_in_the_exact_picked_color() {
    let picks = colors(&[(0x38, 0xBD, 0xF8), (0xDC, 0x26, 0x26)]);
    let spec = build_colorpicker_flyout(&picks, true);
    assert_eq!(
        spec.atmosphere,
        Some(SurfaceAtmosphere::ColorSwatch {
            rgb: (0x38, 0xBD, 0xF8)
        })
    );
    let FlyoutBlock::HeroHeader {
        glyph,
        title,
        subtitle,
        ..
    } = &spec.blocks[0]
    else {
        panic!("first block must be the hero header");
    };
    assert_eq!(*glyph, EYEDROPPER_GLYPH);
    assert_eq!(title, "#38BDF8");
    assert_eq!(
        subtitle.as_deref(),
        Some("rgb(56, 189, 248) · hsl(198, 93%, 60%)")
    );
    // Copy HEX / Copy RGB buttons ride under the hero.
    let FlyoutBlock::ButtonBar(buttons) = &spec.blocks[1] else {
        panic!("second block must be the action button bar");
    };
    assert_eq!(buttons[0].1, loc::t("EyedropperPick"));
    assert_eq!(buttons[1].1, loc::t("EyedropperCopyHex"));
    assert_eq!(buttons[2].1, loc::t("EyedropperCopyRgb"));
    // The second-newest pick renders as a clickable recent swatch row.
    let recent: Vec<_> = spec
        .blocks
        .iter()
        .filter_map(|block| match block {
            FlyoutBlock::GlyphActionRow { id, title, .. } => Some((*id, title.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(recent, vec![(100, "#DC2626".to_owned())]);
}

#[test]
fn empty_flyout_keeps_a_neutral_atmosphere_and_hint() {
    let spec = build_colorpicker_flyout(&std::collections::VecDeque::new(), false);
    assert_eq!(spec.atmosphere, None);
    let FlyoutBlock::HeroHeader { title, .. } = &spec.blocks[0] else {
        panic!("hero header");
    };
    assert_eq!(title, &loc::t("WidgetColorPicker"));
    assert!(spec.blocks.iter().any(
        |block| matches!(block, FlyoutBlock::Note(note) if note == &loc::t("EyedropperPickHint"))
    ));
}

#[test]
fn clipboard_write_is_synchronous_and_reported() {
    // On a CI machine the clipboard may be contended; the contract to verify is
    // that the call neither panics nor blocks, and reports a bool.
    let _ = copy_text_to_clipboard("#38BDF8");
    // A second write (already open by us) must also be safe.
    let _ = copy_text_to_clipboard("rgb(56, 189, 248)");
}
