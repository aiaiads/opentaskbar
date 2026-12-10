//! Searchable catalog for the Settings window.
//!
//! Every entry carries a stable `row_id` matching the GPUI id of the row (or widget card)
//! that owns the option. Selecting a result switches to the right page, applies the widget
//! category filter, scrolls that exact row into view and briefly highlights it. The page
//! and filter are only a means to make the target row reachable; the `row_id` is what makes
//! the jump precise.
// Legacy paths assume invariants established by the caller; migration tracked separately.
#![allow(clippy::unwrap_used)]
// Legacy lint debt in this module; new code must satisfy the workspace lints.
#![allow(clippy::redundant_closure_for_method_calls)]

use opentaskbar_core::i18n as loc;

use super::settings::SettingsPage;
use crate::widgets;

#[derive(Clone)]
pub(crate) struct SettingsSearchEntry {
    pub(crate) page: SettingsPage,
    pub(crate) title: String,
    pub(crate) section: String,
    pub(crate) keywords: &'static str,
    pub(crate) widget_filter: Option<&'static str>,
    /// Widget card to auto-expand when jumping to a per-widget inline setting.
    pub(crate) expand_widget: Option<&'static str>,
    /// Stable id of the rendered row/card. Defaults to the locale key of `title` and can be
    /// overridden when the same label appears in more than one section.
    pub(crate) row_id: String,
}

impl SettingsSearchEntry {
    fn new(page: SettingsPage, title_key: &str, section_key: &str, keywords: &'static str) -> Self {
        Self::with_row_id(page, title_key, section_key, keywords, title_key)
    }

    fn with_row_id(
        page: SettingsPage,
        title_key: &str,
        section_key: &str,
        keywords: &'static str,
        row_id: &str,
    ) -> Self {
        Self {
            page,
            title: loc::t(title_key),
            section: loc::t(section_key),
            keywords,
            widget_filter: None,
            expand_widget: None,
            row_id: row_id.to_owned(),
        }
    }

    fn widget_setting(
        widget_id: &'static str,
        title_key: &str,
        section_key: &str,
        keywords: &'static str,
        row_id: &str,
    ) -> Self {
        Self {
            page: SettingsPage::Widgets,
            title: loc::t(title_key),
            section: loc::t(section_key),
            keywords,
            widget_filter: Some("All"),
            expand_widget: Some(widget_id),
            row_id: row_id.to_owned(),
        }
    }
}

/// All settings that are reachable from the four settings pages plus the widget catalog.
/// Keys mirror the rows rendered in `settings.rs` and are translated with the active locale.
pub(crate) fn catalog() -> Vec<SettingsSearchEntry> {
    let dock_layout = format!("{} & {}", loc::t("SectionDockLayout"), loc::t("Dimensions"));
    let mut entries = Vec::with_capacity(96);

    let mut add = |page: SettingsPage, section: &str, items: &[(&str, &str, &'static str)]| {
        for &(title_key, row_id, keywords) in items {
            let id = if row_id.is_empty() { title_key } else { row_id };
            entries.push(SettingsSearchEntry::with_row_id(
                page, title_key, section, keywords, id,
            ));
        }
    };

    // Animations
    add(
        SettingsPage::Animations,
        "Animations",
        &[
            (
                "Animations",
                "AnimMasterSwitch",
                "animations motion effects master enable",
            ),
            (
                "Magnification",
                "AnimMagnifySwitch",
                "magnify zoom hover size spread speed lift",
            ),
            (
                "AnimResetAll",
                "",
                "animation effect mouse-over launch bounce restore attention press close reset",
            ),
            (
                "AnimGenieEffect",
                "",
                "genie window minimize restore transition",
            ),
        ],
    );
    // Dock — layout & dimensions
    add(
        SettingsPage::Dock,
        &dock_layout,
        &[
            (
                "DockAlignment",
                "",
                "position edge bottom left right top alignment",
            ),
            ("DockSize", "", "icon size tiny small compact medium large"),
            (
                "StartPlacement",
                "",
                "start button placement end hidden in widgets trailing",
            ),
            ("StartWidgetIndex", "", "start widget index position order"),
            ("DockScale", "", "zoom scale percentage"),
            ("DockIconScale", "", "icon size scale percentage"),
            (
                "AiUsageCompact",
                "",
                "ai usage limit compact collapse hover expand",
            ),
            (
                "WidgetMediaCompact",
                "",
                "media music spotify album art cover sound wave compact collapse hover expand",
            ),
            ("DockBottomGap", "", "bottom margin distance pixels"),
            (
                "DockContentEdgePad",
                "",
                "edge padding margin side right left pixels",
            ),
            ("DockIconPadding", "", "icon spacing padding pixels"),
            ("LayoutFullWidth", "", "fill screen edge to edge width"),
            (
                "ContentAlignment",
                "",
                "content align start center end icons",
            ),
            ("DockWidthMode", "", "width mode pixels percent fill auto"),
            ("DockHeightMode", "", "height mode pixels percent fill auto"),
            ("DockTopGap", "", "top gap pixels percent margin"),
        ],
    );
    // Dock — behavior
    add(
        SettingsPage::Dock,
        "SectionBehavior",
        &[
            ("AutoHide", "", "hide smart always never"),
            ("FocusMode", "", "focus mode minimal widgets"),
            (
                "RevealDockOnWinKey",
                "",
                "windows key reveal show hotkey fullscreen",
            ),
            (
                "PreviewsEnabled",
                "",
                "hover thumbnail preview disabled hint",
            ),
        ],
    );
    // Displays (unified Dock & Dynamic Island multi-monitor settings)
    add(
        SettingsPage::Displays,
        "SectionDisplays",
        &[
            (
                "TargetDisplay",
                "",
                "main dock display monitor screen 2 secondary ekran ikinci coklu ekran",
            ),
            (
                "AllMonitors",
                "",
                "multi monitor displays all screens coklu ekran",
            ),
            ("CurrentDesktopOnly", "", "virtual desktop current only"),
            (
                "MirrorMainDock",
                "",
                "mirror main dock secondary display monitor duplicate ekran",
            ),
            (
                "SecondaryApps",
                "",
                "secondary monitor apps windows current all ekran",
            ),
            (
                "SecondaryWidgets",
                "",
                "secondary monitor widgets clock stats ekran",
            ),
            (
                "DynamicIslandHorizontalPosition",
                "",
                "dynamic island position horizontal left center right reset display monitor konum",
            ),
            (
                "DynamicIslandFollowMouse",
                "",
                "dynamic island follow active mouse cursor display monitor fare",
            ),
        ],
    );
    // Dock — interactions (row_ids must stay identical to `target_row` ids in `ui/settings.rs`)
    add(
        SettingsPage::Dock,
        "SectionInteractions",
        &[
            ("ShowSearchButton", "", "search button show hide ara gizle"),
            (
                "ShowTaskViewButton",
                "",
                "task view virtual desktop gizle gorev gorunumu",
            ),
            ("TrayApps", "", "system tray icons apps"),
            ("RecycleBin", "", "trash delete files"),
            ("WidgetShowDesktop", "", "show desktop button"),
            (
                "MiddleClickAction",
                "",
                "middle click close new window mouse wheel",
            ),
        ],
    );
    // Dynamic Island
    add(
        SettingsPage::DynamicIsland,
        "DynamicIslandTitle",
        &[
            (
                "DynamicIslandStyleLabel",
                "",
                "dynamic island style notch floating pill",
            ),
            (
                "DynamicIslandLayoutLabel",
                "",
                "dynamic island layout paged strip carousel",
            ),
            (
                "DynamicIslandShowFocusWidgets",
                "",
                "dynamic island focus mode widgets show",
            ),
            (
                "DynamicIslandVisibility",
                "",
                "dynamic island visibility desktop always top above windows full screen",
            ),
            (
                "DynamicIslandHideFullscreen",
                "",
                "dynamic island fullscreen hide app display",
            ),
            (
                "DynamicIslandAutoHide",
                "",
                "dynamic island auto hide top edge hover",
            ),
            (
                "DynamicIslandIdleMode",
                "",
                "dynamic island idle resting mode full minimal closed hidden",
            ),
            (
                "DynamicIslandClosedDisplay",
                "",
                "dynamic island closed minimal display line clock music ai usage off",
            ),
            (
                "DynamicIslandHoverExpand",
                "",
                "dynamic island hover expand mouse open",
            ),
            (
                "DynamicIslandAutoClose",
                "",
                "dynamic island auto collapse close delay seconds timeout",
            ),
            (
                "DynamicIslandScale",
                "",
                "dynamic island scale size zoom percent",
            ),
            (
                "PrivacyIndicatorsEnabled",
                "",
                "privacy indicators camera microphone dots indicator green orange",
            ),
        ],
    );
    add(
        SettingsPage::DynamicIsland,
        "SectionIslandHuds",
        &[
            (
                "HudVolumeEnabled",
                "",
                "hud volume audio sound pill dynamic island",
            ),
            (
                "HudBrightnessEnabled",
                "",
                "hud brightness screen backlight display dynamic island",
            ),
            (
                "HudCapsLockEnabled",
                "",
                "hud caps lock num lock keyboard indicator dynamic island",
            ),
            (
                "HudKeyboardLangEnabled",
                "",
                "hud keyboard layout language input switcher dynamic island",
            ),
            (
                "HudPowerEnabled",
                "",
                "hud power charging battery plugged unplugged dynamic island",
            ),
            (
                "HudNetworkEnabled",
                "",
                "hud network wifi ethernet connection status dynamic island",
            ),
            (
                "HudBluetoothEnabled",
                "",
                "hud bluetooth device connected wireless dynamic island",
            ),
            (
                "HudDurationMs",
                "",
                "hud display duration timeout milliseconds dynamic island",
            ),
            (
                "IslandNotificationsEnabled",
                "",
                "notifications mirror toast alert windows dynamic island",
            ),
            (
                "IslandNotificationsDuration",
                "",
                "notification duration timeout milliseconds dynamic island",
            ),
            (
                "IslandNotificationsRespectFocus",
                "",
                "notifications pause focus mode quiet dynamic island",
            ),
        ],
    );
    // Widgets — inline card settings
    const WIDGET_SETTINGS: &[(&str, &str, &str, &str, &str)] = &[
        (
            "dev_resend",
            "AiUsageApiKeyLabel",
            "WidgetDevResend",
            "dev_resend_api_key",
            "resend api key token",
        ),
        (
            "dev_linear",
            "AiUsageApiKeyLabel",
            "WidgetDevLinear",
            "dev_linear_api_key",
            "linear api key token",
        ),
        (
            "dev_supabase",
            "DeveloperAccessToken",
            "WidgetDevSupabase",
            "dev_supabase_token",
            "supabase api key pat token",
        ),
        (
            "dev_supabase",
            "DeveloperProjectRef",
            "WidgetDevSupabase",
            "supabase_project_ref",
            "supabase project ref id",
        ),
        (
            "dev_github_notifications",
            "DeveloperGitHubToken",
            "WidgetDevGitHub",
            "dev_github_token",
            "github pr pull requests issues stars activity api key pat token",
        ),
        (
            "dev_leetcode",
            "DeveloperUsername",
            "WidgetDevLeetCode",
            "leetcode_username",
            "leetcode user username account",
        ),
        (
            "fin_total_revenue",
            "FinanceMonthlyGoal",
            "WidgetFinTotalRevenue",
            "finance_monthly_goal_usd",
            "finance revenue goal monthly usd target pace",
        ),
        (
            "fin_stripe",
            "AiUsageApiKeyLabel",
            "WidgetFinStripe",
            "fin_stripe_api_key",
            "finance stripe revenue api key restricted token",
        ),
        (
            "fin_polar",
            "AiUsageApiKeyLabel",
            "WidgetFinPolar",
            "fin_polar_api_key",
            "finance polar revenue api key token",
        ),
        (
            "fin_lemon_squeezy",
            "AiUsageApiKeyLabel",
            "WidgetFinLemonSqueezy",
            "fin_lemon_squeezy_api_key",
            "finance lemon squeezy revenue api key token",
        ),
        (
            "fin_paddle",
            "AiUsageApiKeyLabel",
            "WidgetFinPaddle",
            "fin_paddle_api_key",
            "finance paddle revenue api key token",
        ),
        (
            "fin_gumroad",
            "AiUsageApiKeyLabel",
            "WidgetFinGumroad",
            "fin_gumroad_api_key",
            "finance gumroad revenue api key token",
        ),
        (
            "fin_dodo",
            "AiUsageApiKeyLabel",
            "WidgetFinDodo",
            "fin_dodo_api_key",
            "finance dodo payments revenue api key token",
        ),
        (
            "fin_shopify",
            "FinanceShopifyDomain",
            "WidgetFinShopify",
            "shopify_store_domain",
            "finance shopify store domain myshopify.com",
        ),
        (
            "fin_shopify",
            "FinanceShopifyToken",
            "WidgetFinShopify",
            "fin_shopify_token",
            "finance shopify admin access token api key",
        ),
        (
            "calendar",
            "CalendarSourceLabel",
            "WidgetCalendar",
            "calendar_ics_source",
            "calendar ics ical url file google meet zoom teams webex meeting schedule takvim",
        ),
        (
            "calendar",
            "CalendarShowAllDay",
            "WidgetCalendar",
            "CalendarShowAllDay",
            "calendar all day events holidays timeline",
        ),
        (
            "clock",
            "ClockFormat24Hour",
            "WidgetClock",
            "",
            "time 24 hour am pm clock",
        ),
        (
            "clock",
            "ClockShowSeconds",
            "WidgetClock",
            "",
            "clock seconds time",
        ),
        (
            "clock",
            "DateStyleDayShort",
            "WidgetClock",
            "",
            "weekday date day month numeric hidden",
        ),
        (
            "clock",
            "ClockDateLayout",
            "WidgetClock",
            "",
            "date beside below layout",
        ),
        (
            "clock",
            "ClockDateFormat",
            "WidgetClock",
            "",
            "date format yyyy mm dd",
        ),
        (
            "worldclock",
            "WorldClockWatchlist",
            "WidgetWorldClock",
            "",
            "world clock timezone utc cities istanbul london new york tokyo globe saat",
        ),
        (
            "prayer",
            "PrayerCountryLabel",
            "WidgetPrayer",
            "",
            "prayer namaz ezan adhan country location",
        ),
        (
            "prayer",
            "PrayerCityLabel",
            "WidgetPrayer",
            "",
            "prayer namaz ezan adhan city location",
        ),
        (
            "prayer",
            "PrayerMethodLabel",
            "WidgetPrayer",
            "",
            "prayer namaz calculation method diyanet mwl isna umm al qura",
        ),
        (
            "prayer",
            "PrayerReminders",
            "WidgetPrayer",
            "",
            "prayer namaz reminder notification alert dynamic island lead minutes",
        ),
        (
            "social_youtube",
            "SocialYoutubeChannelLabel",
            "WidgetSocialYouTube",
            "",
            "youtube social channel handle subscribers views videos",
        ),
        (
            "social_youtube",
            "SocialYoutubeApiKeyLabel",
            "WidgetSocialYouTube",
            "",
            "youtube social api key dpapi token googleapis",
        ),
        (
            "markets",
            "MarketsPrimarySymbol",
            "WidgetMarkets",
            "",
            "markets finance crypto btc bitcoin eth ethereum fx forex usd try eur gold xau dolar euro altin doviz kripto borsa",
        ),
        (
            "privacy",
            "PrivacyGuardCompactMode",
            "WidgetPrivacy",
            "",
            "privacy mic mute microphone camera webcam guard on air compact",
        ),
        (
            "stats",
            "Cpu",
            "StatsSettingsHeading",
            "",
            "cpu processor meter percentage",
        ),
        (
            "uptime",
            "UptimeUrlLabel",
            "WidgetUptime",
            "UptimeUrlLabel",
            "uptime site monitor http https latency availability endpoints down",
        ),
        (
            "stats",
            "Memory",
            "StatsSettingsHeading",
            "",
            "ram memory meter percentage",
        ),
        (
            "stats",
            "Gpu",
            "StatsSettingsHeading",
            "",
            "gpu graphics meter percentage",
        ),
        (
            "stats",
            "GpuTemperature",
            "StatsSettingsHeading",
            "",
            "gpu temperature thermal degrees celsius fahrenheit sicaklik",
        ),
        (
            "weather",
            "WeatherUnit",
            "WidgetWeather",
            "",
            "weather temperature unit celsius fahrenheit c f",
        ),
        (
            "weather",
            "WeatherCompactMode",
            "WidgetWeather",
            "",
            "weather compact mode chip",
        ),
        (
            "storage",
            "StorageCompactMode",
            "WidgetStorage",
            "",
            "storage compact mode drive disk",
        ),
        (
            "netspeed",
            "NetSpeedCompactMode",
            "WidgetNetSpeed",
            "",
            "net speed network internet compact mode mini graph",
        ),
        (
            "netspeed",
            "NetSpeedPerAppUsage",
            "WidgetNetSpeed",
            "",
            "net speed network internet apps usage per app process bandwidth",
        ),
        (
            "media",
            "MediaWaveformEnabled",
            "WidgetMedia",
            "",
            "media live audio waveform visualizer bars music",
        ),
        (
            "media",
            "MediaLyricsEnabled",
            "WidgetMedia",
            "",
            "media synced song lyrics lrclib music",
        ),
        (
            "media",
            "MediaLyricsPillEnabled",
            "WidgetMedia",
            "",
            "media lyric line closed island pill music",
        ),
        (
            "audio",
            "WheelVolume",
            "WidgetAudio",
            "",
            "audio wheel volume mouse wheel over dock change volume",
        ),
        (
            "brightness",
            "BrightnessUnison",
            "WidgetBrightness",
            "BrightnessUnison",
            "brightness monitorian ddc ci screen backlight display dimmer sun unison link",
        ),
        (
            "brightness",
            "BrightnessShowPercent",
            "WidgetBrightness",
            "BrightnessShowPercent",
            "brightness percentage sun icon dock chip display",
        ),
        (
            "brightness",
            "BrightnessWheel",
            "WidgetBrightness",
            "BrightnessWheelEnabled",
            "brightness mouse wheel scroll step display",
        ),
        (
            "brightness",
            "BrightnessWheelStep",
            "WidgetBrightness",
            "BrightnessWheelStep",
            "brightness wheel step percent increment display",
        ),
        (
            "countdown",
            "CountdownDefaultMinutes",
            "WidgetCountdown",
            "",
            "countdown timer default minutes duration",
        ),
        (
            "bluetoothbattery",
            "WirelessBatteryAlertLabel",
            "WidgetBluetoothBattery",
            "WirelessBatteryLowThreshold",
            "wireless bluetooth battery low alert threshold percent",
        ),
        (
            "bluetoothbattery",
            "RestoreIgnoredDevices",
            "WidgetBluetoothBattery",
            "",
            "wireless bluetooth restore ignored hidden devices",
        ),
        (
            "bluetoothbattery",
            "WirelessMultiBrandEnabled",
            "WidgetBluetoothBattery",
            "",
            "wireless bluetooth multi brand headset mouse protocols hid logitech razer corsair steelseries",
        ),
        (
            "awake",
            "AwakeKeepDisplay",
            "WidgetAwake",
            "AwakeKeepDisplay",
            "keep awake caffeine coffee sleep screen display on dim",
        ),
        (
            "awake",
            "AwakeDefaultDuration",
            "WidgetAwake",
            "AwakeDefaultMinutes",
            "keep awake caffeine coffee sleep duration minutes hours indefinite timer",
        ),
        (
            "focus",
            "FocusMinutesLabel",
            "WidgetFocus",
            "FocusMinutes",
            "pomodoro focus minutes duration",
        ),
        (
            "focus",
            "FocusBreakMinutesLabel",
            "WidgetFocus",
            "FocusBreakMinutes",
            "pomodoro break minutes rest",
        ),
        (
            "focus",
            "FocusSessionsLabel",
            "WidgetFocus",
            "FocusSessions",
            "pomodoro sessions count rounds",
        ),
        (
            "aiusage_claude",
            "AiUsageRingLabel",
            "WidgetAiUsage",
            "",
            "ai usage ring quota highest session weekly",
        ),
        (
            "twitch",
            "TwitchChannelsLabel",
            "WidgetTwitch",
            "TwitchChannels",
            "twitch live stream channel channels viewers following",
        ),
        (
            "kick",
            "KickChannelsLabel",
            "WidgetKick",
            "KickChannels",
            "kick live stream channel channels viewers followers following",
        ),
    ];
    add(
        SettingsPage::Widgets,
        "WidgetDensity",
        &[
            (
                "WidgetDensityCompact",
                "",
                "density override per widget shrink priority compact full",
            ),
            (
                "ShrinkPriority",
                "",
                "shrink priority overflow compact bias",
            ),
        ],
    );
    // Themes
    add(
        SettingsPage::Themes,
        "SectionTheme",
        &[
            (
                "ThemePack",
                "",
                "theme pack gallery presets catppuccin gruvbox nord prism solarized tokyo night",
            ),
            (
                "ThemeStudioTitle",
                "ThemeStudio",
                "theme studio custom preset liquid glass acrylic mica oled flat minimal vibrant",
            ),
            ("Theme", "", "dark light system appearance"),
            (
                "SearchLabelApplicationIcons",
                "ThemeApplicationIcons",
                "application icons theme icon pack",
            ),
            (
                "DockBackground",
                "",
                "glass solid none transparent background",
            ),
            (
                "SurfaceOpacityLabel",
                "SurfaceOpacityLabel:Dock",
                "dock transparency opacity",
            ),
            ("DockCornerRadius", "", "round corners radius visual"),
            (
                "ThemeAdvancedTokens",
                "ThemeTokens",
                "theme tokens editor advanced color brush",
            ),
            (
                "ThemeBrushPicker",
                "",
                "hsv gradient alpha hex stops angle brush picker",
            ),
            (
                "StartButtonColor",
                "",
                "start button windows logo color colour",
            ),
            ("SearchButtonColor", "", "search button icon color colour"),
            (
                "TaskViewButtonColor",
                "",
                "task view button icon color colour",
            ),
        ],
    );
    add(
        SettingsPage::Themes,
        "SectionGlassEffect",
        &[
            (
                "GlassBlurLabel",
                "",
                "glass blur bulaniklik clear crystal frost",
            ),
            (
                "GlassSaturationLabel",
                "",
                "glass vibrancy saturation canlilik doygunluk clear crystal",
            ),
            (
                "GlassEdgeGlowLabel",
                "",
                "glass edge glow light kenar isigi clear crystal",
            ),
            (
                "GlassReadabilityLabel",
                "",
                "glass readability contrast text bright backdrop okunurluk kontrast",
            ),
            (
                "GlassPointerLightLabel",
                "",
                "glass pointer cursor reflection imlec yansima clear crystal",
            ),
        ],
    );
    add(
        SettingsPage::Themes,
        "Animations",
        &[
            (
                "FisheyeIntensity",
                "",
                "fisheye magnification strength intensity subtle normal strong",
            ),
            (
                "MagnificationExpandsDock",
                "",
                "magnification expands dock grow widen cursor",
            ),
            ("AnimationFps", "", "fps frame rate hz refresh animations"),
        ],
    );
    add(
        SettingsPage::Themes,
        "SectionSurfaces",
        &[
            ("SurfaceDock", "", "dock acrylic material surface"),
            ("SurfaceMenu", "", "menu acrylic material surface"),
            ("SurfaceWidget", "", "widget acrylic material surface"),
            ("SurfaceSettings", "", "settings acrylic material surface"),
            (
                "DynamicIslandTitle",
                "DynamicIslandSurface",
                "dynamic island glass solid black surface material",
            ),
            (
                "SurfaceOpacityLabel",
                "SurfaceOpacityLabel:Surfaces",
                "surface transparent opacity",
            ),
            (
                "SurfaceOpacityLabel",
                "DynamicIslandOpacity",
                "dynamic island transparency opacity",
            ),
            (
                "DynamicIslandUseTheme",
                "",
                "dynamic island theme colour match dock",
            ),
            (
                "DynamicIslandBackground",
                "",
                "dynamic island background colour custom hex",
            ),
        ],
    );
    // AI Accounts
    add(
        SettingsPage::AiAccounts,
        "AiAccountsHeading",
        &[
            (
                "AiUsageCursorAccountLabel",
                "SettingDescAiUsageCursorAccount",
                "cursor oauth pkce sign in account ai",
            ),
            (
                "AiUsageApiKeyLabel",
                "AiUsageApiKeyPlaceholder",
                "api key token dpapi claude codex opencode copilot deepseek ollama kimi moonshot openrouter cursor ai account",
            ),
            (
                "AiUsageAccountLabel",
                "SettingDescAiUsageAccount",
                "ai accounts provider connection test claude codex opencode copilot deepseek ollama kimi moonshot openrouter cursor",
            ),
        ],
    );
    // Preferences
    add(
        SettingsPage::Shortcuts,
        "SectionHotkeys",
        &[
            ("LauncherHotkey", "", "hotkey shortcut launcher search open"),
            ("DockHotkey", "", "hotkey shortcut dock focus keyboard"),
            (
                "HotkeyIslandToggle",
                "",
                "hotkey shortcut dynamic island toggle show hide",
            ),
        ],
    );
    add(
        SettingsPage::Preferences,
        "SectionSystem",
        &[
            ("Startup", "", "run at startup boot launch"),
            (
                "CommandPaletteCompat",
                "",
                "command palette launcher powertoys cmdpal flow raycast fluent search listary ueli keypirinha everything wox topmost focus flyout",
            ),
        ],
    );
    if crate::platform::uri_protocol::is_supported() {
        add(
            SettingsPage::Preferences,
            "SectionSystem",
            &[(
                "UriProtocolRegistration",
                "",
                "uri protocol deep link opentaskbar scheme command palette powertoys flow launcher raycast cli",
            )],
        );
    }
    add(
        SettingsPage::Preferences,
        "Preferences",
        &[("Language", "", "locale culture language translation")],
    );
    add(
        SettingsPage::Preferences,
        "ReplaceWindowsTaskbar",
        &[(
            "ReplaceWindowsTaskbar",
            "",
            "windows taskbar dock replace alongside",
        )],
    );
    if opentaskbar_platform::app_identity::is_packaged() {
        add(
            SettingsPage::Preferences,
            "CheckForUpdates",
            &[("StoreUpdates", "", "microsoft store update version")],
        );
    } else {
        add(
            SettingsPage::Preferences,
            "CheckForUpdates",
            &[
                ("CheckUpdatesSetting", "", "update check automatic version"),
                ("AutoUpdateSetting", "", "auto update install background"),
            ],
        );
    }
    add(
        SettingsPage::Preferences,
        "Backup",
        &[
            ("SettingsBackup", "", "export import backup restore json"),
            ("ResetDefaults", "", "reset restore defaults factory"),
        ],
    );
    // About
    add(
        SettingsPage::About,
        "About",
        &[
            ("Version", "", "build version"),
            ("PrivacyPolicy", "", "privacy policy data collection"),
        ],
    );
    add(
        SettingsPage::About,
        "Diagnostics",
        &[
            ("DataFolder", "", "data folder path files"),
            ("OpenLogFile", "", "log file diagnostics open"),
            ("WindowsTaskbar", "", "restore windows original taskbar"),
        ],
    );

    for &(widget_id, title_key, section_key, row_id, keywords) in WIDGET_SETTINGS {
        let id = if row_id.is_empty() { title_key } else { row_id };
        entries.push(SettingsSearchEntry::widget_setting(
            widget_id,
            title_key,
            section_key,
            keywords,
            id,
        ));
    }

    for widget in widgets::catalog_widgets() {
        let keywords = if widget.id == "brightness" {
            "brightness monitorian ddc ci screen backlight display dimmer sun unison link"
        } else {
            widget.id
        };
        entries.push(SettingsSearchEntry {
            page: SettingsPage::Widgets,
            title: widgets::widget_name(widget.id),
            section: super::settings::category_label(widget.category),
            keywords,
            widget_filter: Some(widget.category),
            expand_widget: None,
            row_id: format!("widget-{}", widget.id),
        });
    }

    entries
}

/// Match every whitespace-separated term against the entry's title, section, page and
/// extra keywords. Matching is locale-tolerant so Turkish `ı`/`İ` also match plain `i`.
pub(crate) fn search<'a>(
    entries: &'a [SettingsSearchEntry],
    query: &str,
) -> Vec<&'a SettingsSearchEntry> {
    let terms: Vec<String> = query
        .split_whitespace()
        .map(normalize)
        .filter(|term| !term.is_empty())
        .collect();
    if terms.is_empty() {
        return Vec::new();
    }

    let mut haystack = String::with_capacity(128);
    let mut results = Vec::new();
    for entry in entries {
        haystack.clear();
        normalize_into(&entry.title, &mut haystack);
        haystack.push(' ');
        normalize_into(&entry.section, &mut haystack);
        haystack.push(' ');
        normalize_into(&entry.page.title(), &mut haystack);
        haystack.push(' ');
        normalize_into(entry.keywords, &mut haystack);
        if terms.iter().all(|term| haystack.contains(term.as_str())) {
            results.push(entry);
            if results.len() >= 80 {
                break;
            }
        }
    }
    results
}

fn normalize_into(value: &str, out: &mut String) {
    for ch in value.chars() {
        match ch {
            'ı' | 'İ' | 'I' => out.push('i'),
            '\u{0307}' => {}
            c if c.is_ascii() => out.push(c.to_ascii_lowercase()),
            c => {
                for lc in c.to_lowercase() {
                    if lc == 'ı' {
                        out.push('i');
                    } else if lc != '\u{0307}' {
                        out.push(lc);
                    }
                }
            }
        }
    }
}

fn normalize(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    normalize_into(value, &mut out);
    out
}

#[cfg(test)]
mod tests;
