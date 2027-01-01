//! LURKR design system — "MIDNIGHT MASTER CONTROL".
//!
//! A late-night broadcast control room crossed with an editorial TV guide.
//! Flat ink surfaces, 1 px hairlines, a single violet accent and a two-voice
//! type pairing: Silkscreen for short uppercase chrome labels, VT323 for
//! everything a person reads (titles, names, counts, prose, chat).
//!
//! Every control, icon and surface in the app is painted from this module with
//! egui primitives — no default egui widget chrome leaks into the product.

use egui::epaint::Shadow;
use egui::text::{LayoutJob, TextFormat, TextWrapping};
use egui::{
    Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Galley, Painter, Pos2,
    Rect, Response, RichText, Sense, Shape, Stroke, StrokeKind, TextStyle, TextureHandle, Ui, Vec2,
    Visuals, pos2, vec2,
};
use std::sync::Arc;

// ---------------------------------------------------------------------------
// Palette — exact roles (see spec §2.2)
// ---------------------------------------------------------------------------

/// Deepest video-well ink: native stage recess, input interiors, fullscreen.
pub const INK0: Color32 = Color32::from_rgb(0x07, 0x06, 0x0b);
/// App canvas and topbar.
pub const INK1: Color32 = Color32::from_rgb(0x0b, 0x0a, 0x10);
/// Chat rail background.
pub const CHAT0: Color32 = Color32::from_rgb(0x0d, 0x0b, 0x13);
/// Player deck bezel.
pub const DECK0: Color32 = Color32::from_rgb(0x0e, 0x0c, 0x15);
/// Controls pod.
pub const POD0: Color32 = Color32::from_rgb(0x17, 0x13, 0x1f);
/// Level 1 surfaces: hero panel, cards, tiles, masthead.
pub const SURFACE1: Color32 = Color32::from_rgb(0x14, 0x11, 0x1d);
/// Level 2 surfaces: hovered cards, secondary buttons, pod controls, menus.
pub const SURFACE2: Color32 = Color32::from_rgb(0x1b, 0x17, 0x28);
/// Level 3 surfaces: tooltips, pressed, raised rows, fallbacks.
pub const SURFACE3: Color32 = Color32::from_rgb(0x27, 0x21, 0x38);
/// Connecting / paused / error / ad-break stage background.
pub const SLATE: Color32 = Color32::from_rgb(0x08, 0x06, 0x0d);

pub const LINE1: Color32 = Color32::from_rgb(0x24, 0x1e, 0x33);
pub const LINE2: Color32 = Color32::from_rgb(0x33, 0x2b, 0x47);
pub const LINE3: Color32 = Color32::from_rgb(0x5a, 0x4a, 0x7e);
pub const VIOLET: Color32 = Color32::from_rgb(0x91, 0x46, 0xff);
pub const FOCUS: Color32 = Color32::from_rgb(0xc6, 0xa6, 0xff);

pub const TEXT_HI: Color32 = Color32::from_rgb(0xf4, 0xf0, 0xfa);
pub const TEXT_MID: Color32 = Color32::from_rgb(0xc6, 0xbe, 0xd9);
pub const TEXT_LO: Color32 = Color32::from_rgb(0x94, 0x8b, 0xaa);
pub const TEXT_OFF: Color32 = Color32::from_rgb(0x6b, 0x62, 0x80);
/// Editorial accent: eyebrows, category indices, wordmark glyph, slate titles.
pub const CREAM: Color32 = Color32::from_rgb(0xf0, 0xe5, 0xcf);
pub const PURPLE: Color32 = Color32::from_rgb(0x91, 0x46, 0xff);
pub const PURPLE_TEXT: Color32 = Color32::from_rgb(0xb8, 0x94, 0xff);
pub const PURPLE_TEXT_HI: Color32 = Color32::from_rgb(0xd5, 0xc0, 0xff);
pub const ACCENT: Color32 = Color32::from_rgb(0x7b, 0x33, 0xf2);
pub const ACCENT_HI: Color32 = Color32::from_rgb(0x91, 0x46, 0xff);
pub const ACCENT_PRESS: Color32 = Color32::from_rgb(0x64, 0x23, 0xcc);
pub const ACCENT_PRESS_BORDER: Color32 = Color32::from_rgb(0x2e, 0x1f, 0x4f);
pub const PURPLE_SOFT: Color32 = Color32::from_rgb(0x2a, 0x1b, 0x47);
pub const PURPLE_SOFT_HI: Color32 = Color32::from_rgb(0x35, 0x23, 0x5c);

pub const LIVE: Color32 = Color32::from_rgb(0xff, 0x3b, 0x5c);
pub const LIVE_INK: Color32 = Color32::from_rgb(0x1a, 0x05, 0x09);
pub const LIVE_SOFT: Color32 = Color32::from_rgb(0x2a, 0x0f, 0x18);
pub const LIVE_SOFT_HI: Color32 = Color32::from_rgb(0x35, 0x13, 0x1e);
pub const LIVE_BORDER: Color32 = Color32::from_rgb(0x5a, 0x20, 0x30);
pub const LIVE_BORDER_HI: Color32 = Color32::from_rgb(0x7a, 0x2b, 0x40);
pub const LIVE_TEXT: Color32 = Color32::from_rgb(0xff, 0x8f, 0xa3);
pub const LIVE_PALE: Color32 = Color32::from_rgb(0xff, 0xd1, 0xda);
pub const MINT: Color32 = Color32::from_rgb(0x3d, 0xf5, 0xb0);
pub const MINT_SOFT: Color32 = Color32::from_rgb(0x0f, 0x2e, 0x25);
pub const AMBER: Color32 = Color32::from_rgb(0xff, 0xc2, 0x4b);
pub const AMBER_SOFT: Color32 = Color32::from_rgb(0x33, 0x26, 0x0f);
pub const AMBER_INK: Color32 = Color32::from_rgb(0x1a, 0x12, 0x03);
pub const CHAT_BODY: Color32 = Color32::from_rgb(0xe9, 0xe4, 0xf4);
pub const SHADOW: Color32 = Color32::from_rgb(0x05, 0x04, 0x08);
pub const SCROLL_THUMB: Color32 = Color32::from_rgb(0x3a, 0x32, 0x50);
pub const SCROLL_THUMB_HI: Color32 = Color32::from_rgb(0x5a, 0x4a, 0x7e);

/// Legacy names kept as aliases so peripheral modules can migrate gradually.
pub const BG: Color32 = INK1;
pub const BG_GRID: Color32 = LINE1;
pub const PANEL: Color32 = INK1;
pub const PANEL_ALT: Color32 = SURFACE2;
pub const PANEL_DEEP: Color32 = INK0;
pub const BORDER: Color32 = LINE2;
pub const BORDER_BRIGHT: Color32 = LINE3;
pub const TEXT: Color32 = TEXT_HI;
pub const TEXT_SOFT: Color32 = TEXT_MID;
pub const TEXT_MUTED: Color32 = TEXT_LO;
pub const TEXT_DIM: Color32 = TEXT_OFF;
pub const PURPLE_DARK: Color32 = ACCENT;
pub const PURPLE_GLOW: Color32 = PURPLE_TEXT;
pub const RED: Color32 = LIVE;
pub const HAIRLINE: Color32 = LINE1;

// Radii (u8 px).
pub const R_XS: u8 = 4;
pub const R_SM: u8 = 8;
pub const R_MD: u8 = 10;
pub const R_CARD: u8 = 12;
pub const R_LG: u8 = 14;
pub const R_PILL: u8 = 255;

/// Fully rounded pill corner radius.
pub fn pill_radius() -> CornerRadius {
    CornerRadius::same(R_PILL)
}

// ---------------------------------------------------------------------------
// Responsive breakpoints (logical points)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bp {
    /// ≥ 1280 logical px.
    Wide,
    /// 960–1279 logical px.
    Compact,
    /// < 960 logical px.
    Narrow,
}

impl Bp {
    pub fn of(width: f32) -> Self {
        if width >= 1280.0 {
            Self::Wide
        } else if width >= 960.0 {
            Self::Compact
        } else {
            Self::Narrow
        }
    }

    pub fn side_margin(self) -> f32 {
        match self {
            Self::Wide => 24.0,
            Self::Compact => 16.0,
            Self::Narrow => 12.0,
        }
    }

    pub fn topbar_height(self) -> f32 {
        match self {
            Self::Wide => 56.0,
            Self::Compact => 52.0,
            Self::Narrow => 48.0,
        }
    }
}

// ---------------------------------------------------------------------------
// Typography
// ---------------------------------------------------------------------------

pub const SILKS: &str = "silks";
pub const SILKS_BOLD: &str = "silks-bold";
pub const VT: &str = "vt";

/// Legacy names.
pub const UI_FONT: &str = SILKS;
pub const UI_BOLD_FONT: &str = SILKS_BOLD;
pub const BODY_FONT: &str = VT;

pub fn silks_family() -> FontFamily {
    FontFamily::Name("silks".into())
}

pub fn silks_bold_family() -> FontFamily {
    FontFamily::Name("silks-bold".into())
}

pub fn vt_family() -> FontFamily {
    FontFamily::Name("vt".into())
}

/// Legacy aliases.
pub fn pixel_family() -> FontFamily {
    silks_family()
}
pub fn pixel_bold_family() -> FontFamily {
    silks_bold_family()
}
pub fn body_family() -> FontFamily {
    vt_family()
}
pub fn chat_family() -> FontFamily {
    vt_family()
}

pub fn font_silks(size: f32) -> FontId {
    FontId::new(size, silks_family())
}
pub fn font_silks_bold(size: f32) -> FontId {
    FontId::new(size, silks_bold_family())
}
pub fn font_vt(size: f32) -> FontId {
    FontId::new(size, vt_family())
}
pub fn font_pixel(size: f32) -> FontId {
    font_silks(size)
}
pub fn font_bold(size: f32) -> FontId {
    font_silks_bold(size)
}
pub fn font_body(size: f32) -> FontId {
    font_vt(size)
}

/// Silkscreen Regular (chrome labels: eyebrows, pills, micro metadata, tabs).
pub fn silks(size: f32, color: Color32, value: impl Into<String>) -> RichText {
    RichText::new(value.into())
        .size(size)
        .color(color)
        .family(silks_family())
}

/// Silkscreen Bold (wordmark, LIVE pills, primary buttons, active tabs).
pub fn silks_bold(size: f32, color: Color32, value: impl Into<String>) -> RichText {
    RichText::new(value.into())
        .size(size)
        .color(color)
        .family(silks_bold_family())
}

/// VT323 (titles, names, counts, prose, chat).
pub fn vt(size: f32, color: Color32, value: impl Into<String>) -> RichText {
    RichText::new(value.into())
        .size(size)
        .color(color)
        .family(vt_family())
}

/// Legacy aliases.
pub fn label(size: f32, color: Color32, value: impl Into<String>) -> RichText {
    silks(size, color, value)
}
pub fn pixel(size: f32, color: Color32, value: impl Into<String>) -> RichText {
    silks(size, color, value)
}
pub fn bold(size: f32, color: Color32, value: impl Into<String>) -> RichText {
    silks_bold(size, color, value)
}
pub fn body(size: f32, color: Color32, value: impl Into<String>) -> RichText {
    vt(size, color, value)
}
pub fn chat_text(size: f32, color: Color32, value: impl Into<String>) -> RichText {
    RichText::new(value.into())
        .size(size)
        .color(color)
        .family(vt_family())
}

fn load_fonts() -> FontDefinitions {
    let mut fonts = FontDefinitions::default();

    fonts.font_data.insert(
        SILKS.to_owned(),
        Arc::new(FontData::from_static(include_bytes!(
            "../assets/fonts/Silkscreen-Regular.ttf"
        ))),
    );
    fonts.font_data.insert(
        SILKS_BOLD.to_owned(),
        Arc::new(FontData::from_static(include_bytes!(
            "../assets/fonts/Silkscreen-Bold.ttf"
        ))),
    );
    fonts.font_data.insert(
        VT.to_owned(),
        Arc::new(FontData::from_static(include_bytes!(
            "../assets/fonts/VT323-Regular.ttf"
        ))),
    );

    // Explicit families with the default glyph fallbacks appended so missing
    // punctuation (e.g. the real ellipsis) resolves cleanly.
    let defaults: Vec<String> = fonts
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    let with_defaults = |head: &[&str]| -> Vec<String> {
        let mut list: Vec<String> = head.iter().map(|name| (*name).to_owned()).collect();
        for font in &defaults {
            if !list.contains(font) {
                list.push(font.clone());
            }
        }
        list
    };

    fonts
        .families
        .insert(silks_family(), with_defaults(&[SILKS, VT]));
    fonts
        .families
        .insert(silks_bold_family(), with_defaults(&[SILKS_BOLD, SILKS, VT]));
    fonts.families.insert(vt_family(), with_defaults(&[VT, SILKS]));

    fonts.families.insert(
        FontFamily::Proportional,
        with_defaults(&[VT, SILKS]),
    );
    fonts
        .families
        .insert(FontFamily::Monospace, with_defaults(&[VT, SILKS]));
    fonts
}

// ---------------------------------------------------------------------------
// Colour utilities
// ---------------------------------------------------------------------------

pub fn alpha(color: Color32, a: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), a)
}

pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let lerp = |x: u8, y: u8| -> u8 { (x as f32 + (y as f32 - x as f32) * t).round() as u8 };
    Color32::from_rgba_unmultiplied(
        lerp(a.r(), b.r()),
        lerp(a.g(), b.g()),
        lerp(a.b(), b.b()),
        lerp(a.a(), b.a()),
    )
}

pub fn parse_color(value: &str) -> Option<Color32> {
    let value = value.trim().trim_start_matches('#');
    if value.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&value[0..2], 16).ok()?;
    let g = u8::from_str_radix(&value[2..4], 16).ok()?;
    let b = u8::from_str_radix(&value[4..6], 16).ok()?;
    Some(Color32::from_rgb(r, g, b))
}

// ---------------------------------------------------------------------------
// egui style
// ---------------------------------------------------------------------------

pub fn apply(ctx: &egui::Context) {
    ctx.set_fonts(load_fonts());
    ctx.set_theme(egui::ThemePreference::Dark);

    let mut visuals = Visuals::dark();
    visuals.panel_fill = INK1;
    visuals.window_fill = SURFACE2;
    visuals.extreme_bg_color = INK0;
    visuals.faint_bg_color = SURFACE1;
    visuals.override_text_color = Some(TEXT_HI);
    visuals.hyperlink_color = PURPLE_TEXT;
    visuals.window_corner_radius = CornerRadius::same(R_MD);
    visuals.menu_corner_radius = CornerRadius::same(R_SM);
    visuals.window_stroke = Stroke::new(1.0, LINE3);
    visuals.window_shadow = Shadow::NONE;
    visuals.popup_shadow = Shadow::NONE;
    visuals.selection.bg_fill = PURPLE_SOFT;
    visuals.selection.stroke = Stroke::new(1.0, TEXT_HI);
    visuals.widgets.noninteractive.bg_fill = SURFACE1;
    visuals.widgets.noninteractive.weak_bg_fill = SURFACE1;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, LINE2);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, TEXT_MID);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(R_SM);
    // Inactive fills double as the scrollbar handle colours (rest/hover/active).
    visuals.widgets.inactive.bg_fill = SCROLL_THUMB;
    visuals.widgets.inactive.weak_bg_fill = SURFACE2;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, LINE2);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, TEXT_MID);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(R_SM);
    visuals.widgets.hovered.bg_fill = SCROLL_THUMB_HI;
    visuals.widgets.hovered.weak_bg_fill = SURFACE2;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, LINE3);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, Color32::WHITE);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(R_SM);
    visuals.widgets.active.bg_fill = LINE3;
    visuals.widgets.active.weak_bg_fill = PURPLE_SOFT;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0, VIOLET);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0, Color32::WHITE);
    visuals.widgets.active.corner_radius = CornerRadius::same(R_SM);
    visuals.widgets.open = visuals.widgets.active;

    let mut style = (*ctx.style_of(egui::Theme::Dark)).clone();
    style.visuals = visuals;
    style.spacing.item_spacing = vec2(8.0, 8.0);
    style.spacing.button_padding = vec2(10.0, 6.0);
    style.spacing.interact_size = vec2(32.0, 32.0);
    style.spacing.slider_width = 80.0;
    style.spacing.scroll.bar_width = 6.0;
    style.spacing.scroll.bar_inner_margin = 0.0;
    style.spacing.scroll.bar_outer_margin = 0.0;
    style.spacing.scroll.floating = false;
    style.interaction.tooltip_delay = 0.12;
    style.animation_time = 0.09;
    style.text_styles = [
        (TextStyle::Heading, font_vt(32.0)),
        (TextStyle::Body, font_vt(20.0)),
        (TextStyle::Button, font_silks(10.0)),
        (TextStyle::Small, font_silks(9.0)),
        (TextStyle::Monospace, font_vt(20.0)),
    ]
    .into();

    ctx.set_style_of(egui::Theme::Dark, style.clone());
    ctx.set_style_of(egui::Theme::Light, style);
}

// ---------------------------------------------------------------------------
// Text measurement, truncation & wrapping (always measured, never char counts)
// ---------------------------------------------------------------------------

fn clean(text: &str) -> String {
    text.replace(['\n', '\r', '\t'], " ")
}

/// Measured single-line layout that ends in `…` when it exceeds `max_width`.
pub fn single_galley(painter: &Painter, text: &str, font: FontId, color: Color32, max_width: f32) -> Arc<Galley> {
    let mut job = LayoutJob::default();
    job.wrap = TextWrapping {
        max_width: max_width.max(8.0),
        max_rows: 1,
        break_anywhere: true,
        overflow_character: Some('…'),
    };
    job.append(
        &clean(text),
        0.0,
        TextFormat {
            font_id: font,
            color,
            ..Default::default()
        },
    );
    painter.layout_job(job)
}

/// Measured wrapped layout limited to `max_rows` with an ellipsis on overflow.
pub fn wrapped_galley(
    painter: &Painter,
    text: &str,
    font: FontId,
    color: Color32,
    max_width: f32,
    max_rows: usize,
) -> Arc<Galley> {
    let mut job = LayoutJob::default();
    job.wrap = TextWrapping {
        max_width: max_width.max(16.0),
        max_rows,
        break_anywhere: false,
        overflow_character: Some('…'),
    };
    job.append(
        &clean(text),
        0.0,
        TextFormat {
            font_id: font,
            color,
            ..Default::default()
        },
    );
    painter.layout_job(job)
}

/// Measured wrapped layout with an explicit line height.
pub fn wrapped_galley_lh(
    painter: &Painter,
    text: &str,
    font: FontId,
    color: Color32,
    max_width: f32,
    max_rows: usize,
    line_height: f32,
) -> Arc<Galley> {
    let mut job = LayoutJob::default();
    job.wrap = TextWrapping {
        max_width: max_width.max(16.0),
        max_rows,
        break_anywhere: false,
        overflow_character: Some('…'),
    };
    job.append(
        &clean(text),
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

/// Legacy aliases.
pub fn truncated_galley(painter: &Painter, text: &str, font: FontId, color: Color32, max_width: f32) -> Arc<Galley> {
    single_galley(painter, text, font, color, max_width)
}

/// Paints one measured, elided line at `top_left`.
pub fn paint_truncated(
    painter: &Painter,
    top_left: Pos2,
    text: &str,
    font: FontId,
    color: Color32,
    max_width: f32,
) -> Arc<Galley> {
    let galley = single_galley(painter, text, font, color, max_width);
    painter.galley(top_left, galley.clone(), color);
    galley
}

/// Paints one elided line vertically centred on `center_y`.
pub fn paint_truncated_mid(
    painter: &Painter,
    left: f32,
    center_y: f32,
    text: &str,
    font: FontId,
    color: Color32,
    max_width: f32,
) -> Arc<Galley> {
    let galley = single_galley(painter, text, font, color, max_width);
    let h = galley.size().y;
    painter.galley(pos2(left, center_y - h * 0.5), galley.clone(), color);
    galley
}

/// Paints one elided line right-aligned on `right`, vertically centred.
pub fn paint_truncated_right(
    painter: &Painter,
    right: f32,
    center_y: f32,
    text: &str,
    font: FontId,
    color: Color32,
    max_width: f32,
) -> Arc<Galley> {
    let galley = single_galley(painter, text, font, color, max_width);
    let size = galley.size();
    painter.galley(pos2(right - size.x, center_y - size.y * 0.5), galley.clone(), color);
    galley
}

/// Paints one elided line starting at `left`, top-aligned at `top`.
pub fn paint_wrapped(
    painter: &Painter,
    top_left: Pos2,
    text: &str,
    font: FontId,
    color: Color32,
    max_width: f32,
    max_rows: usize,
) -> Arc<Galley> {
    let galley = wrapped_galley(painter, text, font, color, max_width, max_rows);
    painter.galley(top_left, galley.clone(), color);
    galley
}

/// Width and height of a single unwrapped line (no ellipsis).
pub fn text_size(painter: &Painter, text: &str, font: FontId) -> Vec2 {
    painter
        .layout_no_wrap(text.to_owned(), font, Color32::WHITE)
        .size()
}

/// Width of a single unwrapped line.
pub fn text_width(painter: &Painter, text: &str, font: FontId) -> f32 {
    text_size(painter, text, font).x
}

// ---------------------------------------------------------------------------
// Icons — custom vector marks on a 24-unit grid, painted with primitives
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Play,
    Pause,
    VolumeOn,
    VolumeMute,
    ChevronDown,
    ChevronUp,
    ChevronLeft,
    ChevronRight,
    ArrowLeft,
    Home,
    Search,
    Chat,
    Fullscreen,
    ExitFullscreen,
    Theater,
    Refresh,
    Eye,
    ShieldCheck,
    ShieldAlert,
    ShieldOff,
    JumpLive,
    Close,
    Clock,
    Badge,
    TextSize,
    Alert,
    Antenna,
    ChatWait,
    Check,
    Settings,
    Heart,
    Sidebar,
}

fn arc(center: Pos2, radius: f32, start: f32, end: f32, steps: usize) -> Vec<Pos2> {
    (0..=steps)
        .map(|i| {
            let t = start + (end - start) * (i as f32 / steps as f32);
            pos2(center.x + radius * t.cos(), center.y + radius * t.sin())
        })
        .collect()
}

fn stroke_path(painter: &Painter, pts: &[Pos2], stroke: Stroke, round: bool) {
    if pts.len() < 2 {
        return;
    }
    painter.add(Shape::line(pts.to_vec(), stroke));
    if round {
        let r = stroke.width * 0.5;
        // Interior + end caps as dots to soften joins at small sizes.
        for (i, pt) in pts.iter().enumerate() {
            if i == 0 || i + 1 == pts.len() || pts.len() <= 5 {
                painter.circle_filled(*pt, r, stroke.color);
            }
        }
    }
}

/// Paints `icon` centred in `rect`. `stroke` is the line weight in points.
pub fn paint_icon(painter: &Painter, icon: Icon, rect: Rect, color: Color32, stroke: f32) {
    let w = rect.width();
    let h = rect.height();
    let unit = w.min(h) / 24.0;
    let center = rect.center();
    let p = |x: f32, y: f32| -> Pos2 {
        pos2(
            center.x + (x - 12.0) * unit,
            center.y + (y - 12.0) * unit,
        )
    };
    let s = Stroke::new(stroke, color);
    let round_seg = |a: Pos2, b: Pos2| {
        painter.line_segment([a, b], s);
        painter.circle_filled(a, stroke * 0.5, color);
        painter.circle_filled(b, stroke * 0.5, color);
    };
    let poly = |pts: &[Pos2]| stroke_path(painter, pts, s, true);
    let disk = |c: Pos2, r: f32| painter.circle_filled(c, r, color);

    match icon {
        Icon::Play => {
            painter.add(Shape::convex_polygon(
                vec![p(7.5, 4.5), p(19.5, 12.0), p(7.5, 19.5)],
                color,
                Stroke::NONE,
            ));
        }
        Icon::Pause => {
            let r = CornerRadius::same(1);
            painter.rect_filled(Rect::from_min_max(p(6.0, 4.5), p(10.0, 19.5)), r, color);
            painter.rect_filled(Rect::from_min_max(p(14.0, 4.5), p(18.0, 19.5)), r, color);
        }
        Icon::VolumeOn | Icon::VolumeMute => {
            painter.add(Shape::convex_polygon(
                vec![p(3.0, 9.0), p(7.0, 9.0), p(12.0, 4.5), p(12.0, 19.5), p(7.0, 15.0), p(3.0, 15.0)],
                color,
                Stroke::NONE,
            ));
            if icon == Icon::VolumeOn {
                stroke_path(painter, &arc(p(12.5, 12.0), 5.0 * unit, -0.85, 0.85, 6), s, false);
                stroke_path(painter, &arc(p(12.5, 12.0), 9.0 * unit, -0.85, 0.85, 8), s, false);
            } else {
                round_seg(p(15.0, 8.5), p(21.0, 15.5));
                round_seg(p(21.0, 8.5), p(15.0, 15.5));
            }
        }
        Icon::ChevronDown => poly(&[p(5.5, 9.0), p(12.0, 15.5), p(18.5, 9.0)]),
        Icon::ChevronUp => poly(&[p(5.5, 15.0), p(12.0, 8.5), p(18.5, 15.0)]),
        Icon::ChevronLeft => poly(&[p(15.0, 5.5), p(8.5, 12.0), p(15.0, 18.5)]),
        Icon::ChevronRight => poly(&[p(9.0, 5.5), p(15.5, 12.0), p(9.0, 18.5)]),
        Icon::ArrowLeft => {
            round_seg(p(19.0, 12.0), p(5.0, 12.0));
            poly(&[p(11.0, 6.0), p(5.0, 12.0), p(11.0, 18.0)]);
        }
        Icon::Home => {
            poly(&[p(3.0, 11.5), p(12.0, 4.0), p(21.0, 11.5)]);
            poly(&[p(5.5, 10.0), p(5.5, 20.0), p(18.5, 20.0), p(18.5, 10.0)]);
            painter.rect_stroke(
                Rect::from_min_max(p(10.0, 14.0), p(14.0, 20.0)),
                CornerRadius::ZERO,
                s,
                StrokeKind::Middle,
            );
        }
        Icon::Search => {
            painter.circle_stroke(p(10.5, 10.5), 6.0 * unit, s);
            round_seg(p(15.0, 15.0), p(20.0, 20.0));
        }
        Icon::Chat => {
            painter.rect_stroke(
                Rect::from_min_max(p(3.0, 4.0), p(21.0, 17.0)),
                CornerRadius::same(4),
                s,
                StrokeKind::Middle,
            );
            poly(&[p(7.0, 17.0), p(7.0, 21.0), p(12.0, 17.0)]);
            for x in [8.0, 12.0, 16.0] {
                disk(p(x, 10.5), (unit * 1.35).max(1.0));
            }
        }
        Icon::Fullscreen => {
            poly(&[p(9.0, 4.0), p(4.0, 4.0), p(4.0, 9.0)]);
            poly(&[p(15.0, 4.0), p(20.0, 4.0), p(20.0, 9.0)]);
            poly(&[p(4.0, 15.0), p(4.0, 20.0), p(9.0, 20.0)]);
            poly(&[p(20.0, 15.0), p(20.0, 20.0), p(15.0, 20.0)]);
        }
        Icon::ExitFullscreen => {
            poly(&[p(9.0, 4.0), p(9.0, 9.0), p(4.0, 9.0)]);
            poly(&[p(15.0, 4.0), p(15.0, 9.0), p(20.0, 9.0)]);
            poly(&[p(9.0, 20.0), p(9.0, 15.0), p(4.0, 15.0)]);
            poly(&[p(15.0, 20.0), p(15.0, 15.0), p(20.0, 15.0)]);
        }
        Icon::Theater => {
            // Wide screen with a filled center band, distinct from the
            // corner-bracket fullscreen glyph.
            let outer = Rect::from_min_max(p(2.8, 5.0), p(21.2, 19.0));
            painter.rect_filled(outer, CornerRadius::same(3), alpha(color, 28));
            painter.rect_stroke(outer, CornerRadius::same(3), s, StrokeKind::Middle);
            let inner = Rect::from_min_max(p(6.0, 8.4), p(18.0, 15.6));
            painter.rect_filled(inner, CornerRadius::same(1), color);
        }
        Icon::Refresh => {
            let c = p(12.0, 12.0);
            let start = -0.35 * std::f32::consts::PI;
            let end = 1.30 * std::f32::consts::PI;
            stroke_path(painter, &arc(c, 7.6 * unit, start, end, 14), s, false);
            let tip = pos2(c.x + 7.6 * unit * start.cos(), c.y + 7.6 * unit * start.sin());
            poly(&[
                pos2(tip.x - 3.6 * unit, tip.y - 0.6 * unit),
                tip,
                pos2(tip.x - 0.2 * unit, tip.y + 3.8 * unit),
            ]);
        }
        Icon::Eye => {
            let mut top = Vec::with_capacity(13);
            let mut bottom = Vec::with_capacity(13);
            for i in 0..=12 {
                let t = i as f32 / 12.0;
                let x = 3.0 + 18.0 * t;
                let bump = 6.6 * (std::f32::consts::PI * t).sin();
                top.push(p(x, 12.0 - bump));
                bottom.push(p(x, 12.0 + bump));
            }
            stroke_path(painter, &top, s, false);
            stroke_path(painter, &bottom, s, false);
            disk(p(12.0, 12.0), 2.7 * unit);
        }
        Icon::ShieldCheck | Icon::ShieldAlert | Icon::ShieldOff => {
            let outline = vec![
                p(12.0, 3.0),
                p(19.0, 5.8),
                p(18.5, 13.0),
                p(12.0, 21.0),
                p(5.5, 13.0),
                p(5.0, 5.8),
            ];
            painter.add(Shape::convex_polygon(outline.clone(), alpha(color, 26), Stroke::NONE));
            stroke_path(painter, &outline, s, true);
            match icon {
                Icon::ShieldCheck => poly(&[p(8.3, 12.0), p(11.0, 14.8), p(15.8, 9.3)]),
                Icon::ShieldAlert => {
                    round_seg(p(12.0, 8.2), p(12.0, 13.0));
                    disk(p(12.0, 16.0), (unit * 1.2).max(1.0));
                }
                _ => {
                    round_seg(p(4.5, 4.5), p(19.5, 19.5));
                    round_seg(p(19.5, 4.5), p(4.5, 19.5));
                }
            }
        }
        Icon::JumpLive => {
            painter.rect_filled(Rect::from_min_max(p(17.5, 4.0), p(20.0, 20.0)), CornerRadius::same(1), color);
            poly(&[p(4.0, 6.5), p(9.5, 12.0), p(4.0, 17.5)]);
            poly(&[p(10.0, 6.5), p(15.5, 12.0), p(10.0, 17.5)]);
        }
        Icon::Close => {
            round_seg(p(6.0, 6.0), p(18.0, 18.0));
            round_seg(p(18.0, 6.0), p(6.0, 18.0));
        }
        Icon::Check => {
            poly(&[p(5.0, 12.5), p(10.0, 17.5), p(19.0, 7.0)]);
        }
        Icon::Settings => {
            // Crisp gear: outer ring with 8 radial teeth + inner axle ring.
            let center = p(12.0, 12.0);
            painter.circle_stroke(center, 6.2 * unit, s);
            painter.circle_stroke(center, 2.7 * unit, s);
            for i in 0..8 {
                let ang = (i as f32) * std::f32::consts::FRAC_PI_4;
                let (sin, cos) = ang.sin_cos();
                let inner = pos2(center.x + cos * 6.4 * unit, center.y + sin * 6.4 * unit);
                let outer = pos2(center.x + cos * 9.8 * unit, center.y + sin * 9.8 * unit);
                round_seg(inner, outer);
            }
        }
        Icon::Heart => {
            let pts = [
                p(12.0, 20.0),
                p(5.0, 13.0),
                p(4.0, 9.0),
                p(6.5, 5.5),
                p(9.8, 5.5),
                p(12.0, 8.2),
                p(14.2, 5.5),
                p(17.5, 5.5),
                p(20.0, 9.0),
                p(19.0, 13.0),
                p(12.0, 20.0),
            ];
            stroke_path(painter, &pts, s, true);
        }
        Icon::Sidebar => {
            painter.rect_stroke(
                Rect::from_min_max(p(3.0, 4.5), p(21.0, 19.5)),
                CornerRadius::same(3),
                s,
                StrokeKind::Middle,
            );
            round_seg(p(9.0, 4.5), p(9.0, 19.5));
        }
        Icon::Clock => {
            painter.circle_stroke(p(12.0, 12.0), 8.5 * unit, s);
            round_seg(p(12.0, 7.0), p(12.0, 12.2));
            round_seg(p(12.0, 12.2), p(16.2, 14.4));
        }
        Icon::Badge => {
            painter.circle_stroke(p(12.0, 8.8), 5.3 * unit, s);
            poly(&[p(8.4, 13.2), p(7.0, 21.0), p(12.0, 18.2), p(17.0, 21.0), p(15.6, 13.2)]);
            disk(p(12.0, 8.8), 1.7 * unit);
        }
        Icon::TextSize => {
            let font = font_vt((rect.height() * 0.92).max(10.0));
            painter.text(rect.center(), egui::Align2::CENTER_CENTER, "Aa", font, color);
        }
        Icon::Alert => {
            poly(&[p(12.0, 3.8), p(21.0, 20.0), p(3.0, 20.0), p(12.0, 3.8)]);
            round_seg(p(12.0, 9.5), p(12.0, 14.2));
            disk(p(12.0, 17.0), (unit * 1.15).max(1.0));
        }
        Icon::Antenna => {
            round_seg(p(12.0, 21.0), p(12.0, 10.0));
            poly(&[p(12.0, 10.0), p(5.5, 3.5)]);
            poly(&[p(12.0, 10.0), p(15.5, 6.0), p(14.0, 8.0), p(19.0, 2.8)]);
            round_seg(p(8.0, 21.0), p(16.0, 21.0));
            round_seg(p(6.0, 14.0), p(18.0, 14.0));
        }
        Icon::ChatWait => {
            painter.rect_stroke(
                Rect::from_min_max(p(3.0, 4.0), p(21.0, 17.0)),
                CornerRadius::same(4),
                s,
                StrokeKind::Middle,
            );
            poly(&[p(7.0, 17.0), p(7.0, 21.0), p(12.0, 17.0)]);
            for x in [8.0, 12.0, 16.0] {
                disk(p(x, 10.5), (unit * 1.3).max(1.0));
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Brand mark — "Tally Block"
// ---------------------------------------------------------------------------

/// 28×28 violet tile with a 4 px pixel "L" in cream and a live-red tally pixel.
/// Painted from filled rects on a 28-unit grid scaled to `rect` (square).
pub fn paint_tally_block(painter: &Painter, rect: Rect) {
    let s = rect.width().min(rect.height()) / 28.0;
    let at = |x: f32, y: f32, w: f32, h: f32| {
        Rect::from_min_size(
            pos2(rect.left() + x * s, rect.top() + y * s),
            vec2(w * s, h * s),
        )
    };
    let radius = CornerRadius::same(6);
    painter.rect_filled(rect, radius, ACCENT);
    painter.rect_filled(at(6.0, 5.0, 4.0, 18.0), CornerRadius::ZERO, CREAM);
    painter.rect_filled(at(6.0, 19.0, 12.0, 4.0), CornerRadius::ZERO, CREAM);
    painter.rect_filled(at(20.0, 20.0, 4.0, 4.0), CornerRadius::ZERO, LIVE);
    painter.line_segment(
        [pos2(rect.left() + 7.0 * s, rect.top() + 1.0), pos2(rect.right() - 7.0 * s, rect.top() + 1.0)],
        Stroke::new(1.0, Color32::from_white_alpha(36)),
    );
    painter.rect_stroke(
        rect,
        radius,
        Stroke::new(1.0, Color32::from_black_alpha(64)),
        StrokeKind::Inside,
    );
}

// ---------------------------------------------------------------------------
// Primitive decorations
// ---------------------------------------------------------------------------

/// 4 px downward hard print shadow (hero, deck, popovers, toasts only).
pub fn hard_shadow(painter: &Painter, rect: Rect, radius: u8) {
    painter.rect_filled(
        rect.translate(vec2(0.0, 4.0)),
        CornerRadius::same(radius),
        alpha(SHADOW, 150),
    );
}

/// Static 1 px scanlines every 4 px. Only used inside state slates.
pub fn scanlines(painter: &Painter, rect: Rect, a: u8) {
    let clip = painter.clip_rect().intersect(rect);
    if !clip.is_positive() || clip.height() < 160.0 {
        return;
    }
    let stroke = Stroke::new(1.0, Color32::from_white_alpha(a));
    let mut shapes = Vec::with_capacity((clip.height() / 4.0) as usize + 2);
    let mut y = (clip.top() / 4.0).ceil() * 4.0;
    while y <= clip.bottom() {
        shapes.push(Shape::line_segment([pos2(clip.left(), y), pos2(clip.right(), y)], stroke));
        y += 4.0;
    }
    painter.add(Shape::Vec(shapes));
}

/// Four 14 px crop-mark L-brackets inset from the slate corners.
pub fn corner_marks(painter: &Painter, rect: Rect, inset: f32, color: Color32) {
    let stroke = Stroke::new(1.5, color);
    let l = 14.0;
    let (l0, t0, r0, b0) = (rect.left() + inset, rect.top() + inset, rect.right() - inset, rect.bottom() - inset);
    if r0 - l0 < l * 2.5 || b0 - t0 < l * 2.5 {
        return;
    }
    for corner in 0..4 {
        let (cx, cy, sx, sy) = match corner {
            0 => (l0, t0, 1.0, 1.0),
            1 => (r0, t0, -1.0, 1.0),
            2 => (l0, b0, 1.0, -1.0),
            _ => (r0, b0, -1.0, -1.0),
        };
        painter.line_segment([pos2(cx, cy), pos2(cx + l * sx, cy)], stroke);
        painter.line_segment([pos2(cx, cy), pos2(cx, cy + l * sy)], stroke);
    }
}

/// Five-bar broadcast meter. Animated states step heights 8 times per second;
/// static states hold fixed heights. `phase` is seconds.
pub fn paint_tuner_bars(painter: &Painter, rect: Rect, colors: [Color32; 5], phase: f32, animated: bool) {
    let gap = (rect.width() * 0.055).clamp(3.0, 6.0);
    let bar_w = ((rect.width() - gap * 4.0) / 5.0).max(2.0);
    let max_h = rect.height();
    let min_h = (max_h * 0.22).max(4.0);
    let step = if animated { (phase * 8.0).floor() as i64 } else { 0 };
    for (i, color) in colors.into_iter().enumerate() {
        let frac = if animated {
            let n = (step * 3 + i as i64 * 2) % 5;
            0.30 + 0.175 * n as f32
        } else {
            1.0
        };
        let h = (min_h + (max_h - min_h) * frac).clamp(4.0, max_h);
        let x = rect.left() + i as f32 * (bar_w + gap);
        let bar = Rect::from_min_size(pos2(x, rect.bottom() - h), vec2(bar_w, h));
        painter.rect_filled(bar, CornerRadius::same(2), color);
    }
}

/// Loading shimmer: a 180 px highlight band sweeping a block inside its rounded
/// bounds. Only used while an initial skeleton is on screen.
pub fn paint_shimmer(painter: &Painter, rect: Rect, radius: u8, time: f32) {
    if rect.width() < 2.0 || rect.height() < 2.0 {
        return;
    }
    let radius = CornerRadius::same(radius);
    painter.rect_filled(rect, radius, SURFACE2);
    let clip = painter.clip_rect().intersect(rect);
    if !clip.is_positive() {
        return;
    }
    let phase = ((time / 1.2) + rect.left() * 0.0011).rem_euclid(1.0);
    let band_w = 180.0;
    let x = rect.left() - band_w + phase * (rect.width() + band_w * 2.0);
    let band = Rect::from_min_max(pos2(x, rect.top()), pos2(x + band_w, rect.bottom()));
    let clipped = painter.with_clip_rect(clip);
    clipped.rect_filled(band, CornerRadius::ZERO, Color32::from_rgba_unmultiplied(0xc6, 0xa6, 0xff, 20));
}

/// Placeholder for a missing photographic preview: flat surface with the
/// tuner-bars mark and `NO PREVIEW`. Never a grid or spinner.
pub fn paint_thumb_placeholder(painter: &Painter, rect: Rect, radius: u8) {
    if rect.width() < 2.0 || rect.height() < 2.0 {
        return;
    }
    let r = CornerRadius::same(radius);
    painter.rect_filled(rect, r, SURFACE2);
    let label_font = font_silks(9.0);
    let label = "NO PREVIEW";
    let show_label = rect.height() >= 58.0 && rect.width() >= 110.0;
    let bars_w = (rect.width() * 0.22).clamp(16.0, 30.0);
    let bars_h = (rect.height() * 0.2).clamp(9.0, 16.0);
    let total_h = bars_h + if show_label { 14.0 } else { 0.0 };
    let top = rect.center().y - total_h * 0.5;
    let colors = [LINE3, LINE3, LINE3, LINE3, LINE3];
    paint_tuner_bars(
        painter,
        Rect::from_min_size(pos2(rect.center().x - bars_w * 0.5, top), vec2(bars_w, bars_h)),
        colors,
        0.0,
        false,
    );
    if show_label {
        painter.text(
            pos2(rect.center().x, top + bars_h + 8.0),
            egui::Align2::CENTER_CENTER,
            label,
            label_font,
            TEXT_LO,
        );
    }
}

/// Placeholder for missing 3:4 box art: dark tinted tile + monogram.
pub fn paint_box_fallback(painter: &Painter, rect: Rect, name: &str, radius: u8) {
    let r = CornerRadius::same(radius);
    painter.rect_filled(rect, r, Color32::from_rgb(0x0f, 0x0c, 0x18));
    painter.rect_stroke(rect, r, Stroke::new(1.0, LINE2), StrokeKind::Inside);
    let glyph = name
        .chars()
        .find(|c| c.is_alphanumeric())
        .map(|c| c.to_uppercase().collect::<String>())
        .unwrap_or_else(|| "?".to_string());
    painter.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        glyph,
        font_vt((rect.height() * 0.42).clamp(18.0, 40.0)),
        PURPLE_TEXT,
    );
}

// ---------------------------------------------------------------------------
// Photographic textures (cover-cropped, rounded, LINEAR)
// ---------------------------------------------------------------------------

/// Normalised UV rect that cover-crops `texture` into an aspect of `target_w /
/// target_h` (never stretches).
pub fn cover_uv(texture: &TextureHandle, target_w: f32, target_h: f32) -> Rect {
    let [tw, th] = texture.resolution();
    let tw = tw.max(1) as f32;
    let th = th.max(1) as f32;
    let target = (target_w / target_h.max(0.001)).max(0.001);
    let source = tw / th;
    if source > target {
        let frac = target / source;
        let x0 = (1.0 - frac) * 0.5;
        Rect::from_min_max(pos2(x0, 0.0), pos2(x0 + frac, 1.0))
    } else {
        let frac = source / target;
        let y0 = (1.0 - frac) * 0.5;
        Rect::from_min_max(pos2(0.0, y0), pos2(1.0, y0 + frac))
    }
}

/// Paints a cached photo texture into `rect` with rounded corners, covering
/// the rect (cropped, never distorted), using the painter's current clip rect.
pub fn paint_photo_in(painter: &Painter, rect: Rect, texture: &TextureHandle, radius: u8) {
    if rect.width() < 1.0 || rect.height() < 1.0 {
        return;
    }
    let uv = cover_uv(texture, rect.width(), rect.height());
    painter.add(
        egui::epaint::RectShape::filled(rect, CornerRadius::same(radius), Color32::WHITE)
            .with_texture(texture.id(), uv),
    );
}

/// Paints a cached photo texture into `rect` with rounded corners, covering
/// the rect (cropped, never distorted). Uses the current painter order.
pub fn paint_photo(ui: &Ui, rect: Rect, texture: &TextureHandle, radius: u8) {
    paint_photo_in(ui.painter(), rect, texture, radius);
}

/// Photo texture with rounded corners (legacy alias).
pub fn image_rounded(ui: &mut Ui, rect: Rect, texture: &TextureHandle, radius: u8) {
    paint_photo(ui, rect, texture, radius);
}

/// First alphanumeric character of `name`, uppercased (avatar monogram).
pub fn monogram(name: &str) -> String {
    name.chars()
        .find(|c| c.is_alphanumeric())
        .map(|c| c.to_uppercase().collect::<String>())
        .unwrap_or_else(|| "?".to_string())
}

/// Channel badge painted onto an explicit painter: rounded-square photo with a
/// 1 px border, or a monogram fallback on `surface-3`.
pub fn paint_avatar_in(
    painter: &Painter,
    rect: Rect,
    texture: Option<&TextureHandle>,
    name: &str,
    radius: u8,
) {
    match texture {
        Some(texture) => paint_photo_in(painter, rect, texture, radius),
        None => {
            painter.rect_filled(rect, CornerRadius::same(radius), SURFACE3);
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                monogram(name),
                font_vt((rect.height() * 0.55).max(12.0)),
                TEXT_MID,
            );
        }
    }
    painter.rect_stroke(
        rect,
        CornerRadius::same(radius),
        Stroke::new(1.0, LINE2),
        StrokeKind::Inside,
    );
}

/// Channel badge: rounded-square photo with 1 px border, or a monogram fallback
/// on `surface-3`.
pub fn paint_avatar(
    ui: &Ui,
    rect: Rect,
    texture: Option<&TextureHandle>,
    name: &str,
    radius: u8,
) {
    paint_avatar_in(ui.painter(), rect, texture, name, radius);
}

// ---------------------------------------------------------------------------
// Pills
// ---------------------------------------------------------------------------

/// Generic pill hugging its content; returns the allocated rect.
pub fn paint_pill(
    painter: &Painter,
    left_center: Pos2,
    text: &str,
    font: &FontId,
    fill: Color32,
    color: Color32,
    pad_x: f32,
    height: f32,
    border: Option<Color32>,
) -> Rect {
    let galley = painter.layout_no_wrap(text.to_owned(), font.clone(), color);
    let width = galley.size().x + pad_x * 2.0;
    let rect = Rect::from_min_size(pos2(left_center.x, left_center.y - height * 0.5), vec2(width, height));
    let radius = pill_radius();
    painter.rect_filled(rect, radius, fill);
    if let Some(border) = border {
        painter.rect_stroke(rect, radius, Stroke::new(1.0, border), StrokeKind::Inside);
    }
    painter.galley(rect.center() - galley.size() * 0.5, galley, color);
    rect
}

/// LIVE tally pill: static red dot + Silkscreen Bold `LIVE` in live-ink.
pub fn paint_live_pill(painter: &Painter, left_center: Pos2, height: f32) -> Rect {
    let font = font_silks_bold(9.0);
    let galley = painter.layout_no_wrap("LIVE".to_owned(), font, LIVE_INK);
    let dot = 6.0;
    let gap = 6.0;
    let pad = 9.0;
    let width = pad + dot + gap + galley.size().x + pad;
    let rect = Rect::from_min_size(pos2(left_center.x, left_center.y - height * 0.5), vec2(width, height));
    let radius = pill_radius();
    painter.rect_filled(rect, radius, LIVE);
    painter.circle_filled(pos2(rect.left() + pad + dot * 0.5, rect.center().y), dot * 0.5, LIVE_INK);
    let gx = rect.left() + pad + dot + gap;
    painter.galley(pos2(gx, rect.center().y - galley.size().y * 0.5), galley, LIVE_INK);
    rect
}

/// Width that [`paint_live_pill`] will occupy.
pub fn live_pill_width(painter: &Painter, height: f32) -> f32 {
    let _ = height;
    let galley = painter.layout_no_wrap("LIVE".to_owned(), font_silks_bold(9.0), LIVE_INK);
    9.0 + 6.0 + 6.0 + galley.size().x + 9.0
}

/// Viewer glass pill: eye icon + count on translucent ink with hairline edge.
pub fn paint_viewer_pill(painter: &Painter, left_center: Pos2, count: &str, height: f32) -> Rect {
    let font = font_vt(19.0);
    let galley = painter.layout_no_wrap(count.to_owned(), font, TEXT_HI);
    let eye = 12.0;
    let pad = 9.0;
    let gap = 5.0;
    let width = pad + eye + gap + galley.size().x + pad;
    let rect = Rect::from_min_size(pos2(left_center.x, left_center.y - height * 0.5), vec2(width, height));
    let radius = pill_radius();
    painter.rect_filled(rect, radius, Color32::from_rgba_unmultiplied(7, 6, 11, 209));
    painter.rect_stroke(rect, radius, Stroke::new(1.0, Color32::from_white_alpha(20)), StrokeKind::Inside);
    let icon_rect = Rect::from_center_size(pos2(rect.left() + pad + eye * 0.5, rect.center().y), Vec2::splat(eye));
    paint_icon(painter, Icon::Eye, icon_rect, TEXT_MID, 1.3);
    painter.galley(
        pos2(icon_rect.right() + gap, rect.center().y - galley.size().y * 0.5),
        galley,
        TEXT_HI,
    );
    rect
}

/// Paints a width-hugging pill with a chosen corner radius (kept for callers
/// that need a compact state tag).
pub fn paint_chip(painter: &Painter, rect: Rect, text: &str, fill: Color32, color: Color32, font: FontId) {
    let painter = painter.with_clip_rect(rect.intersect(painter.clip_rect()));
    painter.rect_filled(rect, CornerRadius::same(R_XS), fill);
    painter.text(rect.center(), egui::Align2::CENTER_CENTER, text, font, color);
}

// ---------------------------------------------------------------------------
// Buttons
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonKind {
    /// Violet primary action.
    Primary,
    /// Surface-2 secondary control.
    Secondary,
    /// Transparent until hovered.
    Ghost,
    /// Amber live-edge jump action.
    Amber,
    /// Outlined red/live state (at live edge).
    LiveOutlined,
    /// Red tinted danger.
    Danger,
}

/// Declarative button spec for [`button`] / [`button_enabled`].
#[derive(Clone, Copy)]
pub struct Btn<'a> {
    pub text: &'a str,
    pub icon: Option<Icon>,
    pub kind: ButtonKind,
    pub height: f32,
    pub font_size: f32,
    pub min_width: f32,
    pub pad_x: f32,
    pub radius: u8,
    pub bold: bool,
}

impl<'a> Btn<'a> {
    pub fn new(text: &'a str) -> Self {
        Self {
            text,
            icon: None,
            kind: ButtonKind::Secondary,
            height: 32.0,
            font_size: 10.0,
            min_width: 0.0,
            pad_x: 14.0,
            radius: R_SM,
            bold: false,
        }
    }
    pub fn primary(text: &'a str) -> Self {
        Self::new(text).kind(ButtonKind::Primary).bold(true).font_size(11.0).pad_x(16.0)
    }
    pub fn ghost(text: &'a str) -> Self {
        Self::new(text).kind(ButtonKind::Ghost)
    }
    pub fn secondary(text: &'a str) -> Self {
        Self::new(text).kind(ButtonKind::Secondary)
    }
    pub fn amber(text: &'a str) -> Self {
        Self::new(text).kind(ButtonKind::Amber).bold(true)
    }
    pub fn live_outlined(text: &'a str) -> Self {
        Self::new(text).kind(ButtonKind::LiveOutlined).bold(true)
    }
    pub fn danger(text: &'a str) -> Self {
        Self::new(text).kind(ButtonKind::Danger)
    }
    pub fn kind(mut self, kind: ButtonKind) -> Self {
        self.kind = kind;
        self
    }
    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }
    pub fn height(mut self, height: f32) -> Self {
        self.height = height;
        self
    }
    pub fn font_size(mut self, size: f32) -> Self {
        self.font_size = size;
        self
    }
    pub fn min_width(mut self, width: f32) -> Self {
        self.min_width = width;
        self
    }
    pub fn pad_x(mut self, pad: f32) -> Self {
        self.pad_x = pad;
        self
    }
    pub fn radius(mut self, radius: u8) -> Self {
        self.radius = radius;
        self
    }
    pub fn bold(mut self, bold: bool) -> Self {
        self.bold = bold;
        self
    }
}

struct BtnPaint {
    fill: Color32,
    border: Option<Color32>,
    fg: Color32,
}

fn button_paint(kind: ButtonKind, t: f32, pressed: bool) -> BtnPaint {
    match kind {
        ButtonKind::Primary => {
            let fill = if pressed {
                ACCENT_PRESS
            } else {
                mix(ACCENT, ACCENT_HI, t)
            };
            BtnPaint {
                fill,
                border: None,
                fg: Color32::WHITE,
            }
        }
        ButtonKind::Secondary => {
            if pressed {
                BtnPaint {
                    fill: ACCENT_PRESS_BORDER,
                    border: Some(VIOLET),
                    fg: TEXT_HI,
                }
            } else {
                BtnPaint {
                    fill: mix(SURFACE2, SURFACE3, t * 0.6),
                    border: Some(mix(LINE2, LINE3, t)),
                    fg: mix(TEXT_MID, TEXT_HI, t * 0.5),
                }
            }
        }
        ButtonKind::Ghost => {
            if pressed {
                BtnPaint {
                    fill: PURPLE_SOFT,
                    border: Some(VIOLET),
                    fg: TEXT_HI,
                }
            } else {
                BtnPaint {
                    fill: mix(Color32::TRANSPARENT, SURFACE2, t),
                    border: Some(mix(Color32::TRANSPARENT, LINE3, t)),
                    fg: mix(TEXT_MID, Color32::WHITE, t),
                }
            }
        }
        ButtonKind::Amber => {
            let fill = if pressed {
                Color32::from_rgb(0xe0, 0xa6, 0x3a)
            } else {
                mix(AMBER, Color32::from_rgb(0xff, 0xd0, 0x7a), t)
            };
            BtnPaint {
                fill,
                border: None,
                fg: AMBER_INK,
            }
        }
        ButtonKind::LiveOutlined => {
            let fill = mix(LIVE_SOFT, LIVE_SOFT_HI, t);
            let border = mix(LIVE_BORDER, LIVE_BORDER_HI, t);
            BtnPaint {
                fill,
                border: Some(border),
                fg: LIVE_PALE,
            }
        }
        ButtonKind::Danger => BtnPaint {
            fill: mix(LIVE_SOFT, Color32::from_rgb(0x45, 0x17, 0x25), t),
            border: Some(mix(LIVE_BORDER, LIVE, t)),
            fg: LIVE_PALE,
        },
    }
}

fn paint_button_frame(painter: &Painter, rect: Rect, radius: u8, paint: &BtnPaint, glow: bool, glow_alpha: u8) {
    let r = CornerRadius::same(radius);
    if glow {
        painter.rect_stroke(
            rect.expand(2.0),
            CornerRadius::same(radius.saturating_add(2)),
            Stroke::new(2.0, alpha(VIOLET, glow_alpha)),
            StrokeKind::Outside,
        );
    }
    if paint.fill.a() > 0 {
        painter.rect_filled(rect, r, paint.fill);
    }
    if let Some(border) = paint.border
        && border.a() > 0
    {
        painter.rect_stroke(rect, r, Stroke::new(1.0, border), StrokeKind::Inside);
    }
}

fn button_impl(ui: &mut Ui, btn: Btn<'_>, enabled: bool) -> Response {
    let font = if btn.bold || btn.kind == ButtonKind::Primary {
        font_silks_bold(btn.font_size)
    } else {
        font_silks(btn.font_size)
    };
    let galley = ui.painter().layout_no_wrap(btn.text.to_owned(), font, TEXT_HI);
    let icon_size = (btn.height * 0.42).clamp(11.0, 18.0);
    let icon_gap = if btn.icon.is_some() { 8.0 } else { 0.0 };
    let content_w = galley.size().x + if btn.icon.is_some() { icon_size + icon_gap } else { 0.0 };
    let width = (content_w + btn.pad_x * 2.0).max(btn.min_width);
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, response) = ui.allocate_exact_size(vec2(width, btn.height), sense);
    let t = if enabled {
        ui.ctx().animate_bool_with_time(
            response.id.with("hover"),
            response.hovered() || response.is_pointer_button_down_on(),
            0.09,
        )
    } else {
        0.0
    };
    let pressed = enabled && response.is_pointer_button_down_on();
    let paint = if enabled {
        button_paint(btn.kind, t, pressed)
    } else {
        BtnPaint {
            fill: SURFACE1,
            border: Some(LINE1),
            fg: TEXT_OFF,
        }
    };
    // Pressed content nudges down 1 px (primary too).
    let content_rect = if pressed { rect.translate(vec2(0.0, 1.0)) } else { rect };
    let painter = ui.painter();
    let glow = enabled
        && matches!(btn.kind, ButtonKind::Primary | ButtonKind::Amber)
        && (response.hovered() || response.has_focus() || pressed);
    paint_button_frame(
        painter,
        rect,
        btn.radius,
        &paint,
        glow,
        if btn.kind == ButtonKind::Primary { 72 } else { 66 },
    );
    if btn.kind == ButtonKind::Primary && enabled {
        painter.line_segment(
            [
                pos2(rect.left() + btn.radius as f32 + 2.0, rect.top() + 1.0),
                pos2(rect.right() - btn.radius as f32 - 2.0, rect.top() + 1.0),
            ],
            Stroke::new(1.0, Color32::from_white_alpha(36)),
        );
    }
    if enabled && response.has_focus() {
        painter.rect_stroke(
            rect.expand(2.0),
            CornerRadius::same(btn.radius.saturating_add(2)),
            Stroke::new(2.0, FOCUS),
            StrokeKind::Outside,
        );
    }
    let fg = if enabled {
        paint.fg
    } else if btn.kind == ButtonKind::Primary {
        TEXT_OFF
    } else {
        TEXT_OFF
    };
    let mut x = content_rect.center().x - content_w * 0.5;
    if let Some(icon) = btn.icon {
        let ir = Rect::from_center_size(pos2(x + icon_size * 0.5, content_rect.center().y), Vec2::splat(icon_size));
        paint_icon(painter, icon, ir, fg, (icon_size * 0.09).clamp(1.25, 1.75));
        x += icon_size + icon_gap;
    }
    painter.galley(pos2(x, content_rect.center().y - galley.size().y * 0.5), galley, fg);
    if enabled {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
    }
}

/// Custom-painted button.
pub fn button(ui: &mut Ui, btn: Btn<'_>) -> Response {
    button_impl(ui, btn, true)
}

/// Custom-painted button that can be disabled yet keeps its geometry.
pub fn button_enabled(ui: &mut Ui, btn: Btn<'_>, enabled: bool) -> Response {
    button_impl(ui, btn, enabled)
}

/// Square icon-only button (32×32 by default) with hover feedback.
pub fn icon_button(ui: &mut Ui, icon: Icon, size: f32, kind: ButtonKind) -> Response {
    icon_button_enabled(ui, icon, size, kind, true)
}

pub fn icon_button_enabled(ui: &mut Ui, icon: Icon, size: f32, kind: ButtonKind, enabled: bool) -> Response {
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(size), sense);
    let t = if enabled {
        ui.ctx()
            .animate_bool_with_time(response.id.with("hover"), response.hovered() || response.is_pointer_button_down_on(), 0.09)
    } else {
        0.0
    };
    let pressed = enabled && response.is_pointer_button_down_on();
    let painter = ui.painter();
    let paint = if enabled {
        match kind {
            ButtonKind::Primary => button_paint(kind, t, pressed),
            _ => button_paint(ButtonKind::Secondary, t, pressed),
        }
    } else {
        BtnPaint {
            fill: SURFACE1,
            border: Some(LINE1),
            fg: TEXT_OFF,
        }
    };
    let radius = R_SM.min((size * 0.25) as u8);
    let rect = if pressed { rect.translate(vec2(0.0, 1.0)) } else { rect };
    paint_button_frame(painter, rect, radius, &paint, false, 0);
    if enabled && response.has_focus() {
        painter.rect_stroke(
            rect.expand(2.0),
            CornerRadius::same(radius.saturating_add(2)),
            Stroke::new(2.0, FOCUS),
            StrokeKind::Outside,
        );
    }
    let icon_size = (size * 0.56).clamp(12.0, 20.0);
    let ir = Rect::from_center_size(rect.center(), Vec2::splat(icon_size));
    paint_icon(painter, icon, ir, paint.fg, (icon_size * 0.09).clamp(1.25, 1.75));
    if enabled {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
    }
}

/// Transparent icon toggle used in tab/tool rows: active = purple-soft fill,
/// white icon; inactive = transparent, text-lo icon with hover.
pub fn icon_toggle(ui: &mut Ui, icon: Icon, size: f32, active: bool) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    let t = ui
        .ctx()
        .animate_bool_with_time(response.id.with("hover"), response.hovered(), 0.09);
    let painter = ui.painter();
    let radius = CornerRadius::same(6);
    if active {
        painter.rect_filled(rect, radius, PURPLE_SOFT);
        painter.rect_stroke(rect, radius, Stroke::new(1.0, alpha(VIOLET, 160)), StrokeKind::Inside);
    } else if t > 0.01 {
        painter.rect_filled(rect, radius, alpha(SURFACE2, (255.0 * t) as u8));
    }
    let color = if active {
        Color32::WHITE
    } else {
        mix(TEXT_LO, TEXT_MID, t)
    };
    let icon_size = (size * 0.6).clamp(12.0, 18.0);
    paint_icon(
        painter,
        icon,
        Rect::from_center_size(rect.center(), Vec2::splat(icon_size)),
        color,
        1.5,
    );
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// On/off pill switch with icon and label for the topbar (chat toggle).
pub fn switch(ui: &mut Ui, on: bool, label: &str, icon: Icon) -> Response {
    let font = font_silks(10.0);
    let galley = ui.painter().layout_no_wrap(label.to_owned(), font.clone(), TEXT_HI);
    let track_w = 28.0;
    let icon_w = 16.0;
    let width = track_w + 8.0 + icon_w + 6.0 + galley.size().x;
    let (rect, response) = ui.allocate_exact_size(vec2(width, 32.0), Sense::click());
    let t = ui
        .ctx()
        .animate_bool_with_time(response.id.with("hover"), response.hovered(), 0.09);
    let painter = ui.painter();
    if response.has_focus() {
        painter.rect_stroke(
            rect.expand(1.0),
            CornerRadius::same(R_SM),
            Stroke::new(2.0, FOCUS),
            StrokeKind::Outside,
        );
    }
    let track = Rect::from_center_size(pos2(rect.left() + track_w * 0.5, rect.center().y), vec2(track_w, 16.0));
    let fill = if on {
        mix(ACCENT, ACCENT_HI, t)
    } else {
        mix(LINE2, SURFACE3, t)
    };
    painter.rect_filled(track, pill_radius(), fill);
    let thumb_x = if on { track.right() - 8.0 } else { track.left() + 8.0 };
    painter.circle_filled(pos2(thumb_x, track.center().y), 6.0, if on { Color32::WHITE } else { TEXT_LO });
    let icon_rect = Rect::from_center_size(pos2(rect.left() + track_w + 8.0 + icon_w * 0.5, rect.center().y), Vec2::splat(icon_w));
    paint_icon(painter, icon, icon_rect, if on { TEXT_HI } else { TEXT_LO }, 1.5);
    let color = if on { TEXT_HI } else { TEXT_LO };
    let text_galley = ui.painter().layout_no_wrap(label.to_owned(), font, color);
    painter.galley(
        pos2(icon_rect.right() + 6.0, rect.center().y - text_galley.size().y * 0.5),
        text_galley,
        color,
    );
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

// ---------------------------------------------------------------------------
// Volume slider
// ---------------------------------------------------------------------------

/// Custom-painted volume slider. Dragging scrubs to the pointer, the mouse
/// wheel over it nudges ±5 %, and Left/Right arrows do the same when focused.
/// Paints a transient percentage bubble above the thumb while dragging.
pub fn slider(ui: &mut Ui, value: &mut f32, width: f32, enabled: bool, muted: bool) -> Response {
    let sense = if enabled { Sense::click_and_drag() } else { Sense::hover() };
    let (rect, mut response) = ui.allocate_exact_size(vec2(width, 32.0), sense);
    let pad = 8.0;
    let left = rect.left() + pad;
    let right = rect.right() - pad;
    let cy = rect.center().y;
    let t = if enabled {
        ui.ctx().animate_bool_with_time(
            response.id.with("hover"),
            response.hovered() || response.dragged() || response.has_focus(),
            0.09,
        )
    } else {
        0.0
    };

    let mut changed = false;
    if enabled {
        if response.is_pointer_button_down_on()
            && let Some(pos) = ui.ctx().pointer_interact_pos()
        {
            let next = ((pos.x - left) / (right - left)).clamp(0.0, 1.0);
            if (next - *value).abs() > f32::EPSILON {
                *value = next;
                changed = true;
            }
        }
        if response.hovered() {
            let wheel = ui.input(|i| i.smooth_scroll_delta.y);
            if wheel.abs() > 0.1 {
                let next = (*value + wheel.signum() * 0.05).clamp(0.0, 1.0);
                if (next - *value).abs() > f32::EPSILON {
                    *value = next;
                    changed = true;
                }
            }
        }
        if response.has_focus() {
            let (left_key, right_key) = ui.input(|i| (i.key_pressed(egui::Key::ArrowLeft), i.key_pressed(egui::Key::ArrowRight)));
            if left_key || right_key {
                let delta = if right_key { 0.05 } else { -0.05 };
                *value = (*value + delta).clamp(0.0, 1.0);
                changed = true;
            }
        }
    }
    if changed {
        response.mark_changed();
    }

    let painter = ui.painter();
    if response.has_focus() {
        painter.rect_stroke(
            rect.expand(1.0),
            CornerRadius::same(R_SM),
            Stroke::new(2.0, FOCUS),
            StrokeKind::Outside,
        );
    }
    // Track: 4 px pill.
    let track = Rect::from_min_max(pos2(left, cy - 2.0), pos2(right, cy + 2.0));
    painter.rect_filled(track, CornerRadius::same(2), LINE2);
    let frac = value.clamp(0.0, 1.0);
    let thumb_x = left + (right - left) * frac;
    let fill_color = if !enabled {
        LINE1
    } else if muted {
        mix(LINE3, TEXT_LO, t)
    } else {
        mix(PURPLE, ACCENT_HI, t * 0.4)
    };
    if thumb_x > left + 0.5 {
        painter.rect_filled(
            Rect::from_min_max(pos2(left, cy - 2.0), pos2(thumb_x, cy + 2.0)),
            CornerRadius::same(2),
            fill_color,
        );
    }
    // Thumb: 12 px round with a 2 px accent ring when active.
    let ring = if !enabled {
        LINE1
    } else if muted {
        LINE3
    } else {
        mix(ACCENT, ACCENT_HI, t)
    };
    painter.circle_filled(pos2(thumb_x, cy), 8.0, ring);
    painter.circle_filled(pos2(thumb_x, cy), 6.0, if enabled { mix(TEXT_HI, Color32::WHITE, t) } else { TEXT_OFF });

    // Dragging bubble: percentage above the thumb on surface-3.
    if enabled && response.is_pointer_button_down_on() {
        let label = format!("{}%", (frac * 100.0).round() as u32);
        let g = painter.layout_no_wrap(label, font_vt(18.0), TEXT_HI);
        let bw = g.size().x + 12.0;
        let bh = 22.0;
        let bx = (thumb_x - bw * 0.5).clamp(rect.left(), rect.right() - bw);
        let bubble = Rect::from_min_size(pos2(bx, rect.top() - bh - 2.0), vec2(bw, bh));
        painter.rect_filled(bubble, CornerRadius::same(R_XS), SURFACE3);
        painter.rect_stroke(bubble, CornerRadius::same(R_XS), Stroke::new(1.0, LINE3), StrokeKind::Inside);
        painter.galley(
            pos2(bubble.center().x - g.size().x * 0.5, bubble.center().y - g.size().y * 0.5),
            g,
            TEXT_HI,
        );
    }
    if enabled {
        let cursor = if response.is_pointer_button_down_on() {
            egui::CursorIcon::Grabbing
        } else {
            egui::CursorIcon::PointingHand
        };
        response = response.on_hover_cursor(cursor);
    }
    response
}

// ---------------------------------------------------------------------------
// Text link (category names etc.)
// ---------------------------------------------------------------------------

/// Clickable VT323 link in purple-text with hover brightening + 1 px underline
/// and an optional trailing chevron. Truncates with a measured ellipsis.
pub fn link(ui: &mut Ui, text: &str, size: f32, max_width: f32, chevron: bool) -> Response {
    let font = font_vt(size);
    let chev_size = (size * 0.62).max(10.0);
    let gap = 4.0;
    let reserve = if chevron { gap + chev_size } else { 0.0 };
    let galley = single_galley(ui.painter(), text, font.clone(), PURPLE_TEXT, (max_width - reserve).max(12.0));
    let width = (galley.size().x + reserve).min(max_width.max(12.0));
    let height = galley.size().y.max(chev_size) + 2.0;
    let (rect, response) = ui.allocate_exact_size(vec2(width, height), Sense::click());
    let t = ui
        .ctx()
        .animate_bool_with_time(response.id.with("hover"), response.hovered(), 0.09);
    let color = mix(PURPLE_TEXT, PURPLE_TEXT_HI, t);
    let painter = ui.painter();
    let gy = rect.center().y - galley.size().y * 0.5;
    let g = single_galley(painter, text, font, color, (max_width - reserve).max(12.0));
    let gw = g.size().x;
    painter.galley(pos2(rect.left(), gy), g, color);
    if t > 0.01 {
        let uy = (gy + galley.size().y - 1.0).min(rect.bottom());
        painter.line_segment(
            [pos2(rect.left(), uy), pos2(rect.left() + gw * t, uy)],
            Stroke::new(1.0, alpha(PURPLE_TEXT_HI, (200.0 * t) as u8)),
        );
    }
    if chevron {
        let cr = Rect::from_center_size(
            pos2(rect.left() + gw + gap + chev_size * 0.5, rect.center().y),
            Vec2::splat(chev_size),
        );
        paint_icon(painter, Icon::ChevronRight, cr, color, (chev_size * 0.10).clamp(1.25, 1.7));
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

// ---------------------------------------------------------------------------
// Tooltip
// ---------------------------------------------------------------------------

/// Styled hover tooltip: Silkscreen 9 uppercase on surface-3, radius 6.
pub fn tip(response: Response, text: impl Into<String>) -> Response {
    let text = text.into();
    let font = font_silks(9.0);
    response.on_hover_ui(move |ui| {
        egui::Frame::NONE
            .fill(SURFACE3)
            .stroke(Stroke::new(1.0, LINE3))
            .corner_radius(CornerRadius::same(6))
            .inner_margin(egui::Margin::symmetric(8, 5))
            .show(ui, |ui| {
                ui.add(egui::Label::new(RichText::new(text.to_uppercase()).font(font.clone()).color(TEXT_HI)));
            });
    })
}
