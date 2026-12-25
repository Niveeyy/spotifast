//! The installed face the Winamp playlist draws its text in.
//!
//! The fallbacks for scripts Inter does not cover come from
//! `fastframe_fonts::system`; this looks through the same font directories
//! for one family by name.

use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use skrifa::MetadataProvider as _;

/// A face from an installed font file.
pub struct PlaylistFace {
    pub bytes: Vec<u8>,
    pub index: u32,
}

/// A face selected for the primary UI font (Futura or Jost).
pub struct UiFace {
    pub bytes: Arc<[u8]>,
    pub index: u32,
    /// Value for the variable font `wght` axis when the face is variable.
    pub variable_weight: Option<f32>,
}

/// The four weights the UI uses, in order: Regular, Medium, SemiBold, Bold.
pub const UI_WEIGHTS: [f32; 4] = [400.0, 500.0, 600.0, 700.0];

/// Returns installed faces for Futura (preferred) or Jost across the four UI
/// weights. Returns `None` when neither family is installed so the caller can
/// fall back to the bundled Jost variable font.
pub fn ui_family_faces() -> Option<&'static [UiFace; 4]> {
    static FACES: OnceLock<Option<[UiFace; 4]>> = OnceLock::new();
    FACES
        .get_or_init(|| {
            if cfg!(test) {
                // Keep unit tests deterministic and fast across machines: every
                // Mac has Futura, whose widths differ from the bundled Jost.
                return None;
            }
            find_ui_family(&["futura", "jost"])
        })
        .as_ref()
}

/// Searches installed fonts for the first family in `wanted` (case-insensitive)
/// and picks the closest face for each weight in [`UI_WEIGHTS`].
fn find_ui_family(wanted: &[&str]) -> Option<[UiFace; 4]> {
    struct Candidate {
        rank: usize,
        path: PathBuf,
        index: u32,
        weight: f32,
        variable_range: Option<(f32, f32)>,
    }

    let mut candidates: Vec<Candidate> = Vec::new();
    let mut best_rank: Option<usize> = None;

    for dir in fastframe_fonts::system::font_directories() {
        walk_fonts(&dir, 0, &mut |path| {
            let Ok(file) = std::fs::File::open(path) else {
                return;
            };
            let Ok(map) = (unsafe { memmap2::Mmap::map(&file) }) else {
                return;
            };
            let faces: Vec<(u32, skrifa::FontRef)> = match skrifa::raw::FileRef::new(&map) {
                Ok(skrifa::raw::FileRef::Font(font)) => vec![(0, font)],
                Ok(skrifa::raw::FileRef::Collection(collection)) => {
                    (0..collection.len().min(MAX_FACES))
                        .filter_map(|index| collection.get(index).ok().map(|font| (index, font)))
                        .collect()
                }
                Err(_) => return,
            };
            for (index, font) in faces {
                if font.attributes().style != skrifa::attribute::Style::Normal {
                    continue;
                }
                let typographic = font
                    .localized_strings(skrifa::string::StringId::TYPOGRAPHIC_FAMILY_NAME)
                    .english_or_first()
                    .map(|name| name.to_string().to_lowercase());
                let family = font
                    .localized_strings(skrifa::string::StringId::FAMILY_NAME)
                    .english_or_first()
                    .map(|name| name.to_string().to_lowercase());
                let rank = wanted.iter().position(|name| {
                    typographic.as_deref() == Some(*name) || family.as_deref() == Some(*name)
                });
                let Some(rank) = rank else {
                    continue;
                };
                if best_rank.is_some_and(|best| rank > best) {
                    continue;
                }
                if best_rank.is_none_or(|best| rank < best) {
                    best_rank = Some(rank);
                }
                let variable_range = font
                    .axes()
                    .iter()
                    .find(|axis| axis.tag() == skrifa::Tag::new(b"wght"))
                    .map(|axis| (axis.min_value(), axis.max_value()));
                candidates.push(Candidate {
                    rank,
                    path: path.to_path_buf(),
                    index,
                    weight: font.attributes().weight.value(),
                    variable_range,
                });
            }
        });
    }

    let best_rank = best_rank?;
    candidates.retain(|c| c.rank == best_rank);
    if candidates.is_empty() {
        return None;
    }

    let mut file_cache: std::collections::HashMap<PathBuf, Arc<[u8]>> =
        std::collections::HashMap::new();
    let mut picked: Vec<UiFace> = Vec::with_capacity(UI_WEIGHTS.len());
    for target in UI_WEIGHTS {
        let best = candidates.iter().min_by(|a, b| {
            let dist = |c: &Candidate| {
                if let Some((min_w, max_w)) = c.variable_range {
                    if (min_w..=max_w).contains(&target) {
                        0.0
                    } else {
                        (target - min_w).abs().min((target - max_w).abs())
                    }
                } else {
                    (target - c.weight).abs()
                }
            };
            dist(a)
                .total_cmp(&dist(b))
                .then_with(|| a.path.cmp(&b.path))
                .then_with(|| a.index.cmp(&b.index))
        })?;
        let bytes = if let Some(cached) = file_cache.get(&best.path) {
            Arc::clone(cached)
        } else {
            let raw: Arc<[u8]> = std::fs::read(&best.path).ok()?.into();
            file_cache.insert(best.path.clone(), Arc::clone(&raw));
            raw
        };
        let variable_weight = best
            .variable_range
            .map(|(min_w, max_w)| target.clamp(min_w, max_w));
        log::debug!(
            "ui font face for {target}: {} (face {}, var={variable_weight:?})",
            best.path.display(),
            best.index
        );
        picked.push(UiFace {
            bytes,
            index: best.index,
            variable_weight,
        });
    }
    picked.try_into().ok()
}

/// How deep to walk each font directory. Distributions nest a level or two
/// (`/usr/share/fonts/truetype/noto`); nothing legitimate goes deeper, and the
/// bound also ends any symlink loop.
const FONT_SCAN_DEPTH: usize = 4;

/// A collection says how many faces it holds, and a corrupt or hostile file
/// can say billions. No real one holds more than a few dozen.
const MAX_FACES: u32 = 64;

/// The face Winamp's playlists were drawn in, or the nearest this desktop
/// carries: Arial, then the metric twins that stand in for it on Linux,
/// then a plain sans. `None` leaves it to the interface font.
pub fn pledit_face() -> Option<&'static PlaylistFace> {
    static FACE: OnceLock<Option<PlaylistFace>> = OnceLock::new();
    FACE.get_or_init(|| {
        find_family(&[
            "arial",
            "liberation sans",
            "arimo",
            "helvetica",
            "helvetica neue",
            "nimbus sans",
            "dejavu sans",
        ])
    })
    .as_ref()
}

/// The regular face of the first family in `wanted` that is installed.
fn find_family(wanted: &[&str]) -> Option<PlaylistFace> {
    let mut best: Option<(usize, PathBuf, u32)> = None;
    for dir in fastframe_fonts::system::font_directories() {
        walk_fonts(&dir, 0, &mut |path| rank_family(path, wanted, &mut best));
    }
    let (_, path, index) = best?;
    let bytes = std::fs::read(&path).ok()?;
    log::debug!("playlist face: {} (face {index})", path.display());
    Some(PlaylistFace { bytes, index })
}

/// Visits every font file below `dir`.
fn walk_fonts(dir: &Path, depth: usize, visit: &mut dyn FnMut(&Path)) {
    if depth >= FONT_SCAN_DEPTH {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        if kind.is_dir() || (kind.is_symlink() && path.is_dir()) {
            walk_fonts(&path, depth + 1, visit);
        } else if is_font_file(&path) {
            visit(&path);
        }
    }
}

/// Whether a path names a font this can open.
fn is_font_file(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            matches!(
                extension.to_ascii_lowercase().as_str(),
                "ttf" | "otf" | "ttc" | "otc"
            )
        })
}

/// Keeps the file if it holds a regular face of a wanted family that ranks
/// above the one held so far.
fn rank_family(path: &Path, wanted: &[&str], best: &mut Option<(usize, PathBuf, u32)>) {
    let Ok(file) = std::fs::File::open(path) else {
        return;
    };
    // Safety: a read-only mapping that lives inside this call, so only the
    // pages holding the names are read. A font file rewritten underneath it
    // meanwhile could fault, the bet every font enumerator makes.
    let Ok(map) = (unsafe { memmap2::Mmap::map(&file) }) else {
        return;
    };
    let faces: Vec<(u32, skrifa::FontRef)> = match skrifa::raw::FileRef::new(&map) {
        Ok(skrifa::raw::FileRef::Font(font)) => vec![(0, font)],
        Ok(skrifa::raw::FileRef::Collection(collection)) => (0..collection.len().min(MAX_FACES))
            .filter_map(|index| collection.get(index).ok().map(|font| (index, font)))
            .collect(),
        Err(_) => return,
    };
    for (index, font) in faces {
        let attributes = font.attributes();
        if attributes.style != skrifa::attribute::Style::Normal
            || !(350.0..=450.0).contains(&attributes.weight.value())
        {
            continue;
        }
        let family = font
            .localized_strings(skrifa::string::StringId::FAMILY_NAME)
            .english_or_first()
            .map(|name| name.to_string())
            .unwrap_or_default()
            .to_lowercase();
        let Some(rank) = wanted.iter().position(|name| *name == family) else {
            continue;
        };
        if best
            .as_ref()
            .is_none_or(|(held, held_path, _)| (rank, path) < (*held, held_path.as_path()))
        {
            *best = Some((rank, path.to_path_buf(), index));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_font_files_are_probed() {
        assert!(is_font_file(Path::new("/x/NotoSans.ttf")));
        assert!(is_font_file(Path::new("/x/NotoSansCJK.TTC")));
        assert!(is_font_file(Path::new("/x/PingFang.otf")));
        assert!(!is_font_file(Path::new("/x/fonts.dir")));
        assert!(!is_font_file(Path::new("/x/README")));
    }

    #[test]
    fn asking_the_system_never_panics() {
        // Whatever fonts this machine has, including none.
        let _ = pledit_face();
    }
}
