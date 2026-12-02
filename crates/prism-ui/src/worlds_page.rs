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
use rune::{col, row, text, text_input, El, ScrollSpec, TextEdit};
use std::io;
use std::path::PathBuf;

#[path = "datapacks_page.rs"]
pub mod datapacks_page;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Section {
    #[default]
    Worlds,
    DataPacks,
}

pub enum WorldRow {
    Java {
        world: World,
        details: Result<WorldDetails, String>,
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

fn start_refresh(s: &mut InstanceWin) {
    let Ok(inst) = current_instance(s) else {
        s.worlds.list = None;
        return;
    };
    let game_root = inst.game_root();
    let horizon = inst.is_horizon();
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
                        .map(|world| WorldRow::Java {
                            details: world.details().map_err(|e| e.to_string()),
                            world,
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
        if inst.is_horizon() || inst.game_root() != target.game_root() {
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
                WorldAction::Rename => target
                    .rename(name.as_deref().unwrap())
                    .map(|outcome| match outcome {
                        RenameOutcome::Renamed => "World renamed.".into(),
                        RenameOutcome::NameOnly(error) => format!(
                            "World name changed, but the save folder could not be renamed: {error}"
                        ),
                    }),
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

fn button<S: 'static>(
    key: String,
    label: impl Into<String>,
    p: &Palette,
    enabled: bool,
    on_press: impl Fn(&mut S) + 'static,
) -> El {
    let label = label.into();
    let mut b = row()
        .key(key)
        .role("button")
        .label(label.clone())
        .h(26.0)
        .px(8.0)
        .center()
        .radius(6.0)
        .child(
            text(label)
                .font(type_::LABEL)
                .color(if enabled { p.text } else { p.muted_text }),
        );
    if enabled {
        b = b
            .fill(p.panel)
            .border(1.0, p.border)
            .hover_fill(p.hover)
            .press_fill(p.press)
            .on_press(on_press);
    } else {
        b = b.fill(p.panel.alpha(0.5)).border(1.0, p.border.alpha(0.5));
    }
    b
}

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
        .child(tab("tab-worlds", locale.text("Worlds"), worlds_active, Section::Worlds))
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

fn world_row(
    index: usize,
    row_data: &WorldRow,
    running: bool,
    busy: bool,
    p: &Palette,
) -> El {
    let folder = row_data.folder().to_string();
    let (world, details) = match row_data {
        WorldRow::Java { world, details } => (Some(world.clone()), details.as_ref().ok()),
        WorldRow::Horizon(_) => (None, None),
    };
    let name = details.map_or_else(|| folder.clone(), |d| d.display_name.clone());

    let mut description = col()
        .key(format!("world-desc-{index}"))
        .grow(1.0)
        .min_w(0.0)
        .gap(2.0)
        .child(
            text(name.clone())
                .font(type_::TITLE)
                .color(p.text)
                .truncate(),
        );
    if world.is_some() {
        description = description
            .child(
                text(format!("Folder: {folder}"))
                    .font(type_::LABEL)
                    .color(p.secondary_text)
                    .truncate(),
            )
            .child(
                text(match row_data {
                    WorldRow::Java { details, .. } => details.as_ref().map_or_else(
                        |_| "Could not read level.dat".to_string(),
                        details_label,
                    ),
                    WorldRow::Horizon(_) => String::new(),
                })
                .font(type_::LABEL)
                .color(p.secondary_text),
            );
    }

    let join_folder = folder.clone();
    let join_target = world.clone();
    let mut buttons = row().key(format!("world-buttons-{index}")).gap(4.0).flex_wrap().justify_end()
        .child(button(
            format!("join-world-{index}"),
            "Join",
            p,
            !running && !busy,
            move |s: &mut InstanceWin| join_world(s, join_folder.clone(), join_target.clone()),
        ));

    if let Some(world) = world {
        let mcedit_target = world.clone();
        buttons = buttons.child(button(
            format!("mcedit-world-{index}"),
            "MCEdit",
            p,
            !running && !busy,
            move |s: &mut InstanceWin| mcedit_world(s, mcedit_target.clone()),
        ));
        let open_world = world.clone();
        buttons = buttons.child(button(
            format!("open-world-{index}"),
            "Open Folder",
            p,
            true,
            move |s: &mut InstanceWin| open_world_folder(s, Some(open_world.clone())),
        ));
        let details_ok = details.is_some();
        for action in [WorldAction::Rename, WorldAction::Copy, WorldAction::Delete] {
            let target = world.clone();
            let dialog_name = name.clone();
            buttons = buttons.child(button(
                format!("{}-{index}", action.label()),
                action.label(),
                p,
                !running
                    && !busy
                    && (details_ok || matches!(action, WorldAction::Delete)),
                move |s: &mut InstanceWin| {
                    show_world_dialog(s, action, target.clone(), dialog_name.clone())
                },
            ));
        }
    }

    row()
        .key(format!("world-row-{index}"))
        .w_full()
        .items_center()
        .gap(8.0)
        .px(12.0)
        .py(8.0)
        .fill(p.panel)
        .radius(8.0)
        .child(description)
        .child(buttons)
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
                .on_edit(|s: &mut InstanceWin| {
                    match s.worlds.dialog.as_mut() {
                        Some(d) => match d.input.as_mut() {
                            Some(i) => i,
                            None => unreachable!(),
                        },
                        None => unreachable!(),
                    }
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
            .child(ui::button("cancel-world-action", "Cancel", p, true, |s: &mut InstanceWin| {
                s.worlds.dialog = None;
            }))
            .child(ui::button("confirm-world-action", action, p, !running, |s: &mut InstanceWin| {
                apply_world_action(s)
            })),
    )
}

fn worlds_body(s: &InstanceWin, p: &Palette, locale: crate::i18n::Locale) -> El {
    let shared = state::lock(&s.shared);
    let inst = shared.instances.get(&s.instance_id).cloned();
    let running = shared.is_running(&s.instance_id);
    drop(shared);

    let mut root = col().key("worlds-body").w_full().h_full().min_h(0.0);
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
    root = root.child(
        row()
            .key("worlds-toolbar")
            .w_full()
            .px(12.0)
            .py(8.0)
            .gap(8.0)
            .center_y()
            .child(ui::button("refresh-worlds", locale.text("Refresh"), p, !busy, |s: &mut InstanceWin| {
                s.worlds.status = None;
                start_refresh(s);
            }))
            .child(ui::button("view-saves", locale.text("View Saves Folder"), p, true, |s: &mut InstanceWin| {
                open_world_folder(s, None);
            }))
            .child(rune::el().grow(1.0))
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
        rows = rows.child(
            text("No worlds.")
                .font(type_::BODY)
                .color(p.secondary_text),
        );
    }
    for (index, row_data) in list.rows.iter().enumerate() {
        rows = rows.child(world_row(index, row_data, running, busy, p));
    }
    root.child(
        rows.scroll(ScrollSpec::default())
            .grow(1.0)
            .min_h(0.0)
            .w_full(),
    )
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
            ui::modal_backdrop::<InstanceWin>(world_dialog(s, dialog, running, p), p, 380.0, |s: &mut InstanceWin| {
                s.worlds.dialog = None;
            })
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)),
        );
    }
    root
}
