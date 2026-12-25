//! Standalone local audio player and M4A-aware folder scanner.
//!
//! Used alongside Spotify Soloist so local files already listed in Spotify
//! playlists (`.mp3`, `.flac`, `.m4a`, `.mp4`, `.m4p`) play directly from the
//! user's chosen folder without relying on librespot playback.

use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, PoisonError, mpsc};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use fastframe_audio::{Buffer, BufferSize, Device, OutputOptions};
use rodio::Source;
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{CODEC_TYPE_NULL, DecoderOptions};
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::{FormatOptions, SeekMode, SeekTo};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::{MetadataOptions, StandardTagKey};
use symphonia::core::probe::Hint;

use crate::eq::{Processor as EqProcessor, SharedEq};
use crate::limiter::Limiter;
use crate::resample::Resampler;
use crate::vis::AudioTap;

/// Extensions handled by librespot's existing local file scanner.
const LIBRESPOT_EXTENSIONS: &[&str] = &["mp3", "mp4", "m4p", "flac"];
/// Extra extensions scanned here so M4A (AAC/ALAC) files match playlist URIs too.
const EXTRA_EXTENSIONS: &[&str] = &["m4a"];
/// WAV files, which Spotify's own apps do not list and often lack tags.
const WAV_EXTENSIONS: &[&str] = &["wav"];

/// A folder whose songs are all one artist's, the listener's own say. What
/// its files' tags leave out is filled in from their names and folders.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OwnFolder {
    pub path: PathBuf,
    pub artist: String,
}

/// Cached result of scanning one `.m4a` file.
struct CachedM4a {
    len: u64,
    modified: SystemTime,
    uri: Result<String, String>,
}

static M4A_CACHE: LazyLock<Mutex<HashMap<PathBuf, CachedM4a>>> = LazyLock::new(Default::default);

/// Result of scanning the user's chosen local files folder.
#[derive(Default)]
pub struct ScanResult {
    /// Map of normalized `spotify:local:...` URI -> file path on disk.
    pub uris: crate::app::LocalFiles,
    /// Audio files inside the folder that could not be matched to a Spotify URI.
    pub unreadable: Vec<(PathBuf, String)>,
    /// Tag-grouped local albums and artist index (read-only).
    pub index: LocalLibraryIndex,
}

/// ID prefix for locally grouped albums (never collides with Spotify album IDs).
pub const LOCAL_ALBUM_ID_PREFIX: &str = "local-album:";
/// Context URI prefix for locally grouped albums.
pub const LOCAL_ALBUM_URI_PREFIX: &str = "spotifast-local-album:";

/// Known artist names containing commas or ampersands that must never be split.
const PROTECTED_ARTIST_NAMES: &[&str] = &[
    "Tyler, The Creator",
    "Earth, Wind & Fire",
    "Crosby, Stills, Nash & Young",
    "Crosby, Stills & Nash",
    "Emerson, Lake & Palmer",
    "Blood, Sweat & Tears",
    "Peter, Paul and Mary",
    "Florence + The Machine",
    "Simon & Garfunkel",
    "Hall & Oates",
    "Daryl Hall & John Oates",
    "Brooks & Dunn",
    "Tegan & Sara",
    "Mumford & Sons",
    "Sly & The Family Stone",
    "Tom Petty & The Heartbreakers",
    "Bob Marley & The Wailers",
    "Hootie & The Blowfish",
    "Huey Lewis & The News",
    "Gladys Knight & The Pips",
    "Sam & Dave",
    "Ike & Tina Turner",
    "Sonny & Cher",
    "Salt-N-Pepa",
    "Above & Beyond",
    "Chase & Status",
    "Rae & Christian",
    "Belle & Sebastian",
    "Iron & Wine",
    "She & Him",
    "Catfish & The Bottlemen",
    "Of Monsters & Men",
    "Marcus & Martinus",
    "Brooks & Dunn",
    "Kool & The Gang",
    "Echo & The Bunnymen",
    "Prince & The Revolution",
    "Run, D.M.C.",
    "Portugal. The Man",
];

/// Splits a multi-artist tag string (e.g. `"Kanye West, Jay-Z"`,
/// `"Track Artist feat. Guest"`, `"A & B"`, `"A x B"`) while keeping names
/// that contain commas or ampersands intact (e.g. `"Tyler, The Creator"`).
pub fn split_artists(raw: &str) -> Vec<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }

    // Protect known names containing separators with private sentinels.
    let mut work = trimmed.to_string();
    let mut protected: Vec<String> = Vec::new();
    for &name in PROTECTED_ARTIST_NAMES {
        let lower_work = work.to_lowercase();
        let lower_name = name.to_lowercase();
        let mut out = String::with_capacity(work.len());
        let mut cursor = 0;
        let mut replaced = false;
        while let Some(rel) = lower_work[cursor..].find(&lower_name) {
            let start = cursor + rel;
            let end = start + lower_name.len();
            let before_ok = start == 0
                || !work[..start]
                    .chars()
                    .next_back()
                    .is_some_and(|c| c.is_alphanumeric());
            let after_ok = end == work.len()
                || !work[end..]
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_alphanumeric());
            if before_ok && after_ok {
                out.push_str(&work[cursor..start]);
                let idx = protected.len();
                protected.push(work[start..end].to_string());
                out.push_str(&format!("\u{0001}{idx}\u{0002}"));
                cursor = end;
                replaced = true;
            } else {
                let next = start + work[start..].chars().next().map_or(1, char::len_utf8);
                out.push_str(&work[cursor..next]);
                cursor = next;
            }
        }
        if replaced {
            out.push_str(&work[cursor..]);
            work = out;
        }
    }

    // Normalize common separator forms into NUL delimiter.
    let mut normalized = work;
    for needle in [
        "(feat.",
        "(feat ",
        "(ft.",
        "(ft ",
        "(featuring ",
        "[feat.",
        "[feat ",
        "[ft.",
        "[ft ",
        "[featuring ",
    ] {
        loop {
            let lower = normalized.to_lowercase();
            let Some(pos) = lower.find(needle) else {
                break;
            };
            let close = if needle.starts_with('(') { ')' } else { ']' };
            if let Some(end_rel) = normalized[pos..].find(close) {
                let inner = normalized[pos + needle.len()..pos + end_rel].to_string();
                let before = normalized[..pos].to_string();
                let after = normalized[pos + end_rel + 1..].to_string();
                normalized = format!("{before}\0{inner}\0{after}");
            } else {
                break;
            }
        }
    }

    for sep in [
        " feat. ",
        " feat ",
        " ft. ",
        " ft ",
        " featuring ",
        " with ",
        " / ",
        " x ",
        " X ",
    ] {
        loop {
            let lower = normalized.to_lowercase();
            let needle = sep.to_lowercase();
            let Some(pos) = lower.find(&needle) else {
                break;
            };
            normalized.replace_range(pos..pos + needle.len(), "\0");
        }
    }

    // Split on " & " unless it introduces "The ..." (e.g. "X & The Band").
    {
        let mut cursor = 0;
        while let Some(rel) = normalized[cursor..].find(" & ") {
            let pos = cursor + rel;
            let after = &normalized[pos + 3..];
            if after.to_lowercase().starts_with("the ") {
                cursor = pos + 3;
            } else {
                normalized.replace_range(pos..pos + 3, "\0");
                cursor = pos + 1;
            }
        }
    }

    for ch in [',', ';'] {
        normalized = normalized.replace(ch, "\0");
    }

    let mut result = Vec::new();
    let mut seen = HashSet::new();
    for part in normalized.split('\0') {
        let mut item = part.trim();
        item = item.trim_matches(|c: char| matches!(c, '(' | ')' | '[' | ']'));
        item = item.trim();
        if item.is_empty() {
            continue;
        }
        let mut restored = item.to_string();
        for (idx, original) in protected.iter().enumerate() {
            let token = format!("\u{0001}{idx}\u{0002}");
            if restored.contains(&token) {
                restored = restored.replace(&token, original);
            }
        }
        let restored = restored.trim().to_string();
        if restored.is_empty() {
            continue;
        }
        let key = restored.to_lowercase();
        if seen.insert(key) {
            result.push(restored);
        }
    }
    result
}

/// Tag metadata read strictly read-only from one local audio file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalTrackMeta {
    pub uri: String,
    pub uri_key: String,
    pub path: PathBuf,
    pub title: String,
    pub artist_raw: String,
    pub artists: Vec<String>,
    pub album_artist: Option<String>,
    pub album: Option<String>,
    pub disc_number: Option<u32>,
    pub track_number: Option<u32>,
    pub year: Option<String>,
    pub duration_ms: u32,
    pub art_url: String,
}

impl LocalTrackMeta {
    pub fn to_model_track(
        &self,
        album: Option<&crate::api::models::Album>,
        resolve_artist_id: &impl Fn(&str) -> Option<String>,
    ) -> crate::api::models::Track {
        let artists = if self.artists.is_empty() {
            Vec::new()
        } else {
            self.artists
                .iter()
                .map(|name| {
                    let id = resolve_artist_id(name);
                    crate::api::models::ArtistRef {
                        uri: id.as_deref().map(crate::artist_profile::artist_uri),
                        id,
                        name: name.clone(),
                    }
                })
                .collect()
        };
        crate::api::models::Track {
            id: None,
            name: self.title.clone(),
            uri: self.uri.clone(),
            duration_ms: self.duration_ms,
            explicit: false,
            track_number: self.track_number,
            disc_number: self.disc_number,
            artists,
            album: album.cloned(),
            is_playable: Some(true),
            is_local: true,
            ..Default::default()
        }
    }
}

/// A local album grouped from files sharing `(album, album_artist_or_artist)`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalAlbum {
    pub id: String,
    pub uri: String,
    pub name: String,
    pub album_artist: String,
    pub artists: Vec<String>,
    pub year: Option<String>,
    pub art_url: Option<String>,
    pub tracks: Vec<LocalTrackMeta>,
}

impl LocalAlbum {
    pub fn to_model_album(
        &self,
        resolve_artist_id: &impl Fn(&str) -> Option<String>,
    ) -> crate::api::models::Album {
        let artists = self
            .artists
            .iter()
            .map(|name| {
                let id = resolve_artist_id(name);
                crate::api::models::ArtistRef {
                    uri: id.as_deref().map(crate::artist_profile::artist_uri),
                    id,
                    name: name.clone(),
                }
            })
            .collect();
        let images = self
            .art_url
            .iter()
            .map(|url| crate::api::models::Image {
                url: url.clone(),
                width: None,
                height: None,
            })
            .collect();
        crate::api::models::Album {
            id: self.id.clone(),
            name: self.name.clone(),
            uri: self.uri.clone(),
            album_type: Some("album".to_string()),
            release_date: self.year.clone(),
            total_tracks: Some(self.tracks.len() as u32),
            images,
            artists,
            ..Default::default()
        }
    }
}

/// In-memory index of locally grouped albums and artist associations.
#[derive(Clone, Debug, Default)]
pub struct LocalLibraryIndex {
    pub albums: HashMap<String, LocalAlbum>,
    pub uri_to_album: HashMap<String, String>,
    pub uri_to_meta: HashMap<String, LocalTrackMeta>,
    pub artist_albums: HashMap<String, Vec<String>>,
    pub artist_singles: HashMap<String, Vec<LocalTrackMeta>>,
}

impl LocalLibraryIndex {
    pub fn build(mut tracks: Vec<LocalTrackMeta>) -> Self {
        tracks.sort_by(|a, b| a.path.cmp(&b.path));
        let mut index = Self::default();
        let mut grouped: HashMap<(String, String), Vec<LocalTrackMeta>> = HashMap::new();
        let mut singles: Vec<LocalTrackMeta> = Vec::new();

        for track in tracks {
            if !track.uri_key.is_empty() {
                index
                    .uri_to_meta
                    .entry(track.uri_key.clone())
                    .or_insert_with(|| track.clone());
            }
            let Some(album_name) = track
                .album
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                singles.push(track);
                continue;
            };
            let group_artist = track
                .album_artist
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .or_else(|| track.artists.first().map(String::as_str))
                .unwrap_or_default();
            let key = (album_name.to_lowercase(), group_artist.to_lowercase());
            grouped.entry(key).or_default().push(track);
        }

        for ((norm_album, norm_artist), mut group_tracks) in grouped {
            group_tracks.sort_by(|a, b| {
                let da = a.disc_number.unwrap_or(1);
                let db = b.disc_number.unwrap_or(1);
                let ta = a.track_number.unwrap_or(u32::MAX);
                let tb = b.track_number.unwrap_or(u32::MAX);
                da.cmp(&db)
                    .then_with(|| ta.cmp(&tb))
                    .then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase()))
                    .then_with(|| a.path.cmp(&b.path))
            });
            let hash = stable_album_hash(&norm_album, &norm_artist);
            let id = format!("{LOCAL_ALBUM_ID_PREFIX}{hash:016x}");
            let uri = format!("{LOCAL_ALBUM_URI_PREFIX}{hash:016x}");
            let name = group_tracks
                .iter()
                .find_map(|t| t.album.as_deref().map(str::trim).filter(|s| !s.is_empty()))
                .unwrap_or(&norm_album)
                .to_string();
            let album_artist = group_tracks
                .iter()
                .find_map(|t| {
                    t.album_artist
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                })
                .or_else(|| {
                    group_tracks
                        .iter()
                        .find_map(|t| t.artists.first().map(String::as_str))
                })
                .unwrap_or_default()
                .to_string();
            let mut artist_names = split_artists(&album_artist);
            let mut artist_seen: HashSet<String> =
                artist_names.iter().map(|s| s.to_lowercase()).collect();
            let year = group_tracks.iter().find_map(|t| t.year.clone());
            let art_url = group_tracks.first().map(|t| t.art_url.clone());

            for track in &group_tracks {
                if !track.uri_key.is_empty() {
                    index.uri_to_album.insert(track.uri_key.clone(), id.clone());
                }
                for artist in &track.artists {
                    let key = artist.to_lowercase();
                    if artist_seen.insert(key.clone()) {
                        // Track-level featured artists link to the album on their artist page.
                        index.artist_albums.entry(key).or_default().push(id.clone());
                    }
                }
            }
            for artist in &artist_names {
                let list = index
                    .artist_albums
                    .entry(artist.to_lowercase())
                    .or_default();
                if !list.contains(&id) {
                    list.push(id.clone());
                }
            }
            if artist_names.is_empty() && !album_artist.is_empty() {
                artist_names.push(album_artist.clone());
            }

            index.albums.insert(
                id,
                LocalAlbum {
                    id: format!("{LOCAL_ALBUM_ID_PREFIX}{hash:016x}"),
                    uri,
                    name,
                    album_artist,
                    artists: artist_names,
                    year,
                    art_url,
                    tracks: group_tracks,
                },
            );
        }

        for list in index.artist_albums.values_mut() {
            list.sort_by(|a, b| {
                let aa = index.albums.get(a);
                let ab = index.albums.get(b);
                let ya = aa.and_then(|x| x.year.as_deref()).unwrap_or("");
                let yb = ab.and_then(|x| x.year.as_deref()).unwrap_or("");
                yb.cmp(ya).then_with(|| {
                    aa.map(|x| x.name.to_lowercase())
                        .cmp(&ab.map(|x| x.name.to_lowercase()))
                })
            });
            list.dedup();
        }

        for single in singles {
            for artist in &single.artists {
                index
                    .artist_singles
                    .entry(artist.to_lowercase())
                    .or_default()
                    .push(single.clone());
            }
        }
        for list in index.artist_singles.values_mut() {
            list.sort_by_key(|a| a.title.to_lowercase());
        }

        index
    }
}

fn stable_album_hash(norm_album: &str, norm_artist: &str) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in norm_album
        .as_bytes()
        .iter()
        .chain(std::iter::once(&0xff))
        .chain(norm_artist.as_bytes().iter())
    {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

fn parse_disc_or_track_num(raw: &str) -> Option<u32> {
    let head = raw.split('/').next()?.trim();
    head.parse::<u32>().ok().filter(|&n| n > 0)
}

fn parse_year(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.len() >= 4 && trimmed[..4].chars().all(|c| c.is_ascii_digit()) {
        Some(trimmed[..4].to_string())
    } else {
        None
    }
}

struct CachedMeta {
    len: u64,
    modified: SystemTime,
    meta: Option<LocalTrackMeta>,
}

static META_CACHE: LazyLock<Mutex<HashMap<PathBuf, CachedMeta>>> = LazyLock::new(Default::default);

/// Strictly read-only metadata reader for MP3, WAV, FLAC, M4A, MP4, and M4P files.
pub fn read_track_meta(path: &Path) -> Option<LocalTrackMeta> {
    let stamp = fs::metadata(path)
        .and_then(|meta| Ok((meta.len(), meta.modified()?)))
        .ok();
    if let Some((len, modified)) = stamp {
        let cache = META_CACHE.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(entry) = cache.get(path)
            && entry.len == len
            && entry.modified == modified
        {
            return entry.meta.clone();
        }
    }

    let meta = read_track_meta_uncached(path);
    if let Some((len, modified)) = stamp {
        let mut cache = META_CACHE.lock().unwrap_or_else(PoisonError::into_inner);
        cache.insert(
            path.to_path_buf(),
            CachedMeta {
                len,
                modified,
                meta: meta.clone(),
            },
        );
    }
    meta
}

fn read_track_meta_uncached(path: &Path) -> Option<LocalTrackMeta> {
    let file = File::open(path).ok()?;
    let source = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|ext| ext.to_str()) {
        hint.with_extension(&ext.to_ascii_lowercase());
    }
    let mut probed = symphonia::default::get_probe()
        .format(
            &hint,
            source,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .ok()?;

    let mut title: Option<String> = None;
    let mut artist: Option<String> = None;
    let mut album_artist: Option<String> = None;
    let mut album: Option<String> = None;
    let mut disc_number: Option<u32> = None;
    let mut track_number: Option<u32> = None;
    let mut year: Option<String> = None;

    let mut tagged = crate::local_tags::wav_tags(path);
    let mut read_tags = |meta: symphonia::core::meta::Metadata<'_>| {
        let mut meta = meta;
        let Some(rev) = meta.skip_to_latest() else {
            return;
        };
        for tag in rev.tags() {
            let value = tag.value.to_string();
            let key_upper = tag.key.to_ascii_uppercase();
            match tag.std_key {
                Some(StandardTagKey::TrackTitle) if title.is_none() => {
                    title = non_empty(value);
                }
                Some(StandardTagKey::Artist) if artist.is_none() => {
                    artist = non_empty(value);
                }
                Some(StandardTagKey::AlbumArtist) if album_artist.is_none() => {
                    album_artist = non_empty(value);
                }
                Some(StandardTagKey::Album) if album.is_none() => {
                    album = non_empty(value);
                }
                Some(StandardTagKey::DiscNumber) if disc_number.is_none() => {
                    disc_number = parse_disc_or_track_num(&value);
                }
                Some(StandardTagKey::TrackNumber) if track_number.is_none() => {
                    track_number = parse_disc_or_track_num(&value);
                }
                Some(
                    StandardTagKey::Date
                    | StandardTagKey::OriginalDate
                    | StandardTagKey::ReleaseDate,
                ) if year.is_none() => {
                    year = parse_year(&value);
                }
                _ => {
                    if album_artist.is_none()
                        && matches!(
                            key_upper.as_str(),
                            "ALBUMARTIST" | "ALBUM ARTIST" | "TPE2" | "AART"
                        )
                    {
                        album_artist = non_empty(value);
                    } else if disc_number.is_none()
                        && matches!(key_upper.as_str(), "DISCNUMBER" | "TPOS" | "DISK")
                    {
                        disc_number = parse_disc_or_track_num(&value);
                    } else if track_number.is_none()
                        && matches!(key_upper.as_str(), "TRACKNUMBER" | "TRCK" | "TRKN")
                    {
                        track_number = parse_disc_or_track_num(&value);
                    } else if year.is_none()
                        && matches!(key_upper.as_str(), "YEAR" | "TYER" | "TDRC" | "DATE")
                    {
                        year = parse_year(&value);
                    }
                }
            }
        }
    };

    if let Some(tagged) = &mut tagged
        && let Some(meta) = tagged.metadata.get()
    {
        read_tags(meta);
    }
    if let Some(meta) = probed.metadata.get() {
        read_tags(meta);
    }
    read_tags(probed.format.metadata());

    let (duration_ms, duration_secs) = probed
        .format
        .default_track()
        .and_then(|track| {
            let tb = track.codec_params.time_base?;
            let frames = track.codec_params.n_frames?;
            let time = tb.calc_time(frames);
            let ms = (time.seconds.saturating_mul(1000) as f64 + time.frac * 1000.0)
                .min(u32::MAX as f64) as u32;
            Some((ms, time.seconds))
        })
        .unwrap_or((0, 0));

    let artist_raw = artist.unwrap_or_default();
    let title_final = title.unwrap_or_else(|| {
        path.file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_string()
    });
    let uri = format_local_uri(
        &artist_raw,
        album.as_deref().unwrap_or(""),
        &title_final,
        duration_secs,
    );
    let uri_key = crate::app::local_file_key(&uri);
    let artists = split_artists(&artist_raw);
    let art_url = crate::local_tags::art_url(path);

    Some(LocalTrackMeta {
        uri,
        uri_key,
        path: path.to_path_buf(),
        title: title_final,
        artist_raw,
        artists,
        album_artist,
        album,
        disc_number,
        track_number,
        year,
        duration_ms,
        art_url,
    })
}

fn non_empty(value: String) -> Option<String> {
    let trimmed = value.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

/// A local song referenced in one or more loaded playlists that was not found
/// in the chosen folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MissingLocalTrack {
    pub uri: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration_ms: u32,
    pub playlists: Vec<String>,
}

/// Fills in what the tags of a song in one of the `own` folders leave out:
/// the folder's artist, the folder a song lies in as its album, and a number
/// its file name starts with as its place there. Tags always win.
fn fill_in(meta: &mut LocalTrackMeta, own: &[OwnFolder]) {
    // The innermost folder, should one lie inside another.
    let Some(folder) = own
        .iter()
        .filter(|folder| meta.path.starts_with(&folder.path))
        .max_by_key(|folder| folder.path.components().count())
    else {
        return;
    };
    let stem = meta
        .path
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default();
    if meta.title == stem
        && let Some((number, title)) = numbered_name(&stem)
    {
        meta.title = title.to_string();
        meta.track_number = meta.track_number.or(Some(number));
    }
    if meta.album.is_none()
        && let Some(parent) = meta.path.parent()
        && parent != folder.path
        && let Some(name) = parent.file_name()
    {
        meta.album = Some(name.to_string_lossy().into_owned());
        // Guests must not split the folder into an album for each.
        meta.album_artist
            .get_or_insert_with(|| folder.artist.clone());
    }
    if meta.artists.is_empty() {
        meta.artist_raw = folder.artist.clone();
        // Whole: a name with a comma in it is still one artist's.
        meta.artists = vec![folder.artist.clone()];
    }
}

/// Splits "01 Intro", "3 - Intro" or "12. Intro" into the number and the
/// name. A bare number that may belong to the name, as in "99 Problems",
/// stays.
fn numbered_name(stem: &str) -> Option<(u32, &str)> {
    let digits = stem.bytes().take_while(u8::is_ascii_digit).count();
    if !(1..=2).contains(&digits) {
        return None;
    }
    let (number, rest) = stem.split_at(digits);
    let name = rest.trim_start_matches([' ', '-', '_', '.', ')']);
    let separator = &rest[..rest.len() - name.len()];
    let marked = separator.contains(['-', '_', '.', ')'])
        || (!separator.is_empty() && number.starts_with('0'));
    (marked && !name.is_empty())
        .then(|| Some((number.parse().ok()?, name)))
        .flatten()
}

/// A song the player's lookup does not know, by the URI made from its tags,
/// with the gaps filled in where it lies in one of the `own` folders.
fn own_track(path: &Path, own: &[OwnFolder]) -> Result<LocalTrackMeta, String> {
    let mut meta =
        read_track_meta(path).ok_or_else(|| "Unsupported or corrupt audio file".to_string())?;
    if meta.duration_ms == 0 {
        return Err("Could not determine duration".to_string());
    }
    fill_in(&mut meta, own);
    if meta.artist_raw.is_empty() {
        return Err("Missing tags (artist, album, title)".to_string());
    }
    let raw = format_local_uri(
        &meta.artist_raw,
        meta.album.as_deref().unwrap_or(""),
        &meta.title,
        u64::from(meta.duration_ms / 1000),
    );
    meta.uri_key = crate::app::local_file_key(&raw);
    if meta.uri_key.is_empty() {
        return Err("Could not build Spotify local URI".to_string());
    }
    meta.uri = meta.uri_key.clone();
    Ok(meta)
}

/// Audio files under one or more folders, each file once.
#[derive(Default)]
struct AudioFiles {
    librespot: Vec<PathBuf>,
    m4a: Vec<PathBuf>,
    wav: Vec<PathBuf>,
}

/// `folder`, then the own folders outside it.
fn scan_roots(folder: &Path, own: &[OwnFolder]) -> Vec<PathBuf> {
    let mut roots = vec![folder.to_path_buf()];
    let mut others: Vec<&PathBuf> = own.iter().map(|folder| &folder.path).collect();
    // A folder comes before those inside it.
    others.sort();
    for other in others {
        if !roots.iter().any(|root| other.starts_with(root)) {
            roots.push(other.clone());
        }
    }
    roots
}

/// Scans `folder`, the `own` folders, and their subfolders for MP3, FLAC,
/// MP4, M4P, M4A, and WAV files.
///
/// Reuses `librespot_playback::local_file::create_local_file_lookup` so
/// existing URI matching stays identical, and adds the files it leaves out
/// under the same URI format.
pub fn scan_folder(folder: &Path, own: &[OwnFolder]) -> ScanResult {
    let roots = scan_roots(folder, own);
    let lookup = librespot_playback::local_file::create_local_file_lookup(&roots);
    let matched_paths: HashSet<PathBuf> =
        lookup.iter().map(|(_, path)| path.to_path_buf()).collect();
    // The files the player's lookup leaves out.
    let mut extra: HashMap<String, PathBuf> = HashMap::new();
    let mut files = AudioFiles::default();
    for root in &roots {
        collect_audio_files(root, &mut files);
    }

    let is_own = |path: &Path| own.iter().any(|folder| path.starts_with(&folder.path));
    let mut unreadable = Vec::new();
    let mut own_tracks: HashMap<PathBuf, LocalTrackMeta> = HashMap::new();
    let mut take_own = |path: PathBuf, extra: &mut HashMap<String, PathBuf>| {
        let meta = own_track(&path, own)?;
        extra
            .entry(meta.uri.clone())
            .or_insert_with(|| path.clone());
        own_tracks.insert(path, meta);
        Ok::<(), String>(())
    };
    for path in files.librespot {
        if matched_paths.contains(&path)
            || (is_own(&path) && take_own(path.clone(), &mut extra).is_ok())
        {
            continue;
        }
        unreadable.push((
            path,
            "Missing tags (artist, album, title) or duration".to_string(),
        ));
    }

    let mut cache = M4A_CACHE.lock().unwrap_or_else(PoisonError::into_inner);
    let mut seen_m4a = HashSet::new();
    for path in files.m4a {
        seen_m4a.insert(path.clone());
        let stamp = fs::metadata(&path)
            .and_then(|meta| Ok((meta.len(), meta.modified()?)))
            .ok();
        let outcome = if let (Some((len, modified)), Some(entry)) = (stamp, cache.get(&path))
            && entry.len == len
            && entry.modified == modified
        {
            entry.uri.clone()
        } else {
            let result = m4a_uri(&path);
            if let Some((len, modified)) = stamp {
                cache.insert(
                    path.clone(),
                    CachedM4a {
                        len,
                        modified,
                        uri: result.clone(),
                    },
                );
            } else {
                cache.remove(&path);
            }
            result
        };
        match outcome {
            Ok(uri) => {
                extra.entry(uri).or_insert(path);
            }
            Err(reason) => {
                if !(is_own(&path) && take_own(path.clone(), &mut extra).is_ok()) {
                    unreadable.push((path, reason));
                }
            }
        }
    }
    cache.retain(|path, _| {
        seen_m4a.contains(path) || !roots.iter().any(|root| path.starts_with(root))
    });
    drop(cache);
    // After the rest, so a song exported as both plays from the smaller file.
    for path in files.wav {
        if let Err(reason) = take_own(path.clone(), &mut extra) {
            unreadable.push((path, reason));
        }
    }
    unreadable.sort_by(|a, b| a.0.cmp(&b.0));

    // Build read-only album/artist index from matched files (deduplicated by path).
    let uris = crate::app::LocalFiles::with_extra(lookup, extra);
    let mut seen_paths = HashSet::new();
    let mut meta_list = Vec::new();
    for (uri, path) in uris.iter() {
        if !seen_paths.insert(path.clone()) {
            continue;
        }
        if let Some(meta) = own_tracks.remove(path) {
            meta_list.push(meta);
        } else if let Some(mut meta) = read_track_meta(path) {
            fill_in(&mut meta, own);
            meta.uri_key = crate::app::local_file_key(uri);
            meta.uri = uri.clone();
            meta_list.push(meta);
        }
    }
    let index = LocalLibraryIndex::build(meta_list);

    ScanResult {
        uris,
        unreadable,
        index,
    }
}

/// What the folders hold, by each song's and picture's path, size and time.
/// `None` while the first cannot be read, a drive that is unplugged say.
pub fn folder_state(folder: &Path, own: &[OwnFolder]) -> Option<u64> {
    use std::hash::{DefaultHasher, Hash, Hasher};

    fn walk(dir: &Path, state: &mut u64) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            // Like the scan, this follows links.
            if path.is_dir() {
                walk(&path, state);
            } else if is_audio_file(&path) || crate::local_tags::is_picture_file(&path) {
                let mut hasher = DefaultHasher::new();
                path.hash(&mut hasher);
                if let Ok(meta) = fs::metadata(&path) {
                    (meta.len(), meta.modified().ok()).hash(&mut hasher);
                }
                // Folders list in any order.
                *state = state.wrapping_add(hasher.finish());
            }
        }
    }

    fs::read_dir(folder).ok()?;
    let mut state = 0;
    for root in scan_roots(folder, own) {
        walk(&root, &mut state);
    }
    Some(state)
}

fn is_audio_file(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            LIBRESPOT_EXTENSIONS
                .iter()
                .chain(EXTRA_EXTENSIONS)
                .chain(WAV_EXTENSIONS)
                .any(|known| ext.eq_ignore_ascii_case(known))
        })
}

fn collect_audio_files(dir: &Path, files: &mut AudioFiles) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
    paths.sort();
    for path in paths {
        if path.is_dir() {
            collect_audio_files(&path, files);
            continue;
        }
        let Some(ext) = path.extension().and_then(|ext| ext.to_str()) else {
            continue;
        };
        let lower = ext.to_ascii_lowercase();
        if LIBRESPOT_EXTENSIONS.contains(&lower.as_str()) {
            files.librespot.push(path);
        } else if EXTRA_EXTENSIONS.contains(&lower.as_str()) {
            files.m4a.push(path);
        } else if WAV_EXTENSIONS.contains(&lower.as_str()) {
            files.wav.push(path);
        }
    }
}

/// Reads metadata and duration of an `.m4a` file and produces the exact
/// normalized `spotify:local:` URI used by Spotify playlists.
pub fn m4a_uri(path: &Path) -> Result<String, String> {
    let file = File::open(path).map_err(|err| format!("Could not open file: {err}"))?;
    let source = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    hint.with_extension("m4a");
    let mut probed = symphonia::default::get_probe()
        .format(
            &hint,
            source,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .map_err(|_| "Unsupported or corrupt M4A file".to_string())?;

    let mut artist: Option<String> = None;
    let mut album: Option<String> = None;
    let mut title: Option<String> = None;

    let mut read_tags = |meta: symphonia::core::meta::Metadata<'_>| {
        let mut meta = meta;
        let Some(rev) = meta.skip_to_latest() else {
            return;
        };
        for tag in rev.tags() {
            match tag.std_key {
                Some(StandardTagKey::Artist) if artist.is_none() => {
                    artist = Some(tag.value.to_string());
                }
                Some(StandardTagKey::Album) if album.is_none() => {
                    album = Some(tag.value.to_string());
                }
                Some(StandardTagKey::TrackTitle) if title.is_none() => {
                    title = Some(tag.value.to_string());
                }
                _ => {}
            }
        }
    };

    if let Some(meta) = probed.metadata.get() {
        read_tags(meta);
    }
    read_tags(probed.format.metadata());

    if artist.is_none() && album.is_none() && title.is_none() {
        return Err("Missing tags (artist, album, title)".to_string());
    }

    let track = probed
        .format
        .default_track()
        .ok_or_else(|| "No audio track found".to_string())?;
    let time_base = track
        .codec_params
        .time_base
        .ok_or_else(|| "Could not determine duration".to_string())?;
    let n_frames = track
        .codec_params
        .n_frames
        .ok_or_else(|| "Could not determine duration".to_string())?;
    let duration_secs = time_base.calc_time(n_frames).seconds;

    let raw = format_local_uri(
        artist.as_deref().unwrap_or(""),
        album.as_deref().unwrap_or(""),
        title.as_deref().unwrap_or(""),
        duration_secs,
    );
    librespot_core::SpotifyUri::from_uri(&raw)
        .map(|uri| uri.to_uri())
        .map_err(|_| "Could not build Spotify local URI".to_string())
}

/// Builds `spotify:local:<artist>:<album>:<title>:<duration_secs>` using the
/// same `application/x-www-form-urlencoded` encoding as librespot.
pub fn format_local_uri(artist: &str, album: &str, title: &str, duration_secs: u64) -> String {
    format!(
        "spotify:local:{}:{}:{}:{duration_secs}",
        form_urlencode(artist),
        form_urlencode(album),
        form_urlencode(title),
    )
}

/// Equivalent of `form_urlencoded::byte_serialize` used by librespot.
fn form_urlencode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for &b in input.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'*' | b'-' | b'.' | b'_' => {
                out.push(b as char);
            }
            b' ' => out.push('+'),
            _ => {
                const HEX: &[u8; 16] = b"0123456789ABCDEF";
                out.push('%');
                out.push(HEX[(b >> 4) as usize] as char);
                out.push(HEX[(b & 0x0f) as usize] as char);
            }
        }
    }
    out
}

/// Gain curve matching Spotify Soloist (0.5 dB/step from 100% down to 10%,
/// then linear fade to silence), so local tracks match Spotify loudness.
pub fn soloist_matched_gain(percent: u8) -> f32 {
    let volume = f64::from(percent.min(100));
    if volume >= 10.0 {
        10_f64.powf((volume - 100.0) / 40.0) as f32
    } else {
        (volume / 10.0 * 10_f64.powf(-90.0 / 40.0)) as f32
    }
}

/// Commands accepted by the standalone local file player thread.
#[derive(Debug)]
pub enum LocalCmd {
    Load {
        generation: u64,
        path: PathBuf,
        start_ms: u32,
        playing: bool,
        volume: u8,
    },
    Play {
        generation: u64,
    },
    Pause {
        generation: u64,
    },
    Seek {
        generation: u64,
        position_ms: u32,
    },
    Volume(u8),
    Stop {
        ack: Option<tokio::sync::oneshot::Sender<()>>,
    },
    Shutdown,
}

/// Events emitted by the standalone local file player thread.
#[derive(Clone, Debug)]
pub enum LocalEvent {
    Loaded {
        generation: u64,
        duration_ms: u32,
        position_ms: u32,
        playing: bool,
    },
    State {
        generation: u64,
        playing: bool,
        position_ms: u32,
    },
    Finished {
        generation: u64,
    },
    Stopped {
        generation: u64,
    },
    Error {
        generation: u64,
        message: String,
    },
}

pub type LocalEventSink = Arc<dyn Fn(LocalEvent) + Send + Sync>;

/// Short fade duration for Play, Pause, Skip, and Stop to avoid clicks.
const FADE_MS: f32 = 35.0;
const FADE_WAIT_LIMIT: Duration = Duration::from_millis(45);

/// Lazily-spawned standalone local audio player.
///
/// Consumes zero threads and opens no audio device until the first local file
/// is actually loaded. When paused or stopped, the device stream is paused so
/// idle CPU usage stays at zero.
pub struct LocalPlayer {
    tx: Mutex<Option<mpsc::Sender<LocalCmd>>>,
    stop_flag: Arc<AtomicBool>,
    latest_generation: Arc<AtomicU64>,
    volume_bits: Arc<AtomicU64>,
    fade_target_bits: Arc<AtomicU64>,
    fade_current_bits: Arc<AtomicU64>,
    tap: Arc<AudioTap>,
    eq: SharedEq,
    on_event: LocalEventSink,
    buffer_ms: u32,
}

impl LocalPlayer {
    pub fn new(
        tap: Arc<AudioTap>,
        eq: SharedEq,
        buffer_ms: u32,
        initial_volume_percent: u8,
        on_event: LocalEventSink,
    ) -> Self {
        let initial_gain = f64::from(soloist_matched_gain(initial_volume_percent));
        Self {
            tx: Mutex::new(None),
            stop_flag: Arc::new(AtomicBool::new(false)),
            latest_generation: Arc::new(AtomicU64::new(0)),
            volume_bits: Arc::new(AtomicU64::new(initial_gain.to_bits())),
            fade_target_bits: Arc::new(AtomicU64::new(0.0_f64.to_bits())),
            fade_current_bits: Arc::new(AtomicU64::new(0.0_f64.to_bits())),
            tap,
            eq,
            on_event,
            buffer_ms,
        }
    }

    /// Monotonic generation shared with the backend coordinator so rapid clicks
    /// cancel stale Soloist<->local handoffs before audio starts.
    pub fn latest_generation(&self) -> &Arc<AtomicU64> {
        &self.latest_generation
    }

    pub fn bump_generation(&self) -> u64 {
        self.stop_flag.store(true, Ordering::SeqCst);
        self.latest_generation.fetch_add(1, Ordering::SeqCst) + 1
    }

    pub fn set_latest_generation(&self, generation: u64) {
        self.latest_generation.store(generation, Ordering::SeqCst);
    }

    pub fn set_volume(&self, percent: u8) {
        let gain = f64::from(soloist_matched_gain(percent));
        self.volume_bits.store(gain.to_bits(), Ordering::Relaxed);
    }

    pub fn send(&self, mut cmd: LocalCmd) {
        match &cmd {
            LocalCmd::Stop { .. } | LocalCmd::Shutdown => {
                self.stop_flag.store(true, Ordering::SeqCst);
            }
            LocalCmd::Volume(percent) => {
                self.set_volume(*percent);
                return;
            }
            LocalCmd::Load {
                generation, volume, ..
            } => {
                // Set the exact volume BEFORE any audio thread work or sample output.
                self.set_volume(*volume);
                self.latest_generation.store(*generation, Ordering::SeqCst);
                self.stop_flag.store(false, Ordering::SeqCst);
            }
            _ => {}
        }

        let mut slot = self.tx.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(tx) = slot.as_ref() {
            match tx.send(cmd) {
                Ok(()) => return,
                Err(e) => cmd = e.0,
            }
            *slot = None;
        }
        // Do not spawn a worker thread just to handle Stop/Shutdown/Pause.
        let needs_thread = matches!(cmd, LocalCmd::Load { .. });
        if !needs_thread {
            if let LocalCmd::Stop { ack: Some(ack) } = cmd {
                let _ = ack.send(());
            }
            return;
        }

        let (tx, rx) = mpsc::channel();
        let stop_flag = Arc::clone(&self.stop_flag);
        let volume_bits = Arc::clone(&self.volume_bits);
        let fade_target_bits = Arc::clone(&self.fade_target_bits);
        let fade_current_bits = Arc::clone(&self.fade_current_bits);
        let tap = Arc::clone(&self.tap);
        let eq = Arc::clone(&self.eq);
        let on_event = Arc::clone(&self.on_event);
        let buffer_ms = self.buffer_ms;

        if tx.send(cmd).is_err() {
            return;
        }
        let spawned = thread::Builder::new()
            .name("spotifast-local-player".into())
            .spawn(move || {
                run_worker(
                    rx,
                    stop_flag,
                    volume_bits,
                    fade_target_bits,
                    fade_current_bits,
                    tap,
                    eq,
                    buffer_ms,
                    on_event,
                );
            });
        if spawned.is_ok() {
            *slot = Some(tx);
        }
    }

    pub fn stop_sync(&self) -> tokio::sync::oneshot::Receiver<()> {
        let (ack_tx, ack_rx) = tokio::sync::oneshot::channel();
        self.send(LocalCmd::Stop { ack: Some(ack_tx) });
        ack_rx
    }
}

impl Drop for LocalPlayer {
    fn drop(&mut self) {
        self.stop_flag.store(true, Ordering::SeqCst);
        let tx = self
            .tx
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(tx) = tx {
            let _ = tx.send(LocalCmd::Shutdown);
        }
    }
}

struct AudioOut {
    device: fastframe_audio::Output<LocalRender>,
    made: Arc<Mutex<Option<(rodio::mixer::Mixer, u32)>>>,
    mixer: rodio::mixer::Mixer,
    sink: Arc<rodio::Sink>,
    sample_rate: u32,
}

struct LocalRender {
    volume_bits: Arc<AtomicU64>,
    fade_target_bits: Arc<AtomicU64>,
    fade_current_bits: Arc<AtomicU64>,
    source: Option<rodio::mixer::MixerSource>,
    format: (u32, u16),
    made: Arc<Mutex<Option<(rodio::mixer::Mixer, u32)>>>,
    current_gain: f32,
    current_fade: f32,
}

impl fastframe_audio::Render for LocalRender {
    fn configure(&mut self, sample_rate: u32, channels: u16) {
        if self.source.is_some() && self.format == (sample_rate, channels) {
            return;
        }
        let (mixer, source) = rodio::mixer::mixer(
            channels as rodio::ChannelCount,
            sample_rate as rodio::SampleRate,
        );
        self.source = Some(source);
        self.format = (sample_rate, channels);
        *self.made.lock().unwrap_or_else(PoisonError::into_inner) = Some((mixer, sample_rate));
    }

    fn render(&mut self, out: &mut [f32]) {
        let Some(source) = &mut self.source else {
            out.fill(0.0);
            return;
        };
        let target_vol = f64::from_bits(self.volume_bits.load(Ordering::Relaxed)) as f32;
        let target_fade = f64::from_bits(self.fade_target_bits.load(Ordering::Relaxed)) as f32;
        let channels = usize::from(self.format.1).max(1);
        let rate = self.format.0.max(1) as f32;
        let vol_step = 1.0 / (rate * 0.02);
        let fade_step = 1.0 / (rate * (FADE_MS / 1000.0));
        for frame in out.chunks_mut(channels) {
            let vdiff = target_vol - self.current_gain;
            if vdiff.abs() <= vol_step {
                self.current_gain = target_vol;
            } else {
                self.current_gain += vdiff.signum() * vol_step;
            }
            let fdiff = target_fade - self.current_fade;
            if fdiff.abs() <= fade_step {
                self.current_fade = target_fade;
            } else {
                self.current_fade += fdiff.signum() * fade_step;
            }
            let gain = self.current_gain * self.current_fade;
            for sample in frame {
                *sample = source.next().unwrap_or(0.0) * gain;
            }
        }
        self.fade_current_bits
            .store(f64::from(self.current_fade).to_bits(), Ordering::Relaxed);
    }
}

impl AudioOut {
    fn open(
        volume_bits: Arc<AtomicU64>,
        fade_target_bits: Arc<AtomicU64>,
        fade_current_bits: Arc<AtomicU64>,
        buffer_ms: u32,
    ) -> Result<Self, String> {
        let initial_gain = f64::from_bits(volume_bits.load(Ordering::Relaxed)) as f32;
        let made = Arc::new(Mutex::new(None));
        let render = LocalRender {
            volume_bits,
            fade_target_bits,
            fade_current_bits,
            source: None,
            format: (0, 0),
            made: Arc::clone(&made),
            // Start directly at the persisted user volume (never 100% or uninitialized).
            current_gain: initial_gain,
            // Start faded out so every track begins with a smooth click-free ramp.
            current_fade: 0.0,
        };
        let options = OutputOptions {
            device: Device::Default,
            channels: 2,
            sample_rate: Some(48_000),
            buffer: Buffer::FixedOnWindows(BufferSize::Duration(Duration::from_millis(u64::from(
                buffer_ms.clamp(20, 500),
            )))),
            follow_default: true,
            media_name: Some("Local file playback".to_owned()),
            ..OutputOptions::default()
        };
        let device = fastframe_audio::Output::open(options, render)
            .map_err(|err| format!("Could not open audio output: {err}"))?;
        let (mixer, sample_rate) = made
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
            .unwrap_or_else(|| {
                let (m, _) = rodio::mixer::mixer(2, 48_000);
                (m, 48_000)
            });
        let sink = Arc::new(rodio::Sink::connect_new(&mixer));
        Ok(Self {
            device,
            made,
            mixer,
            sink,
            sample_rate,
        })
    }

    fn maintain(&mut self) -> Result<bool, String> {
        let _ = self.device.take_errors();
        if let fastframe_audio::Maintained::Failed(err) = self.device.maintain() {
            return Err(format!("Audio output failed: {err}"));
        }
        let made = self
            .made
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some((mixer, rate)) = made {
            self.mixer = mixer;
            self.sample_rate = rate;
            self.sink = Arc::new(rodio::Sink::connect_new(&self.mixer));
            return Ok(true);
        }
        Ok(false)
    }

    fn reset_sink(&mut self) {
        self.sink.stop();
        self.sink = Arc::new(rodio::Sink::connect_new(&self.mixer));
    }

    fn pause(&mut self) {
        self.sink.pause();
        self.device.pause();
    }

    fn resume(&mut self) {
        self.sink.play();
        self.device.resume();
    }

    fn queued_frames(&self, _rate: u32) -> usize {
        self.sink.len()
    }
}

struct OpenedTrack {
    format: Box<dyn symphonia::core::formats::FormatReader>,
    decoder: Box<dyn symphonia::core::codecs::Decoder>,
    track_id: u32,
    sample_rate: u32,
    channels: usize,
    duration_ms: u32,
    time_base: Option<symphonia::core::units::TimeBase>,
    frames_decoded: u64,
}

impl OpenedTrack {
    fn open(path: &Path) -> Result<Self, String> {
        let file = File::open(path).map_err(|err| format!("Could not open file: {err}"))?;
        let source = MediaSourceStream::new(Box::new(file), Default::default());
        let mut hint = Hint::new();
        if let Some(ext) = path.extension().and_then(|ext| ext.to_str()) {
            hint.with_extension(&ext.to_ascii_lowercase());
        }
        let probed = symphonia::default::get_probe()
            .format(
                &hint,
                source,
                &FormatOptions::default(),
                &MetadataOptions::default(),
            )
            .map_err(|err| format!("Unsupported or corrupt audio file: {err}"))?;

        let track = probed
            .format
            .tracks()
            .iter()
            .find(|t| t.codec_params.codec != CODEC_TYPE_NULL)
            .ok_or_else(|| "No decodable audio stream found".to_string())?;
        let track_id = track.id;
        let sample_rate = track
            .codec_params
            .sample_rate
            .ok_or_else(|| "Audio stream has no sample rate".to_string())?;
        let time_base = track.codec_params.time_base;
        let duration_ms = match (time_base, track.codec_params.n_frames) {
            (Some(tb), Some(frames)) => {
                let t = tb.calc_time(frames);
                (t.seconds.saturating_mul(1000) as f64 + t.frac * 1000.0).min(u32::MAX as f64)
                    as u32
            }
            _ => 0,
        };
        let channels = track
            .codec_params
            .channels
            .map(|c| c.count())
            .unwrap_or(2)
            .max(1);
        let decoder = symphonia::default::get_codecs()
            .make(&track.codec_params, &DecoderOptions::default())
            .map_err(|err| format!("Unsupported audio codec: {err}"))?;

        Ok(Self {
            format: probed.format,
            decoder,
            track_id,
            sample_rate,
            channels,
            duration_ms,
            time_base,
            frames_decoded: 0,
        })
    }

    fn seek(&mut self, position_ms: u32) -> Result<u32, String> {
        let secs = u64::from(position_ms / 1000);
        let frac = f64::from(position_ms % 1000) / 1000.0;
        let time = symphonia::core::units::Time::new(secs, frac);
        let seek_to = SeekTo::Time {
            time,
            track_id: Some(self.track_id),
        };
        let seeked = self
            .format
            .seek(SeekMode::Accurate, seek_to)
            .or_else(|_| {
                self.format.seek(
                    SeekMode::Coarse,
                    SeekTo::Time {
                        time,
                        track_id: Some(self.track_id),
                    },
                )
            })
            .map_err(|err| format!("Seek failed: {err}"))?;
        self.decoder.reset();
        let actual_ms = if let Some(tb) = self.time_base {
            let t = tb.calc_time(seeked.actual_ts);
            (t.seconds.saturating_mul(1000) as f64 + t.frac * 1000.0).min(u32::MAX as f64) as u32
        } else {
            position_ms
        };
        self.frames_decoded = (u64::from(actual_ms) * u64::from(self.sample_rate)) / 1000;
        Ok(actual_ms)
    }

    fn position_ms(&self) -> u32 {
        ((self.frames_decoded * 1000) / u64::from(self.sample_rate.max(1))).min(u64::from(u32::MAX))
            as u32
    }
}

/// Converts any decoded Symphonia channel layout into interleaved stereo f32.
fn to_stereo(input: &[f32], channels: usize) -> Vec<f32> {
    if channels == 2 {
        return input.to_vec();
    }
    let frames = input.len() / channels.max(1);
    let mut out = Vec::with_capacity(frames * 2);
    if channels == 1 {
        for &s in input {
            out.push(s);
            out.push(s);
        }
    } else {
        for frame in input.chunks_exact(channels) {
            out.push(frame[0]);
            out.push(frame[1]);
        }
    }
    out
}

/// Simple chunk source backed by a `Vec<f32>` of interleaved stereo samples.
struct StereoChunk {
    samples: Vec<f32>,
    pos: usize,
    sample_rate: u32,
}

impl Iterator for StereoChunk {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        let s = self.samples.get(self.pos).copied();
        if s.is_some() {
            self.pos += 1;
        }
        s
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let rem = self.samples.len().saturating_sub(self.pos);
        (rem, Some(rem))
    }
}

impl Source for StereoChunk {
    fn current_span_len(&self) -> Option<usize> {
        None
    }

    fn channels(&self) -> rodio::ChannelCount {
        2
    }

    fn sample_rate(&self) -> rodio::SampleRate {
        self.sample_rate as rodio::SampleRate
    }

    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

fn fade_out_and_wait(fade_target_bits: &AtomicU64, fade_current_bits: &AtomicU64) {
    fade_target_bits.store(0.0_f64.to_bits(), Ordering::Relaxed);
    let start = Instant::now();
    while start.elapsed() < FADE_WAIT_LIMIT {
        if f64::from_bits(fade_current_bits.load(Ordering::Relaxed)) <= 0.005 {
            break;
        }
        thread::sleep(Duration::from_millis(2));
    }
}

#[allow(clippy::too_many_arguments)]
fn run_worker(
    rx: mpsc::Receiver<LocalCmd>,
    stop_flag: Arc<AtomicBool>,
    volume_bits: Arc<AtomicU64>,
    fade_target_bits: Arc<AtomicU64>,
    fade_current_bits: Arc<AtomicU64>,
    tap: Arc<AudioTap>,
    eq_shared: SharedEq,
    buffer_ms: u32,
    on_event: LocalEventSink,
) {
    let mut out: Option<AudioOut> = None;
    let mut track: Option<OpenedTrack> = None;
    let mut generation: u64 = 0;
    let mut playing = false;
    let mut eof = false;
    let mut resampler: Option<Resampler> = None;
    let mut eq = EqProcessor::new(eq_shared.clone());
    let mut limiter = Limiter::new(48_000.0);
    let mut sample_buf: Option<SampleBuffer<f32>> = None;
    let mut last_state_emit = Instant::now();

    loop {
        let cmd = if track.is_some() && playing && !stop_flag.load(Ordering::Acquire) {
            match rx.try_recv() {
                Ok(cmd) => Some(cmd),
                Err(mpsc::TryRecvError::Empty) => None,
                Err(mpsc::TryRecvError::Disconnected) => return,
            }
        } else {
            match rx.recv() {
                Ok(cmd) => Some(cmd),
                Err(_) => return,
            }
        };

        if let Some(cmd) = cmd {
            match cmd {
                LocalCmd::Shutdown => {
                    if let Some(out) = &mut out {
                        if playing {
                            fade_out_and_wait(&fade_target_bits, &fade_current_bits);
                        }
                        out.pause();
                        out.reset_sink();
                    }
                    fade_target_bits.store(0.0_f64.to_bits(), Ordering::Relaxed);
                    tap.clear();
                    return;
                }
                LocalCmd::Stop { ack } => {
                    if let Some(out) = &mut out {
                        if playing {
                            fade_out_and_wait(&fade_target_bits, &fade_current_bits);
                        }
                        out.pause();
                        out.reset_sink();
                    }
                    fade_target_bits.store(0.0_f64.to_bits(), Ordering::Relaxed);
                    let old_gen = generation;
                    track = None;
                    playing = false;
                    eof = false;
                    sample_buf = None;
                    resampler = None;
                    tap.clear();
                    if old_gen != 0 {
                        on_event(LocalEvent::Stopped {
                            generation: old_gen,
                        });
                    }
                    if let Some(ack) = ack {
                        let _ = ack.send(());
                    }
                    continue;
                }
                LocalCmd::Volume(percent) => {
                    let gain = f64::from(soloist_matched_gain(percent));
                    volume_bits.store(gain.to_bits(), Ordering::Relaxed);
                }
                LocalCmd::Load {
                    generation: new_gen,
                    path,
                    start_ms,
                    playing: want_play,
                    volume,
                } => {
                    if let Some(out) = &mut out {
                        if playing {
                            fade_out_and_wait(&fade_target_bits, &fade_current_bits);
                        }
                        out.pause();
                        out.reset_sink();
                    }
                    // Ensure the exact target volume is locked in before opening or decoding.
                    let gain = f64::from(soloist_matched_gain(volume));
                    volume_bits.store(gain.to_bits(), Ordering::Relaxed);
                    fade_target_bits.store(0.0_f64.to_bits(), Ordering::Relaxed);
                    tap.clear();
                    generation = new_gen;
                    track = None;
                    playing = false;
                    eof = false;
                    sample_buf = None;
                    resampler = None;

                    if stop_flag.load(Ordering::Acquire) {
                        continue;
                    }

                    let mut opened = match OpenedTrack::open(&path) {
                        Ok(opened) => opened,
                        Err(message) => {
                            on_event(LocalEvent::Error {
                                generation,
                                message,
                            });
                            continue;
                        }
                    };
                    let mut actual_ms = 0;
                    if start_ms > 0
                        && let Ok(pos) = opened.seek(start_ms)
                    {
                        actual_ms = pos;
                    }

                    if out.is_none() {
                        match AudioOut::open(
                            Arc::clone(&volume_bits),
                            Arc::clone(&fade_target_bits),
                            Arc::clone(&fade_current_bits),
                            buffer_ms,
                        ) {
                            Ok(audio) => out = Some(audio),
                            Err(message) => {
                                on_event(LocalEvent::Error {
                                    generation,
                                    message,
                                });
                                continue;
                            }
                        }
                    }

                    let device_rate = out.as_ref().map_or(48_000, |a| a.sample_rate);
                    eq = EqProcessor::at_rate(eq_shared.clone(), device_rate);
                    limiter = Limiter::new(f64::from(device_rate));
                    resampler = Resampler::new(opened.sample_rate, device_rate, 2);
                    let duration_ms = opened.duration_ms;
                    track = Some(opened);
                    playing = want_play;
                    if let Some(audio) = &mut out {
                        if playing {
                            fade_target_bits.store(1.0_f64.to_bits(), Ordering::Relaxed);
                            audio.resume();
                        } else {
                            fade_target_bits.store(0.0_f64.to_bits(), Ordering::Relaxed);
                            audio.pause();
                        }
                    }
                    last_state_emit = Instant::now();
                    on_event(LocalEvent::Loaded {
                        generation,
                        duration_ms,
                        position_ms: actual_ms,
                        playing,
                    });
                }
                LocalCmd::Play {
                    generation: cmd_gen,
                } if cmd_gen == generation => {
                    if let (Some(t), Some(audio)) = (&track, &mut out) {
                        playing = true;
                        fade_target_bits.store(1.0_f64.to_bits(), Ordering::Relaxed);
                        audio.resume();
                        on_event(LocalEvent::State {
                            generation,
                            playing: true,
                            position_ms: t.position_ms(),
                        });
                    }
                }
                LocalCmd::Pause {
                    generation: cmd_gen,
                } if cmd_gen == generation => {
                    if let (Some(t), Some(audio)) = (&track, &mut out) {
                        playing = false;
                        fade_out_and_wait(&fade_target_bits, &fade_current_bits);
                        audio.pause();
                        on_event(LocalEvent::State {
                            generation,
                            playing: false,
                            position_ms: t.position_ms(),
                        });
                    }
                }
                LocalCmd::Seek {
                    generation: cmd_gen,
                    position_ms,
                } if cmd_gen == generation => {
                    if let (Some(t), Some(audio)) = (&mut track, &mut out) {
                        match t.seek(position_ms) {
                            Ok(actual_ms) => {
                                audio.reset_sink();
                                if playing {
                                    audio.resume();
                                } else {
                                    audio.pause();
                                }
                                let device_rate = audio.sample_rate;
                                eq = EqProcessor::at_rate(eq_shared.clone(), device_rate);
                                limiter = Limiter::new(f64::from(device_rate));
                                resampler = Resampler::new(t.sample_rate, device_rate, 2);
                                tap.clear();
                                eof = false;
                                on_event(LocalEvent::State {
                                    generation,
                                    playing,
                                    position_ms: actual_ms,
                                });
                            }
                            Err(err) => {
                                log::warn!("local seek failed: {err}");
                            }
                        }
                    }
                }
                _ => {}
            }
            continue;
        }

        if stop_flag.load(Ordering::Acquire) {
            if let Some(audio) = &mut out {
                audio.pause();
                audio.reset_sink();
            }
            tap.clear();
            track = None;
            playing = false;
            eof = false;
            continue;
        }

        let (Some(opened), Some(audio)) = (&mut track, &mut out) else {
            continue;
        };

        if let Ok(recreated) = audio.maintain()
            && recreated
        {
            eq = EqProcessor::at_rate(eq_shared.clone(), audio.sample_rate);
            limiter = Limiter::new(f64::from(audio.sample_rate));
            resampler = Resampler::new(opened.sample_rate, audio.sample_rate, 2);
            if playing {
                audio.resume();
            } else {
                audio.pause();
            }
        }

        if eof {
            if audio.sink.empty() {
                audio.pause();
                tap.clear();
                let finished_gen = generation;
                track = None;
                playing = false;
                eof = false;
                on_event(LocalEvent::Finished {
                    generation: finished_gen,
                });
            } else {
                thread::sleep(Duration::from_millis(20));
            }
            continue;
        }

        // Keep ~10–12 chunks buffered (roughly 200–300 ms) so playback stays
        // smooth without burning memory or CPU.
        if audio.queued_frames(audio.sample_rate) > 10 {
            thread::sleep(Duration::from_millis(12));
            continue;
        }

        let packet = match opened.format.next_packet() {
            Ok(packet) => packet,
            Err(SymphoniaError::IoError(err))
                if err.kind() == std::io::ErrorKind::UnexpectedEof =>
            {
                eof = true;
                continue;
            }
            Err(SymphoniaError::ResetRequired) => {
                opened.decoder.reset();
                continue;
            }
            Err(err) => {
                log::warn!("local playback read error: {err}");
                eof = true;
                continue;
            }
        };

        if packet.track_id() != opened.track_id {
            continue;
        }

        let decoded = match opened.decoder.decode(&packet) {
            Ok(decoded) => decoded,
            Err(SymphoniaError::DecodeError(_)) => continue,
            Err(SymphoniaError::ResetRequired) => {
                opened.decoder.reset();
                continue;
            }
            Err(err) => {
                log::warn!("local decode error: {err}");
                continue;
            }
        };

        let frames = decoded.frames();
        if frames == 0 {
            continue;
        }
        let spec = *decoded.spec();
        let buf =
            sample_buf.get_or_insert_with(|| SampleBuffer::new(decoded.capacity() as u64, spec));
        buf.copy_interleaved_ref(decoded);
        opened.frames_decoded += frames as u64;

        let mut stereo = to_stereo(buf.samples(), opened.channels);
        if let Some(resampler) = &mut resampler {
            stereo = resampler.process(&stereo);
        }
        if stereo.is_empty() {
            continue;
        }

        let mut f64_samples: Vec<f64> = stereo.iter().map(|&s| f64::from(s)).collect();
        eq.process(&mut f64_samples);
        tap.push(&f64_samples, 1.0);
        limiter.process(&mut f64_samples, 1.0);
        let final_samples: Vec<f32> = f64_samples.into_iter().map(|s| s as f32).collect();

        audio.sink.append(StereoChunk {
            samples: final_samples,
            pos: 0,
            sample_rate: audio.sample_rate,
        });

        if last_state_emit.elapsed() >= Duration::from_secs(2) {
            last_state_emit = Instant::now();
            on_event(LocalEvent::State {
                generation,
                playing: true,
                position_ms: opened.position_ms(),
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A WAV of `seconds` of silence with `chunks` after its sound.
    fn wav(seconds: u32, chunks: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
        let mut body = b"WAVEfmt \x10\0\0\0\x01\0\x01\0".to_vec();
        body.extend(8_000u32.to_le_bytes());
        body.extend(16_000u32.to_le_bytes());
        body.extend(b"\x02\0\x10\0data");
        body.extend((seconds * 16_000).to_le_bytes());
        body.resize(body.len() + (seconds * 16_000) as usize, 0);
        for (name, chunk) in chunks {
            body.extend(*name);
            body.extend((chunk.len() as u32).to_le_bytes());
            body.extend(chunk);
            if chunk.len() % 2 == 1 {
                body.push(0);
            }
        }
        let mut file = b"RIFF".to_vec();
        file.extend((body.len() as u32).to_le_bytes());
        file.extend(body);
        file
    }

    /// An ID3v2.3 tag of text `frames` and a front cover.
    fn id3(frames: &[(&[u8; 4], &str)], cover: &[u8]) -> Vec<u8> {
        let mut body = Vec::new();
        for (name, text) in frames {
            body.extend(*name);
            body.extend((text.len() as u32 + 1).to_be_bytes());
            body.extend([0, 0, 0]);
            body.extend(text.as_bytes());
        }
        body.extend(crate::local_tags::tests::apic(3, cover));
        let size = body.len() as u32;
        let mut tag = b"ID3\x03\0\0".to_vec();
        tag.extend([0, 0, (size >> 7) as u8 & 0x7f, size as u8 & 0x7f]);
        tag.extend(body);
        tag
    }

    fn test_folder(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("spotifast-scan-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Untagged songs in the artist's own folder take the artist, the
    /// subfolder's name and the number in their file name; tags win; and an
    /// untagged song elsewhere is reported.
    #[test]
    fn untagged_songs_in_an_own_folder_are_filled_in() {
        let dir = test_folder("own");
        let library = dir.join("library");
        let mine = dir.join("mine");
        fs::create_dir_all(&library).unwrap();
        fs::create_dir_all(mine.join("Night Shift")).unwrap();
        fs::write(library.join("stray.wav"), wav(1, &[])).unwrap();
        fs::write(mine.join("loose.wav"), wav(2, &[])).unwrap();
        fs::write(mine.join("broken.wav"), b"RIFF").unwrap();
        let album = mine.join("Night Shift");
        fs::write(album.join("02 - Last Train.wav"), wav(3, &[])).unwrap();
        fs::write(album.join("01 Lights Out.WAV"), wav(4, &[])).unwrap();
        fs::write(album.join("cover.png"), b"beside").unwrap();
        fs::write(
            album.join("x.wav"),
            wav(
                5,
                &[
                    (b"junk", vec![0; 3]),
                    (
                        b"id3 ",
                        id3(
                            &[(b"TIT2", "Tagged"), (b"TPE1", "Guest"), (b"TRCK", "3/3")],
                            b"inside",
                        ),
                    ),
                ],
            ),
        )
        .unwrap();
        let own = [OwnFolder {
            path: mine.clone(),
            artist: "Me, Myself".into(),
        }];
        let scan = scan_folder(&library, &own);

        let mut unreadable: Vec<_> = scan
            .unreadable
            .iter()
            .map(|(path, _)| path.file_name().unwrap().to_str().unwrap())
            .collect();
        unreadable.sort_unstable();
        assert_eq!(unreadable, ["broken.wav", "stray.wav"]);
        assert_eq!(scan.uris.len(), 4);
        assert_eq!(scan.index.albums.len(), 1);
        let found = scan.index.albums.values().next().unwrap();
        assert_eq!(found.name, "Night Shift");
        assert_eq!(found.album_artist, "Me, Myself");
        let songs: Vec<_> = found
            .tracks
            .iter()
            .map(|song| (song.title.as_str(), song.artist_raw.as_str()))
            .collect();
        assert_eq!(
            songs,
            [
                ("Lights Out", "Me, Myself"),
                ("Last Train", "Me, Myself"),
                ("Tagged", "Guest"),
            ]
        );
        for song in &found.tracks {
            assert_eq!(scan.uris.get(&song.uri), Some(song.path.as_path()));
        }
        let cover = |song: usize| crate::local_tags::picture(&found.tracks[song].path);
        assert_eq!(cover(0).as_deref(), Some(&b"beside"[..]));
        assert_eq!(cover(2).as_deref(), Some(&b"inside"[..]));

        // The player opens and decodes them too.
        let opened = OpenedTrack::open(&found.tracks[0].path).unwrap();
        assert_eq!(opened.duration_ms, 4_000);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_number_before_a_file_name_is_its_place() {
        for (name, expected) in [
            ("01 Intro", Some((1, "Intro"))),
            ("3 - Intro", Some((3, "Intro"))),
            ("12. Intro", Some((12, "Intro"))),
            ("07_Intro", Some((7, "Intro"))),
            ("99 Problems", None),
            ("1999", None),
            ("808 Drums", None),
            ("01", None),
            ("Intro", None),
        ] {
            assert_eq!(numbered_name(name), expected, "{name}");
        }
    }

    /// The state changes with the songs and pictures, not with other files,
    /// and an unreachable folder has none.
    #[test]
    fn folder_state_follows_songs_and_pictures() {
        let dir = test_folder("state");
        let state = || folder_state(&dir, &[]);
        let empty = state();
        fs::write(dir.join("notes.txt"), b"x").unwrap();
        assert_eq!(state(), empty);
        fs::write(dir.join("a.wav"), b"x").unwrap();
        let song = state();
        assert_ne!(song, empty);
        fs::write(dir.join("a.wav"), b"xy").unwrap();
        assert_ne!(state(), song);
        fs::remove_file(dir.join("a.wav")).unwrap();
        assert_eq!(state(), empty);
        fs::remove_dir_all(&dir).unwrap();
        assert_eq!(state(), None);
    }

    #[test]
    fn form_urlencode_matches_spotify_local_uris() {
        assert_eq!(form_urlencode("Artist Name"), "Artist+Name");
        assert_eq!(form_urlencode("AC/DC"), "AC%2FDC");
        assert_eq!(form_urlencode("Björk"), "Bj%C3%B6rk");
        assert_eq!(form_urlencode("safe-name_1.0*"), "safe-name_1.0*");
    }

    #[test]
    fn format_local_uri_round_trips_through_librespot() {
        let raw = format_local_uri("Daft Punk", "Discovery", "One More Time", 320);
        assert_eq!(raw, "spotify:local:Daft+Punk:Discovery:One+More+Time:320");
        let parsed = librespot_core::SpotifyUri::from_uri(&raw).unwrap();
        assert_eq!(parsed.to_uri(), raw);
    }

    #[test]
    fn soloist_matched_gain_matches_expected_curve() {
        assert!((soloist_matched_gain(100) - 1.0).abs() < 1e-5);
        assert_eq!(soloist_matched_gain(0), 0.0);
        assert!(soloist_matched_gain(50) > soloist_matched_gain(25));
        assert!(soloist_matched_gain(25) > 0.0);
    }

    #[test]
    fn to_stereo_duplicates_mono_and_keeps_stereo() {
        assert_eq!(to_stereo(&[0.2, -0.5], 1), vec![0.2, 0.2, -0.5, -0.5]);
        assert_eq!(
            to_stereo(&[0.1, 0.2, 0.3, 0.4], 2),
            vec![0.1, 0.2, 0.3, 0.4]
        );
        assert_eq!(
            to_stereo(&[0.1, 0.2, 0.9, 0.3, 0.4, 0.8], 3),
            vec![0.1, 0.2, 0.3, 0.4]
        );
    }

    #[test]
    fn initial_volume_is_applied_before_first_sample() {
        let player = LocalPlayer::new(
            AudioTap::new(),
            SharedEq::default(),
            100,
            35,
            Arc::new(|_| {}),
        );
        let gain = f64::from_bits(player.volume_bits.load(Ordering::Relaxed)) as f32;
        let expected = soloist_matched_gain(35);
        assert!(
            (gain - expected).abs() < 1e-5,
            "expected initial gain {expected}, got {gain}"
        );
        assert!(gain < 0.2, "must not start at 100% volume");

        player.set_volume(20);
        let updated = f64::from_bits(player.volume_bits.load(Ordering::Relaxed)) as f32;
        assert!((updated - soloist_matched_gain(20)).abs() < 1e-5);
    }

    #[test]
    fn split_artists_handles_multi_artists_and_protects_comma_names() {
        assert_eq!(
            split_artists("Tyler, The Creator"),
            vec!["Tyler, The Creator"]
        );
        assert_eq!(
            split_artists("Kanye West, Jay-Z"),
            vec!["Kanye West", "Jay-Z"]
        );
        assert_eq!(
            split_artists("Tyler, The Creator feat. Kanye West"),
            vec!["Tyler, The Creator", "Kanye West"]
        );
        assert_eq!(
            split_artists("Kanye West (feat. Rick Ross, Jay-Z)"),
            vec!["Kanye West", "Rick Ross", "Jay-Z"]
        );
        assert_eq!(
            split_artists("Earth, Wind & Fire, Kool & The Gang"),
            vec!["Earth, Wind & Fire", "Kool & The Gang"]
        );
        assert_eq!(split_artists("Lil Nas X"), vec!["Lil Nas X"]);
        assert_eq!(
            split_artists("Drake x 21 Savage"),
            vec!["Drake", "21 Savage"]
        );
    }

    #[test]
    fn local_library_index_groups_sorts_and_keeps_singles_separate() {
        let make = |title: &str,
                    artist: &str,
                    album_artist: Option<&str>,
                    album: Option<&str>,
                    disc: Option<u32>,
                    track: Option<u32>,
                    year: Option<&str>| {
            let uri = format_local_uri(artist, album.unwrap_or(""), title, 180);
            let uri_key = crate::app::local_file_key(&uri);
            LocalTrackMeta {
                uri,
                uri_key,
                path: PathBuf::from(format!("/music/{title}.mp3")),
                title: title.into(),
                artist_raw: artist.into(),
                artists: split_artists(artist),
                album_artist: album_artist.map(String::from),
                album: album.map(String::from),
                disc_number: disc,
                track_number: track,
                year: year.map(String::from),
                duration_ms: 180_000,
                art_url: format!("spotifast-local-art:/music/{title}.mp3"),
            }
        };

        let tracks = vec![
            make(
                "Track 2",
                "Kanye West feat. Jay-Z",
                Some("Kanye West"),
                Some("My Album"),
                Some(1),
                Some(2),
                Some("2010"),
            ),
            make(
                "Track 1",
                "Kanye West",
                Some("Kanye West"),
                Some("My Album"),
                Some(1),
                Some(1),
                Some("2010"),
            ),
            make(
                "Disc 2 Track 1",
                "Kanye West",
                Some("Kanye West"),
                Some("My Album"),
                Some(2),
                Some(1),
                Some("2010"),
            ),
            make(
                "Loose Single",
                "Tyler, The Creator",
                None,
                None,
                None,
                None,
                None,
            ),
        ];
        let index = LocalLibraryIndex::build(tracks);
        assert_eq!(index.albums.len(), 1);
        let album = index.albums.values().next().unwrap();
        let titles: Vec<&str> = album.tracks.iter().map(|t| t.title.as_str()).collect();
        assert_eq!(titles, vec!["Track 1", "Track 2", "Disc 2 Track 1"]);
        // Album appears under both Kanye West and featured artist Jay-Z.
        assert_eq!(index.artist_albums.get("kanye west").map(Vec::len), Some(1));
        assert_eq!(index.artist_albums.get("jay-z").map(Vec::len), Some(1));
        // Loose single without album tag stays separate under full protected artist name.
        assert_eq!(
            index.artist_singles.get("tyler, the creator").map(Vec::len),
            Some(1)
        );
        assert!(!index.artist_singles.contains_key("tyler"));
    }

    #[test]
    fn disc_and_track_numbers_parse_slash_forms() {
        assert_eq!(parse_disc_or_track_num("1/2"), Some(1));
        assert_eq!(parse_disc_or_track_num("03/12"), Some(3));
        assert_eq!(parse_disc_or_track_num("7"), Some(7));
        assert_eq!(parse_disc_or_track_num("0"), None);
        assert_eq!(parse_year("2021-08-29"), Some("2021".into()));
        assert_eq!(parse_year("2010"), Some("2010".into()));
        assert_eq!(parse_year(""), None);
    }
}
