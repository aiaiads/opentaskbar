//! Opt-in Social widget telemetry (`social_youtube`, `social_instagram`).
//!
//! Supported backends:
//! - YouTube Data API v3 (`https://www.googleapis.com/youtube/v3/channels`)
//! - Meta Graph API v21.0 (`https://graph.facebook.com/v21.0/<account_id>`) when
//!   configured with a numeric Instagram Business/Creator Account ID and DPAPI token
//! - Public Instagram web profile lookup (`https://www.instagram.com/api/v1/users/web_profile_info/`
//!   with single `og:description` HTML fallback) when configured with a public `@username`
//!   without needing a Meta Graph API token
//!
//! Credentials live strictly in OpenTaskbar's Windows DPAPI secret store
//! (`social_youtube_api_key`, `social_instagram_token`) and are never logged or
//! persisted to `settings.json`. Zero network traffic runs until a widget is
//! enabled and configured.

use std::fmt::Write as _;

use serde_json::Value;

use crate::telemetry::{
    Arc, Duration, Instant, Mutex, has_dpapi_secret, loc, read_dpapi_secret, winhttp_json,
};

pub const SOCIAL_YOUTUBE_ID: &str = "social_youtube";
pub const SOCIAL_INSTAGRAM_ID: &str = "social_instagram";
pub const SOCIAL_YOUTUBE_SECRET_KEY: &str = "social_youtube_api_key";
pub const SOCIAL_INSTAGRAM_SECRET_KEY: &str = "social_instagram_token";

pub const YOUTUBE_API_HOST: &str = "www.googleapis.com";
pub const INSTAGRAM_API_HOST: &str = "graph.facebook.com";
pub const INSTAGRAM_PUBLIC_HOST: &str = "www.instagram.com";
pub const INSTAGRAM_WEB_APP_ID: &str = "936619743392459";
pub const INSTAGRAM_PUBLIC_USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

/// Default automatic polling cadence for social widgets (10 minutes).
pub const SOCIAL_POLL_INTERVAL: Duration = Duration::from_secs(600);
/// Default backoff when an API returns HTTP 429 without a `Retry-After` header.
pub const SOCIAL_RATE_LIMIT_DEFAULT_SECS: u64 = 600;
/// Bounds applied to provider-supplied `Retry-After` headers.
pub const SOCIAL_RATE_LIMIT_MIN_SECS: u64 = 60;
pub const SOCIAL_RATE_LIMIT_MAX_SECS: u64 = 3600;
/// Backoff after transient network / 5xx errors (5 minutes).
pub const SOCIAL_TRANSIENT_RETRY_SECS: u64 = 300;
/// Backoff after 401/403/404 errors (10 minutes).
pub const SOCIAL_AUTH_ERROR_RETRY_SECS: u64 = 600;

/// Failure modes for social API fetches.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SocialError {
    NotConfigured,
    Unauthorized,
    NotFound,
    RateLimited { retry_after_secs: Option<u32> },
    Network,
    InvalidResponse,
}

impl SocialError {
    /// Localized status key describing this error in chips, tooltips, flyouts, and Settings.
    pub const fn status_key(self) -> &'static str {
        match self {
            Self::NotConfigured => "SocialStatusConfigure",
            Self::Unauthorized => "SocialStatusAuthError",
            Self::NotFound => "SocialStatusNotFound",
            Self::RateLimited { .. } => "SocialStatusRateLimited",
            Self::Network | Self::InvalidResponse => "SocialStatusUnavailable",
        }
    }
}

/// Metrics returned by the YouTube Data API v3 `channels` endpoint.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct YouTubeStats {
    pub title: String,
    pub subscriber_count: u64,
    pub view_count: u64,
    pub video_count: u64,
    pub hidden_subscriber_count: bool,
}

/// Metrics returned for an Instagram account (Meta Graph API v21.0 or public web lookup).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InstagramStats {
    pub username: String,
    pub followers_count: u64,
    pub follows_count: u64,
    pub media_count: u64,
}

/// Backend mode selected for fetching Instagram profile metrics.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InstagramFetchMode {
    /// Official Meta Graph API v21.0 (numeric Business/Creator Account ID + DPAPI token).
    GraphApi { account_id: String },
    /// Public Instagram web profile lookup (username/handle, no token required).
    PublicProfile { username: String },
}

/// Per-widget cached telemetry and backoff state.
#[derive(Clone, Debug)]
pub struct SocialWidgetSnapshot<T> {
    pub data: Option<T>,
    pub error: Option<SocialError>,
    pub loading: bool,
    pub last_fetch: Option<Instant>,
    pub retry_at: Option<Instant>,
    pub target_id: String,
    pub generation: u64,
}

impl<T> Default for SocialWidgetSnapshot<T> {
    fn default() -> Self {
        Self {
            data: None,
            error: None,
            loading: false,
            last_fetch: None,
            retry_at: None,
            target_id: String::new(),
            generation: 0,
        }
    }
}

/// Shared runtime cache for both social widgets.
#[derive(Clone, Debug, Default)]
pub struct SocialCache {
    pub youtube: SocialWidgetSnapshot<YouTubeStats>,
    pub instagram: SocialWidgetSnapshot<InstagramStats>,
}

/// Maps a social widget id to its Windows DPAPI secret store key.
pub fn social_secret_key(widget_id: &str) -> Option<&'static str> {
    match widget_id.trim().to_ascii_lowercase().as_str() {
        "social_youtube" | "socialyoutube" | "youtube" => Some(SOCIAL_YOUTUBE_SECRET_KEY),
        "social_instagram" | "socialinstagram" | "instagram" => Some(SOCIAL_INSTAGRAM_SECRET_KEY),
        _ => None,
    }
}

/// Normalizes and validates an Instagram username/handle.
///
/// Strips one optional leading `@`, requires 1..=30 ASCII characters from
/// `[A-Za-z0-9._]`, rejects consecutive dots (`..`), and lowercases the handle.
pub fn normalize_instagram_handle(input: &str) -> Option<String> {
    let trimmed = input.trim();
    let handle = trimmed.strip_prefix('@').unwrap_or(trimmed);
    if handle.is_empty()
        || handle.len() > 30
        || handle.contains("..")
        || !handle
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_'))
    {
        return None;
    }
    Some(handle.to_ascii_lowercase())
}

/// Returns `true` when `input` looks like a numeric Meta Graph API Instagram
/// Business/Creator Account ID (`1..=128` ASCII digits, no leading `@`).
pub fn is_instagram_numeric_account_id(input: &str) -> bool {
    let trimmed = input.trim();
    !trimmed.is_empty() && trimmed.len() <= 128 && trimmed.bytes().all(|b| b.is_ascii_digit())
}

/// Selects the Instagram fetch mode for a configured target and token availability.
///
/// - Numeric Business/Creator Account ID + token -> `GraphApi`.
/// - Valid username/handle (without token, or even when a token is stored) -> `PublicProfile`.
/// - Numeric Account ID without a token -> `None` (Meta Graph API requires a token; prefix
///   with `@` to explicitly target a numeric username in public mode).
pub fn resolve_instagram_fetch_mode(target: &str, has_token: bool) -> Option<InstagramFetchMode> {
    let trimmed = target.trim();
    if trimmed.is_empty() {
        return None;
    }
    if is_instagram_numeric_account_id(trimmed) {
        return has_token.then(|| InstagramFetchMode::GraphApi {
            account_id: trimmed.to_owned(),
        });
    }
    normalize_instagram_handle(trimmed)
        .map(|username| InstagramFetchMode::PublicProfile { username })
}

/// True when the Instagram target can be fetched via public username lookup (no token needed)
/// or via Meta Graph API (numeric Business/Creator Account ID + stored DPAPI token).
pub fn is_instagram_configured(target_id: &str) -> bool {
    let has_token = has_dpapi_secret(SOCIAL_INSTAGRAM_SECRET_KEY);
    resolve_instagram_fetch_mode(target_id, has_token).is_some()
}

/// True when the widget has a valid target and (when required) a stored DPAPI secret.
///
/// - YouTube requires a non-empty channel ID/@handle and a stored DPAPI API key.
/// - Instagram accepts any public `@username` without a token, or a numeric Business/Creator
///   Account ID paired with a stored DPAPI Meta Graph API access token.
pub fn social_is_configured(widget_id: &str, target_id: &str) -> bool {
    match widget_id.trim().to_ascii_lowercase().as_str() {
        "social_instagram" | "socialinstagram" | "instagram" => is_instagram_configured(target_id),
        "social_youtube" | "socialyoutube" | "youtube" => {
            !target_id.trim().is_empty() && has_dpapi_secret(SOCIAL_YOUTUBE_SECRET_KEY)
        }
        _ => false,
    }
}

/// Formats a follower/subscriber/view count in compact chip form (e.g. `950`, `12.4K`, `1.2M`, `3.4B`).
pub fn format_compact_count(count: u64) -> String {
    if count < 1_000 {
        return count.to_string();
    }
    if count < 1_000_000 {
        let tenths = count.saturating_add(50) / 100;
        if tenths >= 10_000 {
            return "1M".to_owned();
        }
        return format_tenths_with_suffix(tenths, 'K');
    }
    if count < 1_000_000_000 {
        let tenths = count.saturating_add(50_000) / 100_000;
        if tenths >= 10_000 {
            return "1B".to_owned();
        }
        return format_tenths_with_suffix(tenths, 'M');
    }
    let tenths = count.saturating_add(50_000_000) / 100_000_000;
    format_tenths_with_suffix(tenths, 'B')
}

fn format_tenths_with_suffix(tenths: u64, suffix: char) -> String {
    let whole = tenths / 10;
    let frac = tenths % 10;
    if frac == 0 {
        format!("{whole}{suffix}")
    } else {
        format!("{whole}.{frac}{suffix}")
    }
}

/// Formats an integer count with ASCII comma thousands grouping (e.g. `12,450`, `1,234,567`).
pub fn format_grouped_count(count: u64) -> String {
    let digits = count.to_string();
    let len = digits.len();
    if len <= 3 {
        return digits;
    }
    let mut out = String::with_capacity(len + (len - 1) / 3);
    for (idx, ch) in digits.chars().enumerate() {
        if idx > 0 && (len - idx).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// RFC 3986 percent-encoding for URL query parameter values.
pub fn percent_encode_query(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

/// Builds the YouTube Data API v3 `channels` request path.
///
/// Inputs starting with `@` use `forHandle=<handle>`; channel IDs (`UC...`) use `id=<id>`.
/// Returns `None` if the channel input or API key is empty or contains invalid characters.
pub fn build_youtube_channels_path(channel_input: &str, api_key: &str) -> Option<String> {
    let channel = channel_input.trim();
    let key = api_key.trim();
    if channel.is_empty()
        || key.is_empty()
        || channel.chars().any(|c| c.is_whitespace() || c.is_control())
        || key.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return None;
    }
    let encoded_key = percent_encode_query(key);
    if let Some(handle) = channel.strip_prefix('@') {
        if handle.is_empty() {
            return None;
        }
        Some(format!(
            "/youtube/v3/channels?part=snippet,statistics&forHandle={}&key={encoded_key}",
            percent_encode_query(handle)
        ))
    } else {
        Some(format!(
            "/youtube/v3/channels?part=snippet,statistics&id={}&key={encoded_key}",
            percent_encode_query(channel)
        ))
    }
}

/// Builds the Meta Graph API v21.0 request path for an Instagram Business/Creator Account ID.
///
/// Rejects empty values and path traversal / query injection characters.
pub fn build_instagram_account_path(account_id: &str) -> Option<String> {
    let id = account_id.trim();
    if id.is_empty()
        || id.len() > 128
        || id.contains("..")
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
    {
        return None;
    }
    Some(format!(
        "/v21.0/{id}?fields=username,followers_count,follows_count,media_count"
    ))
}

/// Builds the public Instagram `web_profile_info` API path for a username/handle.
pub fn build_instagram_web_profile_path(username: &str) -> Option<String> {
    let handle = normalize_instagram_handle(username)?;
    Some(format!(
        "/api/v1/users/web_profile_info/?username={}",
        percent_encode_query(&handle)
    ))
}

/// Builds the public Instagram HTML profile page path (`/<handle>/`) used as a single fallback.
pub fn build_instagram_public_page_path(username: &str) -> Option<String> {
    let handle = normalize_instagram_handle(username)?;
    Some(format!("/{handle}/"))
}

/// Parses a compact or comma-grouped count token such as `"89"`, `"1,234"`,
/// `"12.3K"`, `"2.5M"`, or `"1.2B"` into a `u64`.
pub fn parse_compact_count(raw: &str) -> Option<u64> {
    let token = raw.trim();
    if token.is_empty() {
        return None;
    }
    let last = token.as_bytes().last().copied()?;
    let (num_part, multiplier): (&str, u64) = match last.to_ascii_uppercase() {
        b'K' => (&token[..token.len() - 1], 1_000),
        b'M' => (&token[..token.len() - 1], 1_000_000),
        b'B' => (&token[..token.len() - 1], 1_000_000_000),
        _ => (token, 1),
    };
    let num_part = num_part.trim();
    if num_part.is_empty() {
        return None;
    }
    let cleaned: String = if multiplier > 1 && !num_part.contains('.') {
        // Handle localized decimal commas such as `"1,2K"` or `"2,45M"` (1-2 trailing digits
        // after a single comma) without breaking thousands-grouped `"1,234K"`.
        if let Some((whole, frac)) = num_part.split_once(',')
            && !frac.contains(',')
            && (1..=2).contains(&frac.len())
            && !whole.is_empty()
            && whole.bytes().all(|b| b.is_ascii_digit())
            && frac.bytes().all(|b| b.is_ascii_digit())
        {
            format!("{whole}.{frac}")
        } else {
            num_part.chars().filter(|&c| c != ',').collect()
        }
    } else {
        num_part.chars().filter(|&c| c != ',').collect()
    };
    if multiplier == 1 {
        if cleaned.is_empty() || !cleaned.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        return cleaned.parse::<u64>().ok();
    }
    let (whole_str, frac_str) = match cleaned.split_once('.') {
        Some((w, f)) => (w, f),
        None => (cleaned.as_str(), ""),
    };
    if whole_str.is_empty()
        || !whole_str.bytes().all(|b| b.is_ascii_digit())
        || !frac_str.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let whole = whole_str.parse::<u64>().ok()?;
    let mut total = whole.checked_mul(multiplier)?;
    if !frac_str.is_empty() {
        let mut scale = multiplier;
        let mut frac_val: u64 = 0;
        let mut rounded = false;
        for byte in frac_str.bytes().take(10) {
            if scale >= 10 {
                scale /= 10;
                let digit = u64::from(byte - b'0');
                frac_val = frac_val.checked_add(digit.checked_mul(scale)?)?;
            } else if !rounded {
                if byte - b'0' >= 5 {
                    frac_val = frac_val.saturating_add(1);
                }
                rounded = true;
            }
        }
        total = total.checked_add(frac_val)?;
    }
    Some(total)
}

fn parse_u64_value(value: Option<&Value>) -> Option<u64> {
    let val = value?;
    val.as_u64()
        .or_else(|| val.as_str().and_then(|s| s.trim().parse::<u64>().ok()))
}

/// Parses a YouTube Data API v3 `channels?part=snippet,statistics` JSON payload.
pub fn parse_youtube_channels_response(body: &str) -> Result<YouTubeStats, SocialError> {
    let root: Value = serde_json::from_str(body).map_err(|_| SocialError::InvalidResponse)?;
    let items = root.get("items").and_then(Value::as_array);
    let Some(items) = items else {
        return Err(if root.get("error").is_some() {
            SocialError::InvalidResponse
        } else {
            SocialError::NotFound
        });
    };
    let Some(first) = items.first() else {
        return Err(SocialError::NotFound);
    };
    let title = first
        .get("snippet")
        .and_then(|snippet| snippet.get("title"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or(SocialError::InvalidResponse)?
        .to_owned();
    let stats = first
        .get("statistics")
        .and_then(Value::as_object)
        .ok_or(SocialError::InvalidResponse)?;
    let hidden_subscriber_count = stats
        .get("hiddenSubscriberCount")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let subscriber_count = match parse_u64_value(stats.get("subscriberCount")) {
        Some(count) => count,
        None if hidden_subscriber_count => 0,
        None => return Err(SocialError::InvalidResponse),
    };
    let view_count = parse_u64_value(stats.get("viewCount")).unwrap_or(0);
    let video_count = parse_u64_value(stats.get("videoCount")).unwrap_or(0);
    Ok(YouTubeStats {
        title,
        subscriber_count,
        view_count,
        video_count,
        hidden_subscriber_count,
    })
}

/// Parses a Meta Graph API v21.0 Instagram Business/Creator account JSON payload.
pub fn parse_instagram_account_response(body: &str) -> Result<InstagramStats, SocialError> {
    let root: Value = serde_json::from_str(body).map_err(|_| SocialError::InvalidResponse)?;
    let obj = root.as_object().ok_or(SocialError::InvalidResponse)?;
    if obj.contains_key("error") {
        return Err(SocialError::InvalidResponse);
    }
    let username = obj
        .get("username")
        .and_then(Value::as_str)
        .map(|s| s.trim().trim_start_matches('@'))
        .filter(|s| !s.is_empty())
        .ok_or(SocialError::InvalidResponse)?
        .to_owned();
    let followers_count =
        parse_u64_value(obj.get("followers_count")).ok_or(SocialError::InvalidResponse)?;
    let follows_count = parse_u64_value(obj.get("follows_count")).unwrap_or(0);
    let media_count = parse_u64_value(obj.get("media_count")).unwrap_or(0);
    Ok(InstagramStats {
        username,
        followers_count,
        follows_count,
        media_count,
    })
}

/// Parses an Instagram public `web_profile_info` JSON payload into [`InstagramStats`].
pub fn parse_instagram_web_profile_response(body: &str) -> Result<InstagramStats, SocialError> {
    let root: Value = serde_json::from_str(body).map_err(|_| SocialError::InvalidResponse)?;
    let obj = root.as_object().ok_or(SocialError::InvalidResponse)?;
    if obj
        .get("status")
        .and_then(Value::as_str)
        .is_some_and(|s| s.eq_ignore_ascii_case("fail"))
    {
        let message = obj
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_ascii_lowercase();
        if message.contains("wait") || message.contains("rate") || message.contains("limit") {
            return Err(SocialError::RateLimited {
                retry_after_secs: None,
            });
        }
        return Err(SocialError::InvalidResponse);
    }
    let data = obj
        .get("data")
        .and_then(Value::as_object)
        .ok_or(SocialError::InvalidResponse)?;
    let user_val = data.get("user").ok_or(SocialError::InvalidResponse)?;
    if user_val.is_null() {
        return Err(SocialError::NotFound);
    }
    let user = user_val.as_object().ok_or(SocialError::InvalidResponse)?;
    let username = user
        .get("username")
        .and_then(Value::as_str)
        .map(|s| s.trim().trim_start_matches('@'))
        .filter(|s| !s.is_empty())
        .ok_or(SocialError::InvalidResponse)?
        .to_owned();
    let followers_count = parse_u64_value(
        user.get("edge_followed_by")
            .and_then(|edge| edge.get("count")),
    )
    .ok_or(SocialError::InvalidResponse)?;
    let follows_count =
        parse_u64_value(user.get("edge_follow").and_then(|edge| edge.get("count"))).unwrap_or(0);
    let media_count = parse_u64_value(
        user.get("edge_owner_to_timeline_media")
            .and_then(|edge| edge.get("count")),
    )
    .unwrap_or(0);
    Ok(InstagramStats {
        username,
        followers_count,
        follows_count,
        media_count,
    })
}

fn decode_basic_html_entities(input: &str) -> String {
    input
        .replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&#039;", "'")
        .replace("&apos;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&nbsp;", " ")
        .replace("&#160;", " ")
}

/// Extracts the `content` attribute of the first `<meta>` tag whose `attr_name` equals `attr_value`.
fn extract_html_meta_content(html: &str, attr_name: &str, attr_value: &str) -> Option<String> {
    let bytes = html.as_bytes();
    let mut i = 0;
    while i + 5 < bytes.len() {
        if bytes[i] == b'<'
            && bytes[i + 1..i + 5].eq_ignore_ascii_case(b"meta")
            && bytes[i + 5].is_ascii_whitespace()
        {
            let mut pos = i + 6;
            let mut matched = false;
            let mut content: Option<&str> = None;
            while pos < bytes.len() {
                while pos < bytes.len() && (bytes[pos].is_ascii_whitespace() || bytes[pos] == b'/')
                {
                    pos += 1;
                }
                if pos >= bytes.len() || bytes[pos] == b'>' {
                    pos = pos.saturating_add(1);
                    break;
                }
                let name_start = pos;
                while pos < bytes.len()
                    && !bytes[pos].is_ascii_whitespace()
                    && !matches!(bytes[pos], b'=' | b'>' | b'/')
                {
                    pos += 1;
                }
                let name = &html[name_start..pos];
                while pos < bytes.len() && bytes[pos].is_ascii_whitespace() {
                    pos += 1;
                }
                let value = if pos < bytes.len() && bytes[pos] == b'=' {
                    pos += 1;
                    while pos < bytes.len() && bytes[pos].is_ascii_whitespace() {
                        pos += 1;
                    }
                    if pos < bytes.len() && matches!(bytes[pos], b'"' | b'\'') {
                        let quote = bytes[pos];
                        pos += 1;
                        let val_start = pos;
                        while pos < bytes.len() && bytes[pos] != quote {
                            pos += 1;
                        }
                        let val = &html[val_start..pos];
                        if pos < bytes.len() {
                            pos += 1;
                        }
                        val
                    } else {
                        let val_start = pos;
                        while pos < bytes.len()
                            && !bytes[pos].is_ascii_whitespace()
                            && bytes[pos] != b'>'
                        {
                            pos += 1;
                        }
                        &html[val_start..pos]
                    }
                } else {
                    ""
                };
                if name.eq_ignore_ascii_case(attr_name) && value.eq_ignore_ascii_case(attr_value) {
                    matched = true;
                } else if name.eq_ignore_ascii_case("content") {
                    content = Some(value);
                }
            }
            if matched && let Some(val) = content {
                return Some(decode_basic_html_entities(val));
            }
            i = pos;
        } else {
            i += 1;
        }
    }
    None
}

/// Parses an Instagram `og:description` content string such as
/// `"12.3K Followers, 450 Following, 89 Posts - See Instagram photos and videos from ... (@user)"`
/// into [`InstagramStats`].
pub fn parse_instagram_og_description_content(
    content: &str,
    fallback_username: &str,
) -> Result<InstagramStats, SocialError> {
    let decoded = decode_basic_html_entities(content);
    let stats_section = decoded
        .split(" - ")
        .next()
        .and_then(|s| s.split(" – ").next())
        .and_then(|s| s.split(" — ").next())
        .unwrap_or(&decoded);

    let tokens: Vec<&str> = stats_section.split_whitespace().collect();
    let mut followers: Option<u64> = None;
    let mut following: Option<u64> = None;
    let mut posts: Option<u64> = None;

    for pair in tokens.windows(2) {
        let label = pair[1]
            .trim_end_matches([',', '.', ';', ':', '-', '–', '—'])
            .to_ascii_lowercase();
        match label.as_str() {
            "followers" | "follower" if followers.is_none() => {
                followers = parse_compact_count(pair[0]);
            }
            "following" if following.is_none() => {
                following = parse_compact_count(pair[0]);
            }
            "posts" | "post" if posts.is_none() => {
                posts = parse_compact_count(pair[0]);
            }
            _ => {}
        }
    }

    let followers_count = followers.ok_or(SocialError::InvalidResponse)?;
    let parsed_username = decoded.find("(@").and_then(|start| {
        let rest = &decoded[start + 2..];
        let end = rest.find(')')?;
        normalize_instagram_handle(&rest[..end])
    });
    let username = parsed_username
        .or_else(|| normalize_instagram_handle(fallback_username))
        .ok_or(SocialError::InvalidResponse)?;

    Ok(InstagramStats {
        username,
        followers_count,
        follows_count: following.unwrap_or(0),
        media_count: posts.unwrap_or(0),
    })
}

/// Extracts and parses the public `og:description` (or `description`) meta tag from an
/// Instagram profile HTML page into [`InstagramStats`].
pub fn parse_instagram_html_og_description(
    html: &str,
    fallback_username: &str,
) -> Result<InstagramStats, SocialError> {
    let content = extract_html_meta_content(html, "property", "og:description")
        .or_else(|| extract_html_meta_content(html, "name", "description"))
        .ok_or(SocialError::InvalidResponse)?;
    parse_instagram_og_description_content(&content, fallback_username)
}

/// Maps an HTTP status code and optional `Retry-After` header into a typed social result.
pub fn classify_social_http_response<T>(
    status: u32,
    body: &str,
    retry_after: Option<u32>,
    parse: impl FnOnce(&str) -> Result<T, SocialError>,
) -> Result<T, SocialError> {
    match status {
        200..=299 => parse(body),
        401 | 403 => Err(SocialError::Unauthorized),
        404 => Err(SocialError::NotFound),
        429 => Err(SocialError::RateLimited {
            retry_after_secs: retry_after,
        }),
        _ => Err(SocialError::Network),
    }
}

/// Computes the automatic retry backoff for a failed social API fetch.
///
/// Honors HTTP 429 `Retry-After` headers within bounded limits so rate limits
/// can expire without hammering the API.
pub fn social_retry_delay(error: SocialError) -> Duration {
    let secs = match error {
        SocialError::RateLimited { retry_after_secs } => retry_after_secs
            .map_or(SOCIAL_RATE_LIMIT_DEFAULT_SECS, |s| {
                u64::from(s).clamp(SOCIAL_RATE_LIMIT_MIN_SECS, SOCIAL_RATE_LIMIT_MAX_SECS)
            }),
        SocialError::Unauthorized | SocialError::NotFound | SocialError::NotConfigured => {
            SOCIAL_AUTH_ERROR_RETRY_SECS
        }
        SocialError::Network | SocialError::InvalidResponse => SOCIAL_TRANSIENT_RETRY_SECS,
    };
    Duration::from_secs(secs)
}

/// Synchronous YouTube Data API v3 fetch. Never logs the API key or full query string.
pub fn fetch_youtube_stats(channel_id: &str, api_key: &str) -> Result<YouTubeStats, SocialError> {
    let path =
        build_youtube_channels_path(channel_id, api_key).ok_or(SocialError::NotConfigured)?;
    let (status, body, retry_after) = winhttp_json(
        "GET",
        YOUTUBE_API_HOST,
        &path,
        &[("Accept", "application/json")],
        None,
    )
    .ok_or(SocialError::Network)?;
    classify_social_http_response(status, &body, retry_after, parse_youtube_channels_response)
}

/// Synchronous Meta Graph API v21.0 fetch. Passes the token strictly via `Authorization: Bearer`.
pub fn fetch_instagram_stats(
    account_id: &str,
    access_token: &str,
) -> Result<InstagramStats, SocialError> {
    let token = access_token.trim();
    if token.is_empty() {
        return Err(SocialError::NotConfigured);
    }
    let path = build_instagram_account_path(account_id).ok_or(SocialError::NotConfigured)?;
    let auth = format!("Bearer {token}");
    let (status, body, retry_after) = winhttp_json(
        "GET",
        INSTAGRAM_API_HOST,
        &path,
        &[("Accept", "application/json"), ("Authorization", &auth)],
        None,
    )
    .ok_or(SocialError::Network)?;
    classify_social_http_response(status, &body, retry_after, parse_instagram_account_response)
}

/// Executes the two-step public Instagram lookup using caller-supplied HTTP fetchers
/// (primary `web_profile_info` JSON endpoint + single HTML `og:description` fallback).
fn fetch_instagram_public_stats_with<FPrimary, FFallback>(
    username: &str,
    fetch_primary: FPrimary,
    fetch_fallback: FFallback,
) -> Result<InstagramStats, SocialError>
where
    FPrimary: FnOnce(&str) -> Option<(u32, String, Option<u32>)>,
    FFallback: FnOnce(&str) -> Option<(u32, String, Option<u32>)>,
{
    let handle = normalize_instagram_handle(username).ok_or(SocialError::NotConfigured)?;
    let api_path = build_instagram_web_profile_path(&handle).ok_or(SocialError::NotConfigured)?;
    let page_path = build_instagram_public_page_path(&handle).ok_or(SocialError::NotConfigured)?;

    let (primary_status, primary_body, primary_retry) =
        fetch_primary(&api_path).ok_or(SocialError::Network)?;

    let mut rate_limit_seen = false;
    let mut best_retry_after: Option<u32> = None;

    match primary_status {
        200..=299 => match parse_instagram_web_profile_response(&primary_body) {
            Ok(stats) => return Ok(stats),
            Err(SocialError::NotFound) => return Err(SocialError::NotFound),
            Err(SocialError::RateLimited { retry_after_secs }) => {
                rate_limit_seen = true;
                best_retry_after = retry_after_secs.or(primary_retry);
            }
            Err(_) => {
                // Unexpected HTML or non-standard JSON -> attempt single HTML fallback.
            }
        },
        404 => return Err(SocialError::NotFound),
        429 => {
            rate_limit_seen = true;
            best_retry_after = primary_retry;
        }
        401 | 403 => {
            // Public web endpoint frequently returns 401/403 when anonymous calls are throttled;
            // attempt a single HTML og:description fallback before backing off.
            rate_limit_seen = true;
            best_retry_after = primary_retry;
        }
        _ => return Err(SocialError::Network),
    }

    let Some((fallback_status, fallback_body, fallback_retry)) = fetch_fallback(&page_path) else {
        return Err(if rate_limit_seen {
            SocialError::RateLimited {
                retry_after_secs: best_retry_after,
            }
        } else {
            SocialError::Network
        });
    };

    match fallback_status {
        200..=299 => parse_instagram_html_og_description(&fallback_body, &handle).map_err(|err| {
            if rate_limit_seen {
                SocialError::RateLimited {
                    retry_after_secs: fallback_retry.or(best_retry_after),
                }
            } else {
                err
            }
        }),
        404 => Err(SocialError::NotFound),
        401 | 403 | 429 => Err(SocialError::RateLimited {
            retry_after_secs: fallback_retry.or(best_retry_after),
        }),
        _ => Err(if rate_limit_seen {
            SocialError::RateLimited {
                retry_after_secs: best_retry_after,
            }
        } else {
            SocialError::Network
        }),
    }
}

/// Synchronous public Instagram username lookup (no Meta Graph API token required).
///
/// Queries `https://www.instagram.com/api/v1/users/web_profile_info/?username=<handle>`
/// first and falls back once to parsing `og:description` from
/// `https://www.instagram.com/<handle>/` on 401/403/429 or unexpected HTML.
pub fn fetch_instagram_public_stats(username: &str) -> Result<InstagramStats, SocialError> {
    let api_headers = [
        ("x-ig-app-id", INSTAGRAM_WEB_APP_ID),
        ("Accept", "application/json"),
        ("Accept-Language", "en-US,en;q=0.9"),
        ("User-Agent", INSTAGRAM_PUBLIC_USER_AGENT),
    ];
    let page_headers = [
        ("Accept", "text/html,application/xhtml+xml"),
        ("Accept-Language", "en-US,en;q=0.9"),
        ("User-Agent", INSTAGRAM_PUBLIC_USER_AGENT),
    ];
    fetch_instagram_public_stats_with(
        username,
        |api_path| winhttp_json("GET", INSTAGRAM_PUBLIC_HOST, api_path, &api_headers, None),
        |page_path| winhttp_json("GET", INSTAGRAM_PUBLIC_HOST, page_path, &page_headers, None),
    )
}

/// Dual-mode Instagram fetch selecting Meta Graph API (numeric Account ID + token) or
/// public web profile lookup (username/handle, no token required).
pub fn fetch_instagram_stats_auto(
    target: &str,
    access_token: Option<&str>,
) -> Result<InstagramStats, SocialError> {
    let token = access_token.map(str::trim).filter(|t| !t.is_empty());
    match resolve_instagram_fetch_mode(target, token.is_some()) {
        Some(InstagramFetchMode::GraphApi { account_id }) => {
            let token = token.ok_or(SocialError::NotConfigured)?;
            fetch_instagram_stats(&account_id, token)
        }
        Some(InstagramFetchMode::PublicProfile { username }) => {
            fetch_instagram_public_stats(&username)
        }
        None => Err(SocialError::NotConfigured),
    }
}

fn prepare_refresh<T>(
    slot: &mut SocialWidgetSnapshot<T>,
    target_id: &str,
    configured: bool,
    force: bool,
    now: Instant,
) -> Option<u64> {
    let trimmed = target_id.trim();
    if trimmed.is_empty() || !configured {
        if slot.target_id != trimmed
            || slot.data.is_some()
            || slot.error != Some(SocialError::NotConfigured)
        {
            slot.generation = slot.generation.wrapping_add(1);
            trimmed.clone_into(&mut slot.target_id);
            slot.data = None;
            slot.error = Some(SocialError::NotConfigured);
            slot.loading = false;
            slot.retry_at = None;
        }
        return None;
    }
    if slot.target_id != trimmed {
        slot.generation = slot.generation.wrapping_add(1);
        trimmed.clone_into(&mut slot.target_id);
        slot.data = None;
        slot.error = None;
        slot.last_fetch = None;
        slot.retry_at = None;
        slot.loading = false;
    }
    if slot.loading {
        return None;
    }
    // Strictly respect active 429 rate-limit backoff even on forced Refresh clicks.
    if matches!(slot.error, Some(SocialError::RateLimited { .. }))
        && slot.retry_at.is_some_and(|at| now < at)
    {
        return None;
    }
    if !force {
        if slot.retry_at.is_some_and(|at| now < at) {
            return None;
        }
        if slot
            .last_fetch
            .is_some_and(|at| now.saturating_duration_since(at) < SOCIAL_POLL_INTERVAL)
        {
            return None;
        }
    }
    slot.loading = true;
    Some(slot.generation)
}

fn apply_refresh_result<T>(
    slot: &mut SocialWidgetSnapshot<T>,
    generation: u64,
    result: Result<T, SocialError>,
    now: Instant,
) {
    if slot.generation != generation {
        return;
    }
    slot.loading = false;
    slot.last_fetch = Some(now);
    match result {
        Ok(stats) => {
            slot.data = Some(stats);
            slot.error = None;
            slot.retry_at = None;
        }
        Err(err) => {
            if matches!(
                err,
                SocialError::NotConfigured | SocialError::Unauthorized | SocialError::NotFound
            ) {
                slot.data = None;
            }
            slot.error = Some(err);
            slot.retry_at = Some(now + social_retry_delay(err));
        }
    }
}

/// Refreshes the cached YouTube channel metrics off the UI thread (10-minute cadence).
pub fn refresh_youtube(cache: &Arc<Mutex<SocialCache>>, channel_id: &str, force: bool) {
    refresh_youtube_with_notify(cache, channel_id, force, None);
}

/// Refreshes cached YouTube metrics off the UI thread and invokes `on_complete` when done.
pub fn refresh_youtube_with_notify(
    cache: &Arc<Mutex<SocialCache>>,
    channel_id: &str,
    force: bool,
    on_complete: Option<Box<dyn FnOnce() + Send>>,
) {
    let has_secret = has_dpapi_secret(SOCIAL_YOUTUBE_SECRET_KEY);
    let now = Instant::now();
    let generation = {
        let Ok(mut guard) = cache.lock() else {
            return;
        };
        prepare_refresh(&mut guard.youtube, channel_id, has_secret, force, now)
    };
    let Some(generation) = generation else {
        return;
    };
    let target = channel_id.trim().to_owned();
    let cache_ref = Arc::clone(cache);
    let mut on_complete = on_complete;
    let notify_cb = on_complete.take();
    let spawned = std::thread::Builder::new()
        .name("otb-social-youtube".to_owned())
        .spawn(move || {
            let result = match read_dpapi_secret(SOCIAL_YOUTUBE_SECRET_KEY) {
                Some(key) => fetch_youtube_stats(&target, &key),
                None => Err(SocialError::NotConfigured),
            };
            if let Ok(mut guard) = cache_ref.lock() {
                apply_refresh_result(&mut guard.youtube, generation, result, Instant::now());
            }
            if let Some(cb) = notify_cb {
                cb();
            }
        })
        .is_ok();
    if !spawned && let Ok(mut guard) = cache.lock() {
        apply_refresh_result(
            &mut guard.youtube,
            generation,
            Err(SocialError::Network),
            Instant::now(),
        );
    }
}

/// Refreshes cached Instagram metrics off the UI thread (10-minute cadence).
///
/// Works in either public username mode (no token required) or Meta Graph API mode
/// (numeric Business/Creator Account ID + DPAPI token).
pub fn refresh_instagram(cache: &Arc<Mutex<SocialCache>>, account_id: &str, force: bool) {
    refresh_instagram_with_notify(cache, account_id, force, None);
}

/// Refreshes cached Instagram metrics off the UI thread and invokes `on_complete` when done.
pub fn refresh_instagram_with_notify(
    cache: &Arc<Mutex<SocialCache>>,
    account_id: &str,
    force: bool,
    on_complete: Option<Box<dyn FnOnce() + Send>>,
) {
    let configured = is_instagram_configured(account_id);
    let now = Instant::now();
    let generation = {
        let Ok(mut guard) = cache.lock() else {
            return;
        };
        prepare_refresh(&mut guard.instagram, account_id, configured, force, now)
    };
    let Some(generation) = generation else {
        return;
    };
    let target = account_id.trim().to_owned();
    let cache_ref = Arc::clone(cache);
    let mut on_complete = on_complete;
    let notify_cb = on_complete.take();
    let spawned = std::thread::Builder::new()
        .name("otb-social-instagram".to_owned())
        .spawn(move || {
            let token = read_dpapi_secret(SOCIAL_INSTAGRAM_SECRET_KEY);
            let result = fetch_instagram_stats_auto(&target, token.as_deref());
            if let Ok(mut guard) = cache_ref.lock() {
                apply_refresh_result(&mut guard.instagram, generation, result, Instant::now());
            }
            if let Some(cb) = notify_cb {
                cb();
            }
        })
        .is_ok();
    if !spawned && let Ok(mut guard) = cache.lock() {
        apply_refresh_result(
            &mut guard.instagram,
            generation,
            Err(SocialError::Network),
            Instant::now(),
        );
    }
}

/// Runs a live connection check from the Settings drawer (using DPAPI secrets when needed).
pub fn test_social_connection(widget_id: &str, target_id: &str) -> (bool, String) {
    match widget_id {
        SOCIAL_YOUTUBE_ID => {
            let Some(key) = read_dpapi_secret(SOCIAL_YOUTUBE_SECRET_KEY) else {
                return (false, loc::t("SocialStatusConfigure"));
            };
            match fetch_youtube_stats(target_id, &key) {
                Ok(stats) => (
                    true,
                    format!(
                        "{} · {}",
                        stats.title,
                        format_compact_count(stats.subscriber_count)
                    ),
                ),
                Err(err) => (false, loc::t(err.status_key())),
            }
        }
        SOCIAL_INSTAGRAM_ID => {
            let token = read_dpapi_secret(SOCIAL_INSTAGRAM_SECRET_KEY);
            match fetch_instagram_stats_auto(target_id, token.as_deref()) {
                Ok(stats) => (
                    true,
                    format!(
                        "@{} · {}",
                        stats.username,
                        format_compact_count(stats.followers_count)
                    ),
                ),
                Err(err) => (false, loc::t(err.status_key())),
            }
        }
        _ => (false, loc::t("SocialStatusUnavailable")),
    }
}

#[cfg(test)]
#[path = "../../tests/unit/social_tests.rs"]
mod tests;
