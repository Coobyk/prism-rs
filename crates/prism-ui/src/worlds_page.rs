//! Instance window page: worlds and per-world data packs.
//!
//! RUNE-PORT: legacy had separate "Worlds" and "Data Packs" pages. The Rune
//! instance window's page list is fixed and has no data packs page, so both
//! live here behind a Worlds / Data Packs section switch (see
//! `datapacks_page.rs`, included below so it stays inside this module).

use crate::instance_window::{InstanceWin, Page};
use crate::state::{self, Shared, TaskSlot};
use crate::ui::{self, Palette};
use prism_core::instance::Instance;
use prism_core::launch::QuickPlayTarget;
use prism_core::tools::Tool;
use prism_core::worlds::{RenameOutcome, World, WorldDetails};
use rune::tok::type_;
use rune::{col, el, row, text, text_input, El, FileDialogOptions, ScrollSpec, TextEdit};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

#[path = "datapacks_page.rs"]
pub mod datapacks_page;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Section {
    #[default]
    Worlds,
    DataPacks,
}

#[derive(Clone, Default)]
pub struct WorldCardFacts {
    pub icon_path: Option<PathBuf>,
    pub size_bytes: Option<u64>,
    pub datapacks: Option<usize>,
}

pub enum WorldRow {
    Java {
        world: World,
        details: Result<WorldDetails, String>,
        facts: WorldCardFacts,
    },
    Horizon(String),
}

impl WorldRow {
    fn folder(&self) -> &str {
        match self {
            Self::Java { world, .. } => world.name(),
            Self::Horizon(folder) => folder,
        }
    }
}

pub struct WorldList {
    game_root: PathBuf,
    rows: Vec<WorldRow>,
    error: Option<String>,
}

#[derive(Clone, Copy)]
pub enum WorldAction {
    Rename,
    Copy,
    Delete,
}

impl WorldAction {
    fn label(self) -> &'static str {
        match self {
            Self::Rename => "Rename",
            Self::Copy => "Copy",
            Self::Delete => "Delete",
        }
    }
}

pub struct WorldDialog {
    action: WorldAction,
    target: World,
    /// Display name (LevelName), used in dialog text.
    name: String,
    input: Option<TextEdit>,
    error: Option<String>,
}

#[derive(Default)]
pub struct State {
    pub section: Section,
    pub list: Option<WorldList>,
    pub refresh: Option<TaskSlot<Result<WorldList, String>>>,
    pub status: Option<String>,
    pub busy: bool,
    pub action: Option<TaskSlot<Result<String, String>>>,
    pub action_label: String,
    pub dialog: Option<WorldDialog>,
    pub was_running: bool,
    /// Instance root the current list was loaded for; changes reset the page.
    pub instance_root: Option<PathBuf>,
    /// Selected world folder name; the action strip's Join/Rename/Copy/
    /// Delete/Copy Seed act on it, like upstream's worlds list.
    pub selected: Option<String>,
    /// A file drag the worlds section accepts is hovering it.
    pub drop_over: bool,
    pub datapacks: datapacks_page::State,
}

fn current_instance(s: &InstanceWin) -> io::Result<Instance> {
    state::lock(&s.shared)
        .instances
        .get(&s.instance_id)
        .filter(|instance| instance.root.join("instance.cfg").is_file())
        .cloned()
        .ok_or_else(|| io::Error::other("The instance no longer exists"))
}

fn directory_size(path: &Path) -> Option<u64> {
    fn visit(path: &Path, depth: usize, total: &mut u64) {
        if depth > 32 {
            return;
        }
        let Ok(entries) = fs::read_dir(path) else {
            return;
        };
        for entry in entries.flatten() {
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if meta.is_dir() {
                visit(&entry.path(), depth + 1, total);
            } else {
                *total = total.saturating_add(meta.len());
            }
        }
    }

    let mut total = 0;
    visit(path, 0, &mut total);
    Some(total)
}

fn datapack_count(world_path: &Path) -> Option<usize> {
    let count_entries = |path: &Path| {
        fs::read_dir(path)
            .ok()
            .map(|entries| entries.flatten().count())
    };
    let enabled = count_entries(&world_path.join("datapacks"));
    let disabled = count_entries(&world_path.join("datapacks.disabled"));
    match (enabled, disabled) {
        (Some(enabled), Some(disabled)) => Some(enabled + disabled),
        (Some(enabled), None) => Some(enabled),
        (None, Some(disabled)) => Some(disabled),
        (None, None) => None,
    }
}

/// Presentation-only facts gathered on the refresh worker so the frame loop
/// never touches the filesystem.
fn world_card_facts(world: &World) -> WorldCardFacts {
    let path = world.world_path().ok();
    let icon_path = path
        .as_ref()
        .map(|path| path.join("icon.png"))
        .filter(|path| path.is_file());
    let size_bytes = path.as_deref().and_then(directory_size);
    let datapacks = path.as_deref().and_then(datapack_count);
    WorldCardFacts {
        icon_path,
        size_bytes,
        datapacks,
    }
}

fn start_refresh(s: &mut InstanceWin) {
    let Ok(inst) = current_instance(s) else {
        s.worlds.list = None;
        return;
    };
    let game_root = inst.game_root();
    let horizon = inst.is_external();
    let horizon_worlds = if horizon { inst.worlds() } else { Vec::new() };
    let slot = state::task_slot::<Result<WorldList, String>>();
    s.worlds.refresh = Some(slot.clone());
    let handle = s.shared.clone();
    let runtime = state::lock(&s.shared).runtime.clone();
    runtime.handle().spawn_blocking(move || {
        let list = if horizon {
            WorldList {
                game_root,
                rows: horizon_worlds.into_iter().map(WorldRow::Horizon).collect(),
                error: None,
            }
        } else {
            match World::list(&game_root) {
                Ok(worlds) => WorldList {
                    game_root,
                    rows: worlds
                        .into_iter()
                        .map(|world| {
                            let details = world.details().map_err(|e| e.to_string());
                            let facts = world_card_facts(&world);
                            WorldRow::Java {
                                world,
                                details,
                                facts,
                            }
                        })
                        .collect(),
                    error: None,
                },
                Err(error) => WorldList {
                    game_root,
                    rows: Vec::new(),
                    error: Some(format!("Could not list worlds: {error}")),
                },
            }
        };
        *state::slot_lock(&slot) = Some(Ok(list));
        state::wake(&handle);
    });
}

fn join_world(s: &mut InstanceWin, folder: String, world: Option<World>) {
    let result = current_instance(s).and_then(|inst| {
        if let Some(world) = &world {
            if inst.game_root() != world.game_root() {
                return Err(io::Error::other("The instance game folder changed"));
            }
            world.world_path()?;
        }
        Ok(())
    });
    match result {
        Err(error) => {
            s.worlds.status = Some(format!("Could not join world: {error}"));
            start_refresh(s);
        }
        Ok(()) => {
            let id = s.instance_id.clone();
            Shared::start_launch_with(
                &s.shared,
                &id,
                Some(QuickPlayTarget::Singleplayer { world: folder }),
            );
        }
    }
}

fn open_world_folder(s: &mut InstanceWin, world: Option<World>) {
    let result = (|| {
        let game_root = current_instance(s)?.game_root();
        let folder = match &world {
            Some(world) if world.game_root() == game_root => world.world_path()?,
            Some(_) => return Err(io::Error::other("The instance game folder changed")),
            None => game_root.join("saves"),
        };
        if !folder.is_dir() {
            return Err(io::Error::other("No saves folder yet"));
        }
        datapacks_page::open_folder(&folder)
    })();
    s.worlds.status = result
        .err()
        .map(|error| format!("Could not open folder: {error}"));
}

fn mcedit_world(s: &mut InstanceWin, world: World) {
    let settings_path = state::lock(&s.shared).paths.global_config();
    let settings = prism_core::settings::Settings::load(&settings_path);
    let editor = Tool::MCEdit;
    if editor.check(&editor.path(&settings)).is_err() {
        s.worlds.status = Some(
            "No MCEdit found or set up. Set the MCEdit path in Settings → External Tools.".into(),
        );
        return;
    }
    let result = (|| {
        let inst = current_instance(s)?;
        if inst.game_root() != world.game_root() {
            return Err(io::Error::other("The instance game folder changed"));
        }
        let shared = state::lock(&s.shared);
        let lock = crate::instance_lock::acquire(&shared.paths, &inst).map_err(|error| {
            if error.kind() == io::ErrorKind::WouldBlock {
                io::Error::new(
                    error.kind(),
                    "Minecraft is running for this instance; close it before editing worlds in MCEdit.",
                )
            } else {
                error
            }
        })?;
        drop(lock);
        drop(shared);
        editor.open_world(&settings, &world.world_path()?)
    })();
    s.worlds.status = Some(match result {
        Ok(()) => "MCEdit started".into(),
        Err(error) => format!("Could not start MCEdit: {error}"),
    });
}

/// Validate the instance/running state, take the instance lock, then import
/// each source (world `.zip` or folder) into `saves/` off the UI thread.
/// Shares the `action` slot with the rename/copy/delete flow so `poll`
/// reports the outcome and refreshes the list.
fn start_world_import(s: &mut InstanceWin, sources: Vec<PathBuf>) {
    if sources.is_empty() || s.worlds.busy {
        return;
    }
    let guard = (|| {
        let inst = current_instance(s)?;
        if inst.is_external() {
            return Err(io::Error::other("World import is only for Java instances"));
        }
        let shared = state::lock(&s.shared);
        if shared.is_running(&s.instance_id) {
            return Err(io::Error::other("Stop Minecraft before importing worlds"));
        }
        let lock = crate::instance_lock::acquire(&shared.paths, &inst)?;
        Ok((shared.runtime.clone(), lock, inst.game_root()))
    })();
    let (runtime, lock, game_root) = match guard {
        Ok(guard) => guard,
        Err(error) => {
            s.worlds.status = Some(format!("Import failed: {error}"));
            return;
        }
    };
    s.worlds.busy = true;
    s.worlds.action_label = "Import".into();
    s.worlds.status = Some("Importing world…".into());
    let slot = state::task_slot::<Result<String, String>>();
    s.worlds.action = Some(slot.clone());
    let handle = s.shared.clone();
    runtime.handle().spawn_blocking(move || {
        let _lock = lock;
        let mut imported = Vec::new();
        let mut errors = Vec::new();
        for source in &sources {
            match prism_core::worlds::import(&game_root, source) {
                Ok(name) => imported.push(name),
                Err(error) => {
                    errors.push(format!("{}: {error}", source.display()));
                }
            }
        }
        let result = if imported.is_empty() {
            Err(errors.join("; "))
        } else {
            let mut message = format!(
                "Imported {} world{}.",
                imported.len(),
                if imported.len() == 1 { "" } else { "s" }
            );
            if !errors.is_empty() {
                message.push_str(&format!(" Failed: {}", errors.join("; ")));
            }
            Ok(message)
        };
        *state::slot_lock(&slot) = Some(result);
        state::wake(&handle);
    });
}

/// Per-file acceptance for world drops: a `.zip` file or a folder holding
/// `level.dat` at its root (mirroring `worlds::import`'s sources).
fn world_drop_accepts(path: &Path) -> bool {
    if path.is_file()
        && path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("zip"))
    {
        return true;
    }
    path.is_dir() && path.join("level.dat").is_file()
}

/// Whole-drag gate: only highlight/accept while an import could actually run
/// (Java instance, not running, no action in flight).
fn worlds_drop_ready(s: &InstanceWin) -> bool {
    if s.worlds.busy || s.worlds.section != Section::Worlds {
        return false;
    }
    let shared = state::lock(&s.shared);
    !shared.is_running(&s.instance_id)
        && shared
            .instances
            .get(&s.instance_id)
            .is_some_and(|inst| !inst.is_external() && inst.root.join("instance.cfg").is_file())
}

fn show_world_dialog(s: &mut InstanceWin, action: WorldAction, target: World, name: String) {
    let input = match action {
        WorldAction::Delete => None,
        WorldAction::Rename | WorldAction::Copy => {
            let value = if matches!(action, WorldAction::Copy) {
                format!("{name} Copy")
            } else {
                name.clone()
            };
            let mut edit = TextEdit::new(value);
            edit.focused = true;
            Some(edit)
        }
    };
    s.worlds.dialog = Some(WorldDialog {
        action,
        target,
        name,
        input,
        error: None,
    });
}

fn apply_world_action(s: &mut InstanceWin) {
    if s.worlds.busy {
        return;
    }
    let Some(dialog) = s.worlds.dialog.take() else {
        return;
    };
    let name = dialog
        .input
        .as_ref()
        .map(|input| input.text.trim().to_string());
    if name.as_ref().is_some_and(|value| value.is_empty()) {
        let mut dialog = dialog;
        dialog.error = Some("Enter a world name.".into());
        s.worlds.dialog = Some(dialog);
        return;
    }
    let WorldDialog { action, target, .. } = dialog;
    let guard = (|| {
        let inst = current_instance(s)?;
        if inst.is_external() || inst.game_root() != target.game_root() {
            return Err(io::Error::other("The Java instance game folder changed"));
        }
        let shared = state::lock(&s.shared);
        if shared.is_running(&s.instance_id) {
            return Err(io::Error::other("Stop Minecraft before changing worlds"));
        }
        let lock = crate::instance_lock::acquire(&shared.paths, &inst)?;
        Ok((shared.runtime.clone(), lock, inst))
    })();
    let (runtime, lock, inst) = match guard {
        Ok(guard) => guard,
        Err(error) => {
            s.worlds.status = Some(format!("{} failed: {error}", action.label()));
            start_refresh(s);
            return;
        }
    };
    s.worlds.busy = true;
    s.worlds.action_label = action.label().to_string();
    s.worlds.status = Some(format!("{} in progress…", action.label()));
    let slot = state::task_slot::<Result<String, String>>();
    s.worlds.action = Some(slot.clone());
    let handle = s.shared.clone();
    runtime.handle().spawn_blocking(move || {
        let _lock = lock;
        let result = if !inst.root.join("instance.cfg").is_file()
            || inst.game_root() != target.game_root()
        {
            Err("The instance game folder changed".to_string())
        } else {
            match action {
                WorldAction::Rename => {
                    target
                        .rename(name.as_deref().unwrap())
                        .map(|outcome| match outcome {
                            RenameOutcome::Renamed => "World renamed.".into(),
                            RenameOutcome::NameOnly(error) => format!(
                            "World name changed, but the save folder could not be renamed: {error}"
                        ),
                        })
                }
                WorldAction::Copy => target
                    .copy(name.as_deref().unwrap())
                    .map(|_| "World copied.".into()),
                WorldAction::Delete => target.delete().map(|_| "World deleted.".into()),
            }
            .map_err(|e| e.to_string())
        };
        *state::slot_lock(&slot) = Some(result);
        state::wake(&handle);
    });
}

pub fn poll(s: &mut InstanceWin) {
    let (running, root) = {
        let shared = state::lock(&s.shared);
        (
            shared.is_running(&s.instance_id),
            shared
                .instances
                .get(&s.instance_id)
                .map(|inst| inst.root.clone()),
        )
    };
    if s.worlds.instance_root != root {
        s.worlds.instance_root = root;
        s.worlds.list = None;
        s.worlds.dialog = None;
        s.worlds.status = None;
        s.worlds.selected = None;
        s.worlds.drop_over = false;
    }

    let refresh_result = s
        .worlds
        .refresh
        .as_ref()
        .and_then(|slot| state::slot_lock(slot).take());
    if let Some(result) = refresh_result {
        s.worlds.refresh = None;
        match result {
            Ok(list) => s.worlds.list = Some(list),
            Err(e) => {
                s.worlds.list = None;
                s.worlds.status = Some(e);
            }
        }
    }
    let action_result = s
        .worlds
        .action
        .as_ref()
        .and_then(|slot| state::slot_lock(slot).take());
    if let Some(result) = action_result {
        s.worlds.action = None;
        s.worlds.busy = false;
        let label = s.worlds.action_label.clone();
        s.worlds.status = Some(match result {
            Ok(message) => message,
            Err(e) => format!("{label} failed: {e}"),
        });
        if s.page == Page::Worlds && s.worlds.section == Section::Worlds {
            start_refresh(s);
        }
    }

    if s.page == Page::Worlds
        && s.worlds.section == Section::Worlds
        && s.worlds.refresh.is_none()
        && !s.worlds.busy
    {
        let need = s.worlds.list.is_none() || (s.worlds.was_running && !running);
        if need && s.worlds.instance_root.is_some() {
            start_refresh(s);
        }
    }
    s.worlds.was_running = running;

    datapacks_page::poll(s);
}

// -- view --------------------------------------------------------------------

fn section_tabs(s: &InstanceWin, p: &Palette, locale: crate::i18n::Locale) -> El {
    let worlds_active = s.worlds.section == Section::Worlds;
    let tab = |key: &'static str, label: &str, active: bool, section: Section| {
        row()
            .key(key)
            .role("button")
            .label(label.to_string())
            .h(26.0)
            .px(10.0)
            .center()
            .radius(6.0)
            .fill(if active {
                p.selection
            } else {
                rune::Color::TRANSPARENT
            })
            .hover_fill(p.hover)
            .press_fill(p.press)
            .on_press(move |s: &mut InstanceWin| s.worlds.section = section)
            .child(text(label.to_string()).font(type_::LABEL).color(p.text))
    };
    row()
        .key("worlds-tabs")
        .w_full()
        .px(12.0)
        .pt(8.0)
        .gap(4.0)
        .child(tab(
            "tab-worlds",
            locale.text("Worlds"),
            worlds_active,
            Section::Worlds,
        ))
        .child(tab(
            "tab-datapacks",
            locale.text("Data Packs"),
            !worlds_active,
            Section::DataPacks,
        ))
}

fn details_label(details: &WorldDetails) -> String {
    let seed = details
        .seed
        .map_or_else(|| "Unknown".into(), |seed| seed.to_string());
    let mode = match details.game_mode {
        Some(0) => "Survival".into(),
        Some(1) => "Creative".into(),
        Some(2) => "Adventure".into(),
        Some(3) => "Spectator".into(),
        Some(mode) => format!("Unknown ({mode})"),
        None => "Unknown".into(),
    };
    let played = details.last_played.map_or_else(
        || "Unknown".into(),
        |date| date.format("%Y-%m-%d %H:%M UTC").to_string(),
    );
    format!("{mode}  ·  Seed: {seed}  ·  Last played: {played}")
}

fn format_world_size(bytes: u64) -> String {
    const UNITS: &[&str] = &["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else if value >= 10.0 {
        format!("{value:.0} {}", UNITS[unit])
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

fn game_mode_label(mode: Option<i32>) -> String {
    match mode {
        Some(0) => "Survival".into(),
        Some(1) => "Creative".into(),
        Some(2) => "Adventure".into(),
        Some(3) => "Spectator".into(),
        Some(mode) => format!("Mode {mode}"),
        None => "Unknown mode".into(),
    }
}

fn game_mode_tint(mode: Option<i32>, p: &Palette) -> rune::Color {
    match mode {
        Some(0) => p.success,
        Some(1) => p.accent_tertiary,
        Some(2) => p.warning,
        Some(3) => p.badge_quilt,
        _ => p.accent_secondary,
    }
}

fn world_thumbnail(
    index: usize,
    name: &str,
    icon_path: Option<&Path>,
    cache: Option<&rune::ImageCache>,
    p: &Palette,
) -> El {
    if let (Some(cache), Some(path)) = (cache, icon_path) {
        let image = cache.file(path, 48.0, 2.0);
        el().key(format!("world-icon-image-{index}"))
            .size(48.0, 48.0)
            .radius(10.0)
            .clip_rounded(10.0)
            .fill(p.panel)
            .pixels(image.pixels())
    } else {
        ui::procedural_instance_art(name, "World", false, 48.0, p)
    }
}

fn world_badges(
    index: usize,
    details: Option<&WorldDetails>,
    facts: Option<&WorldCardFacts>,
    horizon: bool,
    p: &Palette,
) -> El {
    let mut badges = row()
        .key(format!("world-badges-{index}"))
        .gap(6.0)
        .items_center();
    if horizon {
        badges = badges.child(ui::pill_badge("Horizon world", p.badge_horizon, p));
    } else {
        let mode = details.and_then(|details| details.game_mode);
        badges = badges.child(ui::pill_badge(
            game_mode_label(mode),
            game_mode_tint(mode, p),
            p,
        ));
    }
    if let Some(bytes) = facts.and_then(|facts| facts.size_bytes) {
        badges = badges.child(ui::icon_pill_badge(
            &crate::icons::HARD_DRIVE,
            format_world_size(bytes),
            p.accent_secondary,
            p,
        ));
    }
    if let Some(date) = details.and_then(|details| details.last_played) {
        badges = badges.child(ui::icon_pill_badge(
            &crate::icons::CLOCK,
            date.format("%Y-%m-%d").to_string(),
            p.accent_tertiary,
            p,
        ));
    }
    if let Some(count) = facts
        .and_then(|facts| facts.datapacks)
        .filter(|count| *count > 0)
    {
        badges = badges.child(ui::icon_pill_badge(
            &crate::icons::PACKAGE,
            format!("{count} data pack{}", if count == 1 { "" } else { "s" }),
            p.badge_java,
            p,
        ));
    }
    badges
}

fn world_card(
    index: usize,
    row_data: &WorldRow,
    selected: bool,
    idle: bool,
    cache: Option<&rune::ImageCache>,
    p: &Palette,
) -> El {
    let folder = row_data.folder().to_string();
    let (world, details_result, facts, horizon) = match row_data {
        WorldRow::Java {
            world,
            details,
            facts,
        } => (Some(world.clone()), Some(details), Some(facts), false),
        WorldRow::Horizon(_) => (None, None, None, true),
    };
    let details = details_result.and_then(|details| details.as_ref().ok());
    let name = details.map_or_else(|| folder.clone(), |d| d.display_name.clone());

    let mut meta = col()
        .key(format!("world-card-meta-{index}"))
        .grow(1.0)
        .min_w(0.0)
        .gap(5.0)
        .child(
            text(name.clone())
                .font(type_::TITLE)
                .color(p.text)
                .truncate(),
        )
        .child(world_badges(index, details, facts, horizon, p));
    if let Some(details) = details {
        meta = meta.child(
            text(details_label(details))
                .font(type_::LABEL)
                .color(p.secondary_text)
                .truncate(),
        );
    } else if horizon {
        meta = meta.child(
            text("External instance world")
                .font(type_::LABEL)
                .color(p.secondary_text)
                .truncate(),
        );
    } else {
        meta = meta.child(
            text("Could not read level.dat")
                .font(type_::LABEL)
                .color(p.danger)
                .truncate(),
        );
    }
    meta = meta.child(
        text(format!("Folder: {folder}"))
            .font(type_::MONO_CAPTION)
            .color(p.muted_text)
            .truncate(),
    );

    let select_folder = folder.clone();
    let play_folder = folder.clone();
    let play_world = world.clone();
    let play = ui::spectral_button(
        format!("play-world-{index}"),
        Some(&crate::icons::PLAY),
        "Play",
        p,
        idle,
        move |s: &mut InstanceWin| {
            join_world(s, play_folder.clone(), play_world.clone());
        },
    );

    let mut card = ui::elevated_card(format!("world-card-{index}"), p)
        .role("button")
        .label(format!("Play {name}"))
        .w_full()
        .radius(12.0)
        .press_scale(0.98)
        .on_press(move |s: &mut InstanceWin| {
            s.worlds.selected = Some(select_folder.clone());
        })
        .child(
            row()
                .key(format!("world-card-layout-{index}"))
                .w_full()
                .padding(12.0)
                .gap(12.0)
                .items_center()
                .child(world_thumbnail(
                    index,
                    &name,
                    facts.and_then(|facts| facts.icon_path.as_deref()),
                    cache,
                    p,
                ))
                .child(meta)
                .child(play),
        );
    if selected {
        card = card.border(1.5, p.accent).shadow(
            7.0,
            22.0,
            p.accent.alpha(if p.dark { 0.22 } else { 0.12 }),
        );
    }
    card
}

fn empty_worlds_card(p: &Palette) -> El {
    ui::elevated_card("worlds-empty-card", p)
        .w_full()
        .radius(12.0)
        .padding(24.0)
        .gap(8.0)
        .items_center()
        .child(rune::icon(&crate::icons::SPARKLES, 30.0).color(p.accent))
        .child(
            text("No worlds yet")
                .font(type_::TITLE)
                .color(p.text),
        )
        .child(
            text("Import a world zip or drop a save folder here — your next adventure is one click away.")
                .font(type_::BODY)
                .color(p.secondary_text)
                .wrap(),
        )
}

fn world_dialog(_s: &InstanceWin, dialog: &WorldDialog, running: bool, p: &Palette) -> El {
    let action = dialog.action.label();
    let mut content = col()
        .key("world-dialog")
        .gap(10.0)
        .child(
            text(format!("{action} World"))
                .font(type_::TITLE)
                .color(p.text),
        )
        .child(
            text(match dialog.action {
                WorldAction::Delete => format!(
                    "Permanently delete {:?} ({})? This cannot be undone.",
                    dialog.name,
                    dialog.target.name()
                ),
                WorldAction::Rename => format!(
                    "Enter a new name for {:?}. The save folder will also be renamed.",
                    dialog.name
                ),
                WorldAction::Copy => {
                    format!("Enter a name for the copy of {:?}.", dialog.name)
                }
            })
            .font(type_::BODY)
            .color(p.text),
        );
    if let Some(input) = &dialog.input {
        content = content.child(
            text_input(input, type_::BODY)
                .key("world-dialog-input")
                .single_line()
                .w_full()
                .h(30.0)
                .px(6.0)
                .border(1.0, p.border)
                .radius(6.0)
                .placeholder("World name", p.muted_text)
                .on_edit(|s: &mut InstanceWin| match s.worlds.dialog.as_mut() {
                    Some(d) => match d.input.as_mut() {
                        Some(i) => i,
                        None => unreachable!(),
                    },
                    None => unreachable!(),
                }),
        );
    }
    if let Some(error) = &dialog.error {
        content = content.child(text(error.clone()).font(type_::LABEL).color(p.danger));
    }
    content.child(
        row()
            .key("world-dialog-buttons")
            .w_full()
            .justify_end()
            .gap(8.0)
            .child(ui::button(
                "cancel-world-action",
                "Cancel",
                p,
                true,
                |s: &mut InstanceWin| {
                    s.worlds.dialog = None;
                },
            ))
            .child(ui::button(
                "confirm-world-action",
                action,
                p,
                !running,
                |s: &mut InstanceWin| apply_world_action(s),
            )),
    )
}

fn worlds_body(s: &InstanceWin, p: &Palette, locale: crate::i18n::Locale) -> El {
    let shared = state::lock(&s.shared);
    let inst = shared.instances.get(&s.instance_id).cloned();
    let running = shared.is_running(&s.instance_id);
    drop(shared);

    let mut root = col()
        .key("worlds-body")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .border(
            2.0,
            if s.worlds.drop_over {
                p.accent
            } else {
                rune::Color::TRANSPARENT
            },
        )
        .accepts_files(world_drop_accepts)
        .accepts_drag(|s: &InstanceWin, _paths: &[PathBuf]| worlds_drop_ready(s))
        .on_drop_hover(move |s: &mut InstanceWin, over: bool, _tx: &mut rune::Tx| {
            s.worlds.drop_over = over;
        })
        .on_drop_files(
            move |s: &mut InstanceWin, files: &[PathBuf], _tx: &mut rune::Tx| {
                start_world_import(s, files.to_vec());
            },
        );
    if inst.is_none() {
        return root.child(
            text("The instance no longer exists.")
                .font(type_::BODY)
                .color(p.muted_text)
                .padding(12.0),
        );
    }
    let Some(list) = &s.worlds.list else {
        return root.child(
            text("Loading worlds…")
                .font(type_::BODY)
                .color(p.muted_text)
                .padding(12.0),
        );
    };

    let busy = s.worlds.busy;

    // Resolve the selection against the loaded rows; the strip's actions act
    // on it (upstream's selection-driven action strip).
    let sel_row = s
        .worlds
        .selected
        .as_ref()
        .and_then(|sel| list.rows.iter().find(|row| row.folder() == sel.as_str()));
    let (sel_world, sel_details_ok, sel_seed) = match sel_row {
        Some(WorldRow::Java { world, details, .. }) => (
            Some(world.clone()),
            details.is_ok(),
            details
                .as_ref()
                .ok()
                .and_then(|d| d.seed.map(|seed| seed.to_string())),
        ),
        _ => (None, false, None),
    };
    let sel_folder = sel_row.map(|row| row.folder().to_string());
    let sel_name = sel_row.map(|row| match row {
        WorldRow::Java { details, .. } => details
            .as_ref()
            .map_or_else(|_| row.folder().to_string(), |d| d.display_name.clone()),
        WorldRow::Horizon(folder) => folder.clone(),
    });
    let idle = !running && !busy;

    // -- right-hand action strip (upstream layout) ----------------------------
    // The leading "Add" imports world zips (upstream `actionAdd`); world
    // folders and zips also install by dropping them on the page.
    let mut strip_top: Vec<El> = Vec::new();
    strip_top.push(ui::icon_strip_button_tx(
        "add-world",
        &crate::icons::PLUS,
        "Add",
        p,
        idle,
        |_s: &mut InstanceWin, tx: &mut rune::Tx| {
            let options = FileDialogOptions {
                title: "Import World — select world .zip files".into(),
                ..Default::default()
            }
            .filter("World zip", &["zip"]);
            tx.open_files(
                options,
                move |s: &mut InstanceWin,
                      result: rune::FileDialogFilesResult,
                      _tx: &mut rune::Tx| {
                    match result {
                        Ok(Some(paths)) => start_world_import(s, paths),
                        Ok(None) => {}
                        Err(error) => {
                            s.worlds.status = Some(format!("Could not open file dialog: {error}"));
                        }
                    }
                },
            );
        },
    ));
    {
        let folder = sel_folder.clone().unwrap_or_default();
        let world = sel_world.clone();
        strip_top.push(ui::icon_strip_button(
            "join-world",
            &crate::icons::PLAY,
            "Join",
            p,
            idle && sel_row.is_some(),
            move |s: &mut InstanceWin| {
                join_world(s, folder.clone(), world.clone());
            },
        ));
    }
    {
        let world = sel_world.clone();
        strip_top.push(ui::icon_strip_button(
            "mcedit-world",
            &crate::icons::PENCIL,
            "MCEdit",
            p,
            idle && sel_world.is_some(),
            move |s: &mut InstanceWin| {
                if let Some(world) = world.clone() {
                    mcedit_world(s, world);
                }
            },
        ));
    }
    for (action, key) in [
        (WorldAction::Rename, "rename-world"),
        (WorldAction::Copy, "copy-world"),
        (WorldAction::Delete, "delete-world"),
    ] {
        let world = sel_world.clone();
        let name = sel_name.clone().unwrap_or_default();
        let enabled = idle
            && sel_world.is_some()
            && (sel_details_ok || matches!(action, WorldAction::Delete));
        strip_top.push(ui::strip_button(
            key,
            action.label(),
            p,
            enabled,
            move |s: &mut InstanceWin| {
                if let Some(target) = world.clone() {
                    show_world_dialog(s, action, target, name.clone());
                }
            },
        ));
    }
    strip_top.push(ui::strip_button(
        "worlds-datapacks",
        locale.text("Data Packs"),
        p,
        true,
        |s: &mut InstanceWin| {
            s.worlds.section = Section::DataPacks;
        },
    ));
    strip_top.push(ui::strip_separator(p));
    {
        let seed = sel_seed.clone();
        strip_top.push(ui::icon_strip_button_tx(
            "copy-seed",
            &crate::icons::COPY,
            "Copy Seed",
            p,
            sel_seed.is_some(),
            move |s: &mut InstanceWin, tx: &mut rune::Tx| {
                if let Some(seed) = seed.clone() {
                    tx.copy(seed);
                    s.worlds.status = Some("Seed copied to clipboard.".into());
                }
            },
        ));
    }

    let strip_bottom: Vec<El> = vec![
        ui::strip_button(
            "refresh-worlds",
            locale.text("Refresh"),
            p,
            !busy,
            |s: &mut InstanceWin| {
                s.worlds.status = None;
                start_refresh(s);
            },
        ),
        ui::strip_button(
            "view-saves",
            locale.text("View Folder"),
            p,
            true,
            |s: &mut InstanceWin| {
                open_world_folder(s, None);
            },
        ),
    ];

    root = root.child(
        row()
            .key("worlds-caption")
            .w_full()
            .px(12.0)
            .py(8.0)
            .gap(8.0)
            .center_y()
            .child(
                text(list.game_root.join("saves").display().to_string())
                    .font(type_::MONO_CAPTION)
                    .color(p.muted_text)
                    .truncate(),
            ),
    );
    if let Some(status) = &s.worlds.status {
        root = root.child(
            text(status.clone())
                .font(type_::LABEL)
                .color(p.secondary_text)
                .px(12.0),
        );
    }

    let mut rows = col().key("world-rows").gap(8.0).px(12.0).pb(12.0);
    if let Some(error) = &list.error {
        rows = rows.child(text(error.clone()).font(type_::BODY).color(p.danger));
    } else if list.rows.is_empty() {
        rows = rows.child(empty_worlds_card(p));
    }
    for (index, row_data) in list.rows.iter().enumerate() {
        let row_selected = s.worlds.selected.as_deref() == Some(row_data.folder());
        rows = rows.child(world_card(
            index,
            row_data,
            row_selected,
            idle,
            s.cache.as_ref(),
            p,
        ));
    }
    root = root.child(
        rows.scroll(ScrollSpec::default())
            .grow(1.0)
            .min_h(0.0)
            .w_full(),
    );

    row()
        .key("worlds-body-strip-layout")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .child(root)
        .child(ui::action_strip("worlds-strip", p, strip_top, strip_bottom))
}

pub fn view(s: &InstanceWin, p: &Palette) -> El {
    let locale = state::lock(&s.shared).locale;
    let mut root = col().key("worlds-page").w_full().h_full().min_h(0.0);
    root = root.child(section_tabs(s, p, locale));
    let body = if s.worlds.section == Section::DataPacks {
        datapacks_page::view(s, p)
    } else {
        worlds_body(s, p, locale)
    };
    root = root.child(body.grow(1.0).min_h(0.0));
    if let Some(dialog) = &s.worlds.dialog {
        let running = state::lock(&s.shared).is_running(&s.instance_id);
        root = root.child(
            ui::modal_backdrop::<InstanceWin>(
                world_dialog(s, dialog, running, p),
                p,
                380.0,
                |s: &mut InstanceWin| {
                    s.worlds.dialog = None;
                },
            )
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)),
        );
    }
    root
}
