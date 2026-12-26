//! Home directory and category views — "MIDNIGHT MASTER CONTROL".
//!
//! One vertical `ScrollArea` per route, single fixed geometry per breakpoint,
//! virtualized streamer grid, measured VT323/Silkscreen text and static art
//! unless an initial skeleton shimmer is actually on screen.

use crate::images::{ImageCache, ImageKind};
use crate::theme::{self, Bp, Icon};
use crate::twitch::{Category, TopChannel, box_art_for_id, preview_at};
use eframe::egui::text::{LayoutJob, TextFormat, TextWrapping};
use eframe::egui::{
    Align, Align2, Color32, CornerRadius, CursorIcon, FontId, Galley, Id, Layout, Painter, Pos2, Rect,
    Response, ScrollArea, Sense, Stroke, StrokeKind, Ui, UiBuilder, Vec2, pos2, vec2,
};
use eframe::egui::scroll_area::ScrollBarVisibility;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Width of the reserved vertical scrollbar lane (transparent track).
pub const SCROLLBAR_LANE: f32 = 6.0;

/// A directory category opened as its own route.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OpenCategory {
    pub game_id: String,
    pub name: String,
    pub box_art_url: String,
    /// 1-based position in the directory rail (decorative masthead index).
    pub index: usize,
}

impl OpenCategory {
    pub fn from_channel(channel: &TopChannel) -> Option<Self> {
        let name = channel.game.trim();
        if name.is_empty() {
            return None;
        }
        let game_id = channel.game_id.trim().to_string();
        let box_art_url = if game_id.is_empty() {
            String::new()
        } else {
            box_art_for_id(&game_id)
        };
        Some(Self {
            game_id,
            name: name.to_string(),
            box_art_url,
            index: 0,
        })
    }

    pub fn from_category(category: &Category, index: usize) -> Self {
        Self {
            game_id: category.id.clone(),
            name: category.name.clone(),
            box_art_url: category.box_art_url.clone(),
            index,
        }
    }

    pub fn key(&self) -> &str {
        let id = self.game_id.trim();
        if id.is_empty() { self.name.trim() } else { id }
    }
}

/// Effective 3:4 box-art URL for an opened category.
pub fn box_art_url(info: &OpenCategory) -> String {
    let url = info.box_art_url.trim();
    if !url.is_empty() {
        return url.to_string();
    }
    let id = info.game_id.trim();
    if !id.is_empty() {
        return box_art_for_id(id);
    }
    let name = info.name.trim();
    if name.is_empty() {
        String::new()
    } else {
        format!(
            "https://static-cdn.jtvnw.net/ttv-boxart/{}-285x380.jpg",
            name.replace(' ', "%20")
        )
    }
}

fn category_art(category: &Category) -> String {
    let url = category.box_art_url.trim();
    if !url.is_empty() {
        url.to_string()
    } else {
        box_art_for_id(&category.id)
    }
}

pub enum HomeAction {
    None,
    OpenChannel(String),
    OpenCategory(OpenCategory),
    BackHome,
    BrowseCategories,
    RefreshHome,
    RefreshCategory,
    WatchTop,
}

impl HomeAction {
    fn is_none(&self) -> bool {
        matches!(self, Self::None)
    }
}

pub struct HomeData<'a> {
    pub channels: &'a [TopChannel],
    pub categories: &'a [Category],
    pub loading: bool,
    pub error: Option<&'a str>,
    pub last_success: Option<Instant>,
    pub now: Instant,
    pub debug_time: f32,
}

pub struct CategoryData<'a> {
    pub info: &'a OpenCategory,
    pub channels: &'a [TopChannel],
    pub loading: bool,
    pub error: Option<&'a str>,
    pub last_success: Option<Instant>,
    pub now: Instant,
    pub debug_time: f32,
    /// Real directory category count for the shared footer.
    pub categories_count: usize,
}

/// Route UI state owned by the app across view switches.
pub struct HomeUi {
    home_scroll: f32,
    restore_home_scroll: bool,
    rail_scroll: f32,
    rail_target: Option<f32>,
    rail_max: f32,
    skeleton_visible: bool,
    cat_key: Option<String>,
    cat_scroll: f32,
    cat_restore: bool,
}

impl Default for HomeUi {
    fn default() -> Self {
        Self::new()
    }
}

impl HomeUi {
    pub fn new() -> Self {
        Self {
            home_scroll: 0.0,
            restore_home_scroll: false,
            rail_scroll: 0.0,
            rail_target: None,
            rail_max: 0.0,
            skeleton_visible: false,
            cat_key: None,
            cat_scroll: 0.0,
            cat_restore: false,
        }
    }

    /// Restore the remembered Home scroll offset on the next Home frame.
    pub fn restore_home(&mut self) {
        self.restore_home_scroll = true;
    }

    /// Opening a category starts at its top.
    pub fn open_category(&mut self) {
        self.cat_key = None;
        self.cat_scroll = 0.0;
        self.cat_restore = false;
    }

    /// Resume the remembered offset of the current category (from Watch).
    pub fn restore_category(&mut self) {
        self.cat_restore = true;
    }

    /// True only on frames where an initial loading skeleton (and its shimmer)
    /// is actually on screen; drives the 50 ms skeleton repaint.
    pub fn skeleton_visible(&self) -> bool {
        self.skeleton_visible
    }
}

// ---------------------------------------------------------------------------
// Small formatting helpers
// ---------------------------------------------------------------------------

fn clean_ws(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Non-empty, whitespace-flattened stream title.
fn stream_title(title: &str) -> Option<String> {
    let cleaned = clean_ws(title);
    if cleaned.is_empty() { None } else { Some(cleaned) }
}

fn display_or_login(ch: &TopChannel) -> String {
    let name = ch.display_name.trim();
    if name.is_empty() {
        ch.login.clone()
    } else {
        name.to_string()
    }
}

pub fn format_count(count: u64) -> String {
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

fn ago_label(elapsed: Duration) -> String {
    let seconds = elapsed.as_secs();
    if seconds < 60 {
        format!("{seconds}S")
    } else if seconds < 3600 {
        format!("{}M", seconds / 60)
    } else {
        format!("{}H", seconds / 3600)
    }
}

fn ago_of(last: Option<Instant>, now: Instant) -> Option<String> {
    last.map(|at| ago_label(now.saturating_duration_since(at)))
}

// ---------------------------------------------------------------------------
// Paint primitives shared by home + category
// ---------------------------------------------------------------------------

fn paint_glass_label(
    painter: &Painter,
    left_center: Pos2,
    text: &str,
    color: Color32,
    pad_x: f32,
    height: f32,
) -> Rect {
    let galley = painter.layout_no_wrap(text.to_owned(), theme::font_silks(9.0), color);
    let width = galley.size().x + pad_x * 2.0;
    let rect = Rect::from_min_size(
        pos2(left_center.x, left_center.y - height * 0.5),
        vec2(width, height),
    );
    let radius = theme::pill_radius();
    painter.rect_filled(rect, radius, Color32::from_rgba_unmultiplied(7, 6, 11, 209));
    painter.rect_stroke(
        rect,
        radius,
        Stroke::new(1.0, Color32::from_white_alpha(20)),
        StrokeKind::Inside,
    );
    painter.galley(
        pos2(
            rect.center().x - galley.size().x * 0.5,
            rect.center().y - galley.size().y * 0.5,
        ),
        galley,
        color,
    );
    rect
}

/// Width of the theme viewer glass pill for a given count.
fn viewer_pill_width(painter: &Painter, count: &str, font_size: f32) -> f32 {
    9.0 * 2.0 + 12.0 + 5.0 + theme::text_width(painter, count, theme::font_vt(font_size))
}

/// Centered wrapped paragraph with measured ellipsis.
fn centered_wrap(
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

/// Five-bar tuner glyph: bottom-anchored static bars (placeholder / icon).
fn paint_tuner_glyph(painter: &Painter, rect: Rect, color: Color32) {
    if rect.width() < 4.0 || rect.height() < 4.0 {
        return;
    }
    let gap = (rect.width() * 0.09).max(1.5);
    let bar_w = ((rect.width() - gap * 4.0) / 5.0).max(1.0);
    let fracs = [0.45, 0.72, 1.0, 0.62, 0.34];
    let radius = if rect.width() >= 28.0 { 2 } else { 1 };
    for (i, frac) in fracs.into_iter().enumerate() {
        let h = (rect.height() * frac).max(2.0);
        let bar = Rect::from_min_size(
            pos2(rect.left() + i as f32 * (bar_w + gap), rect.bottom() - h),
            vec2(bar_w, h),
        );
        painter.rect_filled(bar, CornerRadius::same(radius), color);
    }
}

/// Centered `NO PREVIEW` placeholder content inside `rect`.
fn paint_no_preview(painter: &Painter, rect: Rect) {
    let show_label = rect.height() >= 58.0 && rect.width() >= 110.0;
    let big = rect.height() >= 150.0;
    let glyph = if big { vec2(28.0, 22.0) } else { vec2(20.0, 16.0) };
    let label_h = 11.0;
    let gap = 7.0;
    let total = glyph.y + if show_label { gap + label_h } else { 0.0 };
    let top = rect.center().y - total * 0.5;
    paint_tuner_glyph(
        painter,
        Rect::from_min_size(pos2(rect.center().x - glyph.x * 0.5, top), glyph),
        theme::LINE3,
    );
    if show_label {
        painter.text(
            pos2(rect.center().x, top + glyph.y + gap + label_h * 0.5),
            Align2::CENTER_CENTER,
            "NO PREVIEW",
            theme::font_silks(9.0),
            theme::TEXT_LO,
        );
    }
}

/// Centered violet play disc with white play icon and optional outer ring.
fn paint_play_disc(painter: &Painter, center: Pos2, radius: f32, icon: f32, t: f32, ring: bool) {
    if t <= 0.004 {
        return;
    }
    let a = |c: u8| (c as f32 * t).round().clamp(0.0, 255.0) as u8;
    if ring {
        painter.circle_stroke(
            center,
            radius + 2.0,
            Stroke::new(2.0, theme::alpha(theme::VIOLET, a(120))),
        );
    }
    painter.circle_filled(center, radius, theme::alpha(theme::VIOLET, a(255)));
    painter.line_segment(
        [
            pos2(center.x - radius * 0.55, center.y - radius + 1.5),
            pos2(center.x + radius * 0.55, center.y - radius + 1.5),
        ],
        Stroke::new(1.0, Color32::from_white_alpha(a(46))),
    );
    theme::paint_icon(
        painter,
        Icon::Play,
        Rect::from_center_size(center + vec2(icon * 0.08, 0.0), Vec2::splat(icon)),
        Color32::from_white_alpha(a(255)),
        1.5,
    );
}

/// Shimmer block with explicit corner radii (20 fps skeleton only).
fn paint_shimmer_corners(painter: &Painter, rect: Rect, corners: CornerRadius, time: f32) {
    if rect.width() < 2.0 || rect.height() < 2.0 {
        return;
    }
    if !painter.clip_rect().intersects(rect) {
        return;
    }
    painter.rect_filled(rect, corners, theme::SURFACE2);
    let clip = painter.clip_rect().intersect(rect);
    if !clip.is_positive() {
        return;
    }
    let phase = ((time / 1.2) + rect.left() * 0.0011).rem_euclid(1.0);
    let band_w = 180.0;
    let x = rect.left() - band_w + phase * (rect.width() + band_w * 2.0);
    let band = Rect::from_min_max(pos2(x, rect.top()), pos2(x + band_w, rect.bottom()));
    let clipped = painter.with_clip_rect(clip);
    clipped.rect_filled(
        band,
        CornerRadius::ZERO,
        Color32::from_rgba_unmultiplied(0xc6, 0xa6, 0xff, 20),
    );
}

fn shimmer(painter: &Painter, rect: Rect, radius: u8, time: f32) {
    paint_shimmer_corners(painter, rect, CornerRadius::same(radius), time);
}

/// Ghost icon button with a 1 px hairline border (chevrons, refresh, fullscreen).
fn boxed_icon_button(
    ui: &mut Ui,
    rect: Rect,
    id: Id,
    icon: Icon,
    icon_size: f32,
    enabled: bool,
    emphasized: bool,
) -> Response {
    let resp = ui.interact(rect, id, if enabled { Sense::click() } else { Sense::hover() });
    let t = if enabled {
        ui.ctx().animate_bool_with_time(
            id.with("hover"),
            resp.hovered() || resp.is_pointer_button_down_on(),
            0.09,
        )
    } else {
        0.0
    };
    let pressed = enabled && resp.is_pointer_button_down_on();
    let radius = CornerRadius::same(theme::R_SM);
    let painter = ui.painter();
    let fill = if !enabled {
        Color32::TRANSPARENT
    } else if pressed {
        theme::ACCENT_PRESS_BORDER
    } else {
        theme::alpha(theme::SURFACE2, (255.0 * t).round() as u8)
    };
    let border = if !enabled {
        theme::LINE1
    } else if pressed {
        theme::VIOLET
    } else if emphasized {
        theme::LINE3
    } else {
        theme::mix(theme::LINE2, theme::LINE3, t)
    };
    let fg = if !enabled {
        theme::TEXT_OFF
    } else if pressed {
        theme::TEXT_HI
    } else {
        theme::mix(theme::TEXT_MID, Color32::WHITE, t)
    };
    if fill.a() > 0 {
        painter.rect_filled(rect, radius, fill);
    }
    painter.rect_stroke(rect, radius, Stroke::new(1.0, border), StrokeKind::Inside);
    let ir = Rect::from_center_size(
        rect.center() + if pressed { vec2(0.0, 1.0) } else { Vec2::ZERO },
        Vec2::splat(icon_size),
    );
    theme::paint_icon(painter, icon, ir, fg, (icon_size * 0.09).clamp(1.25, 1.75));
    if enabled {
        resp.on_hover_cursor(CursorIcon::PointingHand)
    } else {
        resp
    }
}

// ---------------------------------------------------------------------------
// Streamer grid
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
struct GridMetrics {
    cols: usize,
    gap: f32,
    card_w: f32,
    thumb_h: f32,
    card_h: f32,
    pad_x: f32,
    avatar: f32,
    row1_h: f32,
}

fn grid_metrics(grid_w: f32, bp: Bp) -> GridMetrics {
    let (cols, gap) = match bp {
        Bp::Wide => (4usize, 16.0),
        Bp::Compact => (3, 12.0),
        Bp::Narrow => (2, 12.0),
    };
    let card_w = ((grid_w - gap * (cols as f32 - 1.0)) / cols as f32).max(120.0);
    let thumb_h = card_w * 9.0 / 16.0;
    let pad_x = if bp == Bp::Narrow { 10.0 } else { 12.0 };
    let avatar = if bp == Bp::Wide { 30.0 } else { 28.0 };
    // 10 top + row1 + 6 + 42 title box + 3 + 20 category + 10 bottom.
    let body_h = 10.0 + avatar + 6.0 + 42.0 + 3.0 + 20.0 + 10.0;
    GridMetrics {
        cols,
        gap,
        card_w,
        thumb_h,
        card_h: thumb_h + body_h,
        pad_x,
        avatar,
        row1_h: avatar,
    }
}

fn grid_height(n: usize, m: &GridMetrics) -> f32 {
    if n == 0 {
        return 0.0;
    }
    let rows = n.div_ceil(m.cols);
    rows as f32 * m.card_h + rows.saturating_sub(1) as f32 * m.gap
}

fn draw_stream_card(
    ui: &mut Ui,
    rect: Rect,
    m: &GridMetrics,
    ch: &TopChannel,
    rank: usize,
    route_tag: &str,
    images: &mut ImageCache,
) -> HomeAction {
    let painter = ui.painter().clone();
    let pad_x = m.pad_x;
    let inner_w = (rect.width() - pad_x * 2.0).max(20.0);
    let thumb_rect = Rect::from_min_size(rect.min, vec2(rect.width(), m.thumb_h));
    let body_top = thumb_rect.bottom();
    let avatar_rect = Rect::from_min_size(
        pos2(rect.left() + pad_x, body_top + 10.0),
        Vec2::splat(m.avatar),
    );
    let row1_cy = avatar_rect.center().y;
    let rank_text = format!("{rank:02}");
    let rank_font = theme::font_silks(9.0);
    let rank_w = theme::text_width(&painter, "00", rank_font.clone());
    let name_left = avatar_rect.right() + 10.0;
    let rank_right = rect.right() - pad_x;
    let name_w = (rank_right - rank_w - 8.0 - name_left).max(16.0);
    let name_size = if m.avatar >= 30.0 { 23.0 } else { 22.0 };
    let title_top = body_top + 10.0 + m.row1_h + 6.0;
    let cat_top = title_top + 42.0 + 3.0;

    // Category link galley + hit rect (must exist before interaction).
    let cat_text = stream_title(&ch.game);
    let cat_galley_base = cat_text.as_ref().map(|cat| {
        theme::single_galley(
            &painter,
            cat,
            theme::font_vt(19.0),
            theme::PURPLE_TEXT,
            inner_w,
        )
    });
    let cat_rect = match &cat_galley_base {
        Some(g) => Rect::from_min_size(
            pos2(rect.left() + pad_x, cat_top),
            vec2(g.size().x.max(12.0), 20.0),
        ),
        None => Rect::NOTHING,
    };

    let id_card = ui.make_persistent_id(("stream-card", route_tag, &ch.login));
    let card_resp = ui.interact(rect, id_card, Sense::click());
    let cat_resp = if cat_text.is_some() {
        Some(ui.interact(
            cat_rect,
            id_card.with("category"),
            Sense::click(),
        ))
    } else {
        None
    };
    let hovered = card_resp.hovered() || cat_resp.as_ref().is_some_and(|r| r.hovered());
    let t = ui.ctx().animate_bool_with_time(id_card.with("hover"), hovered, 0.09);
    let t_cat = cat_resp.as_ref().map_or(0.0, |r| {
        ui.ctx()
            .animate_bool_with_time(r.id.with("hover"), r.hovered(), 0.09)
    });
    let clicked_cat = cat_resp.as_ref().is_some_and(|r| r.clicked());
    let clicked_card = card_resp.clicked();
    let _ = card_resp.on_hover_cursor(CursorIcon::PointingHand);
    if let Some(r) = cat_resp {
        let _ = r.on_hover_cursor(CursorIcon::PointingHand);
    }

    // Lazy image requests for visible cards only.
    let preview = preview_at(&ch.preview_url, 480, 270);
    images.request(&preview, ImageKind::Thumbnail);
    images.request(&ch.avatar_url, ImageKind::Avatar);
    let preview_tex = images.texture(&preview);
    let avatar_tex = if ch.avatar_url.trim().is_empty() {
        None
    } else {
        images.texture(&ch.avatar_url)
    };

    let card_r = CornerRadius::same(theme::R_CARD);
    let top_only = CornerRadius {
        nw: theme::R_CARD,
        ne: theme::R_CARD,
        sw: 0,
        se: 0,
    };
    painter.rect_filled(rect, card_r, theme::mix(theme::SURFACE1, theme::SURFACE2, t));

    // Thumbnail (LINEAR photographic texture, rounded top corners only).
    match preview_tex {
        Some(tex) => {
            let uv = theme::cover_uv(tex, thumb_rect.width(), thumb_rect.height());
            painter.add(
                egui::epaint::RectShape::filled(thumb_rect, top_only, Color32::WHITE)
                    .with_texture(tex.id(), uv),
            );
        }
        None => {
            painter.rect_filled(thumb_rect, top_only, theme::SURFACE2);
            let p = painter.with_clip_rect(thumb_rect.intersect(painter.clip_rect()));
            paint_no_preview(&p, thumb_rect);
        }
    }

    // Hover scrim + centered play disc.
    if t > 0.004 {
        painter.rect_filled(
            thumb_rect,
            top_only,
            theme::alpha(theme::INK0, (97.0 * t).round() as u8),
        );
        paint_play_disc(&painter, thumb_rect.center(), 24.0, 10.0, t, true);
    }

    // Overlays inset 10: LIVE pill left, viewer glass pill right.
    let live_h = 22.0;
    let pill_cy = thumb_rect.top() + 10.0 + live_h * 0.5;
    theme::paint_live_pill(&painter, pos2(thumb_rect.left() + 10.0, pill_cy), live_h);
    let count = format_count(ch.viewers_count);
    let vw = viewer_pill_width(&painter, &count, 19.0);
    theme::paint_viewer_pill(
        &painter,
        pos2(thumb_rect.right() - 10.0 - vw, pill_cy),
        &count,
        live_h,
    );

    // Body: avatar, name, rank.
    let avatar_r = if m.avatar >= 30.0 { 9 } else { 8 };
    theme::paint_avatar_in(
        &painter,
        avatar_rect,
        avatar_tex,
        &display_or_login(ch),
        avatar_r,
    );
    let name = display_or_login(ch);
    theme::paint_truncated_mid(
        &painter,
        name_left,
        row1_cy,
        &name,
        theme::font_vt(name_size),
        theme::TEXT_HI,
        name_w,
    );
    theme::paint_truncated_right(
        &painter,
        rank_right,
        row1_cy,
        &rank_text,
        rank_font,
        theme::TEXT_LO,
        rank_w + 2.0,
    );

    // Title: fixed 2-line box (42 px), measured wrap + ellipsis.
    let (title_str, title_color) = match stream_title(&ch.title) {
        Some(title) => (title, theme::mix(theme::TEXT_MID, theme::TEXT_HI, t)),
        None => ("Untitled stream".to_string(), theme::TEXT_LO),
    };
    let title_g = theme::wrapped_galley_lh(
        &painter,
        &title_str,
        theme::font_vt(20.0),
        title_color,
        inner_w,
        2,
        21.0,
    );
    painter.galley(pos2(rect.left() + pad_x, title_top), title_g, title_color);

    // Category link.
    if let (Some(cat), Some(g0)) = (&cat_text, &cat_galley_base) {
        let color = theme::mix(theme::PURPLE_TEXT, theme::PURPLE_TEXT_HI, t_cat);
        let g = theme::single_galley(&painter, cat, theme::font_vt(19.0), color, inner_w);
        let gh = g.size().y.max(g0.size().y);
        let gy = cat_top + 10.0 - gh * 0.5;
        painter.galley(pos2(rect.left() + pad_x, gy), g.clone(), color);
        if t_cat > 0.01 {
            let uy = cat_top + 19.5;
            painter.line_segment(
                [
                    pos2(rect.left() + pad_x, uy),
                    pos2(rect.left() + pad_x + g.size().x * t_cat, uy),
                ],
                Stroke::new(1.0, theme::alpha(theme::PURPLE_TEXT_HI, (200.0 * t_cat) as u8)),
            );
        }
    }

    // 1 px border, hover raises border one step.
    painter.rect_stroke(
        rect,
        card_r,
        Stroke::new(1.0, theme::mix(theme::LINE2, theme::LINE3, t)),
        StrokeKind::Inside,
    );

    if clicked_cat {
        OpenCategory::from_channel(ch).map_or(HomeAction::None, HomeAction::OpenCategory)
    } else if clicked_card {
        HomeAction::OpenChannel(ch.login.clone())
    } else {
        HomeAction::None
    }
}

fn draw_grid(
    ui: &mut Ui,
    origin: Pos2,
    grid_left: f32,
    grid_top: f32,
    grid_w: f32,
    channels: &[TopChannel],
    rank_base: usize,
    route_tag: &str,
    bp: Bp,
    viewport: Rect,
    images: &mut ImageCache,
) -> HomeAction {
    if channels.is_empty() {
        return HomeAction::None;
    }
    let m = grid_metrics(grid_w, bp);
    let rows = channels.len().div_ceil(m.cols);
    let pitch = m.card_h + m.gap;
    if viewport.max.y < grid_top - 80.0 || viewport.min.y > grid_top + rows as f32 * pitch + 80.0 {
        return HomeAction::None;
    }
    let first = (((viewport.min.y - grid_top - 80.0) / pitch).floor().max(0.0) as usize)
        .min(rows.saturating_sub(1));
    let last = ((((viewport.max.y - grid_top + 80.0) / pitch).ceil()).max(0.0) as usize)
        .min(rows.saturating_sub(1));
    let mut action = HomeAction::None;
    for row in first..=last {
        for col in 0..m.cols {
            let idx = row * m.cols + col;
            let Some(ch) = channels.get(idx) else {
                break;
            };
            let x = grid_left + col as f32 * (m.card_w + m.gap);
            let y = grid_top + row as f32 * pitch;
            let rect = Rect::from_min_size(pos2(origin.x + x, origin.y + y), vec2(m.card_w, m.card_h));
            let ev = draw_stream_card(ui, rect, &m, ch, rank_base + idx, route_tag, images);
            if !ev.is_none() {
                action = ev;
            }
        }
    }
    action
}

// ---------------------------------------------------------------------------
// Footer
// ---------------------------------------------------------------------------

fn paint_footer(
    painter: &Painter,
    left: f32,
    line_y: f32,
    cw: f32,
    bp: Bp,
    counts: Option<(usize, usize, Option<String>)>,
) {
    painter.line_segment(
        [pos2(left, line_y), pos2(left + cw, line_y)],
        Stroke::new(1.0, theme::LINE1),
    );
    let cy = line_y + 1.0 + 26.0;
    let font = theme::font_silks(9.0);
    let mut x = left;
    let brand = painter.layout_no_wrap("TWITCHY".to_string(), font.clone(), theme::TEXT_MID);
    painter.galley(pos2(x, cy - brand.size().y * 0.5), brand.clone(), theme::TEXT_MID);
    x += brand.size().x + 8.0;
    let slashes = painter.layout_no_wrap("//".to_string(), font.clone(), theme::CREAM);
    painter.galley(pos2(x, cy - slashes.size().y * 0.5), slashes.clone(), theme::CREAM);
    x += slashes.size().x + 4.0;
    let native = painter.layout_no_wrap("NATIVE".to_string(), font.clone(), theme::PURPLE_TEXT);
    painter.galley(pos2(x, cy - native.size().y * 0.5), native.clone(), theme::PURPLE_TEXT);
    x += native.size().x + 16.0;

    if let Some((channels, categories, ago)) = counts {
        let mut items: Vec<String> = Vec::new();
        items.push(format!("{channels} CHANNELS"));
        if categories > 0 {
            items.push(format!("{categories} CATEGORIES"));
        }
        if let Some(ago) = ago {
            items.push(format!("UPDATED {ago} AGO"));
        }
        for (i, item) in items.iter().enumerate() {
            if i > 0 {
                painter.circle_filled(pos2(x + 8.0 + 1.5, cy), 1.5, theme::LINE3);
                x += 8.0 + 3.0 + 8.0;
            }
            let g = painter.layout_no_wrap(item.clone(), font.clone(), theme::TEXT_LO);
            if x + g.size().x > left + cw {
                break;
            }
            painter.galley(pos2(x, cy - g.size().y * 0.5), g.clone(), theme::TEXT_LO);
            x += g.size().x;
        }
    }

    if bp != Bp::Narrow || cw >= 836.0 {
        let right = "AUTO-REFRESH 60S · NATIVE HLS + IRC";
        theme::paint_truncated_right(
            painter,
            left + cw,
            cy,
            right,
            font,
            theme::TEXT_LO,
            (left + cw - x - 24.0).max(0.0),
        );
    }
}

// ---------------------------------------------------------------------------
// Hero ("Featured on air") + Up Next
// ---------------------------------------------------------------------------

fn hero_meta_measure(painter: &Painter, ch: &TopChannel, meta_w: f32, bp: Bp) -> f32 {
    let wide = bp == Bp::Wide;
    let title_size = if wide { 32.0 } else { 28.0 };
    let title_lh = if wide { 31.0 } else { 27.0 };
    let gap1 = if wide { 12.0 } else { 10.0 };
    let gap2 = if wide { 14.0 } else { 10.0 };
    let identity_h = if wide { 44.0 } else { 42.0 };
    let gap3 = if wide { 16.0 } else { 12.0 };
    let cta_h = if wide { 40.0 } else { 38.0 };
    let (title, color) = match stream_title(&ch.title) {
        Some(title) => (title, theme::TEXT_HI),
        None => ("Untitled stream".to_string(), theme::TEXT_LO),
    };
    let g = theme::wrapped_galley_lh(
        painter,
        &title,
        theme::font_vt(title_size),
        color,
        meta_w,
        2,
        title_lh,
    );
    14.0 + gap1 + g.size().y + gap2 + identity_h + gap3 + cta_h
}

fn hero_panel_height(painter: &Painter, cw: f32, bp: Bp, ch: &TopChannel) -> f32 {
    match bp {
        Bp::Wide => {
            let t = ((cw - 1232.0) / 256.0).clamp(0.0, 1.0);
            300.0 + 40.0 * t
        }
        Bp::Compact => 270.0,
        Bp::Narrow => {
            let inner_w = (cw - 20.0).max(200.0);
            let preview_h = (inner_w * 9.0 / 16.0).round();
            20.0 + preview_h + 12.0 + hero_meta_measure(painter, ch, inner_w, bp)
        }
    }
}

fn draw_hero_real(
    ui: &mut Ui,
    rect: Rect,
    ch: &TopChannel,
    up_next: &[&TopChannel],
    bp: Bp,
    route_tag: &str,
    images: &mut ImageCache,
) -> HomeAction {
    let painter = ui.painter().clone();
    let r = CornerRadius::same(theme::R_LG);
    theme::hard_shadow(&painter, rect, theme::R_LG);
    painter.rect_filled(rect, r, theme::SURFACE1);
    painter.rect_stroke(rect, r, Stroke::new(1.0, theme::LINE2), StrokeKind::Inside);

    let pad = if bp == Bp::Narrow { 10.0 } else { 12.0 };
    let inner = rect.shrink(pad);
    let wide = bp == Bp::Wide;
    let gap = if wide { 20.0 } else { 16.0 };
    let mut action = HomeAction::None;

    match bp {
        Bp::Wide => {
            let up_w = (inner.width() * 0.26).clamp(336.0, 380.0);
            let preview_w = (inner.height() * 16.0 / 9.0).round().max(360.0);
            let preview_rect = Rect::from_min_size(inner.min, vec2(preview_w, inner.height()));
            let meta_rect = Rect::from_min_max(
                pos2(preview_rect.right() + gap, inner.top()),
                pos2(inner.right() - up_w - gap, inner.bottom()),
            );
            let up_rect = Rect::from_min_max(pos2(inner.right() - up_w, inner.top()), inner.max);
            let a = draw_hero_preview(ui, preview_rect, ch, route_tag, images);
            if !a.is_none() {
                action = a;
            }
            let a = draw_hero_meta(ui, meta_rect, ch, bp, route_tag, images);
            if !a.is_none() {
                action = a;
            }
            if !up_next.is_empty() {
                let a = draw_up_next(ui, up_rect, up_next, route_tag, images);
                if !a.is_none() {
                    action = a;
                }
            }
        }
        Bp::Compact => {
            let preview_w = (inner.height() * 16.0 / 9.0).round();
            let preview_rect = Rect::from_min_size(inner.min, vec2(preview_w, inner.height()));
            let meta_rect = Rect::from_min_max(
                pos2(preview_rect.right() + gap, inner.top()),
                inner.max,
            );
            let a = draw_hero_preview(ui, preview_rect, ch, route_tag, images);
            if !a.is_none() {
                action = a;
            }
            let a = draw_hero_meta(ui, meta_rect, ch, bp, route_tag, images);
            if !a.is_none() {
                action = a;
            }
        }
        Bp::Narrow => {
            let preview_h = (inner.width() * 9.0 / 16.0).round();
            let preview_rect = Rect::from_min_size(inner.min, vec2(inner.width(), preview_h));
            let meta_top = preview_rect.bottom() + 12.0;
            let meta_h = hero_meta_measure(&painter, ch, inner.width(), bp);
            let meta_rect = Rect::from_min_size(
                pos2(inner.left(), meta_top),
                vec2(inner.width(), meta_h),
            );
            let a = draw_hero_preview(ui, preview_rect, ch, route_tag, images);
            if !a.is_none() {
                action = a;
            }
            let a = draw_hero_meta(ui, meta_rect, ch, bp, route_tag, images);
            if !a.is_none() {
                action = a;
            }
        }
    }
    action
}

fn draw_hero_preview(
    ui: &mut Ui,
    rect: Rect,
    ch: &TopChannel,
    route_tag: &str,
    images: &mut ImageCache,
) -> HomeAction {
    let id = ui.make_persistent_id(("hero-preview", route_tag));
    let resp = ui.interact(rect, id, Sense::click());
    let t = ui
        .ctx()
        .animate_bool_with_time(id.with("hover"), resp.hovered(), 0.09);
    let url = preview_at(&ch.preview_url, 800, 450);
    images.request(&url, ImageKind::Thumbnail);
    let painter = ui.painter().clone();
    let radius = CornerRadius::same(theme::R_MD);
    match images.texture(&url) {
        Some(tex) => theme::paint_photo_in(&painter, rect, tex, theme::R_MD),
        None => {
            painter.rect_filled(rect, radius, theme::SURFACE2);
            let p = painter.with_clip_rect(rect.intersect(painter.clip_rect()));
            paint_no_preview(&p, rect);
        }
    }
    if t > 0.004 {
        painter.rect_filled(
            rect,
            radius,
            theme::alpha(theme::INK0, (97.0 * t).round() as u8),
        );
        paint_play_disc(&painter, rect.center(), 32.0, 22.0, t, true);
    }
    theme::paint_live_pill(
        &painter,
        pos2(rect.left() + 12.0, rect.top() + 12.0 + 12.0),
        24.0,
    );
    paint_glass_label(
        &painter,
        pos2(rect.left() + 12.0, rect.bottom() - 12.0 - 12.0),
        "FEATURED // 01",
        theme::CREAM,
        10.0,
        24.0,
    );
    painter.rect_stroke(
        rect,
        radius,
        Stroke::new(1.0, theme::mix(theme::LINE2, theme::VIOLET, t)),
        StrokeKind::Inside,
    );
    if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
        HomeAction::OpenChannel(ch.login.clone())
    } else {
        HomeAction::None
    }
}

fn draw_hero_meta(
    ui: &mut Ui,
    meta_rect: Rect,
    ch: &TopChannel,
    bp: Bp,
    route_tag: &str,
    images: &mut ImageCache,
) -> HomeAction {
    let painter = ui.painter().clone();
    let wide = bp == Bp::Wide;
    let title_size = if wide { 32.0 } else { 28.0 };
    let title_lh = if wide { 31.0 } else { 27.0 };
    let gap1 = if wide { 12.0 } else { 10.0 };
    let gap2 = if wide { 14.0 } else { 10.0 };
    let identity_h = if wide { 44.0 } else { 42.0 };
    let gap3 = if wide { 16.0 } else { 12.0 };
    let cta_h = if wide { 40.0 } else { 38.0 };
    let avatar_size = if wide { 40.0 } else { 36.0 };
    let avatar_r = if wide { 10 } else { 9 };
    let name_size = if wide { 24.0 } else { 23.0 };
    let viewer_size = if wide { 24.0 } else { 22.0 };
    let meta_w = meta_rect.width();

    let (title, title_color) = match stream_title(&ch.title) {
        Some(title) => (title, theme::TEXT_HI),
        None => ("Untitled stream".to_string(), theme::TEXT_LO),
    };
    let title_g = theme::wrapped_galley_lh(
        &painter,
        &title,
        theme::font_vt(title_size),
        title_color,
        meta_w,
        2,
        title_lh,
    );
    let title_h = title_g.size().y;

    // Category link (interactive) — laid out before the block is positioned.
    let cat_text = stream_title(&ch.game);
    let cat_galley_meas = cat_text.as_ref().and_then(|cat| {
        let name_h = theme::text_size(&painter, "Ag", theme::font_vt(name_size)).y;
        let stack_avail = (meta_w - avatar_size - 12.0).max(40.0);
        let vw = viewer_block_width(&painter, ch.viewers_count, viewer_size);
        let stack_w = (stack_avail - vw - 10.0).max(48.0);
        let text_max = (stack_w - 4.0 - 12.0).max(20.0);
        let _ = name_h;
        Some((
            theme::single_galley(
                &painter,
                cat,
                theme::font_vt(19.0),
                theme::PURPLE_TEXT,
                text_max,
            ),
            stack_w,
        ))
    });

    let total = 14.0 + gap1 + title_h + gap2 + identity_h + gap3 + cta_h;
    let mut y = if total <= meta_rect.height() {
        meta_rect.center().y - total * 0.5
    } else {
        meta_rect.top()
    };

    // Eyebrow: live dot + ON AIR / FEATURED // CH 001.
    let eyebrow_cy = y + 7.0;
    painter.circle_filled(pos2(meta_rect.left() + 3.0, eyebrow_cy), 3.0, theme::LIVE);
    let mut ex = meta_rect.left() + 6.0 + 8.0;
    let on_air = painter.layout_no_wrap("ON AIR".to_string(), theme::font_silks_bold(10.0), theme::CREAM);
    painter.galley(pos2(ex, eyebrow_cy - on_air.size().y * 0.5), on_air.clone(), theme::CREAM);
    ex += on_air.size().x + 10.0;
    let slash = painter.layout_no_wrap("/".to_string(), theme::font_silks(10.0), theme::LINE3);
    painter.galley(pos2(ex, eyebrow_cy - slash.size().y * 0.5), slash.clone(), theme::LINE3);
    ex += slash.size().x + 10.0;
    if ex + 20.0 < meta_rect.right() {
        theme::paint_truncated_mid(
            &painter,
            ex,
            eyebrow_cy,
            "FEATURED // CH 001",
            theme::font_silks(10.0),
            theme::TEXT_LO,
            meta_rect.right() - ex,
        );
    }
    y += 14.0 + gap1;

    // Title.
    painter.galley(pos2(meta_rect.left(), y), title_g, title_color);
    y += title_h + gap2;

    // Identity row.
    let id_top = y;
    let avatar_rect = Rect::from_min_size(
        pos2(meta_rect.left(), id_top + (identity_h - avatar_size) * 0.5),
        Vec2::splat(avatar_size),
    );
    images.request(&ch.avatar_url, ImageKind::Avatar);
    let avatar_tex = if ch.avatar_url.trim().is_empty() {
        None
    } else {
        images.texture(&ch.avatar_url)
    };
    let display_name = display_or_login(ch);
    theme::paint_avatar_in(&painter, avatar_rect, avatar_tex, &display_name, avatar_r);

    let vw = viewer_block_width(&painter, ch.viewers_count, viewer_size);
    let viewer_right = meta_rect.right();
    let viewer_left = viewer_right - vw;
    let stack_x = avatar_rect.right() + 12.0;
    let stack_w = (viewer_left - 10.0 - stack_x).max(48.0);
    let name_font = theme::font_vt(name_size);
    let name_h = theme::text_size(&painter, "Ag", name_font.clone()).y;
    theme::paint_truncated_mid(
        &painter,
        stack_x,
        id_top + name_h * 0.5,
        &display_name,
        name_font,
        theme::TEXT_HI,
        stack_w,
    );
    let mut action = HomeAction::None;
    if let (Some(cat), Some((g0, _))) = (&cat_text, &cat_galley_meas) {
        let cat_y = id_top + name_h;
        let cat_rect = Rect::from_min_size(
            pos2(stack_x, cat_y),
            vec2((g0.size().x + 16.0).min(stack_w), 21.0),
        );
        let cat_id = ui.make_persistent_id(("hero-cat", route_tag));
        let cat_resp = ui.interact(cat_rect, cat_id, Sense::click());
        let t_cat = ui
            .ctx()
            .animate_bool_with_time(cat_id.with("hover"), cat_resp.hovered(), 0.09);
        let color = theme::mix(theme::PURPLE_TEXT, theme::PURPLE_TEXT_HI, t_cat);
        let text_max = (stack_w - 4.0 - 12.0).max(20.0);
        let g = theme::single_galley(&painter, cat, theme::font_vt(19.0), color, text_max);
        let gh = g.size().y;
        let gy = cat_y + 10.5 - gh * 0.5;
        painter.galley(pos2(stack_x, gy), g.clone(), color);
        let chev = Rect::from_center_size(
            pos2(stack_x + g.size().x + 4.0 + 6.0, cat_y + 10.5),
            Vec2::splat(12.0),
        );
        theme::paint_icon(&painter, Icon::ChevronRight, chev, color, 1.3);
        if t_cat > 0.01 {
            let uy = cat_y + 21.0;
            painter.line_segment(
                [
                    pos2(stack_x, uy),
                    pos2(stack_x + g.size().x * t_cat, uy),
                ],
                Stroke::new(1.0, theme::alpha(theme::PURPLE_TEXT_HI, (200.0 * t_cat) as u8)),
            );
        }
        if cat_resp.on_hover_cursor(CursorIcon::PointingHand).clicked()
            && let Some(cat) = OpenCategory::from_channel(ch)
        {
            action = HomeAction::OpenCategory(cat);
        }
    }

    // Viewer block (right aligned): eye + count / watching.
    let count = format_count(ch.viewers_count);
    let count_w = theme::text_width(&painter, &count, theme::font_vt(viewer_size));
    let line1_cy = id_top + viewer_size * 0.5;
    let count_left = viewer_right - count_w;
    theme::paint_truncated_right(
        &painter,
        viewer_right,
        line1_cy,
        &count,
        theme::font_vt(viewer_size),
        theme::TEXT_HI,
        count_w + 4.0,
    );
    theme::paint_icon(
        &painter,
        Icon::Eye,
        Rect::from_center_size(pos2(count_left - 6.0 - 8.0, line1_cy), Vec2::splat(16.0)),
        theme::TEXT_LO,
        1.44,
    );
    theme::paint_truncated_right(
        &painter,
        viewer_right,
        id_top + viewer_size + 9.0,
        "watching",
        theme::font_vt(18.0),
        theme::TEXT_LO,
        viewer_right - viewer_left + 4.0,
    );
    y += identity_h + gap3;

    // CTA row.
    let cta_rect = Rect::from_min_size(pos2(meta_rect.left(), y), vec2(meta_w, cta_h));
    ui.scope_builder(
        UiBuilder::new()
            .max_rect(cta_rect)
            .layout(Layout::left_to_right(Align::Center)),
        |ui| {
            ui.spacing_mut().item_spacing.x = if wide { 20.0 } else { 16.0 };
            let btn = if wide {
                theme::Btn::primary("WATCH NOW")
                    .icon(Icon::Play)
                    .height(40.0)
                    .min_width(140.0)
                    .pad_x(14.0)
            } else {
                theme::Btn::primary("WATCH NOW")
                    .icon(Icon::Play)
                    .height(38.0)
                    .min_width(128.0)
                    .pad_x(12.0)
            };
            if theme::button(ui, btn).clicked() {
                action = HomeAction::OpenChannel(ch.login.clone());
            }
            if action.is_none()
                && let Some(cat) = &cat_text
            {
                let avail = ui.available_width();
                let prefix_w = theme::text_width(ui.painter(), "MORE IN ", theme::font_vt(20.0));
                let max_w = (prefix_w + 200.0 + 16.0).min(avail);
                if max_w >= 72.0 {
                    let label = format!("MORE IN {cat}");
                    if theme::link(ui, &label, 20.0, max_w, true).clicked()
                        && let Some(opened) = OpenCategory::from_channel(ch)
                    {
                        action = HomeAction::OpenCategory(opened);
                    }
                }
            }
        },
    );
    action
}

fn viewer_block_width(painter: &Painter, viewers: u64, viewer_size: f32) -> f32 {
    let count = format_count(viewers);
    let count_w = theme::text_width(painter, &count, theme::font_vt(viewer_size));
    let watching_w = theme::text_width(painter, "watching", theme::font_vt(18.0));
    (16.0 + 6.0 + count_w).max(watching_w)
}

fn draw_up_next(
    ui: &mut Ui,
    rect: Rect,
    items: &[&TopChannel],
    route_tag: &str,
    images: &mut ImageCache,
) -> HomeAction {
    let painter = ui.painter().clone();
    let count = items.len().min(2);
    let block_h = 14.0 + 12.0 + count as f32 * 93.0 + count.saturating_sub(1) as f32 * 12.0;
    let y0 = rect.center().y - block_h * 0.5;
    theme::paint_truncated_mid(
        &painter,
        rect.left(),
        y0 + 7.0,
        "UP NEXT // 02-03",
        theme::font_silks(9.0),
        theme::CREAM,
        rect.width(),
    );
    let mut action = HomeAction::None;
    for (i, ch) in items.iter().take(2).enumerate() {
        let row = Rect::from_min_size(
            pos2(rect.left(), y0 + 14.0 + 12.0 + i as f32 * 105.0),
            vec2(rect.width(), 93.0),
        );
        let a = draw_up_next_row(ui, row, ch, i + 2, route_tag, images);
        if !a.is_none() {
            action = a;
        }
    }
    action
}

fn draw_up_next_row(
    ui: &mut Ui,
    row: Rect,
    ch: &TopChannel,
    rank: usize,
    route_tag: &str,
    images: &mut ImageCache,
) -> HomeAction {
    let id = ui.make_persistent_id(("upnext", route_tag, &ch.login));
    let resp = ui.interact(row, id, Sense::click());
    let t = ui
        .ctx()
        .animate_bool_with_time(id.with("hover"), resp.hovered(), 0.09);
    let thumb = Rect::from_min_size(pos2(row.left(), row.center().y - 40.5), vec2(144.0, 81.0));
    let url = preview_at(&ch.preview_url, 480, 270);
    images.request(&url, ImageKind::Thumbnail);
    let painter = ui.painter().clone();
    if t > 0.004 {
        painter.rect_filled(
            row.shrink(6.0),
            CornerRadius::same(theme::R_MD),
            theme::alpha(theme::SURFACE2, (255.0 * t).round() as u8),
        );
    }
    let r8 = CornerRadius::same(theme::R_SM);
    match images.texture(&url) {
        Some(tex) => theme::paint_photo_in(&painter, thumb, tex, theme::R_SM),
        None => {
            painter.rect_filled(thumb, r8, theme::SURFACE2);
            let p = painter.with_clip_rect(thumb.intersect(painter.clip_rect()));
            paint_no_preview(&p, thumb);
        }
    }
    if t > 0.004 {
        painter.rect_filled(
            thumb,
            r8,
            theme::alpha(theme::INK0, (97.0 * t).round() as u8),
        );
        paint_play_disc(&painter, thumb.center(), 16.0, 7.5, t, true);
    }
    painter.rect_stroke(thumb, r8, Stroke::new(1.0, theme::LINE1), StrokeKind::Inside);

    let text_x = thumb.right() + 12.0;
    let text_w = (row.right() - text_x - 12.0).max(60.0);
    let top = row.center().y - 30.0;
    let cy1 = top + 8.0;
    theme::paint_truncated_mid(
        &painter,
        text_x,
        cy1,
        &format!("{rank:02}"),
        theme::font_silks(9.0),
        theme::CREAM,
        40.0,
    );
    let count = format_count(ch.viewers_count);
    let count_w = theme::text_width(&painter, &count, theme::font_vt(19.0));
    let right = text_x + text_w;
    theme::paint_truncated_right(
        &painter,
        right,
        cy1,
        &count,
        theme::font_vt(19.0),
        theme::TEXT_MID,
        count_w + 4.0,
    );
    theme::paint_icon(
        &painter,
        Icon::Eye,
        Rect::from_center_size(pos2(right - count_w - 4.0 - 6.0, cy1), Vec2::splat(12.0)),
        theme::TEXT_LO,
        1.3,
    );
    let name = display_or_login(ch);
    theme::paint_truncated_mid(
        &painter,
        text_x,
        top + 20.0 + 10.5,
        &name,
        theme::font_vt(22.0),
        theme::TEXT_HI,
        text_w,
    );
    if let Some(cat) = stream_title(&ch.game) {
        theme::paint_truncated_mid(
            &painter,
            text_x,
            top + 41.0 + 9.0,
            &cat,
            theme::font_vt(18.0),
            theme::PURPLE_TEXT,
            text_w,
        );
    }
    if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
        HomeAction::OpenChannel(ch.login.clone())
    } else {
        HomeAction::None
    }
}

// ---------------------------------------------------------------------------
// Geometry helpers
// ---------------------------------------------------------------------------

fn bp_tag(bp: Bp) -> &'static str {
    match bp {
        Bp::Wide => "wide",
        Bp::Compact => "compact",
        Bp::Narrow => "narrow",
    }
}

fn cpos(origin: Pos2, x: f32, y: f32) -> Pos2 {
    pos2(origin.x + x, origin.y + y)
}

fn crect(origin: Pos2, x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect::from_min_size(cpos(origin, x, y), vec2(w.max(0.0), h.max(0.0)))
}

fn button_at(ui: &mut Ui, rect: Rect, btn: theme::Btn<'_>) -> Response {
    ui.scope_builder(
        UiBuilder::new().max_rect(rect).layout(Layout::left_to_right(Align::Center)),
        |ui| theme::button(ui, btn),
    )
    .inner
}

fn button_enabled_at(ui: &mut Ui, rect: Rect, btn: theme::Btn<'_>, enabled: bool) -> Response {
    ui.scope_builder(
        UiBuilder::new().max_rect(rect).layout(Layout::left_to_right(Align::Center)),
        |ui| theme::button_enabled(ui, btn, enabled),
    )
    .inner
}

/// The 28 px section header strip: cream index + VT323 heading (+ optional
/// right-aligned micro text and control).
fn paint_heading(
    painter: &Painter,
    x: f32,
    y: f32,
    w: f32,
    index: &str,
    title: &str,
    bp: Bp,
    reserve_right: f32,
) -> (f32, f32) {
    let cy = y + 14.0;
    let idx_font = theme::font_silks(10.0);
    let idx_w = theme::text_width(painter, index, idx_font.clone());
    theme::paint_truncated_mid(painter, x, cy, index, idx_font, theme::CREAM, 40.0);
    let title_x = x + idx_w + 8.0;
    let size = if bp == Bp::Narrow { 28.0 } else { 32.0 };
    let max_w = (x + w - reserve_right - title_x).max(40.0);
    let g = theme::single_galley(painter, title, theme::font_vt(size), theme::TEXT_HI, max_w);
    let gh = g.size().y;
    let gw = g.size().x;
    painter.galley(pos2(title_x, cy - gh * 0.5), g, theme::TEXT_HI);
    (title_x + gw, cy)
}

fn paint_micro_right(painter: &Painter, right: f32, center_y: f32, text: &str, color: Color32, max_w: f32) -> Arc<Galley> {
    let g = theme::single_galley(painter, text, theme::font_silks(9.0), color, max_w);
    painter.galley(pos2(right - g.size().x, center_y - g.size().y * 0.5), g.clone(), color);
    g
}

// ---------------------------------------------------------------------------
// Message panels (error / empty states)
// ---------------------------------------------------------------------------

enum PanelIcon {
    Antenna,
    Tuner,
}

struct PanelButton<'a> {
    label: &'a str,
    width: f32,
    action: HomeAction,
    ghost: bool,
}

struct MessagePanel<'a> {
    icon: PanelIcon,
    title: String,
    title_size: f32,
    body: &'a str,
    raw: Option<String>,
    primary: PanelButton<'a>,
    secondary: Option<PanelButton<'a>>,
}

fn draw_message_panel(
    ui: &mut Ui,
    origin: Pos2,
    viewport: Rect,
    x: f32,
    y: f32,
    w: f32,
    panel: MessagePanel<'_>,
) -> (HomeAction, f32, f32) {
    // Returns (action, content y where the panel ends, measurement height).
    let painter = ui.painter().clone();
    let panel_w = w.min(560.0);
    let pad = 32.0;
    let inner_w = (panel_w - pad * 2.0).max(120.0);

    // Measure text first (content-relative, using a scratch screen origin).
    let scratch = pos2(0.0, 0.0);
    let _ = scratch;
    let title_g = theme::wrapped_galley_lh(
        &painter,
        &panel.title,
        theme::font_vt(panel.title_size),
        theme::TEXT_HI,
        inner_w,
        2,
        (panel.title_size + 2.0).round(),
    );
    let body_g = theme::wrapped_galley_lh(
        &painter,
        panel.body,
        theme::font_vt(20.0),
        theme::TEXT_MID,
        inner_w,
        3,
        24.0,
    );
    let raw_g = panel.raw.as_ref().map(|raw| {
        theme::wrapped_galley_lh(
            &painter,
            raw,
            theme::font_vt(18.0),
            theme::TEXT_LO,
            inner_w,
            2,
            20.0,
        )
    });
    let has_body = !panel.body.is_empty();
    let has_raw = panel.raw.as_ref().is_some_and(|r| !r.is_empty());
    let title_h = title_g.size().y;
    let body_block = if has_body { 8.0 + body_g.size().y } else { 0.0 };
    let raw_block = if has_raw {
        6.0 + raw_g.as_ref().map_or(0.0, |g| g.size().y)
    } else {
        0.0
    };
    let btn_h = 40.0;
    let panel_h = pad + 40.0 + 14.0 + title_h + body_block + raw_block + 20.0 + btn_h + pad;

    let sx = x + (w - panel_w) * 0.5;
    let rect = crect(origin, sx, y, panel_w, panel_h);
    let visible = rect.bottom() >= origin.y + viewport.min.y - 8.0 && rect.top() <= origin.y + viewport.max.y + 8.0;

    let mut primary_clicked = false;
    let mut secondary_clicked = false;
    let raw_rect_screen;

    if visible {
        let r14 = CornerRadius::same(theme::R_LG);
        painter.rect_filled(rect, r14, theme::SURFACE1);
        painter.rect_stroke(rect, r14, Stroke::new(1.0, theme::LINE2), StrokeKind::Inside);

        let mut cy = rect.top() + pad;
        // Icon
        let icon_center = pos2(rect.center().x, cy + 20.0);
        match panel.icon {
            PanelIcon::Antenna => theme::paint_icon(
                &painter,
                Icon::Antenna,
                Rect::from_center_size(icon_center, Vec2::splat(40.0)),
                theme::LIVE_TEXT,
                1.75,
            ),
            PanelIcon::Tuner => {
                let bars = Rect::from_center_size(icon_center, vec2(46.0, 32.0));
                theme::paint_tuner_bars(
                    &painter,
                    bars,
                    [theme::PURPLE_TEXT; 5],
                    0.0,
                    false,
                );
            }
        }
        cy += 40.0 + 14.0;
        // Title (centered as a block; layout is left-aligned wrapped text).
        let tx = rect.left() + pad;
        painter.galley(pos2(tx, cy), title_g.clone(), theme::TEXT_HI);
        cy += title_h;
        if has_body {
            cy += 8.0;
            painter.galley(pos2(tx, cy), body_g.clone(), theme::TEXT_MID);
            cy += body_g.size().y;
        }
        if has_raw {
            cy += 6.0;
            if let Some(rg) = &raw_g {
                let rr = Rect::from_min_size(pos2(tx, cy), rg.size());
                raw_rect_screen = rr;
                painter.galley(pos2(tx, cy), rg.clone(), theme::TEXT_LO);
                if let Some(raw) = &panel.raw {
                    let resp = ui.interact(
                        rr,
                        ui.make_persistent_id(("panel-raw", &panel.title)),
                        Sense::hover(),
                    );
                    theme::tip(resp, raw.clone());
                }
                cy += rg.size().y;
            }
        } else {
            raw_rect_screen = Rect::NOTHING;
        }
        let _ = raw_rect_screen;
        cy += 20.0;

        // Buttons row.
        let sec_w = panel.secondary.as_ref().map_or(0.0, |s| s.width + 10.0);
        let total_w = panel.primary.width + sec_w;
        let mut bx = rect.center().x - total_w * 0.5;
        let pr = Rect::from_min_size(pos2(bx, cy), vec2(panel.primary.width, btn_h));
        let btn = if panel.primary.ghost {
            theme::Btn::ghost(panel.primary.label).height(btn_h).min_width(panel.primary.width).pad_x(12.0).bold(true)
        } else {
            theme::Btn::primary(panel.primary.label).height(btn_h).min_width(panel.primary.width).pad_x(12.0)
        };
        primary_clicked = button_at(ui, pr, btn).clicked();
        bx += panel.primary.width;
        if let Some(sec) = &panel.secondary {
            bx += 10.0;
            let sr = Rect::from_min_size(pos2(bx, cy), vec2(sec.width, btn_h));
            let sbtn = if sec.ghost {
                theme::Btn::ghost(sec.label).height(btn_h).min_width(sec.width).pad_x(12.0)
            } else {
                theme::Btn::secondary(sec.label).height(btn_h).min_width(sec.width).pad_x(12.0)
            };
            secondary_clicked = button_at(ui, sr, sbtn).clicked();
        }
    }

    let action = if primary_clicked {
        panel.primary.action
    } else if secondary_clicked {
        match panel.secondary {
            Some(s) => s.action,
            None => HomeAction::None,
        }
    } else {
        HomeAction::None
    };
    (action, y + panel_h, panel_h)
}

// ---------------------------------------------------------------------------
// Category rail ("Browse categories")
// ---------------------------------------------------------------------------

fn draw_category_tile(ui: &mut Ui, rect: Rect, cat: &Category, index: usize, images: &mut ImageCache) -> HomeAction {
    let painter = ui.painter().clone();
    let id = ui.make_persistent_id(("cat-tile", &cat.id, index));
    let resp = ui.interact(rect, id, Sense::click());
    let t = ui.ctx().animate_bool_with_time(id.with("hover"), resp.hovered(), 0.09);
    let radius = CornerRadius::same(theme::R_CARD);
    painter.rect_filled(rect, radius, theme::mix(theme::SURFACE1, theme::SURFACE2, t));

    // 3:4 box art, 81×108 at (4, 4).
    let art_rect = Rect::from_min_size(rect.min + vec2(4.0, 4.0), vec2(81.0, 108.0));
    let art_r = CornerRadius::same(theme::R_SM);
    painter.rect_filled(art_rect, art_r, theme::INK0);
    let art_url = category_art(cat);
    let mut drew_photo = false;
    if !art_url.trim().is_empty() {
        images.request(&art_url, ImageKind::Category);
        if let Some(tex) = images.texture(&art_url) {
            theme::paint_photo_in(&painter, art_rect, tex, theme::R_SM);
            drew_photo = true;
        }
    }
    if !drew_photo {
        theme::paint_box_fallback(&painter, art_rect, &cat.name, theme::R_SM);
    }
    if t > 0.004 {
        painter.rect_filled(art_rect, art_r, theme::alpha(theme::INK0, (51.0 * t).round() as u8));
    }
    painter.rect_stroke(art_rect, art_r, Stroke::new(1.0, theme::LINE1), StrokeKind::Inside);

    // Info column x = 95, width = 129 (117 on narrow tiles).
    let info_x = rect.left() + 95.0;
    let info_w = (rect.right() - 8.0 - info_x).max(40.0);
    let info_y = rect.top();
    let name = stream_title(&cat.name).unwrap_or_else(|| "Untitled category".to_string());
    let name_g = theme::wrapped_galley_lh(
        &painter,
        &name,
        theme::font_vt(22.0),
        theme::TEXT_HI,
        info_w,
        2,
        20.0,
    );
    let name_h = name_g.size().y.max(20.0);
    let total = 10.0 + 4.0 + name_h + 6.0 + 20.0;
    let top = rect.center().y - total * 0.5;

    theme::paint_truncated_mid(
        &painter,
        info_x,
        top + 5.0,
        &format!("{index:02}"),
        theme::font_silks(9.0),
        theme::CREAM,
        info_w,
    );
    painter.galley(pos2(info_x, top + 10.0 + 4.0), name_g, theme::TEXT_HI);

    let vy = top + 10.0 + 4.0 + name_h + 6.0 + 10.0;
    theme::paint_icon(
        &painter,
        Icon::Eye,
        Rect::from_center_size(pos2(info_x + 6.0, vy), Vec2::splat(12.0)),
        theme::TEXT_LO,
        1.3,
    );
    let count = format_count(cat.viewers_count);
    theme::paint_truncated_mid(
        &painter,
        info_x + 12.0 + 5.0,
        vy,
        &count,
        theme::font_vt(19.0),
        theme::TEXT_MID,
        (info_w - 17.0).max(16.0),
    );

    painter.rect_stroke(
        rect,
        radius,
        Stroke::new(1.0, theme::mix(theme::LINE2, theme::LINE3, t)),
        StrokeKind::Inside,
    );
    let _ = info_y;

    if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
        HomeAction::OpenCategory(OpenCategory::from_category(cat, index))
    } else {
        HomeAction::None
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_category_rail(
    ui: &mut Ui,
    origin: Pos2,
    x: f32,
    y: f32,
    w: f32,
    bp: Bp,
    categories: &[Category],
    images: &mut ImageCache,
    state: &mut HomeUi,
) -> (HomeAction, bool) {
    // Returns (action, section visible on screen) — caller decides rendering.
    let painter = ui.painter().clone();
    let tile_w: f32 = if bp == Bp::Narrow { 220.0 } else { 232.0 };
    let gap = 12.0;
    let pitch = tile_w + gap;
    let n = categories.len();
    let content_w = n as f32 * tile_w + n.saturating_sub(1) as f32 * gap;
    let rail_w = w.max(40.0);
    let rail_max_est = (content_w - rail_w).max(0.0);
    let hc = origin.y + y + 14.0;

    // Header row.
    let (after_title_x, _) = paint_heading(
        &painter,
        origin.x + x,
        origin.y + y,
        w,
        "01",
        "Browse categories",
        bp,
        76.0 + if bp == Bp::Wide { 210.0 } else { 0.0 },
    );
    let _ = after_title_x;

    let next_rect = crect(origin, x + w - 28.0, y, 28.0, 28.0);
    let prev_rect = crect(origin, x + w - 28.0 - 8.0 - 28.0, y, 28.0, 28.0);
    if bp == Bp::Wide {
        let micro = "TOP 12 · BY LIVE VIEWERS";
        paint_micro_right(&painter, prev_rect.left() - 12.0, hc, micro, theme::TEXT_LO, 200.0);
    }
    let at_start = state.rail_scroll <= 0.5;
    let at_end = state.rail_scroll >= state.rail_max.max(rail_max_est) - 0.5;
    let id_prev = ui.make_persistent_id(("rail-prev", bp_tag(bp)));
    let id_next = ui.make_persistent_id(("rail-next", bp_tag(bp)));
    let prev = boxed_icon_button(ui, prev_rect, id_prev, Icon::ChevronLeft, 16.0, !at_start, false);
    let next = boxed_icon_button(ui, next_rect, id_next, Icon::ChevronRight, 16.0, !at_end, false);
    let prev_clicked = prev.clicked();
    let next_clicked = next.clicked();
    let _ = theme::tip(prev, "Previous categories");
    let _ = theme::tip(next, "More categories");
    if prev_clicked {
        let target = (state.rail_scroll - pitch).clamp(0.0, state.rail_max);
        state.rail_scroll = target;
        state.rail_target = Some(target);
    }
    if next_clicked {
        let target = (state.rail_scroll + pitch).clamp(0.0, state.rail_max.max(rail_max_est));
        state.rail_scroll = target;
        state.rail_target = Some(target);
    }

    // Horizontal rail.
    let rail_y = y + 28.0 + 8.0;
    let rail_screen = crect(origin, x, rail_y, w, 116.0);
    let rail_action = ui
        .scope_builder(UiBuilder::new().max_rect(rail_screen), |ui| {
            let mut sa = ScrollArea::horizontal()
                .id_salt(("home-category-rail", bp_tag(bp)))
                .max_height(116.0)
                .auto_shrink([false, false])
                .scroll_bar_visibility(ScrollBarVisibility::AlwaysHidden);
            if let Some(target) = state.rail_target.take() {
                sa = sa.horizontal_scroll_offset(target);
            }
            let out = sa.show_viewport(ui, |ui, viewport| {
                let co = ui.max_rect().min;
                let mut act = HomeAction::None;
                let left_bound = viewport.min.x - 48.0;
                let right_bound = viewport.max.x + 48.0;
                for (i, cat) in categories.iter().enumerate() {
                    let tx = i as f32 * pitch;
                    if tx + tile_w < left_bound || tx > right_bound {
                        continue;
                    }
                    let rect = Rect::from_min_size(pos2(co.x + tx, co.y), vec2(tile_w, 116.0));
                    let a = draw_category_tile(ui, rect, cat, i + 1, images);
                    if !a.is_none() {
                        act = a;
                    }
                }
                ui.expand_to_include_rect(Rect::from_min_size(co, vec2(content_w, 116.0)));
                act
            });
            let vw = out.inner_rect.width().max(1.0);
            state.rail_max = (content_w - vw).max(0.0);
            state.rail_scroll = out.state.clamped_offset().x.clamp(0.0, state.rail_max);
            out.inner
        })
        .inner;

    (rail_action, true)
}

// ---------------------------------------------------------------------------
// Skeletons (initial load only; shimmer is driven by caller's 50 ms timer)
// ---------------------------------------------------------------------------

fn card_skeleton(painter: &Painter, rect: Rect, m: &GridMetrics, time: f32) {
    let r12 = CornerRadius::same(theme::R_CARD);
    painter.rect_filled(rect, r12, theme::SURFACE1);
    let thumb = Rect::from_min_size(rect.min, vec2(rect.width(), m.thumb_h));
    let top_only = CornerRadius {
        nw: theme::R_CARD,
        ne: theme::R_CARD,
        sw: 0,
        se: 0,
    };
    paint_shimmer_corners(painter, thumb, top_only, time);

    let pad_x = m.pad_x;
    let body_top = thumb.bottom();
    let av = m.avatar;
    let avatar_rect = Rect::from_min_size(pos2(rect.left() + pad_x, body_top + 10.0), Vec2::splat(av));
    paint_shimmer_corners(
        painter,
        avatar_rect,
        CornerRadius::same(if av >= 30.0 { 9 } else { 8 }),
        time,
    );
    let row1_cy = avatar_rect.center().y;
    let name_left = avatar_rect.right() + 10.0;
    let inner_right = rect.right() - pad_x;
    let rank_w = 22.0;
    let name_w = (inner_right - rank_w - 8.0 - name_left).max(20.0);
    shimmer(
        painter,
        Rect::from_center_size(pos2(name_left + name_w * 0.35, row1_cy), vec2(name_w * 0.7, 12.0)),
        4,
        time,
    );
    shimmer(
        painter,
        Rect::from_center_size(pos2(inner_right - rank_w * 0.5, row1_cy), vec2(rank_w, 8.0)),
        3,
        time,
    );
    let inner_w = (rect.width() - pad_x * 2.0).max(20.0);
    let title_top = body_top + 10.0 + m.row1_h + 6.0;
    shimmer(
        painter,
        Rect::from_min_size(pos2(rect.left() + pad_x, title_top + 3.0), vec2(inner_w, 12.0)),
        4,
        time,
    );
    shimmer(
        painter,
        Rect::from_min_size(pos2(rect.left() + pad_x, title_top + 21.0), vec2(inner_w * 0.62, 12.0)),
        4,
        time,
    );
    let cat_top = title_top + 42.0 + 3.0;
    shimmer(
        painter,
        Rect::from_min_size(pos2(rect.left() + pad_x, cat_top + 4.0), vec2(inner_w * 0.42, 10.0)),
        3,
        time,
    );
    painter.rect_stroke(rect, r12, Stroke::new(1.0, theme::LINE2), StrokeKind::Inside);
}

fn grid_skeletons(
    painter: &Painter,
    origin: Pos2,
    viewport: Rect,
    grid_x: f32,
    grid_top: f32,
    grid_w: f32,
    bp: Bp,
    time: f32,
) -> f32 {
    let m = grid_metrics(grid_w, bp);
    let n = 8usize;
    for idx in 0..n {
        let row = idx / m.cols;
        let col = idx % m.cols;
        let cy = grid_top + row as f32 * (m.card_h + m.gap);
        if cy + m.card_h < viewport.min.y - 40.0 || cy > viewport.max.y + 40.0 {
            continue;
        }
        let rect = crect(
            origin,
            grid_x + col as f32 * (m.card_w + m.gap),
            cy,
            m.card_w,
            m.card_h,
        );
        card_skeleton(painter, rect, &m, time);
    }
    grid_height(n, &m)
}

/// Static ghost rail arrow used while loading.
fn skeleton_rail_arrow(painter: &Painter, rect: Rect, icon: Icon) {
    painter.rect_stroke(
        rect,
        CornerRadius::same(theme::R_SM),
        Stroke::new(1.0, theme::LINE1),
        StrokeKind::Inside,
    );
    theme::paint_icon(
        painter,
        icon,
        Rect::from_center_size(rect.center(), Vec2::splat(16.0)),
        theme::TEXT_OFF,
        1.44,
    );
}

fn home_skeleton(
    painter: &Painter,
    origin: Pos2,
    viewport: Rect,
    grid_x: f32,
    grid_w: f32,
    top_pad: f32,
    bp: Bp,
    time: f32,
) -> f32 {
    let vis = |y0: f32, y1: f32| y1 > viewport.min.y - 48.0 && y0 < viewport.max.y + 48.0;
    let section_gap = if bp == Bp::Wide { 24.0 } else { 16.0 };
    let mut y = top_pad;

    // ---- Hero skeleton ----
    let hero_h = match bp {
        Bp::Wide => {
            let t = ((grid_w - 1232.0) / 256.0).clamp(0.0, 1.0);
            300.0 + 40.0 * t
        }
        Bp::Compact => 270.0,
        Bp::Narrow => {
            let inner_w = grid_w - 20.0;
            20.0 + (inner_w * 9.0 / 16.0).round() + 12.0 + 180.0
        }
    };
    if vis(y, y + hero_h) {
        let rect = crect(origin, grid_x, y, grid_w, hero_h);
        let r14 = CornerRadius::same(theme::R_LG);
        painter.rect_filled(rect, r14, theme::SURFACE1);
        painter.rect_stroke(rect, r14, Stroke::new(1.0, theme::LINE2), StrokeKind::Inside);
        match bp {
            Bp::Wide | Bp::Compact => {
                let inner = rect.shrink(12.0);
                let preview_w = (inner.height() * 16.0 / 9.0).round();
                let prev = Rect::from_min_size(inner.min, vec2(preview_w, inner.height()));
                shimmer(painter, prev, theme::R_MD, time);
                let gap = if bp == Bp::Wide { 20.0 } else { 16.0 };
                let meta_left = prev.right() + gap;
                let mut meta_right = inner.right();
                if bp == Bp::Wide {
                    let up_w = (inner.width() * 0.26).clamp(336.0, 380.0);
                    let up_rect = Rect::from_min_max(pos2(inner.right() - up_w, inner.top()), inner.max);
                    meta_right = up_rect.left() - gap;
                    let block_h = 14.0 + 12.0 + 93.0 + 12.0 + 93.0;
                    let uy = up_rect.center().y - block_h * 0.5;
                    shimmer(painter, Rect::from_min_size(pos2(up_rect.left(), uy), vec2(110.0, 10.0)), 3, time);
                    for i in 0..2 {
                        let row_top = uy + 14.0 + 12.0 + i as f32 * 105.0;
                        let thumb = Rect::from_min_size(
                            pos2(up_rect.left() + 6.0, row_top + 6.0),
                            vec2(144.0, 81.0),
                        );
                        shimmer(painter, thumb, theme::R_SM, time);
                        let tx = thumb.right() + 12.0;
                        let tw = (up_rect.right() - 6.0 - tx).max(40.0);
                        shimmer(painter, Rect::from_min_size(pos2(tx, row_top + 14.0), vec2(34.0, 8.0)), 3, time);
                        shimmer(
                            painter,
                            Rect::from_min_size(pos2(tx + tw - 56.0, row_top + 12.0), vec2(56.0, 11.0)),
                            3,
                            time,
                        );
                        shimmer(
                            painter,
                            Rect::from_min_size(pos2(tx, row_top + 32.0), vec2((tw * 0.72).min(190.0), 12.0)),
                            4,
                            time,
                        );
                        shimmer(
                            painter,
                            Rect::from_min_size(pos2(tx, row_top + 54.0), vec2((tw * 0.52).min(140.0), 10.0)),
                            3,
                            time,
                        );
                    }
                }
                let meta_w = (meta_right - meta_left).max(80.0);
                let total = 10.0 + 12.0 + 28.0 + 8.0 + 28.0 + 14.0 + 40.0 + 15.0 + 40.0;
                let mut my = inner.center().y - total * 0.5;
                shimmer(painter, Rect::from_min_size(pos2(meta_left, my), vec2(80.0_f32.min(meta_w), 10.0)), 3, time);
                my += 10.0 + 12.0;
                shimmer(
                    painter,
                    Rect::from_min_size(pos2(meta_left, my), vec2(420.0_f32.min(meta_w), 28.0)),
                    4,
                    time,
                );
                my += 28.0 + 8.0;
                shimmer(
                    painter,
                    Rect::from_min_size(pos2(meta_left, my), vec2(320.0_f32.min(meta_w), 28.0)),
                    4,
                    time,
                );
                my += 28.0 + 14.0;
                shimmer(
                    painter,
                    Rect::from_min_size(pos2(meta_left, my), vec2(160.0_f32.min(meta_w), 40.0)),
                    6,
                    time,
                );
                my += 40.0 + 15.0;
                shimmer(
                    painter,
                    Rect::from_min_size(pos2(meta_left, my), vec2(140.0_f32.min(meta_w), 40.0)),
                    theme::R_SM,
                    time,
                );
            }
            Bp::Narrow => {
                let inner = rect.shrink(10.0);
                let preview_h = (inner.width() * 9.0 / 16.0).round();
                let prev = Rect::from_min_size(inner.min, vec2(inner.width(), preview_h));
                shimmer(painter, prev, theme::R_MD, time);
                let mw = inner.width();
                let mut my = prev.bottom() + 12.0 + 6.0;
                shimmer(painter, Rect::from_min_size(pos2(inner.left(), my), vec2(80.0, 10.0)), 3, time);
                my += 10.0 + 10.0;
                shimmer(
                    painter,
                    Rect::from_min_size(pos2(inner.left(), my), vec2((mw * 0.8).min(380.0), 24.0)),
                    4,
                    time,
                );
                my += 24.0 + 6.0;
                shimmer(
                    painter,
                    Rect::from_min_size(pos2(inner.left(), my), vec2((mw * 0.6).min(300.0), 24.0)),
                    4,
                    time,
                );
                my += 24.0 + 10.0;
                shimmer(painter, Rect::from_min_size(pos2(inner.left(), my), vec2(150.0, 40.0)), 6, time);
                my += 40.0 + 12.0;
                shimmer(
                    painter,
                    Rect::from_min_size(pos2(inner.left(), my), vec2(136.0, 38.0)),
                    theme::R_SM,
                    time,
                );
            }
        }
    }
    y += hero_h + section_gap;

    // ---- Category rail skeleton ----
    let tile_w: f32 = if bp == Bp::Narrow { 220.0 } else { 232.0 };
    let rail_gap = 12.0;
    let n_tiles = (((grid_w + rail_gap) / (tile_w + rail_gap)).ceil() as usize).max(1);
    if vis(y, y + 28.0 + 8.0 + 116.0) {
        let _ = paint_heading(
            painter,
            origin.x + grid_x,
            origin.y + y,
            grid_w,
            "01",
            "Browse categories",
            bp,
            76.0,
        );
        let next_r = crect(origin, grid_x + grid_w - 28.0, y, 28.0, 28.0);
        let prev_r = crect(origin, grid_x + grid_w - 28.0 - 8.0 - 28.0, y, 28.0, 28.0);
        if bp == Bp::Wide {
            shimmer(
                painter,
                Rect::from_min_size(pos2(prev_r.left() - 12.0 - 150.0, y + 9.5), vec2(150.0, 9.0)),
                3,
                time,
            );
        }
        skeleton_rail_arrow(painter, prev_r, Icon::ChevronLeft);
        skeleton_rail_arrow(painter, next_r, Icon::ChevronRight);
        let rail_y = y + 28.0 + 8.0;
        let rail_clip = painter
            .clip_rect()
            .intersect(crect(origin, grid_x, rail_y, grid_w, 116.0));
        if rail_clip.is_positive() {
            let rp = painter.with_clip_rect(rail_clip);
            for i in 0..n_tiles {
                let tx = i as f32 * (tile_w + rail_gap);
                if tx >= grid_w {
                    break;
                }
                let tile = crect(origin, grid_x + tx, rail_y, tile_w, 116.0);
                let r12 = CornerRadius::same(theme::R_CARD);
                rp.rect_filled(tile, r12, theme::SURFACE1);
                rp.rect_stroke(tile, r12, Stroke::new(1.0, theme::LINE2), StrokeKind::Inside);
                let art = Rect::from_min_size(tile.min + vec2(4.0, 4.0), vec2(81.0, 108.0));
                paint_shimmer_corners(&rp, art, CornerRadius::same(theme::R_SM), time);
                let ix = tile.left() + 95.0;
                let iw = (tile.width() - 95.0 - 10.0).max(30.0);
                let top = tile.top() + 18.0;
                shimmer(&rp, Rect::from_min_size(pos2(ix, top), vec2(44.0, 8.0)), 3, time);
                shimmer(&rp, Rect::from_min_size(pos2(ix, top + 16.0), vec2(iw, 12.0)), 4, time);
                shimmer(
                    &rp,
                    Rect::from_min_size(pos2(ix, top + 34.0), vec2((iw * 0.75).min(90.0), 12.0)),
                    4,
                    time,
                );
                shimmer(&rp, Rect::from_min_size(pos2(ix, top + 56.0), vec2(56.0, 10.0)), 3, time);
            }
        }
    }
    y += 28.0 + 8.0 + 116.0 + section_gap;

    // ---- Live streamers header + grid skeleton ----
    if vis(y, y + 36.0) {
        let (tx, _) = paint_heading(
            painter,
            origin.x + grid_x,
            origin.y + y,
            grid_w,
            "02",
            "Live streamers",
            bp,
            8.0 + 150.0 + 12.0 + 28.0,
        );
        shimmer(
            painter,
            Rect::from_min_size(pos2(tx + 12.0, origin.y + y + 9.5), vec2(150.0, 9.0)),
            3,
            time,
        );
        skeleton_rail_arrow(painter, crect(origin, grid_x + grid_w - 28.0, y, 28.0, 28.0), Icon::Refresh);
    }
    y += 28.0 + 8.0;
    let grid_h = grid_skeletons(painter, origin, viewport, grid_x, y, grid_w, bp, time);
    y + grid_h + 32.0
}

#[allow(clippy::too_many_arguments)]
fn category_skeleton(
    painter: &Painter,
    origin: Pos2,
    viewport: Rect,
    grid_x: f32,
    mast_y: f32,
    grid_w: f32,
    bp: Bp,
    info: &OpenCategory,
    time: f32,
) -> f32 {
    let vis = |y0: f32, y1: f32| y1 > viewport.min.y - 48.0 && y0 < viewport.max.y + 48.0;
    let wide = bp == Bp::Wide;
    let mast_h = if wide { 180.0 } else { 136.0 };
    if vis(mast_y, mast_y + mast_h) {
        let rect = crect(origin, grid_x, mast_y, grid_w, mast_h);
        let r14 = CornerRadius::same(theme::R_LG);
        painter.rect_filled(rect, r14, theme::SURFACE1);
        painter.rect_stroke(rect, r14, Stroke::new(1.0, theme::LINE2), StrokeKind::Inside);
        let pad = if wide { 16.0 } else { 12.0 };
        let art_size = if wide { vec2(111.0, 148.0) } else { vec2(84.0, 112.0) };
        let art = Rect::from_min_size(pos2(rect.left() + pad, rect.top() + pad), art_size);
        shimmer(painter, art, theme::R_MD, time);
        let info_x = art.right() + if wide { 18.0 } else { 14.0 };
        let info_w = (rect.right() - pad - info_x).max(120.0);
        let stack: &[(f32, f32, f32, u8)] = if wide {
            &[
                (180.0, 10.0, 8.0, 3),
                (380.0, 28.0, 8.0, 4),
                (300.0, 14.0, 12.0, 3),
                (196.0, 38.0, 0.0, theme::R_SM),
            ]
        } else {
            &[
                (140.0, 9.0, 4.0, 3),
                (260.0, 22.0, 4.0, 4),
                (220.0, 12.0, 6.0, 3),
                (168.0, 30.0, 0.0, theme::R_SM),
            ]
        };
        let total: f32 = stack.iter().map(|b| b.1 + b.2).sum::<f32>();
        let mut by = rect.center().y - total * 0.5;
        for (w, h, gap, r) in stack {
            shimmer(
                painter,
                Rect::from_min_size(pos2(info_x, by), vec2(w.min(info_w), *h)),
                *r,
                time,
            );
            by += *h + *gap;
        }
    }
    let hy = mast_y + mast_h + 16.0;
    if vis(hy, hy + 36.0) {
        let cy = origin.y + hy + 14.0;
        theme::paint_truncated_mid(
            painter,
            origin.x + grid_x,
            cy,
            &format!("Live in {}", info.name),
            theme::font_vt(if wide { 30.0 } else { 28.0 }),
            theme::TEXT_HI,
            (grid_w - 180.0).max(120.0),
        );
        shimmer(
            painter,
            Rect::from_min_size(
                pos2(
                    origin.x + grid_x + grid_w - 28.0 - 8.0 - 120.0,
                    origin.y + hy + 14.0 - 4.5,
                ),
                vec2(120.0, 9.0),
            ),
            3,
            time,
        );
        skeleton_rail_arrow(painter, crect(origin, grid_x + grid_w - 28.0, hy, 28.0, 28.0), Icon::Refresh);
    }
    let grid_top = hy + 28.0 + 8.0;
    let grid_h = grid_skeletons(painter, origin, viewport, grid_x, grid_top, grid_w, bp, time);
    grid_top + grid_h + 32.0
}

// ---------------------------------------------------------------------------
// Category view pieces
// ---------------------------------------------------------------------------

enum StatRun {
    Text(String, FontId, Color32),
    Dot,
}

fn paint_stat_runs(painter: &Painter, left: f32, right: f32, cy: f32, runs: &[StatRun]) -> f32 {
    let mut x = left;
    for run in runs {
        match run {
            StatRun::Dot => {
                x += 8.0;
                if x + 3.0 > right {
                    return right;
                }
                painter.circle_filled(pos2(x + 1.5, cy + 0.5), 1.5, theme::LINE3);
                x += 3.0 + 8.0;
            }
            StatRun::Text(text, font, color) => {
                let available = right - x;
                if available < 12.0 {
                    return right;
                }
                let g = theme::single_galley(painter, text, font.clone(), *color, available);
                let w = g.size().x;
                painter.galley(pos2(x, cy - g.size().y * 0.5), g, *color);
                x += w;
                if x >= right - 2.0 {
                    return right;
                }
            }
        }
    }
    x
}

fn draw_breadcrumb(
    ui: &mut Ui,
    painter: &Painter,
    origin: Pos2,
    top_pad: f32,
    grid_x: f32,
    grid_w: f32,
) -> HomeAction {
    let bc_cy = origin.y + top_pad + 12.0;
    let hit = crect(origin, grid_x, top_pad, 200.0, 24.0);
    let id = ui.make_persistent_id("category-breadcrumb-back");
    let resp = ui.interact(hit, id, Sense::click());
    let t = ui.ctx().animate_bool_with_time(id.with("hover"), resp.hovered(), 0.09);
    let color = theme::mix(theme::PURPLE_TEXT, theme::PURPLE_TEXT_HI, t);
    let g = theme::single_galley(painter, "ALL CATEGORIES", theme::font_silks(10.0), color, 170.0);
    let gw = g.size().x;
    let tx = hit.left() + 14.0 + 8.0;
    theme::paint_icon(
        painter,
        Icon::ArrowLeft,
        Rect::from_center_size(pos2(hit.left() + 7.0, bc_cy), Vec2::splat(14.0)),
        color,
        1.4,
    );
    painter.galley(pos2(tx, bc_cy - g.size().y * 0.5), g.clone(), color);
    if t > 0.01 {
        let uy = (bc_cy + g.size().y * 0.5 + 1.0).min(hit.bottom() - 0.5);
        painter.line_segment(
            [pos2(tx, uy), pos2(tx + gw * t, uy)],
            Stroke::new(1.0, theme::alpha(theme::PURPLE_TEXT_HI, (200.0 * t) as u8)),
        );
    }
    paint_micro_right(
        painter,
        origin.x + grid_x + grid_w,
        bc_cy,
        "LIVE STREAMS",
        theme::TEXT_LO,
        200.0,
    );
    if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
        HomeAction::BackHome
    } else {
        HomeAction::None
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_category_masthead(
    ui: &mut Ui,
    origin: Pos2,
    mast_y: f32,
    grid_x: f32,
    grid_w: f32,
    bp: Bp,
    info: &OpenCategory,
    channels: &[TopChannel],
    loading: bool,
    last_success: Option<Instant>,
    now: Instant,
    images: &mut ImageCache,
) -> (HomeAction, f32) {
    let painter = ui.painter().clone();
    let wide = bp == Bp::Wide;
    let mast_h = if wide { 180.0 } else { 136.0 };
    let rect = crect(origin, grid_x, mast_y, grid_w, mast_h);
    let r14 = CornerRadius::same(theme::R_LG);
    painter.rect_filled(rect, r14, theme::SURFACE1);
    painter.rect_stroke(rect, r14, Stroke::new(1.0, theme::LINE2), StrokeKind::Inside);

    let pad = if wide { 16.0 } else { 12.0 };
    let (art_w, art_h) = if wide { (111.0, 148.0) } else { (84.0, 112.0) };
    let art = Rect::from_min_size(pos2(rect.left() + pad, rect.top() + pad), vec2(art_w, art_h));
    let art_r = CornerRadius::same(theme::R_MD);
    painter.rect_filled(art, art_r, theme::INK0);
    let url = box_art_url(info);
    let mut drew = false;
    if !url.trim().is_empty() {
        images.request(&url, ImageKind::Category);
        if let Some(tex) = images.texture(&url) {
            theme::paint_photo_in(&painter, art, tex, theme::R_MD);
            drew = true;
        }
    }
    if !drew {
        theme::paint_box_fallback(&painter, art, &info.name, theme::R_MD);
    }
    painter.rect_stroke(art, art_r, Stroke::new(1.0, theme::LINE2), StrokeKind::Inside);

    let info_x = art.right() + if wide { 18.0 } else { 14.0 };
    let mut info_right = rect.right() - pad;
    if wide {
        let idx = format!("{:02}", info.index.clamp(1, 99));
        let dark = Color32::from_rgb(0x24, 0x1e, 0x33);
        let ig = painter.layout_no_wrap(idx, theme::font_silks_bold(44.0), dark);
        let ix = rect.right() - pad - ig.size().x;
        painter.galley(
            pos2(ix, rect.center().y - ig.size().y * 0.5),
            ig.clone(),
            dark,
        );
        info_right = ix - 24.0;
    }
    let info_w = (info_right - info_x).max(120.0);

    let eyebrow_h = if wide { 14.0 } else { 12.0 };
    let name_size = if wide { 40.0 } else { 32.0 };
    let stats_size = if wide { 22.0 } else { 19.0 };
    let gap_n = if wide { 8.0 } else { 4.0 };
    let gap_s = if wide { 8.0 } else { 4.0 };
    let gap_b = if wide { 12.0 } else { 6.0 };
    let btn_h = if wide { 38.0 } else { 30.0 };
    let btn_w = if wide { 196.0 } else { 168.0 };

    let name = stream_title(&info.name).unwrap_or_else(|| "Untitled category".to_string());
    let name_g = theme::single_galley(&painter, &name, theme::font_vt(name_size), theme::TEXT_HI, info_w);
    let name_h = name_g.size().y;
    let stats_h = theme::text_size(&painter, "Ag", theme::font_vt(stats_size)).y;
    let total = eyebrow_h + gap_n + name_h + gap_s + stats_h + gap_b + btn_h;
    let mut y = if total <= rect.height() - pad * 2.0 + 0.5 {
        rect.center().y - total * 0.5
    } else {
        rect.top() + pad
    };

    // Eyebrow: live dot + LIVE NOW / CATEGORY.
    let eb_size = if wide { 10.0 } else { 9.0 };
    let eb_cy = y + eyebrow_h * 0.5;
    painter.circle_filled(pos2(info_x + 3.0, eb_cy), 2.5, theme::LIVE);
    let eb_font = theme::font_silks(eb_size);
    let live_g = painter.layout_no_wrap("LIVE NOW".to_string(), eb_font.clone(), theme::CREAM);
    let mut ex = info_x + 10.0;
    painter.galley(pos2(ex, eb_cy - live_g.size().y * 0.5), live_g.clone(), theme::CREAM);
    ex += live_g.size().x + 8.0;
    let slash_g = painter.layout_no_wrap("/".to_string(), eb_font.clone(), theme::LINE3);
    painter.galley(pos2(ex, eb_cy - slash_g.size().y * 0.5), slash_g.clone(), theme::LINE3);
    ex += slash_g.size().x + 8.0;
    if ex + 24.0 < info_right {
        theme::paint_truncated_mid(
            &painter,
            ex,
            eb_cy,
            "CATEGORY",
            eb_font,
            theme::TEXT_LO,
            info_right - ex,
        );
    }
    y += eyebrow_h + gap_n;

    // Name.
    let ng_h = name_g.size().y;
    painter.galley(pos2(info_x, y), name_g, theme::TEXT_HI);
    y += ng_h + gap_s;

    // Stats.
    let n = channels.len();
    let total_viewers: u64 = channels.iter().map(|c| c.viewers_count).sum();
    let stat_font = theme::font_vt(stats_size);
    let mut runs: Vec<StatRun> = vec![
        StatRun::Text(format_count(total_viewers), stat_font.clone(), theme::TEXT_HI),
        StatRun::Text(" watching".to_string(), stat_font.clone(), theme::TEXT_MID),
        StatRun::Dot,
        StatRun::Text(
            format!("{n} live channels shown"),
            stat_font.clone(),
            theme::TEXT_MID,
        ),
    ];
    let tail = if loading {
        Some(("UPDATING…".to_string(), theme::AMBER))
    } else {
        ago_of(last_success, now).map(|a| (format!("UPDATED {a} AGO"), theme::TEXT_LO))
    };
    if let Some((text, color)) = tail {
        runs.push(StatRun::Dot);
        runs.push(StatRun::Text(text, theme::font_silks(9.0), color));
    }
    let stat_cy = y + stats_h * 0.5;
    paint_stat_runs(&painter, info_x, info_right, stat_cy, &runs);
    y += stats_h + gap_b;

    // Primary CTA.
    let btn_rect = Rect::from_min_size(pos2(info_x, y), vec2(btn_w, btn_h));
    let enabled = !channels.is_empty() && !loading;
    let btn = theme::Btn::primary("WATCH TOP STREAM")
        .icon(Icon::Play)
        .height(btn_h)
        .min_width(btn_w)
        .font_size(11.0)
        .pad_x(if wide { 14.0 } else { 10.0 });
    let resp = button_enabled_at(ui, btn_rect, btn, enabled);
    let resp = if enabled {
        resp
    } else {
        theme::tip(resp, "Waiting for live channels")
    };
    let action = if resp.clicked() && enabled {
        HomeAction::WatchTop
    } else {
        HomeAction::None
    };
    (action, mast_h)
}

// ---------------------------------------------------------------------------
// HomeUi route renderers
// ---------------------------------------------------------------------------

impl HomeUi {
    /// Home directory route (single vertical scroll area; virtualized grid).
    pub fn home(&mut self, ui: &mut Ui, data: HomeData<'_>, images: &mut ImageCache) -> HomeAction {
        let bp = Bp::of(ui.available_width());
        let mut area = ScrollArea::vertical()
            .id_salt("home-route-scroll")
            .auto_shrink([false, false])
            .scroll_bar_visibility(ScrollBarVisibility::AlwaysVisible);
        if self.restore_home_scroll {
            area = area.vertical_scroll_offset(self.home_scroll);
            self.restore_home_scroll = false;
        }
        self.skeleton_visible = false;
        let state = &mut *self;
        let channels = data.channels;
        let categories = data.categories;
        let loading = data.loading;
        let error = data.error;
        let last_success = data.last_success;
        let now = data.now;
        let debug_time = data.debug_time;

        let out = area.show_viewport(ui, |ui, viewport| -> HomeAction {
            let origin = ui.max_rect().min;
            let content_w = ui.max_rect().width();
            let side = bp.side_margin();
            let grid_x = side;
            let grid_w = (content_w - side - (side - SCROLLBAR_LANE)).max(200.0);
            let top_pad = match bp {
                Bp::Wide => 20.0,
                Bp::Compact => 16.0,
                Bp::Narrow => 12.0,
            };
            let section_gap = if bp == Bp::Wide { 24.0 } else { 16.0 };
            let painter = ui.painter().clone();
            let vis = |y0: f32, y1: f32| y1 > viewport.min.y - 32.0 && y0 < viewport.max.y + 32.0;

            // ---- Initial loading skeleton ----
            if channels.is_empty() && loading {
                let total = home_skeleton(&painter, origin, viewport, grid_x, grid_w, top_pad, bp, debug_time);
                state.skeleton_visible = true;
                ui.expand_to_include_rect(Rect::from_min_size(origin, vec2(content_w, total)));
                return HomeAction::None;
            }

            // ---- Initial error ----
            if channels.is_empty() {
                if let Some(err) = error {
                    let panel = MessagePanel {
                        icon: PanelIcon::Antenna,
                        title: "Signal lost.".to_string(),
                        title_size: 32.0,
                        body: "Can't reach the Twitch directory right now.",
                        raw: Some(err.to_string()),
                        primary: PanelButton {
                            label: "TRY AGAIN",
                            width: 128.0,
                            action: HomeAction::RefreshHome,
                            ghost: false,
                        },
                        secondary: None,
                    };
                    let (action, end_y, _) =
                        draw_message_panel(ui, origin, viewport, grid_x, top_pad + 140.0, grid_w, panel);
                    let total = (end_y + 40.0).max(viewport.height());
                    ui.expand_to_include_rect(Rect::from_min_size(origin, vec2(content_w, total)));
                    return action;
                }
                // ---- Empty directory ----
                let panel = MessagePanel {
                    icon: PanelIcon::Tuner,
                    title: "The studio is quiet.".to_string(),
                    title_size: 32.0,
                    body: "No live channels on the dial right now. Try refreshing in a minute.",
                    raw: None,
                    primary: PanelButton {
                        label: "REFRESH",
                        width: 128.0,
                        action: HomeAction::RefreshHome,
                        ghost: false,
                    },
                    secondary: None,
                };
                let (action, end_y, _) =
                    draw_message_panel(ui, origin, viewport, grid_x, top_pad + 140.0, grid_w, panel);
                let total = (end_y + 40.0).max(viewport.height());
                ui.expand_to_include_rect(Rect::from_min_size(origin, vec2(content_w, total)));
                return action;
            }

            // ---- Content ----
            let mut action = HomeAction::None;
            let hero = &channels[0];
            let up_next: Vec<&TopChannel> = channels.iter().skip(1).take(2).collect();
            let hero_h = hero_panel_height(&painter, grid_w, bp, hero);
            if vis(top_pad, top_pad + hero_h) {
                let a = draw_hero_real(
                    ui,
                    crect(origin, grid_x, top_pad, grid_w, hero_h),
                    hero,
                    &up_next,
                    bp,
                    "home",
                    images,
                );
                if !a.is_none() {
                    action = a;
                }
            }
            let mut y = top_pad + hero_h + section_gap;

            // Category rail.
            if !categories.is_empty() {
                if vis(y, y + 28.0 + 8.0 + 116.0) {
                    let (a, _) = draw_category_rail(
                        ui,
                        origin,
                        grid_x,
                        y,
                        grid_w,
                        bp,
                        categories,
                        images,
                        state,
                    );
                    if !a.is_none() {
                        action = a;
                    }
                }
                y += 28.0 + 8.0 + 116.0 + section_gap;
            }

            // Live streamers header.
            let ago = ago_of(last_success, now);
            let bg_failed = error.is_some() && !loading && last_success.is_some();
            let n = channels.len();
            let micro = if loading {
                if bp == Bp::Wide {
                    format!("{n} CHANNELS · UPDATING…")
                } else {
                    format!("{n} LIVE · UPDATING…")
                }
            } else if bg_failed {
                if bp == Bp::Wide {
                    format!(
                        "REFRESH FAILED · SHOWING {} AGO",
                        ago.clone().unwrap_or_else(|| "A MOMENT".to_string())
                    )
                } else {
                    format!(
                        "REFRESH FAILED · {} AGO",
                        ago.clone().unwrap_or_else(|| "A MOMENT".to_string())
                    )
                }
            } else {
                match (&ago, bp) {
                    (Some(a), Bp::Wide) => format!("{n} CHANNELS LIVE · UPDATED {a} AGO"),
                    (Some(a), _) => format!("{n} LIVE · {a} AGO"),
                    (None, Bp::Wide) => format!("{n} CHANNELS LIVE"),
                    (None, _) => format!("{n} LIVE"),
                }
            };
            let micro_color = if bg_failed && !loading {
                theme::AMBER
            } else {
                theme::TEXT_LO
            };
            let micro_w = theme::text_width(&painter, &micro, theme::font_silks(9.0));
            let header_y = y;
            if vis(header_y, header_y + 28.0) {
                let refresh_rect = crect(origin, grid_x + grid_w - 28.0, header_y, 28.0, 28.0);
                let rid = ui.make_persistent_id(("home-refresh", bp_tag(bp)));
                let rresp = boxed_icon_button(
                    ui,
                    refresh_rect,
                    rid,
                    Icon::Refresh,
                    16.0,
                    !loading,
                    bg_failed && !loading,
                );
                let rresp = theme::tip(rresp, "REFRESH DIRECTORY");
                if rresp.clicked() && !loading && action.is_none() {
                    action = HomeAction::RefreshHome;
                }
                let reserve = 8.0 + micro_w + 12.0 + 28.0 + 8.0;
                let (mut mx, cy) = paint_heading(
                    &painter,
                    origin.x + grid_x,
                    origin.y + header_y,
                    grid_w,
                    "02",
                    "Live streamers",
                    bp,
                    reserve,
                );
                mx += 12.0;
                let avail = (origin.x + grid_x + grid_w - 28.0 - 8.0) - mx;
                if avail >= 24.0 {
                    theme::paint_truncated_mid(
                        &painter,
                        mx,
                        cy,
                        &micro,
                        theme::font_silks(9.0),
                        micro_color,
                        avail,
                    );
                }
            }
            y += 28.0 + 8.0;
            let grid_top = y;

            // Virtualized streamer grid.
            let skip = if bp == Bp::Wide {
                3.min(channels.len())
            } else {
                1.min(channels.len())
            };
            let grid_channels = channels.get(skip..).unwrap_or(&[]);
            let rank_base = skip + 1;
            let gm = grid_metrics(grid_w, bp);
            let grid_h = grid_height(grid_channels.len(), &gm);
            if !grid_channels.is_empty() && vis(grid_top, grid_top + grid_h) {
                let a = draw_grid(
                    ui,
                    origin,
                    grid_x,
                    grid_top,
                    grid_w,
                    grid_channels,
                    rank_base,
                    "home",
                    bp,
                    viewport,
                    images,
                );
                if !a.is_none() {
                    action = a;
                }
            }

            // Footer.
            let footer_line_y = grid_top + grid_h + 28.0 + 24.0;
            if vis(footer_line_y, footer_line_y + 1.0 + 52.0) {
                paint_footer(
                    &painter,
                    origin.x + grid_x,
                    origin.y + footer_line_y,
                    grid_w,
                    bp,
                    Some((channels.len(), categories.len(), ago)),
                );
            }
            let total_h = footer_line_y + 1.0 + 52.0 + 24.0;
            ui.expand_to_include_rect(Rect::from_min_size(origin, vec2(content_w, total_h)));
            action
        });
        state.home_scroll = out.state.clamped_offset().y;
        out.inner
    }

    /// Category route: breadcrumb + masthead + filtered streamer grid.
    pub fn category(&mut self, ui: &mut Ui, data: CategoryData<'_>, images: &mut ImageCache) -> HomeAction {
        let key = data.info.key().to_string();
        if self.cat_key.as_deref() != Some(key.as_str()) {
            self.cat_key = Some(key.clone());
            self.cat_scroll = 0.0;
            self.cat_restore = true;
        }
        let bp = Bp::of(ui.available_width());
        let mut area = ScrollArea::vertical()
            .id_salt(("category-route-scroll", bp_tag(bp)))
            .auto_shrink([false, false])
            .scroll_bar_visibility(ScrollBarVisibility::AlwaysVisible);
        if self.cat_restore {
            area = area.vertical_scroll_offset(self.cat_scroll);
            self.cat_restore = false;
        }
        self.skeleton_visible = false;
        let state = &mut *self;
        let info = data.info;
        let channels = data.channels;
        let loading = data.loading;
        let error = data.error;
        let last_success = data.last_success;
        let now = data.now;
        let debug_time = data.debug_time;
        let categories_count = data.categories_count;
        let route_tag = format!("cat:{}", info.key());

        let out = area.show_viewport(ui, |ui, viewport| -> HomeAction {
            let origin = ui.max_rect().min;
            let content_w = ui.max_rect().width();
            let side = bp.side_margin();
            let grid_x = side;
            let grid_w = (content_w - side - (side - SCROLLBAR_LANE)).max(200.0);
            let top_pad = match bp {
                Bp::Wide => 12.0,
                Bp::Compact => 16.0,
                Bp::Narrow => 12.0,
            };
            let painter = ui.painter().clone();
            let vis = |y0: f32, y1: f32| y1 > viewport.min.y - 32.0 && y0 < viewport.max.y + 32.0;
            let mut action = HomeAction::None;

            // Breadcrumb row.
            if vis(top_pad, top_pad + 24.0) {
                let a = draw_breadcrumb(ui, &painter, origin, top_pad, grid_x, grid_w);
                if !a.is_none() {
                    action = a;
                }
            }
            let mast_y = top_pad + 24.0 + 12.0;

            // ---- Initial loading skeleton ----
            if channels.is_empty() && loading {
                let total = category_skeleton(
                    &painter, origin, viewport, grid_x, mast_y, grid_w, bp, info, debug_time,
                );
                state.skeleton_visible = true;
                ui.expand_to_include_rect(Rect::from_min_size(origin, vec2(content_w, total)));
                return action;
            }

            // ---- Error / empty ----
            if channels.is_empty() {
                let panel_y = mast_y;
                let (panel, is_error) = match error {
                    Some(err) => (
                        MessagePanel {
                            icon: PanelIcon::Antenna,
                            title: format!(
                                "Couldn't load {}.",
                                stream_title(&info.name).unwrap_or_else(|| "this category".to_string())
                            ),
                            title_size: 30.0,
                            body: "",
                            raw: Some(err.to_string()),
                            primary: PanelButton {
                                label: "TRY AGAIN",
                                width: 128.0,
                                action: HomeAction::RefreshCategory,
                                ghost: false,
                            },
                            secondary: Some(PanelButton {
                                label: "ALL CATEGORIES",
                                width: 136.0,
                                action: HomeAction::BackHome,
                                ghost: true,
                            }),
                        },
                        true,
                    ),
                    None => (
                        MessagePanel {
                            icon: PanelIcon::Tuner,
                            title: format!(
                                "Nobody is live in {} right now.",
                                stream_title(&info.name).unwrap_or_else(|| "this category".to_string())
                            ),
                            title_size: 30.0,
                            body: "Pick another category or check back in a few minutes.",
                            raw: None,
                            primary: PanelButton {
                                label: "BROWSE CATEGORIES",
                                width: 210.0,
                                action: HomeAction::BrowseCategories,
                                ghost: false,
                            },
                            secondary: Some(PanelButton {
                                label: "REFRESH",
                                width: 108.0,
                                action: HomeAction::RefreshCategory,
                                ghost: false,
                            }),
                        },
                        false,
                    ),
                };
                let _ = is_error;
                let (a, end_y, _) =
                    draw_message_panel(ui, origin, viewport, grid_x, panel_y, grid_w, panel);
                if !a.is_none() {
                    action = a;
                }
                let total = (end_y + 40.0).max(viewport.height());
                ui.expand_to_include_rect(Rect::from_min_size(origin, vec2(content_w, total)));
                return action;
            }

            // ---- Content: masthead ----
            let mast_h = if bp == Bp::Wide { 180.0 } else { 136.0 };
            if vis(mast_y, mast_y + mast_h) {
                let (a, _) = draw_category_masthead(
                    ui,
                    origin,
                    mast_y,
                    grid_x,
                    grid_w,
                    bp,
                    info,
                    channels,
                    loading,
                    last_success,
                    now,
                    images,
                );
                if !a.is_none() {
                    action = a;
                }
            }
            let header_y = mast_y + mast_h + 16.0;
            let ago = ago_of(last_success, now);
            let bg_failed = error.is_some() && !loading && last_success.is_some();
            let n = channels.len();
            let micro = if loading {
                format!("{n} SHOWN · UPDATING…")
            } else if bg_failed {
                format!(
                    "REFRESH FAILED · SHOWING {} AGO",
                    ago.clone().unwrap_or_else(|| "A MOMENT".to_string())
                )
            } else {
                match (&ago, bp) {
                    (Some(a), Bp::Compact | Bp::Narrow) => format!("{n} SHOWN · {a} AGO"),
                    (Some(a), Bp::Wide) => format!("{n} SHOWN · UPDATED {a} AGO"),
                    (None, _) => format!("{n} SHOWN"),
                }
            };
            let micro_color = if bg_failed && !loading {
                theme::AMBER
            } else {
                theme::TEXT_LO
            };
            let micro_w = theme::text_width(&painter, &micro, theme::font_silks(9.0));
            if vis(header_y, header_y + 28.0) {
                let cy = origin.y + header_y + 14.0;
                let refresh_rect = crect(origin, grid_x + grid_w - 28.0, header_y, 28.0, 28.0);
                let rid = ui.make_persistent_id(("cat-refresh", &route_tag));
                let rresp = boxed_icon_button(
                    ui,
                    refresh_rect,
                    rid,
                    Icon::Refresh,
                    16.0,
                    !loading,
                    bg_failed && !loading,
                );
                let rresp = theme::tip(rresp, "REFRESH CATEGORY");
                if rresp.clicked() && !loading && action.is_none() {
                    action = HomeAction::RefreshCategory;
                }
                let mic_right = refresh_rect.left() - 12.0;
                let mic_left = mic_right - micro_w;
                if mic_left > origin.x + grid_x + 60.0 {
                    theme::paint_truncated_right(
                        &painter,
                        mic_right,
                        cy,
                        &micro,
                        theme::font_silks(9.0),
                        micro_color,
                        micro_w + 4.0,
                    );
                }
                let title = format!("Live in {}", info.name);
                let max_w = (mic_left - 12.0 - (origin.x + grid_x)).max(120.0);
                theme::paint_truncated_mid(
                    &painter,
                    origin.x + grid_x,
                    cy,
                    &title,
                    theme::font_vt(if bp == Bp::Wide { 30.0 } else { 28.0 }),
                    theme::TEXT_HI,
                    max_w,
                );
            }
            let grid_top = header_y + 28.0 + 8.0;
            let gm = grid_metrics(grid_w, bp);
            let grid_h = grid_height(channels.len(), &gm);
            if vis(grid_top, grid_top + grid_h) {
                let a = draw_grid(
                    ui,
                    origin,
                    grid_x,
                    grid_top,
                    grid_w,
                    channels,
                    1,
                    &route_tag,
                    bp,
                    viewport,
                    images,
                );
                if !a.is_none() {
                    action = a;
                }
            }

            let footer_line_y = grid_top + grid_h + 28.0 + 24.0;
            if vis(footer_line_y, footer_line_y + 1.0 + 52.0) {
                paint_footer(
                    &painter,
                    origin.x + grid_x,
                    origin.y + footer_line_y,
                    grid_w,
                    bp,
                    Some((channels.len(), categories_count, ago)),
                );
            }
            let total_h = footer_line_y + 1.0 + 52.0 + 24.0;
            ui.expand_to_include_rect(Rect::from_min_size(origin, vec2(content_w, total_h)));
            action
        });
        state.cat_scroll = out.state.clamped_offset().y;
        out.inner
    }
}

