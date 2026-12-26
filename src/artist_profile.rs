//! The listener's own artist profiles: a name and picture they choose, kept
//! only on this computer, that gathers their own local files (their own
//! productions, say) the way an artist page does.
//!
//! A profile owns every local song credited to its name or to another name
//! it lists, and every song in the folder it names. Files in that folder may
//! lack tags: see [`crate::local_player::OwnFolder`].

use std::collections::HashSet;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::api::models::{Artist, Image};
use crate::local_player::{LocalAlbum, LocalLibraryIndex, LocalTrackMeta, OwnFolder};

/// Marks a profile's artist id, which never collides with a Spotify one.
pub const ID_PREFIX: &str = "local-artist:";
/// Context URI prefix for playing everything a profile holds.
pub const URI_PREFIX: &str = "spotifast-local-artist:";

/// The side of the square picture kept for a profile.
const PICTURE_SIDE: u32 = 640;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ArtistProfile {
    /// Random, so renaming the profile keeps its page.
    pub id: String,
    pub name: String,
    /// Other names the files credit the same artist by.
    pub aliases: Vec<String>,
    /// Every song in this folder and its subfolders is the artist's.
    pub folder: Option<String>,
    /// File name of the picture in the app's own pictures folder.
    pub picture: Option<String>,
}

fn normalized(name: &str) -> String {
    name.trim().to_lowercase()
}

impl ArtistProfile {
    /// A new profile with an id of its own and nothing else.
    pub fn new() -> Self {
        Self {
            id: format!("{:016x}", rand::random::<u64>()),
            ..Self::default()
        }
    }

    /// The id its artist page opens by.
    pub fn page_id(&self) -> String {
        format!("{ID_PREFIX}{}", self.id)
    }

    pub fn uri(&self) -> String {
        format!("{URI_PREFIX}{}", self.id)
    }

    /// Whether `name` is this artist's, ignoring case.
    pub fn is_called(&self, name: &str) -> bool {
        let name = normalized(name);
        !name.is_empty()
            && std::iter::once(&self.name)
                .chain(&self.aliases)
                .any(|own| normalized(own) == name)
    }

    pub fn folder(&self) -> Option<PathBuf> {
        self.folder
            .as_deref()
            .filter(|folder| !folder.trim().is_empty())
            .map(PathBuf::from)
    }

    /// Adds another name unless the profile already goes by it.
    pub fn add_alias(&mut self, name: &str) {
        let name = name.trim();
        if !name.is_empty() && !self.is_called(name) {
            self.aliases.push(name.to_string());
        }
    }

    fn made(&self, track: &LocalTrackMeta) -> bool {
        self.folder()
            .is_some_and(|folder| track.path.starts_with(folder))
            || track.artists.iter().any(|artist| self.is_called(artist))
            || self.is_called(&track.artist_raw)
            || track
                .album_artist
                .as_deref()
                .is_some_and(|artist| self.is_called(artist))
    }

    /// How many albums and songs [`Self::music`] would hold.
    pub fn count(&self, index: &LocalLibraryIndex) -> (usize, usize) {
        let mut albums = HashSet::new();
        let mut songs = 0;
        for track in index.uri_to_meta.values().filter(|track| self.made(track)) {
            songs += 1;
            albums.extend(index.uri_to_album.get(&track.uri_key));
        }
        (albums.len(), songs)
    }

    /// The profile's songs among the local files.
    pub fn music(&self, index: &LocalLibraryIndex) -> Music {
        let mut albums: Vec<LocalAlbum> = index
            .albums
            .values()
            .filter(|album| album.tracks.iter().any(|track| self.made(track)))
            .cloned()
            .collect();
        // Newest first, those without a year last, then by name.
        albums.sort_by(|a, b| {
            b.year
                .cmp(&a.year)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
                .then_with(|| a.id.cmp(&b.id))
        });
        let mut singles: Vec<LocalTrackMeta> = index
            .uri_to_meta
            .values()
            .filter(|track| !index.uri_to_album.contains_key(&track.uri_key) && self.made(track))
            .cloned()
            .collect();
        singles.sort_by(|a, b| {
            a.title
                .to_lowercase()
                .cmp(&b.title.to_lowercase())
                .then_with(|| a.path.cmp(&b.path))
        });
        let songs = albums
            .iter()
            .flat_map(|album| &album.tracks)
            .filter(|track| self.made(track))
            .chain(&singles)
            .cloned()
            .collect();
        Music {
            albums,
            singles: singles.len(),
            songs,
        }
    }

    /// The artist its page and card draw. `pictures` is where pictures are
    /// kept; without one, the newest album's cover stands in.
    pub fn artist(&self, pictures: &Path, music: &Music) -> Artist {
        let url = self
            .picture
            .as_ref()
            .map(|file| crate::local_tags::art_url(&pictures.join(file)))
            .or_else(|| music.albums.iter().find_map(|album| album.art_url.clone()));
        Artist {
            id: self.page_id(),
            name: self.name.clone(),
            uri: self.uri(),
            images: url
                .into_iter()
                .map(|url| Image {
                    url,
                    width: None,
                    height: None,
                })
                .collect(),
            ..Artist::default()
        }
    }
}

/// What a profile holds.
#[derive(Clone, Debug, Default)]
pub struct Music {
    pub albums: Vec<LocalAlbum>,
    /// How many songs belong to no album.
    pub singles: usize,
    /// The artist's own songs, album by album and then those without one.
    pub songs: Vec<LocalTrackMeta>,
}

/// The folders whose untagged files are filled in, with whose they are.
pub fn own_folders(profiles: &[ArtistProfile]) -> Vec<OwnFolder> {
    profiles
        .iter()
        .filter_map(|profile| {
            Some(OwnFolder {
                path: profile.folder()?,
                artist: profile.name.trim().to_string(),
            })
        })
        .collect()
}

/// The `spotify:artist:` URI of an artist id, or a profile's own.
pub fn artist_uri(id: &str) -> String {
    match id.strip_prefix(ID_PREFIX) {
        Some(profile) => format!("{URI_PREFIX}{profile}"),
        None => format!("spotify:artist:{id}"),
    }
}

/// Reads a chosen picture, cuts its middle square out, and keeps it in
/// `folder` under a name made of its contents. Returns that name.
pub fn keep_picture(source: &Path, folder: &Path) -> Result<String, String> {
    use sha2::{Digest, Sha256};

    let file = std::fs::File::open(source)
        .map_err(|_| "Couldn't open that image. Check that it is still available.".to_string())?;
    let mut bytes = Vec::new();
    file.take((crate::playlist_cover::MAX_FILE + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|_| "Couldn't read that image. Try another file.".to_string())?;
    let image = crate::playlist_cover::bounded_decode(&bytes)?;
    let side = image.width().min(image.height());
    let square = image.crop_imm(
        (image.width() - side) / 2,
        (image.height() - side) / 2,
        side,
        side,
    );
    let square = if side > PICTURE_SIDE {
        square.thumbnail_exact(PICTURE_SIDE, PICTURE_SIDE)
    } else {
        square
    };
    let mut png = Vec::new();
    square
        .to_rgba8()
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .map_err(|_| "Couldn't encode this image. Try another file.".to_string())?;
    let name = format!("{:x}.png", Sha256::digest(&png));
    let save = || {
        std::fs::create_dir_all(folder)?;
        fastframe_file::write(&folder.join(&name), &png)
    };
    save().map_err(|error| {
        log::warn!("couldn't keep an artist picture: {error}");
        "Couldn't save this picture. Check that there is free disk space.".to_string()
    })?;
    Ok(name)
}

/// Deletes the kept pictures no profile shows any more. Only files this app
/// named are touched.
pub fn forget_pictures(folder: &Path, keep: &HashSet<String>) {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let ours = name
            .strip_suffix(".png")
            .is_some_and(|stem| stem.len() == 64 && stem.bytes().all(|b| b.is_ascii_hexdigit()));
        if ours && !keep.contains(&name) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(path: &str, artist: &str, album: Option<&str>, title: &str) -> LocalTrackMeta {
        let uri = crate::local_player::format_local_uri(artist, album.unwrap_or(""), title, 60);
        LocalTrackMeta {
            uri_key: crate::app::local_file_key(&uri),
            uri,
            path: path.into(),
            title: title.into(),
            artist_raw: artist.into(),
            artists: crate::local_player::split_artists(artist),
            album_artist: None,
            album: album.map(str::to_string),
            disc_number: None,
            track_number: None,
            year: None,
            duration_ms: 60_000,
            art_url: String::new(),
        }
    }

    fn profile() -> ArtistProfile {
        ArtistProfile {
            id: "1".into(),
            name: "Me".into(),
            aliases: vec!["me beats".into()],
            folder: Some("/music/mine".into()),
            picture: None,
        }
    }

    /// Songs count by name, by another name, and by folder; a song of
    /// someone else's on a shared album is not the artist's.
    #[test]
    fn a_profile_gathers_its_songs() {
        let index = LocalLibraryIndex::build(vec![
            song("/music/a.mp3", "ME", Some("First"), "One"),
            song("/music/b.mp3", "Me Beats", None, "Loose"),
            song("/music/mine/x/c.wav", "Somebody", Some("X"), "By folder"),
            song("/music/d.mp3", "Other", Some("Split"), "Theirs"),
            song("/music/e.mp3", "Other feat. Me", Some("Split"), "Ours"),
            song("/music/f.mp3", "Mean", Some("No"), "Not mine"),
            song("/music/mine2/g.mp3", "Mean", None, "Next door"),
        ]);
        let music = profile().music(&index);
        let mut albums: Vec<_> = music.albums.iter().map(|a| a.name.as_str()).collect();
        albums.sort_unstable();
        assert_eq!(albums, ["First", "Split", "X"]);
        assert_eq!(music.singles, 1);
        let mut songs: Vec<_> = music.songs.iter().map(|s| s.title.as_str()).collect();
        songs.sort_unstable();
        assert_eq!(songs, ["By folder", "Loose", "One", "Ours"]);
    }

    #[test]
    fn another_name_is_added_once() {
        let mut profile = profile();
        profile.add_alias(" ME ");
        profile.add_alias("Me Beats");
        profile.add_alias("  ");
        profile.add_alias("New");
        assert_eq!(profile.aliases, ["me beats", "New"]);
        assert!(!profile.is_called(""));
    }

    #[test]
    fn profile_ids_make_their_own_uris() {
        let profile = profile();
        assert_eq!(artist_uri(&profile.page_id()), profile.uri());
        assert_eq!(artist_uri("abc"), "spotify:artist:abc");
    }

    /// The middle square is kept, and only unused pictures of ours go.
    #[test]
    fn a_picture_is_kept_square_until_nothing_shows_it() {
        let dir =
            std::env::temp_dir().join(format!("spotifast-artist-picture-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let source = dir.join("wide.png");
        image::RgbImage::from_fn(300, 100, |x, _| {
            image::Rgb(if (100..200).contains(&x) {
                [0, 255, 0]
            } else {
                [255, 0, 0]
            })
        })
        .save(&source)
        .unwrap();
        let kept = dir.join("kept");
        let name = keep_picture(&source, &kept).unwrap();
        let picture = image::open(kept.join(&name)).unwrap().to_rgb8();
        assert_eq!(picture.dimensions(), (100, 100));
        assert!(picture.pixels().all(|pixel| pixel.0 == [0, 255, 0]));
        assert!(keep_picture(&dir.join("gone.png"), &kept).is_err());

        std::fs::write(kept.join("theirs.png"), b"x").unwrap();
        forget_pictures(&kept, &HashSet::from([name.clone()]));
        assert!(kept.join(&name).exists());
        forget_pictures(&kept, &HashSet::new());
        assert!(!kept.join(&name).exists());
        assert!(kept.join("theirs.png").exists());
        let _ = std::fs::remove_dir_all(dir);
    }
}
