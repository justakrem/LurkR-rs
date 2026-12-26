//! Native chat transcript renderer.
//!
//! Messages are laid out by hand so badges and emotes are inline image atoms,
//! word wrapping is natural, and usernames are never clipped or truncated.
//! Layouts are cached per message and only rebuilt when chat width, font size,
//! or the badge/timestamp toggles change.
//!
//! Visual language follows the "MIDNIGHT MASTER CONTROL" system: VT323 is the
//! editorial voice for every readable line (names, timestamps, bodies, system
//! notices); Silkscreen is reserved for chrome (the FIRST tag and the jump
//! pill). Semantic rows are marked by a flat full-width tint and a 2 px rail
//! instead of bubble cards or avatars.

use crate::chat::{ChatEvent, ChatMessage};
use crate::images::{ImageCache, ImageKind};
use crate::theme;
use egui::epaint::text::FontsView;
use egui::{
    Align2, Color32, CornerRadius, FontId, Galley, Painter, Rect, Sense, Stroke, StrokeKind,
    TextureHandle, Ui, pos2, vec2,
};
use std::collections::VecDeque;
use std::sync::Arc;

const MAX_ENTRIES: usize = 280;
const ENTRY_GAP: f32 = 4.0;

/// Transcript padding inside the scroll area (sides / top and bottom).
const SIDE_PAD: f32 = 14.0;
const V_PAD: f32 = 8.0;

/// Width of the semantic row rail and the gap between rail and message text.
const RAIL_W: f32 = 2.0;
const RAIL_GAP: f32 = 10.0;
/// Vertical breathing room inside tinted semantic rows.
const ROW_PAD_Y: f32 = 4.0;

/// Inline badge box edge (square, no frame).
const BADGE_SIZE: f32 = 18.0;
/// Reply preview: 2 px rail, then text starting `REPLY_TEXT_X` px into the row.
const REPLY_RAIL_W: f32 = 2.0;
const REPLY_TEXT_X: f32 = 8.0;

/// Distance scrolled away from the bottom before "jump to latest" appears.
const JUMP_DISTANCE: f32 = 40.0;
/// Tiny overshoot added when forcing the scroll offset to the bottom so the
/// offset clamps exactly onto `max_offset` (which re-arms stick-to-bottom).
const JUMP_OVERSHOOT: f32 = 0.25;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChatSize {
    Small,
    Medium,
    Large,
}

impl ChatSize {
    pub fn px(self) -> f32 {
        match self {
            Self::Small => 17.0,
            Self::Medium => 20.0,
            Self::Large => 23.0,
        }
    }

    pub fn short(self) -> &'static str {
        match self {
            Self::Small => "S",
            Self::Medium => "M",
            Self::Large => "L",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Small => Self::Medium,
            Self::Medium => Self::Large,
            Self::Large => Self::Small,
        }
    }
}

/// Flat row treatment for semantic entries: optional full-width tint and rail.
#[derive(Clone, Copy)]
struct RowStyle {
    fill: Option<Color32>,
    rail: Option<Color32>,
}

impl RowStyle {
    const NONE: Self = Self {
        fill: None,
        rail: None,
    };
}

/// Semantic colour pair for a row kind (readable text colour + saturated rail).
#[derive(Clone, Copy)]
struct Semantic {
    text: Color32,
    rail: Color32,
}

struct Entry {
    key: u64,
    message: Option<ChatMessage>,
    system: Option<SystemLine>,
    layout: Option<Layout>,
}

struct SystemLine {
    text: String,
    color: Color32,
    rail: Color32,
}

struct Layout {
    lines: Vec<Line>,
    /// Total allocated height, including the row's vertical padding.
    height: f32,
    /// Left offset of every line (rail + gap) inside the entry rect.
    indent: f32,
    pad_y: f32,
    row: RowStyle,
    /// Height of the reply-preview line, or 0.0 when there is no reply.
    reply_h: f32,
}

struct Line {
    height: f32,
    items: Vec<Item>,
}

struct Item {
    x: f32,
    w: f32,
    h: f32,
    atom: Atom,
}

enum Atom {
    Text {
        galley: Arc<Galley>,
        color: Color32,
        link: Option<String>,
    },
    Image {
        url: String,
        emote: bool,
    },
}

pub struct ChatView {
    entries: VecDeque<Entry>,
    next_key: u64,
    pub badges: bool,
    pub timestamps: bool,
    pub size: ChatSize,
    pub state: String,
    pub detail: String,
    /// Channel login shown in the empty state ("Connecting to #{channel} ...").
    pub channel: String,
    layout_key: Option<(i32, i32, bool, bool)>,
    /// Set when the jump pill is clicked; forces the scroll offset to the
    /// bottom for as many frames as it takes to land exactly there.
    jump_requested: bool,
    /// Last measured `content_height - viewport_height` of the transcript.
    last_max_offset: f32,
}

impl Default for ChatView {
    fn default() -> Self {
        Self::new()
    }
}

impl ChatView {
    pub fn new() -> Self {
        Self {
            entries: VecDeque::new(),
            next_key: 0,
            badges: true,
            timestamps: true,
            size: ChatSize::Medium,
            state: "connecting".to_string(),
            detail: "Connecting to chat...".to_string(),
            channel: String::new(),
            layout_key: None,
            jump_requested: false,
            last_max_offset: 0.0,
        }
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.layout_key = None;
        self.jump_requested = false;
        self.last_max_offset = 0.0;
    }

    pub fn message_count(&self) -> usize {
        self.entries.len()
    }

    pub fn handle(&mut self, event: ChatEvent, images: &mut ImageCache) {
        match event {
            ChatEvent::Status { state, detail } => {
                self.state = state;
                self.detail = detail;
            }
            ChatEvent::Message { message } => {
                let message = *message;
                for badge in &message.badges {
                    images.request(&badge.url, ImageKind::Badge);
                }
                for segment in &message.segments {
                    if segment.kind == "emote"
                        && let Some(url) = &segment.url
                    {
                        images.request(url, ImageKind::Emote);
                    }
                }
                self.push(Entry {
                    key: self.next_key,
                    message: Some(message),
                    system: None,
                    layout: None,
                });
            }
            ChatEvent::Clear { .. } => {
                self.clear();
            }
            ChatEvent::Timeout {
                login,
                display_name,
                duration,
            } => {
                self.entries.retain(|entry| {
                    entry
                        .message
                        .as_ref()
                        .is_none_or(|message| message.login != login)
                });
                let suffix = match duration {
                    Some(seconds) if seconds >= 60 => {
                        format!(" for {}m", (seconds + 59) / 60)
                    }
                    Some(seconds) => format!(" for {seconds}s"),
                    None => String::new(),
                };
                self.push_system(
                    format!("{display_name} was timed out{suffix}."),
                    theme::LIVE_TEXT,
                    theme::LIVE,
                );
            }
            ChatEvent::Delete { id } => {
                self.entries.retain(|entry| {
                    entry
                        .message
                        .as_ref()
                        .is_none_or(|message| message.id != id)
                });
            }
            ChatEvent::Notice { text } => {
                self.push_system(text, theme::AMBER, theme::AMBER);
            }
            ChatEvent::RoomState { .. } => {}
        }
    }

    fn push(&mut self, entry: Entry) {
        self.next_key = self.next_key.wrapping_add(1);
        self.entries.push_back(entry);
        while self.entries.len() > MAX_ENTRIES {
            self.entries.pop_front();
        }
    }

    fn push_system(&mut self, text: String, color: Color32, rail: Color32) {
        self.push(Entry {
            key: self.next_key,
            message: None,
            system: Some(SystemLine { text, color, rail }),
            layout: None,
        });
    }

    pub fn ui(&mut self, ui: &mut Ui, images: &ImageCache) {
        let outer_w = ui.available_width().max(40.0);
        // Reserve the solid scrollbar's lane unconditionally so wrapping does
        // not churn when the bar appears or its show animation is in flight.
        let bar_reserve = ui.spacing().scroll.allocated_width().max(0.0);
        let content_w = (outer_w - SIDE_PAD * 2.0 - bar_reserve).max(40.0);
        let layout_width = ((content_w / 4.0).floor() * 4.0).max(40.0);
        let px = self.size.px();
        let key = (
            (layout_width * 4.0) as i32,
            (px * 10.0) as i32,
            self.badges,
            self.timestamps,
        );
        if self.layout_key != Some(key) {
            self.layout_key = Some(key);
            for entry in &mut self.entries {
                entry.layout = None;
            }
        }
        let rebuild = self.entries.iter().any(|entry| entry.layout.is_none());
        if rebuild {
            let badges = self.badges;
            let timestamps = self.timestamps;
            let ctx = ui.ctx();
            ctx.fonts_mut(|fonts| {
                for entry in &mut self.entries {
                    if entry.layout.is_none() {
                        entry.layout = Some(build_entry(
                            entry,
                            fonts,
                            layout_width,
                            px,
                            badges,
                            timestamps,
                        ));
                    }
                }
            });
        }

        let outer_rect = ui.available_rect_before_wrap();
        if self.entries.is_empty() {
            self.jump_requested = false;
        }

        // The design system forbids gradients; switch off egui's scroll-edge
        // fade (default strength 0.5 in egui 0.38) for this transcript only.
        ui.spacing_mut().scroll.fade.strength = 0.0;

        let mut scroll = egui::ScrollArea::vertical()
            .id_salt(("chat-transcript", self.size as u8))
            .auto_shrink([false, false])
            .stick_to_bottom(true)
            .content_margin(egui::Margin::symmetric(SIDE_PAD as i8, V_PAD as i8));
        if self.jump_requested {
            scroll = scroll.vertical_scroll_offset(self.last_max_offset + JUMP_OVERSHOOT);
        }

        let output = scroll.show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let width = ui.available_width().max(40.0);
            if self.entries.is_empty() {
                let avail = ui.available_size();
                let (rect, _) = ui.allocate_exact_size(avail, Sense::hover());
                if ui.is_rect_visible(rect) {
                    paint_empty(ui.painter(), rect, &self.channel);
                }
                return;
            }
            for entry in &self.entries {
                let Some(layout) = &entry.layout else {
                    continue;
                };
                let height = layout.height + ENTRY_GAP;
                let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
                if !ui.is_rect_visible(rect) {
                    continue;
                }
                paint_entry(ui, rect, entry, layout, images, px);
            }
        });

        let offset_y = output.state.clamped_offset().y;
        let max_offset = (output.content_size.y - output.inner_rect.height()).max(0.0);
        let dist_bottom = (max_offset - offset_y).max(0.0);
        self.last_max_offset = max_offset;

        if self.jump_requested {
            if offset_y >= max_offset {
                // The forced offset clamped onto the bottom this frame; egui
                // has re-armed stick-to-bottom, so stop forcing.
                self.jump_requested = false;
            } else {
                // Content grew between frames (or the wheel fought the jump):
                // aim at the freshly measured bottom on the next frame.
                self.last_max_offset = max_offset;
                ui.ctx().request_repaint();
            }
        }

        let scrolled_up = dist_bottom > JUMP_DISTANCE;
        if scrolled_up
            && !self.entries.is_empty()
            && !self.jump_requested
            && outer_rect.is_positive()
            && jump_pill(ui, outer_rect, self.size)
        {
            self.jump_requested = true;
            ui.ctx().request_repaint();
        }
    }
}

/// Empty-state slate, centered horizontally and sitting ~70 px below the top
/// of the transcript area.
fn paint_empty(painter: &Painter, rect: Rect, channel: &str) {
    let cx = rect.center().x;
    let icon_rect = Rect::from_min_size(pos2(cx - 16.0, rect.top() + 62.0), vec2(32.0, 32.0));
    theme::paint_icon(
        painter,
        theme::Icon::ChatWait,
        icon_rect,
        theme::PURPLE_TEXT,
        1.6,
    );

    let max_w = (rect.width() - 16.0).max(40.0);
    let title_font = FontId::new(24.0, theme::chat_family());
    let title = theme::single_galley(
        painter,
        "Waiting for chat…",
        title_font,
        theme::TEXT_HI,
        max_w,
    );
    let title_y = icon_rect.bottom() + 12.0;
    let title_h = title.size().y;
    painter.galley(
        pos2(cx - title.size().x * 0.5, title_y),
        title,
        theme::TEXT_HI,
    );

    let login = channel.trim().trim_start_matches('#').trim();
    let sub_font = FontId::new(19.0, theme::chat_family());
    // Two short centered lines so the compact (300 px) rail never has to
    // chop "native IRC" mid-word with an ellipsis.
    let line1 = if login.is_empty() {
        "Connecting to chat".to_string()
    } else {
        format!("Connecting to #{login}")
    };
    let line2 = "over native IRC.";
    let g1 = theme::single_galley(painter, &line1, sub_font.clone(), theme::TEXT_LO, max_w);
    let g2 = theme::single_galley(painter, line2, sub_font, theme::TEXT_LO, max_w);
    let y1 = title_y + title_h + 4.0;
    painter.galley(
        pos2(cx - g1.size().x * 0.5, y1),
        g1.clone(),
        theme::TEXT_LO,
    );
    painter.galley(
        pos2(cx - g2.size().x * 0.5, y1 + g1.size().y + 1.0),
        g2,
        theme::TEXT_LO,
    );
}

/// Paints the "JUMP TO LATEST" pill at the bottom-center of `area` (about
/// 14 px above its bottom edge) and reports whether it was clicked. Painted
/// after the scroll area so it sits on top of the transcript.
fn jump_pill(ui: &Ui, area: Rect, size: ChatSize) -> bool {
    const PILL_H: f32 = 28.0;
    const PILL_BOTTOM_GAP: f32 = 14.0;
    const PILL_PAD_X: f32 = 12.0;
    const ICON_SIZE: f32 = 12.0;
    const ICON_GAP: f32 = 6.0;

    let painter = ui.painter();
    let galley = painter.layout_no_wrap(
        "JUMP TO LATEST".to_string(),
        FontId::new(9.0, theme::silks_family()),
        theme::TEXT_HI,
    );
    let pill_w = PILL_PAD_X * 2.0 + ICON_SIZE + ICON_GAP + galley.size().x;
    let x = area.left() + ((area.width() - pill_w) * 0.5).max(4.0);
    let pill_rect = Rect::from_min_size(
        pos2(x, area.bottom() - PILL_BOTTOM_GAP - PILL_H),
        vec2(pill_w, PILL_H),
    );
    let response = ui.interact(
        pill_rect,
        ui.make_persistent_id(("chat-jump-latest", size as u8)),
        Sense::click(),
    );

    let radius = theme::pill_radius();
    painter.rect_filled(pill_rect, radius, theme::SURFACE3);
    painter.rect_stroke(
        pill_rect,
        radius,
        Stroke::new(1.0, theme::LINE3),
        StrokeKind::Inside,
    );
    let icon_rect = Rect::from_center_size(
        pos2(
            pill_rect.left() + PILL_PAD_X + ICON_SIZE * 0.5,
            pill_rect.center().y,
        ),
        vec2(ICON_SIZE, ICON_SIZE),
    );
    theme::paint_icon(
        painter,
        theme::Icon::ChevronDown,
        icon_rect,
        theme::TEXT_HI,
        1.3,
    );
    painter.galley(
        pos2(
            icon_rect.right() + ICON_GAP,
            pill_rect.center().y - galley.size().y * 0.5,
        ),
        galley,
        theme::TEXT_HI,
    );

    let clicked = response.clicked();
    response.on_hover_cursor(egui::CursorIcon::PointingHand);
    clicked
}

fn paint_entry(
    ui: &Ui,
    rect: Rect,
    entry: &Entry,
    layout: &Layout,
    images: &ImageCache,
    px: f32,
) {
    let painter = ui.painter();
    let content = Rect::from_min_size(rect.min, vec2(rect.width(), layout.height));

    if let Some(fill) = layout.row.fill {
        painter.rect_filled(content, CornerRadius::ZERO, fill);
    }
    if let Some(rail) = layout.row.rail {
        painter.rect_filled(
            Rect::from_min_size(content.min, vec2(RAIL_W, content.height())),
            CornerRadius::same(2),
            rail,
        );
    }

    let origin_x = rect.left() + layout.indent;
    let mut y = rect.top() + layout.pad_y;

    // Reply preview rail: spans the first (reply) line of the entry.
    if layout.reply_h > 0.0 {
        let top = y + 3.0;
        let bottom = y + layout.reply_h - 3.0;
        if bottom > top {
            painter.rect_filled(
                Rect::from_min_max(pos2(origin_x, top), pos2(origin_x + REPLY_RAIL_W, bottom)),
                CornerRadius::same(1),
                theme::LINE3,
            );
        }
    }

    let mut item_index: u64 = 0;
    for line in &layout.lines {
        for item in &line.items {
            let item_rect = Rect::from_min_size(
                pos2(origin_x + item.x, y + (line.height - item.h) * 0.5),
                vec2(item.w, item.h),
            );
            match &item.atom {
                Atom::Text {
                    galley,
                    color,
                    link,
                } => {
                    let pos = pos2(
                        origin_x + item.x,
                        y + (line.height - galley.size().y) * 0.5,
                    );
                    painter.galley(pos, Arc::clone(galley), *color);
                    if let Some(link) = link {
                        let hit = Rect::from_min_size(pos, galley.size());
                        let response = ui.interact(
                            hit,
                            ui.make_persistent_id(("chat-link", entry.key, item_index)),
                            Sense::click(),
                        );
                        if response.clicked() {
                            ui.ctx().open_url(egui::OpenUrl::new_tab(link.clone()));
                        }
                        response.on_hover_cursor(egui::CursorIcon::PointingHand);
                    }
                }
                Atom::Image { url, emote } => {
                    paint_image(ui, item_rect, url, *emote, images, px);
                }
            }
            item_index += 1;
        }
        y += line.height;
    }
}

fn paint_image(
    ui: &Ui,
    rect: Rect,
    url: &str,
    emote: bool,
    images: &ImageCache,
    px: f32,
) {
    let painter = ui.painter();
    if let Some(texture) = images.texture(url) {
        let size = fitted_size(rect, texture);
        let dst = Rect::from_center_size(rect.center(), size);
        painter.image(
            texture.id(),
            dst,
            Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
            Color32::WHITE,
        );
    } else if !emote {
        // Badge placeholder: quiet dot, never a bordered box.
        painter.rect_filled(
            rect.shrink(3.0),
            CornerRadius::same(2),
            theme::alpha(theme::TEXT_LO, 36),
        );
    } else {
        // Emote placeholder: flat surface tile with a VT323 question mark.
        painter.rect_filled(rect, CornerRadius::same(2), theme::SURFACE2);
        painter.text(
            rect.center(),
            Align2::CENTER_CENTER,
            "?",
            FontId::new((px * 0.65).max(8.0), theme::chat_family()),
            theme::TEXT_LO,
        );
    }
}

fn fitted_size(box_rect: Rect, texture: &TextureHandle) -> egui::Vec2 {
    let [width, height] = texture.resolution();
    let texture_size = vec2(width as f32, height as f32);
    if texture_size.x <= 0.0 || texture_size.y <= 0.0 {
        return box_rect.size();
    }
    let scale = (box_rect.width() / texture_size.x)
        .min(box_rect.height() / texture_size.y);
    texture_size * scale
}

fn build_entry(
    entry: &Entry,
    fonts: &mut FontsView<'_>,
    width: f32,
    px: f32,
    badges: bool,
    timestamps: bool,
) -> Layout {
    let row = row_style(entry);
    let indent = if row.rail.is_some() {
        RAIL_W + RAIL_GAP
    } else {
        0.0
    };
    let pad_y = if row.fill.is_some() { ROW_PAD_Y } else { 0.0 };
    let text_width = (width - indent).max(24.0);
    let space_w = space_width(fonts, px);
    let mut builder = Builder::new(text_width, px * 1.2, space_w);
    let mut reply_h = 0.0;
    if let Some(system) = &entry.system {
        add_paragraph(
            fonts,
            &mut builder,
            &system.text,
            px * 0.95,
            system.color,
        );
    } else if let Some(message) = &entry.message {
        reply_h = build_message(fonts, &mut builder, message, px, badges, timestamps);
    }
    let mut layout = builder.into_layout();
    layout.height += pad_y * 2.0;
    layout.indent = indent;
    layout.pad_y = pad_y;
    layout.row = row;
    layout.reply_h = reply_h;
    layout
}

/// Builds one message entry and returns the height of its reply-preview line
/// (0.0 when the message is not a reply).
fn build_message(
    fonts: &mut FontsView<'_>,
    b: &mut Builder,
    message: &ChatMessage,
    px: f32,
    badges: bool,
    timestamps: bool,
) -> f32 {
    let name_color = user_color(message);
    let kind = message.kind.as_deref();
    let announce = kind == Some("announcement");
    let announce_text = announcement_text(
        message
            .announce_color
            .as_deref()
            .and_then(theme::parse_color)
            .unwrap_or(theme::PURPLE),
    );
    let semantic_text = message_semantic(message)
        .map(|semantic| semantic.text)
        .unwrap_or(theme::TEXT_MID);
    let body_color = if message.action {
        name_color
    } else {
        theme::CHAT_BODY
    };
    let has_system_text = message
        .system_text
        .as_deref()
        .is_some_and(|text| !text.trim().is_empty());
    let system_only = has_system_text && message.segments.is_empty();

    if system_only {
        let text = message.system_text.as_deref().unwrap_or_default();
        add_paragraph(fonts, b, text, px * 0.95, semantic_text);
        return 0.0;
    }

    let mut reply_h = 0.0;

    if let Some(reply) = &message.reply {
        let reply_px = px * 0.85;
        let reply_font = FontId::new(reply_px, theme::chat_family());
        let body = clamp_reply_body(&reply.body);
        let line = format!("replying to @{}: {}", reply.display_name, body);
        let max_w = (b.width - REPLY_TEXT_X).max(reply_px * 4.0);
        let fitted = fit_single_line(fonts, &line, reply_font.clone(), max_w);
        let galley = fonts.layout_no_wrap(fitted, reply_font, theme::TEXT_LO);
        let size = galley.size();
        b.x = REPLY_TEXT_X;
        b.add_tight(
            Atom::Text {
                galley,
                color: theme::TEXT_LO,
                link: None,
            },
            size.x,
            size.y,
        );
        b.hard_break();
        reply_h = b.lines.last().map(|line| line.height).unwrap_or(0.0);
    }

    if has_system_text {
        let text = message.system_text.as_deref().unwrap_or_default();
        add_paragraph(fonts, b, text, px * 0.95, semantic_text);
        b.hard_break();
    }

    if timestamps {
        let stamp = format_timestamp(message.timestamp);
        if !stamp.is_empty() {
            add_tight_text(fonts, b, &stamp, px * 0.85, theme::TEXT_LO);
            b.x += 6.0;
        }
    }

    if badges {
        for badge in &message.badges {
            b.add_tight(
                Atom::Image {
                    url: badge.url.clone(),
                    emote: false,
                },
                BADGE_SIZE,
                BADGE_SIZE,
            );
            b.x += 2.0;
        }
    }

    if message.first {
        let font = FontId::new(9.0, theme::silks_bold_family());
        let galley = fonts.layout_no_wrap("FIRST".to_string(), font, theme::AMBER);
        let size = galley.size();
        b.add_tight(
            Atom::Text {
                galley,
                color: theme::AMBER,
                link: None,
            },
            size.x,
            size.y,
        );
        b.x += 4.0;
    }

    if message.action {
        add_tight_text(fonts, b, "*", px, name_color);
        b.x += 4.0;
    }

    let name_galley = fonts.layout_no_wrap(
        message.display_name.clone(),
        FontId::new(px, theme::chat_family()),
        name_color,
    );
    let name_w = name_galley.size().x;
    let name_h = name_galley.size().y;
    b.add_tight(
        Atom::Text {
            galley: name_galley,
            color: name_color,
            link: None,
        },
        name_w,
        name_h,
    );
    if !message.action {
        add_tight_text(fonts, b, ":", px, theme::TEXT_LO);
    }

    b.pending_space = true;

    for segment in &message.segments {
        match segment.kind.as_str() {
            "emote" => {
                let size = px * 1.3;
                b.pending_space = b.x > 0.0 && !b.items.is_empty();
                b.add(
                    Atom::Image {
                        url: segment.url.clone().unwrap_or_default(),
                        emote: true,
                    },
                    size,
                    size,
                );
            }
            "link" => {
                b.pending_space = b.x > 0.0 && !b.items.is_empty();
                add_words(
                    fonts,
                    b,
                    &segment.text,
                    px,
                    theme::PURPLE_TEXT,
                    segment.url.clone(),
                );
            }
            _ => {
                let color = if announce {
                    announce_text
                } else {
                    body_color
                };
                b.pending_space = b.x > 0.0 && !b.items.is_empty();
                add_words(fonts, b, &segment.text, px, color, None);
            }
        }
    }

    if let Some(bits) = message.bits {
        b.pending_space = true;
        add_text(fonts, b, &format!("+{bits}"), px * 0.95, theme::AMBER, None);
    }

    reply_h
}

/// Collapses a reply body to one clean line and caps it at ~42 chars.
fn clamp_reply_body(body: &str) -> String {
    let collapsed = body
        .replace(['\n', '\r', '\t'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    const LIMIT: usize = 42;
    if collapsed.chars().count() > LIMIT {
        let mut out: String = collapsed.chars().take(LIMIT).collect();
        out.push('…');
        out
    } else {
        collapsed
    }
}

/// Ensures `text` fits on a single line of `max_width`, cutting at a measured
/// character boundary and appending `…` when it must be shortened.
fn fit_single_line(
    fonts: &mut FontsView<'_>,
    text: &str,
    font: FontId,
    max_width: f32,
) -> String {
    let full = fonts.layout_no_wrap(text.to_string(), font.clone(), theme::TEXT_LO);
    if full.size().x <= max_width {
        return text.to_string();
    }
    let chars: Vec<char> = text.chars().collect();
    let mut lo = 0usize;
    let mut hi = chars.len();
    while lo < hi {
        let mid = (lo + hi + 1) / 2;
        let mut candidate: String = chars[..mid].iter().collect();
        candidate.push('…');
        let width = fonts
            .layout_no_wrap(candidate, font.clone(), theme::TEXT_LO)
            .size()
            .x;
        if width <= max_width {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    let mut out: String = chars[..lo].iter().collect();
    while out.ends_with(' ') {
        out.pop();
    }
    out.push('…');
    out
}

fn add_words(
    fonts: &mut FontsView<'_>,
    b: &mut Builder,
    text: &str,
    px: f32,
    color: Color32,
    link: Option<String>,
) {
    for (line_index, line) in text.split('\n').enumerate() {
        if line_index > 0 {
            b.hard_break();
        }
        for word in line.split_whitespace() {
            b.pending_space = b.x > 0.0 && !b.items.is_empty();
            add_text(fonts, b, word, px, color, link.clone());
        }
    }
}

fn add_paragraph(
    fonts: &mut FontsView<'_>,
    b: &mut Builder,
    text: &str,
    px: f32,
    color: Color32,
) {
    for (line_index, line) in text.split('\n').enumerate() {
        if line_index > 0 {
            b.hard_break();
        }
        for word in line.split_whitespace() {
            b.pending_space = b.x > 0.0 && !b.items.is_empty();
            add_text(fonts, b, word, px, color, None);
        }
    }
}

fn add_tight_text(
    fonts: &mut FontsView<'_>,
    b: &mut Builder,
    text: &str,
    px: f32,
    color: Color32,
) {
    let font = FontId::new(px, theme::chat_family());
    let galley = fonts.layout_no_wrap(text.to_string(), font, color);
    let size = galley.size();
    b.add_tight(
        Atom::Text {
            galley,
            color,
            link: None,
        },
        size.x,
        size.y,
    );
}

fn add_text(
    fonts: &mut FontsView<'_>,
    b: &mut Builder,
    text: &str,
    px: f32,
    color: Color32,
    link: Option<String>,
) {
    let font = FontId::new(px, theme::chat_family());
    let galley = fonts.layout_no_wrap(text.to_string(), font.clone(), color);
    let width = galley.size().x;
    let height = galley.size().y;
    if width <= b.width + 0.5 || b.width <= 1.0 {
        b.add(
            Atom::Text {
                galley,
                color,
                link,
            },
            width,
            height,
        );
        return;
    }

    // Very long unbroken text (URLs, emote spam) is split into measured chunks
    // that fit the column instead of painting outside the chat.
    let chars: Vec<char> = text.chars().collect();
    let mut start = 0usize;
    while start < chars.len() {
        let remaining = chars.len() - start;
        let mut lo = 1usize;
        let mut hi = remaining;
        let mut best = 1usize;
        while lo <= hi {
            let mid = (lo + hi) / 2;
            let piece: String = chars[start..start + mid].iter().collect();
            let fits = fonts
                .layout_no_wrap(piece, font.clone(), color)
                .size()
                .x
                <= b.width + 0.5;
            if fits {
                best = mid;
                lo = mid + 1;
            } else if mid == 1 {
                break;
            } else {
                hi = mid - 1;
            }
        }
        let piece: String = chars[start..start + best].iter().collect();
        let galley = fonts.layout_no_wrap(piece, font.clone(), color);
        let size = galley.size();
        b.add(
            Atom::Text {
                galley,
                color,
                link: link.clone(),
            },
            size.x,
            size.y,
        );
        start += best;
    }
}

/// Width of a word space in the chat face at `px`, measured from the font.
fn space_width(fonts: &mut FontsView<'_>, px: f32) -> f32 {
    let font = FontId::new(px, theme::chat_family());
    let spaced = fonts
        .layout_no_wrap("n n".to_string(), font.clone(), Color32::WHITE)
        .size()
        .x;
    let tight = fonts
        .layout_no_wrap("nn".to_string(), font, Color32::WHITE)
        .size()
        .x;
    (spaced - tight).clamp(2.0, px.max(2.0))
}

struct Builder {
    width: f32,
    base_h: f32,
    lines: Vec<Line>,
    items: Vec<Item>,
    x: f32,
    max_h: f32,
    pending_space: bool,
    space_w: f32,
}

impl Builder {
    fn new(width: f32, base_h: f32, space_w: f32) -> Self {
        Self {
            width,
            base_h,
            lines: Vec::new(),
            items: Vec::new(),
            x: 0.0,
            max_h: 0.0,
            pending_space: false,
            space_w,
        }
    }

    fn add(&mut self, atom: Atom, w: f32, h: f32) {
        let space = if self.x > 0.0 && self.pending_space {
            self.space_w
        } else {
            0.0
        };
        if self.x > 0.0 && self.x + space + w > self.width + 0.5 {
            self.finish();
        } else {
            self.x += space;
        }
        self.push(atom, w, h);
    }

    fn add_tight(&mut self, atom: Atom, w: f32, h: f32) {
        self.pending_space = false;
        if self.x > 0.0 && self.x + w > self.width + 0.5 {
            self.finish();
        }
        self.push(atom, w, h);
    }

    fn push(&mut self, atom: Atom, w: f32, h: f32) {
        self.pending_space = false;
        self.items.push(Item {
            x: self.x,
            w,
            h,
            atom,
        });
        self.x += w;
        self.max_h = self.max_h.max(h);
    }

    fn hard_break(&mut self) {
        self.finish();
    }

    fn finish(&mut self) {
        if self.items.is_empty() {
            self.x = 0.0;
            self.max_h = 0.0;
            self.pending_space = false;
            return;
        }
        let height = self.max_h.max(self.base_h);
        self.lines.push(Line {
            height,
            items: std::mem::take(&mut self.items),
        });
        self.x = 0.0;
        self.max_h = 0.0;
        self.pending_space = false;
    }

    fn into_layout(mut self) -> Layout {
        self.finish();
        let height = self.lines.iter().map(|line| line.height).sum::<f32>();
        Layout {
            lines: self.lines,
            height,
            indent: 0.0,
            pad_y: 0.0,
            row: RowStyle::NONE,
            reply_h: 0.0,
        }
    }
}

fn user_color(message: &ChatMessage) -> Color32 {
    theme::parse_color(&message.color).unwrap_or_else(|| fallback_color(&message.login))
}

fn fallback_color(login: &str) -> Color32 {
    const PALETTE: [Color32; 12] = [
        Color32::from_rgb(0xff, 0x6b, 0x6b),
        Color32::from_rgb(0x6b, 0xa8, 0xff),
        Color32::from_rgb(0x67, 0xff, 0x9a),
        Color32::from_rgb(0xff, 0xd1, 0x66),
        Color32::from_rgb(0xc4, 0x92, 0xff),
        Color32::from_rgb(0x5f, 0xe3, 0xe3),
        Color32::from_rgb(0xff, 0x92, 0x4b),
        Color32::from_rgb(0xff, 0x7a, 0xc8),
        Color32::from_rgb(0x9a, 0xe8, 0x5a),
        Color32::from_rgb(0x7f, 0x9d, 0xff),
        Color32::from_rgb(0xe3, 0xe3, 0xe3),
        Color32::from_rgb(0xff, 0xb3, 0x86),
    ];
    let hash = login.bytes().fold(0u32, |hash, byte| {
        hash.wrapping_mul(31).wrapping_add(u32::from(byte))
    });
    PALETTE[(hash as usize) % PALETTE.len()]
}

/// Lightened announcement tint that stays readable on the dark transcript.
fn announcement_text(color: Color32) -> Color32 {
    theme::mix(color, Color32::WHITE, 0.35)
}

/// Semantic colour pair for a message kind, or `None` for ordinary chat.
fn message_semantic(message: &ChatMessage) -> Option<Semantic> {
    let kind = message.kind.as_deref()?;
    let semantic = match kind {
        "sub" | "resub" | "subgift" | "submysterygift" | "raid" | "bitsbadgetier"
        | "viewermilestone" | "modiversary" | "socialsharingbadge" => Semantic {
            text: theme::PURPLE_TEXT,
            rail: theme::PURPLE,
        },
        "announcement" => {
            let color = message
                .announce_color
                .as_deref()
                .and_then(theme::parse_color)
                .unwrap_or(theme::PURPLE);
            Semantic {
                text: announcement_text(color),
                rail: color,
            }
        }
        "highlighted" => Semantic {
            text: theme::CHAT_BODY,
            rail: theme::VIOLET,
        },
        "timeout" | "ban" => Semantic {
            text: theme::LIVE_TEXT,
            rail: theme::LIVE,
        },
        "notice" | "warning" => Semantic {
            text: theme::AMBER,
            rail: theme::AMBER,
        },
        "system" => Semantic {
            text: theme::TEXT_MID,
            rail: theme::TEXT_MID,
        },
        _ => return None,
    };
    Some(semantic)
}

/// Flat row treatment for an entry: highlights use a solid purple-soft wash
/// with a violet rail; other semantic rows use a 6% tint of their rail colour.
fn row_style(entry: &Entry) -> RowStyle {
    if let Some(system) = &entry.system {
        return RowStyle {
            fill: Some(theme::alpha(system.rail, 16)),
            rail: Some(system.rail),
        };
    }
    let Some(message) = &entry.message else {
        return RowStyle::NONE;
    };
    if message.kind.as_deref() == Some("highlighted") {
        return RowStyle {
            fill: Some(theme::PURPLE_SOFT),
            rail: Some(theme::VIOLET),
        };
    }
    match message_semantic(message) {
        Some(semantic) => RowStyle {
            fill: Some(theme::alpha(semantic.rail, 16)),
            rail: Some(semantic.rail),
        },
        None => RowStyle::NONE,
    }
}

fn format_timestamp(timestamp_ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(timestamp_ms)
        .map(|time| {
            time.with_timezone(&chrono::Local)
                .format("%H:%M")
                .to_string()
        })
        .unwrap_or_default()
}
