//! Settings view — Midnight Master Control preferences screen.
//!
//! Rendered as its own route (`View::Settings`) so the native video HWND stays
//! cleanly hidden when opened from Watch and Back / Esc returns to the exact
//! previous view (resuming any suspended stream).

use super::LurkrApp;
use crate::chatview::ChatSize;
use crate::theme::{self, Bp, Icon};
use egui::{
    Align, CentralPanel, CornerRadius, CursorIcon, Frame, Layout, Margin, Rect, ScrollArea, Sense,
    Stroke, StrokeKind, Ui, UiBuilder, Vec2, pos2, vec2,
};

const MAX_CONTENT_W: f32 = 820.0;

const QUALITY_OPTIONS: [(&str, &str); 6] = [
    ("best", "AUTO"),
    ("1080p60", "1080p60"),
    ("720p60", "720p60"),
    ("480p30", "480p30"),
    ("360p30", "360p30"),
    ("160p", "160p"),
];

const SHORTCUTS: [(&str, &str); 8] = [
    ("SPACE", "Pause / resume playback"),
    ("L", "Jump to live edge"),
    ("C", "Toggle chat rail on/off"),
    ("T", "Toggle theater mode (Watch)"),
    ("F", "Toggle fullscreen (Watch)"),
    ("ESC", "Exit fullscreen / go back / close popup"),
    ("↑ / ↓", "Move selection in quality popup"),
    ("ENTER", "Confirm quality / submit channel"),
];

impl LurkrApp {
    pub(super) fn draw_settings(&mut self, ui: &mut Ui) {
        let bp = Bp::of(ui.available_width());
        let side = bp.side_margin();
        let mut back_clicked = false;
        let mut chat_toggled = false;
        let mut chat_prefs_changed = false;

        let mut chat_enabled = self.chat_enabled;
        let mut chat_badges = self.chat_badges;
        let mut chat_timestamps = self.chat_timestamps;
        let mut chat_size = self.chat_size;
        let mut default_quality = self.default_quality.clone();
        let mut default_muted = self.default_muted;
        let mut low_latency = self.low_latency;
        let mut auto_refresh = self.auto_refresh;
        let mut frame_debug = self.frame_debug;
        let adblock_on = crate::adblock::enabled_from_env();

        CentralPanel::default()
            .frame(
                Frame::NONE
                    .fill(theme::INK1)
                    .inner_margin(Margin::ZERO),
            )
            .show(ui, |ui| {
                ScrollArea::vertical()
                    .id_salt("settings-scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let avail_w = ui.available_width();
                        let content_w = (avail_w - side * 2.0).clamp(280.0, MAX_CONTENT_W);
                        let pad_x = ((avail_w - content_w) * 0.5).max(side);

                        Frame::NONE
                            .inner_margin(Margin::symmetric(pad_x as i8, 20))
                            .show(ui, |ui| {
                                ui.set_width(content_w);

                                // Breadcrumb / back row.
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 12.0;
                                    let back = theme::button(
                                        ui,
                                        theme::Btn::secondary("BACK")
                                            .icon(Icon::ArrowLeft)
                                            .height(30.0)
                                            .pad_x(12.0),
                                    );
                                    if back.clicked() {
                                        back_clicked = true;
                                    }
                                    ui.label(theme::silks(
                                        10.0,
                                        theme::CREAM,
                                        "SETTINGS // PREFERENCES",
                                    ));
                                });

                                ui.add_space(14.0);

                                // Masthead title.
                                ui.label(theme::silks_bold(22.0, theme::TEXT_HI, "SETTINGS"));
                                ui.add_space(2.0);
                                ui.label(theme::vt(
                                    19.0,
                                    theme::TEXT_LO,
                                    "Changes apply immediately for this session.",
                                ));

                                ui.add_space(18.0);

                                // 1. CHAT card.
                                section_card(ui, "CHAT", "Native read-only IRC rail", |ui| {
                                    if toggle_row(
                                        ui,
                                        "settings-chat-enabled",
                                        "Show chat rail",
                                        "Also toggled globally with the C key.",
                                        chat_enabled,
                                    ) {
                                        chat_enabled = !chat_enabled;
                                        chat_toggled = true;
                                    }
                                    row_divider(ui);
                                    if toggle_row(
                                        ui,
                                        "settings-chat-badges",
                                        "Show badges",
                                        "Display subscriber, mod and Twitch badges inline.",
                                        chat_badges,
                                    ) {
                                        chat_badges = !chat_badges;
                                        chat_prefs_changed = true;
                                    }
                                    row_divider(ui);
                                    if toggle_row(
                                        ui,
                                        "settings-chat-timestamps",
                                        "Show timestamps",
                                        "Prefix each message with HH:MM.",
                                        chat_timestamps,
                                    ) {
                                        chat_timestamps = !chat_timestamps;
                                        chat_prefs_changed = true;
                                    }
                                    row_divider(ui);
                                    setting_row(
                                        ui,
                                        "Text size",
                                        "Transcript font size (VT323 17 / 20 / 23 px).",
                                        |ui| {
                                            ui.horizontal(|ui| {
                                                ui.spacing_mut().item_spacing.x = 6.0;
                                                for (size, label) in [
                                                    (ChatSize::Small, "S"),
                                                    (ChatSize::Medium, "M"),
                                                    (ChatSize::Large, "L"),
                                                ] {
                                                    if seg_pill(
                                                        ui,
                                                        label,
                                                        chat_size == size,
                                                        36.0,
                                                    ) {
                                                        chat_size = size;
                                                        chat_prefs_changed = true;
                                                    }
                                                }
                                            });
                                        },
                                    );
                                });

                                ui.add_space(16.0);

                                // 2. PLAYBACK card.
                                section_card(ui, "PLAYBACK", "Stream defaults & ad-blocking", |ui| {
                                    setting_row_stacked(
                                        ui,
                                        "Default quality",
                                        "Preferred stream quality when opening a new channel.",
                                        |ui| {
                                            ui.horizontal_wrapped(|ui| {
                                                ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                                                for (val, label) in QUALITY_OPTIONS {
                                                    let active =
                                                        default_quality.eq_ignore_ascii_case(val);
                                                    if seg_pill(ui, label, active, 0.0) {
                                                        default_quality = val.to_string();
                                                    }
                                                }
                                            });
                                        },
                                    );
                                    row_divider(ui);
                                    if toggle_row(
                                        ui,
                                        "settings-low-latency",
                                        "Low latency mode",
                                        "Start near the live edge and keep delay around 2s, like Twitch.",
                                        low_latency,
                                    ) {
                                        low_latency = !low_latency;
                                    }
                                    row_divider(ui);
                                    if toggle_row(
                                        ui,
                                        "settings-default-muted",
                                        "Start streams muted",
                                        "Begin newly opened channels with audio muted.",
                                        default_muted,
                                    ) {
                                        default_muted = !default_muted;
                                    }
                                    row_divider(ui);
                                    setting_row(
                                        ui,
                                        "Native ad-blocking",
                                        "Controlled via LURKR_ADBLOCK env var at launch.",
                                        |ui| {
                                            let (text, fg, bg, border) = if adblock_on {
                                                (
                                                    "ACTIVE",
                                                    theme::MINT,
                                                    theme::MINT_SOFT,
                                                    theme::alpha(theme::MINT, 90),
                                                )
                                            } else {
                                                (
                                                    "OFF",
                                                    theme::TEXT_LO,
                                                    theme::SURFACE2,
                                                    theme::LINE2,
                                                )
                                            };
                                            status_pill(ui, text, fg, bg, border);
                                        },
                                    );
                                });

                                ui.add_space(16.0);

                                // 3. INTERFACE card.
                                section_card(ui, "INTERFACE", "Directory & diagnostics", |ui| {
                                    if toggle_row(
                                        ui,
                                        "settings-auto-refresh",
                                        "Auto-refresh directory",
                                        "Poll Home and Category feeds every 60 seconds.",
                                        auto_refresh,
                                    ) {
                                        auto_refresh = !auto_refresh;
                                    }
                                    row_divider(ui);
                                    if toggle_row(
                                        ui,
                                        "settings-debug-stats",
                                        "Show debug stats",
                                        "Display process CPU/RAM in the topbar and A/V sync.",
                                        frame_debug,
                                    ) {
                                        frame_debug = !frame_debug;
                                    }
                                });

                                ui.add_space(16.0);

                                // 4. SHORTCUTS card.
                                section_card(
                                    ui,
                                    "KEYBOARD SHORTCUTS",
                                    "Ignored while typing in a text field",
                                    |ui| {
                                        for (idx, (key, desc)) in SHORTCUTS.iter().enumerate() {
                                            if idx > 0 {
                                                row_divider(ui);
                                            }
                                            ui.horizontal(|ui| {
                                                ui.spacing_mut().item_spacing.x = 12.0;
                                                let min_h = 28.0;
                                                ui.set_min_height(min_h);
                                                keycap(ui, key);
                                                ui.label(theme::vt(19.0, theme::TEXT_MID, *desc));
                                            });
                                        }
                                    },
                                );

                                ui.add_space(22.0);

                                // Footer.
                                ui.horizontal(|ui| {
                                    ui.label(theme::silks(
                                        9.0,
                                        theme::TEXT_LO,
                                        "LURKR // NATIVE",
                                    ));
                                    ui.label(theme::silks(9.0, theme::LINE3, "·"));
                                    ui.label(theme::silks(
                                        9.0,
                                        theme::TEXT_LO,
                                        concat!("V", env!("CARGO_PKG_VERSION")),
                                    ));
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        ui.label(theme::silks(
                                            9.0,
                                            theme::TEXT_LO,
                                            "NATIVE HLS + IRC",
                                        ));
                                    });
                                });

                                ui.add_space(12.0);
                            });
                    });
            });

        self.chat_badges = chat_badges;
        self.chat_timestamps = chat_timestamps;
        self.chat_size = chat_size;
        self.default_quality = default_quality;
        self.default_muted = default_muted;
        let latency_changed = low_latency != self.low_latency;
        self.low_latency = low_latency;
        self.auto_refresh = auto_refresh;
        self.frame_debug = frame_debug;

        // Apply a latency-profile change to the stream that is still running
        // (suspended into the miniplayer while Settings is open) right away.
        if latency_changed
            && let Some(mut watch) = self.suspended_watch.take()
        {
            self.restart_stream(&mut watch, None);
            self.suspended_watch = Some(watch);
        }

        if chat_toggled {
            self.toggle_chat();
        } else if chat_prefs_changed {
            self.apply_chat_prefs();
        }

        if back_clicked {
            self.back_from_settings();
        }
    }
}

fn section_card(ui: &mut Ui, title: &str, subtitle: &str, body: impl FnOnce(&mut Ui)) {
    let inner = Frame::NONE
        .fill(theme::SURFACE1)
        .stroke(Stroke::new(1.0, theme::LINE1))
        .corner_radius(CornerRadius::same(theme::R_LG))
        .inner_margin(Margin::symmetric(18, 16))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(theme::silks_bold(11.0, theme::CREAM, title));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(theme::vt(16.0, theme::TEXT_LO, subtitle));
                });
            });
            ui.add_space(10.0);
            let (sep, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
            ui.painter().rect_filled(sep, 0.0, theme::LINE2);
            ui.add_space(10.0);
            body(ui);
        });
    let _ = inner.response;
}

fn row_divider(ui: &mut Ui) {
    ui.add_space(8.0);
    let (sep, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().rect_filled(sep, 0.0, theme::LINE1);
    ui.add_space(8.0);
}

fn setting_row(ui: &mut Ui, label: &str, desc: &str, control: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        let right_reserve = 140.0;
        let text_w = (ui.available_width() - right_reserve).max(120.0);
        ui.allocate_ui_with_layout(
            vec2(text_w, 0.0),
            Layout::top_down(Align::Min),
            |ui| {
                ui.label(theme::vt(20.0, theme::TEXT_HI, label));
                ui.label(theme::vt(16.0, theme::TEXT_LO, desc));
            },
        );
        ui.with_layout(Layout::right_to_left(Align::Center), control);
    });
}

fn setting_row_stacked(ui: &mut Ui, label: &str, desc: &str, control: impl FnOnce(&mut Ui)) {
    ui.vertical(|ui| {
        ui.label(theme::vt(20.0, theme::TEXT_HI, label));
        ui.label(theme::vt(16.0, theme::TEXT_LO, desc));
        ui.add_space(8.0);
        control(ui);
    });
}

fn toggle_row(ui: &mut Ui, id_salt: &str, label: &str, desc: &str, on: bool) -> bool {
    let mut toggled = false;
    setting_row(ui, label, desc, |ui| {
        let (rect, resp) = ui.allocate_exact_size(vec2(44.0, 24.0), Sense::click());
        let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
        let t = ui.ctx().animate_bool_with_time(
            ui.scope_id().with(id_salt),
            on,
            0.12,
        );
        let painter = ui.painter();
        let bg = theme::mix(theme::SURFACE2, theme::ACCENT, t);
        let border = theme::mix(theme::LINE2, theme::VIOLET, t);
        painter.rect_filled(rect, theme::pill_radius(), bg);
        painter.rect_stroke(rect, theme::pill_radius(), Stroke::new(1.0, border), StrokeKind::Inside);
        let knob_x = egui::lerp(rect.left() + 12.0..=rect.right() - 12.0, t);
        let knob_c = theme::mix(theme::TEXT_LO, theme::TEXT_HI, t);
        painter.circle_filled(pos2(knob_x, rect.center().y), 7.5, knob_c);
        if resp.clicked() {
            toggled = true;
        }
    });
    toggled
}

fn seg_pill(ui: &mut Ui, label: &str, active: bool, min_w: f32) -> bool {
    let font = theme::font_silks(10.0);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font, theme::TEXT_HI);
    let w = (galley.size().x + 20.0).max(min_w);
    let h = 28.0;
    let (rect, resp) = ui.allocate_exact_size(vec2(w, h), Sense::click());
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
    let hovered = resp.hovered();
    let (bg, border, fg) = if active {
        (theme::ACCENT, theme::VIOLET, theme::TEXT_HI)
    } else if hovered {
        (theme::SURFACE3, theme::LINE3, theme::TEXT_HI)
    } else {
        (theme::SURFACE2, theme::LINE2, theme::TEXT_MID)
    };
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(theme::R_XS), bg);
    painter.rect_stroke(
        rect,
        CornerRadius::same(theme::R_XS),
        Stroke::new(1.0, border),
        StrokeKind::Inside,
    );
    let galley = painter.layout_no_wrap(label.to_string(), theme::font_silks(10.0), fg);
    painter.galley(
        pos2(
            rect.center().x - galley.size().x * 0.5,
            rect.center().y - galley.size().y * 0.5,
        ),
        galley,
        fg,
    );
    resp.clicked()
}

fn status_pill(
    ui: &mut Ui,
    text: &str,
    fg: egui::Color32,
    bg: egui::Color32,
    border: egui::Color32,
) {
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_string(), theme::font_silks_bold(9.0), fg);
    let w = galley.size().x + 18.0;
    let h = 22.0;
    let (rect, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
    ui.painter().rect_filled(rect, theme::pill_radius(), bg);
    ui.painter().rect_stroke(
        rect,
        theme::pill_radius(),
        Stroke::new(1.0, border),
        StrokeKind::Inside,
    );
    ui.painter().galley(
        pos2(
            rect.center().x - galley.size().x * 0.5,
            rect.center().y - galley.size().y * 0.5,
        ),
        galley,
        fg,
    );
}

fn keycap(ui: &mut Ui, label: &str) {
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), theme::font_silks(9.0), theme::CREAM);
    let w = (galley.size().x + 14.0).max(48.0);
    let h = 22.0;
    let (rect, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
    let _ = UiBuilder::new();
    let _ = Rect::ZERO;
    let _ = Vec2::ZERO;
    ui.painter()
        .rect_filled(rect, CornerRadius::same(theme::R_XS), theme::SURFACE2);
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(theme::R_XS),
        Stroke::new(1.0, theme::LINE2),
        StrokeKind::Inside,
    );
    ui.painter().galley(
        pos2(
            rect.center().x - galley.size().x * 0.5,
            rect.center().y - galley.size().y * 0.5,
        ),
        galley,
        theme::CREAM,
    );
}

// ---------------------------------------------------------------------------
// Persistence — session preferences saved to disk on exit, restored on start.
// Stored next to favorites at %APPDATA%\LurkR\settings.json (Windows).
// ---------------------------------------------------------------------------

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

/// Preferences that survive closing and reopening the app.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct PersistentSettings {
    pub low_latency: bool,
    pub default_quality: String,
    pub default_muted: bool,
    /// Player volume (0.0..=1.0). Defaults to 0.8 for new and old files that
    /// predate this field; 0.0 is a valid muted-slider level, not "unset".
    pub volume: f32,
    pub chat_enabled: bool,
    pub chat_badges: bool,
    pub chat_timestamps: bool,
    pub chat_size: String,
    pub auto_refresh: bool,
    pub frame_debug: bool,
    /// Twitch OAuth token for sending chat (`chat:edit` + `chat:read` scopes).
    /// Stored in settings.json — treat as user-private, never logged.
    pub oauth_token: String,
    /// Twitch login that owns `oauth_token` (sent as IRC NICK).
    pub oauth_username: String,
    /// Twitch display name shown next to the avatar in the topbar.
    pub oauth_display_name: String,
    /// Twitch profile image URL for the signed-in account.
    pub oauth_avatar_url: String,
    /// Client ID that issued `oauth_token` (from the Chatterino login code).
    pub oauth_client_id: String,
}

impl Default for PersistentSettings {
    fn default() -> Self {
        Self {
            low_latency: false,
            default_quality: String::new(),
            default_muted: false,
            volume: 0.8,
            chat_enabled: false,
            chat_badges: false,
            chat_timestamps: false,
            chat_size: String::new(),
            auto_refresh: false,
            frame_debug: false,
            oauth_token: String::new(),
            oauth_username: String::new(),
            oauth_display_name: String::new(),
            oauth_avatar_url: String::new(),
            oauth_client_id: String::new(),
        }
    }
}

fn settings_path() -> PathBuf {
    if let Some(appdata) = std::env::var_os("APPDATA") {
        PathBuf::from(appdata).join("LurkR").join("settings.json")
    } else {
        PathBuf::from("settings.json")
    }
}

/// Loads persisted preferences, or defaults when no file exists yet.
pub fn load_settings() -> PersistentSettings {
    let mut settings: PersistentSettings = fs::read_to_string(settings_path())
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    if settings.volume.is_finite() {
        settings.volume = settings.volume.clamp(0.0, 1.0);
    } else {
        settings.volume = 0.8;
    }
    settings
}

/// Writes persisted preferences. Best-effort: a write failure is silently
/// ignored so a read-only config drive or locked file never crashes exit.
pub fn save_settings(settings: &PersistentSettings) {
    let path = settings_path();
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string_pretty(settings) {
        let _ = fs::write(&path, json);
    }
}
