//! The saved episodes' page. The other shelves of the library are pages of
//! `super::sidebar`.

use crate::app::App;
use crate::i18n::gettext;
use crate::model::Page;
use crate::theme::{self, Icon};

use super::widgets;

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let palette = app.palette;
    ui.add_space(8.0);
    let locale = app.locale;
    theme::text(
        ui,
        gettext(locale, "Episodes"),
        theme::bold(28.0),
        palette.text,
    );
    ui.add_space(14.0);
    widgets::virtual_rows(
        ui,
        app.library.episodes.items.len(),
        super::show::EPISODE_ROW_HEIGHT,
        |ui, index| {
            // Release the library borrow with one visible row's copy,
            // rather than copying the whole list before virtualizing.
            let episode = app.library.episodes.items[index].episode.clone();
            super::show::episode_row(app, ui, &episode, None);
        },
    );
    let list = &app.library.episodes;
    let (loading, error, can_load, empty) = (
        list.loading,
        list.error.clone(),
        list.can_load_more(),
        list.items.is_empty() && list.loaded_once,
    );
    if !app.network_reachable && empty {
        widgets::empty_state(
            ui,
            &palette,
            Icon::WifiOff,
            &gettext(locale, "You're offline"),
            &gettext(
                locale,
                "Vaultify will reconnect automatically when your connection returns.",
            ),
        );
        return;
    }
    if loading {
        ui.add_space(8.0);
        widgets::loading_row(ui, &palette, locale);
    }
    if let Some(error) = error {
        widgets::error_row(ui, app, &error, Some(Page::Episodes));
    }
    if empty && !loading {
        widgets::empty_state(
            ui,
            &palette,
            Icon::Bookmark,
            &gettext(locale, "No saved episodes"),
            &gettext(locale, "Saved episodes appear here."),
        );
    }
    widgets::load_more_when_near_end(ui, app, Page::Episodes, can_load && !loading);
}
