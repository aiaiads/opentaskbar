//! Locale key-parity gate over the 14 frozen reference catalogs and the
//! 14 embedded Rust catalogs (formerly `scripts/check-locale-parity.ps1`).

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use serde_json::Value;

use crate::repo_root;

const LANGS: [&str; 14] = [
    "de-DE", "en-US", "es-ES", "fr-FR", "it-IT", "ja-JP", "ko-KR", "nl-NL", "pl-PL", "pt-BR",
    "ru-RU", "tr-TR", "uk-UA", "zh-CN",
];
const EXPECTED_REFERENCE_KEYS: usize = 1046;
const EXPECTED_RUST_KEYS: usize = 1796;

const REQUIRED: &[&str] = &[
    // Window picker and magnification labels.
    "WindowPickerTitle",
    "WindowPickerPrevious",
    "WindowPickerNext",
    "WindowPickerPage",
    "MagnificationExpandsDock",
    "MagnificationExpandsDockDescription",
    // Search, alignment, preview, focus and widget labels.
    "SearchNoResults",
    "ContentAlignStart",
    "ContentAlignCenter",
    "ContentAlignEnd",
    "PreviewDisabledHint",
    "FocusMinutesLabel",
    "FocusBreakMinutesLabel",
    "FocusSessionsLabel",
    "WidgetDensityCompact",
    "WidgetDensityFull",
    "AiUsageRingLabel",
    // New Rust workspace feature keys.
    "SpeedTestDownload",
    "SpeedTestUpload",
    "SpeedTestJitter",
    "SpeedTestResult",
    "SpeedTestRunning",
    "FocusBreakTitle",
    "FocusBreakStart",
    "FocusBreakSkip",
    "FocusBreakCountdown",
    "FocusBreakComplete",
    "FocusSession",
    "RadioWifi",
    "RadioBluetooth",
    "RadioOn",
    "RadioOff",
    "FullBackupInspect",
    "FullBackupContents",
    "ThemeEditorTitle",
    "ThemeEditorSave",
    "ThemeEditorReset",
    "ThemeEditorToken",
    "ThemeEditorAdvanced",
    "ThemeEditorAutosave",
    "SeekTo",
    "SeekLabel",
    "SeekDuration",
    "SeekUnavailable",
    "HardwareUnavailable",
    "StartMenuOpen",
    "StartMenuClose",
    "StartMenuToggle",
    "ProfileHiddenApps",
    "PlacementInWidgets",
    "OpenLocation",
    "GpuEngine",
    // Folder-stack context menu labels.
    "Downloads",
    "Documents",
    "DropdownSearchPlaceholder",
    "DropdownNoResults",
    "WeatherLocationUsed",
    "SectionGlassEffect",
    "GlassBlurLabel",
    "GlassSaturationLabel",
    "GlassEdgeGlowLabel",
    "GlassPointerLightLabel",
    // OLED and display care.
    "SectionDisplayCare",
    "SurfaceTrueBlack",
    "OledReduceGlow",
    "OledReduceGlowHelp",
    "BurnInShift",
    "BurnInShiftHelp",
    "BurnInShiftInterval",
    "OledAutoTrigger",
    "OledAutoTriggerHelp",
    "OledLowBatteryThreshold",
    "OledAutoOnNightLight",
    "OledAutoOnNightLightHelp",
    "AmbientMode",
    "AmbientModeHelp",
    "AnimationFpsCap",
    "AnimationFpsCapHelp",
    "FpsUnlimited",
];

/// High-visibility labels that are already translated everywhere and must
/// never regress to the en-US text.
const HIGH_VISIBILITY: &[&str] = &[
    "Settings",
    "WindowPickerTitle",
    "WindowPickerPrevious",
    "WindowPickerNext",
    "WindowPickerPage",
    "MagnificationExpandsDock",
    "MagnificationExpandsDockDescription",
    "SearchNoResults",
    "ContentAlignCenter",
    "ContentAlignEnd",
    "PreviewDisabledHint",
    "FocusMinutesLabel",
    "FocusBreakMinutesLabel",
    "WidgetDensityCompact",
    "WidgetDensityFull",
    "AiUsageRingLabel",
    "SectionGlassEffect",
    "GlassBlurLabel",
    "GlassSaturationLabel",
    "GlassEdgeGlowLabel",
    "GlassPointerLightLabel",
    "SectionDisplayCare",
    "SurfaceTrueBlack",
    "OledReduceGlow",
    "OledReduceGlowHelp",
    "BurnInShift",
    "BurnInShiftHelp",
    "BurnInShiftInterval",
    "OledAutoTrigger",
    "OledAutoTriggerHelp",
    "OledLowBatteryThreshold",
    "OledAutoOnNightLight",
    "OledAutoOnNightLightHelp",
    "AmbientMode",
    "AmbientModeHelp",
    "AnimationFpsCap",
    "AnimationFpsCapHelp",
    "FpsUnlimited",
    "PlacementInWidgets",
    "OpenLocation",
    "GpuEngine",
    "DropdownSearchPlaceholder",
    "DropdownNoResults",
    "WeatherLocationUsed",
    "WidgetPanelHint",
    "WidgetPreviewFlyout",
    "WidgetFlyoutTrigger",
    "WidgetFlyoutTriggerClick",
    "WidgetFlyoutTriggerHover",
    "SpeedTestResult",
    "SpeedTestRunning",
    "FocusBreakTitle",
    "FocusBreakStart",
    "FocusBreakSkip",
    "FocusBreakCountdown",
    "FocusBreakComplete",
    "RadioOn",
    "RadioOff",
    "FullBackupInspect",
    "FullBackupContents",
    "ThemeEditorTitle",
    "ThemeEditorSave",
    "ThemeEditorReset",
    "ThemeEditorAdvanced",
    "SeekTo",
    "SeekDuration",
    "SeekUnavailable",
    "HardwareUnavailable",
    "StartMenuOpen",
    "StartMenuClose",
    "StartMenuToggle",
    "ProfileHiddenApps",
    "ErrorUpdateDockRunning",
    "ContentAlignmentDescription",
];

/// Bounded legacy debt: en-US-identical values that are still acceptable in
/// each translated catalog (units, placeholders, format examples, product names).
const ENGLISH_IDENTICAL_BUDGET: [(&str, usize); 13] = [
    ("de-DE", 175),
    ("es-ES", 213),
    ("fr-FR", 234),
    ("it-IT", 225),
    ("ja-JP", 199),
    ("ko-KR", 198),
    ("nl-NL", 248),
    ("pl-PL", 211),
    ("pt-BR", 222),
    ("ru-RU", 52),
    ("tr-TR", 38),
    ("uk-UA", 188),
    ("zh-CN", 193),
];

type Catalog = BTreeMap<String, String>;

fn read_catalog(path: &Path) -> Result<Catalog, String> {
    let text = fs::read_to_string(path)
        .map_err(|error| format!("Cannot read {}: {error}", path.display()))?;
    let json: Value = serde_json::from_str(&text)
        .map_err(|error| format!("Invalid JSON in {}: {error}", path.display()))?;
    let object = json
        .as_object()
        .ok_or_else(|| format!("Catalog {} is not a JSON object", path.display()))?;
    let mut catalog = Catalog::new();
    for (key, value) in object {
        let text = value
            .as_str()
            .ok_or_else(|| format!("{}: value of {key} is not a string", path.display()))?;
        catalog.insert(key.clone(), text.to_owned());
    }
    Ok(catalog)
}

pub fn run() -> Result<String, Vec<String>> {
    let root = repo_root();
    let reference_dir = root.join("tests/reference/locales");
    let rust_dir = root.join("crates/opentaskbar-core/locales");
    let mut failures = Vec::new();
    let mut reference = BTreeMap::new();
    let mut rust = BTreeMap::new();

    for &lang in &LANGS {
        match read_catalog(&reference_dir.join(format!("{lang}.json"))) {
            Ok(catalog) => {
                reference.insert(lang, catalog);
            }
            Err(error) => failures.push(error),
        }
        match read_catalog(&rust_dir.join(format!("{lang}.json"))) {
            Ok(catalog) => {
                rust.insert(lang, catalog);
            }
            Err(error) => failures.push(error),
        }
    }

    let Some(reference_en) = reference.get("en-US") else {
        failures.push("Reference en-US catalog is unavailable".to_owned());
        return Err(failures);
    };
    let Some(rust_en) = rust.get("en-US") else {
        failures.push("Rust en-US catalog is unavailable".to_owned());
        return Err(failures);
    };

    if reference_en.len() != EXPECTED_REFERENCE_KEYS {
        failures.push(format!(
            "Reference en-US has {} keys; expected {EXPECTED_REFERENCE_KEYS}",
            reference_en.len()
        ));
    }
    if rust_en.len() != EXPECTED_RUST_KEYS {
        failures.push(format!(
            "Rust en-US has {} keys; expected {EXPECTED_RUST_KEYS}",
            rust_en.len()
        ));
    }

    for &lang in &LANGS {
        let Some(reference_catalog) = reference.get(lang) else {
            continue;
        };
        let Some(catalog) = rust.get(lang) else {
            continue;
        };
        if reference_catalog.len() != EXPECTED_REFERENCE_KEYS {
            failures.push(format!(
                "Frozen reference catalog {lang} has {} keys; expected {EXPECTED_REFERENCE_KEYS}",
                reference_catalog.len()
            ));
        }
        if catalog.len() != EXPECTED_RUST_KEYS {
            failures.push(format!(
                "Rust catalog {lang} has {} keys; expected {EXPECTED_RUST_KEYS}",
                catalog.len()
            ));
        }
        if reference_catalog.keys().collect::<Vec<_>>() != reference_en.keys().collect::<Vec<_>>() {
            failures.push(format!("Frozen reference key set differs for {lang}"));
        }
        if catalog.keys().collect::<Vec<_>>() != rust_en.keys().collect::<Vec<_>>() {
            failures.push(format!("Rust key set differs for {lang}"));
        }
        for &key in REQUIRED {
            if !catalog.contains_key(key) {
                failures.push(format!("{lang} missing required key {key}"));
            }
        }
        if lang == "en-US" {
            continue;
        }
        for &key in HIGH_VISIBILITY {
            if let (Some(value), Some(english)) = (catalog.get(key), rust_en.get(key))
                && value == english
            {
                failures.push(format!(
                    "{lang} high-visibility key {key} regressed to the en-US text"
                ));
            }
        }
        let identical = rust_en
            .iter()
            .filter(|(key, english)| catalog.get(*key) == Some(english))
            .count();
        let Some((_, budget)) = ENGLISH_IDENTICAL_BUDGET
            .iter()
            .find(|(tag, _)| *tag == lang)
        else {
            failures.push(format!("Missing en-US-identical budget for {lang}"));
            continue;
        };
        if identical > *budget {
            failures.push(format!(
                "{lang} has {identical} en-US-identical values; budget is {budget}"
            ));
        }
    }

    if !failures.is_empty() {
        return Err(failures);
    }
    Ok(format!(
        "Locale parity OK: {} frozen reference catalogs x {EXPECTED_REFERENCE_KEYS} keys; {} Rust catalogs x {EXPECTED_RUST_KEYS} keys; {} required keys present everywhere; {} high-visibility labels translated.",
        LANGS.len(),
        LANGS.len(),
        REQUIRED.len(),
        HIGH_VISIBILITY.len()
    ))
}
