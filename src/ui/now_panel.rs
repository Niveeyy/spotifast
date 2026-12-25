//! The playing song beside the page: its cover, its words and who made it.

use egui::{Frame, Margin, Rect, UiBuilder, pos2, vec2};

use crate::app::{App, NowPlaying};
use crate::i18n::{Locale, gettext};
use crate::model::{Action, Loadable, Page};
use crate::session_reads::{Credit, Credits};
use crate::theme::{self, Icon};

use super::{lyrics, widgets};

/// How tall the words are in the column beside the page.
const LYRICS_HEIGHT: f32 = 300.0;
/// From this width on, as under the page of an upright window, the words
/// stand beside the song rather than under it.
const TWO_COLUMNS: f32 = 640.0;
/// The cover's side where the song's name stands beside it.
const SMALL_COVER: f32 = 168.0;
const COVER_RADIUS: f32 = 12.0;
const GAP: f32 = 14.0;

pub fn side_panel(app: &mut App, ui: &mut egui::Ui) {
    let palette = app.palette;
    let fit = super::yielding_panel(
        ui,
        "now-panel",
        theme::SIDE_PANEL_MIN_WIDTH..=560.0,
        app.settings.queue_width,
        ui.available_width() - super::topbar::least_width(ui.ctx()),
    );
    let panel = egui::Panel::right("now-panel")
        .resizable(true)
        .default_size(app.settings.queue_width)
        .size_range(fit.range.clone())
        .show_separator_line(false)
        .frame(
            Frame::new()
                .fill(palette.panel_fill(app.settings.accent_from_art))
                .inner_margin(Margin::symmetric(12, 12)),
        );
    let response = panel.show(ui, |ui| {
        // The panel sits where the Queue would, under the same controls.
        let window_controls =
            super::window_controls_reservation(ui.ctx(), true, false, ui.available_width());
        panel_contents(app, ui, window_controls.queue_top);
    });
    // It shares the Queue panel's width, so switching between the two never
    // moves the page.
    let rect = response.response.rect;
    super::panel_to_foot(app, ui, rect, rect.left() + 0.5);
    if (rect.width() - app.settings.queue_width).abs() > 1.0
        && super::panel_width_chosen(ui, "now-panel", &fit)
    {
        app.settings.queue_width = rect.width();
        app.actions.push(Action::SettingsChanged);
    }
}

/// The playing song as a panel, `top` points down to clear the window
/// buttons.
pub(super) fn panel_contents(app: &mut App, ui: &mut egui::Ui, top: f32) {
    let palette = app.palette;
    let locale = app.locale;
    // The panel is see-through and goes on behind the player: fading its rows
    // into a plain colour would draw a band across it.
    ui.spacing_mut().scroll.fade.strength = 0.0;
    ui.add_space(top);
    let mut close = false;
    egui::Sides::new().shrink_left().show(
        ui,
        |ui| {
            ui.add_space(4.0);
            theme::text(
                ui,
                gettext(locale, "Now playing"),
                theme::bold(16.0),
                palette.text,
            );
        },
        |ui| {
            close = theme::icon_button(
                ui,
                Icon::X,
                18.0,
                palette.secondary,
                palette.text,
                &gettext(locale, "Close"),
            )
            .clicked();
        },
    );
    if close {
        app.actions.push(Action::ToggleNowPanel);
    }
    ui.add_space(10.0);
    let Some(now) = app.now_playing() else {
        widgets::empty_state(
            ui,
            &palette,
            Icon::Music,
            &gettext(locale, "Nothing playing"),
            &gettext(locale, "Pick a song, album, or playlist"),
        );
        return;
    };
    let area = ui.available_rect_before_wrap();
    if area.width() < TWO_COLUMNS {
        scrolling(ui, |ui| {
            cover(app, ui, &now, ui.available_width());
            ui.add_space(12.0);
            names(app, ui, &now);
            ui.add_space(GAP);
            lyrics_card(app, ui, &now, None);
            credits_card(app, ui, &now);
        });
        return;
    }
    let middle = area.left() + area.width() * 0.45;
    let left = Rect::from_min_max(area.min, pos2(middle - GAP / 2.0, area.bottom()));
    let right = Rect::from_min_max(pos2(middle + GAP / 2.0, area.top()), area.max);
    let mut song = ui.new_child(UiBuilder::new().id_salt("now-song").max_rect(left));
    scrolling(&mut song, |ui| {
        ui.horizontal(|ui| {
            cover(app, ui, &now, SMALL_COVER);
            ui.add_space(6.0);
            ui.vertical(|ui| {
                ui.add_space(SMALL_COVER / 2.0 - 26.0);
                names(app, ui, &now);
            });
        });
        ui.add_space(GAP);
        credits_card(app, ui, &now);
    });
    let mut words = ui.new_child(UiBuilder::new().id_salt("now-words").max_rect(right));
    lyrics_card(app, &mut words, &now, Some(right.height()));
    ui.advance_cursor_after_rect(area);
}

fn scrolling(ui: &mut egui::Ui, add_contents: impl FnOnce(&mut egui::Ui)) {
    egui::ScrollArea::vertical()
        .id_salt("now-panel-scroll")
        .auto_shrink([false, false])
        // Keep the cards clear of the scroll bar.
        .content_margin(Margin {
            left: 0,
            right: 10,
            top: 0,
            bottom: 0,
        })
        .show(ui, add_contents);
}

fn cover(app: &App, ui: &mut egui::Ui, now: &NowPlaying, side: f32) {
    let (rect, _) = ui.allocate_exact_size(egui::Vec2::splat(side), egui::Sense::hover());
    widgets::playing_cover(
        ui,
        &app.palette,
        app.backend.art(),
        "now-panel",
        now.art_url.as_deref().or(now.art_small.as_deref()),
        rect,
        COVER_RADIUS,
    );
}

/// The title, which opens the album, and the artists, who open their pages.
fn names(app: &mut App, ui: &mut egui::Ui, now: &NowPlaying) {
    let palette = app.palette;
    let page = now
        .album_id
        .clone()
        .filter(|id| !id.is_empty())
        .map(Page::Album)
        .or_else(|| now.show_id.clone().map(Page::Show));
    ui.spacing_mut().item_spacing.y = 4.0;
    let title = theme::bold(20.0);
    if let Some(page) = page {
        if theme::link(ui, &now.title, title, palette.text).clicked() {
            app.actions.push(Action::Open(page));
        }
    } else {
        theme::text(ui, &now.title, title, palette.text);
    }
    let font = theme::regular(14.0);
    if now.artists.is_empty() {
        theme::text(ui, &now.subtitle, font, palette.secondary);
    } else {
        ui.horizontal_wrapped(|ui| {
            widgets::artist_links(ui, app, &now.artists, font, palette.secondary);
        });
    }
}

/// The words on a card of their own, `height` points tall, or as tall as
/// suits a column of cards.
fn lyrics_card(app: &mut App, ui: &mut egui::Ui, now: &NowPlaying, height: Option<f32>) {
    if now.is_episode {
        return;
    }
    let worded = matches!(&app.lyrics, Loadable::Loaded(Some(lyrics)) if !lyrics.instrumental);
    let height = height.unwrap_or(if worded { LYRICS_HEIGHT } else { 190.0 });
    let (rect, _) =
        ui.allocate_exact_size(vec2(ui.available_width(), height), egui::Sense::hover());
    ui.add_space(GAP);
    if !ui.is_rect_visible(rect) {
        // Out of sight the words are not followed: find the line again once
        // the card is back.
        app.lyrics_line_shown = None;
        return;
    }
    ui.painter().rect_filled(
        rect,
        egui::CornerRadius::same(widgets::SECTION_RADIUS),
        app.palette.section_fill(),
    );
    let mut card = ui.new_child(
        UiBuilder::new()
            .id_salt("now-lyrics")
            .max_rect(rect.shrink2(vec2(14.0, 12.0))),
    );
    lyrics::card_contents(app, &mut card);
}

fn credits_card(app: &mut App, ui: &mut egui::Ui, now: &NowPlaying) {
    if now.is_episode {
        return;
    }
    let palette = app.palette;
    let locale = app.locale;
    let loading = matches!(app.credits, Loadable::NotLoaded | Loadable::Loading);
    let credits = match &app.credits {
        Loadable::Loaded(credits) if !credits.groups.is_empty() => credits.clone(),
        // Spotify named nobody: the song's own artists are still known.
        _ => performers(now),
    };
    widgets::section(ui, &palette, |ui| {
        theme::text(
            ui,
            gettext(locale, "Credits"),
            theme::bold(16.0),
            palette.text,
        );
        ui.add_space(6.0);
        if loading {
            widgets::loading_row(ui, &palette, locale);
            return;
        }
        for group in &credits.groups {
            theme::text(
                ui,
                role(locale, &group.role),
                theme::regular(12.0),
                palette.secondary,
            );
            for person in &group.people {
                ui.horizontal_wrapped(|ui| {
                    widgets::artist_links(
                        ui,
                        app,
                        std::slice::from_ref(person),
                        theme::medium(14.0),
                        palette.text,
                    );
                });
            }
            ui.add_space(8.0);
        }
        if !credits.sources.is_empty() {
            // Translators: Keep {names} unchanged. It is who supplied the
            // credits, usually record companies.
            let source =
                gettext(locale, "Source: {names}").replace("{names}", &credits.sources.join(", "));
            ui.add(egui::Label::new(
                egui::RichText::new(source)
                    .font(theme::regular(12.0))
                    .color(palette.dim),
            ));
            ui.add_space(6.0);
        }
    });
}

fn performers(now: &NowPlaying) -> Credits {
    Credits {
        groups: vec![Credit {
            role: "Performers".into(),
            people: now.artists.clone(),
        }],
        sources: Vec::new(),
    }
}

/// Spotify's heading over a group of people, which it sends in English. One
/// this app does not know stays as it came.
fn role(locale: Locale, role: &str) -> String {
    match role {
        "Performers" => gettext(locale, "Performers").into_owned(),
        "Writers" => gettext(locale, "Writers").into_owned(),
        "Producers" => gettext(locale, "Producers").into_owned(),
        other => other.to_string(),
    }
}
