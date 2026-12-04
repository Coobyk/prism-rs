//! Instance window page: screenshots — thumbnail grid of the instance's
//! `screenshots/` folder with select, rename, delete and Imgur upload.
//! Ported from `legacy/screenshots_page.rs`.
//!
//! Rune differences:
//! - Thumbnails are decoded on a background thread with the `image` crate
//!   (same limits as legacy) into straight-alpha RGBA and registered with a
//!   throwaway `ImageCache` built on the window waker, so `Tile::thumb` is a
//!   ready `rune::Image` handle. No GPUI `RenderImage` equivalent exists.
//! - The selected screenshot gets a lazily-decoded larger preview pane
//!   (legacy had selection only; the task calls for viewing large).
//! - Dialogs are in-page overlays via `ui::modal_backdrop`.

use crate::instance_window::{InstanceWin, Page};
use crate::logs_page::viewer::button_tx;
use crate::state;
use crate::ui::{self, Palette};
use prism_core::screenshots::{imgur_client_id, upload_to_imgur, Screenshot, IMGUR_CLIENT_ID_ENV};
use rune::tok::type_;
use rune::{
    col, el, row, text, text_input, El, Image, ImageCache, ScrollSpec, SurfaceFit, TextEdit, Tx,
};
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone)]
struct Tile {
    file: Screenshot,
    thumb: Option<Image>,
    preview: Option<Image>,
    /// Original PNG pixel dimensions, learned while decoding either image size.
    dimensions: Option<[u32; 2]>,
    /// Metadata captured on the background listing thread; the view never stats files.
    captured: Option<SystemTime>,
    size_bytes: Option<u64>,
}

struct DecodedImage {
    original: [u32; 2],
    width: u32,
    height: u32,
    pixels: Arc<[u8]>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ShotAction {
    Rename,
    Delete,
    Upload,
}

impl ShotAction {
    fn label(self) -> &'static str {
        match self {
            Self::Rename => "Rename",
            Self::Delete => "Delete",
            Self::Upload => "Upload",
        }
    }
}

struct ShotDialog {
    action: ShotAction,
    target: Screenshot,
    input: TextEdit,
    missing_key: bool,
}

enum Outcome {
    Renamed(String),
    Deleted,
    Uploaded(String),
}

#[derive(Default)]
pub struct State {
    root: Option<PathBuf>,
    tiles: Vec<Tile>,
    selected: Option<Screenshot>,
    dialog: Option<ShotDialog>,
    status: String,
    url: Option<String>,
    loading: bool,
    busy: bool,
    revision: u64,
    /// The initial listing has been requested (page lazy-loads).
    load_started: bool,
    /// Name of the screenshot whose large preview was requested (or failed).
    preview_key: Option<String>,
    /// Name to re-select once the in-flight listing lands.
    pending_select: Option<String>,
    /// Action label of the in-flight dialog task, for error reporting.
    last_action: Option<ShotAction>,
    load_slot: Option<state::TaskSlot<(u64, Result<Vec<Tile>, String>)>>,
    action_slot: Option<state::TaskSlot<Result<Outcome, String>>>,
    preview_slot: Option<state::TaskSlot<(String, Option<(Image, [u32; 2])>)>>,
}

fn decode_rgba(png: &[u8], max_w: u32, max_h: u32) -> Option<DecodedImage> {
    let mut reader = image::ImageReader::with_format(Cursor::new(png), image::ImageFormat::Png);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(16_384);
    limits.max_image_height = Some(16_384);
    limits.max_alloc = Some(128 * 1024 * 1024);
    reader.limits(limits);
    let decoded = reader.decode().ok()?;
    let original = [decoded.width(), decoded.height()];
    let buffer = decoded.thumbnail(max_w, max_h).into_rgba8();
    Some(DecodedImage {
        original,
        width: buffer.width(),
        height: buffer.height(),
        pixels: Arc::from(buffer.into_raw()),
    })
}

fn captured_metadata(root: &Path, file: &Screenshot) -> (Option<SystemTime>, Option<u64>) {
    let metadata = std::fs::metadata(root.join("screenshots").join(file.name())).ok();
    (
        metadata
            .as_ref()
            .and_then(|metadata| metadata.modified().ok()),
        metadata.map(|metadata| metadata.len()),
    )
}

fn window_cache(s: &InstanceWin) -> Option<ImageCache> {
    let waker = state::lock(&s.shared).wakers.first().cloned()?;
    Some(ImageCache::new(waker))
}

fn game_root(s: &InstanceWin) -> Option<PathBuf> {
    let shared = state::lock(&s.shared);
    shared.instances.get(&s.instance_id).map(|i| i.game_root())
}

fn start_load(s: &mut InstanceWin, select: Option<String>) {
    if s.screenshots.busy {
        return;
    }
    let root = game_root(s);
    s.screenshots.revision += 1;
    let revision = s.screenshots.revision;
    let select = select.or_else(|| {
        s.screenshots
            .selected
            .as_ref()
            .map(|shot| shot.name().to_owned())
    });
    s.screenshots.selected = None;
    s.screenshots.pending_select = select;
    s.screenshots.url = None;
    s.screenshots.root = root.clone();
    let Some(root) = root else {
        s.screenshots.loading = false;
        s.screenshots.status = "The instance no longer exists.".into();
        return;
    };
    s.screenshots.loading = true;
    let slot = state::task_slot::<(u64, Result<Vec<Tile>, String>)>();
    s.screenshots.load_slot = Some(slot.clone());
    let handle = s.shared.clone();
    let runtime = state::lock(&s.shared).runtime.clone();
    let cache = window_cache(s);
    runtime.handle().spawn_blocking(move || {
        let result = (|| -> Result<Vec<Tile>, String> {
            let files = Screenshot::list(&root).map_err(|e| e.to_string())?;
            let tiles = files
                .into_iter()
                .map(|file| {
                    let (captured, size_bytes) = captured_metadata(&root, &file);
                    let decoded = file
                        .read_png()
                        .ok()
                        .and_then(|bytes| decode_rgba(&bytes, 320, 180));
                    let thumb = decoded.as_ref().and_then(|image| {
                        cache
                            .as_ref()
                            .map(|c| c.rgba(image.width, image.height, image.pixels.clone()))
                    });
                    Tile {
                        dimensions: decoded.map(|image| image.original),
                        file,
                        thumb,
                        preview: None,
                        captured,
                        size_bytes,
                    }
                })
                .collect();
            Ok(tiles)
        })();
        *state::slot_lock(&slot) = Some((revision, result));
        state::wake(&handle);
    });
}

fn start_preview(s: &mut InstanceWin) {
    let Some(selected) = s.screenshots.selected.clone() else {
        return;
    };
    let name = selected.name().to_owned();
    if s.screenshots.preview_key.as_deref() == Some(name.as_str()) {
        return;
    }
    s.screenshots.preview_key = Some(name.clone());
    if s.screenshots
        .tiles
        .iter()
        .any(|tile| tile.file.name() == name && tile.preview.is_some())
    {
        return;
    }
    let slot = state::task_slot::<(String, Option<(Image, [u32; 2])>)>();
    s.screenshots.preview_slot = Some(slot.clone());
    let handle = s.shared.clone();
    let runtime = state::lock(&s.shared).runtime.clone();
    let cache = window_cache(s);
    runtime.handle().spawn_blocking(move || {
        let image = file_preview(&selected, &cache);
        *state::slot_lock(&slot) = Some((name, image));
        state::wake(&handle);
    });
}

fn file_preview(file: &Screenshot, cache: &Option<ImageCache>) -> Option<(Image, [u32; 2])> {
    let bytes = file.read_png().ok()?;
    let decoded = decode_rgba(&bytes, 1024, 768)?;
    let original = decoded.original;
    let image = cache
        .as_ref()?
        .rgba(decoded.width, decoded.height, decoded.pixels);
    Some((image, original))
}

fn open_dialog(s: &mut InstanceWin, action: ShotAction) {
    let Some(target) = s.screenshots.selected.clone() else {
        return;
    };
    let input = TextEdit::new(target.name().to_owned());
    s.screenshots.dialog = Some(ShotDialog {
        action,
        target,
        input,
        missing_key: action == ShotAction::Upload && imgur_client_id().is_none(),
    });
}

fn apply_dialog(s: &mut InstanceWin) {
    let Some(dialog) = s.screenshots.dialog.take() else {
        return;
    };
    let ShotDialog {
        action,
        target,
        input,
        missing_key,
    } = dialog;
    let instance_root = game_root(s);
    if instance_root.as_deref() != Some(target.game_root()) {
        s.screenshots.status = "The instance game folder changed. Refresh and try again.".into();
        return;
    }
    let client_id = if action == ShotAction::Upload {
        match imgur_client_id().filter(|_| !missing_key) {
            Some(id) => Some(id),
            None => return,
        }
    } else {
        None
    };
    let name = input.text.clone();
    s.screenshots.busy = true;
    s.screenshots.last_action = Some(action);
    s.screenshots.url = None;
    s.screenshots.status = format!("{} in progress…", action.label());
    let slot = state::task_slot::<Result<Outcome, String>>();
    s.screenshots.action_slot = Some(slot.clone());
    let handle = s.shared.clone();
    let runtime = state::lock(&s.shared).runtime.clone();
    let runtime2 = runtime.clone();
    runtime.spawn(async move {
        let result = match action {
            ShotAction::Upload => {
                let file = target.clone();
                let read = runtime2
                    .handle()
                    .spawn_blocking(move || file.read_png())
                    .await
                    .map_err(|error| error.to_string())
                    .and_then(|r| r.map_err(|error| error.to_string()));
                match read {
                    Ok(bytes) => {
                        upload_to_imgur(client_id.as_deref().unwrap(), target.name(), bytes)
                            .await
                            .map(|url| Outcome::Uploaded(url.to_string()))
                    }
                    Err(error) => Err(error),
                }
            }
            ShotAction::Rename | ShotAction::Delete => {
                let name = name.clone();
                runtime2
                    .handle()
                    .spawn_blocking(move || {
                        if action == ShotAction::Rename {
                            target
                                .rename(name.as_str())
                                .map(|path| {
                                    Outcome::Renamed(
                                        path.file_name().unwrap().to_string_lossy().into_owned(),
                                    )
                                })
                                .map_err(|error| error.to_string())
                        } else {
                            target
                                .delete()
                                .map(|()| Outcome::Deleted)
                                .map_err(|e| e.to_string())
                        }
                    })
                    .await
                    .map_err(|error| error.to_string())
                    .and_then(|r| r)
            }
        };
        *state::slot_lock(&slot) = Some(result);
        state::wake(&handle);
    });
}

pub fn poll(s: &mut InstanceWin) {
    if let Some(slot) = s.screenshots.load_slot.clone() {
        let result = state::slot_lock(&slot).take();
        if result.is_some() {
            s.screenshots.load_slot = None;
            // Poll's `changed` flag only tracks `shared.revision`; bump it so
            // the window redraws with the delivered tiles.
            state::lock(&s.shared).touch();
        }
        if let Some((revision, result)) = result {
            if revision == s.screenshots.revision {
                s.screenshots.loading = false;
                match result {
                    Ok(tiles) => {
                        s.screenshots.tiles = tiles;
                        // Previews belong to the old listing; re-decode lazily.
                        s.screenshots.preview_key = None;
                        if let Some(name) = s.screenshots.pending_select.take() {
                            s.screenshots.selected = s
                                .screenshots
                                .tiles
                                .iter()
                                .find(|tile| tile.file.name() == name)
                                .map(|tile| tile.file.clone());
                        }
                    }
                    Err(error) => {
                        s.screenshots.status = format!("Could not load screenshots: {error}")
                    }
                }
            }
        }
    }

    if let Some(slot) = s.screenshots.action_slot.clone() {
        let result = state::slot_lock(&slot).take();
        if result.is_some() {
            s.screenshots.action_slot = None;
            state::lock(&s.shared).touch();
        }
        if let Some(result) = result {
            s.screenshots.busy = false;
            match result {
                Ok(Outcome::Renamed(name)) => {
                    s.screenshots.status = format!("Renamed to {name}.");
                    start_load(s, Some(name));
                }
                Ok(Outcome::Deleted) => {
                    s.screenshots.status = "Screenshot deleted.".into();
                    s.screenshots.selected = None;
                    start_load(s, None);
                }
                Ok(Outcome::Uploaded(url)) => {
                    s.screenshots.status = "Uploaded to Imgur.".into();
                    if s.screenshots.selected.is_some() {
                        s.screenshots.url = Some(url);
                    }
                }
                Err(error) => {
                    let label = s
                        .screenshots
                        .last_action
                        .map(ShotAction::label)
                        .unwrap_or("Action");
                    s.screenshots.status = format!("{label} failed: {error}");
                }
            }
        }
    }

    if let Some(slot) = s.screenshots.preview_slot.clone() {
        let result = state::slot_lock(&slot).take();
        if result.is_some() {
            s.screenshots.preview_slot = None;
            state::lock(&s.shared).touch();
        }
        if let Some((name, preview)) = result {
            if let Some(tile) = s
                .screenshots
                .tiles
                .iter_mut()
                .find(|tile| tile.file.name() == name)
            {
                if let Some((image, dimensions)) = preview {
                    tile.dimensions.get_or_insert(dimensions);
                    tile.preview = Some(image);
                }
            }
        }
    }

    if s.page == Page::Screenshots && !s.screenshots.load_started {
        s.screenshots.load_started = true;
        start_load(s, None);
        state::lock(&s.shared).touch();
    }
    if s.page == Page::Screenshots {
        // Kick the large preview once a selection exists and none is in flight.
        let needs = s
            .screenshots
            .selected
            .as_ref()
            .map(|f| f.name().to_owned())
            .is_some_and(|name| {
                s.screenshots.preview_slot.is_none()
                    && s.screenshots.preview_key.as_deref() != Some(name.as_str())
            });
        if needs {
            start_preview(s);
        }
    }
}

fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KiB", "MiB", "GiB"];
    let mut value = bytes as f32;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{} B", bytes)
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let mut year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 456) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = mp + if mp < 10 { 3 } else { -9 };
    if month <= 2 {
        year += 1;
    }
    (year, month, day)
}

fn date_label(time: SystemTime) -> Option<String> {
    let seconds = time.duration_since(UNIX_EPOCH).ok()?.as_secs() as i64;
    let (year, month, day) = civil_from_days(seconds.div_euclid(86_400));
    Some(format!("{year:04}-{month:02}-{day:02}"))
}

fn metadata_line(tile: &Tile) -> String {
    let mut parts = Vec::new();
    if let Some(date) = tile.captured.and_then(date_label) {
        parts.push(date);
    }
    if let Some(size) = tile.size_bytes {
        parts.push(format_bytes(size));
    }
    parts.join(" · ")
}

fn pill_button_tx<S: 'static>(
    key: &'static str,
    icon: &'static rune::Icon,
    label: impl Into<String>,
    p: &Palette,
    enabled: bool,
    on_press: impl Fn(&mut S, &mut Tx) + 'static,
) -> El {
    let label = label.into();
    let fg = if enabled { p.on_accent } else { p.muted_text };
    let button = row()
        .key(key)
        .role("button")
        .label(label.clone())
        .h(34.0)
        .px(16.0)
        .center()
        .gap(7.0)
        .radius(999.0)
        .child(rune::icon(icon, 15.0).color(fg))
        .child(text(label).font(type_::LABEL).color(fg));
    if enabled {
        button
            .fill(p.accent)
            .linear_gradient(
                std::f32::consts::FRAC_PI_2,
                [
                    (0.0, p.accent_secondary),
                    (0.55, p.accent),
                    (1.0, p.accent_tertiary),
                ],
            )
            .border_gradient(
                1.0,
                rune::Color::WHITE.alpha(0.45),
                p.accent_tertiary.alpha(0.7),
            )
            .hover_border(rune::Color::WHITE.alpha(0.72))
            .press_scale(0.95)
            .shadow(4.0, 16.0, p.accent.alpha(if p.dark { 0.3 } else { 0.18 }))
            .on_press_tx(on_press)
    } else {
        button
            .fill(p.panel.alpha(0.55))
            .border(1.0, p.border.alpha(0.5))
    }
}

fn missing_image_note(label: &'static str, p: &Palette) -> El {
    col()
        .w_full()
        .h_full()
        .center()
        .gap(7.0)
        .child(
            el().size(42.0, 42.0)
                .radius(999.0)
                .center()
                .fill(p.accent.alpha(0.12))
                .child(rune::icon(&crate::icons::IMAGE, 20.0).color(p.accent)),
        )
        .child(text(label).font(type_::LABEL).color(p.muted_text))
}

fn screenshot_card(index: usize, tile: &Tile, active: bool, enabled: bool, p: &Palette) -> El {
    let target = tile.file.clone();
    let target_name = target.name().to_owned();
    let image = match &tile.thumb {
        Some(image) => el()
            .w_full()
            .h_full()
            .pixels_fit(image.pixels(), SurfaceFit::Fit),
        None => missing_image_note("Preview unavailable", p),
    };
    let caption = metadata_line(tile);
    let mut card = col()
        .key(format!("screenshot-{index}"))
        .role("button")
        .label(target_name.clone())
        .w(224.0)
        .padding(10.0)
        .gap(8.0)
        .radius(12.0)
        .fill(if active {
            p.surface_elevated.mix(p.accent, 0.08)
        } else {
            p.surface_elevated
        })
        .child(
            el().key(format!("screenshot-frame-{index}"))
                .w_full()
                .h(114.0)
                .radius(9.0)
                .clip_rounded(9.0)
                .fill(p.base)
                .border(1.0, p.border.alpha(0.7))
                .child(image),
        )
        .child(
            text(target_name)
                .font(type_::LABEL)
                .color(p.text)
                .max_w(196.0)
                .truncate(),
        )
        .child(
            text(if caption.is_empty() {
                "PNG capture".into()
            } else {
                caption
            })
            .font(type_::MONO_CAPTION)
            .color(p.muted_text)
            .max_w(196.0)
            .truncate(),
        );
    if active {
        card = card
            .border_gradient(1.5, p.accent, p.accent_tertiary)
            .shadow(5.0, 20.0, p.accent.alpha(if p.dark { 0.34 } else { 0.2 }));
    } else {
        card = card
            .border(1.0, p.border)
            .hover_fill(p.hover.alpha(0.55))
            .hover_border(p.accent.alpha(0.55))
            .shadow(
                3.0,
                12.0,
                p.shadow_color.alpha(if p.dark { 0.22 } else { 0.1 }),
            );
    }
    if enabled {
        card.press_fill(p.press)
            .press_scale(0.97)
            .on_press(move |s: &mut InstanceWin| {
                if !s.screenshots.busy && !s.screenshots.loading && s.screenshots.dialog.is_none() {
                    s.screenshots.status.clear();
                    s.screenshots.selected = Some(target.clone());
                    s.screenshots.url = None;
                }
            })
    } else {
        card.opacity(0.62)
    }
}

fn empty_gallery(loading: bool, shots_dir: Option<PathBuf>, p: &Palette) -> El {
    let open_dir = shots_dir.clone();
    let mut card = ui::elevated_card("shots-empty-card", p)
        .w(430.0)
        .padding(24.0)
        .gap(11.0)
        .center()
        .child(
            el().size(78.0, 78.0)
                .radius(999.0)
                .center()
                .fill(p.accent.alpha(0.13))
                .border(1.0, p.accent.alpha(0.28))
                .shadow(3.0, 18.0, p.accent.alpha(0.16))
                .child(rune::icon(&crate::icons::CAMERA, 34.0).color(p.accent)),
        )
        .child(
            text(if loading {
                "Developing your gallery…"
            } else {
                "No screenshots yet"
            })
            .font(type_::TITLE)
            .color(p.text),
        )
        .child(
            text(if loading {
                "Looking for captured moments in this instance."
            } else {
                "Press F2 in-game to capture moments, then come back here to relive them."
            })
            .font(type_::BODY)
            .color(p.secondary_text),
        );
    if !loading {
        card = card.child(pill_button_tx(
            "empty-open-screenshots-folder",
            &crate::icons::FOLDER_OPEN,
            "Open Folder",
            p,
            shots_dir.is_some(),
            move |s: &mut InstanceWin, tx: &mut Tx| {
                if let Some(dir) = open_dir.clone() {
                    if let Err(error) = tx.open_path(&dir) {
                        s.screenshots.status = format!("Could not open {}: {error}", dir.display());
                    }
                }
            },
        ));
    }
    col()
        .key("shots-empty-state")
        .w_full()
        .h_full()
        .center()
        .child(card)
}

fn featured_stage(selected: &Screenshot, tile: Option<&Tile>, p: &Palette) -> El {
    let name = selected.name().to_owned();
    let preview = match tile.and_then(|tile| tile.preview.as_ref()) {
        Some(image) => el()
            .w_full()
            .h_full()
            .pixels_fit(image.pixels(), SurfaceFit::Fit),
        None => missing_image_note(
            if tile.is_some() {
                "Loading preview…"
            } else {
                "Preview unavailable"
            },
            p,
        ),
    };
    let mut pills = row()
        .key("shot-feature-metadata")
        .w_full()
        .flex_wrap()
        .gap(6.0);
    if let Some(tile) = tile {
        if let Some([width, height]) = tile.dimensions {
            pills = pills.child(ui::icon_pill_badge(
                &crate::icons::IMAGE,
                format!("{width} × {height}"),
                p.accent_secondary,
                p,
            ));
        }
        if let Some(date) = tile.captured.and_then(date_label) {
            pills = pills.child(ui::icon_pill_badge(
                &crate::icons::CAMERA,
                date,
                p.accent,
                p,
            ));
        }
        if let Some(size) = tile.size_bytes {
            pills = pills.child(ui::pill_badge(format_bytes(size), p.accent_tertiary, p));
        }
    }
    if tile.is_none() {
        pills = pills.child(ui::pill_badge("Metadata unavailable", p.warning, p));
    }

    ui::elevated_card("shot-feature", p)
        .w_full()
        .h(272.0)
        .padding(12.0)
        .child(
            row()
                .key("shot-feature-layout")
                .w_full()
                .h_full()
                .gap(14.0)
                .child(
                    el()
                        .key("shot-feature-frame")
                        .w(410.0)
                        .h_full()
                        .radius(12.0)
                        .clip_rounded(12.0)
                        .fill(p.base)
                        .border(1.0, p.strong_border.alpha(0.75))
                        .shadow(4.0, 16.0, p.shadow_color.alpha(if p.dark { 0.28 } else { 0.12 }))
                        .child(preview),
                )
                .child(
                    col()
                        .key("shot-feature-copy")
                        .grow(1.0)
                        .min_w(0.0)
                        .h_full()
                        .gap(9.0)
                        .py(4.0)
                        .child(ui::icon_pill_badge(
                            &crate::icons::SPARKLES,
                            "Featured capture",
                            p.accent,
                            p,
                        ))
                        .child(text(name).font(type_::TITLE).color(p.text).truncate())
                        .child(pills)
                        .child(
                            text("A larger look at the selected memory. Use the gallery actions to copy, open, share, rename or remove it.")
                                .font(type_::BODY)
                                .color(p.secondary_text),
                        )
                        .child(el().grow(1.0).h(1.0))
                        .child(
                            row()
                                .key("shot-feature-actions-hint")
                                .gap(6.0)
                                .center_y()
                                .child(rune::icon(&crate::icons::STAR, 13.0).color(p.accent))
                                .child(
                                    text("Selected in the gallery below")
                                        .font(type_::LABEL)
                                        .color(p.muted_text),
                                ),
                        ),
                ),
        )
}

pub fn view(s: &InstanceWin, p: &Palette) -> El {
    let page = &s.screenshots;
    let selected = page.selected.is_some();
    let actions_disabled = page.busy || page.loading || page.dialog.is_some();
    let selected_tile = page
        .selected
        .as_ref()
        .and_then(|sel| page.tiles.iter().find(|tile| &tile.file == sel));
    let has_thumb = selected_tile.is_some_and(|tile| tile.thumb.is_some());
    let copy_image = selected_tile
        .and_then(|tile| tile.preview.as_ref().or(tile.thumb.as_ref()))
        .filter(|image| image.is_ready())
        .cloned();
    let selected_path = page.root.as_ref().and_then(|root| {
        page.selected
            .as_ref()
            .map(|selected| root.join("screenshots").join(selected.name()))
    });

    let mut strip_top: Vec<El> = Vec::new();
    let copy_image_for_button = copy_image.clone();
    strip_top.push(ui::icon_strip_button_tx(
        "copy-screenshot-image",
        &crate::icons::COPY,
        "Copy Image",
        p,
        !actions_disabled && copy_image.is_some(),
        move |_s: &mut InstanceWin, tx: &mut Tx| {
            if let Some(image) = copy_image_for_button.clone() {
                tx.copy_image_then(&image, |s: &mut InstanceWin, result, _| {
                    s.screenshots.status = match result {
                        Ok(()) => "Image copied to clipboard.".into(),
                        Err(error) => format!("Copy failed: {error}"),
                    };
                });
            }
        },
    ));
    let open_selected_path = selected_path.clone();
    strip_top.push(ui::icon_strip_button_tx(
        "open-screenshot",
        &crate::icons::EXTERNAL_LINK,
        "Open",
        p,
        !actions_disabled && selected_path.is_some(),
        move |s: &mut InstanceWin, tx: &mut Tx| {
            if let Some(path) = open_selected_path.clone() {
                if let Err(error) = tx.open_path(&path) {
                    s.screenshots.status = format!("Could not open {}: {error}", path.display());
                }
            }
        },
    ));
    for (action, label, icon, key, extra_enabled) in [
        (
            ShotAction::Upload,
            "Upload",
            &crate::icons::UPLOAD,
            "screenshot-upload",
            has_thumb,
        ),
        (
            ShotAction::Rename,
            "Rename",
            &crate::icons::PENCIL,
            "screenshot-rename",
            true,
        ),
        (
            ShotAction::Delete,
            "Delete",
            &crate::icons::TRASH,
            "screenshot-delete",
            true,
        ),
    ] {
        strip_top.push(ui::icon_strip_button(
            key,
            icon,
            label,
            p,
            !actions_disabled && selected && extra_enabled,
            move |s: &mut InstanceWin| open_dialog(s, action),
        ));
    }

    let shots_dir = page.root.as_ref().map(|root| root.join("screenshots"));
    let view_dir = shots_dir.clone();
    let strip_bottom: Vec<El> = vec![
        ui::icon_strip_button(
            "refresh-screenshots",
            &crate::icons::REFRESH,
            "Refresh",
            p,
            !actions_disabled,
            |s: &mut InstanceWin| {
                s.screenshots.status.clear();
                start_load(s, None);
            },
        ),
        ui::icon_strip_button_tx(
            "view-screenshots-folder",
            &crate::icons::FOLDER_OPEN,
            "View Folder",
            p,
            shots_dir.is_some(),
            move |s: &mut InstanceWin, tx: &mut Tx| {
                if let Some(dir) = view_dir.clone() {
                    if let Err(error) = tx.open_path(&dir) {
                        s.screenshots.status = format!("Could not open {}: {error}", dir.display());
                    }
                }
            },
        ),
    ];

    let mut grid = row()
        .key("shots-grid")
        .w_full()
        .flex_wrap()
        .gap(14.0)
        .padding(2.0);
    for (index, tile) in page.tiles.iter().enumerate() {
        let active = page.selected.as_ref() == Some(&tile.file);
        grid = grid.child(screenshot_card(index, tile, active, !actions_disabled, p));
    }

    let grid_scroll = col()
        .key("shots-scroll")
        .scroll(ScrollSpec::default())
        .grow(1.0)
        .min_h(0.0)
        .w_full()
        .padding(4.0);
    let grid_scroll = if page.tiles.is_empty() {
        grid_scroll.child(empty_gallery(page.loading, shots_dir.clone(), p))
    } else {
        grid_scroll.child(grid)
    };

    let mut gallery = col()
        .key("shots-gallery")
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .h_full()
        .padding(12.0)
        .gap(12.0);
    if let Some(selected_shot) = page.selected.as_ref() {
        gallery = gallery.child(featured_stage(selected_shot, selected_tile, p));
    }
    gallery = gallery.child(grid_scroll);

    let root_label = page
        .root
        .as_ref()
        .map(|root| root.join("screenshots").display().to_string())
        .unwrap_or_else(|| "Screenshots".into());
    let count_label = match page.tiles.len() {
        1 => "1 capture".to_owned(),
        count => format!("{count} captures"),
    };

    let mut content = col()
        .key("screenshots-page")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .fill(p.window)
        .child(
            row()
                .key("shots-header")
                .w_full()
                .h(56.0)
                .px(14.0)
                .center_y()
                .gap(10.0)
                .fill(p.panel)
                .gradient(p.surface_elevated, p.panel)
                .border_sides([0.0, 0.0, 1.0, 0.0], p.border)
                .child(
                    el().size(34.0, 34.0)
                        .radius(999.0)
                        .center()
                        .fill(p.accent.alpha(0.13))
                        .border(1.0, p.accent.alpha(0.25))
                        .child(rune::icon(&crate::icons::CAMERA, 17.0).color(p.accent)),
                )
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(1.0)
                        .child(text("Screenshot Gallery").font(type_::TITLE).color(p.text))
                        .child(
                            text(root_label)
                                .font(type_::LABEL)
                                .color(p.muted_text)
                                .truncate(),
                        ),
                )
                .child(ui::icon_pill_badge(
                    &crate::icons::IMAGE,
                    count_label,
                    p.accent,
                    p,
                )),
        );
    if !page.status.is_empty() {
        content = content.child(
            row().key("shots-status").w_full().px(14.0).py(5.0).child(
                text(page.status.clone())
                    .font(type_::LABEL)
                    .color(p.secondary_text)
                    .truncate(),
            ),
        );
    }
    if let Some(url) = &page.url {
        let open_url = url.clone();
        let copy_url = url.clone();
        content = content.child(
            row()
                .key("shots-url-row")
                .gap(8.0)
                .px(14.0)
                .py(4.0)
                .child(button_tx(
                    "open-imgur-url",
                    url.clone(),
                    p,
                    true,
                    move |_s: &mut InstanceWin, tx: &mut Tx| {
                        let _ = tx.open_url(&open_url);
                    },
                ))
                .child(button_tx(
                    "copy-imgur-url",
                    "Copy Link",
                    p,
                    true,
                    move |s: &mut InstanceWin, tx: &mut Tx| {
                        tx.copy(copy_url.clone());
                        s.screenshots.status = "Link copied to clipboard.".into();
                    },
                )),
        );
    }
    content = content.child(
        row()
            .key("shots-body")
            .grow(1.0)
            .min_h(0.0)
            .w_full()
            .child(gallery)
            .child(ui::action_strip(
                "screenshots-strip",
                p,
                strip_top,
                strip_bottom,
            )),
    );

    if let Some(dialog) = &page.dialog {
        content = content.child(dialog_overlay(dialog, p));
    }
    content
}

fn dialog_overlay(dialog: &ShotDialog, p: &Palette) -> El {
    let (title, message): (String, String) = if dialog.missing_key {
        (
            "Imgur client ID required".into(),
            format!(
                "Add a client ID in Settings → API Keys or set {IMGUR_CLIENT_ID_ENV}. No screenshot was sent."
            ),
        )
    } else {
        match dialog.action {
            ShotAction::Rename => (
                "Rename screenshot".into(),
                "Enter a new file name. The .png extension is kept.".into(),
            ),
            ShotAction::Delete => (
                "Delete screenshot?".into(),
                format!(
                    "Permanently delete {}? This cannot be undone.",
                    dialog.target.name()
                ),
            ),
            ShotAction::Upload => (
                "Upload screenshot to Imgur?".into(),
                format!(
                    "Send {} to Imgur? Anyone with the link can view the image.",
                    dialog.target.name()
                ),
            ),
        }
    };
    let mut card = col()
        .key("shot-dialog")
        .gap(10.0)
        .child(text(title).font(type_::TITLE).color(p.text))
        .child(text(message).font(type_::BODY).color(p.secondary_text));
    if dialog.action == ShotAction::Rename && !dialog.missing_key {
        card = card.child(
            text_input(&dialog.input, type_::BODY)
                .key("shot-rename-input")
                .single_line()
                .w_full()
                .h(30.0)
                .px(6.0)
                .border(1.0, p.border)
                .radius(6.0)
                .on_edit(|s: &mut InstanceWin| match s.screenshots.dialog.as_mut() {
                    Some(d) => &mut d.input,
                    None => unreachable!(),
                }),
        );
    }
    card = card.child(
        row()
            .key("shot-dialog-buttons")
            .w_full()
            .gap(8.0)
            .justify_end()
            .child(ui::button(
                "cancel-screenshot-action",
                if dialog.missing_key {
                    "Close"
                } else {
                    "Cancel"
                },
                p,
                true,
                |s: &mut InstanceWin| s.screenshots.dialog = None,
            ))
            .child({
                let show_confirm = !dialog.missing_key;
                let action = dialog.action;
                ui::button(
                    "confirm-screenshot-action",
                    action.label(),
                    p,
                    show_confirm,
                    move |s: &mut InstanceWin| {
                        apply_dialog(s);
                    },
                )
            }),
    );
    ui::modal_backdrop::<InstanceWin>(card, p, 400.0, |s: &mut InstanceWin| {
        s.screenshots.dialog = None;
    })
}
