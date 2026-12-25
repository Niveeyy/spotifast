//! `--demo-show local-playlist`, `local-album` and `local-artist`: songs from
//! a local files folder in their playlist, on their album and on their
//! artist's page. The README's pictures come from these
//! (`.github/scripts/readme-screenshots.py`), so every artist, album and
//! listener shown is invented.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use super::{artist, image, page, play_here};
use crate::api::models::{Album, ArtistRef, PlayableItem, Track};
use crate::app::{App, LocalFiles, local_file_key};
use crate::local_player::{LocalLibraryIndex, LocalTrackMeta, format_local_uri};
use crate::model::{ArtistPage, DiscographyFilter, Loadable, Page, PagedList};

const FOLDER: &str = "/home/you/Music";
const ARTIST: &str = "Velvetroot Drift";
const ARTIST_ID: &str = "local-demo-artist";

/// Local albums by [`ARTIST`]: name, year, cover seed and songs.
const LOCAL_ALBUMS: &[(&str, &str, u32, &[&str])] = &[
    (
        "Greenhouse Tapes",
        "2026",
        772,
        &[
            "Paper Moon Static",
            "Glasshouse",
            "Slow Copper",
            "Night Bus Choir",
            "Fern Radio",
            "Low Tide Letters",
            "Window Seat",
            "Last Light, First Train",
        ],
    ),
    (
        "Live at the Boathouse",
        "2025",
        753,
        &[
            "Glasshouse (Live)",
            "Harbour Lamps (Live)",
            "Fern Radio (Live)",
            "Encore",
        ],
    ),
    (
        "Harbour Lamps (Demos)",
        "2024",
        754,
        &[
            "Harbour Lamps (Demo)",
            "Tin Roof (Demo)",
            "Cartwheel (Demo)",
        ],
    ),
    (
        "Remixes, Vol. 1",
        "2023",
        755,
        &[
            "Slow Copper (Night Mix)",
            "Window Seat (Dub)",
            "Cartwheel (Extended)",
        ],
    ),
];

/// Local songs with no album tag.
const LOCAL_SONGS: &[(&str, u32)] = &[("Kitchen Demo", 756), ("Voice Memo 14", 757)];

/// Invented stand-ins for the sample artists and their albums, in order.
const ARTISTS: [&str; 8] = [
    "Marlow & Fen",
    "Kite Season",
    "Ada Lumen",
    "The Quiet Rooms",
    "Orchid Freight",
    "Solenne",
    "Paper Harbour",
    "North Pier",
];
const ALBUMS: [&str; 8] = [
    "Soft Machinery",
    "Long Way Down to the Sea",
    "Lantern Year",
    "Rooms We Left",
    "Cargo",
    "Minor Weather",
    "Folded Maps",
    "Signal Fires",
];

fn index_of(id: Option<&str>, prefix: &str) -> usize {
    id.and_then(|id| id.strip_prefix(prefix))
        .and_then(|number| number.parse::<usize>().ok())
        .unwrap_or_default()
}

fn rename_artist(artist: &mut ArtistRef) {
    artist.name = ARTISTS[index_of(artist.id.as_deref(), "art") % ARTISTS.len()].into();
}

fn rename_album(album: &mut Album) {
    album.name = ALBUMS[index_of(Some(&album.id), "alb") % ALBUMS.len()].into();
    album.artists.iter_mut().for_each(rename_artist);
}

fn rename_track(track: &mut Track) {
    track.artists.iter_mut().for_each(rename_artist);
    if let Some(album) = &mut track.album {
        rename_album(album);
    }
}

fn meta(title: &str, album: Option<(&str, &str)>, number: usize, seed: u32) -> LocalTrackMeta {
    let seconds = 172 + (number as u64 * 47) % 150;
    let album_name = album.map(|(name, _)| name);
    let uri = format_local_uri(ARTIST, album_name.unwrap_or_default(), title, seconds);
    LocalTrackMeta {
        uri_key: local_file_key(&uri),
        uri,
        path: PathBuf::from(FOLDER)
            .join(album_name.unwrap_or("Singles"))
            .join(format!("{number:02} {title}.flac")),
        title: title.into(),
        artist_raw: ARTIST.into(),
        artists: vec![ARTIST.into()],
        album_artist: Some(ARTIST.into()),
        album: album_name.map(str::to_owned),
        disc_number: Some(1),
        track_number: Some(number as u32),
        year: album.map(|(_, year)| year.to_owned()),
        duration_ms: seconds as u32 * 1000,
        art_url: image(seed)[0].url.clone(),
    }
}

fn library() -> Vec<LocalTrackMeta> {
    let albums = LOCAL_ALBUMS.iter().flat_map(|(name, year, seed, songs)| {
        songs
            .iter()
            .enumerate()
            .map(|(index, title)| meta(title, Some((name, year)), index + 1, *seed))
    });
    let songs = LOCAL_SONGS
        .iter()
        .enumerate()
        .map(|(index, (title, seed))| meta(title, None, index + 1, *seed));
    albums.chain(songs).collect()
}

/// Fills the demo with a local files folder, plays one of its songs, and
/// opens the page `surface` names.
pub(super) fn show(app: &mut App, surface: &str) {
    let files = library();
    app.settings.local_files_folder = Some(FOLDER.into());
    let paths: HashMap<String, PathBuf> = files
        .iter()
        .map(|file| (file.uri_key.clone(), file.path.clone()))
        .collect();
    let found = LocalFiles::with_extra(Default::default(), paths);
    app.local_files = Some((FOLDER.into(), Arc::new(found)));
    app.local_index = Arc::new(LocalLibraryIndex::build(files.clone()));
    app.local_artist_ids
        .insert(ARTIST.to_lowercase(), Some(ARTIST_ID.into()));
    let ids: Vec<String> = app.local_index.albums.keys().cloned().collect();
    for id in &ids {
        app.populate_local_album_page(id);
    }

    // Nothing typed in the search box.
    app.search = Default::default();

    // The listener and the sample artists, under invented names.
    if let Some(user) = &mut app.user {
        user.display_name = Some("Robin".into());
    }
    if let Loadable::Loaded(playlists) = &mut app.library.playlists {
        for playlist in playlists {
            if playlist.owner.id.as_deref() == Some("demo") {
                playlist.owner.display_name = Some("Robin".into());
            }
        }
    }
    for (index, artist) in app.library.artists.items.iter_mut().enumerate() {
        artist.name = ARTISTS[index % ARTISTS.len()].into();
    }
    for saved in &mut app.library.albums.items {
        rename_album(&mut saved.album);
    }

    let local_track = |app: &App, title: &str| {
        let file = files.iter().find(|file| file.title == title).unwrap();
        let album = app
            .local_index
            .uri_to_album
            .get(&file.uri_key)
            .and_then(|id| app.local_index.albums.get(id))
            .map(|album| album.to_model_album(&|name| app.local_artist_id(name)));
        file.to_model_track(album.as_ref(), &|name| app.local_artist_id(name))
    };
    let playing = local_track(app, "Glasshouse");

    // Local songs among the playlist's streamed ones.
    let rows = [
        (1, playing.clone()),
        (3, local_track(app, "Harbour Lamps (Demo)")),
        (6, local_track(app, "Slow Copper (Night Mix)")),
    ];
    if let Some(playlist_page) = app.playlist_pages.get_mut("pl1") {
        if let Loadable::Loaded(playlist) = &mut playlist_page.playlist {
            playlist.owner.display_name = Some("Robin".into());
        }
        for item in &mut playlist_page.items.items {
            if let Some(PlayableItem::Track(track)) = &mut item.item {
                rename_track(track);
            }
        }
        for (row, track) in rows {
            if let Some(item) = playlist_page.items.items.get_mut(row) {
                item.is_local = true;
                item.item = Some(PlayableItem::Track(track));
            }
        }
        playlist_page.items.revision += 1;
    }

    // The artist's page, with releases of their own above the local ones.
    let mut shown = artist(0);
    shown.id = ARTIST_ID.into();
    shown.uri = format!("spotify:artist:{ARTIST_ID}");
    shown.name = ARTIST.into();
    let mut releases = PagedList::default();
    releases.absorb(
        0,
        page(
            ["Cartwheel", "Tin Roof", "Harbour Lamps"]
                .iter()
                .enumerate()
                .map(|(index, name)| {
                    let mut album = super::album(index);
                    album.id = format!("{ARTIST_ID}-{index}");
                    album.uri = format!("spotify:album:{}", album.id);
                    album.name = (*name).into();
                    album.images = image(760 + index as u32);
                    album.release_date = Some((2025 - index).to_string());
                    album
                })
                .collect(),
        ),
    );
    let popular = ["Harbour Lamps", "Tin Roof", "Cartwheel"]
        .iter()
        .enumerate()
        .map(|(index, name)| {
            let mut track = super::track(index);
            track.name = (*name).into();
            track.artists = vec![ArtistRef {
                id: Some(ARTIST_ID.into()),
                name: ARTIST.into(),
                uri: Some(format!("spotify:artist:{ARTIST_ID}")),
            }];
            if let Some(album) = &mut track.album {
                album.name = (*name).into();
                album.images = image(762 - index as u32);
            }
            track
        })
        .collect();
    let mut artist_page = ArtistPage {
        artist: Loadable::Loaded(shown),
        top_tracks: Loadable::Loaded(popular),
        related: Loadable::Loaded(Vec::new()),
        ..ArtistPage::default()
    };
    artist_page
        .albums
        .insert(DiscographyFilter::All.groups().into(), releases);
    app.artist_pages.insert(ARTIST_ID.into(), artist_page);

    if let Some(remote) = &mut app.remote {
        remote.state.item = Some(PlayableItem::Track(playing.clone()));
    }
    app.saved.insert(playing.uri.clone(), true);
    play_here(app);
    app.local.playback = crate::player::Playback::Playing;
    // Read the cover's colours, as a change of song does, for the gradient.
    if let Some(now) = app.now_playing() {
        app.tint_for(now.art_small.or(now.art_url).as_deref());
    }

    let album_id = app
        .local_index
        .uri_to_album
        .get(&local_file_key(&playing.uri))
        .cloned();
    app.open(match (surface, album_id) {
        ("local-album", Some(id)) => Page::Album(id),
        ("local-artist", _) => Page::Artist(ARTIST_ID.into()),
        _ => Page::Playlist("pl1".into()),
    });
}
