//! Left collapsible channels sidebar — favorites pinned at the top, followed
//! by live top streams from the directory.
//!
//! When closed (`sidebar_open == false`), this panel is not drawn and does no
//! background polling or refreshes.

use super::{LurkrApp, tooltip_exact};
use crate::images::ImageKind;
use crate::theme::{self, Icon};
use crate::twitch::TopChannel;
use egui::{
    Align, Color32, CornerRadius, CursorIcon, Frame, Layout, Margin, Rect, ScrollArea, Sense,
    Stroke, StrokeKind, Ui, Vec2, pos2, vec2,
};

pub(super) const SIDEBAR_W: f32 = 240.0;

impl LurkrApp {
    pub(super) fn draw_sidebar(&mut self, ui: &mut Ui) {
        let active_channel = match &self.view {
            super::View::Watch(watch) => Some(watch.channel.as_str()),
            _ => None,
        }
        .map(str::to_lowercase);

        let mut open_login: Option<String> = None;
        let mut toggle_fav: Option<String> = None;
        let mut close_clicked = false;
        let mut refresh_clicked = false;

        let fav_list = self.favorites.clone();
        let channels: Vec<TopChannel> = self.directory.channels.clone();
        let loading = self.directory.loading;

        egui::Panel::left("lurkr-sidebar")
            .exact_size(SIDEBAR_W)
            .resizable(false)
            .frame(Frame::NONE.fill(theme::CHAT0))
            .show(ui, |ui| {
                let rect = ui.max_rect();
                let painter = ui.painter().clone();
                // 1 px right divider.
                painter.rect_filled(
                    Rect::from_min_max(
                        pos2(rect.right() - 1.0, rect.top()),
                        pos2(rect.right(), rect.bottom()),
                    ),
                    0.0,
                    theme::LINE1,
                );

                // Header (44 px).
                let header_h = 44.0;
                let (header_rect, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), header_h), Sense::hover());
                painter.rect_filled(
                    Rect::from_min_max(
                        pos2(header_rect.left(), header_rect.bottom() - 1.0),
                        pos2(header_rect.right(), header_rect.bottom()),
                    ),
                    0.0,
                    theme::LINE1,
                );
                let title_galley = painter.layout_no_wrap(
                    "CHANNELS".to_string(),
                    theme::font_silks_bold(10.0),
                    theme::CREAM,
                );
                painter.galley(
                    pos2(
                        header_rect.left() + 12.0,
                        header_rect.center().y - title_galley.size().y * 0.5,
                    ),
                    title_galley,
                    theme::CREAM,
                );

                // Close button (right).
                let close_rect = Rect::from_center_size(
                    pos2(header_rect.right() - 20.0, header_rect.center().y),
                    vec2(26.0, 26.0),
                );
                let close_resp = ui.interact(
                    close_rect,
                    ui.scope_id().with("sidebar-close"),
                    Sense::click(),
                );
                if close_resp.hovered() {
                    painter.rect_filled(
                        close_rect,
                        CornerRadius::same(theme::R_XS),
                        theme::SURFACE2,
                    );
                }
                theme::paint_icon(
                    &painter,
                    Icon::Close,
                    Rect::from_center_size(close_rect.center(), Vec2::splat(13.0)),
                    if close_resp.hovered() {
                        theme::TEXT_HI
                    } else {
                        theme::TEXT_LO
                    },
                    1.6,
                );
                if tooltip_exact(
                    close_resp.on_hover_cursor(CursorIcon::PointingHand),
                    "Hide channels",
                )
                .clicked()
                {
                    close_clicked = true;
                }

                // Refresh button (left of close).
                let ref_rect = Rect::from_center_size(
                    pos2(close_rect.left() - 18.0, header_rect.center().y),
                    vec2(26.0, 26.0),
                );
                let ref_resp = ui.interact(
                    ref_rect,
                    ui.scope_id().with("sidebar-refresh"),
                    Sense::click(),
                );
                if ref_resp.hovered() {
                    painter.rect_filled(
                        ref_rect,
                        CornerRadius::same(theme::R_XS),
                        theme::SURFACE2,
                    );
                }
                theme::paint_icon(
                    &painter,
                    Icon::Refresh,
                    Rect::from_center_size(ref_rect.center(), Vec2::splat(13.0)),
                    if loading {
                        theme::PURPLE_TEXT
                    } else if ref_resp.hovered() {
                        theme::TEXT_HI
                    } else {
                        theme::TEXT_LO
                    },
                    1.5,
                );
                if tooltip_exact(
                    ref_resp.on_hover_cursor(CursorIcon::PointingHand),
                    "Refresh (auto every 30s)",
                )
                .clicked()
                {
                    refresh_clicked = true;
                }

                // Scrollable channel list.
                ScrollArea::vertical()
                    .id_salt("sidebar-scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.add_space(6.0);

                        // Split favorites from remaining live streams.
                        let mut live_favs: Vec<&TopChannel> = Vec::new();
                        let mut others: Vec<&TopChannel> = Vec::new();
                        for ch in &channels {
                            if fav_list.iter().any(|f| f.eq_ignore_ascii_case(&ch.login)) {
                                live_favs.push(ch);
                            } else {
                                others.push(ch);
                            }
                        }
                        let mut offline_favs: Vec<&String> = Vec::new();
                        for fav in &fav_list {
                            if !live_favs.iter().any(|c| c.login.eq_ignore_ascii_case(fav)) {
                                offline_favs.push(fav);
                            }
                        }

                        if !fav_list.is_empty() {
                            section_label(ui, "FAVORITES");
                            for ch in live_favs {
                                let is_active =
                                    active_channel.as_deref() == Some(ch.login.to_lowercase().as_str());
                                let (clicked, fav_clicked) =
                                    channel_row(ui, ch, true, is_active, &mut self.images);
                                if fav_clicked {
                                    toggle_fav = Some(ch.login.to_lowercase());
                                } else if clicked {
                                    open_login = Some(ch.login.clone());
                                }
                            }
                            for login in offline_favs {
                                let (clicked, fav_clicked) = offline_fav_row(ui, login);
                                if fav_clicked {
                                    toggle_fav = Some(login.to_lowercase());
                                } else if clicked {
                                    open_login = Some(login.clone());
                                }
                            }
                            ui.add_space(8.0);
                        }

                        section_label(ui, "TOP STREAMS");
                        if others.is_empty() && channels.is_empty() {
                            ui.horizontal(|ui| {
                                ui.add_space(12.0);
                                ui.label(theme::vt(
                                    17.0,
                                    theme::TEXT_LO,
                                    if loading {
                                        "Loading streams…"
                                    } else {
                                        "No live channels yet."
                                    },
                                ));
                            });
                        } else {
                            for ch in others {
                                let is_active =
                                    active_channel.as_deref() == Some(ch.login.to_lowercase().as_str());
                                let (clicked, fav_clicked) =
                                    channel_row(ui, ch, false, is_active, &mut self.images);
                                if fav_clicked {
                                    toggle_fav = Some(ch.login.to_lowercase());
                                } else if clicked {
                                    open_login = Some(ch.login.clone());
                                }
                            }
                        }

                        ui.add_space(10.0);
                    });
            });

        if close_clicked {
            self.sidebar_open = false;
        }
        if refresh_clicked {
            self.refresh_directory(true);
            self.sidebar_next_refresh =
                Some(std::time::Instant::now() + std::time::Duration::from_secs(30));
        }
        if let Some(login) = toggle_fav {
            self.toggle_favorite(&login);
        }
        if let Some(login) = open_login {
            self.open_channel(login, None);
        }
    }
}

fn section_label(ui: &mut Ui, text: &str) {
    Frame::NONE
        .inner_margin(Margin::symmetric(12, 4))
        .show(ui, |ui| {
            ui.label(theme::silks(9.0, theme::TEXT_LO, text));
        });
}

fn channel_row(
    ui: &mut Ui,
    ch: &TopChannel,
    is_fav: bool,
    is_active: bool,
    images: &mut crate::images::ImageCache,
) -> (bool, bool) {
    let w = ui.available_width() - 2.0;
    let h = 44.0;
    let (rect, row_resp) = ui.allocate_exact_size(vec2(w, h), Sense::click());
    let row_resp = row_resp.on_hover_cursor(CursorIcon::PointingHand);
    let hovered = row_resp.hovered();

    let heart_rect = Rect::from_center_size(pos2(rect.right() - 16.0, rect.center().y), vec2(22.0, 22.0));
    let heart_resp = ui
        .interact(
            heart_rect,
            ui.scope_id().with(("sidebar-fav", &ch.login)),
            Sense::click(),
        )
        .on_hover_cursor(CursorIcon::PointingHand);
    let any_hover = hovered || heart_resp.hovered();

    let painter = ui.painter();
    if is_active {
        painter.rect_filled(rect, CornerRadius::ZERO, theme::PURPLE_SOFT);
        painter.rect_filled(
            Rect::from_min_size(rect.min, vec2(2.0, h)),
            CornerRadius::ZERO,
            theme::VIOLET,
        );
    } else if any_hover {
        painter.rect_filled(rect, CornerRadius::ZERO, theme::SURFACE1);
    }

    // Avatar (28×28 circle).
    let av_rect = Rect::from_center_size(pos2(rect.left() + 24.0, rect.center().y), vec2(28.0, 28.0));
    if !ch.avatar_url.is_empty() {
        images.request(&ch.avatar_url, ImageKind::Avatar);
    }
    let tex = if ch.avatar_url.is_empty() {
        None
    } else {
        images.texture(&ch.avatar_url)
    };
    if let Some(tex) = tex {
        painter.image(
            tex.id(),
            av_rect,
            Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
            Color32::WHITE,
        );
    } else {
        painter.circle_filled(av_rect.center(), 14.0, theme::SURFACE2);
        let initial = ch
            .display_name
            .chars()
            .next()
            .unwrap_or('?')
            .to_uppercase()
            .to_string();
        let g = painter.layout_no_wrap(initial, theme::font_silks_bold(10.0), theme::CREAM);
        painter.galley(
            pos2(
                av_rect.center().x - g.size().x * 0.5,
                av_rect.center().y - g.size().y * 0.5,
            ),
            g,
            theme::CREAM,
        );
    }

    // Viewer count + red dot (right of name, left of heart).
    let viewers_str = crate::home::format_count(ch.viewers_count);
    let vw_g = painter.layout_no_wrap(viewers_str, theme::font_vt(15.0), theme::TEXT_MID);
    let right_limit = heart_rect.left() - 6.0;
    let vw_x = right_limit - vw_g.size().x;
    painter.galley(pos2(vw_x, rect.top() + 6.0), vw_g, theme::TEXT_MID);
    painter.circle_filled(pos2(vw_x - 6.0, rect.top() + 14.0), 3.0, theme::LIVE);

    // Display name & category.
    let text_left = av_rect.right() + 8.0;
    let name_max_w = (vw_x - 14.0 - text_left).max(32.0);
    let name_g = theme::single_galley(
        painter,
        &ch.display_name,
        theme::font_vt(18.0),
        theme::TEXT_HI,
        name_max_w,
    );
    painter.galley(pos2(text_left, rect.top() + 4.0), name_g, theme::TEXT_HI);

    let cat_max_w = (right_limit - text_left).max(32.0);
    let cat_g = theme::single_galley(
        painter,
        if ch.game.is_empty() {
            "Just Chatting"
        } else {
            &ch.game
        },
        theme::font_vt(14.0),
        theme::TEXT_LO,
        cat_max_w,
    );
    painter.galley(pos2(text_left, rect.top() + 23.0), cat_g, theme::TEXT_LO);

    // Heart button (always visible if favorited, otherwise on hover).
    if is_fav || any_hover {
        let color = if is_fav {
            theme::LIVE
        } else if heart_resp.hovered() {
            theme::LIVE_TEXT
        } else {
            theme::TEXT_LO
        };
        if is_fav {
            // Subtle tinted disc behind favorited heart.
            painter.circle_filled(heart_rect.center(), 9.0, theme::LIVE_SOFT);
        }
        theme::paint_icon(
            painter,
            Icon::Heart,
            Rect::from_center_size(heart_rect.center(), Vec2::splat(13.0)),
            color,
            if is_fav { 1.9 } else { 1.4 },
        );
    }

    let heart_clicked = heart_resp.clicked();
    let row_clicked = row_resp.clicked() && !heart_clicked;
    let _ = Layout::left_to_right(Align::Center);
    let _ = StrokeKind::Inside;
    let _ = Stroke::NONE;
    (row_clicked, heart_clicked)
}

fn offline_fav_row(ui: &mut Ui, login: &str) -> (bool, bool) {
    let w = ui.available_width() - 2.0;
    let h = 36.0;
    let (rect, row_resp) = ui.allocate_exact_size(vec2(w, h), Sense::click());
    let row_resp = row_resp.on_hover_cursor(CursorIcon::PointingHand);
    let heart_rect = Rect::from_center_size(pos2(rect.right() - 16.0, rect.center().y), vec2(22.0, 22.0));
    let heart_resp = ui
        .interact(
            heart_rect,
            ui.scope_id().with(("sidebar-fav-off", login)),
            Sense::click(),
        )
        .on_hover_cursor(CursorIcon::PointingHand);

    let painter = ui.painter();
    if row_resp.hovered() || heart_resp.hovered() {
        painter.rect_filled(rect, CornerRadius::ZERO, theme::SURFACE1);
    }
    painter.circle_filled(pos2(rect.left() + 24.0, rect.center().y), 11.0, theme::SURFACE2);
    let g = theme::single_galley(
        painter,
        login,
        theme::font_vt(17.0),
        theme::TEXT_LO,
        (heart_rect.left() - rect.left() - 48.0).max(32.0),
    );
    painter.galley(
        pos2(rect.left() + 42.0, rect.center().y - g.size().y * 0.5),
        g,
        theme::TEXT_LO,
    );
    painter.circle_filled(heart_rect.center(), 9.0, theme::LIVE_SOFT);
    theme::paint_icon(
        painter,
        Icon::Heart,
        Rect::from_center_size(heart_rect.center(), Vec2::splat(13.0)),
        theme::LIVE,
        1.9,
    );
    let heart_clicked = heart_resp.clicked();
    let row_clicked = row_resp.clicked() && !heart_clicked;
    (row_clicked, heart_clicked)
}
