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

/// Cached result of scanning one `.m4a` file.
struct CachedM4a {
    len: u64,
    modified: SystemTime,
    uri: Result<String, String>,
}

static M4A_CACHE: LazyLock<Mutex<HashMap<PathBuf, CachedM4a>>> = LazyLock::new(Default::default);

/// Result of scanning the user's chosen local files folder.
#[derive(Clone, Debug, Default)]
pub struct ScanResult {
    /// Map of normalized `spotify:local:...` URI -> file path on disk.
    pub uris: HashMap<String, PathBuf>,
    /// Audio files inside the folder that could not be matched to a Spotify URI.
    pub unreadable: Vec<(PathBuf, String)>,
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

/// Scans `folder` and its subfolders for MP3, FLAC, MP4, M4P, and M4A files.
///
/// Reuses `librespot_playback::local_file::create_local_file_lookup` so
/// existing URI matching stays identical, and adds `.m4a` scanning with the
/// same URI format and modification-time caching.
pub fn scan_folder(folder: &Path) -> ScanResult {
    let mut uris: HashMap<String, PathBuf> =
        librespot_playback::local_file::create_local_file_lookup(&[folder.to_path_buf()])
            .iter()
            .map(|(uri, path)| (uri.to_uri(), path.to_path_buf()))
            .collect();

    let matched_paths: HashSet<PathBuf> = uris.values().cloned().collect();
    let mut all_librespot_files = Vec::new();
    let mut m4a_files = Vec::new();
    if folder.is_dir() {
        collect_audio_files(folder, &mut all_librespot_files, &mut m4a_files);
    }

    let mut unreadable = Vec::new();
    for path in all_librespot_files {
        if !matched_paths.contains(&path) {
            unreadable.push((
                path,
                "Missing tags (artist, album, title) or duration".to_string(),
            ));
        }
    }

    let mut cache = M4A_CACHE.lock().unwrap_or_else(PoisonError::into_inner);
    let mut seen_m4a = HashSet::new();
    for path in m4a_files {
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
                uris.entry(uri).or_insert(path);
            }
            Err(reason) => unreadable.push((path, reason)),
        }
    }
    cache.retain(|path, _| seen_m4a.contains(path) || !path.starts_with(folder));
    unreadable.sort_by(|a, b| a.0.cmp(&b.0));

    ScanResult { uris, unreadable }
}

fn collect_audio_files(dir: &Path, librespot_out: &mut Vec<PathBuf>, m4a_out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_audio_files(&path, librespot_out, m4a_out);
            continue;
        }
        let Some(ext) = path.extension().and_then(|ext| ext.to_str()) else {
            continue;
        };
        let lower = ext.to_ascii_lowercase();
        if LIBRESPOT_EXTENSIONS.contains(&lower.as_str()) {
            librespot_out.push(path);
        } else if EXTRA_EXTENSIONS.contains(&lower.as_str()) {
            m4a_out.push(path);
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
        match self.device.maintain() {
            fastframe_audio::Maintained::Failed(err) => {
                return Err(format!("Audio output failed: {err}"));
            }
            _ => {}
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
                    if start_ms > 0 {
                        if let Ok(pos) = opened.seek(start_ms) {
                            actual_ms = pos;
                        }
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
}
