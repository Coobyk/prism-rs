//! Cat background loading: embedded fallback plus PrismLauncher-style catpacks.
//!
//! Scanning and date selection happen once during window setup. The decoded
//! `Image` handle is retained by `MainWin`, so drawing is cache-hit only and
//! performs no filesystem work in frames.

use prism_core::settings::Settings;
use rune::{Image, ImageCache};
use std::path::{Path, PathBuf};

const DEFAULT_CAT: &[u8] = include_bytes!("cat.png");
const IMAGE_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "gif", "webp", "bmp", "svg"];

pub struct CatVisual {
    pub image: Image,
    pub opacity: f32,
    pub fit: String,
}

pub fn load(cache: &ImageCache, paths: &prism_core::Paths) -> CatVisual {
    let settings = Settings::load(&paths.global_config());
    let opacity = (settings.get_int("CatOpacity", 100).clamp(0, 100) as f32) / 100.0;
    let selected = settings.get_or("BackgroundCat", "kitteh");
    let custom = select_custom_cat(&paths.root.join("catpacks"), &selected);
    let image = match custom {
        Some(path) => cache.file(path, 512.0, 2.0),
        None => cache.load_scaled(DEFAULT_CAT, 256.0, 2.0),
    };
    let fit = match settings.get_or("CatFit", "fit").as_str() {
        "strech" => "stretch".to_string(),
        fit => fit.to_string(),
    };
    CatVisual {
        image,
        opacity,
        fit,
    }
}

/// Non-interactive companion overlay. The default cat floats in a soft badge in
/// the lower-right corner; full-background catpack fits keep their upstream
/// behavior while remaining inert so every click reaches the library.
pub fn overlay(cat: &CatVisual, p: &crate::ui::Palette) -> rune::El {
    if cat.fit == "fill" || cat.fit == "stretch" {
        let base = rune::el()
            .key("cat-background")
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .inert();
        let image = if cat.fit == "fill" {
            base.pixels_fit(cat.image.pixels(), rune::SurfaceFit::Fill)
        } else {
            base.pixels(cat.image.pixels())
        };
        return image.pixels_tint(p.text).opacity(cat.opacity);
    }
    let (width, height) = cat
        .image
        .intrinsic_size()
        .map(|[w, h]| {
            let scale = (184.0 / w.max(1.0)).min(1.0);
            (w * scale, h * scale)
        })
        .unwrap_or((160.0, 140.0));
    rune::el()
        .key("cat-companion")
        .pin(None, None, Some(18.0), Some(18.0))
        .inert()
        .padding(8.0)
        .radius(22.0)
        .fill(p.surface_glass.alpha(0.68))
        .border(1.0, p.accent.alpha(0.22))
        .shadow(5.0, 20.0, p.accent.alpha(0.18))
        .child(
            rune::el()
                .key("cat-background")
                .size(width, height)
                .pixels_fit(cat.image.pixels(), rune::SurfaceFit::Fit)
                .pixels_tint(p.text)
                .opacity(cat.opacity),
        )
}

fn is_image(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| IMAGE_EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
}

fn select_custom_cat(root: &Path, selected: &str) -> Option<PathBuf> {
    let mut candidates: Vec<(String, PathBuf)> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(root) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_file() && is_image(&path) {
                let id = path.file_stem()?.to_string_lossy().into_owned();
                candidates.push((id, path));
            } else if path.is_dir() {
                if let Some(image) = load_json_pack(&path) {
                    let id = path.file_name()?.to_string_lossy().into_owned();
                    candidates.push((id, image));
                } else {
                    let mut images: Vec<PathBuf> = std::fs::read_dir(&path)
                        .ok()?
                        .flatten()
                        .map(|e| e.path())
                        .filter(|p| p.is_file() && is_image(p))
                        .collect();
                    images.sort();
                    if let Some(image) = images.into_iter().next() {
                        let id = path.file_name()?.to_string_lossy().into_owned();
                        candidates.push((id, image));
                    }
                }
            }
        }
    }
    candidates.sort_by(|a, b| a.0.cmp(&b.0));
    candidates
        .iter()
        .find(|(id, _)| id == selected)
        .or_else(|| candidates.first())
        .map(|(_, path)| path.clone())
}

#[derive(serde::Deserialize)]
struct CatpackJson {
    default: String,
    #[serde(default)]
    variants: Vec<CatVariant>,
}

#[derive(serde::Deserialize)]
struct CatVariant {
    path: String,
    #[serde(rename = "startTime")]
    start_time: PartialDate,
    #[serde(rename = "endTime")]
    end_time: PartialDate,
}

#[derive(serde::Deserialize, Clone, Copy)]
struct PartialDate {
    month: u32,
    day: u32,
}

fn load_json_pack(dir: &Path) -> Option<PathBuf> {
    let text = std::fs::read_to_string(dir.join("catpack.json")).ok()?;
    let pack: CatpackJson = serde_json::from_str(&text).ok()?;
    let (month, day, day_of_year) = today();
    let chosen = pack
        .variants
        .iter()
        .find(|v| {
            in_range(
                (month, day),
                (v.start_time.month, v.start_time.day),
                (v.end_time.month, v.end_time.day),
            )
        })
        .map(|v| v.path.as_str())
        .unwrap_or(pack.default.as_str());
    resolve_pack_path(&dir.join(chosen), day_of_year)
}

fn resolve_pack_path(path: &Path, day_of_year: u32) -> Option<PathBuf> {
    if path.is_file() && is_image(path) {
        return Some(path.to_path_buf());
    }
    if path.is_dir() {
        let mut images: Vec<PathBuf> = std::fs::read_dir(path)
            .ok()?
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_file() && is_image(p))
            .collect();
        images.sort();
        if !images.is_empty() {
            let index = ((day_of_year.saturating_sub(1)) as usize) % images.len();
            return Some(images[index].clone());
        }
    }
    None
}

fn in_range(date: (u32, u32), start: (u32, u32), end: (u32, u32)) -> bool {
    if start <= end {
        start <= date && date <= end
    } else {
        date >= start || date <= end
    }
}

/// Month, day and day-of-year for the local system date. This uses UTC; cat
/// variants are decorative, so a one-day boundary offset is not important.
fn today() -> (u32, u32, u32) {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    civil_from_unix_days((secs / 86_400) as i64)
}

fn civil_from_unix_days(z0: i64) -> (u32, u32, u32) {
    let z = z0 + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = (mp + if mp < 10 { 3 } else { -9 }) as u32;
    let full_year = (year + if month <= 2 { 1 } else { 0 }) as u32;
    let leap = full_year % 4 == 0 && (full_year % 100 != 0 || full_year % 400 == 0);
    let starts = [0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334];
    let mut ordinal = starts[(month - 1) as usize] + day;
    if leap && month > 2 {
        ordinal += 1;
    }
    (month, day, ordinal)
}

#[cfg(test)]
mod tests {
    use super::{civil_from_unix_days, in_range};

    #[test]
    fn partial_date_ranges_wrap_years() {
        assert!(in_range((12, 25), (12, 21), (12, 29)));
        assert!(in_range((1, 2), (12, 21), (1, 5)));
        assert!(!in_range((2, 1), (12, 21), (1, 5)));
    }

    #[test]
    fn civil_date_known_days() {
        assert_eq!(civil_from_unix_days(0), (1, 1, 1));
        assert_eq!(civil_from_unix_days(19_716), (12, 25, 359));
    }
}
