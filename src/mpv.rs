//! libmpv-backed zero-copy hardware-accelerated playback.
//!
//! When `libmpv-2.dll` is available and we have a native child HWND, mpv
//! decodes via D3D11VA (`hwdec=auto-safe`) and presents straight into the
//! child window's GPU swapchain (`vo=gpu`, `gpu-api=d3d11`). There is zero
//! CPU frame readback, zero wgpu texture upload, and zero egui per-frame
//! repainting.
//!
//! The same worker also drives native ad-blocking (see [`crate::adblock`]):
//! it polls the active playlist, switches to a clean backup player type when
//! the main stream is stitched with ads, and reloads at the live edge when
//! the main stream is clean again. A once-per-second telemetry event feeds the
//! UI's "behind live" delay clock, A/V sync readout and ad-block status.

use crate::adblock::{self, AdUpdate, AdWatcher, MediaStats};
use crate::hls::{self, HlsClient};
use crate::vlc::{PlayerCommand, PlayerEvent, QualityOption, Telemetry};
use crossbeam_channel::{Receiver, Sender};
use std::ffi::{CString, c_char, c_double, c_int, c_void};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const MPV_FORMAT_FLAG: c_int = 3;
const MPV_FORMAT_INT64: c_int = 4;
const MPV_FORMAT_DOUBLE: c_int = 5;

const MPV_EVENT_NONE: c_int = 0;
const MPV_EVENT_SHUTDOWN: c_int = 1;
const MPV_EVENT_START_FILE: c_int = 6;
const MPV_EVENT_END_FILE: c_int = 7;
const MPV_EVENT_FILE_LOADED: c_int = 8;
const MPV_EVENT_VIDEO_RECONFIG: c_int = 17;
const MPV_EVENT_PLAYBACK_RESTART: c_int = 21;

#[repr(C)]
struct MpvEvent {
    event_id: c_int,
    error: c_int,
    reply_userdata: u64,
    data: *mut c_void,
}

struct MpvApi {
    _library: libloading::Library,
    create: unsafe extern "C" fn() -> *mut c_void,
    initialize: unsafe extern "C" fn(*mut c_void) -> c_int,
    terminate_destroy: unsafe extern "C" fn(*mut c_void),
    set_option_string: unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char) -> c_int,
    set_property_string: unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char) -> c_int,
    set_property: unsafe extern "C" fn(*mut c_void, *const c_char, c_int, *mut c_void) -> c_int,
    get_property: unsafe extern "C" fn(*mut c_void, *const c_char, c_int, *mut c_void) -> c_int,
    command: unsafe extern "C" fn(*mut c_void, *const *const c_char) -> c_int,
    wait_event: unsafe extern "C" fn(*mut c_void, c_double) -> *const MpvEvent,
}

fn candidate_paths() -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    if let Ok(path) = std::env::var("LURKR_MPV_PATH")
        && !path.trim().is_empty()
    {
        candidates.push(PathBuf::from(path.trim()));
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        candidates.push(dir.join("libmpv-2.dll"));
        candidates.push(dir.join("mpv-2.dll"));
    }
    #[cfg(windows)]
    {
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            candidates.push(
                Path::new(&local)
                    .join("Programs")
                    .join("Stream Tube")
                    .join("libmpv-2.dll"),
            );
            candidates.push(
                Path::new(&local)
                    .join("Programs")
                    .join("mpv")
                    .join("libmpv-2.dll"),
            );
        }
        if let Ok(pf) = std::env::var("ProgramFiles") {
            candidates.push(Path::new(&pf).join("mpv").join("libmpv-2.dll"));
        }
        candidates.push(PathBuf::from("libmpv-2.dll"));
        candidates.push(PathBuf::from("mpv-2.dll"));
    }
    #[cfg(not(windows))]
    {
        candidates.push(PathBuf::from("libmpv.so.2"));
        candidates.push(PathBuf::from("libmpv.so"));
    }
    candidates
}

fn load_mpv() -> Result<MpvApi, String> {
    let mut last_error = String::new();
    for path in candidate_paths() {
        if path.is_absolute() && !path.exists() {
            continue;
        }
        match load_api(&path) {
            Ok(api) => return Ok(api),
            Err(err) => last_error = err,
        }
    }
    Err(last_error)
}

fn load_api(path: &Path) -> Result<MpvApi, String> {
    let library = unsafe { libloading::Library::new(path) }
        .map_err(|e| format!("{}: {e}", path.display()))?;
    fn get<T: Copy>(library: &libloading::Library, name: &[u8]) -> Result<T, String> {
        let symbol: libloading::Symbol<T> = unsafe { library.get(name) }
            .map_err(|e| format!("{}: {e}", String::from_utf8_lossy(name)))?;
        Ok(*symbol)
    }
    Ok(MpvApi {
        create: get(&library, b"mpv_create\0")?,
        initialize: get(&library, b"mpv_initialize\0")?,
        terminate_destroy: get(&library, b"mpv_terminate_destroy\0")?,
        set_option_string: get(&library, b"mpv_set_option_string\0")?,
        set_property_string: get(&library, b"mpv_set_property_string\0")?,
        set_property: get(&library, b"mpv_set_property\0")?,
        get_property: get(&library, b"mpv_get_property\0")?,
        command: get(&library, b"mpv_command\0")?,
        wait_event: get(&library, b"mpv_wait_event\0")?,
        _library: library,
    })
}

struct MpvHandle<'a> {
    raw: *mut c_void,
    api: &'a MpvApi,
}

impl Drop for MpvHandle<'_> {
    fn drop(&mut self) {
        if !self.raw.is_null() {
            unsafe { (self.api.terminate_destroy)(self.raw) };
        }
    }
}

fn set_opt(api: &MpvApi, handle: *mut c_void, name: &str, value: &str) {
    if let (Ok(n), Ok(v)) = (CString::new(name), CString::new(value)) {
        unsafe {
            (api.set_option_string)(handle, n.as_ptr(), v.as_ptr());
        }
    }
}

fn set_prop_str(api: &MpvApi, handle: *mut c_void, name: &str, value: &str) {
    if let (Ok(n), Ok(v)) = (CString::new(name), CString::new(value)) {
        unsafe {
            (api.set_property_string)(handle, n.as_ptr(), v.as_ptr());
        }
    }
}

fn set_prop_flag(api: &MpvApi, handle: *mut c_void, name: &str, value: bool) {
    if let Ok(n) = CString::new(name) {
        let mut flag: c_int = if value { 1 } else { 0 };
        unsafe {
            (api.set_property)(
                handle,
                n.as_ptr(),
                MPV_FORMAT_FLAG,
                (&mut flag as *mut c_int).cast(),
            );
        }
    }
}

fn get_prop_i64(api: &MpvApi, handle: *mut c_void, name: &str) -> Option<i64> {
    let n = CString::new(name).ok()?;
    let mut out: i64 = 0;
    let rc = unsafe {
        (api.get_property)(
            handle,
            n.as_ptr(),
            MPV_FORMAT_INT64,
            (&mut out as *mut i64).cast(),
        )
    };
    if rc >= 0 { Some(out) } else { None }
}

fn get_prop_f64(api: &MpvApi, handle: *mut c_void, name: &str) -> Option<f64> {
    let n = CString::new(name).ok()?;
    let mut out: f64 = 0.0;
    let rc = unsafe {
        (api.get_property)(
            handle,
            n.as_ptr(),
            MPV_FORMAT_DOUBLE,
            (&mut out as *mut f64).cast(),
        )
    };
    if rc >= 0 && out.is_finite() {
        Some(out)
    } else {
        None
    }
}

fn run_command(api: &MpvApi, handle: *mut c_void, args: &[&str]) -> bool {
    let cstrings: Vec<CString> = match args.iter().map(|s| CString::new(*s)).collect() {
        Ok(v) => v,
        Err(_) => return false,
    };
    let mut ptrs: Vec<*const c_char> = cstrings.iter().map(|s| s.as_ptr()).collect();
    ptrs.push(std::ptr::null());
    unsafe { (api.command)(handle, ptrs.as_ptr()) >= 0 }
}

fn telemetry(
    api: &MpvApi,
    handle: *mut c_void,
    baseline: &Option<MediaStats>,
    watcher: &AdWatcher,
) -> Telemetry {
    let time_pos = get_prop_f64(api, handle, "time-pos").filter(|pos| *pos >= 0.0);
    let behind_live = match (baseline, time_pos) {
        (Some(stats), Some(pos)) => stats.behind(pos),
        _ => None,
    };
    if std::env::var_os("LURKR_ADBLOCK_LOG").is_some() {
        match baseline {
            Some(stats) => eprintln!(
                "[delay] tp={time_pos:?} pdt={:?} st={:?} window={:.2} elapsed={:.2} behind={behind_live:?}",
                stats.first_pdt,
                stats.server_time,
                stats.window_secs,
                stats.fetched_at.elapsed().as_secs_f64()
            ),
            None => eprintln!("[delay] tp={time_pos:?} no baseline"),
        }
    }
    let video_bps = get_prop_f64(api, handle, "video-bitrate").filter(|v| v.is_finite() && *v > 0.0);
    let audio_bps = get_prop_f64(api, handle, "audio-bitrate").filter(|v| v.is_finite() && *v > 0.0);
    let bitrate_kbps = match (video_bps, audio_bps) {
        (Some(v), Some(a)) => Some((v + a) / 1000.0),
        (Some(v), None) => Some(v / 1000.0),
        (None, Some(a)) => Some(a / 1000.0),
        (None, None) => None,
    };
    Telemetry {
        behind_live,
        avsync: get_prop_f64(api, handle, "avsync"),
        bitrate_kbps,
        ad: watcher.state().clone(),
    }
}

/// Low-latency live-edge tuning. Starting two seconds before the end of the
/// playlist window (one 2 s segment of headroom) puts playback near Twitch's
/// live edge with enough of the newest segment buffered to survive the HLS
/// demuxer's playlist refresh cadence. A small pitch-corrected speed-up then
/// absorbs the startup/reload stall and any later drift so the delay settles
/// around two seconds, pausing whenever the forward buffer gets thin so the
/// live edge never turns into repeated stalls or audio underruns.
///
/// These constants are final. The temporary `LURKR_LL_*` environment hooks
/// used during tuning have been removed.
const LOW_LATENCY_START_MARGIN: f64 = 2.0;
const LOW_LATENCY_CATCHUP_START: f64 = 2.4;
const LOW_LATENCY_CATCHUP_STOP: f64 = 2.05;
const LOW_LATENCY_MAX_CATCHUP_BEHIND: f64 = 6.0;
const LOW_LATENCY_SPEED: f64 = 1.25;
const LOW_LATENCY_CATCHUP_WARMUP: f64 = 0.5;
const LOW_LATENCY_CATCHUP_START_CACHE: f64 = 0.5;
const LOW_LATENCY_CATCHUP_STOP_CACHE: f64 = 0.3;

fn start_option(stats: &Option<MediaStats>) -> Option<String> {
    let margin = LOW_LATENCY_START_MARGIN;
    stats
        .as_ref()
        .filter(|s| s.window_secs > 1.0)
        .map(|s| {
            // A very short window (Twitch serves a ~6 s stitched playlist at
            // the start of an ad-stitched session) needs extra headroom so the
            // initial load survives until the ad-block watcher can switch us to
            // the clean 30 s stream. Normal windows keep the tight margin.
            let margin = if s.window_secs < 12.0 {
                margin.max(s.window_secs * 0.5)
            } else {
                margin
            };
            format!("{:.3}", (s.window_secs - margin).max(0.0))
        })
}

/// Loads a stream into mpv, passing `start=<near playlist end>` as a per-file
/// option in low-latency mode so reloads jump to the newest playlist window.
fn load_stream(
    api: &MpvApi,
    handle: *mut c_void,
    url: &str,
    low_latency: bool,
    baseline: &Option<MediaStats>,
) -> bool {
    if low_latency
        && let Some(start) = start_option(baseline)
    {
        let opt = format!("start={start}");
        if run_command(api, handle, &["loadfile", url, "replace", "-1", &opt]) {
            return true;
        }
    }
    run_command(api, handle, &["loadfile", url, "replace"])
}

#[allow(clippy::too_many_arguments)]
pub fn run(
    http: reqwest::blocking::Client,
    channel: String,
    quality: String,
    hwnd: usize,
    events: Sender<PlayerEvent>,
    commands: Receiver<PlayerCommand>,
    stop: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
    low_latency: bool,
    ctx: egui::Context,
) -> Result<(), String> {
    let api = load_mpv()?;

    let emit = |event: PlayerEvent| {
        let _ = events.send(event);
        ctx.request_repaint();
    };

    emit(PlayerEvent::Status {
        state: "connecting".to_string(),
        detail: format!("RESOLVING /{}", channel.to_uppercase()),
    });

    let source = match HlsClient::new(http.clone(), &channel).resolve_with_retry(&stop) {
        Ok(source) => source,
        Err(err) => {
            if !stop.load(Ordering::SeqCst) {
                emit(PlayerEvent::Error(err));
            }
            return Ok(());
        }
    };
    if stop.load(Ordering::SeqCst) {
        return Ok(());
    }

    let options = source
        .variants
        .iter()
        .map(|variant| QualityOption {
            key: variant.key(),
            label: variant.label(),
        })
        .collect();
    let variant = match hls::pick_variant(&source.variants, &quality) {
        Some(variant) => variant.clone(),
        None => {
            emit(PlayerEvent::Error(
                "This stream has no playable qualities.".to_string(),
            ));
            return Ok(());
        }
    };
    emit(PlayerEvent::Qualities {
        options,
        selected: variant.key(),
    });
    emit(PlayerEvent::Status {
        state: "buffering".to_string(),
        detail: format!("TUNING {}", variant.label().to_uppercase()),
    });

    // Native ad-blocking + live-delay clock. The watcher decides which stream
    // (main or a clean alternate player type) the player should be on.
    let mut watcher = AdWatcher::new(http.clone(), &channel, source, variant.clone());
    let mut baseline = adblock::fetch_stats(&http, watcher.active_variant().url.as_str());
    let log_ad = std::env::var_os("LURKR_ADBLOCK_LOG").is_some();
    let mut active_label = watcher.active_variant().label();

    let raw = unsafe { (api.create)() };
    if raw.is_null() {
        return Err("mpv_create failed".to_string());
    }
    let handle = MpvHandle { raw, api: &api };

    let wid_str = hwnd.to_string();
    set_opt(&api, handle.raw, "wid", &wid_str);
    set_opt(&api, handle.raw, "vo", "gpu");
    set_opt(&api, handle.raw, "gpu-api", "d3d11");
    // Skip the advanced GPU shader chain / color management; plain bilinear
    // YUV->RGB blit cuts iGPU 3D engine load drastically (85% -> ~14% on UHD 620).
    set_opt(&api, handle.raw, "gpu-dumb-mode", "yes");
    set_opt(&api, handle.raw, "hwdec", "auto-safe");
    // The useful low-latency profile options, spelled out. mpv's built-in
    // `low-latency` profile also sets `demuxer-lavf-probe-info=nostreams`,
    // which moves HLS `time-pos` onto an absolute timeline and breaks the
    // playlist-based live-delay clock.
    set_opt(&api, handle.raw, "cache-pause", "no");
    set_opt(&api, handle.raw, "demuxer-lavf-analyzeduration", "0.1");
    set_opt(&api, handle.raw, "video-latency-hacks", "yes");
    set_opt(&api, handle.raw, "osc", "no");
    set_opt(&api, handle.raw, "osd-level", "0");
    set_opt(&api, handle.raw, "input-default-bindings", "no");
    set_opt(&api, handle.raw, "input-vo-keyboard", "no");
    set_opt(&api, handle.raw, "cursor-autohide", "no");
    set_opt(&api, handle.raw, "audio-display", "no");
    set_opt(&api, handle.raw, "ytdl", "no");
    set_opt(&api, handle.raw, "cache", "yes");
    if low_latency {
        // Low-latency profile: open the newest HLS segment, jump close to the
        // end of the playlist window, then keep just enough forward buffer to
        // prefetch the next segments without stalling at the live edge.
        set_opt(
            &api,
            handle.raw,
            "demuxer-lavf-o",
            "fflags=+nobuffer,live_start_index=-1",
        );
        set_opt(&api, handle.raw, "cache-secs", "6");
        set_opt(&api, handle.raw, "demuxer-max-bytes", "12MiB");
        set_opt(&api, handle.raw, "demuxer-max-back-bytes", "0");
        set_opt(&api, handle.raw, "demuxer-readahead-secs", "6");
    } else {
        // Buffered profile: the original smaller cache, tuned for RAM use.
        set_opt(&api, handle.raw, "demuxer-lavf-o-add", "fflags=+nobuffer");
        set_opt(&api, handle.raw, "demuxer-max-bytes", "4MiB");
        set_opt(&api, handle.raw, "demuxer-max-back-bytes", "0");
        set_opt(&api, handle.raw, "demuxer-readahead-secs", "3");
    }
    set_opt(&api, handle.raw, "vd-lavc-threads", "2");
    // Let mpv drop late video frames in the VO instead of building an A/V
    // backlog, while audio stays the sync master.
    set_opt(&api, handle.raw, "video-sync", "audio");
    set_opt(&api, handle.raw, "framedrop", "vo");
    set_opt(
        &api,
        handle.raw,
        "user-agent",
        "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36",
    );
    set_opt(&api, handle.raw, "referrer", "https://www.twitch.tv/");
    set_opt(&api, handle.raw, "volume", "80");

    // Developer tuning hooks for comparing GPU cost of decoder/output options.
    if std::env::var_os("LURKR_MPV_LOG").is_some() {
        set_opt(&api, handle.raw, "terminal", "yes");
        set_opt(&api, handle.raw, "msg-level", "all=info");
    }
    if let Ok(extra) = std::env::var("LURKR_MPV_OPTS") {
        for pair in extra.split_whitespace() {
            if let Some((name, value)) = pair.split_once('=') {
                set_opt(&api, handle.raw, name, value);
            }
        }
    }

    if unsafe { (api.initialize)(handle.raw) } < 0 {
        return Err("mpv_initialize failed".to_string());
    }

    if !load_stream(&api, handle.raw, &variant.url, low_latency, &baseline) {
        emit(PlayerEvent::Error(
            "mpv could not open this stream.".to_string(),
        ));
        return Ok(());
    }
    let mut reload_pending = true;

    let mut announced_playing = false;
    let mut applied_mute = false;
    let mut ad_hidden = watcher.state().fallback;
    let mut next_poll = Instant::now() + Duration::from_millis(1500);
    let mut next_telemetry = Instant::now() + Duration::from_millis(500);
    let mut next_low_latency = Instant::now() + Duration::from_millis(250);
    let mut catching_up = false;
    let mut applied_speed = 1.0_f64;
    let mut playing_since: Option<Instant> = None;
    let mut retry_at: Option<Instant> = None;
    let mut end_retries = 0u32;

    loop {
        if stop.load(Ordering::SeqCst) {
            break;
        }

        let mut need_reload = false;
        while let Ok(cmd) = commands.try_recv() {
            match cmd {
                PlayerCommand::Pause(value) => set_prop_flag(&api, handle.raw, "pause", value),
                PlayerCommand::Volume(value) => {
                    set_prop_str(&api, handle.raw, "volume", &value.to_string());
                }
                PlayerCommand::Mute(value) => {
                    applied_mute = value;
                    set_prop_flag(&api, handle.raw, "mute", value || ad_hidden);
                }
                PlayerCommand::GoLive => {
                    // Refresh the live-delay baseline and reload the active
                    // stream so playback starts at the newest playlist window.
                    baseline = adblock::fetch_stats(&http, watcher.active_variant().url.as_str());
                    need_reload = true;
                }
            }
        }

        if Instant::now() >= next_poll {
            let update = watcher.poll();
            if log_ad {
                eprintln!(
                    "[adblock] mpv update={update:?} kind={} state={}",
                    watcher.active_kind().as_str(),
                    watcher.state().label
                );
            }
            next_poll = Instant::now()
                + Duration::from_millis(if watcher.state().blocking { 1000 } else { 1500 });
            match update {
                AdUpdate::Reload => {
                    baseline = watcher.take_baseline();
                    active_label = watcher.active_variant().label();
                    need_reload = true;
                }
                AdUpdate::Fallback | AdUpdate::None => {}
            }
            ad_hidden = watcher.state().fallback;
            set_prop_flag(&api, handle.raw, "mute", applied_mute || ad_hidden);
            if matches!(update, AdUpdate::Reload | AdUpdate::Fallback) {
                emit(PlayerEvent::Telemetry(telemetry(
                    &api,
                    handle.raw,
                    &baseline,
                    &watcher,
                )));
            }
        }

        if retry_at.is_some_and(|at| Instant::now() >= at) {
            retry_at = None;
            // Refresh the delay-clock baseline so a low-latency reload starts
            // near the current live edge rather than the stale snapshot.
            if let Some(stats) =
                adblock::fetch_stats(&http, watcher.active_variant().url.as_str())
            {
                baseline = Some(stats);
            }
            need_reload = true;
        }

        if need_reload {
            let url = watcher.active_variant().url.clone();
            if load_stream(&api, handle.raw, &url, low_latency, &baseline) {
                reload_pending = true;
                announced_playing = false;
                catching_up = false;
                applied_speed = 1.0;
                playing_since = None;
                set_prop_str(&api, handle.raw, "speed", "1.0");
                set_prop_flag(&api, handle.raw, "pause", paused.load(Ordering::SeqCst));
                set_prop_flag(&api, handle.raw, "mute", applied_mute || ad_hidden);
                emit(PlayerEvent::Status {
                    state: "buffering".to_string(),
                    detail: format!("TUNING {}", active_label.to_uppercase()),
                });
            } else {
                emit(PlayerEvent::Error(
                    "mpv could not reload this stream.".to_string(),
                ));
            }
        }

        if low_latency && Instant::now() >= next_low_latency {
            next_low_latency = Instant::now() + Duration::from_millis(250);
            let catchup_start = LOW_LATENCY_CATCHUP_START;
            let catchup_stop = LOW_LATENCY_CATCHUP_STOP;
            let catchup_speed = LOW_LATENCY_SPEED;
            let warmup = LOW_LATENCY_CATCHUP_WARMUP;
            let cache_start = LOW_LATENCY_CATCHUP_START_CACHE;
            let cache_stop = LOW_LATENCY_CATCHUP_STOP_CACHE;
            let cache = get_prop_f64(&api, handle.raw, "demuxer-cache-duration").unwrap_or(0.0);
            let behind = match (
                &baseline,
                get_prop_f64(&api, handle.raw, "time-pos").filter(|pos| *pos >= 0.0),
            ) {
                (Some(stats), Some(pos)) => stats.behind(pos),
                _ => None,
            };
            let playing = announced_playing
                && !reload_pending
                && !paused.load(Ordering::SeqCst)
                && !watcher.state().fallback;
            if playing {
                if catching_up {
                    // Never outrun the forward buffer: if it drains, fall back
                    // to real-time playback and let it refill before resuming.
                    if behind.is_none_or(|b| {
                        b <= catchup_stop
                            || b > LOW_LATENCY_MAX_CATCHUP_BEHIND
                            || cache < cache_stop
                    }) {
                        catching_up = false;
                    }
                } else if let Some(b) = behind
                    && b > catchup_start
                    && b <= LOW_LATENCY_MAX_CATCHUP_BEHIND
                    && cache >= cache_start
                    && playing_since.is_some_and(|t| t.elapsed().as_secs_f64() >= warmup)
                {
                    catching_up = true;
                }
            } else {
                catching_up = false;
            }
            let speed = if catching_up {
                catchup_speed
            } else {
                1.0
            };
            if (speed - applied_speed).abs() > 0.001 {
                applied_speed = speed;
                set_prop_str(&api, handle.raw, "speed", &format!("{speed:.2}"));
                if log_ad {
                    eprintln!(
                        "[low-latency] catchup={catching_up} speed={speed:.2} behind={behind:?} cache={cache:.2}"
                    );
                }
            }
        }

        let ev_ptr = unsafe { (api.wait_event)(handle.raw, 0.05) };
        if !ev_ptr.is_null() {
            let ev = unsafe { &*ev_ptr };
            match ev.event_id {
                MPV_EVENT_NONE => {}
                MPV_EVENT_SHUTDOWN => break,
                MPV_EVENT_START_FILE => {
                    reload_pending = true;
                    playing_since = None;
                    emit(PlayerEvent::Status {
                        state: "buffering".to_string(),
                        detail: format!("BUFFERING {}", active_label.to_uppercase()),
                    });
                }
                MPV_EVENT_FILE_LOADED | MPV_EVENT_PLAYBACK_RESTART => {
                    reload_pending = false;
                    end_retries = 0;
                    if !announced_playing || ev.event_id == MPV_EVENT_FILE_LOADED {
                        announced_playing = true;
                        playing_since.get_or_insert(Instant::now());
                        set_prop_flag(&api, handle.raw, "pause", paused.load(Ordering::SeqCst));
                        set_prop_flag(&api, handle.raw, "mute", applied_mute || ad_hidden);
                        emit(PlayerEvent::Status {
                            state: "playing".to_string(),
                            detail: "LIVE (MPV D3D11)".to_string(),
                        });
                    }
                    if let (Some(w), Some(h)) = (
                        get_prop_i64(&api, handle.raw, "width"),
                        get_prop_i64(&api, handle.raw, "height"),
                    ) && w > 0
                        && h > 0
                    {
                        emit(PlayerEvent::VideoSize {
                            width: w as u32,
                            height: h as u32,
                        });
                    }
                }
                MPV_EVENT_VIDEO_RECONFIG => {
                    if let (Some(w), Some(h)) = (
                        get_prop_i64(&api, handle.raw, "width"),
                        get_prop_i64(&api, handle.raw, "height"),
                    ) && w > 0
                        && h > 0
                    {
                        emit(PlayerEvent::VideoSize {
                            width: w as u32,
                            height: h as u32,
                        });
                    }
                }
                MPV_EVENT_END_FILE => {
                    // `mpv_event_end_file.reason` is the first field of the
                    // event's data struct: 0 EOF, 2 STOP (replaced by our
                    // `loadfile`), 3 QUIT, 4 ERROR, 5 REDIRECT.
                    let reason = if ev.data.is_null() {
                        -1
                    } else {
                        unsafe { *(ev.data as *const c_int) }
                    };
                    if reason == 2 {
                        // The old file was stopped because we asked mpv to
                        // load another one. This can arrive after the new
                        // file's START_FILE, so never treat it as a failure.
                        continue;
                    }
                    if reason == 3 {
                        break;
                    }
                    // The active live file ended (EOF, open error, redirect
                    // loop). Live streams should keep going: refresh the
                    // baseline and retry a few times before surfacing an error.
                    if end_retries < 3 && !stop.load(Ordering::SeqCst) {
                        end_retries += 1;
                        if log_ad {
                            eprintln!(
                                "[low-latency] stream ended (reason={reason} err={}), retry {end_retries}/3",
                                ev.error
                            );
                        }
                        reload_pending = true;
                        catching_up = false;
                        applied_speed = 1.0;
                        playing_since = None;
                        retry_at = Some(Instant::now() + Duration::from_millis(350));
                    } else {
                        if ev.error < 0 {
                            emit(PlayerEvent::Error(
                                "Stream playback ended unexpectedly. Try another quality."
                                    .to_string(),
                            ));
                        } else {
                            emit(PlayerEvent::Error("The live stream ended.".to_string()));
                        }
                        break;
                    }
                }
                _ => {}
            }
        }

        if Instant::now() >= next_telemetry {
            next_telemetry = Instant::now() + Duration::from_secs(1);
            emit(PlayerEvent::Telemetry(telemetry(
                &api,
                handle.raw,
                &baseline,
                &watcher,
            )));
        }
    }

    run_command(&api, handle.raw, &["stop"]);
    Ok(())
}
