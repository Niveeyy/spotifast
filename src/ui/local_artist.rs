//! The page of one of the listener's own artist profiles, and the dialog
//! that makes and changes them. See [`crate::artist_profile`].

use std::sync::Arc;

use crate::api::models::PlayableItem;
use crate::app::App;
use crate::i18n::{Locale, gettext, ngettext};
use crate::local_player::LocalAlbum;
use crate::model::{Action, ArtistDraft, Dialog, Page, RowContext, TableItem};
use crate::theme::{self, Icon};

use super::collection::{
    Hero, HeroArt, Table, ViewOptions, hero, hero_images, prepare_table_view, remember_table_items,
    songs_and_duration, table, table_items_hit, total_duration,
};
use super::widgets;

/// The side of the picture in the profile's dialog.
const DIALOG_PICTURE: f32 = 96.0;

fn album_count(locale: Locale, count: usize) -> String {
    ngettext(
        locale,
        // Translators: {count} is the number of albums.
        "{count} album",
        "{count} albums",
        u32::try_from(count).unwrap_or(u32::MAX),
    )
    .replace("{count}", &count.to_string())
}

fn song_count(locale: Locale, count: usize) -> String {
    ngettext(
        locale,
        "{n} song",
        "{n} songs",
        u32::try_from(count).unwrap_or(u32::MAX),
    )
    .replace("{n}", &count.to_string())
}

/// Draws the page of the profile whose artist id is `page_id`.
pub fn show(app: &mut App, ui: &mut egui::Ui, page_id: &str) {
    let locale = app.locale;
    let palette = app.palette;
    let Some(profile) = app.artist_profile(page_id).cloned() else {
        widgets::empty_state(
            ui,
            &palette,
            Icon::User,
            &gettext(locale, "This artist profile was deleted"),
            &gettext(locale, "Your music files are still where they were."),
        );
        return;
    };
    let artist = app.profile_artist(&profile);
    let music = app
        .artist_music
        .get(&profile.id)
        .cloned()
        .unwrap_or_default();

    let key = Page::Artist(page_id.to_string());
    let revision = app.artist_music_revision;
    let names = app.user_names_revision;
    let items = if let Some(items) = table_items_hit(app, &key, revision, revision, names) {
        items
    } else {
        let rows: Vec<TableItem> = app
            .artist_profile_tracks(&profile.id)
            .into_iter()
            .map(|track| (PlayableItem::Track(track), None, None))
            .collect();
        remember_table_items(app, key.clone(), revision, revision, names, rows)
    };

    let mut byline = Vec::new();
    if !music.albums.is_empty() {
        byline.push((album_count(locale, music.albums.len()), None));
    }
    if !items.is_empty() {
        let count = u32::try_from(items.len()).unwrap_or(u32::MAX);
        byline.push((
            songs_and_duration(locale, count, total_duration(&items)),
            None,
        ));
    }
    // Translators: under an artist profile's name; nobody else can see it.
    byline.push((gettext(locale, "Only on this computer").into_owned(), None));
    hero(
        app,
        ui,
        Hero {
            images: hero_images(&artist.images, None, false, HeroArt::of(app)),
            album_uri: None,
            liked: false,
            kind: gettext(locale, "Your artist profile"),
            title: &artist.name,
            description: None,
            byline,
            byline_tooltip: None,
            avatar: None,
            round: true,
        },
    );
    actions(app, ui, &profile.id, &artist.uri, !items.is_empty());

    if items.is_empty() {
        let body = if app.settings.local_files_folder().is_none() {
            gettext(
                locale,
                "Choose the folder with your music under Edit profile.",
            )
        } else {
            gettext(
                locale,
                "Songs appear here when their tags name this artist, or when they are in the profile's folder.",
            )
        };
        widgets::empty_state(
            ui,
            &palette,
            Icon::Music,
            &gettext(locale, "No songs yet"),
            &body,
        );
        return;
    }

    if !music.albums.is_empty() {
        theme::section_title(ui, &palette, &gettext(locale, "Albums"));
        ui.add_space(8.0);
        albums(app, ui, &music.albums);
        ui.add_space(20.0);
    }

    theme::section_title(ui, &palette, &gettext(locale, "Songs"));
    ui.add_space(4.0);
    let sort = app.table_sorts.get(&key).copied();
    prepare_table_view(
        ui,
        app,
        &key,
        &items,
        ViewOptions {
            needle: "",
            sort,
            plays_shown_rows: true,
        },
        revision,
    );
    let uris: Arc<[String]> = items
        .iter()
        .map(|(item, _, _)| item.uri().to_string())
        .collect::<Vec<_>>()
        .into();
    table(
        app,
        ui,
        Table {
            items: &items,
            row_offset: 0,
            pagination: None,
            context: RowContext::View {
                uris,
                context_uri: artist.uri,
                editable_playlist: None,
            },
            editable_playlist_name: None,
            show_album: true,
            show_cover: true,
            show_added: false,
            show_added_by: false,
            show_plays: false,
            page: key,
            loading: false,
            error: None,
            can_load_more: false,
            filter: "",
            items_revision: revision,
            plays_shown_rows: true,
        },
    );
}

fn actions(app: &mut App, ui: &mut egui::Ui, id: &str, uri: &str, playable: bool) {
    let palette = app.palette;
    let locale = app.locale;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 18.0;
        if playable {
            let here = app.playing_context_uri().as_deref() == Some(uri);
            let playing = here && app.believed_playing();
            let (icon, label) = if playing {
                (Icon::PauseFilled, gettext(locale, "Pause"))
            } else {
                (Icon::PlayFilled, gettext(locale, "Play"))
            };
            if app.play_pending(uri) {
                theme::circle_spinner(
                    ui,
                    56.0,
                    palette.accent,
                    palette.on_accent,
                    &gettext(locale, "Starting…"),
                );
            } else if theme::circle_button(
                ui,
                icon,
                56.0,
                palette.accent,
                palette.accent_hover,
                palette.on_accent,
                &label,
            )
            .clicked()
            {
                app.actions.push(if here {
                    Action::TogglePlay
                } else {
                    Action::PlayContext {
                        uri: uri.to_string(),
                        offset_uri: None,
                        offset_index: None,
                    }
                });
            }
            if theme::icon_button(
                ui,
                Icon::Shuffle,
                26.0,
                palette.secondary,
                palette.text,
                &gettext(locale, "Shuffle play"),
            )
            .clicked()
            {
                app.actions.push(Action::ShufflePlay(uri.to_string()));
            }
        }
        if theme::pill_button(ui, &palette, &gettext(locale, "Edit profile"), false).clicked() {
            app.actions
                .push(Action::EditArtistProfile(Some(id.to_string())));
        }
    });
    ui.add_space(20.0);
}

/// Cards of local albums, as an artist page shows them.
pub(super) fn albums(app: &mut App, ui: &mut egui::Ui, albums: &[LocalAlbum]) {
    let locale = app.locale;
    widgets::grid(ui, |ui| {
        for album in albums {
            let count = song_count(locale, album.tracks.len());
            let subtitle = match &album.year {
                Some(year) => format!("{year} • {count}"),
                None => count,
            };
            let context_here = app.playing_context_uri().as_deref() == Some(album.uri.as_str());
            let playing_here = context_here && app.believed_playing();
            let card = widgets::card(
                ui,
                app,
                album.art_url.as_deref(),
                &album.name,
                &subtitle,
                widgets::CardCover::square(playing_here),
            );
            if card.play {
                app.actions.push(if context_here {
                    Action::TogglePlay
                } else {
                    Action::PlayContext {
                        uri: album.uri.clone(),
                        offset_uri: None,
                        offset_index: None,
                    }
                });
            }
            if card.clicked {
                app.actions
                    .push(Action::Open(Page::Album(album.id.clone())));
            }
        }
    });
}

/// The button on the Artists page that makes a profile.
pub(super) fn new_button(app: &mut App, ui: &mut egui::Ui) {
    let label = gettext(app.locale, "New artist profile");
    if theme::soft_button(ui, &app.palette, Some(Icon::Plus), &label, false)
        .on_hover_text(gettext(
            app.locale,
            "A page of your own for the music files you made",
        ))
        .clicked()
    {
        app.actions.push(Action::EditArtistProfile(None));
    }
}

fn heading(ui: &mut egui::Ui, palette: &theme::Palette, text: &str) {
    ui.add_space(12.0);
    theme::text(ui, text, theme::medium(13.0), palette.secondary);
}

fn note(ui: &mut egui::Ui, palette: &theme::Palette, text: &str) {
    ui.add(
        egui::Label::new(
            egui::RichText::new(text)
                .font(theme::regular(13.0))
                .color(palette.secondary),
        )
        .wrap(),
    );
}

/// The dialog that makes a profile or changes one.
pub(super) fn dialog(app: &mut App, ui: &mut egui::Ui) {
    let palette = app.palette;
    let locale = app.locale;
    let pictures = app.dirs.artist_pictures_dir();
    let Some(Dialog::ArtistProfile(draft)) = &mut app.dialog else {
        return;
    };
    let title = if draft.existing {
        gettext(locale, "Edit profile")
    } else {
        gettext(locale, "New artist profile")
    };
    theme::text(ui, title, theme::bold(20.0), palette.text);
    ui.add_space(12.0);
    let index = Arc::clone(&app.local_index);
    let mut actions = Vec::new();
    egui::ScrollArea::vertical()
        .max_height((ui.ctx().content_rect().height() - 210.0).max(100.0))
        .show(ui, |ui| {
            picture_row(
                ui,
                locale,
                &palette,
                draft,
                &pictures,
                app.backend.art(),
                &mut actions,
            );
            if let Some(error) = &draft.error {
                ui.add_space(6.0);
                ui.add(egui::Label::new(egui::RichText::new(error).color(palette.text)).wrap());
            }
            heading(ui, &palette, &gettext(locale, "Artist name"));
            super::dialogs::text_field(
                ui,
                &palette,
                locale,
                "artist-profile-name",
                &mut draft.profile.name,
                &gettext(locale, "Name"),
                true,
            );
            heading(ui, &palette, &gettext(locale, "Other names in your files"));
            alias_row(ui, locale, &palette, draft);
            heading(ui, &palette, &gettext(locale, "Folder with your music"));
            folder_row(ui, locale, &palette, draft, &mut actions);
            let (albums, songs) = draft.profile.count(&index);
            if songs > 0 {
                ui.add_space(12.0);
                let mut found = song_count(locale, songs);
                if albums > 0 {
                    found = format!("{} • {found}", album_count(locale, albums));
                }
                // Translators: {music} is "3 albums • 27 songs", say.
                let text = gettext(locale, "Found so far: {music}").replace("{music}", &found);
                theme::text(ui, text, theme::medium(13.0), palette.accent);
            }
        });
    ui.add_space(20.0);
    let ready = !draft.profile.name.trim().is_empty() && draft.choosing.is_none();
    let id = draft.profile.id.clone();
    ui.horizontal(|ui| {
        if draft.existing {
            let label = if draft.confirm_delete {
                // Translators: the second press of a Delete button deletes.
                gettext(locale, "Really delete?")
            } else {
                gettext(locale, "Delete profile")
            };
            if theme::soft_button(ui, &palette, Some(Icon::Trash), &label, false)
                .on_hover_text(gettext(locale, "Your music files are not deleted"))
                .clicked()
            {
                if draft.confirm_delete {
                    actions.push(Action::DeleteArtistProfile(id));
                }
                draft.confirm_delete = true;
            }
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let save = if draft.existing {
                gettext(locale, "Save")
            } else {
                gettext(locale, "Create")
            };
            ui.add_enabled_ui(ready, |ui| {
                if theme::pill_button(ui, &palette, &save, true).clicked() {
                    actions.push(Action::SaveArtistProfile);
                }
            });
            if theme::pill_button(ui, &palette, &gettext(locale, "Cancel"), false).clicked() {
                actions.push(Action::CloseDialog);
            }
        });
    });
    app.actions.extend(actions);
}

fn picture_row(
    ui: &mut egui::Ui,
    locale: Locale,
    palette: &theme::Palette,
    draft: &mut ArtistDraft,
    pictures: &std::path::Path,
    art: &crate::images::ArtLoader,
    actions: &mut Vec<Action>,
) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 16.0;
        let (rect, response) =
            ui.allocate_exact_size(egui::Vec2::splat(DIALOG_PICTURE), egui::Sense::click());
        let label = if draft.profile.picture.is_some() {
            gettext(locale, "Change picture")
        } else {
            gettext(locale, "Choose picture")
        };
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), label.as_ref())
        });
        let url = draft
            .profile
            .picture
            .as_ref()
            .map(|file| crate::local_tags::art_url(&pictures.join(file)));
        widgets::paint_cover(
            ui,
            palette,
            url.as_deref(),
            rect,
            DIALOG_PICTURE / 2.0,
            Icon::User,
            Some(art),
        );
        let mut choose = response.clicked();
        ui.vertical(|ui| {
            ui.add_space(18.0);
            if draft.choosing.is_some() {
                theme::spinner(ui, 18.0, palette.accent);
                return;
            }
            choose |= theme::pill_button(ui, palette, &label, false).clicked();
            ui.add_space(6.0);
            if draft.profile.picture.is_some() {
                if theme::soft_button(
                    ui,
                    palette,
                    Some(Icon::X),
                    &gettext(locale, "Remove picture"),
                    false,
                )
                .clicked()
                {
                    draft.profile.picture = None;
                }
            } else {
                note(
                    ui,
                    palette,
                    &gettext(locale, "Without one, your newest album's cover shows."),
                );
            }
        });
        if choose {
            actions.push(Action::ChooseArtistPicture);
        }
    });
}

fn alias_row(ui: &mut egui::Ui, locale: Locale, palette: &theme::Palette, draft: &mut ArtistDraft) {
    let mut gone = None;
    if !draft.profile.aliases.is_empty() {
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            for (index, alias) in draft.profile.aliases.iter().enumerate() {
                if theme::soft_button(ui, palette, Some(Icon::X), alias, false)
                    .on_hover_text(gettext(locale, "Remove"))
                    .clicked()
                {
                    gone = Some(index);
                }
            }
        });
        ui.add_space(4.0);
    }
    if let Some(index) = gone {
        draft.profile.aliases.remove(index);
    }
    let field = super::dialogs::text_field(
        ui,
        palette,
        locale,
        "artist-profile-alias",
        &mut draft.alias,
        &gettext(locale, "Type a name and press Enter"),
        false,
    );
    if field.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter)) {
        let alias = std::mem::take(&mut draft.alias);
        draft.profile.add_alias(&alias);
        field.request_focus();
    }
}

fn folder_row(
    ui: &mut egui::Ui,
    locale: Locale,
    palette: &theme::Palette,
    draft: &mut ArtistDraft,
    actions: &mut Vec<Action>,
) {
    if let Some(folder) = draft.profile.folder.clone() {
        ui.add(
            egui::Label::new(
                egui::RichText::new(&folder)
                    .font(theme::regular(14.0))
                    .color(palette.text),
            )
            .truncate(),
        )
        .on_hover_text(&folder);
        ui.add_space(4.0);
    }
    ui.horizontal(|ui| {
        let choose = if draft.profile.folder.is_some() {
            gettext(locale, "Change folder")
        } else {
            gettext(locale, "Choose folder")
        };
        if theme::soft_button(ui, palette, None, &choose, false).clicked() {
            actions.push(Action::ChooseArtistFolder);
        }
        if draft.profile.folder.is_some()
            && theme::soft_button(
                ui,
                palette,
                Some(Icon::X),
                &gettext(locale, "Remove folder"),
                false,
            )
            .clicked()
        {
            draft.profile.folder = None;
        }
    });
    ui.add_space(4.0);
    note(
        ui,
        palette,
        &gettext(
            locale,
            "Every song in it counts as yours. Where tags are missing, the file name becomes the title and the subfolder the album. Your files are never changed.",
        ),
    );
}
