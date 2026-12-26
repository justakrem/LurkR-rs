//! Native Twitch ad-blocking modelled on `pixeltris/TwitchAdSolutions` (vaft).
//!
//! Twitch's main (`site`) player stream can switch to stitched ad segments.
//! vaft's core trick is to request the channel through alternate player types
//! (`embed`, `popout`, `autoplay`), whose streams are usually ad-free, and to
//! keep the players on the clean alternate stream while the main stream is
//! stitched. TWITCHY does this natively without browser hooks:
//!
//! * the playback worker polls the active media playlist roughly once a second
//!   and looks for Twitch's `stitched` ad signifier;
//! * when the main stream is stitched, alternate player types are resolved and
//!   the same-resolution variant is checked for a clean playlist; a clean one
//!   is loaded at the live edge (`AdUpdate::Reload`);
//! * when every stream is stitched (e.g. a midroll), playback stays on the
//!   ad-marked stream but the player is muted and hidden behind the egui
//!   "blocking ads" overlay (`AdUpdate::Fallback`) until the main playlist is
//!   clean again, then it reloads at the live edge.
//!
//! The same playlist poll also feeds the "behind live" clock: Twitch's
//! `X-SERVER-TIME` plus the first `#EXT-X-PROGRAM-DATE-TIME` of the playlist
//! opened at load time, compared against the player's `time-pos`.

use crate::hls::{self, HlsClient, StreamSource, Variant};
use chrono::DateTime;
use reqwest::blocking::Client;
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// vaft's `AdSignifier`: Twitch adds this to playlists with stitched ads.
const AD_SIGNIFIER: &str = "stitched";
/// vaft's `BackupPlayerTypes` order.
const BACKUP_ORDER: [PlayerKind; 3] = [
    PlayerKind::Embed,
    PlayerKind::Popout,
    PlayerKind::Autoplay,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PlayerKind {
    Site,
    Embed,
    Popout,
    Autoplay,
}

impl PlayerKind {
    pub fn as_str(self) -> &'static str {
        match self {
            PlayerKind::Site => "site",
            PlayerKind::Embed => "embed",
            PlayerKind::Popout => "popout",
            PlayerKind::Autoplay => "autoplay",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            PlayerKind::Site => "MAIN",
            PlayerKind::Embed => "EMBED",
            PlayerKind::Popout => "POPOUT",
            PlayerKind::Autoplay => "AUTOPLAY",
        }
    }
}

/// Whether native ad-blocking is enabled (`TWITCHY_ADBLOCK`, on by default).
pub fn enabled_from_env() -> bool {
    std::env::var("TWITCHY_ADBLOCK")
        .map(|value| {
            !matches!(
                value.trim().to_ascii_lowercase().as_str(),
                "0" | "off" | "false" | "no" | "disabled"
            )
        })
        .unwrap_or(true)
}

/// Ad-block status shown in the player UI.
#[derive(Debug, Clone)]
pub struct AdState {
    pub enabled: bool,
    /// An ad was detected and is being blocked or hidden.
    pub blocking: bool,
    pub midroll: bool,
    /// Alternate player type currently serving the clean stream.
    pub backup: Option<PlayerKind>,
    /// No clean stream was available: the player is muted and the video
    /// surface is hidden behind the egui overlay.
    pub fallback: bool,
    pub label: String,
}

impl Default for AdState {
    fn default() -> Self {
        let enabled = enabled_from_env();
        clean_state(enabled)
    }
}

fn clean_state(enabled: bool) -> AdState {
    AdState {
        enabled,
        blocking: false,
        midroll: false,
        backup: None,
        fallback: false,
        label: if enabled {
            "AD-FREE".to_string()
        } else {
            "ADBLOCK OFF".to_string()
        },
    }
}

fn blocking_label(midroll: bool, backup: Option<PlayerKind>) -> String {
    let mut label = String::from("BLOCKING ");
    if midroll {
        label.push_str("MIDROLL ");
    }
    label.push_str("ADS");
    if let Some(kind) = backup {
        label.push_str(" (");
        label.push_str(kind.label());
        label.push(')');
    }
    label
}

/// Twitch's stitched-ad signifier (vaft `haveAdTags`).
pub fn has_ad_signifier(playlist: &str) -> bool {
    playlist.contains(AD_SIGNIFIER)
}

/// vaft's midroll detection: `"MIDROLL"` / `"midroll"` in the playlist.
pub fn is_midroll(playlist: &str) -> bool {
    playlist.contains("\"MIDROLL\"") || playlist.contains("\"midroll\"")
}

/// Timing facts about one fetched media playlist, used for the live-delay
/// clock and as the baseline for the stream currently loaded in the player.
#[derive(Debug, Clone)]
pub struct MediaStats {
    /// Unix timestamp of the playlist's first `#EXT-X-PROGRAM-DATE-TIME`.
    pub first_pdt: Option<f64>,
    /// Twitch server clock from `X-SERVER-TIME` (unix seconds).
    pub server_time: Option<f64>,
    /// Sum of `#EXTINF` durations in the playlist window.
    pub window_secs: f64,
    /// Local instant at which this playlist was fetched.
    pub fetched_at: Instant,
}

impl MediaStats {
    /// Seconds behind Twitch's live edge for a player timeline whose origin is
    /// the playlist loaded at `fetched_at`.
    ///
    /// `time-pos` counts from the first segment of the playlist the demuxer
    /// opened. At fetch time the live edge sits one playlist window
    /// (`window_secs`, the sum of every `#EXTINF`) after that first segment;
    /// both `time-pos` and the wall clock advance at 1x while playing, so
    /// pausing or buffering makes the value grow and pausing after a reload
    /// keeps working.
    ///
    /// `X-SERVER-TIME` is deliberately not used here: on Twitch it comes from
    /// the `playlist-creation-*` / `playlist-session-*` DATERANGEs, which are
    /// minted once per playlist session and stay frozen while the media
    /// sequence rolls forward. After an ad break or a live-edge reload that
    /// stale clock made the difference negative and pinned the UI to 0 s.
    pub fn behind(&self, time_pos: f64) -> Option<f64> {
        self.first_pdt?;
        if self.window_secs <= 0.0 {
            return None;
        }
        let elapsed = self.fetched_at.elapsed().as_secs_f64();
        Some((self.window_secs + elapsed - time_pos).max(0.0))
    }
}

/// Parses `#EXT-X-PROGRAM-DATE-TIME`, `X-SERVER-TIME`/`SERVER-TIME` and the
/// window duration from a Twitch media playlist.
pub fn parse_media_stats(playlist: &str) -> MediaStats {
    let mut first_pdt = None;
    let mut window_secs = 0.0;
    for raw in playlist.lines() {
        let line = raw.trim();
        if first_pdt.is_none()
            && let Some(rest) = line.strip_prefix("#EXT-X-PROGRAM-DATE-TIME:")
        {
            let stamp = rest.split_whitespace().next().unwrap_or(rest);
            if let Ok(parsed) = DateTime::parse_from_rfc3339(stamp) {
                first_pdt = Some(parsed.timestamp() as f64 + parsed.timestamp_subsec_millis() as f64 / 1000.0);
            }
        } else if let Some(rest) = line.strip_prefix("#EXTINF:") {
            let value = rest.split(',').next().unwrap_or(rest);
            if let Ok(secs) = value.trim().parse::<f64>() {
                window_secs += secs;
            }
        }
    }
    MediaStats {
        first_pdt,
        server_time: hls::parse_server_time(playlist),
        window_secs,
        fetched_at: Instant::now(),
    }
}

const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36";

/// Fetches a media playlist (small text) with a short timeout.
pub fn fetch_playlist(http: &Client, url: &str) -> Result<String, String> {
    let response = http
        .get(url)
        .timeout(Duration::from_secs(5))
        .header("User-Agent", USER_AGENT)
        .header("Referer", "https://www.twitch.tv/")
        .header("Accept", "*/*")
        .send()
        .map_err(|e| e.to_string())?;
    if !response.status().is_success() {
        return Err(format!("HTTP {}", response.status()));
    }
    response.text().map_err(|e| e.to_string())
}

/// Stats for a playlist URL, or `None` when it cannot be fetched/parsed.
pub fn fetch_stats(http: &Client, url: &str) -> Option<MediaStats> {
    let body = fetch_playlist(http, url).ok()?;
    Some(parse_media_stats(&body))
}

/// Picks the variant in a backup player's master that matches `template`
/// (vaft's `getStreamUrlForResolution`): exact resolution, then same height
/// with the highest bandwidth, then closest pixel area.
pub fn pick_backup_variant<'a>(
    variants: &'a [Variant],
    template: &Variant,
) -> Option<&'a Variant> {
    if template.height == 0 {
        return variants
            .iter()
            .find(|variant| variant.height == 0)
            .or_else(|| hls::pick_variant(variants, "best"));
    }
    if let Some(exact) = variants
        .iter()
        .find(|variant| variant.width == template.width && variant.height == template.height)
    {
        return Some(exact);
    }
    if let Some(same_height) = variants
        .iter()
        .filter(|variant| variant.height == template.height)
        .max_by_key(|variant| variant.bandwidth)
    {
        return Some(same_height);
    }
    let target = template.pixel_area() as i64;
    variants
        .iter()
        .filter(|variant| variant.height > 0)
        .min_by_key(|variant| (variant.pixel_area() as i64 - target).abs())
        .or_else(|| variants.first())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdUpdate {
    /// Nothing changed.
    None,
    /// The active stream URL changed: reload the player on
    /// [`AdWatcher::active_variant`] and use [`AdWatcher::take_baseline`] for
    /// the live-delay clock.
    Reload,
    /// Same stream URL, but mute/hide state changed (see [`AdState::fallback`]).
    Fallback,
}

struct BackupStream {
    source: Option<StreamSource>,
}

/// Watches a channel's playlists and decides which stream the player should
/// be on. One watcher belongs to one playback worker.
pub struct AdWatcher {
    http: Client,
    channel: String,
    main: StreamSource,
    main_variant: Variant,
    backups: HashMap<PlayerKind, BackupStream>,
    active_kind: PlayerKind,
    active_variant: Variant,
    tried: Vec<PlayerKind>,
    state: AdState,
    baseline: Option<MediaStats>,
    /// Developer test hook (`TWITCHY_ADBLOCK_SIM=<secs>`): pretend the main
    /// playlist is stitched for the first N seconds.
    sim_until: Option<Instant>,
    /// With `TWITCHY_ADBLOCK_SIM_ALL=1` backup streams look stitched too.
    sim_all: bool,
    /// With `TWITCHY_ADBLOCK_SIM_MIDROLL=1` the simulated ad is a midroll.
    sim_midroll: bool,
}

impl AdWatcher {
    pub fn new(
        http: Client,
        channel: &str,
        main: StreamSource,
        main_variant: Variant,
    ) -> Self {
        let enabled = enabled_from_env();
        let sim_frame = std::env::var("TWITCHY_ADBLOCK_SIM")
            .ok()
            .and_then(|value| value.trim().parse::<f64>().ok())
            .filter(|secs| *secs > 0.0);
        let sim_until = sim_frame.map(|secs| Instant::now() + Duration::from_secs_f64(secs));
        let sim_all = std::env::var("TWITCHY_ADBLOCK_SIM_ALL")
            .map(|value| {
                !matches!(
                    value.trim().to_ascii_lowercase().as_str(),
                    "0" | "off" | "false" | "no"
                )
            })
            .unwrap_or(false);
        let sim_midroll = std::env::var("TWITCHY_ADBLOCK_SIM_MIDROLL")
            .map(|value| {
                !matches!(
                    value.trim().to_ascii_lowercase().as_str(),
                    "0" | "off" | "false" | "no"
                )
            })
            .unwrap_or(false);
        Self {
            http,
            channel: channel.to_ascii_lowercase(),
            main,
            baseline: None,
            active_kind: PlayerKind::Site,
            active_variant: main_variant.clone(),
            main_variant,
            backups: HashMap::new(),
            tried: Vec::new(),
            state: clean_state(enabled),
            sim_until,
            sim_all,
            sim_midroll,
        }
    }

    pub fn active_variant(&self) -> &Variant {
        &self.active_variant
    }

    pub fn active_kind(&self) -> PlayerKind {
        self.active_kind
    }

    pub fn state(&self) -> &AdState {
        &self.state
    }

    /// Playlist stats of the active stream captured during the poll that
    /// requested the reload; use it as the delay-clock baseline.
    pub fn take_baseline(&mut self) -> Option<MediaStats> {
        self.baseline.take()
    }

    fn sim_active(&self) -> bool {
        self.sim_until.is_some_and(|until| Instant::now() < until)
    }

    fn resolve_backup(&mut self, kind: PlayerKind) -> Option<StreamSource> {
        if let Some(entry) = self.backups.get(&kind) {
            return entry.source.clone();
        }
        let source = HlsClient::new(self.http.clone(), &self.channel)
            .resolve_with_player(kind.as_str())
            .ok();
        if std::env::var_os("TWITCHY_ADBLOCK_LOG").is_some() {
            eprintln!(
                "[adblock] resolve {} for /{}: {}",
                kind.as_str(),
                self.channel,
                if source.is_some() { "ok" } else { "failed" }
            );
        }
        self.backups.insert(kind, BackupStream { source: source.clone() });
        source
    }

    fn find_clean_backup(
        &mut self,
        midroll: bool,
        sim_all: bool,
    ) -> Option<(PlayerKind, Variant, MediaStats, bool)> {
        for kind in BACKUP_ORDER {
            if self.tried.contains(&kind) {
                continue;
            }
            self.tried.push(kind);
            let Some(source) = self.resolve_backup(kind) else {
                continue;
            };
            let Some(variant) = pick_backup_variant(&source.variants, &self.main_variant).cloned()
            else {
                continue;
            };
            let Ok(body) = fetch_playlist(&self.http, &variant.url) else {
                continue;
            };
            let sim_ad = sim_all && self.sim_active();
            if has_ad_signifier(&body) || sim_ad {
                if std::env::var_os("TWITCHY_ADBLOCK_LOG").is_some() {
                    eprintln!("[adblock] backup {} is stitched too", kind.as_str());
                }
                continue;
            }
            let mid = midroll || is_midroll(&body);
            let stats = parse_media_stats(&body);
            return Some((kind, variant, stats, mid));
        }
        None
    }

    /// Polls the playlists and advances the ad-block state machine.
    ///
    /// Call this roughly once a second while playing. While a session is on a
    /// backup stream the main playlist is still polled on every call, so the
    /// player returns to the main stream as soon as the ad has ended.
    pub fn poll(&mut self) -> AdUpdate {
        if !self.state.enabled {
            return AdUpdate::None;
        }
        let log = std::env::var_os("TWITCHY_ADBLOCK_LOG").is_some();
        let sim = self.sim_active();
        let main_body = match fetch_playlist(&self.http, &self.main_variant.url) {
            Ok(body) => body,
            Err(err) => {
                if log {
                    eprintln!("[adblock] main poll failed: {err}");
                }
                return AdUpdate::None;
            }
        };
        let main_midroll = is_midroll(&main_body) || (sim && self.sim_midroll);
        let main_has_ad = has_ad_signifier(&main_body) || sim;
        let main_stats = parse_media_stats(&main_body);
        if log && self.active_kind != PlayerKind::Site {
            eprintln!(
                "[adblock] main still stitched={main_has_ad} midroll={main_midroll} pdt={:?}",
                main_stats.first_pdt
            );
        }

        if self.active_kind == PlayerKind::Site {
            if !main_has_ad {
                let was_blocking = self.state.blocking || self.state.fallback;
                self.tried.clear();
                self.state = clean_state(true);
                self.baseline = Some(main_stats);
                return if was_blocking {
                    AdUpdate::Reload
                } else {
                    AdUpdate::None
                };
            }
            let midroll = main_midroll || is_midroll(&main_body);
            if let Some((kind, variant, stats, mid)) =
                self.find_clean_backup(midroll, self.sim_all)
            {
                self.active_kind = kind;
                self.active_variant = variant;
                self.baseline = Some(stats);
                self.state = AdState {
                    enabled: true,
                    blocking: true,
                    midroll: mid,
                    backup: Some(kind),
                    fallback: false,
                    label: blocking_label(mid, Some(kind)),
                };
                return AdUpdate::Reload;
            }
            // No clean alternate player type: hide + mute until the ad ends.
            let was_fallback = self.state.fallback;
            self.state = AdState {
                enabled: true,
                blocking: true,
                midroll,
                backup: None,
                fallback: true,
                label: blocking_label(midroll, None),
            };
            return if was_fallback {
                AdUpdate::None
            } else {
                AdUpdate::Fallback
            };
        }

        // Currently playing a clean backup stream.
        if !main_has_ad {
            // The main stream is clean again: go back to it at the live edge.
            self.active_kind = PlayerKind::Site;
            self.active_variant = self.main_variant.clone();
            self.tried.clear();
            self.baseline = Some(main_stats);
            self.state = clean_state(true);
            return AdUpdate::Reload;
        }

        // Main is still stitched. Check whether our backup got stitched too.
        let active_body = match fetch_playlist(&self.http, &self.active_variant.url) {
            Ok(body) => body,
            Err(_) => return AdUpdate::None,
        };
        let sim_ad = self.sim_all && sim;
        let active_has_ad = has_ad_signifier(&active_body) || sim_ad;
        let midroll = main_midroll || is_midroll(&active_body);
        if !active_has_ad {
            if self.state.fallback {
                // Recover from a fallback on this same stream.
                self.state.fallback = false;
                self.state.backup = Some(self.active_kind);
                self.state.midroll = midroll;
                self.state.label = blocking_label(midroll, Some(self.active_kind));
                return AdUpdate::Fallback;
            }
            return AdUpdate::None;
        }

        self.tried.push(self.active_kind);
        if let Some((kind, variant, stats, mid)) =
            self.find_clean_backup(midroll, self.sim_all)
        {
            self.active_kind = kind;
            self.active_variant = variant;
            self.baseline = Some(stats);
            self.state = AdState {
                enabled: true,
                blocking: true,
                midroll: mid,
                backup: Some(kind),
                fallback: false,
                label: blocking_label(mid, Some(kind)),
            };
            return AdUpdate::Reload;
        }

        let was_fallback = self.state.fallback;
        self.state = AdState {
            enabled: true,
            blocking: true,
            midroll,
            backup: Some(self.active_kind),
            fallback: true,
            label: blocking_label(midroll, Some(self.active_kind)),
        };
        if was_fallback {
            AdUpdate::None
        } else {
            AdUpdate::Fallback
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn variant(name: &str, width: u32, height: u32, bandwidth: u64) -> Variant {
        Variant {
            name: name.to_string(),
            width,
            height,
            frame_rate: 60.0,
            bandwidth,
            url: format!("https://video.example/{name}.m3u8"),
            is_source: name.contains("source"),
        }
    }

    const CLEAN_MEDIA: &str = r#"#EXTM3U
#EXT-X-TARGETDURATION:6
#EXT-X-MEDIA-SEQUENCE:4634
#EXT-X-DATERANGE:ID="playlist-creation-1798152381",CLASS="timestamp",START-DATE="2026-12-24T22:46:21.377Z",END-ON-NEXT=YES,X-SERVER-TIME="1798152381.38"
#EXT-X-PROGRAM-DATE-TIME:2026-12-24T22:45:51.141Z
#EXTINF:2.000,live
https://video.example/seg1.ts
#EXT-X-PROGRAM-DATE-TIME:2026-12-24T22:45:53.141Z
#EXTINF:2.000,live
https://video.example/seg2.ts
#EXTINF:1.500,live
https://video.example/seg3.ts
"#;

    #[test]
    fn classifies_ad_signifiers_like_vaft() {
        assert!(!has_ad_signifier(CLEAN_MEDIA));
        assert!(has_ad_signifier(
            "#EXT-X-DATERANGE:CLASS=\"twitch-stitched-ad\",X-TV-TWITCH-AD-URL=\"x\""
        ));
        // `stitched` alone is vaft's AdSignifier.
        assert!(has_ad_signifier("#EXT-X-MEDIA-SEQUENCE:0 stitched"));
        assert!(is_midroll("#EXT-X-DATERANGE:X-TV-TWITCH-AD-POD-LENGTH=\"1\",\"MIDROLL\""));
        assert!(is_midroll("...\"midroll\"..."));
        assert!(!is_midroll(CLEAN_MEDIA));
    }

    #[test]
    fn parses_media_playlist_clock_and_window() {
        let stats = parse_media_stats(CLEAN_MEDIA);
        let first = stats.first_pdt.expect("first program date time");
        // 2026-12-24T22:45:51.141Z
        assert!((first - 1798152351.141).abs() < 0.01, "first_pdt={first}");
        assert_eq!(stats.server_time, Some(1798152381.38));
        assert!((stats.window_secs - 5.5).abs() < 1e-9);
        // At load, the playlist's live edge is one window (the summed #EXTINF
        // values) ahead of its first segment. The playlist-creation clock is
        // stale after in-session reloads and must not affect the result.
        let behind = stats.behind(0.0).unwrap();
        assert!((behind - 5.5).abs() < 0.2, "behind={behind}");
        // Playing 3 s into the window puts playback 2.5 s behind live.
        let behind = stats.behind(3.0).unwrap();
        assert!((behind - 2.5).abs() < 0.2, "behind={behind}");
        // Missing timestamps or an empty window never invent a delay.
        assert!(parse_media_stats("#EXTM3U\n#EXTINF:2.0,\nseg.ts\n").behind(1.0).is_none());
        assert!(parse_media_stats("#EXTM3U\n#EXT-X-PROGRAM-DATE-TIME:2026-01-01T00:00:00Z\n").behind(1.0).is_none());
    }

    #[test]
    fn backup_variant_matches_resolution_then_closest() {
        let backups = vec![
            variant("1080p60 (source)", 1920, 1080, 8_500_000),
            variant("720p60", 1280, 720, 3_400_000),
            variant("480p", 852, 480, 1_400_000),
            variant("360p", 640, 360, 630_000),
            variant("160p", 284, 160, 230_000),
            variant("audio only", 0, 0, 160_000),
        ];
        let source = variant("1080p60 (source)", 1920, 1080, 0);
        assert_eq!(
            pick_backup_variant(&backups, &source).map(|v| v.name.as_str()),
            Some("1080p60 (source)")
        );
        let hd = variant("720p60", 1280, 720, 0);
        assert_eq!(
            pick_backup_variant(&backups, &hd).map(|v| v.name.as_str()),
            Some("720p60")
        );
        // 900p is not offered: closest pixel area is 720p, not 1080p.
        let odd = variant("900p", 1600, 900, 0);
        assert_eq!(
            pick_backup_variant(&backups, &odd).map(|v| v.name.as_str()),
            Some("720p60")
        );
        let audio = variant("audio only", 0, 0, 0);
        assert_eq!(
            pick_backup_variant(&backups, &audio).map(|v| v.name.as_str()),
            Some("audio only")
        );
    }

    #[test]
    fn ad_state_labels() {
        assert_eq!(clean_state(true).label, "AD-FREE");
        assert_eq!(clean_state(false).label, "ADBLOCK OFF");
        assert_eq!(blocking_label(false, Some(PlayerKind::Embed)), "BLOCKING ADS (EMBED)");
        assert_eq!(
            blocking_label(true, Some(PlayerKind::Popout)),
            "BLOCKING MIDROLL ADS (POPOUT)"
        );
        assert_eq!(blocking_label(false, None), "BLOCKING ADS");
    }
}
