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
use prism_core::screenshots::{
    imgur_client_id, upload_to_imgur, Screenshot, IMGUR_CLIENT_ID_ENV,
};
use rune::tok::type_;
use rune::{col, el, row, text, text_input, El, Image, ImageCache, ScrollSpec, SurfaceFit, TextEdit, Tx};
use std::io::Cursor;
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Clone)]
struct Tile {
    file: Screenshot,
    thumb: Option<Image>,
    preview: Option<Image>,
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
    preview_slot: Option<state::TaskSlot<(String, Option<Image>)>>,
}

fn decode_rgba(png: &[u8], max_w: u32, max_h: u32) -> Option<(u32, u32, Arc<[u8]>)> {
    let mut reader = image::ImageReader::with_format(Cursor::new(png), image::ImageFormat::Png);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(16_384);
    limits.max_image_height = Some(16_384);
    limits.max_alloc = Some(128 * 1024 * 1024);
    reader.limits(limits);
    let buffer = reader.decode().ok()?.thumbnail(max_w, max_h).into_rgba8();
    let (w, h) = (buffer.width(), buffer.height());
    Some((w, h, Arc::from(buffer.into_raw())))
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
                    let thumb = file
                        .read_png()
                        .ok()
                        .and_then(|bytes| decode_rgba(&bytes, 240, 144))
                        .and_then(|(w, h, px)| cache.as_ref().map(|c| c.rgba(w, h, px)));
                    Tile {
                        file,
                        thumb,
                        preview: None,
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
    if s
        .screenshots
        .tiles
        .iter()
        .any(|tile| tile.file.name() == name && tile.preview.is_some())
    {
        return;
    }
    let slot = state::task_slot::<(String, Option<Image>)>();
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

fn file_preview(file: &Screenshot, cache: &Option<ImageCache>) -> Option<Image> {
    let bytes = file.read_png().ok()?;
    let (w, h, px) = decode_rgba(&bytes, 1024, 768)?;
    Some(cache.as_ref()?.rgba(w, h, px))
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
        s.screenshots.status =
            "The instance game folder changed. Refresh and try again.".into();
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
                    Ok(bytes) => upload_to_imgur(
                        client_id.as_deref().unwrap(),
                        target.name(),
                        bytes,
                    )
                    .await
                    .map(|url| Outcome::Uploaded(url.to_string())),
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
                                        path.file_name()
                                            .unwrap()
                                            .to_string_lossy()
                                            .into_owned(),
                                    )
                                })
                                .map_err(|error| error.to_string())
                        } else {
                            target.delete().map(|()| Outcome::Deleted).map_err(|e| e.to_string())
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
        if let Some((name, image)) = result {
            if let Some(tile) = s
                .screenshots
                .tiles
                .iter_mut()
                .find(|tile| tile.file.name() == name)
            {
                tile.preview = image;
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

pub fn view(s: &InstanceWin, p: &Palette) -> El {
    let page = &s.screenshots;
    let selected = page.selected.is_some();
    let actions_disabled = page.busy || page.loading || page.dialog.is_some();
    let has_thumb = page
        .selected
        .as_ref()
        .and_then(|sel| page.tiles.iter().find(|tile| &tile.file == sel))
        .is_some_and(|tile| tile.thumb.is_some());

    // -- right-hand action strip (upstream PrismLauncher layout) -------------
    // Selection actions keep the toolbar's availability rules; Refresh stays
    // at the bottom (the port has no file watcher, unlike upstream).
    let mut strip_top: Vec<El> = Vec::new();
    for (action, label, key) in [
        (ShotAction::Upload, "Upload", "screenshot-upload"),
        (ShotAction::Delete, "Delete", "screenshot-delete"),
        (ShotAction::Rename, "Rename", "screenshot-rename"),
    ] {
        let needs_thumb = action == ShotAction::Upload && !has_thumb;
        strip_top.push(ui::strip_button(
            key,
            label,
            p,
            !actions_disabled && selected && !needs_thumb,
            move |s: &mut InstanceWin| open_dialog(s, action),
        ));
    }
    let shots_dir = page.root.as_ref().map(|root| root.join("screenshots"));
    let view_dir = shots_dir.clone();
    let strip_bottom: Vec<El> = vec![
        ui::icon_strip_button("refresh-screenshots", &crate::icons::REFRESH, "Refresh", p, !actions_disabled, |s: &mut InstanceWin| {
            s.screenshots.status.clear();
            start_load(s, None);
        }),
        ui::icon_strip_button_tx("view-screenshots-folder", &crate::icons::FOLDER_OPEN, "View Folder", p, shots_dir.is_some(), move |s: &mut InstanceWin, tx: &mut Tx| {
            if let Some(dir) = view_dir.clone() {
                if let Err(error) = tx.open_path(&dir) {
                    s.screenshots.status = format!("Could not open {}: {error}", dir.display());
                }
            }
        }),
    ];

    // Thumbnail grid.
    let mut grid = row().key("shots-grid").w_full().flex_wrap().gap(12.0);
    for (index, tile) in page.tiles.iter().enumerate() {
        let target = tile.file.clone();
        let target_name = target.name().to_owned();
        let active = page.selected.as_ref() == Some(&target);
        let preview_el = match &tile.thumb {
            Some(image) => el()
                .w_full()
                .h(114.0)
                .fill(p.base)
                .center()
                .child(
                    el()
                        .w(200.0)
                        .h(110.0)
                        .pixels_fit(image.pixels(), SurfaceFit::Fit),
                ),
            None => el()
                .w_full()
                .h(114.0)
                .fill(p.base)
                .center()
                .child(text("Preview unavailable").font(type_::LABEL).color(p.muted_text)),
        };
        grid = grid.child(
            col()
                .key(format!("screenshot-{index}"))
                .role("button")
                .label(target_name.clone())
                .w(204.0)
                .padding(8.0)
                .gap(4.0)
                .radius(0.0)
                .fill(if active { p.selection } else { p.panel })
                .hover_fill(p.hover)
                .on_press(move |s: &mut InstanceWin| {
                    if !s.screenshots.busy && !s.screenshots.loading && s.screenshots.dialog.is_none() {
                        s.screenshots.status.clear();
                        s.screenshots.selected = Some(target.clone());
                        s.screenshots.url = None;
                    }
                })
                .child(preview_el)
                .child(
                    text(target_name)
                        .font(type_::LABEL)
                        .color(p.secondary_text)
                        .max_w(188.0)
                        .truncate(),
                ),
        );
    }

    let grid_scroll = col()
        .key("shots-scroll")
        .scroll(ScrollSpec::default())
        .grow(1.0)
        .min_h(0.0)
        .w_full()
        .padding(8.0);
    let grid_scroll = if page.tiles.is_empty() {
        grid_scroll.child(
            text(if page.loading {
                "Loading screenshots…".to_owned()
            } else {
                "No screenshots.".to_owned()
            })
            .font(type_::BODY)
            .color(p.muted_text),
        )
    } else {
        grid_scroll.child(grid)
    };

    // Large preview pane for the selected screenshot.
    let preview_pane = page.selected.as_ref().map(|sel| {
        let name = sel.name().to_owned();
        let tile = page.tiles.iter().find(|tile| &tile.file == sel);
        let body_el = match tile.and_then(|t| t.preview.as_ref()) {
            Some(image) => el()
                .w_full()
                .h_full()
                .pixels_fit(image.pixels(), SurfaceFit::Fit),
            None => el()
                .w_full()
                .h_full()
                .center()
                .child(
                    text(if tile.is_some() { "Loading preview…" } else { "Preview unavailable" })
                        .font(type_::BODY)
                        .color(p.muted_text),
                ),
        };
        col()
            .key("shot-preview")
            .w(320.0)
            .h_full()
            .min_h(0.0)
            .fill(p.panel)
            .border_sides([0.0, 0.0, 0.0, 1.0], p.border)
            .child(
                row()
                    .key("shot-preview-name")
                    .w_full()
                    .h(36.0)
                    .px(10.0)
                    .center_y()
                    .border_sides([0.0, 0.0, 1.0, 0.0], p.border)
                    .child(text(name).font(type_::LABEL).color(p.text).truncate()),
            )
            .child(body_el.grow(1.0).min_h(0.0).w_full())
    });

    let root_label = page
        .root
        .as_ref()
        .map(|root| root.join("screenshots").display().to_string())
        .unwrap_or_else(|| "Screenshots".into());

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
                .h(36.0)
                .px(12.0)
                .center_y()
                .fill(p.panel)
                .border_sides([0.0, 0.0, 1.0, 0.0], p.border)
                .child(text(root_label).font(type_::TITLE).color(p.text).truncate()),
        );
    if !page.status.is_empty() {
        content = content.child(
            text(page.status.clone())
                .font(type_::MONO_CAPTION)
                .color(p.secondary_text)
                .px(12.0),
        );
    }
    if let Some(url) = &page.url {
        let open_url = url.clone();
        let copy_url = url.clone();
        content = content.child(
            row()
                .key("shots-url-row")
                .gap(8.0)
                .px(12.0)
                .child(button_tx("open-imgur-url", url.clone(), p, true, move |_s: &mut InstanceWin, tx: &mut Tx| {
                    let _ = tx.open_url(&open_url);
                }))
                .child(button_tx("copy-imgur-url", "Copy Link", p, true, move |s: &mut InstanceWin, tx: &mut Tx| {
                    tx.copy(copy_url.clone());
                    s.screenshots.status = "Link copied to clipboard.".into();
                })),
        );
    }
    let mut body = row().key("shots-body").grow(1.0).min_h(0.0).w_full();
    body = body.child(grid_scroll);
    if let Some(pane) = preview_pane {
        body = body.child(pane);
    }
    body = body.child(ui::action_strip("screenshots-strip", p, strip_top, strip_bottom));
    content = content.child(body);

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
                .radius(0.0)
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
                if dialog.missing_key { "Close" } else { "Cancel" },
                p,
                true,
                |s: &mut InstanceWin| s.screenshots.dialog = None,
            ))
            .child({
                let show_confirm = !dialog.missing_key;
                let action = dialog.action;
                ui::button("confirm-screenshot-action", action.label(), p, show_confirm, move |s: &mut InstanceWin| {
                    apply_dialog(s);
                })
            }),
    );
    ui::modal_backdrop::<InstanceWin>(card, p, 400.0, |s: &mut InstanceWin| {
        s.screenshots.dialog = None;
    })
}
