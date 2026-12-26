//! Twitch HLS resolver.
//!
//! Resolves a channel's playback token through the public GraphQL endpoint and
//! reads the usher master playlist so the player can choose a quality. libVLC
//! then handles the live media playlist, demuxing, decoding, and audio.

use crate::twitch::TWITCH_PUBLIC_CLIENT_ID;
use reqwest::blocking::Client;
use reqwest::Url;
use serde::Deserialize;
use std::collections::HashMap;
use std::time::Duration;

const GQL_URL: &str = "https://gql.twitch.tv/gql";

#[derive(Debug, Clone)]
pub struct Variant {
    /// Human label from the master playlist, e.g. `720p60`.
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub frame_rate: f32,
    pub bandwidth: u64,
    pub url: String,
    pub is_source: bool,
}

impl Variant {
    pub fn label(&self) -> String {
        if self.height == 0 {
            "audio only".to_string()
        } else if self.is_source && !self.name.to_ascii_lowercase().contains("source") {
            format!("{} (source)", self.name)
        } else {
            self.name.clone()
        }
    }

    pub fn key(&self) -> String {
        self.label().to_ascii_lowercase()
    }

    /// Pixel area used to pick the same quality on a backup player type.
    pub fn pixel_area(&self) -> u64 {
        self.width as u64 * self.height as u64
    }
}

#[derive(Debug, Clone)]
pub struct StreamSource {
    pub variants: Vec<Variant>,
    /// Twitch server clock sampled from the master playlist's `SERVER-TIME`.
    pub server_time: Option<f64>,
    /// Signed usher URL for the resolved token (used to refresh server time).
    pub master_url: String,
}

pub struct HlsClient {
    http: Client,
    channel: String,
}

impl HlsClient {
    pub fn new(http: Client, channel: &str) -> Self {
        Self {
            http,
            channel: channel.to_ascii_lowercase(),
        }
    }

    /// Fetches the playback token and master playlist for the channel using the
    /// default `site` player type.
    pub fn resolve(&self) -> Result<StreamSource, String> {
        self.resolve_with_player("site")
    }

    /// Like [`resolve`], but retries transient startup failures (GraphQL token
    /// hiccups, cold TLS/DNS stalls, temporary usher 5xx/404) up to 2 extra
    /// times with short backoff. Stops early when `stop` is set or when the
    /// channel appears genuinely offline / unavailable.
    pub fn resolve_with_retry(
        &self,
        stop: &std::sync::atomic::AtomicBool,
    ) -> Result<StreamSource, String> {
        let mut last_err = String::new();
        for attempt in 0..3u32 {
            if stop.load(std::sync::atomic::Ordering::SeqCst) {
                return Err("Cancelled.".to_string());
            }
            match self.resolve() {
                Ok(source) => return Ok(source),
                Err(err) => {
                    let lower = err.to_lowercase();
                    let permanent = lower.contains("offline")
                        || lower.contains("not found")
                        || lower.contains("suspended")
                        || lower.contains("no such channel");
                    last_err = err;
                    if permanent || attempt == 2 {
                        break;
                    }
                    let wait_ms = if attempt == 0 { 350 } else { 700 };
                    let mut waited = 0u64;
                    while waited < wait_ms {
                        if stop.load(std::sync::atomic::Ordering::SeqCst) {
                            return Err("Cancelled.".to_string());
                        }
                        std::thread::sleep(std::time::Duration::from_millis(50));
                        waited += 50;
                    }
                }
            }
        }
        Err(last_err)
    }

    /// Resolves the channel as a specific Twitch player type (`site`, `embed`,
    /// `popout`, `autoplay`). Alternate player types are how native ad-blocking
    /// sidesteps stitched ads, mirroring `pixeltris/TwitchAdSolutions`.
    pub fn resolve_with_player(&self, player_type: &str) -> Result<StreamSource, String> {
        let token = self.playback_token(player_type)?;
        let master_url = build_usher_url(&self.channel, &token.value, &token.signature);
        let body = self.get_text(&master_url)?;
        let variants = parse_master(&body, &master_url)?;
        if variants.is_empty() {
            return Err("Twitch did not return any playable qualities.".to_string());
        }
        Ok(StreamSource {
            variants,
            server_time: parse_server_time(&body),
            master_url,
        })
    }

    fn playback_token(&self, player_type: &str) -> Result<PlaybackToken, String> {
        // `autoplay` is the embedded autoplay player and uses the Android client.
        let platform = if player_type == "autoplay" {
            "android"
        } else {
            "web"
        };
        let query = "query PlaybackAccessToken($login: String!, $playerType: String!, $platform: String!) { \
            streamPlaybackAccessToken(channelName: $login, \
            params: {platform: $platform, playerBackend: \"mediaplayer\", playerType: $playerType}) \
            { value signature } }";

        let response = self
            .http
            .post(GQL_URL)
            .timeout(Duration::from_secs(10))
            .header("Client-ID", TWITCH_PUBLIC_CLIENT_ID)
            .json(&serde_json::json!({
                "operationName": "PlaybackAccessToken",
                "variables": {
                    "login": self.channel,
                    "playerType": player_type,
                    "platform": platform,
                },
                "query": query,
            }))
            .send()
            .map_err(|e| format!("Could not reach Twitch playback: {e}"))?;

        if !response.status().is_success() {
            return Err(format!(
                "Twitch playback lookup returned HTTP {}",
                response.status()
            ));
        }

        let body = response
            .text()
            .map_err(|e| format!("Failed reading playback response: {e}"))?;
        parse_playback_token(&body)
    }

    fn get_text(&self, url: &str) -> Result<String, String> {
        let response = self
            .http
            .get(url)
            .timeout(Duration::from_secs(10))
            .header("Accept", "*/*")
            .send()
            .map_err(|e| format!("Playlist request failed: {e}"))?;
        if !response.status().is_success() {
            return Err(format!(
                "Playlist request returned HTTP {}",
                response.status()
            ));
        }
        response
            .text()
            .map_err(|e| format!("Playlist body failed: {e}"))
    }
}

struct PlaybackToken {
    value: String,
    signature: String,
}

#[derive(Deserialize)]
struct GqlEnvelope {
    data: Option<GqlData>,
    errors: Option<Vec<GqlError>>,
}

#[derive(Deserialize)]
struct GqlError {
    message: String,
}

#[derive(Deserialize)]
struct GqlData {
    #[serde(rename = "streamPlaybackAccessToken")]
    token: Option<GqlToken>,
}

#[derive(Deserialize)]
struct GqlToken {
    value: String,
    signature: String,
}

fn parse_playback_token(body: &str) -> Result<PlaybackToken, String> {
    let parsed: GqlEnvelope =
        serde_json::from_str(body).map_err(|e| format!("Failed parsing playback JSON: {e}"))?;
    if let Some(errors) = parsed.errors
        && let Some(first) = errors.first()
    {
        return Err(format!("Twitch GraphQL error: {}", first.message));
    }
    parsed
        .data
        .and_then(|data| data.token)
        .map(|token| PlaybackToken {
            value: token.value,
            signature: token.signature,
        })
        .ok_or_else(|| "The channel appears to be offline.".to_string())
}

pub fn build_usher_url(channel: &str, token: &str, signature: &str) -> String {
    format!(
        "https://usher.ttvnw.net/api/channel/hls/{channel}.m3u8?allow_source=true&allow_audio_only=true&p=1234567&player=twitchweb&sig={signature}&token={token}&type=any",
        token = urlencoding::encode(token),
    )
}

/// Splits an `#EXT-X-...` attribute list on commas that are not inside quotes.
fn parse_attributes(input: &str) -> HashMap<String, String> {
    let mut attrs = HashMap::new();
    let mut current = String::new();
    let mut quoted = false;
    let mut parts = Vec::new();
    for ch in input.chars() {
        match ch {
            '"' => {
                quoted = !quoted;
                current.push(ch);
            }
            ',' if !quoted => {
                parts.push(std::mem::take(&mut current));
            }
            _ => current.push(ch),
        }
    }
    if !current.is_empty() {
        parts.push(current);
    }
    for part in parts {
        let Some((key, value)) = part.split_once('=') else {
            continue;
        };
        let value = value.trim().trim_matches('"').to_string();
        attrs.insert(key.trim().to_ascii_uppercase(), value);
    }
    attrs
}

fn resolve_url(base: &str, relative: &str) -> String {
    let relative = relative.trim();
    if relative.starts_with("http://") || relative.starts_with("https://") {
        return relative.to_string();
    }
    Url::parse(base)
        .and_then(|base| base.join(relative))
        .map(|url| url.to_string())
        .unwrap_or_else(|_| relative.to_string())
}

fn attribute_number(line: &str, key: &str) -> Option<f64> {
    let marker = format!("{key}=\"");
    let start = line.find(&marker)? + marker.len();
    let value: String = line[start..]
        .chars()
        .take_while(|ch| ch.is_ascii_digit() || *ch == '.')
        .collect();
    value.parse::<f64>().ok()
}

/// Extracts Twitch's server wall clock (unix seconds) from a master or media
/// playlist (`SERVER-TIME="..."` or `X-SERVER-TIME="..."`).
///
/// Media playlists carry several `X-SERVER-TIME` attributes: Twitch's
/// `playlist-creation` timestamp range is the current server clock, while
/// `stitched-ad` / ad-pod ranges keep the (older) time at which the ad pod was
/// prepared. Those ad ranges can be listed first and even remain in the
/// playlist right after an ad break, so the timestamp range must win over a
/// plain first-match search.
pub fn parse_server_time(body: &str) -> Option<f64> {
    for raw in body.lines() {
        let line = raw.trim();
        if line.starts_with("#EXT-X-DATERANGE")
            && (line.contains("CLASS=\"timestamp\"")
                || line.contains("ID=\"playlist-creation-"))
            && let Some(value) = attribute_number(line, "X-SERVER-TIME")
        {
            return Some(value);
        }
    }
    if let Some(start) = body.find("X-SERVER-TIME=\"") {
        let rest = &body[start + "X-SERVER-TIME=\"".len()..];
        let value: String = rest
            .chars()
            .take_while(|ch| ch.is_ascii_digit() || *ch == '.')
            .collect();
        if let Ok(parsed) = value.parse::<f64>() {
            return Some(parsed);
        }
    }
    for raw in body.lines() {
        let line = raw.trim();
        if let Some(value) = attribute_number(line, "SERVER-TIME") {
            return Some(value);
        }
    }
    None
}

pub fn parse_master(body: &str, master_url: &str) -> Result<Vec<Variant>, String> {
    #[derive(Clone, Default)]
    struct MediaInfo {
        name: String,
    }

    let mut media: HashMap<String, MediaInfo> = HashMap::new();
    let mut pending_stream: Option<HashMap<String, String>> = None;
    let mut variants: Vec<Variant> = Vec::new();

    for raw in body.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(rest) = line.strip_prefix("#EXT-X-MEDIA:") {
            let attrs = parse_attributes(rest);
            if attrs.get("TYPE").map(String::as_str) != Some("VIDEO") {
                continue;
            }
            let Some(group) = attrs.get("GROUP-ID").cloned() else {
                continue;
            };
            let name = attrs
                .get("NAME")
                .cloned()
                .filter(|name| !name.trim().is_empty())
                .unwrap_or_else(|| group.clone());
            media.insert(group.clone(), MediaInfo { name });
        } else if let Some(rest) = line.strip_prefix("#EXT-X-STREAM-INF:") {
            pending_stream = Some(parse_attributes(rest));
        } else if !line.starts_with('#') {
            let Some(attrs) = pending_stream.take() else {
                continue;
            };
            let group = attrs
                .get("VIDEO")
                .cloned()
                .unwrap_or_else(|| "chunked".to_string());
            let info = media
                .get(&group)
                .cloned()
                .unwrap_or(MediaInfo { name: group.clone() });
            let (width, height) = attrs
                .get("RESOLUTION")
                .and_then(|value| {
                    let (w, h) = value.split_once('x')?;
                    Some((w.trim().parse().ok()?, h.trim().parse().ok()?))
                })
                .unwrap_or((0, 0));
            let frame_rate = attrs
                .get("FRAME-RATE")
                .and_then(|value| value.parse().ok())
                .unwrap_or(30.0);
            let bandwidth = attrs
                .get("BANDWIDTH")
                .and_then(|value| value.parse().ok())
                .unwrap_or(0);
            let is_source = group.eq_ignore_ascii_case("chunked")
                || info.name.to_ascii_lowercase().contains("source");
            variants.push(Variant {
                name: info.name,
                width,
                height,
                frame_rate,
                bandwidth,
                url: resolve_url(master_url, line),
                is_source,
            });
        }
    }

    // The master playlist sometimes repeats the same media group; keep the
    // highest-bandwidth copy of each label.
    variants.sort_by(|a, b| {
        b.height
            .cmp(&a.height)
            .then_with(|| b.bandwidth.cmp(&a.bandwidth))
    });
    let mut seen: Vec<(String, u32)> = Vec::new();
    variants.retain(|variant| {
        let key = (variant.name.to_ascii_lowercase(), variant.height);
        if seen.contains(&key) {
            false
        } else {
            seen.push(key);
            true
        }
    });

    Ok(variants)
}

/// Chooses a variant for a requested quality key/label/height.
///
/// `best`/`auto` pick 720p60: it is the 60 fps variant that most connections
/// can sustain. Ask for `source` or a height to force something else.
pub fn pick_variant<'a>(variants: &'a [Variant], wanted: &str) -> Option<&'a Variant> {
    let wanted = wanted.trim().to_ascii_lowercase();
    if !wanted.is_empty() && wanted != "auto" && wanted != "best" {
        if let Some(found) = variants
            .iter()
            .find(|variant| variant.key() == wanted || variant.name.eq_ignore_ascii_case(&wanted))
        {
            return Some(found);
        }
        if wanted.contains("source")
            && let Some(found) = variants.iter().find(|variant| variant.is_source)
        {
            return Some(found);
        }
        let height: Option<u32> = wanted
            .chars()
            .take_while(|c| c.is_ascii_digit())
            .collect::<String>()
            .parse()
            .ok();
        if let Some(height) = height
            && let Some(found) = variants
                .iter()
                .filter(|variant| variant.height > 0)
                .min_by_key(|variant| variant.height.abs_diff(height))
        {
            return Some(found);
        }
    }

    variants
        .iter()
        .find(|variant| variant.height == 720)
        .or_else(|| variants.iter().find(|variant| variant.height == 1080))
        .or_else(|| variants.iter().find(|variant| variant.height == 480))
        .or_else(|| {
            variants
                .iter()
                .filter(|variant| variant.height > 0 && variant.height <= 1080)
                .max_by_key(|variant| variant.height)
        })
        .or_else(|| variants.first())
}

#[cfg(test)]
mod tests {
    use super::*;

    const MASTER: &str = r#"#EXTM3U
#EXT-X-TWITCH-INFO:NODE="abc.cloudfront.hls.ttvnw.net",SUPPRESS="true",SERVER-TIME="1798152374.21",CLUSTER="cloudfront_prod"
#EXT-X-TWITCH-ELAPSED-SECS:12.345
#EXT-X-MEDIA:TYPE=VIDEO,GROUP-ID="chunked",NAME="1080p60 (source)",AUTOSELECT=YES,DEFAULT=YES
#EXT-X-STREAM-INF:BANDWIDTH=8500000,RESOLUTION=1920x1080,CODECS="avc1.64002a,mp4a.40.2",VIDEO="chunked",FRAME-RATE=60.000
https://video.example/master/source.m3u8?token=a
#EXT-X-MEDIA:TYPE=VIDEO,GROUP-ID="720p60",NAME="720p60",AUTOSELECT=YES
#EXT-X-STREAM-INF:BANDWIDTH=3400000,RESOLUTION=1280x720,CODECS="avc1.4d001f,mp4a.40.2",VIDEO="720p60",FRAME-RATE=59.940
https://video.example/master/720.m3u8?token=a,b
#EXT-X-MEDIA:TYPE=VIDEO,GROUP-ID="audio_only",NAME="audio only",AUTOSELECT=NO
#EXT-X-STREAM-INF:BANDWIDTH=160000,CODECS="mp4a.40.2",VIDEO="audio_only"
https://video.example/master/audio.m3u8
"#;

    #[test]
    fn parses_master_variants() {
        let variants = parse_master(MASTER, "https://usher.example/x.m3u8").unwrap();
        assert_eq!(variants.len(), 3);
        assert_eq!(variants[0].height, 1080);
        assert_eq!(variants[0].width, 1920);
        assert_eq!(variants[0].frame_rate, 60.0);
        assert!(variants[0].is_source);
        assert_eq!(variants[0].label(), "1080p60 (source)");
        assert_eq!(variants[1].name, "720p60");
        assert_eq!(variants[1].width, 1280);
        assert_eq!(variants[1].pixel_area(), 1280 * 720);
        assert_eq!(variants[1].url, "https://video.example/master/720.m3u8?token=a,b");
        assert_eq!(variants[2].label(), "audio only");
        assert_eq!(variants[2].width, 0);
        assert_eq!(variants[2].height, 0);
    }

    #[test]
    fn parses_twitch_server_time() {
        // `SERVER-TIME=` must not be confused with the `X-SERVER-TIME=` prefix.
        assert_eq!(parse_server_time(MASTER), Some(1798152374.21));
        assert_eq!(
            parse_server_time(r#"#EXT-X-DATERANGE:CLASS="timestamp",X-SERVER-TIME="1798152609.75""#),
            Some(1798152609.75)
        );
        assert_eq!(parse_server_time("#EXTM3U"), None);

        // Stitched-ad DATERANGEs can come first / linger after an ad break and
        // must not shadow the playlist-creation clock.
        let media = "#EXTM3U\n\
            #EXT-X-DATERANGE:ID=\"stitched-ad-1\",CLASS=\"twitch-stitched-ad\",X-SERVER-TIME=\"100.00\"\n\
            #EXT-X-DATERANGE:ID=\"playlist-creation-200\",CLASS=\"timestamp\",START-DATE=\"2026-12-25T02:42:36.548Z\",X-SERVER-TIME=\"200.55\"\n";
        assert_eq!(parse_server_time(media), Some(200.55));
    }

    #[test]
    fn builds_usher_url_with_encoded_token() {
        let url = build_usher_url("xqc", "a b+c", "sig==");
        assert!(url.contains("sig=sig=="));
        assert!(url.contains("token=a%20b%2Bc"));
    }
}
