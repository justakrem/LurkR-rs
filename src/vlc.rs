//! libVLC-backed live playback.
//!
//! Twitch's HLS URLs need the GQL playback token, which libVLC cannot
//! negotiate, so [`HlsClient`] resolves the master playlist and we hand the
//! chosen variant URL to libVLC. From there VLC handles demuxing, H.264/AAC
//! decoding, audio output, buffering, and A/V sync. Frames arrive through
//! VLC's `vmem` callbacks as RGBA and are uploaded to an egui texture, so the
//! app stays a single process with no WebView and no external player.

use crate::hls::{self, HlsClient};
use crossbeam_channel::{Receiver, Sender, unbounded};
use std::ffi::{CString, c_char, c_int, c_longlong, c_uint, c_void};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub struct QualityOption {
    pub key: String,
    pub label: String,
}

#[derive(Debug, Clone)]
pub enum PlayerEvent {
    Status { state: String, detail: String },
    Qualities { options: Vec<QualityOption>, selected: String },
    VideoSize { width: u32, height: u32 },
    /// Periodic playback telemetry (live delay, A/V sync, ad-block state).
    Telemetry(Telemetry),
    Error(String),
}

/// Snapshot of the live-delay clock, A/V sync and ad-block state.
#[derive(Debug, Clone, Default)]
pub struct Telemetry {
    /// Seconds behind Twitch's live edge, when it can be measured.
    pub behind_live: Option<f64>,
    /// Player A/V sync difference in seconds (mpv `avsync`), if available.
    pub avsync: Option<f64>,
    /// Current stream bitrate in kbps (video + audio), if reported by player.
    pub bitrate_kbps: Option<f64>,
    /// Native ad-block state.
    pub ad: crate::adblock::AdState,
}

/// One decoded picture in packed planar I420 (Y, then U, then V).
///
/// Only the software-rendered fallback (no native video HWND) needs frames in
/// system memory; the normal paths present straight from the GPU.
pub struct VideoFrame {
    pub width: usize,
    pub height: usize,
    /// `width * height` luma bytes, then `(width/2) * (height/2)` U, then V.
    pub data: Vec<u8>,
}

pub enum PlayerCommand {
    Pause(bool),
    Volume(u8),
    Mute(bool),
    /// Jump back to the live edge (reloads the stream at its newest segment).
    GoLive,
}

pub struct Playback {
    pub events: Receiver<PlayerEvent>,
    pub stop: Arc<AtomicBool>,
    pub paused: Arc<AtomicBool>,
    volume: AtomicUsize,
    muted: AtomicBool,
    commands: Sender<PlayerCommand>,
    frame: Arc<Mutex<Option<VideoFrame>>>,
    /// Pixel buffers handed back by the UI, reused by the sink instead of
    /// allocating ~1.4 MB per frame.
    pool: Arc<Mutex<Vec<Vec<u8>>>>,
    thread: Option<JoinHandle<()>>,
}

impl Playback {
    pub fn start(
        http: reqwest::blocking::Client,
        channel: String,
        quality: String,
        session: u64,
        hwnd: Option<usize>,
        low_latency: bool,
        ctx: egui::Context,
    ) -> Self {
        let (event_tx, event_rx) = unbounded();
        let (command_tx, command_rx) = unbounded();
        let frame = Arc::new(Mutex::new(None));
        let pool = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let paused = Arc::new(AtomicBool::new(false));

        let thread = {
            let frame = Arc::clone(&frame);
            let pool = Arc::clone(&pool);
            let stop = Arc::clone(&stop);
            let paused = Arc::clone(&paused);
            std::thread::Builder::new()
                .name(format!("lurkr-player-{session}"))
                .spawn(move || {
                    let use_hwnd = hwnd.filter(|_| std::env::var_os("LURKR_NO_HWND").is_none());
                    let force_vlc = std::env::var("LURKR_PLAYER")
                        .map(|v| v.eq_ignore_ascii_case("vlc"))
                        .unwrap_or(false);

                    if let Some(hwnd_val) = use_hwnd
                        && !force_vlc
                    {
                        match crate::mpv::run(
                            http.clone(),
                            channel.clone(),
                            quality.clone(),
                            hwnd_val,
                            event_tx.clone(),
                            command_rx.clone(),
                            Arc::clone(&stop),
                            Arc::clone(&paused),
                            low_latency,
                            ctx.clone(),
                        ) {
                            Ok(()) => return,
                            Err(err) => {
                                if std::env::var_os("LURKR_DEBUG_STATS").is_some() {
                                    eprintln!("[mpv] fallback to libVLC: {err}");
                                }
                            }
                        }
                    }

                    run(
                        http,
                        channel,
                        quality,
                        use_hwnd,
                        event_tx,
                        command_rx,
                        frame,
                        pool,
                        stop,
                        paused,
                        low_latency,
                        ctx,
                    );
                })
                .ok()
        };

        Self {
            events: event_rx,
            stop,
            paused,
            volume: AtomicUsize::new(80),
            muted: AtomicBool::new(false),
            commands: command_tx,
            frame,
            pool,
            thread,
        }
    }

    pub fn set_paused(&self, paused: bool) {
        if self.paused.swap(paused, Ordering::SeqCst) != paused {
            let _ = self.commands.send(PlayerCommand::Pause(paused));
        }
    }

    pub fn set_volume(&self, volume: f32) {
        let percent = (volume.clamp(0.0, 1.0) * 100.0).round() as usize;
        if self.volume.swap(percent, Ordering::SeqCst) != percent {
            let _ = self.commands.send(PlayerCommand::Volume(percent as u8));
        }
    }

    pub fn set_muted(&self, muted: bool) {
        if self.muted.swap(muted, Ordering::SeqCst) != muted {
            let _ = self.commands.send(PlayerCommand::Mute(muted));
        }
    }

    /// Asks the player to jump to the live edge immediately.
    pub fn go_live(&self) {
        let _ = self.commands.send(PlayerCommand::GoLive);
    }

    /// Takes the newest decoded frame, if one arrived since the last call.
    pub fn take_frame(&self) -> Option<VideoFrame> {
        self.frame.lock().ok()?.take()
    }

    /// Returns a displayed frame's buffer so the sink can fill it again.
    pub fn recycle(&self, data: Vec<u8>) {
        if let Ok(mut pool) = self.pool.lock()
            && pool.len() < 6
        {
            pool.push(data);
        }
    }

    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = self.commands.send(PlayerCommand::Pause(true));
        self.thread.take();
    }
}

impl Drop for Playback {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

// ---------------------------------------------------------------------------
// VLC FFI
// ---------------------------------------------------------------------------

struct VlcApi {
    // Keeps libvlc.dll loaded for the function pointers below.
    _library: libloading::Library,
    new: unsafe extern "C" fn(c_int, *const *const c_char) -> *mut c_void,
    release: unsafe extern "C" fn(*mut c_void),
    media_new_location: unsafe extern "C" fn(*mut c_void, *const c_char) -> *mut c_void,
    media_add_option: unsafe extern "C" fn(*mut c_void, *const c_char),
    media_release: unsafe extern "C" fn(*mut c_void),
    media_player_new_from_media: unsafe extern "C" fn(*mut c_void) -> *mut c_void,
    media_player_release: unsafe extern "C" fn(*mut c_void),
    media_player_play: unsafe extern "C" fn(*mut c_void) -> c_int,
    media_player_stop: unsafe extern "C" fn(*mut c_void),
    media_player_set_pause: unsafe extern "C" fn(*mut c_void, c_int),
    media_player_get_state: unsafe extern "C" fn(*mut c_void) -> c_int,
    media_player_get_time: unsafe extern "C" fn(*mut c_void) -> c_longlong,
    media_player_set_hwnd: unsafe extern "C" fn(*mut c_void, *mut c_void),
    video_get_size: unsafe extern "C" fn(*mut c_void, c_uint, *mut c_uint, *mut c_uint) -> c_int,
    video_set_callbacks: unsafe extern "C" fn(
        *mut c_void,
        LockCb,
        UnlockCb,
        DisplayCb,
        *mut c_void,
    ),
    video_set_format_callbacks:
        unsafe extern "C" fn(*mut c_void, FormatCb, CleanupCb),
    audio_set_volume: unsafe extern "C" fn(*mut c_void, c_int) -> c_int,
    audio_set_mute: unsafe extern "C" fn(*mut c_void, c_int) -> c_int,
}

type LockCb = extern "C" fn(*mut c_void, *mut *mut c_void) -> *mut c_void;
type UnlockCb = extern "C" fn(*mut c_void, *mut c_void, *const *mut c_void);
type DisplayCb = extern "C" fn(*mut c_void, *mut c_void);
type FormatCb =
    extern "C" fn(*mut *mut c_void, *mut c_char, *mut c_uint, *mut c_uint, *mut c_uint, *mut c_uint) -> c_uint;
type CleanupCb = extern "C" fn(*mut c_void);

const STATE_OPENING: c_int = 1;
const STATE_BUFFERING: c_int = 2;
const STATE_PLAYING: c_int = 3;
const STATE_ENDED: c_int = 6;
const STATE_ERROR: c_int = 7;

fn load_vlc() -> Result<VlcApi, String> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(path) = std::env::var("LURKR_VLC_PATH") {
        candidates.push(PathBuf::from(path));
    }
    #[cfg(windows)]
    {
        if let Ok(dir) = std::env::var("ProgramFiles") {
            candidates.push(Path::new(&dir).join("VideoLAN").join("VLC").join("libvlc.dll"));
        }
        if let Ok(dir) = std::env::var("ProgramFiles(x86)") {
            candidates.push(Path::new(&dir).join("VideoLAN").join("VLC").join("libvlc.dll"));
        }
    }
    #[cfg(not(windows))]
    {
        candidates.push(PathBuf::from("libvlc.so.5"));
        candidates.push(PathBuf::from("libvlc.so"));
    }
    candidates.push(PathBuf::from("libvlc.dll"));

    let mut last_error = String::new();
    for path in candidates {
        if path.is_absolute() && !path.exists() {
            continue;
        }
        if let Some(dir) = path.parent()
            && !dir.as_os_str().is_empty()
        {
            add_dll_directory(dir);
        }
        // SAFETY: loading a shared library is inherently unsafe, but libVLC's
        // C ABI is stable for the symbols requested below.
        match load_api(&path) {
            Ok(api) => return Ok(api),
            Err(err) => last_error = err,
        }
    }
    Err(if last_error.is_empty() {
        "VLC was not found. Install VLC 3.x (64-bit) or set LURKR_VLC_PATH.".to_string()
    } else {
        format!("VLC could not be loaded: {last_error}")
    })
}

fn load_api(path: &Path) -> Result<VlcApi, String> {
    let library = unsafe { libloading::Library::new(path) }
        .map_err(|e| format!("{}: {e}", path.display()))?;
    fn get<T: Copy>(library: &libloading::Library, name: &[u8]) -> Result<T, String> {
        let symbol: libloading::Symbol<T> = unsafe { library.get(name) }
            .map_err(|e| String::from_utf8_lossy(name).into_owned() + ": " + &e.to_string())?;
        Ok(*symbol)
    }
    let api = VlcApi {
        new: get(&library, b"libvlc_new\0")?,
        release: get(&library, b"libvlc_release\0")?,
        media_new_location: get(&library, b"libvlc_media_new_location\0")?,
        media_add_option: get(&library, b"libvlc_media_add_option\0")?,
        media_release: get(&library, b"libvlc_media_release\0")?,
        media_player_new_from_media: get(&library, b"libvlc_media_player_new_from_media\0")?,
        media_player_release: get(&library, b"libvlc_media_player_release\0")?,
        media_player_play: get(&library, b"libvlc_media_player_play\0")?,
        media_player_stop: get(&library, b"libvlc_media_player_stop\0")?,
        media_player_set_pause: get(&library, b"libvlc_media_player_set_pause\0")?,
        media_player_get_state: get(&library, b"libvlc_media_player_get_state\0")?,
        media_player_get_time: get(&library, b"libvlc_media_player_get_time\0")?,
        media_player_set_hwnd: get(&library, b"libvlc_media_player_set_hwnd\0")?,
        video_get_size: get(&library, b"libvlc_video_get_size\0")?,
        video_set_callbacks: get(&library, b"libvlc_video_set_callbacks\0")?,
        video_set_format_callbacks: get(&library, b"libvlc_video_set_format_callbacks\0")?,
        audio_set_volume: get(&library, b"libvlc_audio_set_volume\0")?,
        audio_set_mute: get(&library, b"libvlc_audio_set_mute\0")?,
        _library: library,
    };
    Ok(api)
}

#[cfg(windows)]
fn add_dll_directory(dir: &Path) {
    use std::os::windows::ffi::OsStrExt;
    let wide: Vec<u16> = dir.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    // SAFETY: `wide` is a valid null-terminated wide string.
    unsafe {
        SetDllDirectoryW(wide.as_ptr());
    }
}

#[cfg(not(windows))]
fn add_dll_directory(_dir: &Path) {}

#[cfg(windows)]
unsafe extern "system" {
    fn SetDllDirectoryW(path: *const u16) -> c_int;
}

// ---------------------------------------------------------------------------
// Frame sink (`vmem` callbacks)
// ---------------------------------------------------------------------------

struct FrameSink {
    ctx: egui::Context,
    frame: Arc<Mutex<Option<VideoFrame>>>,
    /// Three rotating VLC surfaces, each one contiguous I420 image
    /// (Y plane, then U, then V) that VLC writes into directly.
    slots: Mutex<Vec<Vec<u8>>>,
    /// Buffers of frames the UI already displayed, reused for the next slot.
    pool: Arc<Mutex<Vec<Vec<u8>>>>,
    width: AtomicUsize,
    height: AtomicUsize,
    next: AtomicUsize,
    locked: AtomicUsize,
    stats: bool,
    frames: AtomicU64,
    overwritten: AtomicU64,
    last_report: Mutex<Instant>,
}

impl FrameSink {
    fn new(
        ctx: egui::Context,
        frame: Arc<Mutex<Option<VideoFrame>>>,
        pool: Arc<Mutex<Vec<Vec<u8>>>>,
    ) -> Self {
        Self {
            ctx,
            frame,
            slots: Mutex::new(Vec::new()),
            pool,
            width: AtomicUsize::new(0),
            height: AtomicUsize::new(0),
            next: AtomicUsize::new(0),
            locked: AtomicUsize::new(0),
            stats: std::env::var_os("LURKR_DEBUG_STATS").is_some(),
            frames: AtomicU64::new(0),
            overwritten: AtomicU64::new(0),
            last_report: Mutex::new(Instant::now()),
        }
    }
}

extern "C" fn format_cb(
    opaque: *mut *mut c_void,
    chroma: *mut c_char,
    width: *mut c_uint,
    height: *mut c_uint,
    pitches: *mut c_uint,
    lines: *mut c_uint,
) -> c_uint {
    // SAFETY: VLC passes the opaque pointer registered in
    // `libvlc_video_set_callbacks`; it points to our live `FrameSink`.
    unsafe {
        if opaque.is_null() || (*opaque).is_null() {
            return 0;
        }
        let sink = &*((*opaque) as *const FrameSink);
        let w = *width as usize;
        let h = *height as usize;
        if w == 0 || h == 0 {
            return 0;
        }
        sink.width.store(w, Ordering::SeqCst);
        sink.height.store(h, Ordering::SeqCst);
        // FourCC without a NUL terminator; VLC only reads four bytes.
        std::ptr::copy_nonoverlapping(b"I420".as_ptr(), chroma as *mut u8, 4);
        let chroma_width = (w + 1) / 2;
        let chroma_height = (h + 1) / 2;
        *pitches.add(0) = w as c_uint;
        *pitches.add(1) = chroma_width as c_uint;
        *pitches.add(2) = chroma_width as c_uint;
        *lines.add(0) = h as c_uint;
        *lines.add(1) = chroma_height as c_uint;
        *lines.add(2) = chroma_height as c_uint;
        let length = w * h + 2 * chroma_width * chroma_height;
        if let Ok(mut slots) = sink.slots.lock() {
            *slots = vec![vec![0u8; length]; 3];
        }
        if let Ok(mut pool) = sink.pool.lock() {
            pool.clear();
        }
        return 1;
    }
}

extern "C" fn cleanup_cb(opaque: *mut c_void) {
    // SAFETY: same live sink; VLC guarantees no callbacks run concurrently
    // with cleanup for this output.
    unsafe {
        if opaque.is_null() {
            return;
        }
        let sink = &*(opaque as *const FrameSink);
        if let Ok(mut slots) = sink.slots.lock() {
            slots.clear();
        }
        if let Ok(mut pool) = sink.pool.lock() {
            pool.clear();
        }
    }
}

extern "C" fn lock_cb(opaque: *mut c_void, planes: *mut *mut c_void) -> *mut c_void {
    // SAFETY: pointer comes from our live `FrameSink`; `planes` has three slots
    // because `format_cb` asked for I420.
    unsafe {
        if opaque.is_null() || planes.is_null() {
            return std::ptr::null_mut();
        }
        let sink = &*(opaque as *const FrameSink);
        let width = sink.width.load(Ordering::Relaxed);
        let height = sink.height.load(Ordering::Relaxed);
        if width == 0 || height == 0 {
            *planes = std::ptr::null_mut();
            return std::ptr::null_mut();
        }
        let chroma_width = (width + 1) / 2;
        let chroma_height = (height + 1) / 2;
        let length = width * height + 2 * chroma_width * chroma_height;
        let Ok(mut slots) = sink.slots.lock() else {
            *planes = std::ptr::null_mut();
            return std::ptr::null_mut();
        };
        if slots.is_empty() {
            *planes = std::ptr::null_mut();
            return std::ptr::null_mut();
        }
        let index = sink.next.fetch_add(1, Ordering::Relaxed) % slots.len();
        let slot = &mut slots[index];
        if slot.len() != length || slot.capacity() < length {
            let reused = sink
                .pool
                .lock()
                .ok()
                .and_then(|mut pool| pool.pop())
                .filter(|buffer| buffer.capacity() >= length);
            *slot = match reused {
                Some(mut buffer) => {
                    buffer.clear();
                    buffer.resize(length, 0);
                    buffer
                }
                None => vec![0u8; length],
            };
        }
        sink.locked.store(index, Ordering::Relaxed);
        let luma = slot.as_mut_ptr();
        // SAFETY: the buffer holds `width * height + 2 * chroma` bytes.
        let u_plane = luma.add(width * height);
        let v_plane = u_plane.add(chroma_width * chroma_height);
        *planes.add(0) = luma as *mut c_void;
        *planes.add(1) = u_plane as *mut c_void;
        *planes.add(2) = v_plane as *mut c_void;
        luma as *mut c_void
    }
}

extern "C" fn unlock_cb(_opaque: *mut c_void, _picture: *mut c_void, _planes: *const *mut c_void) {
    // Nothing to do: VLC writes straight into the slot's pixel vector.
}

extern "C" fn display_cb(opaque: *mut c_void, picture: *mut c_void) {
    // SAFETY: VLC calls this with the pointer returned by `lock_cb`, i.e. a
    // slot holding exactly `width * height + 2 * chroma_*` bytes.
    unsafe {
        if opaque.is_null() || picture.is_null() {
            return;
        }
        let sink = &*(opaque as *const FrameSink);
        let width = sink.width.load(Ordering::Relaxed);
        let height = sink.height.load(Ordering::Relaxed);
        if width == 0 || height == 0 {
            return;
        }
        let index = sink.locked.load(Ordering::Relaxed);
        let data = match sink.slots.lock() {
            Ok(mut slots) => match slots.get_mut(index) {
                Some(slot) => std::mem::take(slot),
                None => return,
            },
            Err(_) => return,
        };
        let frame = VideoFrame {
            width,
            height,
            data,
        };
        if let Ok(mut slot) = sink.frame.lock() {
            if let Some(old) = slot.take() {
                sink.overwritten.fetch_add(1, Ordering::Relaxed);
                if let Ok(mut pool) = sink.pool.lock()
                    && pool.len() < 4
                {
                    pool.push(old.data);
                }
            }
            *slot = Some(frame);
        }
        sink.ctx.request_repaint();
        if sink.stats {
            let count = sink.frames.fetch_add(1, Ordering::Relaxed) + 1;
            if count % 60 == 0
                && let Ok(mut last) = sink.last_report.lock()
            {
                let elapsed = last.elapsed().as_secs_f64().max(0.001);
                eprintln!(
                    "[stats] {:.1} fps  overwritten {}  {}x{}",
                    60.0 / elapsed,
                    sink.overwritten.load(Ordering::Relaxed),
                    width,
                    height
                );
                *last = Instant::now();
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Playback worker
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn run(
    http: reqwest::blocking::Client,
    channel: String,
    quality: String,
    hwnd: Option<usize>,
    events: Sender<PlayerEvent>,
    commands: Receiver<PlayerCommand>,
    frame: Arc<Mutex<Option<VideoFrame>>>,
    pool: Arc<Mutex<Vec<Vec<u8>>>>,
    stop: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
    low_latency: bool,
    ctx: egui::Context,
) {
    let emit = |event: PlayerEvent| {
        let _ = events.send(event);
        ctx.request_repaint();
    };

    let api = match load_vlc() {
        Ok(api) => api,
        Err(err) => {
            emit(PlayerEvent::Error(err));
            return;
        }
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
            return;
        }
    };
    if stop.load(Ordering::SeqCst) {
        return;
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
            return;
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
    let mut watcher =
        crate::adblock::AdWatcher::new(http.clone(), &channel, source, variant.clone());
    let mut baseline =
        crate::adblock::fetch_stats(&http, watcher.active_variant().url.as_str());
    let log_ad = std::env::var_os("LURKR_ADBLOCK_LOG").is_some();

    let sink = Box::new(FrameSink::new(
        ctx.clone(),
        Arc::clone(&frame),
        Arc::clone(&pool),
    ));
    let sink_ptr = (&*sink) as *const FrameSink as *mut c_void;

    // Hardware decoding (D3D11VA); late frames are dropped rather than queued
    // so the stream stays live. Low-latency mode trims VLC's network buffer.
    let caching_ms = if low_latency { 400 } else { 1000 };
    let network_caching = format!("--network-caching={caching_ms}");
    let arguments: Vec<CString> = [
        "--intf=dummy",
        "--no-video-title-show",
        "--no-osd",
        "--no-spu",
        "--drop-late-frames",
        "--skip-frames",
        "--quiet",
        network_caching.as_str(),
        "--avcodec-hw=any",
    ]
    .iter()
    .filter_map(|argument| CString::new(*argument).ok())
    .collect();
    let argument_ptrs: Vec<*const c_char> = arguments.iter().map(|argument| argument.as_ptr()).collect();

    let mut applied_volume = 80u8;
    let mut applied_mute = false;
    let mut ad_hidden = false;
    let mut next_poll = Instant::now() + Duration::from_millis(1500);
    let mut next_telemetry = Instant::now() + Duration::from_millis(500);

    let telemetry = |player: *mut c_void,
                     baseline: &Option<crate::adblock::MediaStats>,
                     watcher: &crate::adblock::AdWatcher|
     -> Telemetry {
        // SAFETY: `player` is live for the duration of the session loop.
        let time_secs = unsafe { (api.media_player_get_time)(player) } as f64 / 1000.0;
        // VLC reports its position inside the HLS window and a fixed 30 s
        // length; the end of that window is the live edge.
        let behind_live = baseline.as_ref().and_then(|stats| {
            if stats.window_secs > 0.0 && time_secs > 0.0 {
                Some((stats.window_secs - time_secs).max(0.0))
            } else {
                None
            }
        });
        Telemetry {
            behind_live,
            avsync: None,
            bitrate_kbps: None,
            ad: watcher.state().clone(),
        }
    };

    'session: loop {
        if stop.load(Ordering::SeqCst) {
            break 'session;
        }
        // SAFETY: all pointers are valid for the duration of the call.
        let instance = unsafe { (api.new)(argument_ptrs.len() as c_int, argument_ptrs.as_ptr()) };
        if instance.is_null() {
            emit(PlayerEvent::Error("VLC could not start.".to_string()));
            break 'session;
        }
        let instance = InstanceGuard {
            raw: instance,
            api: &api,
        };

        let Ok(url) = CString::new(watcher.active_variant().url.clone()) else {
            emit(PlayerEvent::Error(
                "VLC received an invalid stream URL.".to_string(),
            ));
            break 'session;
        };
        // SAFETY: instance and URL are valid; ownership of the media reference
        // is released immediately after the player is created.
        let media = unsafe { (api.media_new_location)(instance.raw, url.as_ptr()) };
        if media.is_null() {
            emit(PlayerEvent::Error(
                "VLC could not open the stream.".to_string(),
            ));
            break 'session;
        }
        let media_guard = MediaGuard {
            raw: media,
            api: &api,
        };
        let media_options = [
            ":http-user-agent=Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36".to_string(),
            ":http-referrer=https://www.twitch.tv/".to_string(),
            format!(":network-caching={caching_ms}"),
            format!(":live-caching={caching_ms}"),
        ];
        for option in &media_options {
            if let Ok(option) = CString::new(option.as_str()) {
                // SAFETY: media and option are valid C strings.
                unsafe { (api.media_add_option)(media_guard.raw, option.as_ptr()) };
            }
        }

        // SAFETY: media is a valid media descriptor.
        let player = unsafe { (api.media_player_new_from_media)(media_guard.raw) };
        if player.is_null() {
            emit(PlayerEvent::Error(
                "VLC could not create a player.".to_string(),
            ));
            break 'session;
        }
        let player = PlayerGuard {
            raw: player,
            api: &api,
        };

        // SAFETY: player and callback/hwnd pointers are valid; `sink` outlives
        // every player because it is declared outside the session loop.
        unsafe {
            if let Some(hwnd_val) = hwnd {
                (api.media_player_set_hwnd)(player.raw, hwnd_val as *mut c_void);
            } else {
                (api.video_set_callbacks)(
                    player.raw,
                    lock_cb,
                    unlock_cb,
                    display_cb,
                    sink_ptr,
                );
                (api.video_set_format_callbacks)(player.raw, format_cb, cleanup_cb);
            }
            (api.audio_set_volume)(player.raw, applied_volume as c_int);
            (api.audio_set_mute)(player.raw, (applied_mute || ad_hidden) as c_int);
        }

        // SAFETY: player is valid.
        let play_result = unsafe { (api.media_player_play)(player.raw) };
        if play_result != 0 {
            emit(PlayerEvent::Error(
                "VLC could not start playback of this stream.".to_string(),
            ));
            break 'session;
        }

        let mut last_state = -1;
        let mut sent_size = false;
        let mut reload = false;
        let mut fatal = false;

        loop {
            if stop.load(Ordering::SeqCst) {
                fatal = true;
                break;
            }
            while let Ok(command) = commands.try_recv() {
                match command {
                    // SAFETY: player is valid until the guard drops below.
                    PlayerCommand::Pause(value) => unsafe {
                        (api.media_player_set_pause)(player.raw, value as c_int);
                    },
                    PlayerCommand::Volume(value) => {
                        applied_volume = value;
                        // SAFETY: player is valid.
                        unsafe { (api.audio_set_volume)(player.raw, value as c_int) };
                    }
                    PlayerCommand::Mute(value) => {
                        applied_mute = value;
                        // SAFETY: player is valid.
                        unsafe {
                            (api.audio_set_mute)(
                                player.raw,
                                (value || ad_hidden) as c_int,
                            );
                        }
                    }
                    PlayerCommand::GoLive => {
                        reload = true;
                    }
                }
            }
            if reload {
                baseline =
                    crate::adblock::fetch_stats(&http, watcher.active_variant().url.as_str());
                emit(PlayerEvent::Status {
                    state: "buffering".to_string(),
                    detail: format!("TUNING {}", variant.label().to_uppercase()),
                });
                break;
            }

            if Instant::now() >= next_poll {
                let update = watcher.poll();
                if log_ad {
                    eprintln!(
                        "[adblock] vlc update={update:?} kind={} state={}",
                        watcher.active_kind().as_str(),
                        watcher.state().label
                    );
                }
                next_poll = Instant::now()
                    + Duration::from_millis(if watcher.state().blocking { 1000 } else { 1500 });
                // The ad-block state decides mute/hide independently of our
                // own stop/reload. A reload onto a clean stream clears it.
                ad_hidden = watcher.state().fallback;
                match update {
                    crate::adblock::AdUpdate::Reload => {
                        baseline = watcher.take_baseline();
                        emit(PlayerEvent::Status {
                            state: "buffering".to_string(),
                            detail: format!(
                                "TUNING {}",
                                watcher.active_variant().label().to_uppercase()
                            ),
                        });
                        emit(PlayerEvent::Telemetry(telemetry(
                            player.raw, &baseline, &watcher,
                        )));
                        reload = true;
                        break;
                    }
                    crate::adblock::AdUpdate::Fallback => {
                        // SAFETY: player is valid.
                        unsafe {
                            (api.audio_set_mute)(
                                player.raw,
                                (applied_mute || ad_hidden) as c_int,
                            );
                        }
                        emit(PlayerEvent::Telemetry(telemetry(
                            player.raw, &baseline, &watcher,
                        )));
                    }
                    crate::adblock::AdUpdate::None => {}
                }
            }

            // SAFETY: player is valid.
            let state = unsafe { (api.media_player_get_state)(player.raw) };

            if state != last_state {
                match state {
                    STATE_OPENING | STATE_BUFFERING => emit(PlayerEvent::Status {
                        state: "buffering".to_string(),
                        detail: format!("BUFFERING {}", variant.label().to_uppercase()),
                    }),
                    STATE_PLAYING => {
                        emit(PlayerEvent::Status {
                            state: "playing".to_string(),
                            detail: if hwnd.is_some() {
                                "LIVE (VLC D3D11)".to_string()
                            } else {
                                "LIVE".to_string()
                            },
                        });
                        // Apply control state that was set before audio/video existed.
                        // SAFETY: player is valid.
                        unsafe {
                            (api.audio_set_volume)(player.raw, applied_volume as c_int);
                            (api.audio_set_mute)(
                                player.raw,
                                (applied_mute || ad_hidden) as c_int,
                            );
                            if paused.load(Ordering::SeqCst) {
                                (api.media_player_set_pause)(player.raw, 1);
                            }
                        }
                    }
                    STATE_ENDED => {
                        emit(PlayerEvent::Error("The live stream ended.".to_string()));
                        fatal = true;
                        break;
                    }
                    STATE_ERROR => {
                        emit(PlayerEvent::Error(
                            "VLC could not decode this stream. Try another quality.".to_string(),
                        ));
                        fatal = true;
                        break;
                    }
                    _ => {}
                }
                last_state = state;
            }

            if hwnd.is_some() && !sent_size && state == STATE_PLAYING {
                let mut vw: c_uint = 0;
                let mut vh: c_uint = 0;
                let rc = unsafe { (api.video_get_size)(player.raw, 0, &mut vw, &mut vh) };
                if rc == 0 && vw > 0 && vh > 0 {
                    sent_size = true;
                    emit(PlayerEvent::VideoSize {
                        width: vw,
                        height: vh,
                    });
                }
            }

            if Instant::now() >= next_telemetry {
                next_telemetry = Instant::now() + Duration::from_secs(1);
                emit(PlayerEvent::Telemetry(telemetry(
                    player.raw, &baseline, &watcher,
                )));
            }

            std::thread::sleep(Duration::from_millis(50));
        }

        // SAFETY: player is valid; stopping joins VLC's output threads before
        // the guard releases the player or a new session reuses the sink.
        unsafe {
            (api.media_player_stop)(player.raw);
        }
        drop(player);
        drop(media_guard);
        drop(instance);

        if fatal || !reload {
            break 'session;
        }
    }
    drop(sink);
}


struct InstanceGuard<'a> {
    raw: *mut c_void,
    api: &'a VlcApi,
}

impl Drop for InstanceGuard<'_> {
    fn drop(&mut self) {
        // SAFETY: raw came from libvlc_new and is released exactly once.
        unsafe { (self.api.release)(self.raw) };
    }
}

struct MediaGuard<'a> {
    raw: *mut c_void,
    api: &'a VlcApi,
}

impl Drop for MediaGuard<'_> {
    fn drop(&mut self) {
        // SAFETY: raw came from libvlc_media_new_location.
        unsafe { (self.api.media_release)(self.raw) };
    }
}

struct PlayerGuard<'a> {
    raw: *mut c_void,
    api: &'a VlcApi,
}

impl Drop for PlayerGuard<'_> {
    fn drop(&mut self) {
        // SAFETY: raw came from libvlc_media_player_new_from_media.
        unsafe { (self.api.media_player_release)(self.raw) };
    }
}
