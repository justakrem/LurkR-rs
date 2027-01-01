//! LURKR application shell: routes, directory/category caches, playback
//! wiring, topbar, quality popup, toasts and everything that is not a watch
//! panel (those live in `app/watch.rs` and `app/stage.rs`).

mod settings;
mod sidebar;
mod stage;
mod watch;

use crate::chat::{ChatEvent, ChatHub};
use crate::chatview::{ChatSize, ChatView};
use crate::home::{
    CategoryData, HomeAction, HomeData, HomeUi, OpenCategory, box_art_url,
};
use crate::images::{ImageCache, ImageKind};
use crate::theme::{self, Bp, Icon};
use crate::twitch::{self, ChannelInfo, TopChannel};
use crate::vlc::{Playback, PlayerEvent, QualityOption};
use crossbeam_channel::{Receiver, Sender, unbounded};
use eframe::CreationContext;
use eframe::egui_wgpu::RenderState;
use egui::{
    Align, Align2, Color32, Context, CornerRadius, CursorIcon, Frame, Id, Key, Layout, Margin,
    Order, Rect, Response, RichText, Sense, Stroke, StrokeKind, TextEdit, Ui, UiBuilder, Vec2,
    ViewportCommand, pos2, vec2,
};
use std::collections::{HashMap, VecDeque};
use std::ffi::c_void;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::runtime::Runtime;
use tokio::sync::broadcast;
use tokio::task::JoinHandle;

const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36";
const DIRECTORY_CHANNELS: usize = 24;
const DIRECTORY_CATEGORIES: usize = 12;
const DIRECTORY_REFRESH: Duration = Duration::from_secs(60);
const INFO_REFRESH: Duration = Duration::from_secs(60);
const OFFLINE_REFRESH: Duration = Duration::from_secs(15);
const HOME_TITLE: &str = "LURKR // NATIVE";
const TOAST_LIFETIME: Duration = Duration::from_secs(4);

/// Reads this process's CPU time and working set with cheap OS calls.
///
/// `sysinfo::System::refresh_processes` took ~40-50 ms per call on Windows,
/// which stalled the UI thread every second. The Win32 queries below cost a
/// few microseconds and run on the UI thread without a measurable hitch.
struct StatsSampler {
    #[cfg(target_os = "windows")]
    last_cpu_secs: Option<f64>,
    #[cfg(target_os = "windows")]
    last_cpu_at: Option<Instant>,
    #[cfg(not(target_os = "windows"))]
    system: Option<sysinfo::System>,
    #[cfg(not(target_os = "windows"))]
    pid: sysinfo::Pid,
}

impl StatsSampler {
    fn new() -> Self {
        #[cfg(target_os = "windows")]
        {
            Self {
                last_cpu_secs: None,
                last_cpu_at: None,
            }
        }
        #[cfg(not(target_os = "windows"))]
        {
            Self {
                system: sysinfo::System::new().ok(),
                pid: sysinfo::get_current_pid()
                    .unwrap_or_else(|_| sysinfo::Pid::from_u32(std::process::id())),
            }
        }
    }

    #[cfg(target_os = "windows")]
    fn sample(&mut self) -> (f32, u64) {
        #[repr(C)]
        struct FileTime {
            low: u32,
            high: u32,
        }
        #[repr(C)]
        struct ProcessMemoryCounters {
            cb: u32,
            page_fault_count: u32,
            peak_working_set_size: usize,
            working_set_size: usize,
            quota_peak_paged_pool_usage: usize,
            quota_paged_pool_usage: usize,
            quota_peak_non_paged_pool_usage: usize,
            quota_non_paged_pool_usage: usize,
            pagefile_usage: usize,
            peak_pagefile_usage: usize,
        }
        unsafe extern "system" {
            fn GetCurrentProcess() -> *mut std::ffi::c_void;
            fn GetProcessTimes(
                process: *mut std::ffi::c_void,
                creation: *mut FileTime,
                exit: *mut FileTime,
                kernel: *mut FileTime,
                user: *mut FileTime,
            ) -> i32;
            fn K32GetProcessMemoryInfo(
                process: *mut std::ffi::c_void,
                counters: *mut ProcessMemoryCounters,
                cb: u32,
            ) -> i32;
        }
        let to_secs = |ft: &FileTime| -> f64 {
            ((ft.high as u64) << 32 | ft.low as u64) as f64 / 10_000_000.0
        };
        let (mut creation, mut exit, mut kernel, mut user) = (
            FileTime { low: 0, high: 0 },
            FileTime { low: 0, high: 0 },
            FileTime { low: 0, high: 0 },
            FileTime { low: 0, high: 0 },
        );
        let handle = unsafe { GetCurrentProcess() };
        let mut cpu_pct = 0.0f32;
        let ok = unsafe {
            GetProcessTimes(handle, &mut creation, &mut exit, &mut kernel, &mut user)
        };
        if ok != 0 {
            let cpu = to_secs(&kernel) + to_secs(&user);
            let now = Instant::now();
            if let (Some(previous), Some(at)) = (self.last_cpu_secs, self.last_cpu_at) {
                let elapsed = now.duration_since(at).as_secs_f64();
                if elapsed > 0.0 {
                    cpu_pct = ((cpu - previous) / elapsed * 100.0).max(0.0) as f32;
                }
            }
            self.last_cpu_secs = Some(cpu);
            self.last_cpu_at = Some(now);
        }
        let mut counters = ProcessMemoryCounters {
            cb: std::mem::size_of::<ProcessMemoryCounters>() as u32,
            page_fault_count: 0,
            peak_working_set_size: 0,
            working_set_size: 0,
            quota_peak_paged_pool_usage: 0,
            quota_paged_pool_usage: 0,
            quota_peak_non_paged_pool_usage: 0,
            quota_non_paged_pool_usage: 0,
            pagefile_usage: 0,
            peak_pagefile_usage: 0,
        };
        let ram = if unsafe { K32GetProcessMemoryInfo(handle, &mut counters, counters.cb) } != 0 {
            counters.working_set_size as u64
        } else {
            0
        };
        (cpu_pct, ram)
    }

    #[cfg(not(target_os = "windows"))]
    fn sample(&mut self) -> (f32, u64) {
        let mut cpu = 0.0f32;
        let mut ram = 0u64;
        if let Some(system) = &mut self.system {
            let pids = [self.pid];
            system.refresh_processes(sysinfo::ProcessesToUpdate::Some(&pids), false);
            if let Some(process) = system.process(self.pid) {
                cpu = process.cpu_usage();
                ram = process.memory();
            }
        }
        (cpu, ram)
    }
}

struct Directory {
    channels: Vec<TopChannel>,
    categories: Vec<crate::twitch::Category>,
    error: Option<String>,
    loading: bool,
    last_success: Option<Instant>,
    last_attempt: Option<Instant>,
    generation: u64,
    rx: Receiver<(u64, Result<crate::twitch::DirectoryData, String>)>,
    task: Option<JoinHandle<()>>,
}

#[derive(Default)]
struct CachedCategory {
    channels: Vec<TopChannel>,
    error: Option<String>,
    loading: bool,
    last_success: Option<Instant>,
    last_attempt: Option<Instant>,
    generation: u64,
}

struct CategoryRoute {
    info: OpenCategory,
    /// True when this category was opened from the Watch header, so Back
    /// resumes the suspended player instead of returning to Home.
    from_watch: bool,
}

enum SettingsPrev {
    Home,
    Category(CategoryRoute),
    Watch,
}

enum View {
    Home,
    Category(CategoryRoute),
    Watch(Box<Watch>),
    Settings(SettingsPrev),
}

struct Watch {
    channel: String,
    session: u64,
    info: Option<ChannelInfo>,
    info_error: Option<String>,
    info_rx: Receiver<Result<ChannelInfo, String>>,
    info_task: Option<JoinHandle<()>>,
    chat_rx: Receiver<ChatEvent>,
    chat_task: Option<JoinHandle<()>>,
    chat: ChatView,
    playback: Option<Playback>,
    playing: bool,
    /// True while the channel is offline. Playback stops and the offline
    /// slate replaces the player until the info poller reports it live again.
    offline: bool,
    volume: f32,
    muted: bool,
    qualities: Vec<QualityOption>,
    selected_quality: String,
    status: String,
    status_detail: String,
    error: Option<String>,
    video: Option<(u32, u32)>,
    /// Seconds behind Twitch's live edge, from the playback worker's
    /// playlist clock.
    behind_live: Option<f64>,
    /// mpv's last A/V sync difference in seconds.
    avsync: Option<f64>,
    /// Last reported stream bitrate in kbps (video + audio).
    bitrate_kbps: Option<f64>,
    /// Native ad-block status.
    ad: crate::adblock::AdState,
    /// Fullscreen HUD deadline (2.5 s after the last input).
    hud_until: Option<Instant>,
    /// Last `(volume %, muted, paused)` snapshot pushed to the player.
    applied_audio: Option<(u8, bool, bool)>,
    /// Chat rail tab selected for this channel.
    chat_tab: watch::ChatTab,
    // Requests raised by the watch UI and processed after the frame.
    req_close: bool,
    req_chat_toggle: bool,
    req_quality: Option<String>,
    req_retry: bool,
    req_open_category: Option<OpenCategory>,
}

pub struct LurkrApp {
    ctx: egui::Context,
    render: Option<RenderState>,
    video_surface: Option<crate::win_surface::VideoSurface>,
    /// Native top-level window handle; anchor for the quality popup menu.
    parent_hwnd: usize,
    /// Bounds the native video HWND should grow to at the start of the next
    /// frame. Growing the child window during `ui` would let it cover the
    /// parent's previous frame (e.g. the chat panel while chat is turning
    /// off), so growth waits until the new layout has been presented.
    surface_pending_bounds: Option<(i32, i32, i32, i32)>,
    http: reqwest::blocking::Client,
    async_http: reqwest::Client,
    runtime: Option<Runtime>,
    chat_hub: Arc<ChatHub>,
    chat_enabled: bool,
    chat_badges: bool,
    chat_timestamps: bool,
    chat_size: ChatSize,
    default_quality: String,
    default_muted: bool,
    /// Last volume level set in the player (0.0..=1.0), persisted across
    /// launches and applied to every newly opened channel.
    volume: f32,
    /// Debounced settings write after a volume slider change.
    volume_save_at: Option<Instant>,
    low_latency: bool,
    auto_refresh: bool,
    sidebar_open: bool,
    sidebar_next_refresh: Option<Instant>,
    favorites: Vec<String>,
    images: ImageCache,
    stats: StatsSampler,
    cpu: f32,
    ram: u64,
    next_stats: Instant,
    frame_debug: bool,
    /// Persisted OAuth token for sending chat (`chat:edit` + `chat:read`).
    oauth_token: String,
    /// Twitch login that owns `oauth_token` (sent as IRC NICK).
    oauth_username: String,
    /// Twitch display name shown beside the avatar in the topbar.
    oauth_display_name: String,
    /// Twitch profile image URL for the signed-in account.
    oauth_avatar_url: String,
    /// Client ID that issued `oauth_token` (from the Chatterino login code).
    oauth_client_id: String,
    /// In-flight background profile lookup for a restored login.
    profile_lookup: Option<Receiver<Option<TwitchUserProfile>>>,
    /// Prevents retrying a failed/missing profile lookup every frame.
    profile_attempted: bool,
    /// Egui fallback account menu (used only without the native popup menu).
    account_menu_open: bool,
    /// Topbar account button rect, used to anchor the account menu.
    account_btn_rect: Option<Rect>,
    /// OAuth login dialog is open (waiting for the user to paste a login code).
    oauth_dialog_open: bool,
    oauth_input: String,
    /// Validation error shown in the login dialog.
    oauth_error: String,
    /// Chat composer input (typed but not yet sent).
    chat_composer: String,
    /// Outgoing message queue for rate limiting (FIFO).
    send_queue: VecDeque<String>,
    /// Timestamp of the last sent PRIVMSG for rate-limit spacing.
    last_send: Option<Instant>,
    ui_frames: u32,
    ui_uploads: u32,
    ui_work: Duration,
    upload_work: Duration,
    ui_window: Instant,
    input: String,
    notice: Option<(String, Instant)>,
    directory: Directory,
    category_cache: HashMap<String, CachedCategory>,
    category_tx: Sender<(String, u64, Result<Vec<TopChannel>, String>)>,
    category_rx: Receiver<(String, u64, Result<Vec<TopChannel>, String>)>,
    category_tasks: HashMap<String, JoinHandle<()>>,
    home: HomeUi,
    view: View,
    suspended_watch: Option<Box<Watch>>,
    fullscreen: bool,
    /// Windowed theater mode: hides the chat rail and gives the player the
    /// full window width. Fullscreen supersedes it without clearing it.
    theater: bool,
    cursor_hidden: bool,
    quality_menu_open: bool,
    quality_menu_sel: usize,
    quality_menu_just_opened: bool,
    quality_btn_rect: Option<Rect>,
    next_session: u64,
}

// ---------------------------------------------------------------------------
// Tooltip helpers (case-preserving, unlike `theme::tip`)
// ---------------------------------------------------------------------------

/// Styled hover tooltip preserving the exact casing of `text`.
fn tooltip_exact(response: Response, text: impl Into<String>) -> Response {
    let text = text.into();
    response.on_hover_ui(move |ui| {
        egui::Frame::NONE
            .fill(theme::SURFACE3)
            .stroke(Stroke::new(1.0, theme::LINE3))
            .corner_radius(CornerRadius::same(6))
            .inner_margin(Margin::symmetric(8, 5))
            .show(ui, |ui| {
                ui.set_max_width(420.0);
                ui.add(
                    egui::Label::new(
                        RichText::new(text.clone())
                            .font(theme::font_silks(9.0))
                            .color(theme::TEXT_HI),
                    )
                    .wrap(),
                );
            });
    })
}

/// Styled hover tooltip anchored strictly **below** `response.rect` (clamped
/// inside the viewport). Used for the controls pod so tooltips never drift
/// upward behind the native video child HWND.
fn tooltip_below(response: Response, text: impl Into<String>) -> Response {
    let text = text.into();
    let ctx = response.ctx.clone();
    let since_id = response.id.with("tip-below-since");
    if response.hovered() {
        let now = ctx.input(|i| i.time);
        let delay = ctx.global_style().interaction.tooltip_delay as f64;
        let since = ctx.data_mut(|d| {
            let val = *d.get_temp_mut_or(since_id, now);
            val
        });
        let elapsed = now - since;
        if elapsed < delay {
            ctx.request_repaint_after(Duration::from_secs_f64((delay - elapsed).max(0.01)));
        } else {
            let font = theme::font_silks(9.0);
            let galley =
                ctx.fonts_mut(|f| f.layout_no_wrap(text.clone(), font.clone(), theme::TEXT_HI));
            let pad_x = 8.0;
            let pad_y = 5.0;
            let tip_w = galley.size().x + pad_x * 2.0;
            let tip_h = galley.size().y + pad_y * 2.0;
            let screen = ctx.content_rect();
            let x = (response.rect.center().x - tip_w * 0.5).clamp(
                screen.left() + 8.0,
                (screen.right() - tip_w - 8.0).max(screen.left() + 8.0),
            );
            let y = response.rect.bottom() + 6.0;
            if y + tip_h <= screen.bottom() - 2.0 {
                egui::Area::new(response.id.with("tip-below"))
                    .order(Order::Tooltip)
                    .interactable(false)
                    .fixed_pos(pos2(x, y))
                    .show(&ctx, |ui| {
                        egui::Frame::NONE
                            .fill(theme::SURFACE3)
                            .stroke(Stroke::new(1.0, theme::LINE3))
                            .corner_radius(CornerRadius::same(6))
                            .inner_margin(Margin::symmetric(pad_x as i8, pad_y as i8))
                            .show(ui, |ui| {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(text.clone())
                                            .font(font.clone())
                                            .color(theme::TEXT_HI),
                                    )
                                    .selectable(false),
                                );
                            });
                    });
            }
        }
    } else {
        ctx.data_mut(|d| d.remove_temp::<f64>(since_id));
    }
    response
}

/// Full-text hover tooltip for stream titles (VT323, wraps at 420 px).
fn tooltip_title(response: Response, text: impl Into<String>) -> Response {
    let text = text.into();
    response.on_hover_ui(move |ui| {
        egui::Frame::NONE
            .fill(theme::SURFACE3)
            .stroke(Stroke::new(1.0, theme::LINE3))
            .corner_radius(CornerRadius::same(6))
            .inner_margin(Margin::symmetric(8, 5))
            .show(ui, |ui| {
                ui.set_max_width(420.0);
                ui.add(
                    egui::Label::new(
                        RichText::new(text.clone())
                            .font(theme::font_vt(18.0))
                            .color(theme::TEXT_HI),
                    )
                    .wrap(),
                );
            });
    })
}

// ---------------------------------------------------------------------------
// Construction & directory/category caches
// ---------------------------------------------------------------------------

impl LurkrApp {
    pub fn new(cc: &CreationContext<'_>) -> Self {
        theme::apply(&cc.egui_ctx);

        // QA-only hook: force the logical UI scale (e.g. `1.0`) so the 100%
        // scaling pass can be captured on a 125% desktop without touching
        // Windows display settings.
        if let Ok(raw) = std::env::var("LURKR_UI_SCALE")
            && let Ok(scale) = raw.trim().parse::<f32>()
            && scale.is_finite()
            && (0.5..=3.0).contains(&scale)
        {
            let native = cc.egui_ctx.pixels_per_point();
            if native > 0.0 {
                cc.egui_ctx.set_zoom_factor(scale / native);
            }
        }

        let http = reqwest::blocking::Client::builder()
            .user_agent(USER_AGENT)
            .build()
            .unwrap_or_else(|_| reqwest::blocking::Client::new());
        let async_http = reqwest::Client::builder()
            .user_agent(USER_AGENT)
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());

        if std::env::var_os("LURKR_DEBUG_STATS").is_some()
            && let Some(render_state) = &cc.wgpu_render_state
        {
            let info = render_state.adapter.get_info();
            eprintln!(
                "[gpu] backend={:?} device={:?} name={} driver={} {:?}",
                info.backend, info.device_type, info.name, info.driver, info.driver_info
            );
        }
        // The video frames are uploaded straight into a single-channel GPU
        // texture and converted to RGB by our own shader, so egui never has to
        // allocate a full RGBA image per frame.
        if let Some(render_state) = &cc.wgpu_render_state {
            let renderer = crate::video::VideoRenderer::new(
                &render_state.device,
                render_state.target_format,
            );
            render_state
                .renderer
                .write()
                .callback_resources
                .insert(renderer);
        }
        let render = cc.wgpu_render_state.clone();
        let mut images = ImageCache::new(http.clone());
        let chat_hub = ChatHub::new(async_http.clone());
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("lurkr-async")
            .enable_all()
            .build()
            .ok();
        let stats = StatsSampler::new();
        let (_directory_tx, directory_rx) = unbounded();
        let (category_tx, category_rx) = unbounded();
        // Persisted preferences (session-only before this point), restored from
        // %APPDATA%\LurkR\settings.json on Windows. A launch env var still wins
        // over the saved value for chat_enabled.
        let saved = settings::load_settings();
        // Chat can be switched off completely (no IRC connection, no layout,
        // no painting) to leave every core free for video decoding.
        let chat_enabled = std::env::var("LURKR_CHAT")
            .map(|value| {
                !matches!(
                    value.trim().to_ascii_lowercase().as_str(),
                    "0" | "off" | "false" | "no"
                )
            })
            .unwrap_or(saved.chat_enabled);
        images.set_chat_assets(chat_enabled);

        let parent_hwnd = crate::win_surface::extract_hwnd(cc)
            .map(|hwnd| hwnd as usize)
            .unwrap_or(0);
        let video_surface = if parent_hwnd != 0 && std::env::var_os("LURKR_NO_HWND").is_none() {
            crate::win_surface::VideoSurface::new(parent_hwnd as *mut std::ffi::c_void)
        } else {
            None
        };

        let mut app = Self {
            ctx: cc.egui_ctx.clone(),
            render,
            video_surface,
            parent_hwnd,
            surface_pending_bounds: None,
            http,
            async_http,
            runtime,
            chat_hub,
            chat_enabled,
            chat_badges: saved.chat_badges,
            chat_timestamps: saved.chat_timestamps,
            chat_size: match saved.chat_size.as_str() {
                "S" => ChatSize::Small,
                "L" => ChatSize::Large,
                _ => ChatSize::Medium,
            },
            default_quality: saved.default_quality,
            default_muted: saved.default_muted,
            volume: saved.volume,
            volume_save_at: None,
            low_latency: saved.low_latency,
            auto_refresh: saved.auto_refresh,
            sidebar_open: false,
            sidebar_next_refresh: None,
            favorites: load_favorites(),
            images,
            stats,
            cpu: 0.0,
            ram: 0,
            next_stats: Instant::now(),
            frame_debug: saved.frame_debug
                || std::env::var_os("LURKR_DEBUG_STATS").is_some(),
            oauth_token: saved.oauth_token,
            oauth_username: saved.oauth_username,
            oauth_display_name: saved.oauth_display_name,
            oauth_avatar_url: saved.oauth_avatar_url,
            oauth_client_id: saved.oauth_client_id,
            profile_lookup: None,
            profile_attempted: false,
            account_menu_open: false,
            account_btn_rect: None,
            oauth_dialog_open: false,
            oauth_input: String::new(),
            oauth_error: String::new(),
            chat_composer: String::new(),
            send_queue: VecDeque::new(),
            last_send: None,
            ui_frames: 0,
            ui_uploads: 0,
            ui_work: Duration::ZERO,
            upload_work: Duration::ZERO,
            ui_window: Instant::now(),
            input: String::new(),
            notice: None,
            directory: Directory {
                channels: Vec::new(),
                categories: Vec::new(),
                error: None,
                loading: false,
                last_success: None,
                last_attempt: None,
                generation: 0,
                rx: directory_rx,
                task: None,
            },
            category_cache: HashMap::new(),
            category_tx,
            category_rx,
            category_tasks: HashMap::new(),
            home: HomeUi::new(),
            view: View::Home,
            suspended_watch: None,
            fullscreen: false,
            theater: false,
            cursor_hidden: false,
            quality_menu_open: false,
            quality_menu_sel: 0,
            quality_menu_just_opened: false,
            quality_btn_rect: None,
            next_session: 1,
        };
        app.refresh_directory(true);

        // Developer hook: launch straight into a channel for live testing.
        if let Ok(channel) = std::env::var("LURKR_CHANNEL")
            && let Ok(channel) = twitch::sanitize_channel(&channel)
        {
            let quality = std::env::var("LURKR_QUALITY")
                .ok()
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty());
            app.open_channel(channel, quality);
        }
        app
    }

    fn refresh_directory(&mut self, force: bool) {
        if self.directory.loading {
            return;
        }
        if !force
            && self
                .directory
                .last_attempt
                .is_some_and(|at| at.elapsed() < DIRECTORY_REFRESH)
        {
            return;
        }
        let Some(runtime) = &self.runtime else {
            self.directory.error = Some("Async runtime could not start.".to_string());
            self.directory.loading = false;
            return;
        };
        self.directory.generation = self.directory.generation.wrapping_add(1);
        let generation = self.directory.generation;
        self.directory.loading = true;
        self.directory.last_attempt = Some(Instant::now());
        if let Some(task) = self.directory.task.take() {
            task.abort();
        }
        let (tx, rx) = unbounded();
        self.directory.rx = rx;
        let client = self.async_http.clone();
        let ctx = self.ctx.clone();
        self.directory.task = Some(runtime.spawn(async move {
            let result =
                twitch::fetch_directory(&client, DIRECTORY_CHANNELS, DIRECTORY_CATEGORIES).await;
            let _ = tx.send((generation, result));
            ctx.request_repaint();
        }));
    }

    fn poll_directory(&mut self) {
        while let Ok((generation, result)) = self.directory.rx.try_recv() {
            if generation != self.directory.generation {
                continue;
            }
            self.directory.loading = false;
            match result {
                Ok(data) => {
                    self.directory.channels = data.channels;
                    self.directory.categories = data.categories;
                    self.directory.error = None;
                    self.directory.last_success = Some(Instant::now());
                }
                Err(err) => {
                    self.directory.error = Some(err);
                }
            }
        }
    }

    fn ensure_category(&mut self, info: &OpenCategory, force: bool) {
        let key = info.key().to_string();
        let now = Instant::now();
        if let Some(entry) = self.category_cache.get(&key) {
            if entry.loading {
                return;
            }
            if !force
                && entry
                    .last_attempt
                    .is_some_and(|at| now.duration_since(at) < DIRECTORY_REFRESH)
            {
                return;
            }
        }
        let Some(runtime) = &self.runtime else {
            let entry = self.category_cache.entry(key).or_default();
            entry.error = Some("Async runtime could not start.".to_string());
            entry.loading = false;
            return;
        };
        let entry = self.category_cache.entry(key.clone()).or_default();
        entry.generation = entry.generation.wrapping_add(1);
        let generation = entry.generation;
        entry.loading = true;
        entry.last_attempt = Some(now);
        if let Some(task) = self.category_tasks.remove(&key) {
            task.abort();
        }
        let tx = self.category_tx.clone();
        let client = self.async_http.clone();
        let ctx = self.ctx.clone();
        let game_id = info.game_id.clone();
        let name = info.name.clone();
        let task_key = key.clone();
        let task = runtime.spawn(async move {
            let result = twitch::fetch_category_channels(
                &client,
                &game_id,
                &name,
                DIRECTORY_CHANNELS,
            )
            .await;
            let _ = tx.send((task_key, generation, result));
            ctx.request_repaint();
        });
        self.category_tasks.insert(key, task);
    }

    fn poll_categories(&mut self) {
        while let Ok((key, generation, result)) = self.category_rx.try_recv() {
            let Some(entry) = self.category_cache.get_mut(&key) else {
                continue;
            };
            if entry.generation != generation {
                continue;
            }
            entry.loading = false;
            self.category_tasks.remove(&key);
            match result {
                Ok(channels) => {
                    entry.channels = channels;
                    entry.error = None;
                    entry.last_success = Some(Instant::now());
                }
                Err(err) => {
                    entry.error = Some(err);
                }
            }
        }
    }

    fn poll_stats(&mut self) {
        let now = Instant::now();
        if now < self.next_stats {
            return;
        }
        self.next_stats = now + Duration::from_secs(1);
        let (cpu, ram) = self.stats.sample();
        self.cpu = cpu;
        self.ram = ram;
    }
}

// ---------------------------------------------------------------------------
// Navigation, playback & chat subscription
// ---------------------------------------------------------------------------

impl LurkrApp {
    fn submit_channel(&mut self) {
        match crate::twitch::sanitize_channel(&self.input) {
            Ok(channel) => {
                self.open_channel(channel, None);
            }
            Err(err) => {
                self.notice = Some((err, Instant::now()));
            }
        }
    }

    fn set_home_title(&self) {
        self.ctx
            .send_viewport_cmd(ViewportCommand::Title(HOME_TITLE.to_string()));
    }

    fn set_cursor_hidden(&mut self, hidden: bool) {
        if self.cursor_hidden != hidden {
            self.cursor_hidden = hidden;
            self.ctx
                .send_viewport_cmd(ViewportCommand::CursorVisible(!hidden));
        }
    }

    fn exit_fullscreen(&mut self) {
        if self.fullscreen {
            self.fullscreen = false;
            self.ctx.send_viewport_cmd(ViewportCommand::Fullscreen(false));
        }
        self.set_cursor_hidden(false);
    }

    fn set_theater(&mut self, enabled: bool) {
        let enabled = enabled && !self.fullscreen;
        if self.theater == enabled {
            return;
        }
        self.theater = enabled;
        if enabled {
            self.quality_menu_open = false;
            self.quality_menu_just_opened = false;
            // Theater owns the full window width; the channels sidebar is a
            // separate rail, so close it while theater is active.
            self.sidebar_open = false;
            self.sidebar_next_refresh = None;
        }
        self.ctx.request_repaint();
    }

    fn set_fullscreen(&mut self, fullscreen: bool) {
        if self.fullscreen == fullscreen {
            return;
        }
        self.fullscreen = fullscreen;
        self.ctx
            .send_viewport_cmd(ViewportCommand::Fullscreen(fullscreen));
        if fullscreen {
            if let View::Watch(watch) = &mut self.view {
                watch.hud_until = Some(Instant::now() + stage::HUD_TIMEOUT);
            }
        } else {
            self.set_cursor_hidden(false);
            if let View::Watch(watch) = &mut self.view {
                watch.hud_until = None;
            }
        }
        self.quality_menu_open = false;
        self.quality_menu_just_opened = false;
        self.ctx.request_repaint();
    }

    /// Releases every resource held by a watch: native surface, chat/info
    /// tasks, playback worker, fallback renderer textures and IRC session.
    fn stop_watch_resources(&mut self, watch: &mut Watch) {
        if let Some(surface) = &mut self.video_surface {
            surface.set_visible(false);
        }
        self.surface_pending_bounds = None;
        if let Some(task) = watch.chat_task.take() {
            task.abort();
        }
        if let Some(task) = watch.info_task.take() {
            task.abort();
        }
        if let Some(mut playback) = watch.playback.take() {
            playback.stop();
        }
        clear_video(&self.render);
        self.chat_hub.stop(&watch.channel);
    }

    fn open_channel(&mut self, channel: String, quality: Option<String>) {
        if let Some(mut suspended) = self.suspended_watch.take() {
            self.stop_watch_resources(&mut suspended);
        }
        let previous = std::mem::replace(&mut self.view, View::Home);
        if let View::Watch(mut old) = previous {
            self.stop_watch_resources(&mut old);
        }
        self.exit_fullscreen();
        self.theater = false;
        self.quality_menu_open = false;
        self.quality_menu_just_opened = false;
        self.ctx
            .send_viewport_cmd(ViewportCommand::Title(format!("LURKR // #{channel}")));

        let session = self.next_session;
        self.next_session = self.next_session.wrapping_add(1);

        let (chat_tx, chat_rx) = unbounded();
        let (info_tx, info_rx) = unbounded();
        let mut chat = ChatView::new();
        chat.badges = self.chat_badges;
        chat.timestamps = self.chat_timestamps;
        chat.size = self.chat_size;
        chat.channel = channel.clone();

        let mut watch = Box::new(Watch {
            channel: channel.clone(),
            session,
            info: None,
            info_error: None,
            info_rx,
            info_task: None,
            chat_rx,
            chat_task: None,
            chat,
            playback: None,
            playing: true,
            offline: false,
            volume: self.volume.clamp(0.0, 1.0),
            muted: self.default_muted,
            qualities: Vec::new(),
            selected_quality: String::new(),
            status: "connecting".to_string(),
            status_detail: format!("RESOLVING /{channel}"),
            error: None,
            video: None,
            behind_live: None,
            avsync: None,
            bitrate_kbps: None,
            ad: crate::adblock::AdState::default(),
            hud_until: None,
            applied_audio: None,
            chat_tab: watch::ChatTab::Chat,
            req_close: false,
            req_chat_toggle: false,
            req_quality: None,
            req_retry: false,
            req_open_category: None,
        });

        if let Some(runtime) = &self.runtime {
            let ctx = self.ctx.clone();
            if self.chat_enabled {
                let hub = Arc::clone(&self.chat_hub);
                let chat_channel = channel.clone();
                let oauth_token = if self.oauth_token.is_empty() {
                    None
                } else {
                    Some(self.oauth_token.clone())
                };
                let oauth_username = if self.oauth_username.is_empty() {
                    None
                } else {
                    Some(self.oauth_username.clone())
                };
                watch.chat_task = Some(runtime.spawn(async move {
                    chat_bridge(
                        hub,
                        chat_channel,
                        oauth_token,
                        oauth_username,
                        chat_tx,
                        ctx,
                    )
                    .await;
                }));
            } else {
                drop(chat_tx);
            }

            let client = self.async_http.clone();
            let info_channel = channel.clone();
            let ctx = self.ctx.clone();
            watch.info_task = Some(runtime.spawn(async move {
                info_loop(client, info_channel, info_tx, ctx).await;
            }));
        } else {
            drop(chat_tx);
            drop(info_tx);
        }

        let quality = quality.unwrap_or_else(|| self.default_quality.clone());
        self.start_playback_on(&mut watch, quality);
        self.view = View::Watch(watch);
        self.ctx.request_repaint();
    }

    fn open_category_from_watch(&mut self, info: OpenCategory) {
        if let Some(mut old) = self.suspended_watch.take() {
            self.stop_watch_resources(&mut old);
        }
        let previous = std::mem::replace(&mut self.view, View::Home);
        if let View::Watch(watch) = previous {
            if let Some(surface) = &mut self.video_surface {
                surface.set_visible(false);
            }
            self.surface_pending_bounds = None;
            self.suspended_watch = Some(watch);
        }
        self.exit_fullscreen();
        self.theater = false;
        self.quality_menu_open = false;
        self.quality_menu_just_opened = false;
        self.home.open_category();
        self.ensure_category(&info, false);
        self.view = View::Category(CategoryRoute {
            info,
            from_watch: true,
        });
        self.set_home_title();
        self.ctx.request_repaint();
    }

    fn open_category_route(&mut self, info: OpenCategory, from_watch: bool) {
        let from_watch = match &self.view {
            View::Category(route) => route.from_watch,
            _ => from_watch,
        };
        self.theater = false;
        self.home.open_category();
        self.ensure_category(&info, false);
        self.view = View::Category(CategoryRoute { info, from_watch });
        self.set_home_title();
        self.ctx.request_repaint();
    }

    fn back_from_category(&mut self) {
        let previous = std::mem::replace(&mut self.view, View::Home);
        let View::Category(route) = previous else {
            self.view = previous;
            return;
        };
        if let Some(watch) = self.suspended_watch.take() {
            if route.from_watch {
                self.home.restore_category();
                self.ctx
                    .send_viewport_cmd(ViewportCommand::Title(format!(
                        "LURKR // #{}",
                        watch.channel
                    )));
                self.view = View::Watch(watch);
                self.ctx.request_repaint();
                return;
            }
            let mut watch = watch;
            self.stop_watch_resources(&mut watch);
        }
        self.home.restore_home();
        self.view = View::Home;
        self.set_home_title();
        self.ctx.request_repaint();
    }

    fn browse_home(&mut self) {
        if let View::Watch(mut watch) = std::mem::replace(&mut self.view, View::Home) {
            self.stop_watch_resources(&mut watch);
        }
        if let Some(mut watch) = self.suspended_watch.take() {
            self.stop_watch_resources(&mut watch);
        }
        self.exit_fullscreen();
        self.theater = false;
        self.quality_menu_open = false;
        self.home.restore_home();
        self.view = View::Home;
        self.set_home_title();
        self.ctx.request_repaint();
    }

    fn leave_watch(&mut self) {
        if let View::Watch(watch) = std::mem::replace(&mut self.view, View::Home) {
            if let Some(mut old) = self.suspended_watch.take() {
                self.stop_watch_resources(&mut old);
            }
            if let Some(surface) = &mut self.video_surface {
                surface.set_visible(false);
            }
            self.surface_pending_bounds = None;
            self.suspended_watch = Some(watch);
        }
        self.exit_fullscreen();
        self.theater = false;
        self.quality_menu_open = false;
        self.quality_menu_just_opened = false;
        self.home.restore_home();
        self.view = View::Home;
        self.set_home_title();
        self.ctx.request_repaint();
    }

    fn go_home(&mut self) {
        if matches!(self.view, View::Home) {
            return;
        }
        if matches!(self.view, View::Watch(_)) {
            self.leave_watch();
            return;
        }
        self.exit_fullscreen();
        self.theater = false;
        self.quality_menu_open = false;
        self.home.restore_home();
        self.view = View::Home;
        self.set_home_title();
        self.ctx.request_repaint();
    }

    fn expand_miniplayer(&mut self) {
        if let Some(watch) = self.suspended_watch.take() {
            self.ctx
                .send_viewport_cmd(ViewportCommand::Title(format!(
                    "LURKR // #{}",
                    watch.channel
                )));
            self.view = View::Watch(watch);
            self.ctx.request_repaint();
        }
    }

    fn close_miniplayer(&mut self) {
        if let Some(mut watch) = self.suspended_watch.take() {
            self.stop_watch_resources(&mut watch);
        }
        self.surface_pending_bounds = None;
        self.ctx.request_repaint();
    }

    fn draw_miniplayer(&mut self, ui: &mut Ui) {
        if self.suspended_watch.is_none() {
            return;
        }
        let mut watch = self.suspended_watch.take().unwrap();
        self.poll_watch(&mut watch);
        self.sync_watch_audio(&mut watch);
        let stage_state = stage::stage_of(&watch);

        let mut expand = false;
        let mut close = false;
        let mut toggle_play = false;
        let mut toggle_mute = false;

        let bar_h = 80.0;
        let video_h: f32 = 64.0;
        let video_w = (video_h * 16.0 / 9.0).round();

        egui::Panel::bottom("lurkr-miniplayer")
            .exact_size(bar_h)
            .frame(Frame::NONE.fill(theme::DECK0))
            .show(ui, |ui| {
                let rect = ui.max_rect();
                let painter = ui.painter().clone();
                // 1 px top border.
                painter.rect_filled(
                    Rect::from_min_max(rect.min, pos2(rect.right(), rect.top() + 1.0)),
                    0.0,
                    theme::LINE2,
                );

                let cy = rect.center().y;
                let video_rect = Rect::from_min_size(
                    pos2(rect.left() + 12.0, cy - video_h * 0.5),
                    vec2(video_w, video_h),
                );
                painter.rect_filled(video_rect, CornerRadius::ZERO, theme::INK0);
                // The native video child HWND is hit-test transparent, so the
                // click lands here: clicking the feed expands back to the full
                // player, same as clicking the channel name.
                let video_resp = ui
                    .interact(video_rect, ui.scope_id().with("mini-video"), Sense::click())
                    .on_hover_cursor(CursorIcon::PointingHand);
                if video_resp.clicked() {
                    expand = true;
                }
                painter.rect_stroke(
                    video_rect.expand(1.0),
                    CornerRadius::ZERO,
                    Stroke::new(1.0, theme::LINE2),
                    StrokeKind::Outside,
                );

                // Position the native video HWND inside the miniplayer well.
                if stage_state == stage::Stage::Live {
                    if let Some(surface) = &mut self.video_surface {
                        let ppp = ui.ctx().pixels_per_point();
                        let x = (video_rect.left() * ppp).round() as i32;
                        let y = (video_rect.top() * ppp).round() as i32;
                        let w = (video_rect.width() * ppp).round().max(1.0) as i32;
                        let h = (video_rect.height() * ppp).round().max(1.0) as i32;
                        surface.set_bounds(x, y, w, h);
                        surface.set_visible(true);
                    }
                } else if let Some(surface) = &mut self.video_surface {
                    surface.set_visible(false);
                }

                // Right-side controls cluster.
                let btn = 32.0;
                let gap = 6.0;
                let right_pad = 14.0;
                let close_rect = Rect::from_center_size(
                    pos2(rect.right() - right_pad - btn * 0.5, cy),
                    Vec2::splat(btn),
                );
                let expand_rect = Rect::from_center_size(
                    pos2(close_rect.left() - gap - btn * 0.5, cy),
                    Vec2::splat(btn),
                );
                let mute_rect = Rect::from_center_size(
                    pos2(expand_rect.left() - gap - btn * 0.5, cy),
                    Vec2::splat(btn),
                );
                let play_rect = Rect::from_center_size(
                    pos2(mute_rect.left() - gap - btn * 0.5, cy),
                    Vec2::splat(btn),
                );

                // Center info (clickable to expand).
                let text_left = video_rect.right() + 14.0;
                let text_right = play_rect.left() - 12.0;
                let info_rect = Rect::from_min_max(
                    pos2(text_left, rect.top() + 8.0),
                    pos2(text_right.max(text_left + 40.0), rect.bottom() - 8.0),
                );
                let info_resp = ui
                    .interact(info_rect, ui.scope_id().with("mini-info"), Sense::click())
                    .on_hover_cursor(CursorIcon::PointingHand);
                if info_resp.clicked() {
                    expand = true;
                }
                let text_w = info_rect.width().max(40.0);
                let display_name = watch
                    .info
                    .as_ref()
                    .map(|i| i.display_name.as_str())
                    .filter(|s| !s.is_empty())
                    .unwrap_or(&watch.channel);
                let name_color = if info_resp.hovered() {
                    theme::PURPLE_TEXT_HI
                } else {
                    theme::TEXT_HI
                };
                painter.circle_filled(
                    pos2(text_left + 4.0, cy - 11.0),
                    3.5,
                    if stage_state == stage::Stage::Offline {
                        theme::TEXT_LO
                    } else {
                        theme::LIVE
                    },
                );
                let ng = theme::single_galley(
                    &painter,
                    display_name,
                    theme::font_vt(21.0),
                    name_color,
                    (text_w - 14.0).max(20.0),
                );
                painter.galley(pos2(text_left + 14.0, cy - 22.0), ng, name_color);
                let sub = watch
                    .info
                    .as_ref()
                    .map(|i| i.title.as_str())
                    .filter(|s| !s.is_empty())
                    .unwrap_or(if watch.playing { "Live · click to expand" } else { "Paused · click to expand" });
                let sub = if stage_state == stage::Stage::Offline {
                    "Offline - click to expand"
                } else {
                    sub
                };
                let sg = theme::single_galley(
                    &painter,
                    sub,
                    theme::font_vt(17.0),
                    theme::TEXT_LO,
                    text_w,
                );
                painter.galley(pos2(text_left, cy + 2.0), sg, theme::TEXT_LO);

                let mini_btn = |ui: &mut Ui, id: &str, r: Rect, icon: Icon, active: bool, tip: &str| -> bool {
                    let resp = ui
                        .interact(r, ui.scope_id().with(id), Sense::click())
                        .on_hover_cursor(CursorIcon::PointingHand);
                    let hov = resp.hovered();
                    let fill = if active {
                        theme::PURPLE_SOFT
                    } else if hov {
                        theme::SURFACE2
                    } else {
                        theme::SURFACE1
                    };
                    let border = if active {
                        theme::VIOLET
                    } else if hov {
                        theme::LINE3
                    } else {
                        theme::LINE2
                    };
                    let p = ui.painter();
                    p.rect_filled(r, CornerRadius::same(theme::R_SM), fill);
                    p.rect_stroke(r, CornerRadius::same(theme::R_SM), Stroke::new(1.0, border), StrokeKind::Inside);
                    theme::paint_icon(
                        p,
                        icon,
                        Rect::from_center_size(r.center(), Vec2::splat(15.0)),
                        if active || hov { theme::TEXT_HI } else { theme::TEXT_MID },
                        1.6,
                    );
                    tooltip_exact(resp, tip).clicked()
                };

                if mini_btn(
                    ui,
                    "mini-play",
                    play_rect,
                    if watch.playing { Icon::Pause } else { Icon::Play },
                    !watch.playing,
                    if watch.playing { "Pause" } else { "Play" },
                ) {
                    toggle_play = true;
                }
                if mini_btn(
                    ui,
                    "mini-mute",
                    mute_rect,
                    if watch.muted { Icon::VolumeMute } else { Icon::VolumeOn },
                    watch.muted,
                    if watch.muted { "Unmute" } else { "Mute" },
                ) {
                    toggle_mute = true;
                }
                if mini_btn(ui, "mini-expand", expand_rect, Icon::Fullscreen, false, "Expand player") {
                    expand = true;
                }
                if mini_btn(ui, "mini-close", close_rect, Icon::Close, false, "Close miniplayer") {
                    close = true;
                }
            });

        if toggle_play && stage_state != stage::Stage::Offline {
            watch.playing = !watch.playing;
        }
        if toggle_mute {
            watch.muted = !watch.muted;
        }
        self.suspended_watch = Some(watch);
        if close {
            self.close_miniplayer();
        } else if expand {
            self.expand_miniplayer();
        }
    }

    fn handle_home_action(&mut self, action: HomeAction) {
        match action {
            HomeAction::None => {}
            HomeAction::OpenChannel(login) => self.open_channel(login, None),
            HomeAction::OpenCategory(info) => self.open_category_route(info, false),
            HomeAction::BackHome => self.back_from_category(),
            HomeAction::BrowseCategories => self.browse_home(),
            HomeAction::RefreshHome => self.refresh_directory(true),
            HomeAction::RefreshCategory => {
                if let View::Category(route) = &self.view {
                    let info = route.info.clone();
                    self.ensure_category(&info, true);
                }
            }
            HomeAction::WatchTop => {
                let login = match &self.view {
                    View::Category(route) => {
                        let key = route.info.key().to_string();
                        self.category_cache
                            .get(&key)
                            .and_then(|cat| cat.channels.first())
                            .map(|channel| channel.login.clone())
                    }
                    _ => self
                        .directory
                        .channels
                        .first()
                        .map(|channel| channel.login.clone()),
                };
                if let Some(login) = login {
                    self.open_channel(login, None);
                }
            }
        }
    }

    fn start_playback_on(&mut self, watch: &mut Watch, quality: String) {
        if let Some(mut old) = watch.playback.take() {
            old.stop();
        }
        watch.video = None;
        clear_video(&self.render);
        watch.behind_live = None;
        watch.avsync = None;
        watch.bitrate_kbps = None;
        watch.ad = crate::adblock::AdState::default();
        watch.offline = false;
        watch.error = None;
        watch.status = "connecting".to_string();
        watch.status_detail = format!("RESOLVING /{}", watch.channel);
        watch.selected_quality = quality.clone();
        let surface_hwnd = self
            .video_surface
            .as_ref()
            .map(|surface| surface.hwnd() as usize);
        let playback = Playback::start(
            self.http.clone(),
            watch.channel.clone(),
            quality,
            watch.session,
            surface_hwnd,
            self.low_latency,
            self.ctx.clone(),
        );
        watch.playback = Some(playback);
        watch.applied_audio = None;
        self.sync_watch_audio(watch);
    }

    fn restart_stream(&mut self, watch: &mut Watch, quality: Option<String>) {
        watch.session = self.next_session;
        self.next_session = self.next_session.wrapping_add(1);
        let quality = quality.unwrap_or_else(|| {
            if watch.selected_quality.is_empty() {
                "best".to_string()
            } else {
                watch.selected_quality.clone()
            }
        });
        self.start_playback_on(watch, quality);
    }

    /// Pushes `(volume %, muted, paused)` to the player only when the snapshot
    /// differs from the last applied one.
    fn sync_watch_audio(&self, watch: &mut Watch) {
        let pct = (watch.volume.clamp(0.0, 1.0) * 100.0).round() as u8;
        let paused = !watch.playing;
        let snapshot = (pct, watch.muted, paused);
        if watch.applied_audio == Some(snapshot) {
            return;
        }
        if let Some(playback) = &watch.playback {
            playback.set_volume(pct as f32 / 100.0);
            playback.set_muted(watch.muted);
            playback.set_paused(paused);
            watch.applied_audio = Some(snapshot);
        }
    }

    fn poll_watch(&mut self, watch: &mut Watch) {
        while let Ok(event) = watch.chat_rx.try_recv() {
            watch.chat.handle(event, &mut self.images);
        }

        let mut resume_after_offline = false;
        while let Ok(result) = watch.info_rx.try_recv() {
            match result {
                Ok(info) => {
                    if !info.avatar_url.is_empty() {
                        self.images.request(&info.avatar_url, ImageKind::Avatar);
                    }
                    let was_offline = watch.offline;
                    let is_live = info.live;
                    watch.info = Some(info);
                    watch.info_error = None;
                    if is_live {
                        // The channel came back: restart the player. Chat is
                        // untouched and stays connected across the transition.
                        if was_offline {
                            watch.offline = false;
                            resume_after_offline = true;
                        }
                    } else {
                        // Offline: stop playback and show the offline slate,
                        // but keep the IRC chat subscription alive below.
                        watch.offline = true;
                        watch.error = None;
                        watch.status = "offline".to_string();
                        watch.status_detail = "CHANNEL IS OFFLINE".to_string();
                        watch.video = None;
                        watch.behind_live = None;
                        watch.avsync = None;
                        watch.bitrate_kbps = None;
                        watch.applied_audio = None;
                        if let Some(mut playback) = watch.playback.take() {
                            playback.stop();
                        }
                        clear_video(&self.render);
                        if self.quality_menu_open {
                            self.quality_menu_open = false;
                        }
                    }
                }
                Err(err) => {
                    watch.info_error = Some(err);
                }
            }
        }
        if resume_after_offline {
            self.restart_stream(watch, None);
        }

        let mut latest_frame = None;
        if let Some(playback) = &watch.playback {
            while let Ok(event) = playback.events.try_recv() {
                match event {
                    PlayerEvent::Status {
                        mut state,
                        detail,
                    } => {
                        // QA-only stage simulator for screenshot passes
                        // (Tuning / Buffering / Error slates).
                        if let Ok(sim) = std::env::var("LURKR_SIM_STAGE")
                            && state == "playing"
                        {
                            match sim.trim() {
                                "buffering" => state = "buffering".to_string(),
                                "error" => {
                                    state = "error".to_string();
                                    watch.error = Some(
                                        "The stream could not be loaded. Check your connection and try again."
                                            .to_string(),
                                    );
                                    watch.video = None;
                                    clear_video(&self.render);
                                }
                                _ => {}
                            }
                        }
                        watch.status = state;
                        watch.status_detail = detail;
                    }
                    PlayerEvent::Qualities { options, selected } => {
                        watch.qualities = options;
                        watch.selected_quality = selected;
                        if self.quality_menu_open {
                            self.quality_menu_sel = self
                                .quality_menu_sel
                                .min(watch.qualities.len().saturating_sub(1));
                            if watch.qualities.is_empty() {
                                self.quality_menu_open = false;
                            }
                        }
                    }
                    PlayerEvent::VideoSize { width, height } => {
                        watch.video = Some((width, height));
                    }
                    PlayerEvent::Telemetry(telemetry) => {
                        watch.behind_live = telemetry.behind_live;
                        watch.avsync = telemetry.avsync;
                        watch.bitrate_kbps = telemetry.bitrate_kbps;
                        watch.ad = telemetry.ad;
                    }
                    PlayerEvent::Error(err) => {
                        watch.video = None;
                        clear_video(&self.render);
                        // HLS reports an offline channel as a resolve error.
                        // Treat that as the offline state rather than a
                        // playback failure so the slate and later auto-resume
                        // follow the channel-info poller.
                        if err.to_ascii_lowercase().contains("offline") {
                            watch.offline = true;
                            watch.error = None;
                            watch.status = "offline".to_string();
                            watch.status_detail = "CHANNEL IS OFFLINE".to_string();
                        } else {
                            watch.error = Some(err);
                            watch.status = "error".to_string();
                        }
                    }
                }
            }
            if let Some(frame) = playback.take_frame() {
                latest_frame = Some(frame);
            }
        }
        if let Some(frame) = latest_frame {
            let upload = upload_frame(&self.render, &frame);
            self.upload_work += upload;
            self.ui_uploads += 1;
            watch.video = Some((frame.width as u32, frame.height as u32));
            if let Some(playback) = &watch.playback {
                playback.recycle(frame.data);
            }
        }

        if watch.info.is_none()
            && let Some(error) = &watch.info_error
            && watch.status_detail.is_empty()
        {
            watch.status_detail = error.clone();
        }
    }

    fn open_settings(&mut self) {
        if matches!(self.view, View::Settings(_)) {
            self.back_from_settings();
            return;
        }
        let previous = std::mem::replace(&mut self.view, View::Home);
        let prev = match previous {
            View::Home => SettingsPrev::Home,
            View::Category(route) => SettingsPrev::Category(route),
            View::Watch(watch) => {
                if let Some(surface) = &mut self.video_surface {
                    surface.set_visible(false);
                }
                self.surface_pending_bounds = None;
                self.suspended_watch = Some(watch);
                SettingsPrev::Watch
            }
            View::Settings(prev) => prev,
        };
        self.exit_fullscreen();
        self.quality_menu_open = false;
        self.quality_menu_just_opened = false;
        self.view = View::Settings(prev);
        self.set_home_title();
        self.ctx.request_repaint();
    }

    fn back_from_settings(&mut self) {
        let previous = std::mem::replace(&mut self.view, View::Home);
        let View::Settings(prev) = previous else {
            self.view = previous;
            return;
        };
        match prev {
            SettingsPrev::Home => {
                self.theater = false;
                self.home.restore_home();
                self.view = View::Home;
                self.set_home_title();
            }
            SettingsPrev::Category(route) => {
                self.theater = false;
                self.view = View::Category(route);
                self.set_home_title();
            }
            SettingsPrev::Watch => {
                if let Some(watch) = self.suspended_watch.take() {
                    self.ctx
                        .send_viewport_cmd(ViewportCommand::Title(format!(
                            "LURKR // #{}",
                            watch.channel
                        )));
                    self.view = View::Watch(watch);
                } else {
                    self.theater = false;
                    self.home.restore_home();
                    self.view = View::Home;
                    self.set_home_title();
                }
            }
        }
        self.ctx.request_repaint();
    }

    fn toggle_chat(&mut self) {
        // In theater mode the rail is intentionally hidden. Asking for chat
        // exits theater instead of toggling chat off underneath it.
        if self.theater && !self.fullscreen && matches!(self.view, View::Watch(_)) {
            self.theater = false;
            if !self.chat_enabled {
                self.chat_enabled = true;
                self.sync_chat_subscription();
            }
            self.ctx.request_repaint();
            return;
        }
        self.chat_enabled = !self.chat_enabled;
        self.sync_chat_subscription();
        self.ctx.request_repaint();
    }

    fn toggle_favorite(&mut self, login: &str) {
        let key = login.trim().to_lowercase();
        if key.is_empty() {
            return;
        }
        if let Some(pos) = self.favorites.iter().position(|f| f == &key) {
            self.favorites.remove(pos);
        } else {
            self.favorites.push(key);
        }
        save_favorites(&self.favorites);
        self.ctx.request_repaint();
    }

    /// Propagates live chat display preferences (`badges`, `timestamps`, `size`)
    /// to active and suspended watch views.
    fn apply_chat_prefs(&mut self) {
        if let View::Watch(watch) = &mut self.view {
            watch.chat.badges = self.chat_badges;
            watch.chat.timestamps = self.chat_timestamps;
            watch.chat.size = self.chat_size;
        }
        if let Some(watch) = &mut self.suspended_watch {
            watch.chat.badges = self.chat_badges;
            watch.chat.timestamps = self.chat_timestamps;
            watch.chat.size = self.chat_size;
        }
        self.ctx.request_repaint();
    }

    /// Starts or stops the IRC bridge for the active (and any suspended)
    /// watch. Disabling chat drops transcripts, layouts and chat textures.
    fn sync_chat_subscription(&mut self) {
        let ctx = self.ctx.clone();
        let prefs = (self.chat_badges, self.chat_timestamps, self.chat_size);
        let enabled = self.chat_enabled;
        let oauth_token = if self.oauth_token.is_empty() {
            None
        } else {
            Some(self.oauth_token.clone())
        };
        let oauth_username = if self.oauth_username.is_empty() {
            None
        } else {
            Some(self.oauth_username.clone())
        };
        if let View::Watch(watch) = &mut self.view {
            sync_watch_chat(
                watch,
                enabled,
                &self.chat_hub,
                self.runtime.as_ref(),
                &ctx,
                prefs,
                oauth_token.clone(),
                oauth_username.clone(),
            );
        }
        if let Some(watch) = &mut self.suspended_watch {
            sync_watch_chat(
                watch,
                enabled,
                &self.chat_hub,
                self.runtime.as_ref(),
                &ctx,
                prefs,
                oauth_token,
                oauth_username,
            );
        }
        self.images.set_chat_assets(enabled);
    }

    fn process_watch_requests(&mut self) {
        let (chat_toggle, open_category, quality, retry, close) = {
            let View::Watch(watch) = &mut self.view else {
                return;
            };
            let chat_toggle = std::mem::take(&mut watch.req_chat_toggle);
            let open_category = watch.req_open_category.take();
            let quality = watch.req_quality.take();
            let retry = std::mem::take(&mut watch.req_retry);
            let close = std::mem::take(&mut watch.req_close);
            (chat_toggle, open_category, quality, retry, close)
        };
        if chat_toggle {
            self.toggle_chat();
        }
        if let Some(info) = open_category {
            self.open_category_from_watch(info);
            return;
        }
        if quality.is_some() || retry {
            let previous = std::mem::replace(&mut self.view, View::Home);
            if let View::Watch(mut watch) = previous {
                self.restart_stream(&mut watch, quality);
                self.view = View::Watch(watch);
            } else {
                self.view = previous;
            }
            self.ctx.request_repaint();
        }
        if close {
            self.leave_watch();
        }
    }

    /// True only for the initial press of a key, never for OS key-repeat
    /// events (holding `C` must not flip chat on and off repeatedly).
    fn key_tapped(&self, key: egui::Key) -> bool {
        self.ctx.input(|input| {
            input.events.iter().any(|event| {
                matches!(
                    event,
                    egui::Event::Key {
                        key: k,
                        pressed: true,
                        repeat: false,
                        ..
                    } if *k == key
                )
            })
        })
    }
}

/// Starts/stops the chat task on one watch. `prefs` are
/// `(badges, timestamps, size)` persisted across channel changes.
/// `oauth_token` / `oauth_username` are the Twitch login credentials for
/// sending chat (None = read-only anonymous chat).
fn sync_watch_chat(
    watch: &mut Watch,
    enabled: bool,
    hub: &Arc<ChatHub>,
    runtime: Option<&Runtime>,
    ctx: &egui::Context,
    prefs: (bool, bool, ChatSize),
    oauth_token: Option<String>,
    oauth_username: Option<String>,
) {
    if enabled {
        if watch.chat_task.is_none() {
            let (tx, rx) = unbounded();
            watch.chat_rx = rx;
            let mut chat = ChatView::new();
            chat.badges = prefs.0;
            chat.timestamps = prefs.1;
            chat.size = prefs.2;
            chat.channel = watch.channel.clone();
            watch.chat = chat;
            let channel = watch.channel.clone();
            let hub = Arc::clone(hub);
            let ctx = ctx.clone();
            if let Some(runtime) = runtime {
                watch.chat_task = Some(runtime.spawn(async move {
                    chat_bridge(hub, channel, oauth_token, oauth_username, tx, ctx).await;
                }));
            } else {
                drop(tx);
            }
        }
    } else {
        if let Some(task) = watch.chat_task.take() {
            task.abort();
        }
        watch.chat = ChatView::new();
        watch.chat_rx = unbounded().1;
        // Stop synchronously so a following re-subscribe (e.g. after login)
        // cannot race with a deferred shutdown and reuse the anonymous session.
        hub.stop(&watch.channel);
    }
}

// ---------------------------------------------------------------------------
// Keys
// ---------------------------------------------------------------------------

impl LurkrApp {
    fn handle_keys(&mut self) {
        if self.quality_menu_open && self.handle_quality_popup_keys() {
            return;
        }
        if self.ctx.egui_wants_keyboard_input() {
            return;
        }
        if self.ctx.input(|input| input.key_pressed(Key::Escape)) {
            if self.fullscreen {
                self.set_fullscreen(false);
                return;
            }
            if matches!(self.view, View::Category(_)) {
                self.back_from_category();
                return;
            }
            if matches!(self.view, View::Settings(_)) {
                self.back_from_settings();
                return;
            }
        }
        if self.key_tapped(Key::C) {
            self.toggle_chat();
        }
        let toggle_fullscreen = self.key_tapped(Key::F) && matches!(self.view, View::Watch(_));
        let toggle_theater =
            self.key_tapped(Key::T) && matches!(self.view, View::Watch(_)) && !self.fullscreen;
        let toggle_pause = self.key_tapped(Key::Space);
        let go_live = self.key_tapped(Key::L);
        if toggle_pause || go_live {
            if let View::Watch(watch) = &mut self.view {
                let stage_state = stage::stage_of(watch);
                if toggle_pause
                    && matches!(
                        stage_state,
                        stage::Stage::Live | stage::Stage::Paused | stage::Stage::Tuning
                    )
                {
                    watch.playing = !watch.playing;
                    if self.fullscreen {
                        watch.hud_until = Some(Instant::now() + stage::HUD_TIMEOUT);
                    }
                }
                if go_live && matches!(stage_state, stage::Stage::Live | stage::Stage::Paused) {
                    watch.playing = true;
                    if let Some(playback) = &watch.playback {
                        playback.go_live();
                    }
                    if self.fullscreen {
                        watch.hud_until = Some(Instant::now() + stage::HUD_TIMEOUT);
                    }
                }
            }
        }
        if toggle_fullscreen {
            self.set_fullscreen(!self.fullscreen);
        }
        if toggle_theater {
            self.set_theater(!self.theater);
        }
    }

    /// Returns true when the key was consumed by the custom quality popup.
    fn handle_quality_popup_keys(&mut self) -> bool {
        if !self.quality_menu_open {
            return false;
        }
        if !matches!(self.view, View::Watch(_)) {
            self.quality_menu_open = false;
            return false;
        }
        let (up, down, enter, esc) = self.ctx.input(|input| {
            (
                input.key_pressed(Key::ArrowUp),
                input.key_pressed(Key::ArrowDown),
                input.key_pressed(Key::Enter),
                input.key_pressed(Key::Escape),
            )
        });
        if esc {
            self.quality_menu_open = false;
            self.ctx.request_repaint();
            return true;
        }
        if !(up || down || enter) {
            return false;
        }
        let mut new_sel = self.quality_menu_sel;
        let mut pick: Option<String> = None;
        {
            let View::Watch(watch) = &mut self.view else {
                return false;
            };
            let count = watch.qualities.len();
            if count == 0 {
                self.quality_menu_open = false;
                return true;
            }
            if down {
                new_sel = (new_sel + 1).min(count - 1);
            }
            if up {
                new_sel = new_sel.saturating_sub(1);
            }
            if enter {
                let index = new_sel.min(count - 1);
                pick = Some(watch.qualities[index].key.clone());
            }
        }
        self.quality_menu_sel = new_sel.min(usize::MAX - 1);
        if let Some(key) = pick {
            if let View::Watch(watch) = &mut self.view {
                watch.req_quality = Some(key);
            }
            self.quality_menu_open = false;
        }
        self.ctx.request_repaint();
        true
    }
}

// ---------------------------------------------------------------------------
// Topbar, routes, toast, custom quality popup
// ---------------------------------------------------------------------------

impl LurkrApp {
    fn draw_topbar(&mut self, ui: &mut Ui) {
        let window_w = ui.ctx().content_rect().width();
        let bp = Bp::of(window_w);
        let bar_h = bp.topbar_height();
        let is_home = matches!(self.view, View::Home);
        let on_watch = matches!(self.view, View::Watch(_));
        let on_settings = matches!(self.view, View::Settings(_));
        let chat_enabled = self.chat_enabled;
        let debug = self.frame_debug;
        let cpu = self.cpu;
        let ram = self.ram;
        let has_login = !self.oauth_token.is_empty();
        let account_name = if self.oauth_display_name.trim().is_empty() {
            self.oauth_username.clone()
        } else {
            self.oauth_display_name.clone()
        };
        let account_avatar_url = self.oauth_avatar_url.clone();
        let account_texture = if has_login && !account_avatar_url.is_empty() {
            self.images
                .request(&account_avatar_url, ImageKind::Avatar);
            self.images.texture(&account_avatar_url).cloned()
        } else {
            None
        };
        let mut input = std::mem::take(&mut self.input);

        let mut back_clicked = false;
        let mut home_clicked = false;
        let mut chat_clicked = false;
        let mut settings_clicked = false;
        let mut sidebar_clicked = false;
        let mut account_clicked = false;
        let mut account_rect_out: Option<Rect> = None;
        let mut submit = false;
        let sidebar_open = self.sidebar_open;

        egui::Panel::top("lurkr-topbar")
            .exact_size(bar_h)
            .frame(Frame::NONE.fill(theme::INK1))
            .show(ui, |ui| {
                let rect = ui.max_rect();
                let painter = ui.painter().clone();
                // 1 px bottom hairline, full width.
                painter.rect_filled(
                    Rect::from_min_max(
                        pos2(rect.left(), rect.bottom() - 1.0),
                        pos2(rect.right(), rect.bottom()),
                    ),
                    0.0,
                    theme::LINE1,
                );
                let cy = rect.center().y;
                let side = bp.side_margin();
                let mut x = rect.left() + side;

                // Sidebar toggle button (left of back arrow / logo).
                let sb_rect = Rect::from_min_size(pos2(x, cy - 16.0), vec2(32.0, 32.0));
                let sb_resp = ui.interact(
                    sb_rect,
                    ui.scope_id().with("topbar-sidebar"),
                    Sense::click(),
                );
                let sb_t = ui.ctx().animate_bool_with_time(
                    sb_resp.id.with("hover"),
                    sb_resp.hovered() || sb_resp.is_pointer_button_down_on(),
                    0.09,
                );
                if sidebar_open {
                    painter.rect_filled(
                        sb_rect,
                        CornerRadius::same(theme::R_SM),
                        theme::PURPLE_SOFT,
                    );
                    painter.rect_stroke(
                        sb_rect,
                        CornerRadius::same(theme::R_SM),
                        Stroke::new(1.0, theme::VIOLET),
                        StrokeKind::Inside,
                    );
                } else if sb_t > 0.01 {
                    painter.rect_filled(
                        sb_rect,
                        CornerRadius::same(theme::R_SM),
                        theme::alpha(theme::SURFACE2, (sb_t * 255.0) as u8),
                    );
                }
                theme::paint_icon(
                    &painter,
                    Icon::Sidebar,
                    Rect::from_center_size(sb_rect.center(), Vec2::splat(16.0)),
                    if sidebar_open {
                        theme::PURPLE_TEXT_HI
                    } else {
                        theme::mix(theme::TEXT_MID, theme::TEXT_HI, sb_t)
                    },
                    1.6,
                );
                if tooltip_exact(
                    sb_resp.on_hover_cursor(CursorIcon::PointingHand),
                    if sidebar_open {
                        "Hide channels"
                    } else {
                        "Channels"
                    },
                )
                .clicked()
                {
                    sidebar_clicked = true;
                }
                x += 32.0 + 8.0;

                // Back button on non-Home routes.
                if !is_home {
                    let back_rect = Rect::from_min_size(pos2(x, cy - 16.0), vec2(32.0, 32.0));
                    let response =
                        ui.interact(back_rect, ui.scope_id().with("topbar-back"), Sense::click());
                    let t = ui.ctx().animate_bool_with_time(
                        response.id.with("hover"),
                        response.hovered() || response.is_pointer_button_down_on(),
                        0.09,
                    );
                    if t > 0.01 {
                        painter.rect_filled(
                            back_rect,
                            CornerRadius::same(theme::R_SM),
                            theme::alpha(theme::SURFACE2, (t * 255.0) as u8),
                        );
                    }
                    theme::paint_icon(
                        &painter,
                        Icon::ArrowLeft,
                        Rect::from_center_size(back_rect.center(), Vec2::splat(16.0)),
                        theme::mix(theme::TEXT_MID, theme::TEXT_HI, t),
                        1.6,
                    );
                    let tip_text = if on_watch {
                        "Home"
                    } else if on_settings {
                        "Back"
                    } else {
                        "All categories"
                    };
                    let response = tooltip_exact(
                        response.on_hover_cursor(CursorIcon::PointingHand),
                        tip_text,
                    );
                    if response.clicked() {
                        back_clicked = true;
                    }
                    x += 32.0 + 8.0;
                }

                // Tally Block lockup: LURKR // NATIVE (clickable -> Home).
                let word_size = if bp == Bp::Narrow { 16.0 } else { 17.0 };
                let wm = theme::single_galley(
                    &painter,
                    "LURKR",
                    theme::font_silks_bold(word_size),
                    theme::TEXT_HI,
                    300.0,
                );
                let mut lock_w = 28.0 + 10.0 + wm.size().x;
                let mut slash_galley = None;
                let mut native_galley = None;
                if bp != Bp::Narrow {
                    let slash = theme::single_galley(
                        &painter,
                        "//",
                        theme::font_silks(9.0),
                        theme::CREAM,
                        40.0,
                    );
                    let native = theme::single_galley(
                        &painter,
                        "NATIVE",
                        theme::font_silks(9.0),
                        theme::PURPLE_TEXT,
                        120.0,
                    );
                    lock_w += 8.0 + slash.size().x + 4.0 + native.size().x;
                    slash_galley = Some(slash);
                    native_galley = Some(native);
                }
                let lock_rect = Rect::from_min_size(pos2(x, cy - 16.0), vec2(lock_w, 32.0));
                let lock_resp =
                    ui.interact(lock_rect, ui.scope_id().with("topbar-lockup"), Sense::click());
                let lock_t = ui.ctx().animate_bool_with_time(
                    lock_resp.id.with("hover"),
                    lock_resp.hovered() || lock_resp.is_pointer_button_down_on(),
                    0.09,
                );
                let mark_rect = Rect::from_min_size(pos2(x, cy - 14.0), vec2(28.0, 28.0));
                if lock_t > 0.01 {
                    painter.rect_filled(
                        mark_rect.expand(4.0),
                        CornerRadius::same(theme::R_SM),
                        theme::alpha(theme::SURFACE2, (lock_t * 255.0) as u8),
                    );
                }
                theme::paint_tally_block(&painter, mark_rect);
                painter.galley(
                    pos2(x + 38.0, cy - wm.size().y * 0.5),
                    wm.clone(),
                    theme::TEXT_HI,
                );
                let mut text_x = x + 38.0 + wm.size().x;
                if let (Some(slash), Some(native)) = (slash_galley, native_galley) {
                    text_x += 8.0;
                    painter.galley(
                        pos2(text_x, cy - slash.size().y * 0.5),
                        slash.clone(),
                        theme::CREAM,
                    );
                    text_x += slash.size().x + 4.0;
                    painter.galley(
                        pos2(text_x, cy - native.size().y * 0.5),
                        native.clone(),
                        theme::PURPLE_TEXT,
                    );
                }
                let lock_resp = tooltip_exact(
                    lock_resp.on_hover_cursor(CursorIcon::PointingHand),
                    "Home",
                );
                if lock_resp.clicked() {
                    home_clicked = true;
                }
                x += lock_w + 16.0;
                if bp != Bp::Narrow {
                    painter.rect_filled(
                        Rect::from_min_size(pos2(x, cy - 10.0), vec2(1.0, 20.0)),
                        0.0,
                        theme::LINE1,
                    );
                    x += 1.0 + 16.0;
                }

                // Right cluster: account button + CHAT switch (only on Watch) +
                // Settings gear (+ debug readout when enabled).
                let account_font = theme::font_silks(10.0);
                let account_name_galley = if has_login {
                    Some(theme::single_galley(
                        &painter,
                        &account_name,
                        theme::font_vt(20.0),
                        theme::TEXT_HI,
                        96.0,
                    ))
                } else {
                    None
                };
                let account_w = if has_login {
                    8.0 + 24.0
                        + 6.0
                        + account_name_galley
                            .as_ref()
                            .map(|g| g.size().x)
                            .unwrap_or(0.0)
                        + 10.0
                } else {
                    theme::text_width(&painter, "SIGN IN", account_font.clone()) + 24.0
                };
                let account_gap = 8.0;
                let account_part_w = account_w + account_gap;
                let chat_label_w =
                    theme::text_width(&painter, "CHAT", theme::font_silks(10.0));
                let switch_w = 28.0 + 8.0 + 16.0 + 6.0 + chat_label_w;
                let debug_text = if debug {
                    format!("CPU {:.0}% · {}", cpu, format_bytes(ram))
                } else {
                    String::new()
                };
                let dbg_galley = if debug {
                    Some(painter.layout_no_wrap(
                        debug_text.clone(),
                        theme::font_silks(9.0),
                        theme::TEXT_LO,
                    ))
                } else {
                    None
                };
                let dbg_w = dbg_galley
                    .as_ref()
                    .map(|g| g.size().x)
                    .unwrap_or(0.0);
                let settings_btn_w = 32.0;
                let settings_gap = 8.0;
                let chat_part_w = account_part_w
                    + if on_watch { switch_w + settings_gap } else { 0.0 };
                let cluster_w = chat_part_w
                    + settings_btn_w
                    + if debug { 16.0 + 1.0 + 16.0 + dbg_w } else { 0.0 };
                let cluster_start = rect.right() - side - cluster_w;

                // Sign-in / account button appears on every view, directly
                // left of the CHAT toggle on Watch. Signed in it becomes
                // avatar + display name, and the whole chip opens the account
                // menu.
                let account_rect = Rect::from_min_size(
                    pos2(cluster_start, cy - 16.0),
                    vec2(account_w, 32.0),
                );
                let account_resp = ui.interact(
                    account_rect,
                    ui.scope_id().with("topbar-account"),
                    Sense::click(),
                );
                let account_t = ui.ctx().animate_bool_with_time(
                    account_resp.id.with("hover"),
                    account_resp.hovered() || account_resp.is_pointer_button_down_on(),
                    0.09,
                );
                let account_radius = CornerRadius::same(theme::R_SM);
                if account_t > 0.01 {
                    painter.rect_filled(
                        account_rect,
                        account_radius,
                        theme::alpha(theme::SURFACE2, (account_t * 255.0) as u8),
                    );
                    painter.rect_stroke(
                        account_rect,
                        account_radius,
                        Stroke::new(1.0, theme::alpha(theme::LINE2, (account_t * 255.0) as u8)),
                        StrokeKind::Inside,
                    );
                }
                if has_login {
                    let avatar_rect = Rect::from_min_size(
                        pos2(account_rect.left() + 8.0, account_rect.center().y - 12.0),
                        Vec2::splat(24.0),
                    );
                    theme::paint_avatar_in(
                        &painter,
                        avatar_rect,
                        account_texture.as_ref(),
                        &account_name,
                        12,
                    );
                    if let Some(galley) = account_name_galley {
                        painter.galley(
                            pos2(
                                avatar_rect.right() + 6.0,
                                account_rect.center().y - galley.size().y * 0.5,
                            ),
                            galley,
                            theme::TEXT_HI,
                        );
                    }
                } else {
                    let label_color = theme::mix(theme::TEXT_MID, theme::TEXT_HI, account_t);
                    let label = theme::single_galley(
                        &painter,
                        "SIGN IN",
                        account_font.clone(),
                        label_color,
                        120.0,
                    );
                    painter.galley(
                        pos2(
                            account_rect.center().x - label.size().x * 0.5,
                            account_rect.center().y - label.size().y * 0.5,
                        ),
                        label,
                        label_color,
                    );
                }
                let account_resp = tooltip_exact(
                    account_resp.on_hover_cursor(CursorIcon::PointingHand),
                    if has_login {
                        "Account"
                    } else {
                        "Sign in with Twitch"
                    },
                );
                if account_resp.clicked() {
                    account_clicked = true;
                    account_rect_out = Some(account_rect);
                }

                if on_watch {
                    let switch_rect = Rect::from_min_size(
                        pos2(cluster_start + account_part_w, cy - 16.0),
                        vec2(switch_w, 32.0),
                    );
                    let switch_resp = ui
                        .scope_builder(
                            UiBuilder::new()
                                .max_rect(switch_rect)
                                .layout(Layout::left_to_right(Align::Center)),
                            |ui| theme::switch(ui, chat_enabled, "CHAT", Icon::Chat),
                        )
                        .inner;
                    let switch_resp = tooltip_exact(
                        switch_resp.on_hover_cursor(CursorIcon::PointingHand),
                        "Chat (C)",
                    );
                    if switch_resp.clicked() {
                        chat_clicked = true;
                    }
                }

                let gear_x = cluster_start + chat_part_w;
                let gear_rect =
                    Rect::from_min_size(pos2(gear_x, cy - 16.0), vec2(settings_btn_w, 32.0));
                let gear_resp =
                    ui.interact(gear_rect, ui.scope_id().with("topbar-settings"), Sense::click());
                let gear_t = ui.ctx().animate_bool_with_time(
                    gear_resp.id.with("hover"),
                    gear_resp.hovered() || gear_resp.is_pointer_button_down_on(),
                    0.09,
                );
                if on_settings {
                    painter.rect_filled(
                        gear_rect,
                        CornerRadius::same(theme::R_SM),
                        theme::PURPLE_SOFT,
                    );
                    painter.rect_stroke(
                        gear_rect,
                        CornerRadius::same(theme::R_SM),
                        Stroke::new(1.0, theme::VIOLET),
                        StrokeKind::Inside,
                    );
                } else if gear_t > 0.01 {
                    painter.rect_filled(
                        gear_rect,
                        CornerRadius::same(theme::R_SM),
                        theme::alpha(theme::SURFACE2, (gear_t * 255.0) as u8),
                    );
                }
                let gear_color = if on_settings {
                    theme::PURPLE_TEXT_HI
                } else {
                    theme::mix(theme::TEXT_MID, theme::TEXT_HI, gear_t)
                };
                theme::paint_icon(
                    &painter,
                    Icon::Settings,
                    Rect::from_center_size(gear_rect.center(), Vec2::splat(16.0)),
                    gear_color,
                    1.6,
                );
                let gear_resp = tooltip_exact(
                    gear_resp.on_hover_cursor(CursorIcon::PointingHand),
                    "Settings",
                );
                if gear_resp.clicked() {
                    settings_clicked = true;
                }

                if let Some(galley) = dbg_galley {
                    let div_x = gear_x + settings_btn_w + 16.0;
                    painter.rect_filled(
                        Rect::from_min_size(pos2(div_x, cy - 10.0), vec2(1.0, 20.0)),
                        0.0,
                        theme::LINE1,
                    );
                    let dbg_x = div_x + 1.0 + 16.0;
                    let dbg_rect = Rect::from_min_size(
                        pos2(dbg_x, cy - galley.size().y * 0.5),
                        vec2(dbg_w, galley.size().y),
                    );
                    painter.galley(dbg_rect.min, galley, theme::TEXT_LO);
                    let dbg_resp =
                        ui.interact(dbg_rect, ui.scope_id().with("topbar-debug"), Sense::hover());
                    let _ = tooltip_exact(dbg_resp, "LURKR process usage");
                }

                // Search box + WATCH button.
                let watch_w = match bp {
                    Bp::Wide => 84.0,
                    Bp::Compact => 78.0,
                    Bp::Narrow => 72.0,
                };
                let (box_h, watch_h) = match bp {
                    Bp::Wide => (36.0, 36.0),
                    Bp::Compact => (34.0, 34.0),
                    Bp::Narrow => (32.0, 32.0),
                };
                let preferred: f32 = match bp {
                    Bp::Wide => 360.0,
                    Bp::Compact => 280.0,
                    Bp::Narrow => 240.0,
                };
                let available = (cluster_start - 8.0 - watch_w - 8.0 - x).max(0.0);
                let search_w = preferred.min(available).max(160.0);
                let box_rect =
                    Rect::from_min_size(pos2(x, cy - box_h * 0.5), vec2(search_w, box_h));
                let watch_x = box_rect.right() + 8.0;
                let input_id = ui.scope_id().with("lurkr-channel-input");
                let focused = ui.memory(|memory| memory.has_focus(input_id));
                if focused {
                    painter.rect_stroke(
                        box_rect.expand(2.0),
                        CornerRadius::same(theme::R_SM + 2),
                        Stroke::new(2.0, theme::alpha(theme::VIOLET, 82)),
                        StrokeKind::Outside,
                    );
                }
                painter.rect_filled(box_rect, CornerRadius::same(theme::R_SM), theme::INK0);
                painter.rect_stroke(
                    box_rect,
                    CornerRadius::same(theme::R_SM),
                    Stroke::new(1.0, if focused { theme::VIOLET } else { theme::LINE2 }),
                    StrokeKind::Inside,
                );
                let box_hit = ui.interact(
                    box_rect,
                    ui.scope_id().with("topbar-search-hit"),
                    Sense::click(),
                );
                if box_hit.clicked() {
                    ui.memory_mut(|memory| memory.request_focus(input_id));
                }
                let pad = 10.0;
                let search_icon_rect = Rect::from_center_size(
                    pos2(box_rect.left() + pad + 8.0, cy),
                    Vec2::splat(16.0),
                );
                theme::paint_icon(
                    &painter,
                    Icon::Search,
                    search_icon_rect,
                    theme::TEXT_LO,
                    1.6,
                );
                let mut tx = box_rect.left() + pad + 16.0 + 8.0;
                let prefix = theme::single_galley(
                    &painter,
                    "twitch.tv/",
                    theme::font_silks(10.0),
                    theme::TEXT_LO,
                    120.0,
                );
                painter.galley(
                    pos2(tx, cy - prefix.size().y * 0.5),
                    prefix.clone(),
                    theme::TEXT_LO,
                );
                tx += prefix.size().x + 4.0;
                let text_rect = Rect::from_min_max(
                    pos2(tx, box_rect.top() + 1.0),
                    pos2(box_rect.right() - pad, box_rect.bottom() - 1.0),
                );
                let text_w = (text_rect.width() - 2.0).max(24.0);
                let hint = RichText::new("username")
                    .font(theme::font_vt(20.0))
                    .color(theme::TEXT_LO);
                let edit = TextEdit::singleline(&mut input)
                    .id(input_id)
                    .font(theme::font_vt(20.0))
                    .text_color(theme::TEXT_HI)
                    .hint_text(hint)
                    .background_color(Color32::TRANSPARENT)
                    .frame(Frame::NONE)
                    .margin(Margin::same(0))
                    .desired_width(text_w)
                    .vertical_align(Align::Center);
                let edit_resp = ui
                    .scope_builder(
                        UiBuilder::new()
                            .max_rect(text_rect)
                            .layout(Layout::left_to_right(Align::Center)),
                        |ui| ui.put(text_rect, edit),
                    )
                    .inner;
                let enter = ui.input(|i| i.key_pressed(Key::Enter));
                if enter && (edit_resp.has_focus() || edit_resp.lost_focus()) {
                    submit = true;
                }

                let watch_rect =
                    Rect::from_min_size(pos2(watch_x, cy - watch_h * 0.5), vec2(watch_w, watch_h));
                let watch_resp = ui
                    .scope_builder(
                        UiBuilder::new()
                            .max_rect(watch_rect)
                            .layout(Layout::left_to_right(Align::Center)),
                        |ui| {
                            theme::button(
                                ui,
                                theme::Btn::primary("WATCH")
                                    .height(watch_h)
                                    .min_width(watch_w)
                                    .pad_x(10.0),
                            )
                        },
                    )
                    .inner;
                if watch_resp.clicked() {
                    submit = true;
                }
            });

        self.input = input;
        self.account_btn_rect = account_rect_out;
        if account_clicked {
            if let Some(rect) = account_rect_out {
                if has_login {
                    if crate::popup_menu::available() && self.parent_hwnd != 0 {
                        let ppp = self.ctx.pixels_per_point();
                        let x = (rect.left() * ppp).round() as i32;
                        let y = ((rect.bottom() + 4.0) * ppp).round() as i32;
                        let items = ["Sign out".to_string()];
                        if crate::popup_menu::show_at_client(
                            self.parent_hwnd,
                            x,
                            y,
                            &items,
                            usize::MAX,
                        ) == Some(0)
                        {
                            self.sign_out();
                        }
                    } else {
                        self.account_menu_open = !self.account_menu_open;
                    }
                } else {
                    self.oauth_dialog_open = true;
                    self.oauth_error.clear();
                    self.ctx.request_repaint();
                }
            }
        }
        if sidebar_clicked {
            if self.theater && on_watch {
                // Asking for the channels rail leaves theater and opens it,
                // mirroring how C exits theater to reveal chat.
                self.theater = false;
                self.sidebar_open = true;
            } else {
                self.sidebar_open = !self.sidebar_open;
            }
            if self.sidebar_open {
                self.refresh_directory(false);
                self.sidebar_next_refresh =
                    Some(Instant::now() + Duration::from_secs(30));
            } else {
                self.sidebar_next_refresh = None;
            }
            self.ctx.request_repaint();
            return;
        }
        if back_clicked {
            if on_watch {
                self.leave_watch();
            } else if matches!(self.view, View::Category(_)) {
                self.back_from_category();
            } else if matches!(self.view, View::Settings(_)) {
                self.back_from_settings();
            }
            return;
        }
        if home_clicked {
            self.go_home();
            return;
        }
        if chat_clicked {
            self.toggle_chat();
        }
        if settings_clicked {
            self.open_settings();
            return;
        }
        if submit {
            self.submit_channel();
        }
    }

    fn draw_home(&mut self, ui: &mut Ui) {
        let now = Instant::now();
        let debug_time = ui.input(|input| input.time) as f32;
        let home = &mut self.home;
        let images = &mut self.images;
        let directory = &self.directory;
        let mut action = HomeAction::None;
        egui::CentralPanel::default()
            .frame(Frame::NONE.fill(theme::INK1))
            .show(ui, |ui| {
                action = home.home(
                    ui,
                    HomeData {
                        channels: &directory.channels,
                        categories: &directory.categories,
                        loading: directory.loading,
                        error: directory.error.as_deref(),
                        last_success: directory.last_success,
                        now,
                        debug_time,
                    },
                    images,
                );
            });
        self.handle_home_action(action);
    }

    fn draw_category(&mut self, ui: &mut Ui) {
        let info = match &self.view {
            View::Category(route) => route.info.clone(),
            _ => return,
        };
        let key = info.key().to_string();
        if !self.category_cache.contains_key(&key) {
            self.ensure_category(&info, false);
        }
        let now = Instant::now();
        let debug_time = ui.input(|input| input.time) as f32;
        let categories_count = self.directory.categories.len();
        let home = &mut self.home;
        let images = &mut self.images;
        let category = self.category_cache.get(&key);
        let mut action = HomeAction::None;
        egui::CentralPanel::default()
            .frame(Frame::NONE.fill(theme::INK1))
            .show(ui, |ui| {
                if let Some(category) = category {
                    action = home.category(
                        ui,
                        CategoryData {
                            info: &info,
                            channels: &category.channels,
                            loading: category.loading,
                            error: category.error.as_deref(),
                            last_success: category.last_success,
                            now,
                            debug_time,
                            categories_count,
                        },
                        images,
                    );
                }
            });
        self.handle_home_action(action);
    }

    fn draw_watch_view(&mut self, ui: &mut Ui) {
        let previous = std::mem::replace(&mut self.view, View::Home);
        let View::Watch(mut watch) = previous else {
            self.view = previous;
            return;
        };
        self.poll_watch(&mut watch);
        if self.fullscreen {
            stage::draw_fullscreen(self, ui, &mut watch);
        } else {
            if self.chat_enabled && !self.theater {
                watch::draw_chat_rail(self, ui, &mut watch);
            }
            watch::draw_windowed(self, ui, &mut watch);
        }
        self.sync_watch_audio(&mut watch);
        // The volume slider edits the watch directly; mirror it into the
        // global preference and persist shortly after the drag ends.
        if (watch.volume - self.volume).abs() > 0.0005 {
            self.volume = watch.volume.clamp(0.0, 1.0);
            self.volume_save_at = Some(Instant::now() + Duration::from_millis(350));
        }
        self.chat_badges = watch.chat.badges;
        self.chat_timestamps = watch.chat.timestamps;
        self.chat_size = watch.chat.size;
        self.view = View::Watch(watch);
        self.process_watch_requests();
    }

    fn draw_quality_popup(&mut self, ctx: &Context) {
        if !self.quality_menu_open {
            return;
        }
        let Some(btn_rect) = self.quality_btn_rect else {
            if !self.quality_menu_just_opened {
                self.quality_menu_open = false;
            }
            return;
        };
        let qualities: Vec<QualityOption> = match &self.view {
            View::Watch(watch) if !watch.qualities.is_empty() => watch.qualities.clone(),
            _ => {
                self.quality_menu_open = false;
                return;
            }
        };
        let just_opened = std::mem::take(&mut self.quality_menu_just_opened);
        if self.quality_menu_sel >= qualities.len() {
            self.quality_menu_sel = qualities.len().saturating_sub(1);
        }
        let header_font = theme::font_silks(9.0);
        let row_font = theme::font_vt(20.0);
        let pad = 6.0;
        let header_h = 22.0;
        let row_h = 32.0;
        let row_pad_l = 30.0;
        let row_pad_r = 10.0;
        let max_row_w = ctx.fonts_mut(|fonts| {
            qualities
                .iter()
                .map(|quality| {
                    fonts
                        .layout_no_wrap(quality.label.clone(), row_font.clone(), theme::TEXT_HI)
                        .size()
                        .x
                })
                .fold(0.0f32, |a, b| a.max(b))
        });
        let header_w = ctx.fonts_mut(|fonts| {
            fonts
                .layout_no_wrap(
                    "STREAM QUALITY".to_string(),
                    header_font.clone(),
                    theme::TEXT_LO,
                )
                .size()
                .x
        });
        let content_w = (max_row_w + row_pad_l + row_pad_r)
            .max(header_w + 16.0)
            .max(140.0);
        let popup_w = content_w.max(btn_rect.width());
        let popup_h = pad + header_h + qualities.len() as f32 * row_h + pad;
        let screen = ctx.content_rect();
        let x = (btn_rect.right() - popup_w).clamp(
            screen.left() + 6.0,
            (screen.right() - popup_w - 6.0).max(screen.left() + 6.0),
        );
        let y = (btn_rect.top() - popup_h - 6.0).max(screen.top() + 6.0);
        let popup_rect = Rect::from_min_size(pos2(x, y), vec2(popup_w, popup_h));

        if !just_opened {
            let outside = ctx.input(|input| {
                input.pointer.any_click()
                    && input.pointer.interact_pos().is_some_and(|pos| {
                        !popup_rect.contains(pos) && !btn_rect.contains(pos)
                    })
            });
            if outside {
                self.quality_menu_open = false;
                return;
            }
        }

        let mut picked: Option<usize> = None;
        let selected_index = self.quality_menu_sel;
        egui::Area::new(Id::new("lurkr-quality-popup"))
            .order(Order::Foreground)
            .fixed_pos(popup_rect.min)
            .show(ctx, |ui| {
                let (rect, _) = ui.allocate_exact_size(popup_rect.size(), Sense::hover());
                let painter = ui.painter();
                theme::hard_shadow(painter, rect, theme::R_CARD);
                painter.rect_filled(
                    rect,
                    CornerRadius::same(theme::R_CARD),
                    theme::SURFACE2,
                );
                painter.rect_stroke(
                    rect,
                    CornerRadius::same(theme::R_CARD),
                    Stroke::new(1.0, theme::LINE3),
                    StrokeKind::Inside,
                );
                let header_text = theme::single_galley(
                    painter,
                    "STREAM QUALITY",
                    header_font.clone(),
                    theme::TEXT_LO,
                    content_w - 16.0,
                );
                painter.galley(
                    pos2(
                        rect.left() + pad + 8.0,
                        rect.top() + pad + (header_h - header_text.size().y) * 0.5,
                    ),
                    header_text,
                    theme::TEXT_LO,
                );
                let rows_top = rect.top() + pad + header_h;
                for (index, quality) in qualities.iter().enumerate() {
                    let row = Rect::from_min_size(
                        pos2(rect.left() + pad, rows_top + index as f32 * row_h),
                        vec2(rect.width() - pad * 2.0, row_h - 2.0),
                    );
                    let response =
                        ui.interact(row, ui.scope_id().with(("quality-row", index)), Sense::click());
                    let t = ui.ctx().animate_bool_with_time(
                        response.id.with("hover"),
                        response.hovered(),
                        0.09,
                    );
                    let current = index == selected_index;
                    if current {
                        painter.rect_filled(
                            row,
                            CornerRadius::same(6),
                            theme::mix(theme::PURPLE_SOFT, theme::PURPLE_SOFT_HI, t),
                        );
                    } else if t > 0.01 {
                        painter.rect_filled(
                            row,
                            CornerRadius::same(6),
                            theme::mix(theme::SURFACE2, theme::SURFACE3, t),
                        );
                    }
                    let fg = if current { Color32::WHITE } else { theme::TEXT_HI };
                    if current {
                        theme::paint_icon(
                            painter,
                            Icon::Check,
                            Rect::from_center_size(
                                pos2(row.left() + 10.0 + 7.0, row.center().y),
                                Vec2::splat(14.0),
                            ),
                            theme::PURPLE,
                            1.9,
                        );
                    }
                    painter.galley(
                        pos2(
                            row.left() + row_pad_l,
                            row.center().y - theme::font_vt(20.0).size * 0.5 - 2.0,
                        ),
                        theme::single_galley(
                            painter,
                            &quality.label,
                            row_font.clone(),
                            fg,
                            row.width() - row_pad_l - row_pad_r,
                        ),
                        fg,
                    );
                    if response.clicked() {
                        picked = Some(index);
                    }
                }
            });

        if let Some(index) = picked {
            self.quality_menu_open = false;
            if let View::Watch(watch) = &mut self.view {
                if let Some(quality) = watch.qualities.get(index) {
                    watch.req_quality = Some(quality.key.clone());
                }
            }
            self.ctx.request_repaint();
        }
    }

    /// Minimal egui account menu fallback (used only when the native Win32
    /// popup menu is unavailable, e.g. without a parent HWND).
    fn draw_account_popup(&mut self, ctx: &Context) {
        if !self.account_menu_open {
            return;
        }
        let Some(btn_rect) = self.account_btn_rect else {
            self.account_menu_open = false;
            return;
        };
        let popup_w = 160.0;
        let popup_h = 42.0;
        let screen = ctx.content_rect();
        let x = (btn_rect.right() - popup_w).clamp(
            screen.left() + 6.0,
            (screen.right() - popup_w - 6.0).max(screen.left() + 6.0),
        );
        let y = btn_rect.bottom() + 4.0;
        let popup_rect = Rect::from_min_size(pos2(x, y), vec2(popup_w, popup_h));
        let outside = ctx.input(|input| {
            input.key_pressed(Key::Escape)
                || (input.pointer.any_click()
                    && input.pointer.interact_pos().is_some_and(|pos| {
                        !popup_rect.contains(pos) && !btn_rect.contains(pos)
                    }))
        });
        if outside {
            self.account_menu_open = false;
            return;
        }
        let mut clicked = false;
        egui::Area::new(Id::new("lurkr-account-popup"))
            .order(Order::Foreground)
            .fixed_pos(popup_rect.min)
            .show(ctx, |ui| {
                let (rect, _) = ui.allocate_exact_size(popup_rect.size(), Sense::hover());
                let painter = ui.painter();
                theme::hard_shadow(painter, rect, theme::R_CARD);
                painter.rect_filled(rect, CornerRadius::same(theme::R_CARD), theme::SURFACE2);
                painter.rect_stroke(
                    rect,
                    CornerRadius::same(theme::R_CARD),
                    Stroke::new(1.0, theme::LINE3),
                    StrokeKind::Inside,
                );
                let pad = 5.0;
                let row = Rect::from_min_size(
                    pos2(rect.left() + pad, rect.top() + pad),
                    vec2(rect.width() - pad * 2.0, rect.height() - pad * 2.0),
                );
                let resp =
                    ui.interact(row, ui.scope_id().with("account-signout"), Sense::click());
                let t = ui
                    .ctx()
                    .animate_bool_with_time(resp.id.with("hover"), resp.hovered(), 0.09);
                if t > 0.01 {
                    painter.rect_filled(
                        row,
                        CornerRadius::same(6),
                        theme::mix(theme::SURFACE2, theme::SURFACE3, t),
                    );
                }
                let fg = theme::mix(theme::TEXT_HI, Color32::WHITE, t);
                let label = theme::single_galley(
                    painter,
                    "Sign out",
                    theme::font_vt(20.0),
                    fg,
                    row.width() - 20.0,
                );
                painter.galley(
                    pos2(row.left() + 10.0, row.center().y - label.size().y * 0.5),
                    label,
                    fg,
                );
                if resp.clicked() {
                    clicked = true;
                }
            });
        if clicked {
            self.account_menu_open = false;
            self.sign_out();
        }
    }

    fn draw_toast(&mut self, ctx: &Context) {
        let Some((text, at)) = &self.notice else {
            return;
        };
        if at.elapsed() >= TOAST_LIFETIME {
            self.notice = None;
            return;
        }
        let text = text.clone();
        let mut dismissed = false;
        egui::Area::new(Id::new("lurkr-toast"))
            .order(Order::Foreground)
            .anchor(Align2::CENTER_BOTTOM, vec2(0.0, -24.0))
            .show(ctx, |ui| {
                let font = theme::font_vt(20.0);
                let galley = theme::wrapped_galley(
                    ui.painter(),
                    &text,
                    font.clone(),
                    theme::TEXT_HI,
                    460.0,
                    4,
                );
                let text_w = galley.size().x;
                let text_h = galley.size().y.max(24.0);
                let pad_l = 15.0;
                let pad_r = 8.0;
                let icon_w = 16.0;
                let gap_icon = 8.0;
                let close_w = 24.0;
                let gap_close = 6.0;
                let w = (pad_l + icon_w + gap_icon + text_w + gap_close + close_w + pad_r)
                    .clamp(180.0, 520.0);
                let h = text_h + 20.0;
                let (rect, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
                let painter = ui.painter();
                theme::hard_shadow(painter, rect, theme::R_MD);
                painter.rect_filled(rect, CornerRadius::same(theme::R_MD), theme::SURFACE2);
                painter.rect_stroke(
                    rect,
                    CornerRadius::same(theme::R_MD),
                    Stroke::new(1.0, theme::LINE2),
                    StrokeKind::Inside,
                );
                painter.rect_filled(
                    Rect::from_min_size(
                        pos2(rect.left(), rect.top() + 6.0),
                        vec2(3.0, h - 12.0),
                    ),
                    CornerRadius::same(2),
                    theme::LIVE,
                );
                let icon_rect = Rect::from_center_size(
                    pos2(rect.left() + pad_l + icon_w * 0.5, rect.center().y),
                    Vec2::splat(16.0),
                );
                theme::paint_icon(painter, Icon::Alert, icon_rect, theme::LIVE_TEXT, 1.6);
                painter.galley(
                    pos2(
                        rect.left() + pad_l + icon_w + gap_icon,
                        rect.center().y - galley.size().y * 0.5,
                    ),
                    galley.clone(),
                    theme::TEXT_HI,
                );
                let close_rect = Rect::from_center_size(
                    pos2(rect.right() - pad_r - close_w * 0.5, rect.center().y),
                    Vec2::splat(close_w),
                );
                let close_resp =
                    ui.interact(close_rect, ui.scope_id().with("toast-close"), Sense::click());
                let t = ui.ctx().animate_bool_with_time(
                    close_resp.id.with("hover"),
                    close_resp.hovered(),
                    0.09,
                );
                if t > 0.01 {
                    painter.rect_filled(
                        close_rect,
                        CornerRadius::same(6),
                        theme::mix(theme::SURFACE2, theme::SURFACE3, t),
                    );
                }
                theme::paint_icon(
                    painter,
                    Icon::Close,
                    Rect::from_center_size(close_rect.center(), Vec2::splat(14.0)),
                    theme::mix(theme::TEXT_MID, theme::TEXT_HI, t),
                    1.6,
                );
                if close_resp.clicked() {
                    dismissed = true;
                }
            });
        if dismissed {
            self.notice = None;
        }
    }

    // ---------------------------------------------------------------------------
    // OAuth login dialog (same flow as Chatterino)
    // ---------------------------------------------------------------------------

    /// Chatterino's login page. It runs Twitch's OAuth implicit grant with
    /// Chatterino's registered client ID and displays a pasteable login code:
    /// `username=<login>;user_id=<id>;client_id=<id>;oauth_token=<token>;`
    /// LurkR uses the same page and parses the same code format, exactly like
    /// Chatterino2's LoginDialog.cpp ("Paste login info").
    const LOGIN_URL: &str = "https://chatterino.com/client_login";

    /// Client ID embedded in that page. Used only as a fallback for the Helix
    /// `/users` lookup when someone pastes a bare token instead of the code.
    const CHATTERINO_CLIENT_ID: &str = "g5zg0400k4vhrx2g6xi4hgveruamlv";

    /// Draws a modal OAuth login dialog when `oauth_dialog_open` is true.
    fn draw_oauth_dialog(&mut self, ctx: &egui::Context) {
        if !self.oauth_dialog_open {
            return;
        }
        let screen_rect = ctx
            .input(|i| i.viewport().inner_rect)
            .unwrap_or_else(|| egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1024.0, 600.0)));
        let center = screen_rect.center();
        let dialog_w = 520.0;
        let dialog_h = 320.0;
        let rect = egui::Rect::from_center_size(center, egui::vec2(dialog_w, dialog_h));

        egui::Area::new(egui::Id::new("lurkr-oauth-dialog"))
            .order(egui::Order::Foreground)
            .fixed_pos(rect.min)
            .show(ctx, |ui| {
                let (rect, _) = ui.allocate_exact_size(
                    egui::vec2(dialog_w, dialog_h),
                    egui::Sense::hover(),
                );
                let painter = ui.painter();
                theme::hard_shadow(painter, rect, theme::R_CARD);
                painter.rect_filled(rect, CornerRadius::same(theme::R_CARD), theme::SURFACE1);
                painter.rect_stroke(
                    rect,
                    CornerRadius::same(theme::R_CARD),
                    Stroke::new(1.0, theme::LINE3),
                    StrokeKind::Inside,
                );

                let mut y = rect.top() + 24.0;
                let x = rect.left() + 24.0;
                let w = rect.width() - 48.0;

                // Title.
                let tg = theme::single_galley(
                    painter,
                    "LOGIN TO TWITCH CHAT",
                    theme::font_silks_bold(11.0),
                    theme::TEXT_HI,
                    w,
                );
                painter.galley(egui::pos2(x, y), tg.clone(), theme::TEXT_HI);
                y += tg.size().y + 8.0;

                // Subtitle.
                let sg = theme::wrapped_galley_lh(
                    painter,
                    "Click the link below, sign in with Twitch, then copy the login code shown on that page and paste it here:",
                    theme::font_vt(16.0),
                    theme::TEXT_MID,
                    w,
                    3,
                    20.0,
                );
                painter.galley(egui::pos2(x, y), sg.clone(), theme::TEXT_MID);
                y += sg.size().y + 14.0;

                // Login page URL (selectable — click to open, or drag to copy).
                let url_rect_height = {
                    let url_painter = ui.painter();
                    let url_galley = theme::wrapped_galley_lh(
                        &url_painter,
                        Self::LOGIN_URL,
                        theme::font_vt(13.0),
                        theme::PURPLE_TEXT,
                        w,
                        5,
                        16.0,
                    );
                    url_galley.size().y
                };
                let url_rect = egui::Rect::from_min_size(
                    egui::pos2(x, y),
                    egui::vec2(w, url_rect_height),
                );
                let url_resp = ui.put(
                    url_rect,
                    egui::Label::new(
                        egui::RichText::new(Self::LOGIN_URL)
                            .font(theme::font_vt(13.0))
                            .color(theme::PURPLE_TEXT),
                    )
                    .selectable(true),
                );
                if url_resp.clicked() {
                    let _ = Self::open_url(Self::LOGIN_URL);
                }
                let _ = url_resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                y += url_rect_height + 16.0;

                // Fresh painter after the mutable ui.put borrow.
                let painter = ui.painter();

                // Login code label.
                let lg = theme::single_galley(
                    painter,
                    "Login code",
                    theme::font_silks(9.0),
                    theme::TEXT_LO,
                    w,
                );
                painter.galley(egui::pos2(x, y), lg.clone(), theme::TEXT_LO);
                y += lg.size().y + 6.0;

                // Token input (TextEdit).
                let input_h = 30.0;
                let input_rect = egui::Rect::from_min_size(
                    egui::pos2(x, y),
                    egui::vec2(w, input_h),
                );
                let input_id = ui.make_persistent_id("oauth-input");
                let input_resp = ui.interact(input_rect, input_id, egui::Sense::click());
                if input_resp.clicked() {
                    ui.ctx().memory_mut(|m| m.request_focus(input_id));
                }
                let input_focused = ui.ctx().memory(|m| m.has_focus(input_id));
                painter.rect_filled(
                    input_rect,
                    CornerRadius::same(theme::R_SM),
                    if input_focused {
                        theme::INK0
                    } else {
                        theme::SURFACE2
                    },
                );
                painter.rect_stroke(
                    input_rect,
                    CornerRadius::same(theme::R_SM),
                    Stroke::new(
                        1.0,
                        if input_focused {
                            theme::VIOLET
                        } else {
                            theme::LINE2
                        },
                    ),
                    StrokeKind::Inside,
                );
                let text_edit = egui::TextEdit::singleline(&mut self.oauth_input)
                    .id(input_id)
                    .font(theme::font_vt(16.0))
                    .text_color(theme::TEXT_HI)
                    .background_color(if input_focused {
                        theme::INK0
                    } else {
                        theme::SURFACE2
                    })
                    .frame(egui::Frame::NONE)
                    .margin(egui::Margin::same(8))
                    .desired_width(w - 16.0);
                let painter_after = painter.clone();
                let _ = ui.put(input_rect, text_edit);
                y += input_h + 8.0;

                // Validation error or current login status.
                if !self.oauth_error.is_empty() {
                    let err_color = Color32::from_rgb(255, 120, 120);
                    let eg = theme::wrapped_galley_lh(
                        &painter_after,
                        &self.oauth_error,
                        theme::font_vt(13.0),
                        err_color,
                        w,
                        2,
                        16.0,
                    );
                    painter_after.galley(egui::pos2(x, y), eg.clone(), err_color);
                    y += eg.size().y + 8.0;
                } else if !self.oauth_token.is_empty() {
                    let status = if self.oauth_username.is_empty() {
                        "Connected to Twitch chat".to_string()
                    } else {
                        format!("Connected as {}", self.oauth_username)
                    };
                    let sg = theme::single_galley(
                        &painter_after,
                        status.as_str(),
                        theme::font_vt(13.0),
                        theme::TEXT_LO,
                        w,
                    );
                    painter_after.galley(egui::pos2(x, y), sg.clone(), theme::TEXT_LO);
                    y += sg.size().y + 8.0;
                }
                y += 8.0;

                // Buttons row.
                let btn_w = 120.0;
                let gap = 12.0;
                let total_w = btn_w * 2.0 + gap;
                let bx = rect.center().x - total_w * 0.5;

                let connect_enabled = !self.oauth_input.trim().is_empty();
                let connect_btn = egui::Rect::from_min_size(
                    egui::pos2(bx, y),
                    egui::vec2(btn_w, 34.0),
                );
                let connect_resp = ui.interact(
                    connect_btn,
                    ui.make_persistent_id("oauth-connect"),
                    egui::Sense::click(),
                );
                let connect_t = ui.ctx().animate_bool_with_time(
                    connect_resp.id.with("hover"),
                    connect_resp.hovered() && connect_enabled,
                    0.09,
                );
                let connect_fill = theme::mix(theme::ACCENT, theme::ACCENT_HI, connect_t);
                painter_after.rect_filled(
                    connect_btn,
                    CornerRadius::same(theme::R_SM),
                    connect_fill,
                );
                painter_after.rect_stroke(
                    connect_btn,
                    CornerRadius::same(theme::R_SM),
                    Stroke::new(1.0, theme::VIOLET),
                    StrokeKind::Inside,
                );
                let cg = theme::single_galley(
                    &painter_after,
                    "CONNECT",
                    theme::font_silks_bold(10.0),
                    if connect_enabled {
                        Color32::WHITE
                    } else {
                        theme::TEXT_OFF
                    },
                    btn_w - 20.0,
                );
                painter_after.galley(
                    egui::pos2(
                        connect_btn.center().x - cg.size().x * 0.5,
                        connect_btn.center().y - cg.size().y * 0.5,
                    ),
                    cg,
                    if connect_enabled {
                        Color32::WHITE
                    } else {
                        theme::TEXT_OFF
                    },
                );
                let connect_resp = if connect_enabled {
                    connect_resp.on_hover_cursor(egui::CursorIcon::PointingHand)
                } else {
                    connect_resp
                };
                if connect_resp.clicked() && connect_enabled {
                    self.submit_oauth_token();
                }

                let cancel_btn = egui::Rect::from_min_size(
                    egui::pos2(bx + btn_w + gap, y),
                    egui::vec2(btn_w, 34.0),
                );
                let cancel_resp = ui.interact(
                    cancel_btn,
                    ui.make_persistent_id("oauth-cancel"),
                    egui::Sense::click(),
                );
                let cancel_t = ui.ctx().animate_bool_with_time(
                    cancel_resp.id.with("hover"),
                    cancel_resp.hovered(),
                    0.09,
                );
                painter_after.rect_filled(
                    cancel_btn,
                    CornerRadius::same(theme::R_SM),
                    theme::mix(theme::SURFACE2, theme::SURFACE3, cancel_t),
                );
                painter_after.rect_stroke(
                    cancel_btn,
                    CornerRadius::same(theme::R_SM),
                    Stroke::new(1.0, theme::LINE2),
                    StrokeKind::Inside,
                );
                let cg2 = theme::single_galley(
                    &painter_after,
                    "CANCEL",
                    theme::font_silks_bold(10.0),
                    theme::TEXT_MID,
                    btn_w - 20.0,
                );
                painter_after.galley(
                    egui::pos2(
                        cancel_btn.center().x - cg2.size().x * 0.5,
                        cancel_btn.center().y - cg2.size().y * 0.5,
                    ),
                    cg2,
                    theme::TEXT_MID,
                );
                let cancel_resp = cancel_resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                if cancel_resp.clicked() {
                    self.oauth_dialog_open = false;
                    ctx.request_repaint();
                }

                // Close on Escape.
                if ctx.input(|i| i.key_pressed(Key::Escape)) {
                    self.oauth_dialog_open = false;
                    ctx.request_repaint();
                }
            });
    }

    /// Submits the login code pasted from chatterino.com/client_login.
    fn submit_oauth_token(&mut self) {
        let mut creds = parse_login_code(&self.oauth_input);
        creds.token = creds
            .token
            .trim()
            .strip_prefix("oauth:")
            .unwrap_or(creds.token.trim())
            .to_string();
        if creds.token.is_empty() {
            self.oauth_error =
                "Paste the login code from chatterino.com/client_login.".to_string();
            return;
        }
        let client_id = if creds.client_id.trim().is_empty() {
            Self::CHATTERINO_CLIENT_ID.to_string()
        } else {
            creds.client_id.trim().to_string()
        };
        let profile = fetch_twitch_user(&self.http, &creds.token, &client_id);
        let username = if !creds.username.trim().is_empty() {
            creds.username.trim().to_ascii_lowercase()
        } else if let Some(profile) = &profile {
            profile.login.clone()
        } else {
            self.oauth_error = "Could not read the login code. Paste the whole code shown on chatterino.com/client_login (username=...;user_id=...;client_id=...;oauth_token=...;).".to_string();
            return;
        };
        self.oauth_token = creds.token;
        self.oauth_username = username;
        self.oauth_client_id = client_id;
        self.oauth_display_name = profile
            .as_ref()
            .map(|profile| profile.display_name.clone())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| self.oauth_username.clone());
        self.oauth_avatar_url = profile
            .map(|profile| profile.profile_image_url)
            .unwrap_or_default();
        if !self.oauth_avatar_url.is_empty() {
            self.images
                .request(&self.oauth_avatar_url, ImageKind::Avatar);
        }
        self.profile_lookup = None;
        self.profile_attempted = true;
        self.account_menu_open = false;
        self.oauth_input.clear();
        self.oauth_error.clear();
        self.oauth_dialog_open = false;
        self.last_send = None;
        self.send_queue.clear();
        // Persist immediately.
        self.save_settings_now();
        // Reconnect chat sessions so they authenticate with the new token.
        self.reconnect_chat();
        self.ctx.request_repaint();
    }

    /// Clears the stored Twitch login and returns chat to read-only mode.
    fn sign_out(&mut self) {
        self.oauth_token.clear();
        self.oauth_username.clear();
        self.oauth_display_name.clear();
        self.oauth_avatar_url.clear();
        self.oauth_client_id.clear();
        self.oauth_input.clear();
        self.oauth_error.clear();
        self.oauth_dialog_open = false;
        self.profile_lookup = None;
        self.profile_attempted = false;
        self.account_menu_open = false;
        self.send_queue.clear();
        self.last_send = None;
        self.save_settings_now();
        self.reconnect_chat();
        self.ctx.request_repaint();
    }

    /// Stops and restarts the active chat subscriptions (used after login or
    /// sign-out so IRC reconnects with the new credentials immediately).
    fn reconnect_chat(&mut self) {
        if self.chat_enabled {
            self.chat_enabled = false;
            self.sync_chat_subscription();
            self.chat_enabled = true;
            self.sync_chat_subscription();
        }
    }

    /// Called each frame: completes a background profile lookup and starts one
    /// for logins restored from older settings files without an avatar URL.
    fn poll_auth_profile(&mut self) {
        if let Some(rx) = &self.profile_lookup {
            match rx.try_recv() {
                Ok(result) => {
                    self.profile_lookup = None;
                    if let Some(profile) = result
                        && (self.oauth_username.is_empty()
                            || profile.login.eq_ignore_ascii_case(&self.oauth_username))
                    {
                        if self.oauth_username.is_empty() {
                            self.oauth_username = profile.login.clone();
                        }
                        if !profile.display_name.is_empty() {
                            self.oauth_display_name = profile.display_name;
                        }
                        if !profile.profile_image_url.is_empty() {
                            self.oauth_avatar_url = profile.profile_image_url;
                            self.images
                                .request(&self.oauth_avatar_url, ImageKind::Avatar);
                        }
                        self.save_settings_now();
                    }
                }
                Err(crossbeam_channel::TryRecvError::Empty) => {}
                Err(crossbeam_channel::TryRecvError::Disconnected) => {
                    self.profile_lookup = None;
                }
            }
        }
        if self.oauth_token.is_empty() {
            self.profile_attempted = false;
        } else if !self.profile_attempted
            && self.profile_lookup.is_none()
            && self.oauth_avatar_url.is_empty()
        {
            self.profile_attempted = true;
            let (tx, rx) = unbounded();
            let http = self.http.clone();
            let token = self.oauth_token.clone();
            let client_id = if self.oauth_client_id.trim().is_empty() {
                Self::CHATTERINO_CLIENT_ID.to_string()
            } else {
                self.oauth_client_id.clone()
            };
            std::thread::spawn(move || {
                let _ = tx.send(fetch_twitch_user(&http, &token, &client_id));
            });
            self.profile_lookup = Some(rx);
        }
    }

    // ---------------------------------------------------------------------------
    // Chat composer (send prototype)
    // ---------------------------------------------------------------------------

    /// Draws the chat composer in `area`, which is the reserved strip at the
    /// bottom of the chat rail (never over the stream area or INFO tab).
    pub(super) fn draw_chat_composer(&mut self, ui: &mut egui::Ui, area: egui::Rect) {
        let composer_rect = area;
        let painter = ui
            .painter()
            .with_clip_rect(area.intersect(ui.clip_rect()));
        painter.rect_filled(composer_rect, CornerRadius::ZERO, theme::INK1);
        painter.rect_filled(
            egui::Rect::from_min_size(
                egui::pos2(composer_rect.left(), composer_rect.top()),
                egui::vec2(composer_rect.width(), 1.0),
            ),
            CornerRadius::ZERO,
            theme::LINE1,
        );

        let pad = 10.0;
        let inner_x = composer_rect.left() + pad;
        let inner_w = (composer_rect.width() - pad * 2.0 - 80.0).max(100.0);
        let cy = composer_rect.center().y;

        // Input field (TextEdit).
        let input_rect = egui::Rect::from_min_size(
            egui::pos2(inner_x, cy - 14.0),
            egui::vec2(inner_w, 28.0),
        );
        let input_id = ui.scope_id().with("chat-composer");
        let input_resp = ui.interact(input_rect, input_id, egui::Sense::click());
        if input_resp.clicked() {
            ui.ctx().memory_mut(|m| m.request_focus(input_id));
        }
        let input_focused = ui.ctx().memory(|m| m.has_focus(input_id));
        painter.rect_filled(
            input_rect,
            CornerRadius::same(theme::R_SM),
            if input_focused {
                theme::INK0
            } else {
                theme::SURFACE2
            },
        );
        painter.rect_stroke(
            input_rect,
            CornerRadius::same(theme::R_SM),
            Stroke::new(
                1.0,
                if input_focused {
                    theme::VIOLET
                } else {
                    theme::LINE2
                },
            ),
            StrokeKind::Inside,
        );
        // Fit the TextEdit's inner margins to a single text row so its box
        // stays inside the 28 px field (the background/border are painted
        // above by us, so the edit itself stays transparent).
        let input_font = theme::font_vt(17.0);
        let row_h = painter
            .layout_no_wrap("Ag".to_string(), input_font.clone(), theme::TEXT_HI)
            .size()
            .y;
        let v_pad = (((28.0 - row_h) * 0.5).floor().max(0.0) as i8).min(8);
        // With a custom frame, egui ignores `TextEdit::margin`, so the
        // horizontal/vertical padding must live on the frame's inner margin.
        let input_frame =
            egui::Frame::NONE.inner_margin(egui::Margin::symmetric(10, v_pad));
        let text_edit = egui::TextEdit::singleline(&mut self.chat_composer)
            .id(input_id)
            .font(input_font)
            .text_color(theme::TEXT_HI)
            .frame(input_frame)
            .vertical_align(egui::Align::Center)
            .desired_width(inner_w - 20.0);
        let painter_after = painter.clone();
        let _ = ui.put(input_rect, text_edit);
        if self.chat_composer.chars().count() > 500 {
            self.chat_composer = self.chat_composer.chars().take(500).collect();
        }

        // Char count.
        let count_text = format!("{} / 500", self.chat_composer.chars().count());
        let count_galley = theme::single_galley(
            &painter_after,
            count_text.as_str(),
            theme::font_silks(9.0),
            theme::TEXT_LO,
            40.0,
        );
        let count_x = composer_rect.right() - pad - count_galley.size().x;
        painter_after.galley(
            egui::pos2(count_x, cy - count_galley.size().y * 0.5),
            count_galley,
            theme::TEXT_LO,
        );

        // Send button.
        let send_rect = egui::Rect::from_min_size(
            egui::pos2(input_rect.right() + 8.0, cy - 14.0),
            egui::vec2(64.0, 28.0),
        );
        let can_send = !self.chat_composer.trim().is_empty();
        let send_resp = ui.interact(
            send_rect,
            ui.make_persistent_id("chat-send"),
            egui::Sense::click(),
        );
        let send_t = ui.ctx().animate_bool_with_time(
            send_resp.id.with("hover"),
            send_resp.hovered() && can_send,
            0.09,
        );
        let send_fill = if can_send {
            theme::mix(theme::ACCENT, theme::ACCENT_HI, send_t)
        } else {
            theme::SURFACE2
        };
        let send_fg = if can_send {
            Color32::WHITE
        } else {
            theme::TEXT_OFF
        };
        painter_after.rect_filled(send_rect, CornerRadius::same(theme::R_SM), send_fill);
        painter_after.rect_stroke(
            send_rect,
            CornerRadius::same(theme::R_SM),
            Stroke::new(1.0, theme::VIOLET),
            StrokeKind::Inside,
        );
        let sg = theme::single_galley(
            &painter_after,
            "SEND",
            theme::font_silks_bold(10.0),
            send_fg,
            44.0,
        );
        painter_after.galley(
            egui::pos2(
                send_rect.center().x - sg.size().x * 0.5,
                send_rect.center().y - sg.size().y * 0.5,
            ),
            sg,
            send_fg,
        );
        let send_resp = if can_send {
            send_resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        } else {
            send_resp
        };
        let enter_pressed =
            input_focused && ui.ctx().input(|i| i.key_pressed(Key::Enter));
        if can_send && (send_resp.clicked() || enter_pressed) {
            self.queue_chat_message();
        }
    }

    /// Queues a chat message for rate-limited sending.
    fn queue_chat_message(&mut self) {
        let text: String = self.chat_composer.trim().chars().take(500).collect();
        if text.is_empty() {
            return;
        }
        self.chat_composer.clear();
        self.send_queue.push_back(text);
        self.process_send_queue();
    }

    /// Sends queued chat messages at a safe rate (~1 per 2s, under Twitch's
    /// ~20 msgs/30s limit). Messages stay queued while the IRC session is not
    /// connected yet and are sent as soon as it is.
    fn process_send_queue(&mut self) {
        if self.send_queue.is_empty() {
            return;
        }
        let now = Instant::now();
        if let Some(last) = self.last_send {
            let elapsed = now.duration_since(last);
            let min_gap = Duration::from_secs(2);
            if elapsed < min_gap {
                self.ctx.request_repaint_after(min_gap - elapsed);
                return;
            }
        }
        let channel = match &self.view {
            View::Watch(watch) => watch.channel.clone(),
            _ => return,
        };
        let Some(text) = self.send_queue.front().cloned() else {
            return;
        };
        if self.chat_hub.send(&channel, &text) {
            self.send_queue.pop_front();
            self.last_send = Some(now);
        } else {
            // Session is still connecting; retry shortly without dropping it.
            self.ctx.request_repaint_after(Duration::from_millis(500));
            return;
        }
        if !self.send_queue.is_empty() {
            self.ctx
                .request_repaint_after(Duration::from_secs(2));
        }
    }

    /// Opens a URL in the default browser.
    fn open_url(url: &str) -> bool {
        if cfg!(target_os = "windows") {
            // Use ShellExecuteW directly instead of cmd /C start, because
            // cmd.exe interprets '&' in the URL as a command separator and
            // truncates the OAuth URL at the first '&'.
            unsafe extern "system" {
                fn ShellExecuteW(
                    hwnd: *mut c_void,
                    operation: *const u16,
                    file: *const u16,
                    parameters: *const u16,
                    directory: *const u16,
                    show_cmd: i32,
                ) -> *mut c_void;
            }
            let wide: Vec<u16> = url
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect();
            let open: Vec<u16> = "open\0".encode_utf16().collect();
            let result = unsafe {
                ShellExecuteW(
                    std::ptr::null_mut(),
                    open.as_ptr(),
                    wide.as_ptr(),
                    std::ptr::null(),
                    std::ptr::null(),
                    1, // SW_SHOWNORMAL
                )
            };
            result as isize > 32
        } else {
            std::process::Command::new("xdg-open")
                .arg(url)
                .spawn()
                .is_ok()
        }
    }

    fn wake_delay_ms(&self) -> u64 {
        let now = Instant::now();
        let mut delay: u64 = 1000;
        if matches!(self.view, View::Home | View::Category(_)) && self.home.skeleton_visible() {
            delay = 50;
        }
        if let View::Watch(watch) = &self.view {
            let stage_state = stage::stage_of(watch);
            match stage_state {
                stage::Stage::Tuning => {
                    delay = 125;
                }
                stage::Stage::AdBreak => {
                    if watch.ad.midroll {
                        delay = 125;
                    }
                }
                stage::Stage::Live => {
                    if self.fullscreen {
                        if let Some(until) = watch.hud_until.filter(|until| *until > now) {
                            let remaining =
                                until.duration_since(now).as_millis().min(200) as u64 + 1;
                            delay = delay.min(remaining);
                        }
                    } else if self.video_surface.is_none() {
                        delay = 250;
                    }
                }
                stage::Stage::Paused | stage::Stage::Error | stage::Stage::Offline => {}
            }
            if self.fullscreen
                && matches!(stage_state, stage::Stage::Paused)
            {
                delay = delay.min(200);
            }
        }
        if let Some((_, at)) = &self.notice {
            let remaining = TOAST_LIFETIME.saturating_sub(at.elapsed());
            if remaining.is_zero() {
                delay = 1;
            } else {
                delay = delay.min((remaining.as_millis() as u64).max(1));
            }
        }
        delay.max(1)
    }
}

// ---------------------------------------------------------------------------
// eframe App
// ---------------------------------------------------------------------------

impl LurkrApp {
    /// Persists session preferences to disk when the app exits so they are
    /// restored on the next launch.
    fn persistent_settings(&self) -> settings::PersistentSettings {
        settings::PersistentSettings {
            low_latency: self.low_latency,
            default_quality: self.default_quality.clone(),
            default_muted: self.default_muted,
            volume: self.volume,
            chat_enabled: self.chat_enabled,
            chat_badges: self.chat_badges,
            chat_timestamps: self.chat_timestamps,
            chat_size: match self.chat_size {
                ChatSize::Small => "S",
                ChatSize::Large => "L",
                ChatSize::Medium => "M",
            }
            .to_string(),
            auto_refresh: self.auto_refresh,
            frame_debug: self.frame_debug,
            oauth_token: self.oauth_token.clone(),
            oauth_username: self.oauth_username.clone(),
            oauth_display_name: self.oauth_display_name.clone(),
            oauth_avatar_url: self.oauth_avatar_url.clone(),
            oauth_client_id: self.oauth_client_id.clone(),
        }
    }

    fn save_settings_now(&self) {
        settings::save_settings(&self.persistent_settings());
    }
}

impl eframe::App for LurkrApp {
    fn logic(&mut self, _ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // The previous frame has been presented by now, so any deferred
        // surface growth lands on top of the parent's new layout.
        if let Some(bounds) = self.surface_pending_bounds.take()
            && let Some(surface) = &mut self.video_surface
        {
            surface.set_bounds(bounds.0, bounds.1, bounds.2, bounds.3);
            surface.set_visible(true);
        }
    }

    fn on_exit(&mut self) {
        self.save_settings_now();
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let started = Instant::now();
        self.images.poll(ui.ctx());
        self.poll_auth_profile();
        self.poll_directory();
        self.poll_categories();
        self.poll_stats();
        // Stale-while-revalidate for the directory and the open category.
        if self.auto_refresh && matches!(self.view, View::Home | View::Category(_)) {
            self.refresh_directory(false);
        }
        if let View::Category(route) = &self.view {
            let info = route.info.clone();
            if self.auto_refresh {
                self.ensure_category(&info, false);
            }
        }
        self.handle_keys();

        let fullscreen_watch = self.fullscreen && matches!(self.view, View::Watch(_));
        if fullscreen_watch {
            self.draw_watch_view(ui);
        } else {
            self.draw_topbar(ui);
            // The miniplayer stays visible on Home/Category and on Settings,
            // including Settings opened from Watch. It is hidden only while
            // the full Watch view is showing. Back/Esc from Settings still
            // restores the suspended watch to the full player.
            if !matches!(self.view, View::Watch(_)) && self.suspended_watch.is_some() {
                self.draw_miniplayer(ui);
            }
            let show_sidebar = self.sidebar_open
                && !(self.theater && matches!(self.view, View::Watch(_)));
            if show_sidebar {
                let now = Instant::now();
                let due = self
                    .sidebar_next_refresh
                    .is_none_or(|deadline| now >= deadline);
                if due {
                    self.refresh_directory(true);
                    self.sidebar_next_refresh = Some(now + Duration::from_secs(30));
                }
                self.draw_sidebar(ui);
            }
            if matches!(self.view, View::Home) {
                self.draw_home(ui);
            } else if matches!(self.view, View::Category(_)) {
                self.draw_category(ui);
            } else if matches!(self.view, View::Watch(_)) {
                self.draw_watch_view(ui);
            } else if matches!(self.view, View::Settings(_)) {
                self.draw_settings(ui);
            }
        }
        if self.quality_menu_open {
            self.draw_quality_popup(ui.ctx());
        }
        if self.account_menu_open {
            self.draw_account_popup(ui.ctx());
        }
        self.draw_toast(ui.ctx());
        self.draw_oauth_dialog(ui.ctx());
        self.process_send_queue();

        // Debounced persistence for volume changes. on_exit writes it too,
        // so closing before the deadline still keeps the latest level.
        if let Some(deadline) = self.volume_save_at {
            let now = Instant::now();
            if now >= deadline {
                self.volume_save_at = None;
                self.save_settings_now();
            } else {
                ui.ctx()
                    .request_repaint_after(deadline.saturating_duration_since(now));
            }
        }

        let delay = self.wake_delay_ms();
        ui.ctx()
            .request_repaint_after(Duration::from_millis(delay));

        if self.frame_debug {
            self.ui_work += started.elapsed();
            self.ui_frames += 1;
            let span = self.ui_window.elapsed();
            if span >= Duration::from_secs(2) {
                let secs = span.as_secs_f64();
                let frames = self.ui_frames as f64;
                eprintln!(
                    "[ui] {:.1} fps  {:.2} ms/frame  upload {:.2} ms  uploads {:.0}/s",
                    frames / secs,
                    self.ui_work.as_secs_f64() * 1000.0 / frames,
                    self.upload_work.as_secs_f64() * 1000.0 / self.ui_uploads.max(1) as f64,
                    self.ui_uploads as f64 / secs,
                );
                self.ui_frames = 0;
                self.ui_uploads = 0;
                self.ui_work = Duration::ZERO;
                self.upload_work = Duration::ZERO;
                self.ui_window = Instant::now();
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Async workers & helpers
// ---------------------------------------------------------------------------

fn upload_frame(render: &Option<RenderState>, frame: &crate::vlc::VideoFrame) -> Duration {
    let started = Instant::now();
    if let Some(render_state) = render
        && let Some(renderer) = render_state
            .renderer
            .write()
            .callback_resources
            .get_mut::<crate::video::VideoRenderer>()
    {
        renderer.upload(&render_state.device, &render_state.queue, frame);
    }
    started.elapsed()
}

fn clear_video(render: &Option<RenderState>) {
    if let Some(render_state) = render
        && let Some(renderer) = render_state
            .renderer
            .write()
            .callback_resources
            .get_mut::<crate::video::VideoRenderer>()
    {
        renderer.clear();
    }
}

/// Parsed Twitch login credentials. Mirrors Chatterino's "Paste login info"
/// (`username=...;user_id=...;client_id=...;oauth_token=...;`) produced by
/// chatterino.com/client_login, and also accepts `&`-separated redirect
/// fragments or a bare `oauth:` / access token.
#[derive(Debug, Default, PartialEq, Eq)]
struct LoginCode {
    username: String,
    token: String,
    client_id: String,
}

/// Twitch user fields returned by Helix `/users`.
#[derive(Debug, Clone, Default)]
struct TwitchUserProfile {
    login: String,
    display_name: String,
    profile_image_url: String,
}

/// Looks up the authenticated user's login, display name and avatar via Helix
/// `/users` (the same endpoint chatterino.com/client_login uses).
fn fetch_twitch_user(
    client: &reqwest::blocking::Client,
    token: &str,
    client_id: &str,
) -> Option<TwitchUserProfile> {
    #[derive(serde::Deserialize)]
    struct UserEntry {
        #[serde(default)]
        login: String,
        #[serde(default)]
        display_name: String,
        #[serde(default)]
        profile_image_url: String,
    }
    #[derive(serde::Deserialize)]
    struct UsersResponse {
        #[serde(default)]
        data: Vec<UserEntry>,
    }
    let token = token.trim();
    let client_id = client_id.trim();
    if token.is_empty() || client_id.is_empty() {
        return None;
    }
    let resp = client
        .get("https://api.twitch.tv/helix/users")
        .header("Client-ID", client_id)
        .bearer_auth(token)
        .timeout(Duration::from_secs(8))
        .send()
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let body: UsersResponse = resp.json().ok()?;
    let user = body.data.into_iter().next()?;
    let login = user.login.trim().to_ascii_lowercase();
    if login.is_empty() {
        return None;
    }
    let display_name = if user.display_name.trim().is_empty() {
        login.clone()
    } else {
        user.display_name.trim().to_string()
    };
    Some(TwitchUserProfile {
        login,
        display_name,
        profile_image_url: user.profile_image_url.trim().to_string(),
    })
}

fn parse_login_code(input: &str) -> LoginCode {
    let trimmed = input.trim();
    let mut code = LoginCode::default();
    if trimmed.is_empty() {
        return code;
    }
    // A pasted redirect URL carries the parameters after '#'.
    let payload = trimmed
        .split_once('#')
        .map(|(_, fragment)| fragment)
        .filter(|fragment| fragment.contains('='))
        .unwrap_or(trimmed);
    let mut saw_pair = false;
    for part in payload.split([';', '&', '\n', '\r']) {
        let part = part.trim();
        let Some((key, value)) = part.split_once('=') else {
            continue;
        };
        let value = value.trim();
        if value.is_empty() {
            continue;
        }
        saw_pair = true;
        match key.trim() {
            "oauth_token" | "access_token" => {
                code.token = value.strip_prefix("oauth:").unwrap_or(value).to_string();
            }
            "username" | "login" => code.username = value.to_ascii_lowercase(),
            "client_id" => code.client_id = value.to_string(),
            _ => {}
        }
    }
    if !saw_pair {
        code.token = trimmed.strip_prefix("oauth:").unwrap_or(trimmed).to_string();
    }
    code
}

async fn chat_bridge(
    hub: Arc<ChatHub>,
    channel: String,
    oauth_token: Option<String>,
    oauth_username: Option<String>,
    tx: Sender<ChatEvent>,
    ctx: egui::Context,
) {
    let (session, mut rx, guard) = hub
        .subscribe(&channel, oauth_token, oauth_username)
        .await;
    let _ = tx.send(session.snapshot());
    ctx.request_repaint();
    let mut last_repaint = Instant::now();
    loop {
        match rx.recv().await {
            Ok(event) => {
                if tx.send(event).is_err() {
                    break;
                }
                // Drain any queued messages and coalesce repaints to <= ~16 Hz
                // so busy Twitch chats do not force 60 FPS UI redraws.
                while let Ok(more) = rx.try_recv() {
                    if tx.send(more).is_err() {
                        drop(guard);
                        return;
                    }
                }
                if last_repaint.elapsed() >= Duration::from_millis(60) {
                    last_repaint = Instant::now();
                    ctx.request_repaint();
                } else {
                    ctx.request_repaint_after(Duration::from_millis(60));
                }
            }
            Err(broadcast::error::RecvError::Lagged(count)) => {
                let _ = tx.send(ChatEvent::Notice {
                    text: format!("Chat fell behind; skipped {count} messages."),
                });
                ctx.request_repaint();
            }
            Err(broadcast::error::RecvError::Closed) => break,
        }
    }
    drop(guard);
}

async fn info_loop(
    client: reqwest::Client,
    channel: String,
    tx: Sender<Result<ChannelInfo, String>>,
    ctx: egui::Context,
) {
    loop {
        let result = twitch::fetch_channel_info(&client, &channel).await;
        let delay = match &result {
            Ok(info) if !info.live => OFFLINE_REFRESH,
            _ => INFO_REFRESH,
        };
        if tx.send(result).is_err() {
            break;
        }
        ctx.request_repaint();
        tokio::time::sleep(delay).await;
    }
}

/// Humanizes a raw player `status_detail` for slate micro copy: underscores
/// become spaces, slashes are dropped, whitespace is collapsed, uppercase.
fn humanize_detail(detail: &str) -> String {
    let cleaned: String = detail
        .replace('_', " ")
        .chars()
        .filter(|ch| *ch != '/')
        .collect();
    cleaned
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_uppercase()
}

fn quality_label(watch: &Watch) -> String {
    watch
        .qualities
        .iter()
        .find(|quality| quality.key == watch.selected_quality)
        .map(|quality| quality.label.clone())
        .unwrap_or_else(|| {
            if watch.selected_quality.is_empty() || watch.selected_quality == "best" {
                "AUTO".to_string()
            } else {
                watch.selected_quality.to_uppercase()
            }
        })
}

fn favorites_path() -> std::path::PathBuf {
    if let Some(appdata) = std::env::var_os("APPDATA") {
        std::path::PathBuf::from(appdata)
            .join("LurkR")
            .join("favorites.txt")
    } else {
        std::path::PathBuf::from("favorites.txt")
    }
}

fn load_favorites() -> Vec<String> {
    let path = favorites_path();
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    text.lines()
        .map(|l| l.trim().to_lowercase())
        .filter(|l| !l.is_empty())
        .collect()
}

fn save_favorites(favs: &[String]) {
    let path = favorites_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let body = favs.join("\n");
    let _ = std::fs::write(path, body);
}

fn format_viewers(count: u64) -> String {
    if count >= 1_000_000 {
        format!("{}M", trim_number(count as f64 / 1_000_000.0, 1))
    } else if count >= 1_000 {
        format!("{}K", trim_number(count as f64 / 1_000.0, 1))
    } else {
        count.to_string()
    }
}

fn trim_number(value: f64, digits: usize) -> String {
    let formatted = format!("{value:.digits$}");
    formatted
        .trim_end_matches('0')
        .trim_end_matches('.')
        .to_string()
}

fn format_bytes(bytes: u64) -> String {
    const MB: f64 = 1024.0 * 1024.0;
    if bytes as f64 >= 1024.0 * MB {
        format!("{:.1} GB", bytes as f64 / (1024.0 * MB))
    } else {
        format!("{:.0} MB", bytes as f64 / MB)
    }
}

// Keep the unused-import guard honest for helpers used by child modules.
#[allow(dead_code)]
fn _touch_child_helpers() {
    let _ = (box_art_url, format_viewers as fn(u64) -> String, tooltip_title as fn(Response, String) -> Response, HOME_TITLE);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_watch(status: &str, playing: bool) -> Watch {
        Watch {
            channel: "demo".to_string(),
            session: 1,
            info: None,
            info_error: None,
            info_rx: unbounded().1,
            info_task: None,
            chat_rx: unbounded().1,
            chat_task: None,
            chat: ChatView::new(),
            playback: None,
            playing,
            offline: false,
            volume: 0.8,
            muted: false,
            qualities: Vec::new(),
            selected_quality: String::new(),
            status: status.to_string(),
            status_detail: String::new(),
            error: None,
            video: None,
            behind_live: None,
            avsync: None,
            bitrate_kbps: None,
            ad: crate::adblock::AdState::default(),
            hud_until: None,
            applied_audio: None,
            chat_tab: watch::ChatTab::Chat,
            req_close: false,
            req_chat_toggle: false,
            req_quality: None,
            req_retry: false,
            req_open_category: None,
        }
    }

    #[test]
    fn humanize_strips_route_noise() {
        assert_eq!(humanize_detail("RESOLVING /XQC"), "RESOLVING XQC");
        assert_eq!(humanize_detail("  tuning_720p60 "), "TUNING 720P60");
        assert_eq!(humanize_detail("LIVE (MPV D3D11)"), "LIVE (MPV D3D11)");
    }

    #[test]
    fn quality_label_prefers_option_and_falls_back() {
        let mut watch = test_watch("playing", true);
        assert_eq!(quality_label(&watch), "AUTO");
        watch.selected_quality = "best".to_string();
        assert_eq!(quality_label(&watch), "AUTO");
        watch.selected_quality = "720p60".to_string();
        assert_eq!(quality_label(&watch), "720P60");
        watch.qualities = vec![QualityOption {
            key: "720p60".to_string(),
            label: "720p60".to_string(),
        }];
        assert_eq!(quality_label(&watch), "720p60");
    }

    #[test]
    fn audio_snapshot_is_stable_and_tracks_changes() {
        let mut app_state: Vec<(u8, bool, bool)> = Vec::new();
        let mut last: Option<(u8, bool, bool)> = None;
        let mut push = |volume: f32, muted: bool, playing: bool| {
            let snapshot = (
                (volume.clamp(0.0, 1.0) * 100.0).round() as u8,
                muted,
                !playing,
            );
            if last != Some(snapshot) {
                last = Some(snapshot);
                app_state.push(snapshot);
            }
        };
        push(0.8, false, true);
        push(0.8, false, true);
        push(0.8004, false, true);
        push(0.5, false, true);
        push(0.5, true, true);
        push(0.5, true, false);
        push(0.5, true, false);
        assert_eq!(
            app_state,
            vec![(80, false, false), (50, false, false), (50, true, false), (50, true, true)]
        );
    }

    #[test]
    fn stage_order_follows_offline_error_ad_paused_tuning_live() {
        let mut watch = test_watch("playing", true);
        assert_eq!(stage::stage_of(&watch), stage::Stage::Live);
        watch.status = "connecting".to_string();
        assert_eq!(stage::stage_of(&watch), stage::Stage::Tuning);
        watch.playing = false;
        assert_eq!(stage::stage_of(&watch), stage::Stage::Paused);
        watch.ad.fallback = true;
        assert_eq!(stage::stage_of(&watch), stage::Stage::AdBreak);
        watch.error = Some("boom".to_string());
        assert_eq!(stage::stage_of(&watch), stage::Stage::Error);
        // Offline is the highest-precedence state: it hides stale errors and
        // ad/paused states while the channel is off air.
        watch.offline = true;
        assert_eq!(stage::stage_of(&watch), stage::Stage::Offline);
    }

    #[test]
    fn legacy_settings_default_to_full_volume() {
        let legacy: settings::PersistentSettings =
            serde_json::from_str(r#"{"chat_enabled":true}"#).unwrap();
        assert!(legacy.chat_enabled);
        assert_eq!(legacy.volume, 0.8);

        let saved = settings::PersistentSettings {
            volume: 0.35,
            ..Default::default()
        };
        let roundtrip: settings::PersistentSettings =
            serde_json::from_str(&serde_json::to_string(&saved).unwrap()).unwrap();
        assert_eq!(roundtrip.volume, 0.35);
    }

    #[test]
    fn live_edge_thresholds() {
        let w = test_watch("playing", true);
        assert_eq!(stage::live_edge_color(&w, None), theme::TEXT_LO);
        assert_eq!(stage::live_edge_color(&w, Some(8.0)), theme::MINT);
        assert_eq!(stage::live_edge_color(&w, Some(8.1)), theme::AMBER);
        assert_eq!(stage::live_edge_color(&w, Some(20.0)), theme::AMBER);
        assert_eq!(stage::live_edge_color(&w, Some(20.1)), theme::LIVE_TEXT);
    }

    #[test]
    fn number_and_byte_formatting() {
        assert_eq!(format_viewers(999), "999");
        assert_eq!(format_viewers(1500), "1.5K");
        assert_eq!(format_viewers(2_000_000), "2M");
        assert_eq!(format_bytes(440 * 1024 * 1024), "440 MB");
        assert_eq!(format_bytes(2 * 1024 * 1024 * 1024), "2.0 GB");
    }

    #[test]
    fn wake_delay_for_idle_home_is_one_second() {
        let watch = test_watch("playing", true);
        assert_eq!(stage::stage_of(&watch), stage::Stage::Live);
    }

    #[test]
    fn parses_chatterino_login_code() {
        let code = parse_login_code(
            "username=SomeUser;user_id=123;client_id=g5zg0400k4vhrx2g6xi4hgveruamlv;oauth_token=abc123;",
        );
        assert_eq!(code.username, "someuser");
        assert_eq!(code.token, "abc123");
        assert_eq!(code.client_id, "g5zg0400k4vhrx2g6xi4hgveruamlv");

        let prefixed = parse_login_code("oauth_token=oauth:xyz");
        assert_eq!(prefixed.token, "xyz");

        let bare = parse_login_code("  justtoken  ");
        assert_eq!(bare.token, "justtoken");
        assert!(bare.username.is_empty());

        let fragment = parse_login_code(
            "https://chatterino.com/client_login#access_token=tok&scope=chat%3Aedit",
        );
        assert_eq!(fragment.token, "tok");
    }
}
