//! Windowed watch view, chat rail, header, status strip and the custom
//! controls pod. Shared helpers (`PodSpec`, `sync_surface`) are also consumed
//! by `app::stage` for the fullscreen HUD and slates.

use super::stage::{self, Stage};
use super::*;

const READ_ONLY_FOOTER: &str = "READ-ONLY · NATIVE IRC · BTTV/FFZ/7TV";
const ADBLOCK_TOOLTIP: &str = "Native ad-blocking (pixeltris/TwitchAdSolutions)";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ChatTab {
    #[default]
    Chat,
    Info,
}

/// Geometry knobs for [`draw_pod_contents`], derived per host layout.
#[derive(Clone, Copy, Debug)]
pub(super) struct PodSpec {
    compact: bool,
    pad_x: f32,
    slider_w: f32,
    quality_max_w: f32,
    drop_slider: bool,
    show_esc: bool,
    fullscreen: bool,
}

impl PodSpec {
    pub(super) fn windowed(bp: Bp, pod_w: f32) -> Self {
        let compact = bp != Bp::Wide;
        let drop_slider = pod_w < 600.0;
        Self {
            compact,
            pad_x: if compact { 10.0 } else { 12.0 },
            slider_w: if compact { 64.0 } else { 80.0 },
            quality_max_w: if drop_slider { 72.0 } else { 120.0 },
            drop_slider,
            show_esc: false,
            fullscreen: false,
        }
    }

    pub(super) fn fullscreen(window_w: f32) -> Self {
        Self {
            compact: window_w < 1280.0,
            pad_x: 16.0,
            slider_w: if window_w >= 1024.0 { 96.0 } else { 72.0 },
            quality_max_w: 140.0,
            drop_slider: false,
            show_esc: window_w >= 1000.0,
            fullscreen: true,
        }
    }
}

/// Display name for the watch header, HUD and stage, falling back to the
/// channel login while stream details are loading or unavailable.
pub(super) fn display_name(watch: &Watch) -> String {
    if let Some(info) = &watch.info {
        let display = info.display_name.trim();
        if !display.is_empty() {
            return display.to_string();
        }
        let login = info.login.trim();
        if !login.is_empty() {
            return login.to_string();
        }
    }
    let login = watch.channel.trim().trim_start_matches('#');
    if login.is_empty() {
        "channel".to_string()
    } else {
        login.to_string()
    }
}

fn clean_stream_title(raw: &str) -> String {
    raw.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Stream title with designed fallbacks for loading/error states.
pub(super) fn stream_title(watch: &Watch) -> String {
    if let Some(info) = &watch.info {
        let title = clean_stream_title(&info.title);
        if title.is_empty() {
            "Untitled stream".to_string()
        } else {
            title
        }
    } else if watch.info_error.is_some() {
        "Stream details unavailable".to_string()
    } else {
        "Loading stream details…".to_string()
    }
}

/// Keeps the native child HWND aligned with the 16:9 stage ONLY while the
/// stage is live. Slates hide the HWND so egui can paint in its place.
pub(super) fn sync_surface(app: &mut LurkrApp, ctx: &Context, stage_rect: Rect, stage: Stage) {
    let Some(surface) = &mut app.video_surface else {
        app.surface_pending_bounds = None;
        return;
    };
    if stage != Stage::Live {
        app.surface_pending_bounds = None;
        if surface.is_visible() {
            surface.set_visible(false);
            ctx.request_repaint();
        }
        return;
    }
    let ppp = ctx.pixels_per_point();
    let bounds = (
        (stage_rect.left() * ppp).round() as i32,
        (stage_rect.top() * ppp).round() as i32,
        (stage_rect.width() * ppp).round().max(1.0) as i32,
        (stage_rect.height() * ppp).round().max(1.0) as i32,
    );
    if surface.bounds() != bounds || !surface.is_visible() {
        app.surface_pending_bounds = Some(bounds);
        ctx.request_repaint();
    }
}

fn format_avsync(value: Option<f64>) -> String {
    match value {
        Some(v) if v.is_finite() => format!("{v:+.3}s"),
        _ => "—".to_string(),
    }
}

/// Chat connection state -> (Silkscreen label, semantic color).
fn chat_state(state: &str) -> (&'static str, Color32) {
    match state.trim().to_ascii_lowercase().as_str() {
        "connected" => ("CONNECTED", theme::MINT),
        "connecting" => ("CONNECTING", theme::AMBER),
        "reconnecting" => ("RECONNECTING", theme::AMBER),
        "error" => ("ERROR", theme::LIVE),
        "disconnected" => ("DISCONNECTED", theme::TEXT_LO),
        _ => ("CONNECTING", theme::TEXT_LO),
    }
}

fn rail_width(bp: Bp) -> f32 {
    match bp {
        Bp::Wide => 372.0,
        Bp::Compact => 300.0,
        Bp::Narrow => 296.0,
    }
}

// ---------------------------------------------------------------------------
// Chat rail
// ---------------------------------------------------------------------------

/// Right-hand chat rail: 44 px header, 34 px tab/option row, transcript or
/// INFO tab, and a 28 px read-only footer.
pub fn draw_chat_rail(app: &mut LurkrApp, ui: &mut Ui, watch: &mut Watch) {
    let window_w = ui.ctx().content_rect().width();
    let bp = Bp::of(window_w);
    let rail_w = rail_width(bp);

    egui::Panel::right("lurkr-chat-rail")
        .resizable(false)
        .show_separator_line(false)
        .exact_size(rail_w)
        .frame(Frame::NONE.fill(theme::CHAT0))
        .show(ui, |ui| {
            let rect = ui.max_rect();
            let painter = ui.painter().clone();
            painter.rect_filled(rect, CornerRadius::ZERO, theme::CHAT0);
            // 1 px left divider.
            painter.rect_filled(
                Rect::from_min_max(rect.min, pos2(rect.left() + 1.0, rect.bottom())),
                CornerRadius::ZERO,
                theme::LINE1,
            );
            let content = Rect::from_min_max(
                pos2(rect.left() + 1.0, rect.top()),
                rect.max,
            );
            if content.width() < 80.0 || content.height() < 120.0 {
                return;
            }

            // --- Header (44 px) -------------------------------------------
            let header = Rect::from_min_size(content.min, vec2(content.width(), 44.0));
            let close_rect = Rect::from_min_size(
                pos2(content.right() - 14.0 - 28.0, header.center().y - 14.0),
                Vec2::splat(28.0),
            );
            let (state_label, state_color) = chat_state(&watch.chat.state);
            let state_font = theme::font_silks(9.0);
            let state_w = theme::text_width(&painter, state_label, state_font.clone());
            let show_state = content.width() >= 319.0;
            let state_left = if show_state {
                close_rect.left() - 6.0 - (6.0 + 8.0 + state_w)
            } else {
                close_rect.left() - 8.0
            };
            if show_state {
                let cy = header.center().y;
                painter.circle_filled(pos2(state_left + 3.0, cy), 3.0, state_color);
                let sg = painter.layout_no_wrap(state_label.to_string(), state_font, state_color);
                painter.galley(
                    pos2(state_left + 14.0, cy - sg.size().y * 0.5),
                    sg,
                    state_color,
                );
            }
            let login = {
                let raw = watch.channel.trim().trim_start_matches('#');
                if raw.is_empty() { "channel" } else { raw }
            };
            let channel_text = format!("#{login}");
            let name_x = content.left() + 14.0;
            let name_max = (state_left - 8.0 - name_x).max(24.0);
            let ng = theme::single_galley(
                &painter,
                &channel_text,
                theme::font_vt(24.0),
                theme::TEXT_HI,
                name_max,
            );
            painter.galley(
                pos2(name_x, header.center().y - ng.size().y * 0.5),
                ng,
                theme::TEXT_HI,
            );
            let close = ui
                .scope_builder(
                    UiBuilder::new()
                        .max_rect(close_rect)
                        .layout(Layout::left_to_right(Align::Center))
                        .id_salt("chat-close-btn"),
                    |ui| theme::icon_button(ui, Icon::Close, 28.0, theme::ButtonKind::Ghost),
                )
                .inner;
            let close = tooltip_exact(close, "Hide chat (C)");
            if close.clicked() {
                watch.req_chat_toggle = true;
            }

            // --- Tabs / options (34 px) -----------------------------------
            let row_top = header.bottom();
            let row_center = row_top + 17.0;
            let tab_font = theme::font_silks(10.0);
            let tab_y = row_center - 16.0;
            let tab_h = 32.0;

            let chat_w = theme::text_width(&painter, "CHAT", tab_font.clone()).max(24.0);
            let info_w = theme::text_width(&painter, "INFO", tab_font.clone()).max(24.0);
            let chat_rect = Rect::from_min_size(pos2(content.left() + 14.0, tab_y), vec2(chat_w, tab_h));
            let info_rect = Rect::from_min_size(pos2(chat_rect.right() + 18.0, tab_y), vec2(info_w, tab_h));
            let mut tab_clicks: [bool; 2] = [false; 2];
            for (index, (label, rect, active)) in [
                ("CHAT", chat_rect, watch.chat_tab == ChatTab::Chat),
                ("INFO", info_rect, watch.chat_tab == ChatTab::Info),
            ]
            .into_iter()
            .enumerate()
            {
                let resp = ui.interact(
                    rect,
                    ui.make_persistent_id(("chat-rail-tab", index)),
                    Sense::click(),
                );
                let t = ui.ctx().animate_bool_with_time(
                    resp.id.with("hover"),
                    resp.hovered(),
                    0.09,
                );
                let color = if active {
                    theme::TEXT_HI
                } else {
                    theme::mix(theme::TEXT_LO, theme::PURPLE_TEXT_HI, t)
                };
                let g = painter.layout_no_wrap(label.to_string(), tab_font.clone(), color);
                painter.galley(
                    pos2(rect.center().x - g.size().x * 0.5, row_center - g.size().y * 0.5),
                    g,
                    color,
                );
                let _ = active;
                let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
                if resp.clicked() {
                    tab_clicks[index] = true;
                }
            }
            // Divider spans the rail, then the active tab underline sits on it.
            painter.rect_filled(
                Rect::from_min_size(pos2(content.left(), row_top + 33.0), vec2(content.width(), 1.0)),
                CornerRadius::ZERO,
                theme::LINE1,
            );
            if watch.chat_tab == ChatTab::Chat {
                painter.rect_filled(
                    Rect::from_min_size(
                        pos2(chat_rect.left(), row_top + 32.0),
                        vec2(chat_rect.width(), 2.0),
                    ),
                    CornerRadius::ZERO,
                    theme::PURPLE,
                );
            } else {
                painter.rect_filled(
                    Rect::from_min_size(
                        pos2(info_rect.left(), row_top + 32.0),
                        vec2(info_rect.width(), 2.0),
                    ),
                    CornerRadius::ZERO,
                    theme::PURPLE,
                );
            }
            if tab_clicks[0] {
                watch.chat_tab = ChatTab::Chat;
            }
            if tab_clicks[1] {
                watch.chat_tab = ChatTab::Info;
            }

            // Right icon toggles: badges, timestamps, text size.
            let opt_size = 26.0;
            let opt_y = row_center - opt_size * 0.5;
            let mut opt_x = content.right() - 14.0 - (opt_size * 3.0 + 4.0 * 2.0);

            let badges = ui
                .scope_builder(
                    UiBuilder::new()
                        .max_rect(Rect::from_min_size(pos2(opt_x, opt_y), Vec2::splat(opt_size)))
                        .layout(Layout::left_to_right(Align::Center))
                        .id_salt("chat-opt-badges"),
                    |ui| theme::icon_toggle(ui, Icon::Badge, opt_size, watch.chat.badges),
                )
                .inner;
            let badges = tooltip_exact(badges, "Badges");
            if badges.clicked() {
                watch.chat.badges = !watch.chat.badges;
            }
            opt_x += opt_size + 4.0;

            let stamps = ui
                .scope_builder(
                    UiBuilder::new()
                        .max_rect(Rect::from_min_size(pos2(opt_x, opt_y), Vec2::splat(opt_size)))
                        .layout(Layout::left_to_right(Align::Center))
                        .id_salt("chat-opt-timestamps"),
                    |ui| theme::icon_toggle(ui, Icon::Clock, opt_size, watch.chat.timestamps),
                )
                .inner;
            let stamps = tooltip_exact(stamps, "Timestamps");
            if stamps.clicked() {
                watch.chat.timestamps = !watch.chat.timestamps;
            }
            opt_x += opt_size + 4.0;

            let current_size = watch.chat.size;
            let size_tinted = current_size != ChatSize::Medium;
            let text_size = ui
                .scope_builder(
                    UiBuilder::new()
                        .max_rect(Rect::from_min_size(pos2(opt_x, opt_y), Vec2::splat(opt_size)))
                        .layout(Layout::left_to_right(Align::Center))
                        .id_salt("chat-opt-textsize"),
                    |ui| theme::icon_toggle(ui, Icon::TextSize, opt_size, size_tinted),
                )
                .inner;
            let text_size = tooltip_exact(text_size, format!("Text size: {}", current_size.short()));
            if text_size.clicked() {
                watch.chat.size = watch.chat.size.next();
            }
            // --- Footer (28 px) -------------------------------------------
            let footer_top = content.bottom() - 28.0;
            // The send composer lives inside the chat rail, above the footer,
            // and only on the CHAT tab. Reserving its height keeps it from
            // overlapping the transcript, the INFO tab, or the stream area.
            let composer_visible = watch.chat_tab == ChatTab::Chat
                && !app.oauth_token.is_empty()
                && watch.chat.state == "connected";
            let composer_h = if composer_visible { 34.0 } else { 0.0 };
            let body_bottom = footer_top - composer_h;
            let footer_hit = Rect::from_min_size(
                pos2(content.left(), footer_top),
                vec2(content.width(), 28.0),
            );
            painter.rect_filled(
                Rect::from_min_size(pos2(content.left(), footer_top), vec2(content.width(), 1.0)),
                CornerRadius::ZERO,
                theme::LINE1,
            );
            let footer_font = theme::font_silks(9.0);
            let max_footer_w = (content.width() - 28.0).max(20.0);
            let fg = theme::single_galley(
                &painter,
                READ_ONLY_FOOTER,
                footer_font,
                theme::TEXT_LO,
                max_footer_w,
            );
            painter.galley(
                pos2(content.left() + 14.0, footer_hit.center().y - fg.size().y * 0.5),
                fg,
                theme::TEXT_LO,
            );

            // --- Body -----------------------------------------------------
            let body = Rect::from_min_max(
                pos2(content.left(), row_top + 34.0),
                pos2(content.right(), body_bottom),
            );
            if body.height() <= 24.0 {
                return;
            }
            match watch.chat_tab {
                ChatTab::Chat => {
                    let mut body_ui = ui.new_child(
                        UiBuilder::new()
                            .max_rect(body)
                            .layout(Layout::top_down(Align::Min)),
                    );
                    watch.chat.ui(&mut body_ui, &app.images);
                }
                ChatTab::Info => {
                    draw_info_tab(&painter, body, watch, app);
                }
            }
            if composer_visible {
                let composer_rect = Rect::from_min_max(
                    pos2(content.left(), body_bottom),
                    pos2(content.right(), footer_top),
                );
                let mut composer_ui = ui.new_child(
                    UiBuilder::new()
                        .max_rect(composer_rect)
                        .layout(Layout::top_down(Align::Min)),
                );
                app.draw_chat_composer(&mut composer_ui, composer_rect);
            }
        });
}

/// INFO tab: read-only diagnostics with labels in Silkscreen and wrapped
/// values in VT323. Viewport/state strings belong here, never in the strip.
fn draw_info_tab(painter: &egui::Painter, body: Rect, watch: &Watch, app: &LurkrApp) {
    let p = painter.with_clip_rect(body.intersect(painter.clip_rect()));
    let x = body.left() + 14.0;
    let w = (body.width() - 28.0).max(40.0);
    let mut y = body.top() + 12.0;
    let label_font = theme::font_silks(9.0);
    let label_h = 12.0;

    // CONNECTION -----------------------------------------------------------
    let g = p.layout_no_wrap("CONNECTION".to_string(), label_font.clone(), theme::TEXT_LO);
    p.galley(pos2(x, y + (label_h - g.size().y) * 0.5), g, theme::TEXT_LO);
    y += label_h + 6.0;
    let (state_label, state_color) = chat_state(&watch.chat.state);
    p.circle_filled(pos2(x + 3.0, y + 6.0), 3.0, state_color);
    let sg = p.layout_no_wrap(
        state_label.to_string(),
        theme::font_silks_bold(9.0),
        state_color,
    );
    p.galley(pos2(x + 14.0, y + 6.0 - sg.size().y * 0.5), sg, state_color);
    y += 14.0 + 6.0;
    let detail = watch.chat.detail.trim();
    let detail = if detail.is_empty() {
        "Connecting over native IRC."
    } else {
        detail
    };
    let dg = theme::wrapped_galley_lh(
        &p,
        detail,
        theme::font_vt(19.0),
        theme::TEXT_MID,
        w,
        4,
        22.0,
    );
    p.galley(pos2(x, y), dg.clone(), theme::TEXT_MID);
    y += dg.size().y + 12.0;

    // TRANSCRIPT -----------------------------------------------------------
    let g = p.layout_no_wrap("TRANSCRIPT".to_string(), label_font.clone(), theme::TEXT_LO);
    p.galley(pos2(x, y + (label_h - g.size().y) * 0.5), g, theme::TEXT_LO);
    y += label_h + 6.0;
    let count_text = format!("{} messages · read-only", watch.chat.message_count());
    let cg = theme::single_galley(&p, &count_text, theme::font_vt(20.0), theme::TEXT_MID, w);
    p.galley(pos2(x, y), cg.clone(), theme::TEXT_MID);
    y += cg.size().y + 4.0;
    let pg = theme::single_galley(
        &p,
        "Twitch · BTTV · FFZ · 7TV",
        theme::font_vt(19.0),
        theme::TEXT_LO,
        w,
    );
    p.galley(pos2(x, y), pg.clone(), theme::TEXT_LO);
    y += pg.size().y + 12.0;

    // PLAYER ---------------------------------------------------------------
    let g = p.layout_no_wrap("PLAYER".to_string(), label_font.clone(), theme::TEXT_LO);
    p.galley(pos2(x, y + (label_h - g.size().y) * 0.5), g, theme::TEXT_LO);
    y += label_h + 6.0;
    let ad = stage::ad_status(watch);
    let edge_color = stage::live_edge_color(watch, watch.behind_live);
    let quality = quality_label(watch);
    let surface_mode = if app.video_surface.is_some() {
        "NATIVE HLS"
    } else {
        "SOFTWARE FALLBACK"
    };
    let bitrate = match watch.bitrate_kbps {
        Some(kbps) if kbps.is_finite() && kbps > 0.0 => {
            if kbps >= 1000.0 {
                format!("{:.2} Mbps", kbps / 1000.0)
            } else {
                format!("{kbps:.0} kbps")
            }
        }
        _ => "—".to_string(),
    };
    let rows: [(&str, String, Color32); 5] = [
        ("QUALITY", quality, theme::TEXT_MID),
        ("BITRATE", bitrate, theme::TEXT_MID),
        ("AD-BLOCK", ad.value.to_string(), ad.value_color),
        ("LIVE EDGE", stage::format_live_edge(watch.behind_live), edge_color),
        ("SURFACE", surface_mode.to_string(), theme::TEXT_MID),
    ];
    let col_w = 72.0;
    let value_w = (w - col_w).max(40.0);
    for (label, value, color) in rows {
        let lg = p.layout_no_wrap(label.to_string(), label_font.clone(), theme::TEXT_LO);
        p.galley(
            pos2(x, y + 12.0 - lg.size().y * 0.5),
            lg,
            theme::TEXT_LO,
        );
        let vg = theme::single_galley(
            &p,
            &value,
            theme::font_vt(20.0),
            color,
            value_w,
        );
        p.galley(pos2(x + col_w, y + 12.0 - vg.size().y * 0.5), vg, color);
        y += 24.0;
    }
    y += 4.0;

    let g = p.layout_no_wrap("STATUS DETAIL".to_string(), label_font.clone(), theme::TEXT_LO);
    p.galley(pos2(x, y + (label_h - g.size().y) * 0.5), g, theme::TEXT_LO);
    y += label_h + 4.0;
    let raw_detail = watch.status_detail.trim();
    let detail_text = if raw_detail.is_empty() { "—" } else { raw_detail };
    let rg = theme::wrapped_galley_lh(
        &p,
        detail_text,
        theme::font_vt(19.0),
        theme::TEXT_LO,
        w,
        3,
        22.0,
    );
    p.galley(pos2(x, y), rg.clone(), theme::TEXT_LO);
    y += rg.size().y;

    if app.frame_debug {
        y += 8.0;
        let av = watch.avsync;
        let av_color = match av {
            Some(v) if v.is_finite() && v.abs() > 0.15 => theme::LIVE_TEXT,
            _ => theme::TEXT_LO,
        };
        let label = "A/V SYNC";
        let lg = p.layout_no_wrap(label.to_string(), label_font, theme::TEXT_LO);
        p.galley(pos2(x, y + 12.0 - lg.size().y * 0.5), lg, theme::TEXT_LO);
        let value = format_avsync(av);
        let vg = theme::single_galley(&p, &value, theme::font_vt(20.0), av_color, value_w);
        p.galley(pos2(x + col_w, y + 12.0 - vg.size().y * 0.5), vg, av_color);
    }
}

// ---------------------------------------------------------------------------
// Watch header + status strip
// ---------------------------------------------------------------------------

fn draw_header(
    ui: &mut Ui,
    rect: Rect,
    watch: &mut Watch,
    images: &ImageCache,
    compact: bool,
) {
    let painter = ui.painter().clone();
    let p = painter.with_clip_rect(rect.intersect(painter.clip_rect()));
    let avatar_size = if compact { 40.0 } else { 44.0 };
    let avatar_rect = Rect::from_min_size(
        pos2(rect.left(), rect.center().y - avatar_size * 0.5),
        Vec2::splat(avatar_size),
    );
    let name = display_name(watch);
    let title = stream_title(watch);
    let title_color = if watch.info.is_some() {
        theme::TEXT_MID
    } else {
        theme::TEXT_LO
    };
    let avatar_tex = watch
        .info
        .as_ref()
        .map(|info| info.avatar_url.trim())
        .filter(|url| !url.is_empty())
        .and_then(|url| images.texture(url));
    theme::paint_avatar_in(&p, avatar_rect, avatar_tex, &name, theme::R_MD);

    let gap = if compact { 10.0 } else { 12.0 };
    let text_x = avatar_rect.right() + gap;
    let text_w = rect.right() - text_x;
    if text_w < 24.0 {
        return;
    }
    let line1_h = if compact { 24.0 } else { 26.0 };
    let line2_h = if compact { 19.0 } else { 20.0 };
    let line_gap = 2.0;
    let total_h = line1_h + line_gap + line2_h;
    let y1 = rect.top() + (rect.height() - total_h) * 0.5 + line1_h * 0.5;
    let y2 = y1 + line1_h * 0.5 + line_gap + line2_h * 0.5;

    // Line 2 first? Paint order does not matter; reserve line 1 trailing
    // items before measuring the streamer name.
    let mut open_category: Option<OpenCategory> = None;
    {
        let info = watch.info.as_ref();
        let live = info.is_some_and(|info| info.live);

        let pill_w = theme::live_pill_width(&p, 20.0);
        let pill_gap = 10.0;
        let eye_w = 14.0;
        let eye_gap = 5.0;
        let viewer_text = info
            .map(|info| format_viewers(info.viewers_count))
            .unwrap_or_default();
        let viewer_font = theme::font_vt(20.0);
        let viewer_g = p.layout_no_wrap(viewer_text, viewer_font, theme::TEXT_MID);
        let viewer_w = eye_w + eye_gap + viewer_g.size().x;

        let game = info
            .map(|info| info.game.trim().to_string())
            .unwrap_or_default();
        let game_id = info
            .map(|info| info.game_id.trim().to_string())
            .unwrap_or_default();
        let cat_font = theme::font_vt(19.0);
        let cat_chevron = 12.0;
        let cat_gap = 4.0;
        let name_font = theme::font_vt(if compact { 26.0 } else { 28.0 });
        // Give the category link whatever room is left after the name, LIVE
        // pill and viewers (up to a sane cap) so "Just Chatting" is not
        // chopped on Compact while still ellipsizing genuinely long names.
        let name_natural = p
            .layout_no_wrap(name.clone(), name_font.clone(), theme::TEXT_HI)
            .size()
            .x;
        let fixed_without_cat = pill_w
            + if live { pill_gap + viewer_w } else { 0.0 }
            + 8.0
            + pill_gap * 2.0
            + name_natural
            + cat_chevron
            + cat_gap
            + 4.0;
        let cat_max: f32 = if compact { 200.0 } else { 240.0 };
        let cat_text_max = (text_w - fixed_without_cat).clamp(0.0, cat_max);
        let cat_g = if game.is_empty() || cat_text_max < 48.0 {
            None
        } else {
            Some(theme::single_galley(
                &p,
                &game,
                cat_font.clone(),
                theme::PURPLE_TEXT,
                cat_text_max,
            ))
        };
        let cat_w = cat_g
            .as_ref()
            .map(|g| g.size().x + cat_gap + cat_chevron)
            .unwrap_or(0.0);

        let mut show_viewers = live;
        let mut show_cat = live && cat_g.is_some();
        let trailing_width = |viewers: bool, cat: bool| -> f32 {
            if !live {
                return 0.0;
            }
            let mut width = pill_w;
            if viewers {
                width += pill_gap + viewer_w;
            }
            if cat {
                width += pill_gap + cat_w;
            }
            width
        };
        let mut trailing_w = trailing_width(show_viewers, show_cat);
        if live && text_w - 8.0 - trailing_w < 36.0 && show_cat {
            show_cat = false;
            trailing_w = trailing_width(show_viewers, false);
        }
        if live && text_w - 8.0 - trailing_w < 36.0 && show_viewers {
            show_viewers = false;
            trailing_w = trailing_width(false, false);
        }
        let name_max = if trailing_w > 0.0 {
            (text_w - 8.0 - trailing_w).max(16.0)
        } else {
            text_w
        };
        let name_g = theme::single_galley(&p, &name, name_font, theme::TEXT_HI, name_max);
        p.galley(
            pos2(text_x, y1 - name_g.size().y * 0.5),
            name_g.clone(),
            theme::TEXT_HI,
        );

        if live && trailing_w > 0.0 {
            let mut cur = text_x + name_g.size().x + 8.0;
            let pill = theme::paint_live_pill(&p, pos2(cur, y1), 20.0);
            cur = pill.right() + pill_gap;
            if show_viewers {
                let eye_rect = Rect::from_center_size(pos2(cur + 7.0, y1), Vec2::splat(14.0));
                theme::paint_icon(&p, Icon::Eye, eye_rect, theme::TEXT_LO, 1.35);
                cur += eye_w + eye_gap;
                p.galley(
                    pos2(cur, y1 - viewer_g.size().y * 0.5),
                    viewer_g.clone(),
                    theme::TEXT_MID,
                );
                cur += viewer_g.size().x + pill_gap;
            }
            if show_cat {
                let hit = Rect::from_min_size(pos2(cur, y1 - 12.0), vec2(cat_w, 24.0));
                let resp = ui.interact(
                    hit,
                    ui.make_persistent_id("watch-header-category"),
                    Sense::click(),
                );
                let t = ui.ctx().animate_bool_with_time(
                    resp.id.with("hover"),
                    resp.hovered(),
                    0.09,
                );
                let color = theme::mix(theme::PURPLE_TEXT, theme::PURPLE_TEXT_HI, t);
                let g = theme::single_galley(&p, &game, cat_font, color, cat_text_max);
                let gx = cur;
                p.galley(pos2(gx, y1 - g.size().y * 0.5), g.clone(), color);
                if t > 0.01 {
                    let uy = y1 + g.size().y * 0.5 - 1.0;
                    p.line_segment(
                        [pos2(gx, uy), pos2(gx + g.size().x * t, uy)],
                        Stroke::new(1.0, theme::alpha(theme::PURPLE_TEXT_HI, (200.0 * t) as u8)),
                    );
                }
                let chev_rect = Rect::from_center_size(
                    pos2(gx + g.size().x + cat_gap + cat_chevron * 0.5, y1),
                    Vec2::splat(cat_chevron),
                );
                theme::paint_icon(&p, Icon::ChevronRight, chev_rect, color, 1.4);
                let clickable = !game_id.is_empty();
                let resp = if clickable {
                    resp.on_hover_cursor(CursorIcon::PointingHand)
                } else {
                    resp
                };
                let resp = tooltip_exact(resp, "Browse category");
                if resp.clicked() && clickable {
                    open_category = Some(OpenCategory {
                        box_art_url: crate::twitch::box_art_for_id(&game_id),
                        game_id,
                        name: game,
                        index: 0,
                    });
                }
            }
        }
    }
    if let Some(category) = open_category {
        watch.req_open_category = Some(category);
    }

    // Line 2: stream title, single measured line, full string on hover.
    let title_font = theme::font_vt(if compact { 19.0 } else { 20.0 });
    let tg = theme::single_galley(&p, &title, title_font, title_color, text_w);
    p.galley(
        pos2(text_x, y2 - tg.size().y * 0.5),
        tg,
        title_color,
    );
    let title_hit = Rect::from_min_size(
        pos2(text_x, y2 - line2_h * 0.5),
        vec2(text_w, line2_h),
    );
    let title_resp = ui.interact(
        title_hit,
        ui.make_persistent_id("watch-header-title"),
        Sense::hover(),
    );
    let _ = super::tooltip_title(title_resp, title);
}

fn draw_status_strip(ui: &Ui, rect: Rect, watch: &Watch, debug: bool) {
    let painter = ui.painter().clone();
    let p = painter.with_clip_rect(rect.intersect(painter.clip_rect()));
    let cy = rect.center().y;
    let label_font = theme::font_silks(9.0);
    let value_font = theme::font_silks_bold(9.0);
    let mut x = rect.left() + 4.0;

    // Ad-block state.
    let ad = stage::ad_status(watch);
    let ad_start = x;
    theme::paint_icon(
        &p,
        ad.icon,
        Rect::from_center_size(pos2(x + 6.0, cy), Vec2::splat(12.0)),
        ad.color,
        1.25,
    );
    x += 12.0 + 5.0;
    let g = p.layout_no_wrap("AD-BLOCK".to_string(), label_font.clone(), theme::TEXT_LO);
    let gw = g.size().x;
    p.galley(
        pos2(x, cy - g.size().y * 0.5),
        g,
        theme::TEXT_LO,
    );
    x += gw + 6.0;
    let vg = p.layout_no_wrap(ad.value.to_string(), value_font.clone(), ad.value_color);
    let vgw = vg.size().x;
    p.galley(
        pos2(x, cy - vg.size().y * 0.5),
        vg,
        ad.value_color,
    );
    x += vgw;
    let ad_hit = Rect::from_min_max(pos2(ad_start, rect.top()), pos2(x, rect.bottom()));
    let ad_resp = ui.interact(
        ad_hit,
        ui.make_persistent_id("watch-strip-adblock"),
        Sense::hover(),
    );
    let _ = tooltip_exact(ad_resp, format!("{ADBLOCK_TOOLTIP} — {}", ad.detail));

    // Separator helper (1 x 10 px rule, 12 px gaps).
    let sep = |p: &egui::Painter, x: f32| {
        p.rect_filled(
            Rect::from_min_size(pos2(x, cy - 5.0), vec2(1.0, 10.0)),
            CornerRadius::ZERO,
            theme::LINE2,
        );
    };
    x += 12.0;
    sep(&p, x);
    x += 1.0 + 12.0;

    // Live-edge delay.
    let edge_start = x;
    let g = p.layout_no_wrap("LIVE EDGE".to_string(), label_font.clone(), theme::TEXT_LO);
    let gw = g.size().x;
    p.galley(pos2(x, cy - g.size().y * 0.5), g, theme::TEXT_LO);
    x += gw + 6.0;
    let edge = watch.behind_live;
    let edge_color = stage::live_edge_color(watch, edge);
    let value = stage::format_live_edge(edge);
    let vg = p.layout_no_wrap(value, value_font.clone(), edge_color);
    let vgw = vg.size().x;
    p.galley(pos2(x, cy - vg.size().y * 0.5), vg, edge_color);
    x += vgw;
    let edge_hit = Rect::from_min_max(pos2(edge_start, rect.top()), pos2(x, rect.bottom()));
    let edge_resp = ui.interact(
        edge_hit,
        ui.make_persistent_id("watch-strip-live-edge"),
        Sense::hover(),
    );
    let edge_tip = if debug {
        format!(
            "Seconds behind Twitch's live edge. A/V sync {}.",
            format_avsync(watch.avsync)
        )
    } else {
        "Seconds behind Twitch's live edge.".to_string()
    };
    let _ = tooltip_exact(edge_resp, edge_tip);

    // Debug-only A/V sync item.
    if debug {
        x += 12.0;
        sep(&p, x);
        x += 1.0 + 12.0;
        let av_start = x;
        let g = p.layout_no_wrap("A/V".to_string(), label_font.clone(), theme::TEXT_LO);
        let gw = g.size().x;
        p.galley(pos2(x, cy - g.size().y * 0.5), g, theme::TEXT_LO);
        x += gw + 6.0;
        let av = watch.avsync;
        let av_color = match av {
            Some(v) if v.is_finite() && v.abs() > 0.15 => theme::LIVE_TEXT,
            _ => theme::TEXT_LO,
        };
        let value = format_avsync(av);
        let vg = p.layout_no_wrap(value, value_font.clone(), av_color);
        let vgw = vg.size().x;
        p.galley(pos2(x, cy - vg.size().y * 0.5), vg, av_color);
        x += vgw;
        let av_hit = Rect::from_min_max(pos2(av_start, rect.top()), pos2(x, rect.bottom()));
        let av_resp = ui.interact(
            av_hit,
            ui.make_persistent_id("watch-strip-avsync"),
            Sense::hover(),
        );
        let _ = tooltip_exact(av_resp, "Player A/V sync difference.");
    }

    // Right-aligned brand reinforcement; hidden on narrow blocks.
    if rect.width() >= 520.0 {
        let text = "NATIVE HLS";
        let tw = theme::text_width(&p, text, label_font.clone());
        let total = 5.0 + 6.0 + tw;
        let nx = rect.right() - total;
        p.circle_filled(pos2(nx + 2.5, cy), 2.5, theme::PURPLE);
        let g = p.layout_no_wrap(text.to_string(), label_font, theme::TEXT_LO);
        p.galley(
            pos2(nx + 11.0, cy - g.size().y * 0.5),
            g,
            theme::TEXT_LO,
        );
    }
}

// ---------------------------------------------------------------------------
// Windowed watch layout
// ---------------------------------------------------------------------------

/// Draws the windowed player: header, status strip, bezel/deck, 16:9 stage
/// (native HWND or designed slate) and the persistent controls pod.
pub fn draw_windowed(app: &mut LurkrApp, ui: &mut Ui, watch: &mut Watch) {
    let ctx = ui.ctx().clone();
    let window_w = ctx.content_rect().width();
    let bp = Bp::of(window_w);
    let compact = bp != Bp::Wide;
    let debug = app.frame_debug;

    egui::CentralPanel::default()
        .frame(Frame::NONE.fill(theme::INK1))
        .show(ui, |ui| {
            let col = ui.max_rect();
            let painter = ui.painter().clone();
            painter.rect_filled(col, CornerRadius::ZERO, theme::INK1);

            let side = if compact { 6.0 } else { 10.0 };
            let (top_pad, bottom_pad) = if compact { (6.0, 6.0) } else { (6.0, 8.0) };
            let header_h = if compact { 50.0 } else { 58.0 };
            let strip_h = if compact { 16.0 } else { 18.0 };
            let gap = 4.0;
            let deck_pad = 4.0;
            let deck_gap = 4.0;
            let pod_h = if compact { 40.0 } else { 42.0 };

            let col_w = col.width();
            let col_inner_w = (col_w - side * 2.0).max(100.0);
            let avail_h = (col.height() - top_pad - bottom_pad).max(160.0);
            let max_deck_h = (avail_h - (header_h + gap + strip_h + gap)).max(160.0);
            let max_stage_w = (col_inner_w - 2.0 * deck_pad).max(100.0);
            let stage_h_by_deck = (max_deck_h - 2.0 * deck_pad - deck_gap - pod_h).max(1.0);
            let stage_h_by_width = max_stage_w * 9.0 / 16.0;
            let stage_h = stage_h_by_deck.min(stage_h_by_width);
            let stage_w = stage_h * 16.0 / 9.0;
            let deck_w = stage_w + 2.0 * deck_pad;
            let deck_h = stage_h + 2.0 * deck_pad + deck_gap + pod_h;
            let block_x = col.left() + (col_w - deck_w) * 0.5;
            let top = col.top() + top_pad;

            let deck_rect = Rect::from_min_size(
                pos2(block_x, top),
                vec2(deck_w, deck_h),
            );
            let strip_rect = Rect::from_min_size(
                pos2(block_x, deck_rect.bottom() + gap),
                vec2(deck_w, strip_h),
            );
            let header_rect = Rect::from_min_size(
                pos2(block_x, strip_rect.bottom() + gap),
                vec2(deck_w, header_h),
            );
            let stage_rect = Rect::from_min_size(
                pos2(deck_rect.left() + deck_pad, deck_rect.top() + deck_pad),
                vec2(stage_w, stage_h),
            );
            let pod_rect = Rect::from_min_size(
                pos2(stage_rect.left(), stage_rect.bottom() + deck_gap),
                vec2(stage_w, pod_h),
            );

            draw_header(ui, header_rect, watch, &app.images, compact);
            draw_status_strip(ui, strip_rect, watch, debug);

            // Deck: hard shadow + bezel + square stage well.
            theme::hard_shadow(&painter, deck_rect, theme::R_LG);
            painter.rect_filled(
                deck_rect,
                CornerRadius::same(theme::R_LG),
                theme::DECK0,
            );
            painter.rect_stroke(
                deck_rect,
                CornerRadius::same(theme::R_LG),
                Stroke::new(1.0, theme::LINE2),
                StrokeKind::Inside,
            );
            painter.rect_filled(stage_rect, CornerRadius::ZERO, theme::INK0);

            let stage_state = stage::stage_of(watch);
            sync_surface(app, &ctx, stage_rect, stage_state);
            if stage_state == Stage::Live {
                if app.video_surface.is_none() && watch.video.is_some() {
                    ui.painter().add(crate::video::shape(stage_rect));
                }
            } else {
                stage::draw_slate(ui, stage_rect, watch, stage_state, compact, false);
            }

            let spec = PodSpec::windowed(bp, stage_w);
            draw_pod_contents(app, ui, watch, pod_rect, stage_state, &spec, "win-pod");
        });
}

// ---------------------------------------------------------------------------
// Controls pod (windowed + fullscreen HUD)
// ---------------------------------------------------------------------------

fn pod_hover(ui: &Ui, id: Id, rect: Rect, enabled: bool) -> (Response, f32, bool) {
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let response = ui.interact(rect, id, sense);
    let pressed = enabled && response.is_pointer_button_down_on();
    let t = if enabled {
        ui.ctx().animate_bool_with_time(
            response.id.with("hover"),
            response.hovered() || pressed,
            0.09,
        )
    } else {
        0.0
    };
    (response, t, pressed)
}

fn paint_focus_ring(painter: &egui::Painter, rect: Rect, radius: u8) {
    painter.rect_stroke(
        rect.expand(2.0),
        CornerRadius::same(radius.saturating_add(2)),
        Stroke::new(2.0, theme::FOCUS),
        StrokeKind::Outside,
    );
}

/// Paints and drives the controls pod. In windowed mode the caller passes the
/// pod rect (POD0 fill painted here); in fullscreen HUD it lays the same flat
/// controls out over the caller's opaque bottom bar.
pub(super) fn draw_pod_contents(
    app: &mut LurkrApp,
    ui: &mut Ui,
    watch: &mut Watch,
    rect: Rect,
    stage: Stage,
    spec: &PodSpec,
    id_salt: &str,
) {
    let painter = ui.painter().clone();
    if !spec.fullscreen {
        painter.rect_filled(rect, CornerRadius::same(theme::R_SM), theme::POD0);
        painter.rect_stroke(
            rect,
            CornerRadius::same(theme::R_SM),
            Stroke::new(1.0, theme::LINE1),
            StrokeKind::Inside,
        );
    }
    let cy = rect.center().y;
    let left = rect.left() + spec.pad_x;
    let right = rect.right() - spec.pad_x;
    let inner_w = (right - left).max(1.0);

    let play_enabled = matches!(stage, Stage::Live | Stage::Paused);
    let mute_enabled = play_enabled;
    let slider_enabled = play_enabled;
    let live_enabled = play_enabled;
    let quality_enabled = !watch.qualities.is_empty()
        && matches!(stage, Stage::Live | Stage::Paused | Stage::Error);

    // ---- Geometry: left cluster, right cluster, quality and LIVE widths ----
    let play_rect = Rect::from_min_size(pos2(left, cy - 18.0), vec2(36.0, 36.0));
    let mute_rect = Rect::from_min_size(
        pos2(play_rect.right() + 8.0, cy - 16.0),
        vec2(32.0, 32.0),
    );
    let slider_rect = if !spec.drop_slider && spec.slider_w > 0.0 && inner_w > 20.0 {
        Some(Rect::from_min_size(
            pos2(mute_rect.right() + 6.0, cy - 16.0),
            vec2(spec.slider_w, 32.0),
        ))
    } else {
        None
    };
    let quality_x = match slider_rect {
        Some(r) => r.right() + 12.0,
        None => mute_rect.right() + 12.0,
    };

    // Fullscreen cluster: exit-fullscreen icon + optional ESC keycap.
    let mut esc_rect: Option<Rect> = None;
    let full_x;
    if spec.fullscreen && spec.show_esc {
        let er = Rect::from_min_size(pos2(right - 28.0, cy - 10.0), vec2(28.0, 20.0));
        esc_rect = Some(er);
        full_x = er.left() - 8.0 - 32.0;
    } else {
        full_x = right - 32.0;
    }
    let full_rect = Rect::from_min_size(pos2(full_x, cy - 16.0), vec2(32.0, 32.0));

    let behind = watch.behind_live.filter(|value| value.is_finite());
    let far_behind = behind.is_some_and(|value| value > 8.0);
    let live_outlined =
        stage != Stage::Paused && !(stage == Stage::Live && far_behind);
    let live_label = if live_outlined {
        "LIVE".to_string()
    } else if stage == Stage::Paused || !far_behind {
        // Behind-live seconds are only advertised while playback is running;
        // a paused player simply reads `GO LIVE`.
        "GO LIVE".to_string()
    } else {
        format!("GO LIVE {}", stage::format_live_edge(behind))
    };
    let live_font = theme::font_silks_bold(10.0);
    let live_label_w = ui
        .painter()
        .layout_no_wrap(live_label.clone(), live_font.clone(), theme::TEXT_HI)
        .size()
        .x;
    let live_lead_w = if live_outlined { 6.0 } else { 16.0 };
    // The amber GO LIVE button carries the behind-live seconds ("GO LIVE
    // -14s"). Give that label tighter side padding so the full label fits
    // inside the button at both targets instead of being ellipsized.
    let live_gap = if live_outlined { 6.0 } else { 4.0 };
    let live_pad_x = if live_outlined { 24.0 } else { 16.0 };
    let control_h = if spec.compact { 30.0 } else { 32.0 };
    let live_h = control_h;
    let live_w = (live_lead_w + live_gap + live_label_w + live_pad_x).clamp(72.0, 132.0);
    let cluster_gap = if spec.fullscreen {
        10.0
    } else if spec.compact {
        6.0
    } else {
        8.0
    };
    // Theater is a windowed-only mode, so its button sits left of fullscreen
    // in the windowed pod and is absent from the fullscreen HUD.
    let theater_rect = if spec.fullscreen {
        None
    } else {
        Some(Rect::from_min_size(
            pos2(full_x - cluster_gap - 32.0, cy - 16.0),
            vec2(32.0, 32.0),
        ))
    };
    let live_right_anchor = theater_rect
        .map(|rect| rect.left())
        .unwrap_or(full_rect.left());
    let live_rect = Rect::from_min_size(
        pos2(live_right_anchor - cluster_gap - live_w, cy - live_h * 0.5),
        vec2(live_w, live_h),
    );

    // Quality button: auto width, capped by room left of LIVE.
    let quality = quality_label(watch);
    let q_font = theme::font_silks(10.0);
    let q_label_w = ui
        .painter()
        .layout_no_wrap(quality.clone(), q_font.clone(), theme::TEXT_HI)
        .size()
        .x;
    let q_h = control_h;
    let q_min = 84.0_f32.min(spec.quality_max_w);
    let q_max = spec.quality_max_w.max(q_min);
    let desired_q = (q_label_w + 6.0 + 12.0 + 20.0).clamp(q_min, q_max);
    let room_q = (live_rect.left() - 8.0 - quality_x).max(48.0);
    let q_w = desired_q.min(room_q);
    let quality_rect = Rect::from_min_size(pos2(quality_x, cy - q_h * 0.5), vec2(q_w, q_h));
    app.quality_btn_rect = Some(quality_rect);

    // ---- Play / Pause ------------------------------------------------------
    let (play_resp, play_t, play_pressed) = pod_hover(
        ui,
        ui.make_persistent_id((id_salt, "play")),
        play_rect,
        play_enabled,
    );
    {
        let p = ui.painter();
        let radius = CornerRadius::same(theme::R_SM);
        let fg;
        if !play_enabled {
            p.rect_filled(play_rect, radius, theme::SURFACE1);
            p.rect_stroke(
                play_rect,
                radius,
                Stroke::new(1.0, theme::LINE1),
                StrokeKind::Inside,
            );
            fg = theme::TEXT_OFF;
        } else if !watch.playing {
            let fill = if play_pressed {
                theme::ACCENT_PRESS
            } else {
                theme::mix(theme::ACCENT, theme::ACCENT_HI, play_t)
            };
            p.rect_filled(play_rect, radius, fill);
            p.line_segment(
                [
                    pos2(play_rect.left() + 10.0, play_rect.top() + 1.0),
                    pos2(play_rect.right() - 10.0, play_rect.top() + 1.0),
                ],
                Stroke::new(1.0, Color32::from_white_alpha(36)),
            );
            fg = Color32::WHITE;
        } else {
            let fill = if play_pressed {
                theme::ACCENT_PRESS_BORDER
            } else {
                theme::mix(theme::SURFACE2, theme::SURFACE3, play_t * 0.6)
            };
            let border = if play_pressed {
                theme::VIOLET
            } else {
                theme::mix(theme::LINE2, theme::LINE3, play_t)
            };
            p.rect_filled(play_rect, radius, fill);
            p.rect_stroke(play_rect, radius, Stroke::new(1.0, border), StrokeKind::Inside);
            fg = theme::mix(theme::CHAT_BODY, Color32::WHITE, play_t * 0.4);
        }
        if play_enabled && play_resp.has_focus() {
            paint_focus_ring(p, play_rect, theme::R_SM);
        }
        let icon_center = play_rect.center()
            + if play_pressed {
                vec2(0.0, 1.0)
            } else {
                Vec2::ZERO
            };
        let icon = if watch.playing { Icon::Pause } else { Icon::Play };
        theme::paint_icon(
            p,
            icon,
            Rect::from_center_size(icon_center, Vec2::splat(18.0)),
            fg,
            1.7,
        );
    }
    let play_tip = if watch.playing {
        "Pause (Space)"
    } else {
        "Play (Space)"
    };
    let play_resp = if play_enabled {
        play_resp.on_hover_cursor(CursorIcon::PointingHand)
    } else {
        play_resp
    };
    let play_resp = if spec.fullscreen {
        play_resp
    } else {
        super::tooltip_below(play_resp, play_tip)
    };
    if play_resp.clicked() && play_enabled {
        watch.playing = !watch.playing;
        if app.fullscreen {
            watch.hud_until = Some(Instant::now() + stage::HUD_TIMEOUT);
        }
    }

    // ---- Mute --------------------------------------------------------------
    let (mute_resp, mute_t, mute_pressed) = pod_hover(
        ui,
        ui.make_persistent_id((id_salt, "mute")),
        mute_rect,
        mute_enabled,
    );
    {
        let p = ui.painter();
        let radius = CornerRadius::same(theme::R_SM);
        let fg;
        if !mute_enabled {
            p.rect_filled(mute_rect, radius, theme::SURFACE1);
            p.rect_stroke(
                mute_rect,
                radius,
                Stroke::new(1.0, theme::LINE1),
                StrokeKind::Inside,
            );
            fg = theme::TEXT_OFF;
        } else if watch.muted {
            let fill = if mute_pressed {
                theme::mix(theme::LIVE_SOFT, theme::LIVE_SOFT_HI, 0.35)
            } else {
                theme::mix(theme::LIVE_SOFT, theme::LIVE_SOFT_HI, mute_t)
            };
            let border = theme::mix(theme::LIVE_BORDER, theme::LIVE_BORDER_HI, mute_t);
            p.rect_filled(mute_rect, radius, fill);
            p.rect_stroke(mute_rect, radius, Stroke::new(1.0, border), StrokeKind::Inside);
            fg = theme::LIVE_TEXT;
        } else {
            if mute_pressed || mute_t > 0.01 {
                let fill = if mute_pressed {
                    theme::PURPLE_SOFT
                } else {
                    theme::alpha(theme::SURFACE2, (255.0 * mute_t).round() as u8)
                };
                let border = if mute_pressed {
                    theme::VIOLET
                } else {
                    theme::alpha(theme::LINE3, (255.0 * mute_t).round() as u8)
                };
                p.rect_filled(mute_rect, radius, fill);
                p.rect_stroke(mute_rect, radius, Stroke::new(1.0, border), StrokeKind::Inside);
            }
            fg = if mute_pressed {
                theme::TEXT_HI
            } else {
                theme::mix(theme::TEXT_MID, Color32::WHITE, mute_t)
            };
        }
        if mute_enabled && mute_resp.has_focus() {
            paint_focus_ring(p, mute_rect, theme::R_SM);
        }
        let icon_center = mute_rect.center()
            + if mute_pressed {
                vec2(0.0, 1.0)
            } else {
                Vec2::ZERO
            };
        let icon = if watch.muted {
            Icon::VolumeMute
        } else {
            Icon::VolumeOn
        };
        theme::paint_icon(
            p,
            icon,
            Rect::from_center_size(icon_center, Vec2::splat(18.0)),
            fg,
            1.55,
        );
    }
    let mute_tip = if watch.muted { "Unmute" } else { "Mute" };
    let mute_resp = if mute_enabled {
        mute_resp.on_hover_cursor(CursorIcon::PointingHand)
    } else {
        mute_resp
    };
    let mute_resp = if spec.fullscreen {
        mute_resp
    } else {
        super::tooltip_below(mute_resp, mute_tip)
    };
    if mute_resp.clicked() && mute_enabled {
        watch.muted = !watch.muted;
    }

    // ---- Volume slider -----------------------------------------------------
    if let Some(sr) = slider_rect {
        let mut volume = watch.volume;
        let muted = watch.muted;
        let slider_resp = ui
            .scope_builder(
                UiBuilder::new()
                    .max_rect(sr)
                    .layout(Layout::left_to_right(Align::Center))
                    .id_salt((id_salt, "slider")),
                |ui| theme::slider(ui, &mut volume, spec.slider_w, slider_enabled, muted),
            )
            .inner;
        watch.volume = volume;
        if slider_resp.changed() {
            app.volume = watch.volume.clamp(0.0, 1.0);
            app.volume_save_at = Some(Instant::now() + Duration::from_millis(350));
        }
    }

    // ---- Quality -----------------------------------------------------------
    let (q_resp, q_t, q_pressed) = pod_hover(
        ui,
        ui.make_persistent_id((id_salt, "quality")),
        quality_rect,
        quality_enabled,
    );
    {
        let p = ui.painter();
        let radius = CornerRadius::same(theme::R_SM);
        let (fill, border, fg, chev) = if quality_enabled {
            let fill = if q_pressed {
                theme::ACCENT_PRESS_BORDER
            } else {
                theme::SURFACE2
            };
            let border = if q_pressed {
                theme::VIOLET
            } else {
                theme::mix(theme::LINE2, theme::LINE3, q_t)
            };
            (
                fill,
                border,
                theme::TEXT_HI,
                theme::mix(theme::TEXT_MID, theme::TEXT_HI, q_t),
            )
        } else {
            (theme::SURFACE1, theme::LINE1, theme::TEXT_OFF, theme::TEXT_OFF)
        };
        p.rect_filled(quality_rect, radius, fill);
        p.rect_stroke(quality_rect, radius, Stroke::new(1.0, border), StrokeKind::Inside);
        if quality_enabled && q_resp.has_focus() {
            paint_focus_ring(p, quality_rect, theme::R_SM);
        }
        let label_max = (q_w - 10.0 - 6.0 - 12.0 - 10.0).max(12.0);
        let lg = theme::single_galley(p, &quality, q_font, fg, label_max);
        p.galley(
            pos2(
                quality_rect.left() + 10.0,
                quality_rect.center().y - lg.size().y * 0.5,
            ),
            lg,
            fg,
        );
        let chev_rect = Rect::from_center_size(
            pos2(quality_rect.right() - 10.0 - 6.0, quality_rect.center().y),
            Vec2::splat(12.0),
        );
        theme::paint_icon(p, Icon::ChevronDown, chev_rect, chev, 1.35);
    }
    let q_tip = if watch.qualities.is_empty()
        && matches!(stage, Stage::Live | Stage::Paused | Stage::Error)
    {
        "Quality list loading…"
    } else {
        "Stream quality"
    };
    let q_resp = if quality_enabled {
        q_resp.on_hover_cursor(CursorIcon::PointingHand)
    } else {
        q_resp
    };
    let q_resp = if spec.fullscreen {
        q_resp
    } else {
        super::tooltip_below(q_resp, q_tip)
    };
    if q_resp.clicked() && quality_enabled {
        let selected_idx = watch
            .qualities
            .iter()
            .position(|option| option.key == watch.selected_quality)
            .unwrap_or(0);
        if app.video_surface.is_some()
            && app.parent_hwnd != 0
            && crate::popup_menu::available()
        {
            let labels: Vec<String> = watch
                .qualities
                .iter()
                .map(|option| option.label.clone())
                .collect();
            let ppp = ui.ctx().pixels_per_point();
            let menu_h_logical = labels.len() as f32 * 30.0 + 6.0;
            let cx = (quality_rect.left() * ppp).round() as i32;
            let cy_client =
                ((quality_rect.top() - menu_h_logical) * ppp).round().max(0.0) as i32;
            if let Some(index) = crate::popup_menu::show_at_client(
                app.parent_hwnd,
                cx,
                cy_client,
                &labels,
                selected_idx,
            ) && let Some(option) = watch.qualities.get(index)
            {
                watch.req_quality = Some(option.key.clone());
            }
            app.quality_menu_open = false;
            app.quality_menu_just_opened = false;
        } else {
            app.quality_menu_open = true;
            app.quality_menu_just_opened = true;
            app.quality_menu_sel = selected_idx;
        }
    }

    // ---- LIVE / jump to live edge -----------------------------------------
    let (l_resp, l_t, l_pressed) = pod_hover(
        ui,
        ui.make_persistent_id((id_salt, "live")),
        live_rect,
        live_enabled,
    );
    {
        let p = ui.painter();
        let radius = CornerRadius::same(theme::R_SM);
        let fg;
        if live_outlined {
            if !live_enabled {
                p.rect_filled(live_rect, radius, theme::SURFACE1);
                p.rect_stroke(
                    live_rect,
                    radius,
                    Stroke::new(1.0, theme::LINE1),
                    StrokeKind::Inside,
                );
                fg = theme::TEXT_OFF;
            } else {
                let fill = if l_pressed {
                    theme::mix(theme::LIVE_SOFT_HI, theme::LIVE_SOFT, 0.35)
                } else {
                    theme::mix(theme::LIVE_SOFT, theme::LIVE_SOFT_HI, l_t)
                };
                let border = if l_pressed {
                    theme::LIVE_BORDER_HI
                } else {
                    theme::mix(theme::LIVE_BORDER, theme::LIVE_BORDER_HI, l_t)
                };
                p.rect_filled(live_rect, radius, fill);
                p.rect_stroke(live_rect, radius, Stroke::new(1.0, border), StrokeKind::Inside);
                fg = theme::LIVE_PALE;
            }
        } else {
            let fill = if l_pressed {
                Color32::from_rgb(0xE0, 0xA6, 0x3A)
            } else {
                theme::mix(theme::AMBER, Color32::from_rgb(0xFF, 0xD0, 0x7A), l_t)
            };
            p.rect_filled(live_rect, radius, fill);
            fg = theme::AMBER_INK;
        }
        if live_enabled && l_resp.has_focus() {
            paint_focus_ring(p, live_rect, theme::R_SM);
        }
        let label_max = (live_w - live_pad_x - live_lead_w - live_gap).max(12.0);
        let lg = theme::single_galley(p, &live_label, live_font, fg, label_max);
        let content_w = live_lead_w + live_gap + lg.size().x;
        let start_x = live_rect.center().x - content_w * 0.5;
        if live_outlined {
            let dot_color = if live_enabled {
                theme::LIVE
            } else {
                theme::TEXT_OFF
            };
            p.circle_filled(pos2(start_x + 3.0, live_rect.center().y), 3.0, dot_color);
        } else {
            theme::paint_icon(
                p,
                Icon::JumpLive,
                Rect::from_center_size(pos2(start_x + 8.0, live_rect.center().y), Vec2::splat(16.0)),
                fg,
                1.5,
            );
        }
        p.galley(
            pos2(
                start_x + live_lead_w + live_gap,
                live_rect.center().y - lg.size().y * 0.5,
            ),
            lg,
            fg,
        );
    }
    let l_resp = if live_enabled {
        l_resp.on_hover_cursor(CursorIcon::PointingHand)
    } else {
        l_resp
    };
    let l_resp = if spec.fullscreen {
        l_resp
    } else {
        super::tooltip_below(l_resp, "Jump to live edge (L)")
    };
    if l_resp.clicked() && live_enabled {
        watch.playing = true;
        if let Some(playback) = &watch.playback {
            playback.go_live();
        }
        if app.fullscreen {
            watch.hud_until = Some(Instant::now() + stage::HUD_TIMEOUT);
        }
    }

    // ---- Theater (windowed only) -------------------------------------------
    if let Some(tr) = theater_rect {
        let (t_resp, t_t, t_pressed) = pod_hover(
            ui,
            ui.make_persistent_id((id_salt, "theater")),
            tr,
            true,
        );
        let active = app.theater;
        {
            let p = ui.painter();
            let radius = CornerRadius::same(theme::R_SM);
            if active {
                let fill = if t_pressed {
                    theme::mix(theme::PURPLE_SOFT, theme::PURPLE_SOFT_HI, 0.35)
                } else {
                    theme::mix(theme::PURPLE_SOFT, theme::PURPLE_SOFT_HI, t_t)
                };
                let border = theme::mix(theme::VIOLET, theme::FOCUS, t_t);
                p.rect_filled(tr, radius, fill);
                p.rect_stroke(
                    tr,
                    radius,
                    Stroke::new(1.0, border),
                    StrokeKind::Inside,
                );
            } else if t_pressed || t_t > 0.01 {
                let fill = if t_pressed {
                    theme::PURPLE_SOFT
                } else {
                    theme::alpha(theme::SURFACE2, (255.0 * t_t).round() as u8)
                };
                let border = if t_pressed {
                    theme::VIOLET
                } else {
                    theme::alpha(theme::LINE3, (255.0 * t_t).round() as u8)
                };
                p.rect_filled(tr, radius, fill);
                p.rect_stroke(
                    tr,
                    radius,
                    Stroke::new(1.0, border),
                    StrokeKind::Inside,
                );
            }
            if t_resp.has_focus() {
                paint_focus_ring(p, tr, theme::R_SM);
            }
            let fg = if active || t_pressed {
                theme::TEXT_HI
            } else {
                theme::mix(theme::TEXT_MID, Color32::WHITE, t_t)
            };
            let icon_center = tr.center()
                + if t_pressed {
                    vec2(0.0, 1.0)
                } else {
                    Vec2::ZERO
                };
            theme::paint_icon(
                p,
                Icon::Theater,
                Rect::from_center_size(icon_center, Vec2::splat(19.0)),
                fg,
                1.55,
            );
        }
        let tip = if active {
            "Exit theater mode (T)"
        } else {
            "Theater mode (T)"
        };
        let t_resp =
            super::tooltip_below(t_resp.on_hover_cursor(CursorIcon::PointingHand), tip);
        if t_resp.clicked() {
            app.set_theater(!active);
        }
    }

    // ---- Fullscreen --------------------------------------------------------
    let (f_resp, f_t, f_pressed) = pod_hover(
        ui,
        ui.make_persistent_id((id_salt, "fullscreen")),
        full_rect,
        true,
    );
    {
        let p = ui.painter();
        let radius = CornerRadius::same(theme::R_SM);
        if f_pressed || f_t > 0.01 {
            let fill = if f_pressed {
                theme::PURPLE_SOFT
            } else {
                theme::alpha(theme::SURFACE2, (255.0 * f_t).round() as u8)
            };
            let border = if f_pressed {
                theme::VIOLET
            } else {
                theme::alpha(theme::LINE3, (255.0 * f_t).round() as u8)
            };
            p.rect_filled(full_rect, radius, fill);
            p.rect_stroke(full_rect, radius, Stroke::new(1.0, border), StrokeKind::Inside);
        }
        if f_resp.has_focus() {
            paint_focus_ring(p, full_rect, theme::R_SM);
        }
        let fg = if f_pressed {
            theme::TEXT_HI
        } else {
            theme::mix(theme::TEXT_MID, Color32::WHITE, f_t)
        };
        let icon_center = full_rect.center()
            + if f_pressed {
                vec2(0.0, 1.0)
            } else {
                Vec2::ZERO
            };
        let icon = if app.fullscreen {
            Icon::ExitFullscreen
        } else {
            Icon::Fullscreen
        };
        theme::paint_icon(
            p,
            icon,
            Rect::from_center_size(icon_center, Vec2::splat(18.0)),
            fg,
            1.55,
        );
    }
    let full_tip = if app.fullscreen {
        "Exit fullscreen (Esc)"
    } else {
        "Fullscreen (F)"
    };
    let f_resp = f_resp.on_hover_cursor(CursorIcon::PointingHand);
    let f_resp = if spec.fullscreen {
        f_resp
    } else {
        super::tooltip_below(f_resp, full_tip)
    };
    if f_resp.clicked() {
        app.set_fullscreen(!app.fullscreen);
    }

    // ---- Fullscreen ESC keycap --------------------------------------------
    if let Some(er) = esc_rect {
        let p = ui.painter();
        p.rect_filled(er, CornerRadius::same(theme::R_XS), theme::SURFACE1);
        p.rect_stroke(
            er,
            CornerRadius::same(theme::R_XS),
            Stroke::new(1.0, theme::LINE2),
            StrokeKind::Inside,
        );
        let g = p.layout_no_wrap("ESC".to_string(), theme::font_silks(9.0), theme::TEXT_LO);
        p.galley(
            pos2(er.center().x - g.size().x * 0.5, er.center().y - g.size().y * 0.5),
            g,
            theme::TEXT_LO,
        );
    }
}
