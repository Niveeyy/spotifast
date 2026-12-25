//! Cover art and lyrics from a local file's own tags.
//!
//! Spotify knows a playlist's local file only by its artist, album, title
//! and length, so it has no cover or lyrics for one. Spotifast plays the
//! file itself from the local files folder, so it reads them from the file:
//! the picture in its ID3 `APIC` frame or FLAC `PICTURE` block, and the
//! words in a `.lrc` file beside it or its ID3 `USLT` frame or Vorbis
//! `LYRICS` comment (#1001). Every read here waits for the disk, so it runs
//! off the UI thread.

use std::fs::File;
use std::path::{Path, PathBuf};

use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::{Metadata, MetadataOptions, StandardTagKey, StandardVisualKey};
use symphonia::core::probe::Hint;

/// The scheme of a local file's cover, which [`crate::images::ArtLoader`]
/// reads from the file the rest of the URL names.
pub const ART_SCHEME: &str = "spotifast-local-art:";

/// The cover URL of the local file at `path`.
pub fn art_url(path: &Path) -> String {
    format!("{ART_SCHEME}{}", path.display())
}

/// The file a local cover URL reads from.
pub fn art_path(url: &str) -> Option<PathBuf> {
    url.strip_prefix(ART_SCHEME)
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
}

/// What a local file's tags hold.
#[derive(Default)]
struct Embedded {
    picture: Option<Vec<u8>>,
    lyrics: Option<String>,
}

/// Reads the tags of the file at `path`, the ones before the audio and the
/// container's own, keeping the front cover over any other picture.
fn embedded(path: &Path) -> Embedded {
    let Ok(file) = File::open(path) else {
        return Embedded::default();
    };
    let source = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(extension) = path.extension().and_then(|extension| extension.to_str()) {
        hint.with_extension(extension);
    }
    let Ok(mut probed) = symphonia::default::get_probe().format(
        &hint,
        source,
        &FormatOptions::default(),
        &MetadataOptions::default(),
    ) else {
        return Embedded::default();
    };
    let mut tagged = wav_tags(path);
    let mut found = Embedded::default();
    let mut front = false;
    let mut read = |metadata: Metadata<'_>| {
        let mut metadata = metadata;
        let Some(revision) = metadata.skip_to_latest() else {
            return;
        };
        for visual in revision.visuals() {
            let is_front = visual.usage == Some(StandardVisualKey::FrontCover);
            if found.picture.is_none() || (is_front && !front) {
                found.picture = Some(visual.data.to_vec());
                front = is_front;
            }
        }
        if found.lyrics.is_none() {
            found.lyrics = revision
                .tags()
                .iter()
                .find(|tag| tag.std_key == Some(StandardTagKey::Lyrics))
                .map(|tag| tag.value.to_string())
                .filter(|text| !text.trim().is_empty());
        }
    };
    if let Some(tagged) = &mut tagged
        && let Some(metadata) = tagged.metadata.get()
    {
        read(metadata);
    }
    if let Some(metadata) = probed.metadata.get() {
        read(metadata);
    }
    read(probed.format.metadata());
    found
}

/// The most of a WAV file's ID3 tag that is read: its cover is in there.
const MAX_WAV_TAG: u32 = 32 * 1024 * 1024;

/// The ID3 tag of a WAV file. Tag editors keep one, cover included, in a
/// RIFF chunk of its own that the WAV reader skips over.
fn wav_id3(path: &Path) -> Option<Vec<u8>> {
    use std::io::{Read, Seek, SeekFrom};

    let is_wav = path
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("wav"));
    let mut file = is_wav.then(|| File::open(path).ok()).flatten()?;
    let mut header = [0; 12];
    file.read_exact(&mut header).ok()?;
    if &header[..4] != b"RIFF" || &header[8..] != b"WAVE" {
        return None;
    }
    loop {
        let mut chunk = [0; 8];
        file.read_exact(&mut chunk).ok()?;
        let size = u32::from_le_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]);
        if chunk[..4].eq_ignore_ascii_case(b"id3 ") {
            if size > MAX_WAV_TAG {
                return None;
            }
            let mut tag = Vec::new();
            file.take(u64::from(size)).read_to_end(&mut tag).ok()?;
            return tag.starts_with(b"ID3").then_some(tag);
        }
        // Chunks start on even offsets.
        file.seek(SeekFrom::Current(i64::from(size) + i64::from(size % 2)))
            .ok()?;
    }
}

/// Reads a WAV file's ID3 tag, which the probe takes only from the start of
/// a file: the tag is handed to it ahead of a WAV without any sound.
pub(crate) fn wav_tags(path: &Path) -> Option<symphonia::core::probe::ProbeResult> {
    let mut bytes = wav_id3(path)?;
    bytes.extend(b"RIFF\x24\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0");
    bytes.extend(44_100u32.to_le_bytes());
    bytes.extend(88_200u32.to_le_bytes());
    bytes.extend(b"\x02\0\x10\0data\0\0\0\0");
    symphonia::default::get_probe()
        .format(
            &Hint::new(),
            MediaSourceStream::new(Box::new(std::io::Cursor::new(bytes)), Default::default()),
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .ok()
}

/// The largest picture file read from beside a song.
const MAX_PICTURE_FILE: u64 = 20 * 1024 * 1024;

pub(crate) fn is_picture_file(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            ["jpg", "jpeg", "png"]
                .iter()
                .any(|known| extension.eq_ignore_ascii_case(known))
        })
}

fn picture_file(path: &Path) -> Option<Vec<u8>> {
    let fits = std::fs::metadata(path)
        .is_ok_and(|metadata| metadata.is_file() && metadata.len() <= MAX_PICTURE_FILE);
    fits.then(|| std::fs::read(path).ok()).flatten()
}

/// The picture lying beside the song at `path`: one named like a cover, or
/// else the only picture in the folder.
fn folder_picture(path: &Path) -> Option<Vec<u8>> {
    let mut pictures: Vec<PathBuf> = std::fs::read_dir(path.parent()?)
        .ok()?
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| is_picture_file(path))
        .collect();
    pictures.sort();
    let named = ["cover", "folder", "front", "album"]
        .iter()
        .find_map(|name| {
            pictures.iter().find(|picture| {
                picture
                    .file_stem()
                    .is_some_and(|stem| stem.eq_ignore_ascii_case(name))
            })
        });
    match (named, pictures.as_slice()) {
        (Some(picture), _) | (None, [picture]) => picture_file(picture),
        _ => None,
    }
}

/// The picture of the local file at `path`, as the image file's own bytes:
/// the one embedded in a song, else the one beside it. A picture file is its
/// own picture.
pub fn picture(path: &Path) -> Option<Vec<u8>> {
    if is_picture_file(path) {
        return picture_file(path);
    }
    embedded(path).picture.or_else(|| folder_picture(path))
}

/// The words for the local file at `path`: a `.lrc` file of the same name
/// beside it first, then the lyrics in its tags.
pub fn lyrics(path: &Path) -> Option<crate::lyrics::Lyrics> {
    let sidecar = path.with_extension("lrc");
    if let Ok(bytes) = std::fs::read(&sidecar) {
        // A `.lrc` file saved on Windows often starts with a byte order
        // mark, and U+FEFF is not whitespace, so `trim_start` leaves it on
        // the first line: that line's stamp stops being a stamp and the
        // line is lost.
        let text = String::from_utf8_lossy(&bytes);
        let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
        if let Some(found) = crate::lyrics::from_text(text) {
            return Some(found);
        }
    }
    embedded(path)
        .lyrics
        .and_then(|text| crate::lyrics::from_text(&restore_lrc_lines(&text)))
}

/// The tag reader drops the line breaks from ISO-8859-1 tags, so LRC lyrics
/// saved that way arrive as one line of stamps: break it before each. Only
/// a real stamp counts, so a bracket in the words (`[2]`, `[Chorus]`) stays
/// where it is.
fn restore_lrc_lines(text: &str) -> std::borrow::Cow<'_, str> {
    use crate::lyrics::leading_stamp;
    if text.contains('\n') || leading_stamp(text).is_none() {
        return text.into();
    }
    let mut lines = String::with_capacity(text.len() + 32);
    let mut stamp_end = 0;
    // A stamp holds no `[`, so each one is looked for only up to the next
    // bracket: the text is read once however many brackets never close.
    let mut opens = text.match_indices('[').map(|(at, _)| at).peekable();
    while let Some(at) = opens.next() {
        let piece = &text[at..opens.peek().copied().unwrap_or(text.len())];
        if let Some((_, length)) = leading_stamp(piece) {
            // A stamp right after another one is the same line's next time.
            if at > 0 && at != stamp_end {
                lines.push('\n');
            }
            stamp_end = at + length;
        }
        lines.push_str(piece);
    }
    lines.into()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// An MP3 of one silent frame after an ID3v2.3 tag holding `frames`.
    pub(crate) fn mp3_with(frames: &[Vec<u8>]) -> Vec<u8> {
        let body: Vec<u8> = frames.concat();
        let size = body.len() as u32;
        let mut file = b"ID3\x03\x00\x00".to_vec();
        // Synchsafe size: seven bits a byte.
        file.extend([
            ((size >> 21) & 0x7f) as u8,
            ((size >> 14) & 0x7f) as u8,
            ((size >> 7) & 0x7f) as u8,
            (size & 0x7f) as u8,
        ]);
        file.extend(body);
        // MPEG-1 Layer III, 128 kbit/s, 44.1 kHz: 417 bytes a frame.
        for _ in 0..4 {
            let mut frame = vec![0xff, 0xfb, 0x90, 0x64];
            frame.resize(417, 0);
            file.extend(frame);
        }
        file
    }

    fn id3_frame(id: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut frame = id.to_vec();
        frame.extend((body.len() as u32).to_be_bytes());
        frame.extend([0, 0]);
        frame.extend(body);
        frame
    }

    pub(crate) fn apic(kind: u8, image: &[u8]) -> Vec<u8> {
        let mut body = vec![0];
        body.extend(b"image/png\0");
        body.push(kind);
        body.extend(b"\0");
        body.extend(image);
        id3_frame(b"APIC", &body)
    }

    /// A `USLT` frame in ISO-8859-1 (0) or UTF-8 (3).
    fn uslt(encoding: u8, text: &str) -> Vec<u8> {
        let mut body = vec![encoding];
        body.extend(b"eng\0");
        body.extend(text.as_bytes());
        id3_frame(b"USLT", &body)
    }

    fn folder(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("spotifast-local-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// The front cover wins over another picture, wherever it sits in the
    /// tag, and the URL names the file it came from.
    #[test]
    fn a_local_file_shows_its_front_cover() {
        let dir = folder("cover");
        let song = dir.join("Song #1.mp3");
        std::fs::write(
            &song,
            mp3_with(&[apic(4, b"back cover"), apic(3, b"front cover")]),
        )
        .unwrap();
        assert_eq!(picture(&song).as_deref(), Some(&b"front cover"[..]));
        assert_eq!(art_path(&art_url(&song)), Some(song.clone()));
        assert_eq!(art_path("https://i.scdn.co/image/abc"), None);
        let bare = dir.join("bare.mp3");
        std::fs::write(&bare, mp3_with(&[])).unwrap();
        assert_eq!(picture(&bare), None);
        assert_eq!(picture(&dir.join("gone.mp3")), None);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A `.lrc` file beside the song comes first, then the lyrics in its
    /// tags, timed when they carry LRC stamps.
    #[test]
    fn a_local_file_reads_its_own_lyrics() {
        let dir = folder("lyrics");
        let song = dir.join("song.mp3");
        std::fs::write(&song, mp3_with(&[uslt(3, "[00:01.00]Tagged line")])).unwrap();
        let tagged = lyrics(&song).unwrap();
        assert!(tagged.synced);
        assert_eq!(tagged.lines[0].text, "Tagged line");
        assert_eq!(tagged.lines[0].at_ms, Some(1_000));

        std::fs::write(dir.join("song.lrc"), "[00:02.50]Sidecar line\n").unwrap();
        let sidecar = lyrics(&song).unwrap();
        assert_eq!(sidecar.lines[0].text, "Sidecar line");
        assert_eq!(sidecar.lines[0].at_ms, Some(2_500));

        let plain = dir.join("plain.mp3");
        std::fs::write(&plain, mp3_with(&[uslt(3, "First\nSecond")])).unwrap();
        let words = lyrics(&plain).unwrap();
        assert!(!words.synced);
        assert_eq!(words.lines.len(), 2);

        // ISO-8859-1 tags lose their line breaks on the way in.
        let latin = dir.join("latin.mp3");
        std::fs::write(
            &latin,
            mp3_with(&[uslt(0, "[00:01.00]One\n[00:02.00][00:04.00]Two")]),
        )
        .unwrap();
        let timed = lyrics(&latin).unwrap();
        assert!(timed.synced);
        let lines: Vec<_> = timed
            .lines
            .iter()
            .map(|line| (line.at_ms, line.text.as_str()))
            .collect();
        assert_eq!(
            lines,
            [
                (Some(1_000), "One"),
                (Some(2_000), "Two"),
                (Some(4_000), "Two")
            ]
        );

        let bare = dir.join("bare.mp3");
        std::fs::write(&bare, mp3_with(&[])).unwrap();
        assert!(lyrics(&bare).is_none());
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Restoring the line breaks of ISO-8859-1 tag lyrics breaks only before
    /// a real stamp: a bracket in the words, such as `[2]` or `[Chorus]`,
    /// stays in its line and does not hide the stamp after it.
    #[test]
    fn tag_lyrics_keep_brackets_that_are_not_stamps() {
        let dir = folder("brackets");
        let song = dir.join("song.mp3");
        std::fs::write(
            &song,
            mp3_with(&[uslt(
                0,
                "[00:01.00]One [2] two\n[00:02.00][Chorus]\n[00:03.00]Three",
            )]),
        )
        .unwrap();
        let found = lyrics(&song).unwrap();
        assert!(found.synced);
        let lines: Vec<_> = found
            .lines
            .iter()
            .map(|line| (line.at_ms, line.text.as_str()))
            .collect();
        assert_eq!(
            lines,
            [
                (Some(1_000), "One [2] two"),
                (Some(2_000), "[Chorus]"),
                (Some(3_000), "Three")
            ]
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A long run of brackets that never close is read once, not again at
    /// every bracket, and the stamps around it still start their lines.
    #[test]
    fn restoring_tag_lines_reads_unclosed_brackets_once() {
        let brackets = "[".repeat(400_000);
        let text = format!("[00:01.00]One {brackets}[00:02.00]Two [0[0[00:03.00]Three");
        let started = std::time::Instant::now();
        let restored = restore_lrc_lines(&text);
        assert!(started.elapsed() < std::time::Duration::from_secs(2));
        assert_eq!(
            restored,
            format!("[00:01.00]One {brackets}\n[00:02.00]Two [0[0\n[00:03.00]Three")
        );
    }

    /// A `.lrc` file saved with a byte order mark keeps its first line,
    /// whose stamp the mark used to hide.
    #[test]
    fn a_lyrics_file_saved_with_a_byte_order_mark_keeps_its_first_line() {
        let dir = folder("bom");
        let song = dir.join("song.mp3");
        std::fs::write(&song, mp3_with(&[])).unwrap();
        std::fs::write(
            dir.join("song.lrc"),
            b"\xef\xbb\xbf[00:01.00]First line\n[00:02.00]Second line\n",
        )
        .unwrap();
        let found = lyrics(&song).unwrap();
        assert!(found.synced);
        assert_eq!(found.lines.len(), 2);
        assert_eq!(found.lines[0].text, "First line");
        assert_eq!(found.lines[0].at_ms, Some(1_000));
        let _ = std::fs::remove_dir_all(dir);
    }
}
