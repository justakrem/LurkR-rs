//! Watch stage state machine, designed slates (A–D), fullscreen HUD and the
//! native video surface bounds sync.

use super::watch::{self, PodSpec, display_name, stream_title};
use super::*;
use eframe::egui::text::{LayoutJob, TextFormat, TextWrapping};
use eframe::egui::{FontId, Galley, Painter, UiBuilder};

/// Fullscreen HUD stays visible this long after the last pointer/key input.
pub const HUD_TIMEOUT: Duration = Duration::from_millis(2500);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Live,
    Tuning,
    Paused,
    Offline,
    Error,
    AdBreak,
}

pub fn stage_of(watch: &Watch) -> Stage {
    if watch.offline {
        Stage::Offline
    } else if watch.error.is_some() {
        Stage::Error
    } else if watch.ad.fallback {
        Stage::AdBreak
    } else if !watch.playing {
        Stage::Paused
    } else if watch.status != "playing" {
        Stage::Tuning
    } else {
        Stage::Live
    }
}

pub fn live_edge_color(_watch: &Watch, behind: Option<f64>) -> Color32 {
    match behind {
        None => theme::TEXT_LO,
        Some(value) if value <= 8.0 => theme::MINT,
        Some(value) if value <= 20.0 => theme::AMBER,
        Some(_) => theme::LIVE_TEXT,
    }
}

/// Whole-second live-edge value (`-7s`, or `—` when unknown).
pub(super) fn format_live_edge(behind: Option<f64>) -> String {
    match behind {
        Some(value) if value.is_finite() => format!("-{}s", value.max(0.0).round() as i64),
        _ => "—".to_string(),
    }
}

/// Ad-block state mapping for the status strip and fullscreen HUD.
pub(super) struct AdStatus {
    pub icon: Icon,
    pub color: Color32,
    pub value: &'static str,
    pub value_color: Color32,
    pub detail: &'static str,
}

pub(super) fn ad_status(watch: &Watch) -> AdStatus {
    let ad = &watch.ad;
    let stage = stage_of(watch);
    if !ad.enabled {
        AdStatus {
            icon: Icon::ShieldOff,
            color: theme::TEXT_LO,
            value: "OFF",
            value_color: theme::TEXT_LO,
            detail: "Native ad-blocking is disabled.",
        }
    } else if ad.fallback {
        AdStatus {
            icon: Icon::ShieldAlert,
            color: theme::LIVE_TEXT,
            value: "FALLBACK · AUDIO MUTED",
            value_color: theme::LIVE_TEXT,
            detail: "No clean feed was available, so playback is muted and hidden behind the overlay.",
        }
    } else if ad.blocking && ad.midroll {
        AdStatus {
            icon: Icon::ShieldAlert,
            color: theme::AMBER,
            value: "MIDROLL HANDLED",
            value_color: theme::AMBER,
            detail: "A midroll is being blocked on a clean backup stream.",
        }
    } else if ad.blocking {
        AdStatus {
            icon: Icon::ShieldAlert,
            color: theme::AMBER,
            value: "ACTIVE",
            value_color: theme::AMBER,
            detail: "An ad was detected and is being blocked.",
        }
    } else if matches!(stage, Stage::Tuning | Stage::Error | Stage::Offline) {
        AdStatus {
            icon: Icon::ShieldOff,
            color: theme::TEXT_LO,
            value: "STANDBY",
            value_color: theme::TEXT_LO,
            detail: "Waiting for playback telemetry.",
        }
    } else {
        AdStatus {
            icon: Icon::ShieldCheck,
            color: theme::MINT,
            value: "ACTIVE",
            value_color: theme::MINT,
            detail: "Ads are filtered out before they reach the player.",
        }
    }
}

/// 16:9 rectangle fitted and centered inside `area`.
pub(super) fn fit_16_9(area: Rect) -> Rect {
    let h = area.height().min(area.width() * 9.0 / 16.0).max(1.0);
    let w = h * 16.0 / 9.0;
    Rect::from_center_size(area.center(), vec2(w, h))
}

/// Centered wrapped paragraph with measured ellipsis (halign Center, so paint
/// the returned galley with its origin x at the paragraph center).
pub(super) fn centered_wrap(
    painter: &Painter,
    text: &str,
    font: FontId,
    color: Color32,
    max_width: f32,
    max_rows: usize,
    line_height: f32,
) -> Arc<Galley> {
    let mut job = LayoutJob::default();
    job.halign = Align::Center;
    job.wrap = TextWrapping {
        max_width: max_width.max(16.0),
        max_rows,
        break_anywhere: false,
        overflow_character: Some('…'),
    };
    job.append(
        &text.replace(['\n', '\r', '\t'], " "),
        0.0,
        TextFormat {
            font_id: font,
            color,
            line_height: Some(line_height),
            ..Default::default()
        },
    );
    painter.layout_job(job)
}

// ---------------------------------------------------------------------------
// Fullscreen HUD
// ---------------------------------------------------------------------------

/// Draws the fullscreen watch view: opaque HUD bars when visible, pure fitted
/// video when hidden, and full-window slates for non-live states.
pub(super) fn draw_fullscreen(app: &mut LurkrApp, ui: &mut Ui, watch: &mut Watch) {
    let ctx = ui.ctx().clone();
    let now = Instant::now();
    let stage = stage_of(watch);
    let screen = ui.max_rect();
    let compact = screen.width() < 1280.0;
    app.quality_btn_rect = None;
    if !matches!(stage, Stage::Live | Stage::Paused) {
        app.quality_menu_open = false;
    }

    // Any pointer or key activity resets the HUD deadline while playing.
    let activity = ctx.input(|i| {
        i.pointer.delta() != Vec2::ZERO
            || i.pointer.any_click()
            || i.events.iter().any(|event| {
                matches!(
                    event,
                    egui::Event::Key { pressed: true, .. }
                        | egui::Event::PointerButton { .. }
                        | egui::Event::MouseWheel { .. }
                )
            })
    });
    if activity && stage == Stage::Live {
        watch.hud_until = Some(now + HUD_TIMEOUT);
    }
    let hud_live = watch.hud_until.is_some_and(|until| until > now) || app.quality_menu_open;
    let hud_visible = stage == Stage::Live && hud_live;

    let painter = ui.painter().clone();
    let bottom_bar = Rect::from_min_max(
        pos2(screen.left(), screen.bottom() - 52.0),
        screen.max,
    );

    match stage {
        Stage::Live => {
            app.set_cursor_hidden(!hud_visible);
            painter.rect_filled(screen, CornerRadius::ZERO, theme::INK0);
            let (top_h, bottom_h) = if hud_visible { (36.0, 52.0) } else { (0.0, 0.0) };
            let area = Rect::from_min_max(
                pos2(screen.left(), screen.top() + top_h),
                pos2(screen.right(), screen.bottom() - bottom_h),
            );
            let stage_rect = fit_16_9(area);
            painter.rect_filled(stage_rect, CornerRadius::ZERO, theme::INK0);
            watch::sync_surface(app, &ctx, stage_rect, Stage::Live);
            if app.video_surface.is_none() && watch.video.is_some() {
                painter.add(crate::video::shape(stage_rect));
            }
            if hud_visible {
                let top = Rect::from_min_size(screen.min, vec2(screen.width(), 36.0));
                draw_fullscreen_top(ui, top, watch, &app.images);
                painter.rect_filled(bottom_bar, CornerRadius::ZERO, theme::INK1);
                painter.rect_filled(
                    Rect::from_min_size(bottom_bar.min, vec2(bottom_bar.width(), 1.0)),
                    CornerRadius::ZERO,
                    theme::LINE1,
                );
                let spec = PodSpec::fullscreen(screen.width());
                watch::draw_pod_contents(app, ui, watch, bottom_bar, Stage::Live, &spec, "fs-live");
            }
        }
        Stage::Paused => {
            app.set_cursor_hidden(false);
            painter.rect_filled(screen, CornerRadius::ZERO, theme::SLATE);
            let slate_rect = Rect::from_min_max(screen.min, pos2(screen.right(), bottom_bar.top()));
            watch::sync_surface(app, &ctx, slate_rect, Stage::Paused);
            draw_slate(ui, slate_rect, watch, Stage::Paused, compact, true);
            painter.rect_filled(bottom_bar, CornerRadius::ZERO, theme::INK1);
            painter.rect_filled(
                Rect::from_min_size(bottom_bar.min, vec2(bottom_bar.width(), 1.0)),
                CornerRadius::ZERO,
                theme::LINE1,
            );
            let spec = PodSpec::fullscreen(screen.width());
            watch::draw_pod_contents(app, ui, watch, bottom_bar, Stage::Paused, &spec, "fs-paused");
        }
        Stage::Tuning | Stage::Offline | Stage::Error | Stage::AdBreak => {
            app.set_cursor_hidden(false);
            painter.rect_filled(screen, CornerRadius::ZERO, theme::SLATE);
            watch::sync_surface(app, &ctx, screen, stage);
            draw_slate(ui, screen, watch, stage, compact, true);
        }
    }
}

/// Opaque 36 px fullscreen top bar: identity left, status right, no boxes.
fn draw_fullscreen_top(
    ui: &Ui,
    rect: Rect,
    watch: &Watch,
    images: &crate::images::ImageCache,
) {
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::ZERO, theme::INK1);
    painter.rect_filled(
        Rect::from_min_size(pos2(rect.left(), rect.bottom() - 1.0), vec2(rect.width(), 1.0)),
        CornerRadius::ZERO,
        theme::LINE1,
    );
    let cy = rect.center().y;
    let name = display_name(watch);
    let title = stream_title(watch);

    // Right cluster widths (ad-block icon+text, live edge, quality label).
    let ad = ad_status(watch);
    let ad_text = format!("AD-BLOCK {}", ad.value);
    let ad_font = theme::font_silks_bold(9.0);
    let ad_text_w = theme::text_width(painter, &ad_text, ad_font.clone());
    let edge = watch.behind_live;
    let edge_value = format_live_edge(edge);
    let edge_color = live_edge_color(watch, edge);
    let silks = theme::font_silks(9.0);
    let edge_label_w = theme::text_width(painter, "LIVE EDGE", silks.clone());
    let edge_value_w = theme::text_width(painter, &edge_value, theme::font_silks_bold(9.0));
    let quality = quality_label(watch);
    let quality_w = theme::text_width(painter, &quality, silks.clone());
    let right_w = 12.0 + 5.0 + ad_text_w + 16.0 + edge_label_w + 5.0 + edge_value_w + 16.0 + quality_w;
    let mut rx = rect.right() - 16.0 - right_w;

    // Ad-block state: icon + `AD-BLOCK <state>`.
    theme::paint_icon(
        painter,
        ad.icon,
        Rect::from_center_size(pos2(rx + 6.0, cy), Vec2::splat(12.0)),
        ad.color,
        1.3,
    );
    rx += 12.0 + 5.0;
    let g = painter.layout_no_wrap(ad_text, ad_font, ad.value_color);
    painter.galley(pos2(rx, cy - g.size().y * 0.5), g, ad.value_color);
    rx += ad_text_w + 16.0;
    // Live edge.
    let g = painter.layout_no_wrap("LIVE EDGE".to_string(), silks.clone(), theme::TEXT_LO);
    painter.galley(pos2(rx, cy - g.size().y * 0.5), g, theme::TEXT_LO);
    rx += edge_label_w + 5.0;
    let g = painter.layout_no_wrap(edge_value, theme::font_silks_bold(9.0), edge_color);
    painter.galley(pos2(rx, cy - g.size().y * 0.5), g, edge_color);
    rx += edge_value_w + 16.0;
    // Quality label in canonical casing.
    let g = painter.layout_no_wrap(quality, silks, theme::TEXT_LO);
    painter.galley(pos2(rx, cy - g.size().y * 0.5), g, theme::TEXT_LO);

    // Left: avatar 22 r6, display name, title (hidden below 900 px width).
    let mut x = rect.left() + 16.0;
    let avatar_rect = Rect::from_min_size(pos2(x, cy - 11.0), vec2(22.0, 22.0));
    let avatar_tex = watch
        .info
        .as_ref()
        .map(|info| info.avatar_url.trim())
        .filter(|url| !url.is_empty())
        .and_then(|url| images.texture(url));
    theme::paint_avatar_in(painter, avatar_rect, avatar_tex, &name, 6);
    x += 22.0 + 8.0;
    let avail = (rx - 16.0 - x).max(0.0);
    if avail < 24.0 {
        return;
    }
    let show_title = rect.width() >= 900.0 && !title.is_empty();
    let name_max = if show_title { (avail * 0.42).clamp(48.0, 280.0) } else { avail };
    let ng = theme::single_galley(painter, &name, theme::font_vt(22.0), theme::TEXT_HI, name_max);
    painter.galley(pos2(x, cy - ng.size().y * 0.5), ng.clone(), theme::TEXT_HI);
    if show_title {
        x += ng.size().x + 10.0;
        let tmax = (rx - 16.0 - x).max(12.0);
        if tmax > 24.0 {
            let tg = theme::single_galley(painter, &title, theme::font_vt(18.0), theme::TEXT_MID, tmax);
            painter.galley(pos2(x, cy - tg.size().y * 0.5), tg, theme::TEXT_MID);
        }
    }
}

// ---------------------------------------------------------------------------
// State slates
// ---------------------------------------------------------------------------

/// Paints one designed slate filling `rect`. Buttons and the paused play disc
/// are interactive through `ui`.
pub(super) fn draw_slate(
    ui: &mut Ui,
    rect: Rect,
    watch: &mut Watch,
    stage: Stage,
    compact: bool,
    fullscreen: bool,
) {
    let painter = ui.painter().clone();
    let p = painter.with_clip_rect(rect.intersect(painter.clip_rect()));
    p.rect_filled(rect, CornerRadius::ZERO, theme::SLATE);
    if rect.height() >= 380.0 {
        theme::scanlines(&p, rect, 6);
    }
    theme::corner_marks(&p, rect, if compact { 14.0 } else { 20.0 }, theme::LINE3);
    match stage {
        Stage::Tuning => draw_tuning_slate(ui, rect, watch, compact, &p),
        Stage::Paused => draw_paused_slate(ui, rect, watch, compact, fullscreen, &p),
        Stage::Offline => draw_offline_slate(ui, rect, watch, compact, fullscreen, &p),
        Stage::Error => draw_error_slate(ui, rect, watch, compact, fullscreen, &p),
        Stage::AdBreak => draw_ad_break_slate(ui, rect, watch, compact, &p),
        Stage::Live => {}
    }
}

/// A. Connecting / buffering — animated 5-bar tuner motif.
fn draw_tuning_slate(ui: &Ui, rect: Rect, watch: &Watch, compact: bool, p: &Painter) {
    let phase = ui.input(|i| i.time) as f32;
    let cx = rect.center().x;
    let connecting = watch.status == "connecting";
    let bars_size = if compact { vec2(80.0, 40.0) } else { vec2(96.0, 48.0) };
    let max_w = (rect.width() - 48.0).max(80.0);
    let headline = if connecting { "Tuning in…" } else { "Buffering…" };
    let subline = if connecting {
        format!("Resolving the live stream for #{}.", watch.channel)
    } else {
        "Catching back up to the live edge.".to_string()
    };
    let micro = humanize_detail(&watch.status_detail);

    let hg = theme::single_galley(
        p,
        headline,
        theme::font_vt(if compact { 26.0 } else { 30.0 }),
        theme::TEXT_HI,
        max_w,
    );
    let sg = theme::single_galley(
        p,
        &subline,
        theme::font_vt(if compact { 18.0 } else { 20.0 }),
        theme::TEXT_MID,
        max_w,
    );
    let mg = if micro.is_empty() {
        None
    } else {
        Some(theme::single_galley(
            p,
            &micro,
            theme::font_silks(9.0),
            theme::TEXT_LO,
            max_w,
        ))
    };
    let mut total = bars_size.y + 16.0 + hg.size().y + 6.0 + sg.size().y;
    if let Some(mg) = &mg {
        total += 10.0 + mg.size().y;
    }
    let mut y = rect.center().y - total * 0.5;

    let bars = Rect::from_min_size(pos2(cx - bars_size.x * 0.5, y), bars_size);
    theme::paint_tuner_bars(
        p,
        bars,
        [
            theme::VIOLET,
            theme::PURPLE_TEXT,
            theme::FOCUS,
            theme::PURPLE_TEXT,
            theme::VIOLET,
        ],
        phase,
        true,
    );
    y += bars_size.y + 16.0;
    p.galley(pos2(cx - hg.size().x * 0.5, y), hg.clone(), theme::TEXT_HI);
    y += hg.size().y + 6.0;
    p.galley(pos2(cx - sg.size().x * 0.5, y), sg.clone(), theme::TEXT_MID);
    y += sg.size().y;
    if let Some(mg) = mg {
        y += 10.0;
        p.galley(pos2(cx - mg.size().x * 0.5, y), mg.clone(), theme::TEXT_LO);
    }
}

/// B. Paused — static slate with clickable violet play disc.
fn draw_paused_slate(
    ui: &mut Ui,
    rect: Rect,
    watch: &mut Watch,
    compact: bool,
    fullscreen: bool,
    p: &Painter,
) {
    let cx = rect.center().x;
    let max_w = (rect.width() - 48.0).max(80.0);
    let hg = theme::single_galley(
        p,
        "Paused.",
        theme::font_vt(if compact { 28.0 } else { 32.0 }),
        theme::TEXT_HI,
        max_w,
    );
    let sg = theme::single_galley(
        p,
        "Press Space or click play to jump back in.",
        theme::font_vt(if compact { 18.0 } else { 20.0 }),
        theme::TEXT_MID,
        max_w,
    );
    let total = 56.0 + 14.0 + hg.size().y + 6.0 + sg.size().y;
    let mut y = rect.center().y - total * 0.5;

    let disc_center = pos2(cx, y + 28.0);
    let disc = Rect::from_center_size(disc_center, Vec2::splat(56.0));
    let resp = ui.interact(
        disc,
        ui.make_persistent_id(("watch-slate-resume", fullscreen as u8)),
        Sense::click(),
    );
    let t = ui.ctx().animate_bool_with_time(
        resp.id.with("hover"),
        resp.hovered() || resp.is_pointer_button_down_on(),
        0.09,
    );
    let pressed = resp.is_pointer_button_down_on();
    if t > 0.005 || resp.has_focus() || pressed {
        p.rect_stroke(
            disc.expand(2.0),
            theme::pill_radius(),
            Stroke::new(2.0, theme::alpha(theme::VIOLET, 72)),
            StrokeKind::Outside,
        );
    }
    let fill = if pressed {
        theme::ACCENT_PRESS
    } else {
        theme::mix(theme::ACCENT, theme::ACCENT_HI, t)
    };
    p.rect_filled(disc, theme::pill_radius(), fill);
    p.line_segment(
        [
            pos2(disc.left() + 16.0, disc.top() + 1.0),
            pos2(disc.right() - 16.0, disc.top() + 1.0),
        ],
        Stroke::new(1.0, Color32::from_white_alpha(36)),
    );
    let icon_c = disc_center + if pressed { vec2(0.0, 1.0) } else { Vec2::ZERO };
    theme::paint_icon(
        p,
        Icon::Play,
        Rect::from_center_size(icon_c, Vec2::splat(22.0)),
        Color32::WHITE,
        1.8,
    );
    if resp.has_focus() {
        p.rect_stroke(
            disc.expand(4.0),
            theme::pill_radius(),
            Stroke::new(2.0, theme::FOCUS),
            StrokeKind::Outside,
        );
    }
    let resp = tooltip_exact(resp.on_hover_cursor(CursorIcon::PointingHand), "Resume (Space)");
    if resp.clicked() {
        watch.playing = true;
    }

    y += 56.0 + 14.0;
    p.galley(pos2(cx - hg.size().x * 0.5, y), hg.clone(), theme::TEXT_HI);
    y += hg.size().y + 6.0;
    p.galley(pos2(cx - sg.size().x * 0.5, y), sg.clone(), theme::TEXT_MID);
}

fn friendly_error(watch: &Watch) -> String {
    let raw = watch.error.as_deref().unwrap_or("");
    let cleaned = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if cleaned.is_empty() {
        "Playback stopped unexpectedly.".to_string()
    } else {
        cleaned
    }
}

fn slate_button(ui: &mut Ui, rect: Rect, btn: theme::Btn<'_>) -> Response {
    ui.scope_builder(
        UiBuilder::new()
            .max_rect(rect)
            .layout(Layout::left_to_right(Align::Center)),
        |ui| theme::button(ui, btn),
    )
    .inner
}

/// C. Error — signal-lost badge, wrapped message, TRY AGAIN / BACK TO HOME.
fn draw_error_slate(
    ui: &mut Ui,
    rect: Rect,
    watch: &mut Watch,
    compact: bool,
    fullscreen: bool,
    p: &Painter,
) {
    let cx = rect.center().x;
    let error_text = friendly_error(watch);
    let max_w = (rect.width() - 48.0).max(80.0);
    let err_max_w = (rect.width() - 64.0).clamp(200.0, if compact { 380.0 } else { 460.0 });
    let hg = theme::single_galley(
        p,
        "Signal lost.",
        theme::font_vt(if compact { 26.0 } else { 30.0 }),
        theme::TEXT_HI,
        max_w,
    );
    let eg = centered_wrap(
        p,
        &error_text,
        theme::font_vt(if compact { 18.0 } else { 20.0 }),
        theme::TEXT_MID,
        err_max_w,
        3,
        if compact { 22.0 } else { 24.0 },
    );
    let badge = 64.0;
    let total = badge + 14.0 + hg.size().y + 8.0 + eg.size().y + 18.0 + 38.0;
    let mut y = rect.center().y - total * 0.5;

    let badge_rect = Rect::from_min_size(pos2(cx - badge * 0.5, y), Vec2::splat(badge));
    p.rect_filled(badge_rect, CornerRadius::same(theme::R_CARD), theme::LIVE_SOFT);
    p.rect_stroke(
        badge_rect,
        CornerRadius::same(theme::R_CARD),
        Stroke::new(1.0, theme::LIVE_BORDER),
        StrokeKind::Inside,
    );
    theme::paint_icon(
        p,
        Icon::Antenna,
        Rect::from_center_size(badge_rect.center(), Vec2::splat(40.0)),
        theme::LIVE_TEXT,
        1.75,
    );
    y += badge + 14.0;
    p.galley(pos2(cx - hg.size().x * 0.5, y), hg.clone(), theme::TEXT_HI);
    y += hg.size().y + 8.0;

    // Wrapped, centered error message (full string on hover).
    let eg_rect = Rect::from_min_size(
        pos2(cx - eg.size().x * 0.5, y),
        vec2(eg.size().x.max(1.0), eg.size().y.max(1.0)),
    );
    p.galley(pos2(cx, y), eg.clone(), theme::TEXT_MID);
    let tip_resp = ui.interact(
        eg_rect.expand2(vec2(12.0, 4.0)),
        ui.make_persistent_id(("watch-slate-error-tip", fullscreen as u8)),
        Sense::hover(),
    );
    let _ = tooltip_exact(tip_resp, error_text);
    y += eg.size().y + 18.0;

    let total_w = 124.0 + 10.0 + 132.0;
    let bx = cx - total_w * 0.5;
    let retry_rect = Rect::from_min_size(pos2(bx, y), vec2(124.0, 38.0));
    let retry = slate_button(
        ui,
        retry_rect,
        theme::Btn::primary("TRY AGAIN")
            .height(38.0)
            .min_width(124.0)
            .pad_x(14.0),
    );
    let retry = tooltip_exact(retry.on_hover_cursor(CursorIcon::PointingHand), "Reconnect to the stream");
    if retry.clicked() {
        watch.req_retry = true;
    }
    let home_rect = Rect::from_min_size(pos2(bx + 134.0, y), vec2(132.0, 38.0));
    let back = slate_button(
        ui,
        home_rect,
        theme::Btn::ghost("BACK TO HOME")
            .height(38.0)
            .min_width(132.0)
            .pad_x(14.0),
    );
    let back = tooltip_exact(back.on_hover_cursor(CursorIcon::PointingHand), "Close player and return to Home");
    if back.clicked() {
        watch.req_close = true;
    }
}

/// Offline - channel is not live. Chat keeps running underneath while the
/// player shows a calm slate and checks again without leaving the page.
fn draw_offline_slate(
    ui: &mut Ui,
    rect: Rect,
    watch: &mut Watch,
    compact: bool,
    _fullscreen: bool,
    p: &Painter,
) {
    let cx = rect.center().x;
    let max_w = (rect.width() - 48.0).max(80.0);
    let body_w = (rect.width() - 64.0).clamp(180.0, if compact { 360.0 } else { 440.0 });
    let channel = watch.channel.trim().trim_start_matches('#');
    let eyebrow_text = if channel.is_empty() {
        "CHANNEL OFFLINE".to_string()
    } else {
        format!("CHANNEL OFFLINE // #{}", channel.to_uppercase())
    };
    let eb = theme::single_galley(
        p,
        &eyebrow_text,
        theme::font_silks(10.0),
        theme::TEXT_MID,
        (max_w - 14.0).max(40.0),
    );
    let eb_w = 6.0 + 8.0 + eb.size().x;
    let eb_h = eb.size().y.max(10.0);

    let headline = format!("{} is offline.", display_name(watch));
    let hg = theme::single_galley(
        p,
        &headline,
        theme::font_vt(if compact { 26.0 } else { 32.0 }),
        theme::TEXT_HI,
        max_w,
    );

    let chat_on = watch.chat_task.is_some();
    let body = if chat_on {
        "Chat stays connected. Playback starts automatically when they go live."
    } else {
        "Playback starts automatically when they go live."
    };
    let bg = centered_wrap(
        p,
        body,
        theme::font_vt(if compact { 17.0 } else { 20.0 }),
        theme::TEXT_MID,
        body_w,
        if compact { 2 } else { 3 },
        if compact { 20.0 } else { 24.0 },
    );

    let meta_font = theme::font_silks(9.0);
    let meta = [
        ("AUTO-START ON GO LIVE", theme::PURPLE_TEXT_HI),
        if chat_on {
            ("CHAT STAYS CONNECTED", theme::MINT)
        } else {
            ("CHAT OFF", theme::TEXT_LO)
        },
    ];
    let meta_ws = [
        theme::text_width(p, meta[0].0, meta_font.clone()),
        theme::text_width(p, meta[1].0, meta_font.clone()),
    ];
    let meta_w = meta_ws[0] + 12.0 + 3.0 + 12.0 + meta_ws[1];
    let meta_h = 12.0;

    let badge = if compact { 48.0 } else { 64.0 };
    let button_h = if compact { 34.0 } else { 38.0 };
    let primary_w = if compact { 116.0 } else { 126.0 };
    let ghost_w = if compact { 124.0 } else { 134.0 };
    let total = eb_h
        + 8.0
        + badge
        + 10.0
        + hg.size().y
        + 6.0
        + bg.size().y
        + 12.0
        + meta_h
        + 14.0
        + button_h;
    let mut y = rect.center().y - total * 0.5;

    // Eyebrow: semantic dot + channel offline label.
    let eb_x = cx - eb_w * 0.5;
    p.circle_filled(pos2(eb_x + 3.0, y + eb_h * 0.5), 3.0, theme::PURPLE_TEXT_HI);
    p.galley(
        pos2(eb_x + 14.0, y + (eb_h - eb.size().y) * 0.5),
        eb.clone(),
        theme::TEXT_MID,
    );
    y += eb_h + 8.0;

    // Quiet antenna badge, matching the error slate's geometry.
    let badge_rect = Rect::from_min_size(pos2(cx - badge * 0.5, y), Vec2::splat(badge));
    p.rect_filled(badge_rect, CornerRadius::same(theme::R_CARD), theme::SURFACE1);
    p.rect_stroke(
        badge_rect,
        CornerRadius::same(theme::R_CARD),
        Stroke::new(1.0, theme::LINE3),
        StrokeKind::Inside,
    );
    theme::paint_icon(
        p,
        Icon::Antenna,
        Rect::from_center_size(badge_rect.center(), Vec2::splat(badge * 0.6)),
        theme::TEXT_MID,
        1.65,
    );
    y += badge + 10.0;

    p.galley(pos2(cx - hg.size().x * 0.5, y), hg.clone(), theme::TEXT_HI);
    y += hg.size().y + 6.0;
    p.galley(pos2(cx, y), bg.clone(), theme::TEXT_MID);
    y += bg.size().y + 12.0;

    // Meta row: auto-start promise and chat state.
    let my = y + meta_h * 0.5;
    let mut mx = cx - meta_w * 0.5;
    let m0 = p.layout_no_wrap(meta[0].0.to_string(), meta_font.clone(), meta[0].1);
    p.galley(pos2(mx, my - m0.size().y * 0.5), m0, meta[0].1);
    mx += meta_ws[0] + 12.0 + 1.5;
    p.circle_filled(pos2(mx, my), 1.5, theme::LINE3);
    mx += 1.5 + 12.0;
    let m1 = p.layout_no_wrap(meta[1].0.to_string(), meta_font, meta[1].1);
    p.galley(pos2(mx, my - m1.size().y * 0.5), m1, meta[1].1);
    y += meta_h + 14.0;

    // CHECK AGAIN restarts playback (and the HLS resolve); BACK closes.
    let total_w = primary_w + 10.0 + ghost_w;
    let bx = cx - total_w * 0.5;
    let retry_rect = Rect::from_min_size(pos2(bx, y), vec2(primary_w, button_h));
    let retry = slate_button(
        ui,
        retry_rect,
        theme::Btn::primary("CHECK AGAIN")
            .height(button_h)
            .min_width(primary_w)
            .pad_x(12.0),
    );
    let retry = tooltip_exact(
        retry.on_hover_cursor(CursorIcon::PointingHand),
        "Check the stream again now",
    );
    if retry.clicked() {
        watch.req_retry = true;
    }
    let home_rect = Rect::from_min_size(
        pos2(bx + primary_w + 10.0, y),
        vec2(ghost_w, button_h),
    );
    let back = slate_button(
        ui,
        home_rect,
        theme::Btn::ghost("BACK TO HOME")
            .height(button_h)
            .min_width(ghost_w)
            .pad_x(12.0),
    );
    let back = tooltip_exact(
        back.on_hover_cursor(CursorIcon::PointingHand),
        "Close player and return to Home",
    );
    if back.clicked() {
        watch.req_close = true;
    }
}

/// D. Ad break - broadcast test card (midroll animated, fallback static).
fn draw_ad_break_slate(ui: &Ui, rect: Rect, watch: &Watch, compact: bool, p: &Painter) {
    let cx = rect.center().x;
    let midroll = watch.ad.midroll;
    let phase = ui.input(|i| i.time) as f32;
    let (headline, body, dot, meta): (&str, &str, Color32, [(&str, Color32); 2]) = if midroll {
        (
            "Midroll intercepted.",
            "A clean feed is on the way. The player stays muted and hidden until the break clears.",
            theme::AMBER,
            [("AUTO-RESUME ON", theme::AMBER), ("PLAYER MUTED", theme::TEXT_LO)],
        )
    } else {
        (
            "Holding your seat.",
            "No clean feed was available for this break. Audio is muted and playback resumes automatically.",
            theme::LIVE,
            [("AUDIO MUTED", theme::LIVE_TEXT), ("AUTO-RESUME ON", theme::AMBER)],
        )
    };
    let eyebrow_text = if midroll { "AD BREAK // MIDROLL" } else { "AD BREAK // FALLBACK" };
    let eyebrow_font = theme::font_silks(10.0);
    let eb_g = p.layout_no_wrap(eyebrow_text.to_string(), eyebrow_font, theme::CREAM);
    let eb_w = 6.0 + 8.0 + eb_g.size().x;
    let eb_h = eb_g.size().y.max(10.0);

    let max_w = (rect.width() - 48.0).max(80.0);
    let body_w = (rect.width() - 64.0).clamp(200.0, if compact { 400.0 } else { 440.0 });
    let hg = theme::single_galley(
        p,
        headline,
        theme::font_vt(if compact { 28.0 } else { 34.0 }),
        theme::CREAM,
        max_w,
    );
    let bg = centered_wrap(
        p,
        body,
        theme::font_vt(if compact { 18.0 } else { 20.0 }),
        theme::TEXT_MID,
        body_w,
        3,
        if compact { 22.0 } else { 24.0 },
    );
    let meta_font = theme::font_silks(9.0);
    let meta_ws: [f32; 2] = [
        theme::text_width(p, meta[0].0, meta_font.clone()),
        theme::text_width(p, meta[1].0, meta_font.clone()),
    ];
    let meta_w = meta_ws[0] + 12.0 + 3.0 + 12.0 + meta_ws[1];
    let meta_h = 12.0;
    let card_w = if compact { 192.0 } else { 240.0 };
    let card_h = if compact { 56.0 } else { 72.0 };

    let total = eb_h + 16.0 + card_h + 18.0 + hg.size().y + 8.0 + bg.size().y + 14.0 + meta_h;
    let mut y = rect.center().y - total * 0.5;

    // Eyebrow: semantic dot + `AD BREAK // ...`.
    let eb_x = cx - eb_w * 0.5;
    p.circle_filled(pos2(eb_x + 3.0, y + eb_h * 0.5), 3.0, dot);
    p.galley(
        pos2(eb_x + 14.0, y + (eb_h - eb_g.size().y) * 0.5),
        eb_g.clone(),
        theme::CREAM,
    );
    y += eb_h + 16.0;

    // Signal test card: five bottom-aligned rounded bars.
    let card = Rect::from_min_size(pos2(cx - card_w * 0.5, y), vec2(card_w, card_h));
    let (bar_w, max_bar_h) = if compact { (30.0, 48.0) } else { (40.0, 64.0) };
    let gap = 4.0;
    let colors = if midroll {
        [theme::VIOLET, theme::FOCUS, theme::CREAM, theme::MINT, theme::VIOLET]
    } else {
        [theme::VIOLET, theme::FOCUS, theme::CREAM, theme::LIVE_BORDER, theme::VIOLET]
    };
    let min_h = if compact { 21.0 } else { 28.0 };
    let step = if midroll { (phase * 8.0).floor() as i64 } else { 0 };
    let pattern = [0.44f32, 0.66, 1.0, 0.56, 0.82, 0.50, 0.92, 0.72];
    let base_x = card.center().x - (bar_w * 5.0 + gap * 4.0) * 0.5;
    let bars_bottom = card.center().y + max_bar_h * 0.5;
    for (i, color) in colors.into_iter().enumerate() {
        let h = if midroll {
            let n = ((step + i as i64 * 3).rem_euclid(pattern.len() as i64)) as usize;
            min_h + (max_bar_h - min_h) * pattern[n]
        } else {
            max_bar_h
        };
        let bar = Rect::from_min_size(
            pos2(base_x + i as f32 * (bar_w + gap), bars_bottom - h),
            vec2(bar_w, h),
        );
        p.rect_filled(bar, CornerRadius::same(theme::R_XS), color);
    }
    y += card_h + 18.0;
    p.galley(pos2(cx - hg.size().x * 0.5, y), hg.clone(), theme::CREAM);
    y += hg.size().y + 8.0;
    p.galley(pos2(cx, y), bg.clone(), theme::TEXT_MID);
    y += bg.size().y + 14.0;

    // Meta row: two states separated by a 3 px dot.
    let my = y + meta_h * 0.5;
    let mut mx = cx - meta_w * 0.5;
    let m0 = p.layout_no_wrap(meta[0].0.to_string(), meta_font.clone(), meta[0].1);
    p.galley(pos2(mx, my - m0.size().y * 0.5), m0, meta[0].1);
    mx += meta_ws[0] + 12.0 + 1.5;
    p.circle_filled(pos2(mx, my), 1.5, theme::LINE3);
    mx += 1.5 + 12.0;
    let m1 = p.layout_no_wrap(meta[1].0.to_string(), meta_font, meta[1].1);
    p.galley(pos2(mx, my - m1.size().y * 0.5), m1, meta[1].1);
}
