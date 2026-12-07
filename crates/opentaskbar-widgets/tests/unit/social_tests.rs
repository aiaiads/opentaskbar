use super::*;

#[test]
fn compact_count_formats_units_thousands_millions_billions_and_rollovers() {
    assert_eq!(format_compact_count(0), "0");
    assert_eq!(format_compact_count(42), "42");
    assert_eq!(format_compact_count(999), "999");
    assert_eq!(format_compact_count(1_000), "1K");
    assert_eq!(format_compact_count(1_250), "1.3K");
    assert_eq!(format_compact_count(12_400), "12.4K");
    assert_eq!(format_compact_count(21_700), "21.7K");
    assert_eq!(format_compact_count(999_949), "999.9K");
    assert_eq!(format_compact_count(999_950), "1M");
    assert_eq!(format_compact_count(1_000_000), "1M");
    assert_eq!(format_compact_count(1_200_000), "1.2M");
    assert_eq!(format_compact_count(12_345_678), "12.3M");
    assert_eq!(format_compact_count(999_950_000), "1B");
    assert_eq!(format_compact_count(1_500_000_000), "1.5B");
}

#[test]
fn grouped_count_inserts_commas_every_three_digits() {
    assert_eq!(format_grouped_count(0), "0");
    assert_eq!(format_grouped_count(999), "999");
    assert_eq!(format_grouped_count(1_000), "1,000");
    assert_eq!(format_grouped_count(12_450), "12,450");
    assert_eq!(format_grouped_count(1_234_567), "1,234,567");
}

#[test]
fn youtube_query_builder_switches_between_for_handle_and_id() {
    let by_id = build_youtube_channels_path("UC_x5XG1OV2P6uZZ5FSM9Ttw", "AIzaSyTestKey")
        .expect("channel ID path");
    assert_eq!(
        by_id,
        "/youtube/v3/channels?part=snippet,statistics&id=UC_x5XG1OV2P6uZZ5FSM9Ttw&key=AIzaSyTestKey"
    );
    assert!(!by_id.contains("forHandle="));

    let by_handle =
        build_youtube_channels_path("  @GoogleDevelopers  ", "AIzaSy+Key&1").expect("handle path");
    assert_eq!(
        by_handle,
        "/youtube/v3/channels?part=snippet,statistics&forHandle=GoogleDevelopers&key=AIzaSy%2BKey%261"
    );
    assert!(!by_handle.contains("&id="));

    // Bare username/nick (without leading `@`) and full URLs auto-map to `forHandle`.
    let by_bare_nick =
        build_youtube_channels_path("Elraenn", "AIzaSyTestKey").expect("bare nick path");
    assert_eq!(
        by_bare_nick,
        "/youtube/v3/channels?part=snippet,statistics&forHandle=Elraenn&key=AIzaSyTestKey"
    );
    let by_url = build_youtube_channels_path("https://www.youtube.com/@MrBeast/about", "AIzaKey")
        .expect("url handle path");
    assert_eq!(
        by_url,
        "/youtube/v3/channels?part=snippet,statistics&forHandle=MrBeast&key=AIzaKey"
    );
    let by_channel_url = build_youtube_channels_path(
        "https://m.youtube.com/channel/UC_x5XG1OV2P6uZZ5FSM9Ttw/videos",
        "AIzaKey",
    )
    .expect("url channel id path");
    assert_eq!(
        by_channel_url,
        "/youtube/v3/channels?part=snippet,statistics&id=UC_x5XG1OV2P6uZZ5FSM9Ttw&key=AIzaKey"
    );

    // Reject blank inputs, bare `@`, and whitespace/control characters.
    assert!(build_youtube_channels_path("", "key").is_none());
    assert!(build_youtube_channels_path("@", "key").is_none());
    assert!(build_youtube_channels_path("UC123", "").is_none());
    assert!(build_youtube_channels_path("@bad handle", "key").is_none());
    assert!(build_youtube_channels_path("UC123", "bad key").is_none());
}

#[test]
fn instagram_path_builder_uses_v21_fields_and_rejects_unsafe_ids() {
    let path = build_instagram_account_path(" 17841400008460056 ").expect("valid account id");
    assert_eq!(
        path,
        "/v21.0/17841400008460056?fields=username,followers_count,follows_count,media_count"
    );
    assert!(build_instagram_account_path("").is_none());
    assert!(build_instagram_account_path("../me").is_none());
    assert!(build_instagram_account_path("123/media").is_none());
    assert!(build_instagram_account_path("123?access_token=abc").is_none());
}

#[test]
fn youtube_fixture_parser_extracts_channel_title_and_statistics() {
    let fixture = r#"{
        "kind": "youtube#channelListResponse",
        "items": [
            {
                "id": "UC_x5XG1OV2P6uZZ5FSM9Ttw",
                "snippet": {
                    "title": "Google for Developers"
                },
                "statistics": {
                    "viewCount": "248910234",
                    "subscriberCount": "2380000",
                    "hiddenSubscriberCount": false,
                    "videoCount": "6120"
                }
            }
        ]
    }"#;
    let parsed = parse_youtube_channels_response(fixture).expect("valid youtube fixture");
    assert_eq!(parsed.title, "Google for Developers");
    assert_eq!(parsed.subscriber_count, 2_380_000);
    assert_eq!(parsed.view_count, 248_910_234);
    assert_eq!(parsed.video_count, 6_120);
    assert!(!parsed.hidden_subscriber_count);

    // Hidden subscriber count defaults to 0 instead of failing.
    let hidden = r#"{
        "items": [{
            "snippet": { "title": "Private Subs" },
            "statistics": { "hiddenSubscriberCount": true, "viewCount": "500", "videoCount": "3" }
        }]
    }"#;
    let parsed_hidden = parse_youtube_channels_response(hidden).expect("hidden subs fixture");
    assert!(parsed_hidden.hidden_subscriber_count);
    assert_eq!(parsed_hidden.subscriber_count, 0);
    assert_eq!(parsed_hidden.view_count, 500);
    assert_eq!(parsed_hidden.video_count, 3);

    // Empty items array returns NotFound.
    assert_eq!(
        parse_youtube_channels_response(r#"{"items":[]}"#),
        Err(SocialError::NotFound)
    );
    // Malformed JSON returns InvalidResponse.
    assert_eq!(
        parse_youtube_channels_response("not json"),
        Err(SocialError::InvalidResponse)
    );
}

#[test]
fn instagram_fixture_parser_extracts_username_and_counts() {
    let fixture = r#"{
        "username": "opentaskbar",
        "followers_count": 21700,
        "follows_count": 148,
        "media_count": 86,
        "id": "17841400008460056"
    }"#;
    let parsed = parse_instagram_account_response(fixture).expect("valid instagram fixture");
    assert_eq!(parsed.username, "opentaskbar");
    assert_eq!(parsed.followers_count, 21_700);
    assert_eq!(parsed.follows_count, 148);
    assert_eq!(parsed.media_count, 86);

    // Strips accidental leading `@` and accepts string-encoded numbers.
    let string_nums = r#"{
        "username": "@creator_studio",
        "followers_count": "12400",
        "follows_count": "320",
        "media_count": "54"
    }"#;
    let parsed_str = parse_instagram_account_response(string_nums).expect("string counts fixture");
    assert_eq!(parsed_str.username, "creator_studio");
    assert_eq!(parsed_str.followers_count, 12_400);

    // Graph API error body returns InvalidResponse.
    let err_body = r#"{"error":{"message":"Invalid OAuth access token","code":190}}"#;
    assert_eq!(
        parse_instagram_account_response(err_body),
        Err(SocialError::InvalidResponse)
    );
}

#[test]
fn http_status_classification_handles_401_403_404_429_and_retry_after_backoff() {
    assert_eq!(
        classify_social_http_response(401, "{}", None, parse_instagram_account_response),
        Err(SocialError::Unauthorized)
    );
    assert_eq!(
        classify_social_http_response(403, "{}", None, parse_youtube_channels_response),
        Err(SocialError::Unauthorized)
    );
    assert_eq!(
        classify_social_http_response(404, "{}", None, parse_instagram_account_response),
        Err(SocialError::NotFound)
    );
    assert_eq!(
        classify_social_http_response(429, "{}", Some(180), parse_youtube_channels_response),
        Err(SocialError::RateLimited {
            retry_after_secs: Some(180)
        })
    );
    assert_eq!(
        classify_social_http_response(503, "", None, parse_youtube_channels_response),
        Err(SocialError::Network)
    );

    assert_eq!(
        social_retry_delay(SocialError::RateLimited {
            retry_after_secs: Some(180)
        }),
        Duration::from_secs(180)
    );
    assert_eq!(
        social_retry_delay(SocialError::RateLimited {
            retry_after_secs: Some(5)
        }),
        Duration::from_secs(SOCIAL_RATE_LIMIT_MIN_SECS)
    );
    assert_eq!(
        social_retry_delay(SocialError::RateLimited {
            retry_after_secs: Some(99_999)
        }),
        Duration::from_secs(SOCIAL_RATE_LIMIT_MAX_SECS)
    );
    assert_eq!(
        social_retry_delay(SocialError::RateLimited {
            retry_after_secs: None
        }),
        Duration::from_secs(SOCIAL_RATE_LIMIT_DEFAULT_SECS)
    );
    assert_eq!(
        social_retry_delay(SocialError::Unauthorized),
        Duration::from_secs(SOCIAL_AUTH_ERROR_RETRY_SECS)
    );
    assert_eq!(
        social_retry_delay(SocialError::Network),
        Duration::from_secs(SOCIAL_TRANSIENT_RETRY_SECS)
    );
}

#[test]
fn refresh_gate_enforces_ten_minute_poll_backoff_and_config_requirement() {
    let mut slot = SocialWidgetSnapshot::<YouTubeStats>::default();
    let t0 = Instant::now();

    // Unconfigured: never schedules a fetch.
    assert!(prepare_refresh(&mut slot, "", true, false, t0).is_none());
    assert_eq!(slot.error, Some(SocialError::NotConfigured));
    assert!(prepare_refresh(&mut slot, "@demo", false, false, t0).is_none());
    assert_eq!(slot.error, Some(SocialError::NotConfigured));

    // Configured: first refresh runs and marks loading.
    let gen1 = prepare_refresh(&mut slot, "@demo", true, false, t0).expect("first fetch");
    assert!(slot.loading);
    assert!(prepare_refresh(&mut slot, "@demo", true, false, t0).is_none());

    // Apply success; next automatic fetch waits full 10 minutes.
    apply_refresh_result(
        &mut slot,
        gen1,
        Ok(YouTubeStats {
            title: "Demo".to_owned(),
            subscriber_count: 12_400,
            view_count: 500_000,
            video_count: 40,
            hidden_subscriber_count: false,
        }),
        t0,
    );
    assert!(!slot.loading);
    assert!(
        prepare_refresh(
            &mut slot,
            "@demo",
            true,
            false,
            t0 + Duration::from_secs(599)
        )
        .is_none()
    );
    let gen2 = prepare_refresh(&mut slot, "@demo", true, false, t0 + SOCIAL_POLL_INTERVAL)
        .expect("10-minute poll due");

    // 429 preserves last good data while setting Retry-After backoff.
    apply_refresh_result(
        &mut slot,
        gen2,
        Err(SocialError::RateLimited {
            retry_after_secs: Some(120),
        }),
        t0 + SOCIAL_POLL_INTERVAL,
    );
    assert!(slot.data.is_some());
    assert!(
        prepare_refresh(
            &mut slot,
            "@demo",
            true,
            false,
            t0 + SOCIAL_POLL_INTERVAL + Duration::from_secs(119)
        )
        .is_none()
    );
    // Manual force refresh must still respect an active 429 Retry-After backoff window.
    assert!(
        prepare_refresh(
            &mut slot,
            "@demo",
            true,
            true,
            t0 + SOCIAL_POLL_INTERVAL + Duration::from_secs(10),
        )
        .is_none()
    );
    // Once the 429 window expires, forced refresh runs even inside the normal 10-minute cadence.
    let gen3 = prepare_refresh(
        &mut slot,
        "@demo",
        true,
        true,
        t0 + SOCIAL_POLL_INTERVAL + Duration::from_secs(121),
    )
    .expect("forced refresh after rate-limit backoff");

    // 401 clears stale data so invalid credentials surface cleanly.
    apply_refresh_result(
        &mut slot,
        gen3,
        Err(SocialError::Unauthorized),
        t0 + SOCIAL_POLL_INTERVAL + Duration::from_secs(125),
    );
    assert!(slot.data.is_none());
    assert_eq!(slot.error, Some(SocialError::Unauthorized));
}

#[test]
fn secret_keys_match_dpapi_contract() {
    assert_eq!(
        social_secret_key("social_youtube"),
        Some("social_youtube_api_key")
    );
    assert_eq!(
        social_secret_key("SocialYouTube"),
        Some("social_youtube_api_key")
    );
    assert_eq!(
        social_secret_key("social_instagram"),
        Some("social_instagram_token")
    );
    assert_eq!(
        social_secret_key("SocialInstagram"),
        Some("social_instagram_token")
    );
    assert_eq!(social_secret_key("unknown"), None);
}

#[test]
fn instagram_handle_normalization_strips_at_and_rejects_invalid_chars() {
    assert_eq!(
        normalize_instagram_handle("@kspinfps"),
        Some("kspinfps".to_owned())
    );
    assert_eq!(
        normalize_instagram_handle("kspinfps"),
        Some("kspinfps".to_owned())
    );
    assert_eq!(
        normalize_instagram_handle("  @OpenTaskbar.App_01  "),
        Some("opentaskbar.app_01".to_owned())
    );
    let max_len = "a".repeat(30);
    assert_eq!(normalize_instagram_handle(&max_len), Some(max_len));

    // Reject empty, bare `@`, double `@`, over-30 chars, path traversal, and invalid chars.
    assert_eq!(normalize_instagram_handle(""), None);
    assert_eq!(normalize_instagram_handle("   "), None);
    assert_eq!(normalize_instagram_handle("@"), None);
    assert_eq!(normalize_instagram_handle("@@kspinfps"), None);
    assert_eq!(normalize_instagram_handle(&"a".repeat(31)), None);
    assert_eq!(normalize_instagram_handle("bad handle"), None);
    assert_eq!(normalize_instagram_handle("user/posts"), None);
    assert_eq!(normalize_instagram_handle("user?tab=1"), None);
    assert_eq!(normalize_instagram_handle("a..b"), None);
    assert_eq!(normalize_instagram_handle("user!name"), None);
    assert_eq!(normalize_instagram_handle("@ünicöde"), None);
}

#[test]
fn instagram_mode_selection_prefers_graph_api_only_for_numeric_id_with_token() {
    // Numeric Business/Creator Account ID + token -> Graph API mode.
    assert_eq!(
        resolve_instagram_fetch_mode("17841400008460056", true),
        Some(InstagramFetchMode::GraphApi {
            account_id: "17841400008460056".to_owned(),
        })
    );
    // Numeric Account ID without token -> not configured (needs token).
    assert_eq!(
        resolve_instagram_fetch_mode("17841400008460056", false),
        None
    );
    // Username without token -> Public mode.
    assert_eq!(
        resolve_instagram_fetch_mode("kspinfps", false),
        Some(InstagramFetchMode::PublicProfile {
            username: "kspinfps".to_owned(),
        })
    );
    assert_eq!(
        resolve_instagram_fetch_mode("@kspinfps", false),
        Some(InstagramFetchMode::PublicProfile {
            username: "kspinfps".to_owned(),
        })
    );
    // Username even when a token is stored -> Public mode.
    assert_eq!(
        resolve_instagram_fetch_mode("@kspinfps", true),
        Some(InstagramFetchMode::PublicProfile {
            username: "kspinfps".to_owned(),
        })
    );
    assert_eq!(
        resolve_instagram_fetch_mode("creator.name", true),
        Some(InstagramFetchMode::PublicProfile {
            username: "creator.name".to_owned(),
        })
    );
    // Explicit `@` prefix forces public username lookup even for digits.
    assert_eq!(
        resolve_instagram_fetch_mode("@12345", false),
        Some(InstagramFetchMode::PublicProfile {
            username: "12345".to_owned(),
        })
    );
    // Blank or invalid targets return None regardless of token.
    assert_eq!(resolve_instagram_fetch_mode("", true), None);
    assert_eq!(resolve_instagram_fetch_mode("bad handle!", true), None);
    assert_eq!(resolve_instagram_fetch_mode("bad handle!", false), None);

    // Public path builders normalize handles cleanly.
    assert_eq!(
        build_instagram_web_profile_path("@kspinfps").as_deref(),
        Some("/api/v1/users/web_profile_info/?username=kspinfps")
    );
    assert_eq!(
        build_instagram_public_page_path("@kspinfps").as_deref(),
        Some("/kspinfps/")
    );
}

#[test]
fn instagram_web_profile_info_json_parser_extracts_stats_and_handles_errors() {
    let fixture = r#"{
        "data": {
            "user": {
                "username": "kspinfps",
                "edge_followed_by": { "count": 12345 },
                "edge_follow": { "count": 450 },
                "edge_owner_to_timeline_media": { "count": 89 }
            }
        },
        "status": "ok"
    }"#;
    let parsed =
        parse_instagram_web_profile_response(fixture).expect("valid web_profile_info fixture");
    assert_eq!(parsed.username, "kspinfps");
    assert_eq!(parsed.followers_count, 12_345);
    assert_eq!(parsed.follows_count, 450);
    assert_eq!(parsed.media_count, 89);

    // Null user indicates account does not exist.
    assert_eq!(
        parse_instagram_web_profile_response(r#"{"data":{"user":null},"status":"ok"}"#),
        Err(SocialError::NotFound)
    );

    // Rate-limit failure message maps to RateLimited.
    assert_eq!(
        parse_instagram_web_profile_response(
            r#"{"message":"Please wait a few minutes before you try again.","require_login":true,"status":"fail"}"#
        ),
        Err(SocialError::RateLimited {
            retry_after_secs: None
        })
    );

    // Unexpected HTML returns InvalidResponse (so the caller falls back cleanly).
    assert_eq!(
        parse_instagram_web_profile_response("<!DOCTYPE html><html><body>Login</body></html>"),
        Err(SocialError::InvalidResponse)
    );
}

#[test]
fn instagram_og_description_fallback_parser_handles_compact_and_grouped_counts() {
    let compact_k = parse_instagram_og_description_content(
        "12.3K Followers, 450 Following, 89 Posts - See Instagram photos and videos from Kspin (@kspinfps)",
        "fallback_user",
    )
    .expect("12.3K og:description");
    assert_eq!(compact_k.username, "kspinfps");
    assert_eq!(compact_k.followers_count, 12_300);
    assert_eq!(compact_k.follows_count, 450);
    assert_eq!(compact_k.media_count, 89);

    let grouped = parse_instagram_og_description_content(
        "1,234 Followers, 56 Following, 7 Posts",
        "@demo_user",
    )
    .expect("comma-grouped og:description");
    assert_eq!(grouped.username, "demo_user");
    assert_eq!(grouped.followers_count, 1_234);
    assert_eq!(grouped.follows_count, 56);
    assert_eq!(grouped.media_count, 7);

    let compact_m = parse_instagram_og_description_content(
        "2.5M Followers, 10 Following, 120 Posts - Official account",
        "big_creator",
    )
    .expect("2.5M og:description");
    assert_eq!(compact_m.username, "big_creator");
    assert_eq!(compact_m.followers_count, 2_500_000);
    assert_eq!(compact_m.follows_count, 10);
    assert_eq!(compact_m.media_count, 120);

    // Localized decimal-comma compact counts (e.g. de-DE "1,2K", "2,45M") must not scale 10x.
    assert_eq!(parse_compact_count("1,2K"), Some(1_200));
    assert_eq!(parse_compact_count("2,45M"), Some(2_450_000));
    assert_eq!(parse_compact_count("1,234"), Some(1_234));

    // Full HTML extraction supports swapped attribute order and single quotes.
    let html = r#"<!DOCTYPE html><html><head>
        <meta content="12.3K Followers, 450 Following, 89 Posts - See Instagram photos &amp; videos from Kspin (@kspinfps)" property="og:description" />
    </head><body></body></html>"#;
    let from_html = parse_instagram_html_og_description(html, "kspinfps").expect("html meta tag");
    assert_eq!(from_html.username, "kspinfps");
    assert_eq!(from_html.followers_count, 12_300);
    assert_eq!(from_html.follows_count, 450);
    assert_eq!(from_html.media_count, 89);

    // Login wall HTML without follower counts returns InvalidResponse.
    let login_wall = r#"<html><head><meta property="og:description" content="Create an account or log in to Instagram." /></head></html>"#;
    assert_eq!(
        parse_instagram_html_og_description(login_wall, "kspinfps"),
        Err(SocialError::InvalidResponse)
    );
}

#[test]
fn instagram_public_fetch_falls_back_once_and_returns_rate_limited_on_double_throttle() {
    // Primary 429 -> single HTML fallback succeeds.
    let mut fallback_calls = 0usize;
    let recovered = fetch_instagram_public_stats_with(
        "@kspinfps",
        |_api| Some((429, String::new(), Some(300))),
        |page| {
            fallback_calls += 1;
            assert_eq!(page, "/kspinfps/");
            Some((
                200,
                r#"<meta property="og:description" content="1,234 Followers, 56 Following, 7 Posts" />"#
                    .to_owned(),
                None,
            ))
        },
    )
    .expect("fallback recovery");
    assert_eq!(fallback_calls, 1);
    assert_eq!(recovered.username, "kspinfps");
    assert_eq!(recovered.followers_count, 1_234);

    // Primary 429 + fallback 429 -> RateLimited with conservative backoff.
    let both_limited = fetch_instagram_public_stats_with(
        "kspinfps",
        |_api| Some((429, String::new(), Some(240))),
        |_page| Some((429, String::new(), Some(600))),
    );
    assert_eq!(
        both_limited,
        Err(SocialError::RateLimited {
            retry_after_secs: Some(600)
        })
    );

    // Primary 200 valid JSON -> fallback is never called.
    let mut called_fallback = false;
    let primary_ok = fetch_instagram_public_stats_with(
        "kspinfps",
        |_api| {
            Some((
                200,
                r#"{"data":{"user":{"username":"kspinfps","edge_followed_by":{"count":500},"edge_follow":{"count":10},"edge_owner_to_timeline_media":{"count":5}}},"status":"ok"}"#.to_owned(),
                None,
            ))
        },
        |_page| {
            called_fallback = true;
            None
        },
    )
    .expect("primary JSON ok");
    assert!(!called_fallback);
    assert_eq!(primary_ok.followers_count, 500);

    // Username without token immediately passes refresh guard.
    let mut slot = SocialWidgetSnapshot::<InstagramStats>::default();
    let t0 = Instant::now();
    let configured = resolve_instagram_fetch_mode("@kspinfps", false).is_some();
    assert!(configured);
    assert!(prepare_refresh(&mut slot, "@kspinfps", configured, false, t0).is_some());
}

#[test]
fn instagram_handle_normalization_strips_profile_urls_and_rejects_other_hosts() {
    assert_eq!(
        normalize_instagram_handle("https://instagram.com/kspinfps"),
        Some("kspinfps".to_owned())
    );
    assert_eq!(
        normalize_instagram_handle("https://www.instagram.com/KspinFPS/"),
        Some("kspinfps".to_owned())
    );
    assert_eq!(
        normalize_instagram_handle("http://m.instagram.com/@OpenTaskbar.App_01/"),
        Some("opentaskbar.app_01".to_owned())
    );
    assert_eq!(
        normalize_instagram_handle("www.instagram.com/kspinfps/"),
        Some("kspinfps".to_owned())
    );
    assert_eq!(
        normalize_instagram_handle("instagram.com/kspinfps"),
        Some("kspinfps".to_owned())
    );
    // Preserve bare handles starting with `m.` or `www.`.
    assert_eq!(
        normalize_instagram_handle("m.creator"),
        Some("m.creator".to_owned())
    );
    // Reject non-Instagram hosts, empty paths, nested paths, and query/fragment injection.
    assert_eq!(
        normalize_instagram_handle("https://evil.com/kspinfps"),
        None
    );
    assert_eq!(normalize_instagram_handle("https://instagram.com/"), None);
    assert_eq!(
        normalize_instagram_handle("https://instagram.com/kspinfps/reels"),
        None
    );
    assert_eq!(
        normalize_instagram_handle("https://instagram.com/kspinfps?igsh=123"),
        None
    );
    assert_eq!(
        normalize_instagram_handle("https://instagram.com/kspinfps#top"),
        None
    );
}

#[test]
fn youtube_target_normalization_and_mode_selection_support_nicks_handles_ids_and_urls() {
    // Bare nick / handle / URL variants normalize cleanly to Handle.
    assert_eq!(
        normalize_youtube_target("Elraenn"),
        Some(YouTubeTarget::Handle("Elraenn".to_owned()))
    );
    assert_eq!(
        normalize_youtube_target("  @MrBeast  "),
        Some(YouTubeTarget::Handle("MrBeast".to_owned()))
    );
    assert_eq!(
        normalize_youtube_target("https://www.youtube.com/@Elraenn"),
        Some(YouTubeTarget::Handle("Elraenn".to_owned()))
    );
    assert_eq!(
        normalize_youtube_target("https://www.youtube.com/@Elraenn/about/"),
        Some(YouTubeTarget::Handle("Elraenn".to_owned()))
    );
    assert_eq!(
        normalize_youtube_target("http://m.youtube.com/@Elraenn/videos"),
        Some(YouTubeTarget::Handle("Elraenn".to_owned()))
    );
    assert_eq!(
        normalize_youtube_target("www.youtube.com/@Elraenn/featured"),
        Some(YouTubeTarget::Handle("Elraenn".to_owned()))
    );
    assert_eq!(
        normalize_youtube_target("youtube.com/Elraenn/"),
        Some(YouTubeTarget::Handle("Elraenn".to_owned()))
    );
    // Preserve handles that start with `m.` or `www.`.
    assert_eq!(
        normalize_youtube_target("m.creator"),
        Some(YouTubeTarget::Handle("m.creator".to_owned()))
    );
    // Channel ID variants (raw 24-char UC... or channel/UC... or full URL).
    let uc = "UC51-ljNFrvY5ZmV0C_61XcA";
    assert_eq!(
        normalize_youtube_target(uc),
        Some(YouTubeTarget::ChannelId(uc.to_owned()))
    );
    assert_eq!(
        normalize_youtube_target(&format!("channel/{uc}")),
        Some(YouTubeTarget::ChannelId(uc.to_owned()))
    );
    assert_eq!(
        normalize_youtube_target(&format!("https://www.youtube.com/channel/{uc}/about")),
        Some(YouTubeTarget::ChannelId(uc.to_owned()))
    );

    // Reject empty, traversal, query/fragment injection, foreign hosts, and overlong handles.
    assert_eq!(normalize_youtube_target(""), None);
    assert_eq!(normalize_youtube_target("   "), None);
    assert_eq!(normalize_youtube_target("@"), None);
    assert_eq!(normalize_youtube_target("@@Elraenn"), None);
    assert_eq!(normalize_youtube_target("a..b"), None);
    assert_eq!(normalize_youtube_target("bad handle"), None);
    assert_eq!(normalize_youtube_target("Elraenn\nfoo"), None);
    assert_eq!(normalize_youtube_target("Elraenn\x00"), None);
    assert_eq!(normalize_youtube_target("Elraenn?sub=1"), None);
    assert_eq!(normalize_youtube_target("Elraenn#about"), None);
    assert_eq!(normalize_youtube_target("https://evil.com/@Elraenn"), None);
    assert_eq!(normalize_youtube_target("https://www.youtube.com/"), None);
    assert_eq!(normalize_youtube_target("channel/not_valid_id"), None);
    assert_eq!(normalize_youtube_target(&"a".repeat(65)), None);
    assert!(normalize_youtube_target(&"a".repeat(64)).is_some());

    // Dual-mode selection: zero API key -> PublicChannel; with optional API key -> DataApi.
    assert_eq!(
        resolve_youtube_fetch_mode("Elraenn", false),
        Some(YouTubeFetchMode::PublicChannel {
            path: "/@Elraenn/about".to_owned(),
            fallback_title: "@Elraenn".to_owned(),
        })
    );
    assert_eq!(
        resolve_youtube_fetch_mode(uc, false),
        Some(YouTubeFetchMode::PublicChannel {
            path: format!("/channel/{uc}/about"),
            fallback_title: uc.to_owned(),
        })
    );
    assert_eq!(
        resolve_youtube_fetch_mode("Elraenn", true),
        Some(YouTubeFetchMode::DataApi {
            target: "@Elraenn".to_owned(),
        })
    );
    assert_eq!(
        resolve_youtube_fetch_mode(uc, true),
        Some(YouTubeFetchMode::DataApi {
            target: uc.to_owned(),
        })
    );
    assert!(social_is_configured(SOCIAL_YOUTUBE_ID, "Elraenn"));
    assert!(social_is_configured(SOCIAL_YOUTUBE_ID, "@MrBeast"));
    assert!(social_is_configured(
        SOCIAL_YOUTUBE_ID,
        "https://www.youtube.com/@Elraenn/about"
    ));
    assert!(!social_is_configured(SOCIAL_YOUTUBE_ID, ""));
    assert!(!social_is_configured(SOCIAL_YOUTUBE_ID, "bad handle!"));
}

#[test]
fn youtube_public_about_html_parser_extracts_about_view_model_and_ignores_page_decoys() {
    // Mirrors real YouTube `/@Elraenn/about` HTML where a trailer video's viewCountText and a
    // featured channel's subscriberCountText/videoCountText appear earlier in ytInitialData.
    let realistic_html = r#"<!DOCTYPE html><html><head>
        <meta property="og:title" content="Elraenn">
    </head><body><script>
        var ytInitialData = {
            "renderers": ["channelMetadataRenderer","aboutChannelViewModel"],
            "trailer": {"viewCountText":{"simpleText":"15,586,146 views"}},
            "featuredChannel": {
                "videoCountText":{"runs":[{"text":"209"},{"text":" videos"}]},
                "subscriberCountText":{"simpleText":"1.03M subscribers"}
            },
            "metadata":{"channelMetadataRenderer":{"title":"Elraenn Fallback"}},
            "onResponseReceivedEndpoints":[{"aboutChannelViewModel":{
                "description":"Official \"Elraenn\" channel",
                "subscriberCountText":"3.96M subscribers",
                "viewCountText":"1,733,220,459 views",
                "videoCountText":"1,780 videos"
            }}]
        };
    </script></body></html>"#;

    let parsed =
        parse_youtube_public_about_html(realistic_html, "@Elraenn").expect("realistic /about HTML");
    assert_eq!(parsed.title, "Elraenn");
    assert_eq!(parsed.subscriber_count, 3_960_000);
    assert_eq!(parsed.view_count, 1_733_220_459);
    assert_eq!(parsed.video_count, 1_780);
    assert!(!parsed.hidden_subscriber_count);

    // Fallback to `channelMetadataRenderer.title` with JSON escapes (`\"`, `\\`, `\u0026`)
    // and `simpleText` count objects when `aboutChannelViewModel` and `og:title` are absent.
    let simple_text_html = r#"<html><body><script>
        var ytInitialData = {
            "channelMetadataRenderer":{"title":"Studio \"Alpha\" \u0026 Beta\\Live"},
            "subscriberCountText":{"simpleText":"529M subscribers"},
            "viewCountText":{"simpleText":"149,423,311,889 views"},
            "videoCountText":{"simpleText":"842 videos"}
        };
    </script></body></html>"#;
    let parsed_escaped = parse_youtube_public_about_html(simple_text_html, "@fallback")
        .expect("simpleText + escaped title");
    assert_eq!(parsed_escaped.title, r#"Studio "Alpha" & Beta\Live"#);
    assert_eq!(parsed_escaped.subscriber_count, 529_000_000);
    assert_eq!(parsed_escaped.view_count, 149_423_311_889);
    assert_eq!(parsed_escaped.video_count, 842);
    assert!(!parsed_escaped.hidden_subscriber_count);

    // Hidden subscriber count inside `aboutChannelViewModel` must NOT pick up an earlier
    // featured channel's subscriberCountText, and falls back to `fallback_title` cleanly.
    let hidden_subs_html = r#"<html><body><script>
        var ytInitialData = {
            "featuredChannel":{"subscriberCountText":{"simpleText":"999K subscribers"}},
            "aboutChannelViewModel":{
                "viewCountText":"12,345 views",
                "videoCountText":"14 videos"
            }
        };
    </script></body></html>"#;
    let parsed_hidden =
        parse_youtube_public_about_html(hidden_subs_html, "@PrivateCreator").expect("hidden subs");
    assert_eq!(parsed_hidden.title, "@PrivateCreator");
    assert!(parsed_hidden.hidden_subscriber_count);
    assert_eq!(parsed_hidden.subscriber_count, 0);
    assert_eq!(parsed_hidden.view_count, 12_345);
    assert_eq!(parsed_hidden.video_count, 14);

    // Consent wall or non-channel HTML without any stats returns InvalidResponse.
    let consent_wall = r#"<!DOCTYPE html><html><head><meta property="og:title" content="YouTube"></head><body>Before you continue to YouTube</body></html>"#;
    assert_eq!(
        parse_youtube_public_about_html(consent_wall, "@Elraenn"),
        Err(SocialError::InvalidResponse)
    );
}

#[test]
fn youtube_public_fetch_classifies_statuses_without_auth_errors_and_passes_refresh_guard() {
    let ok = fetch_youtube_public_stats_with("Elraenn", |path| {
        assert_eq!(path, "/@Elraenn/about");
        Some((
            200,
            r#"<meta property="og:title" content="Elraenn"><script>{"aboutChannelViewModel":{"subscriberCountText":"3.96M subscribers","viewCountText":"1,733,220,459 views","videoCountText":"1,780 videos"}}</script>"#.to_owned(),
            None,
        ))
    })
    .expect("public youtube ok");
    assert_eq!(ok.title, "Elraenn");
    assert_eq!(ok.subscriber_count, 3_960_000);

    assert_eq!(
        fetch_youtube_public_stats_with("missing_channel", |_| Some((404, String::new(), None))),
        Err(SocialError::NotFound)
    );
    assert_eq!(
        fetch_youtube_public_stats_with("Elraenn", |_| Some((429, String::new(), Some(240)))),
        Err(SocialError::RateLimited {
            retry_after_secs: Some(240)
        })
    );
    // 401/403 on unauthenticated public lookup must map to RateLimited, never Unauthorized.
    assert_eq!(
        fetch_youtube_public_stats_with("Elraenn", |_| Some((403, String::new(), Some(120)))),
        Err(SocialError::RateLimited {
            retry_after_secs: Some(120)
        })
    );
    assert_eq!(
        fetch_youtube_public_stats_with("Elraenn", |_| Some((401, String::new(), None))),
        Err(SocialError::RateLimited {
            retry_after_secs: None
        })
    );
    assert_eq!(
        fetch_youtube_public_stats_with("Elraenn", |_| Some((503, String::new(), None))),
        Err(SocialError::Network)
    );
    assert_eq!(
        fetch_youtube_public_stats_with("Elraenn", |_| None),
        Err(SocialError::Network)
    );
    assert_eq!(
        fetch_youtube_public_stats_with("bad handle!", |_| None),
        Err(SocialError::NotConfigured)
    );

    // Bare nick without API key immediately passes refresh guard.
    let mut slot = SocialWidgetSnapshot::<YouTubeStats>::default();
    let t0 = Instant::now();
    let configured = is_youtube_configured("Elraenn");
    assert!(configured);
    assert!(prepare_refresh(&mut slot, "Elraenn", configured, false, t0).is_some());
}
