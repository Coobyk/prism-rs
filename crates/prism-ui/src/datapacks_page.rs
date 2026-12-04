//! Per-world data packs, shown as a section of the worlds page.
//!
//! RUNE-PORT: legacy had dedicated "Data Packs" and "Browse Data Packs"
//! pages (`Page::DataPacks` / `Page::BrowseDataPacks`). The Rune instance
//! window's page list is fixed and has no data packs page, so this UI lives
//! inside the worlds page behind a section switch, and the Modrinth browser
//! is approximated by an inline search panel in the packs pane. The native
//! file picker for "Add ZIP…" is kept, with a paste-a-path fallback because
//! Rune's `native-file-dialog` feature is not enabled in this build.

use super::Section;
use crate::instance_window::{InstanceWin, Page};
use crate::state::{self, SharedHandle, TaskSlot};
use crate::ui::{self, Palette};
use prism_core::datapacks::{DataPack, World};
use prism_core::instance::Instance;
use prism_core::launch::LaunchSettings;
use prism_core::modplatform::modrinth::{ModrinthApi, SearchResult};
use prism_core::modplatform::ResourceType;
use rune::tok::type_;
use rune::{
    col, row, text, text_input, El, FileDialogOptions, FileDialogResult, ScrollSpec, TextEdit, Tx,
};
use std::io;
use std::path::PathBuf;

type PacksSnapshot = (World, Result<Vec<DataPack>, String>);

#[derive(Default)]
pub struct State {
    /// Selected world folder name.
    pub selected: Option<String>,
    /// Bumped on every selection change so in-flight actions go stale.
    pub revision: u64,
    pub status: String,
    /// `World::list_regular` result for the instance game root.
    pub worlds: Option<Result<Vec<World>, String>>,
    pub worlds_load: Option<TaskSlot<Result<Vec<World>, String>>>,
    /// Cached packs for the selected world, like legacy `DataPacksPage::packs`.
    pub packs: Option<PacksSnapshot>,
    pub packs_load: Option<TaskSlot<Result<PacksSnapshot, String>>>,
    pub packs_dirty: bool,
    pub action: Option<TaskSlot<Result<String, String>>>,
    pub busy: bool,
    pub remove_confirm: Option<RemoveConfirm>,
    /// Paste-a-path fallback for adding a datapack ZIP.
    pub zip_path: TextEdit,
    pub query: TextEdit,
    pub search_results: Option<Result<Vec<SearchResult>, String>>,
    pub search_load: Option<TaskSlot<Result<Vec<SearchResult>, String>>>,
    pub searching: bool,
    /// `(game_root, mc_version)` captured when the Modrinth search ran.
    pub install_target: Option<(PathBuf, String)>,
    pub installing: std::collections::HashSet<String>,
    pub install_status: String,
    /// `(project_id, success, message)` drained by `poll`.
    pub install_load: Option<TaskSlot<(String, bool, String)>>,
    /// A file drag the packs pane accepts is hovering it (drop highlight).
    pub drop_over: bool,
}

pub struct RemoveConfirm {
    pub revision: u64,
    pub world: World,
    pub pack: DataPack,
}

/// Open a folder in the OS file manager (ported from legacy `open_folder`).
pub fn open_folder(path: &std::path::Path) -> io::Result<()> {
    #[cfg(target_os = "windows")]
    let command = "explorer";
    #[cfg(target_os = "macos")]
    let command = "open";
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let command = "xdg-open";
    let mut child = std::process::Command::new(command).arg(path).spawn()?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

fn java_instance(s: &InstanceWin) -> Option<Instance> {
    state::lock(&s.shared)
        .instances
        .get(&s.instance_id)
        .filter(|i| !i.is_external() && i.root.join("instance.cfg").is_file())
        .cloned()
}

fn target_matches(s: &InstanceWin, name: &str, revision: u64) -> bool {
    let dp = &s.worlds.datapacks;
    dp.revision == revision && dp.selected.as_deref() == Some(name)
}

fn select(s: &mut InstanceWin, name: String) {
    let dp = &mut s.worlds.datapacks;
    if dp.selected.as_ref() == Some(&name) {
        return;
    }
    dp.selected = Some(name);
    dp.revision += 1;
    dp.status.clear();
    dp.packs = None;
    dp.packs_dirty = true;
    dp.remove_confirm = None;
    dp.install_status.clear();
    dp.search_results = None;
    dp.drop_over = false;
}

fn start_worlds_load(s: &mut InstanceWin) {
    let Some(inst) = java_instance(s) else {
        s.worlds.datapacks.worlds = None;
        return;
    };
    if inst.is_external() {
        s.worlds.datapacks.worlds = Some(Ok(Vec::new()));
        return;
    }
    let game_root = inst.game_root();
    let slot = state::task_slot::<Result<Vec<World>, String>>();
    s.worlds.datapacks.worlds_load = Some(slot.clone());
    let handle = s.shared.clone();
    let runtime = state::lock(&s.shared).runtime.clone();
    runtime.handle().spawn_blocking(move || {
        let result = World::list_regular(&game_root).map_err(|e| e.to_string());
        *state::slot_lock(&slot) = Some(result);
        state::wake(&handle);
    });
}

fn start_packs_load(s: &mut InstanceWin) {
    let name = {
        let dp = &s.worlds.datapacks;
        let Some(name) = dp.selected.clone() else {
            return;
        };
        name
    };
    let Some(inst) = java_instance(s) else {
        return;
    };
    let game_root = inst.game_root();
    let slot = state::task_slot::<Result<PacksSnapshot, String>>();
    {
        let dp = &mut s.worlds.datapacks;
        dp.packs_load = Some(slot.clone());
        dp.packs_dirty = false;
    }
    let handle = s.shared.clone();
    let runtime = state::lock(&s.shared).runtime.clone();
    runtime.handle().spawn_blocking(move || {
        let result = match World::open_regular(&game_root, &name) {
            Ok(world) => {
                let packs = world.packs().map_err(|e| e.to_string());
                Ok((world, packs))
            }
            Err(e) => Err(e.to_string()),
        };
        *state::slot_lock(&slot) = Some(result);
        state::wake(&handle);
    });
}

/// Validate the selection, instance and running state, take the instance
/// lock, then run `edit` — the async equivalent of legacy `edit_datapacks`.
fn run_edit(
    handle: &SharedHandle,
    instance_id: &str,
    world: &World,
    edit: impl FnOnce(&World) -> io::Result<()>,
) -> Result<String, String> {
    let (paths, inst, running) = {
        let shared = state::lock(handle);
        (
            shared.paths.clone(),
            shared.instances.get(instance_id).cloned(),
            shared.is_running(instance_id),
        )
    };
    let inst = inst
        .filter(|i| !i.is_external() && i.root.join("instance.cfg").is_file())
        .ok_or_else(|| "The Java instance no longer exists".to_string())?;
    if inst.game_root() != world.game_root() {
        return Err("The instance game folder changed".into());
    }
    if running {
        return Err("Stop Minecraft before changing data packs".into());
    }
    let lock = crate::instance_lock::acquire(&paths, &inst).map_err(|e| {
        if e.kind() == io::ErrorKind::WouldBlock {
            "The instance is running or another operation is in progress".to_string()
        } else {
            e.to_string()
        }
    })?;
    let _lock = lock;
    edit(world)
        .map(|_| String::new())
        .map_err(|e| e.to_string())
}

fn datapack_action(
    s: &mut InstanceWin,
    name: &str,
    revision: u64,
    world: World,
    edit: impl FnOnce(&World) -> io::Result<()> + Send + 'static,
) {
    if !target_matches(s, name, revision) || s.worlds.datapacks.busy {
        return;
    }
    let instance_id = s.instance_id.clone();
    let handle = s.shared.clone();
    let slot = state::task_slot::<Result<String, String>>();
    {
        let dp = &mut s.worlds.datapacks;
        dp.action = Some(slot.clone());
        dp.busy = true;
        dp.status.clear();
    }
    let runtime = state::lock(&s.shared).runtime.clone();
    runtime.handle().spawn_blocking(move || {
        let result = run_edit(&handle, &instance_id, &world, edit);
        *state::slot_lock(&slot) = Some(result);
        state::wake(&handle);
    });
}

fn refresh_packs(s: &mut InstanceWin) {
    s.worlds.datapacks.status.clear();
    s.worlds.datapacks.packs_dirty = s.worlds.datapacks.selected.is_some();
}

fn start_search(s: &mut InstanceWin) {
    let query = s.worlds.datapacks.query.text.trim().to_string();
    if query.is_empty() {
        return;
    }
    let Some(inst) = java_instance(s) else {
        return;
    };
    let paths = state::lock(&s.shared).paths.clone();
    let mc_version = LaunchSettings::for_instance(&inst, &paths).mc_version;
    let downloader = state::lock(&s.shared).runtime.downloader.clone();
    let runtime = state::lock(&s.shared).runtime.clone();
    let handle = s.shared.clone();
    let slot = state::task_slot::<Result<Vec<SearchResult>, String>>();
    {
        let dp = &mut s.worlds.datapacks;
        dp.search_load = Some(slot.clone());
        dp.searching = true;
        dp.search_results = None;
        dp.install_target = Some((inst.game_root(), mc_version.clone()));
    }
    runtime.spawn(async move {
        let api = ModrinthApi::with_client(downloader.client());
        let result = api
            .search(&query, ResourceType::DataPack, Some(&mc_version), 24)
            .await
            .map(|response| response.hits)
            .map_err(|e| e.to_string());
        *state::slot_lock(&slot) = Some(result);
        state::wake(&handle);
    });
}

fn install_datapack(
    s: &mut InstanceWin,
    name: &str,
    revision: u64,
    world: World,
    project: SearchResult,
) {
    if !target_matches(s, name, revision) {
        return;
    }
    let project_id = project.project_id.clone();
    if s.worlds.datapacks.installing.contains(&project_id) {
        return;
    }
    let shared = state::lock(&s.shared);
    if shared.is_running(&s.instance_id) {
        return;
    }
    let Some(inst) = shared.instances.get(&s.instance_id).cloned() else {
        return;
    };
    drop(shared);
    let paths = state::lock(&s.shared).paths.clone();
    let mc_version = LaunchSettings::for_instance(&inst, &paths).mc_version;
    let current = (inst.game_root(), mc_version.clone());
    if s.worlds.datapacks.install_target.as_ref() != Some(&current) {
        s.worlds.datapacks.install_status =
            "The instance version or loader changed. Search again before installing.".into();
        return;
    }
    let downloader = state::lock(&s.shared).runtime.downloader.clone();
    let runtime = state::lock(&s.shared).runtime.clone();
    let handle = s.shared.clone();
    let instance_id = s.instance_id.clone();
    let title = project.title.clone();
    let world_name = name.to_string();
    let slot = state::task_slot::<(String, bool, String)>();
    {
        let dp = &mut s.worlds.datapacks;
        dp.installing.insert(project_id.clone());
        dp.install_status.clear();
        dp.install_load = Some(slot.clone());
    }
    runtime.spawn(async move {
        let api = ModrinthApi::with_client(downloader.client());
        let downloaded = api
            .download_datapack(&downloader, &project, &mc_version)
            .await;
        let outcome = match downloaded {
            Ok(pack) => {
                let h = handle.clone();
                let iid = instance_id.clone();
                let w = world.clone();
                match tokio::task::spawn_blocking(move || {
                    run_edit(&h, &iid, &w, |world| pack.install(world))
                })
                .await
                {
                    Ok(result) => result.map(|_| ()),
                    Err(e) => Err(e.to_string()),
                }
            }
            Err(e) => Err(e.to_string()),
        };
        let success = outcome.is_ok();
        let message = match &outcome {
            Ok(()) => format!("Installed {title} in {world_name}"),
            Err(e) => format!("Could not install {title}: {e}"),
        };
        *state::slot_lock(&slot) = Some((project_id, success, message));
        state::wake(&handle);
    });
}

pub fn poll(s: &mut InstanceWin) {
    let worlds_result = s
        .worlds
        .datapacks
        .worlds_load
        .as_ref()
        .and_then(|slot| state::slot_lock(slot).take());
    if let Some(result) = worlds_result {
        s.worlds.datapacks.worlds_load = None;
        s.worlds.datapacks.worlds = Some(result);
    }
    let packs_result = s
        .worlds
        .datapacks
        .packs_load
        .as_ref()
        .and_then(|slot| state::slot_lock(slot).take());
    if let Some(result) = packs_result {
        s.worlds.datapacks.packs_load = None;
        s.worlds.datapacks.busy = false;
        match result {
            Ok(snapshot) => {
                s.worlds.datapacks.packs = Some(snapshot);
                s.worlds.datapacks.packs_dirty = false;
            }
            Err(e) => {
                s.worlds.datapacks.packs = None;
                s.worlds.datapacks.status = e;
            }
        }
    }
    let action_result = s
        .worlds
        .datapacks
        .action
        .as_ref()
        .and_then(|slot| state::slot_lock(slot).take());
    if let Some(result) = action_result {
        s.worlds.datapacks.action = None;
        s.worlds.datapacks.busy = false;
        s.worlds.datapacks.status = match result {
            Ok(message) => message,
            Err(e) => e,
        };
        s.worlds.datapacks.packs_dirty = s.worlds.datapacks.selected.is_some();
    }
    let search_result = s
        .worlds
        .datapacks
        .search_load
        .as_ref()
        .and_then(|slot| state::slot_lock(slot).take());
    if let Some(result) = search_result {
        s.worlds.datapacks.search_load = None;
        s.worlds.datapacks.searching = false;
        s.worlds.datapacks.search_results = Some(result);
    }
    let install_result = s
        .worlds
        .datapacks
        .install_load
        .as_ref()
        .and_then(|slot| state::slot_lock(slot).take());
    if let Some((project_id, success, message)) = install_result {
        s.worlds.datapacks.install_load = None;
        s.worlds.datapacks.installing.remove(&project_id);
        s.worlds.datapacks.install_status = message;
        if success {
            s.worlds.datapacks.packs_dirty = s.worlds.datapacks.selected.is_some();
        }
    }

    let active = s.page == Page::Worlds && s.worlds.section == Section::DataPacks;
    if !active {
        return;
    }
    let need_worlds = {
        let dp = &s.worlds.datapacks;
        dp.worlds.is_none() && dp.worlds_load.is_none()
    };
    if need_worlds {
        start_worlds_load(s);
    }
    let need_packs = {
        let dp = &s.worlds.datapacks;
        dp.packs_dirty && dp.selected.is_some() && dp.packs_load.is_none() && !dp.busy
    };
    if need_packs {
        start_packs_load(s);
    }
}

// -- view --------------------------------------------------------------------

fn small_button<S: 'static>(
    key: String,
    icon: Option<&'static rune::Icon>,
    label: impl Into<String>,
    p: &Palette,
    enabled: bool,
    on_press: impl Fn(&mut S) + 'static,
) -> El {
    let label = label.into();
    let fg = if enabled { p.text } else { p.muted_text };
    let mut b = row()
        .key(key)
        .role("button")
        .label(label.clone())
        .h(26.0)
        .px(8.0)
        .center()
        .gap(5.0)
        .radius(9.0);
    if let Some(icon) = icon {
        b = b.child(rune::icon(icon, 12.0).color(fg));
    }
    b = b.child(text(label).font(type_::LABEL).color(fg));
    if enabled {
        b = b
            .fill(p.surface_elevated)
            .gradient(ui::elevated_gradient(p).0, ui::elevated_gradient(p).1)
            .border(1.0, p.border)
            .hover_fill(p.hover)
            .hover_border(p.accent.alpha(0.55))
            .press_fill(p.press)
            .press_border(p.accent)
            .press_scale(0.96)
            .shadow(
                1.0,
                5.0,
                p.shadow_color.alpha(if p.dark { 0.18 } else { 0.08 }),
            )
            .on_press(on_press);
    } else {
        b = b.fill(p.panel.alpha(0.5)).border(1.0, p.border.alpha(0.5));
    }
    b
}

pub fn view(s: &InstanceWin, p: &Palette) -> El {
    let dp = &s.worlds.datapacks;
    let shared = state::lock(&s.shared);
    let inst = shared.instances.get(&s.instance_id).cloned();
    let running = shared.is_running(&s.instance_id);
    drop(shared);

    let mut root = col().key("datapacks-page").w_full().h_full().min_h(0.0);
    let Some(inst) = inst.filter(|i| !i.is_external() && i.root.join("instance.cfg").is_file())
    else {
        return root.child(
            text("This Java instance no longer exists.")
                .font(type_::BODY)
                .color(p.muted_text)
                .padding(12.0),
        );
    };
    let game_root = inst.game_root();

    // -- worlds column -------------------------------------------------------
    let mut world_list = col().key("dp-world-list").gap(2.0);
    match &dp.worlds {
        None => {
            world_list = world_list.child(text("Loading…").font(type_::LABEL).color(p.muted_text));
        }
        Some(Err(e)) => {
            world_list = world_list.child(text(e.clone()).font(type_::LABEL).color(p.danger));
        }
        Some(Ok(worlds)) => {
            if worlds.is_empty() {
                world_list = world_list.child(
                    text("No worlds yet — finish one in Minecraft and it will show up here.")
                        .font(type_::LABEL)
                        .color(p.muted_text),
                );
            }
            for world in worlds {
                let name = world.name().to_owned();
                let active = dp.selected.as_deref() == Some(name.as_str());
                let selected_name = name.clone();
                world_list = world_list.child(
                    row()
                        .key(format!("dp-world-{name}"))
                        .role("button")
                        .label(name.clone())
                        .w_full()
                        .h(26.0)
                        .px(8.0)
                        .center_y()
                        .radius(6.0)
                        .fill(if active {
                            p.selection
                        } else {
                            rune::Color::TRANSPARENT
                        })
                        .hover_fill(p.hover)
                        .on_press(move |s: &mut InstanceWin| select(s, selected_name.clone()))
                        .child(
                            text(name.clone())
                                .font(type_::LABEL)
                                .color(p.text)
                                .truncate(),
                        ),
                );
            }
        }
    }
    let world_badge = match &dp.worlds {
        Some(Ok(worlds)) if !worlds.is_empty() => Some(format!("{} worlds", worlds.len())),
        _ => None,
    };
    let mut worlds_header = row()
        .key("dp-worlds-header")
        .w_full()
        .items_center()
        .gap(8.0)
        .child(
            text("Worlds")
                .font(type_::TITLE)
                .color(p.text)
                .grow(1.0)
                .min_w(0.0),
        );
    if let Some(badge) = world_badge {
        worlds_header =
            worlds_header.child(ui::pill_badge(badge, ui::accent_for_tag("world", p), p));
    }
    let worlds_panel = col()
        .key("dp-worlds-panel")
        .w(170.0)
        .h_full()
        .min_h(0.0)
        .gap(8.0)
        .padding(8.0)
        .border_sides([0.0, 1.0, 0.0, 0.0], p.border)
        .child(worlds_header)
        .child(
            world_list
                .scroll(ScrollSpec::default())
                .grow(1.0)
                .min_h(0.0)
                .w_full(),
        );

    // -- packs pane ----------------------------------------------------------
    let worlds: Vec<World> = match &dp.worlds {
        Some(Ok(worlds)) => worlds.clone(),
        _ => Vec::new(),
    };
    let selected = worlds
        .iter()
        .find(|w| dp.selected.as_deref() == Some(w.name()))
        .cloned();
    let mut packs_panel = col()
        .key("dp-packs-panel")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .gap(8.0)
        .padding(8.0);

    if let Some(world) = selected {
        let world_name = world.name().to_owned();
        let cached = dp
            .packs
            .as_ref()
            .filter(|(w, _)| w.name() == world.name() && w.game_root() == game_root);
        let busy = dp.busy;

        let pack_badge = cached
            .and_then(|(_, result)| result.as_ref().ok())
            .map(|packs| format!("{} packs", packs.len()));
        let mut packs_header = row()
            .key("dp-packs-header")
            .w_full()
            .items_center()
            .gap(8.0)
            .child(
                text(format!("Data Packs in {world_name}"))
                    .font(type_::TITLE)
                    .color(p.text)
                    .grow(1.0)
                    .min_w(0.0)
                    .truncate(),
            );
        if let Some(badge) = pack_badge {
            packs_header =
                packs_header.child(ui::pill_badge(badge, ui::accent_for_tag("datapack", p), p));
        }
        packs_panel = packs_panel.child(packs_header);

        // Action toolbar.
        let refresh_world = world.clone();
        let add_name = world_name.clone();
        let add_world = world.clone();
        let add_revision = dp.revision;
        let folder_name = world_name.clone();
        let folder_world = world.clone();
        let folder_revision = dp.revision;
        let mut toolbar = row()
            .key("dp-toolbar")
            .w_full()
            .gap(8.0)
            .flex_wrap()
            .center_y()
            .child(small_button(
                "dp-refresh".into(),
                Some(&crate::icons::REFRESH),
                "Refresh",
                p,
                !busy,
                move |s: &mut InstanceWin| {
                    let _ = &refresh_world;
                    refresh_packs(s);
                },
            ))
            .child(small_button(
                "dp-open-folder".into(),
                Some(&crate::icons::FOLDER_OPEN),
                "Open Folder",
                p,
                !running && !busy,
                move |s: &mut InstanceWin| {
                    let w = folder_world.clone();
                    let n = folder_name.clone();
                    let r = folder_revision;
                    datapack_action(s, &n, r, w, |world| {
                        let folder = world.ensure_pack_folder()?;
                        open_folder(&folder)
                    });
                },
            ));
        // "Add ZIP…" via the native dialog, plus a paste-path fallback.
        let dlg_name = add_name.clone();
        let dlg_world = add_world.clone();
        toolbar = toolbar.child(ui::spectral_button_tx(
            "dp-add-zip",
            Some(&crate::icons::PLUS),
            "Add ZIP…",
            p,
            !running && !busy,
            move |_s: &mut InstanceWin, tx: &mut Tx| {
                let n = dlg_name.clone();
                let r = add_revision;
                let w = dlg_world.clone();
                let options = FileDialogOptions {
                    title: "Add Data Pack ZIP".into(),
                    ..Default::default()
                }
                .filter("Data pack", &["zip"]);
                tx.open_file(
                    options,
                    move |s: &mut InstanceWin, result: FileDialogResult, _tx: &mut Tx| match result
                    {
                        Ok(Some(path)) => {
                            let path2 = path.clone();
                            datapack_action(s, &n, r, w, move |world| world.add_zip(&path2));
                        }
                        Ok(None) => {}
                        Err(e) => {
                            s.worlds.datapacks.status = format!(
                                "Could not open file dialog: {e}. Paste the ZIP path below instead."
                            );
                        }
                    },
                );
            },
        ));
        packs_panel = packs_panel.child(toolbar);

        // Dropping datapack .zip files installs them into this world's
        // datapacks folder, like the "Add ZIP…" button.
        let drop_name = world_name.clone();
        let drop_world = world.clone();
        let drop_revision = dp.revision;
        packs_panel = packs_panel
            .border(
                1.0,
                if dp.drop_over {
                    p.accent
                } else {
                    rune::Color::TRANSPARENT
                },
            )
            .accepts_extensions(&["zip"])
            .accepts_drag(|s: &InstanceWin, _paths: &[PathBuf]| {
                let dp = &s.worlds.datapacks;
                dp.selected.is_some()
                    && !dp.busy
                    && !state::lock(&s.shared).is_running(&s.instance_id)
            })
            .on_drop_hover(move |s: &mut InstanceWin, over: bool, _tx: &mut Tx| {
                s.worlds.datapacks.drop_over = over;
            })
            .on_drop_files(
                move |s: &mut InstanceWin, files: &[PathBuf], _tx: &mut Tx| {
                    let paths: Vec<PathBuf> = files.to_vec();
                    if paths.is_empty() {
                        return;
                    }
                    let n = drop_name.clone();
                    let w = drop_world.clone();
                    let r = drop_revision;
                    datapack_action(s, &n, r, w, move |world| {
                        let mut first_error = None;
                        for path in &paths {
                            if let Err(error) = world.add_zip(path) {
                                if first_error.is_none() {
                                    first_error = Some(error);
                                }
                            }
                        }
                        match first_error {
                            Some(error) => Err(error),
                            None => Ok(()),
                        }
                    });
                },
            );

        // Paste-path fallback row.
        packs_panel = packs_panel.child(
            row()
                .key("dp-zip-path")
                .w_full()
                .gap(8.0)
                .center_y()
                .child(
                    text_input(&dp.zip_path, type_::LABEL)
                        .key("dp-zip-path-input")
                        .placeholder("or paste a .zip path", p.muted_text)
                        .single_line()
                        .grow(1.0)
                        .min_w(0.0)
                        .h(26.0)
                        .px(6.0)
                        .border(1.0, p.border)
                        .radius(6.0)
                        .on_edit(|s: &mut InstanceWin| &mut s.worlds.datapacks.zip_path),
                )
                .child(small_button(
                    "dp-install-zip".into(),
                    Some(&crate::icons::PLUS),
                    "Install",
                    p,
                    !running && !busy,
                    move |s: &mut InstanceWin| {
                        let path = s.worlds.datapacks.zip_path.text.trim().to_string();
                        if path.is_empty() {
                            s.worlds.datapacks.status = "Choose a data pack .zip file".into();
                            return;
                        }
                        let w = add_world.clone();
                        let n = add_name.clone();
                        let r = add_revision;
                        let pb = PathBuf::from(path);
                        datapack_action(s, &n, r, w, move |world| world.add_zip(&pb));
                    },
                )),
        );

        if running {
            packs_panel = packs_panel.child(
                text("Minecraft is running; data packs are read-only.")
                    .font(type_::LABEL)
                    .color(p.accent),
            );
        }
        if !dp.status.is_empty() {
            packs_panel =
                packs_panel.child(text(dp.status.clone()).font(type_::LABEL).color(p.danger));
        }

        // Modrinth search.
        packs_panel = packs_panel.child(
            row()
                .key("dp-search")
                .w_full()
                .gap(8.0)
                .center_y()
                .child(rune::icon(&crate::icons::SEARCH, 14.0).color(p.muted_text))
                .child(
                    text_input(&dp.query, type_::LABEL)
                        .key("dp-query")
                        .placeholder("Search Modrinth data packs", p.muted_text)
                        .single_line()
                        .grow(1.0)
                        .min_w(0.0)
                        .h(26.0)
                        .px(6.0)
                        .border(1.0, p.border)
                        .radius(6.0)
                        .on_edit(|s: &mut InstanceWin| &mut s.worlds.datapacks.query),
                )
                .child(small_button(
                    "dp-search-btn".into(),
                    Some(&crate::icons::SEARCH),
                    if dp.searching {
                        "Searching…"
                    } else {
                        "Search"
                    },
                    p,
                    !dp.searching,
                    move |s: &mut InstanceWin| start_search(s),
                )),
        );
        if !dp.install_status.is_empty() {
            packs_panel = packs_panel.child(
                text(dp.install_status.clone())
                    .font(type_::LABEL)
                    .color(p.secondary_text),
            );
        }
        match &dp.search_results {
            Some(Ok(results)) => {
                let mut list = col().key("dp-results").gap(4.0);
                for project in results.iter().take(24) {
                    let pid = project.project_id.clone();
                    let installing = dp.installing.contains(&pid);
                    let proj = project.clone();
                    let w = world.clone();
                    let n = world_name.clone();
                    let r = dp.revision;
                    list = list.child(
                        row()
                            .key(format!("dp-result-{pid}"))
                            .w_full()
                            .items_center()
                            .gap(8.0)
                            .px(8.0)
                            .py(4.0)
                            .fill(p.panel)
                            .border(1.0, p.border)
                            .radius(8.0)
                            .child(
                                col()
                                    .grow(1.0)
                                    .min_w(0.0)
                                    .child(
                                        text(project.title.clone())
                                            .font(type_::LABEL)
                                            .color(p.text)
                                            .truncate(),
                                    )
                                    .child(
                                        text(project.description.clone())
                                            .font(type_::MONO_CAPTION)
                                            .color(p.muted_text)
                                            .truncate(),
                                    ),
                            )
                            .child(small_button(
                                format!("dp-install-{pid}"),
                                Some(&crate::icons::DOWNLOAD),
                                if installing {
                                    "Installing…"
                                } else {
                                    "Install"
                                },
                                p,
                                !running && !installing,
                                move |s: &mut InstanceWin| {
                                    install_datapack(s, &n, r, w.clone(), proj.clone());
                                },
                            )),
                    );
                }
                packs_panel = packs_panel.child(
                    list.scroll(ScrollSpec::default())
                        .h(160.0)
                        .w_full()
                        .border(1.0, p.border)
                        .radius(6.0),
                );
            }
            Some(Err(e)) => {
                packs_panel = packs_panel.child(
                    text(format!("Search failed: {e}"))
                        .font(type_::LABEL)
                        .color(p.danger),
                );
            }
            None => {}
        }

        // Installed packs.
        match cached {
            Some((_, Ok(packs))) if packs.is_empty() => {
                packs_panel = packs_panel.child(
                    text("No data packs yet — search Modrinth above or drop a .zip file here.")
                        .font(type_::BODY)
                        .color(p.secondary_text),
                );
            }
            Some((snapshot, Ok(packs))) => {
                let mut list = col().key("dp-pack-list").gap(4.0);
                for pack in packs {
                    let name = pack.name().to_owned();
                    let enabled = pack.enabled();
                    let disabled_in_world = pack.disabled_in_world();
                    let toggle_pack = pack.clone();
                    let remove_pack = pack.clone();
                    let snapshot_world = snapshot.clone();
                    let wname = snapshot_world.name().to_owned();
                    let wrev = dp.revision;
                    let subtitle = if disabled_in_world {
                        "Disabled in world · manage in Minecraft".to_string()
                    } else if enabled {
                        "Enabled".to_string()
                    } else {
                        "Disabled".to_string()
                    };
                    let mut row_el = row()
                        .key(format!("dp-pack-{name}"))
                        .w_full()
                        .items_center()
                        .gap(8.0)
                        .px(8.0)
                        .py(4.0)
                        .fill(p.panel)
                        .border(1.0, p.border)
                        .radius(8.0)
                        .child(
                            col()
                                .grow(1.0)
                                .min_w(0.0)
                                .child(
                                    text(name.clone())
                                        .font(type_::LABEL)
                                        .color(p.text)
                                        .truncate(),
                                )
                                .child(
                                    text(subtitle).font(type_::MONO_CAPTION).color(p.muted_text),
                                ),
                        );
                    if !disabled_in_world {
                        let tp = toggle_pack.clone();
                        let tw = snapshot_world.clone();
                        row_el = row_el.child(small_button(
                            format!("dp-toggle-{enabled}-{name}"),
                            Some(if enabled {
                                &crate::icons::X
                            } else {
                                &crate::icons::CHECK
                            }),
                            if enabled { "Disable" } else { "Enable" },
                            p,
                            !running,
                            move |s: &mut InstanceWin| {
                                let w = tw.clone();
                                let n = wname.clone();
                                let r = wrev;
                                let pack = tp.clone();
                                datapack_action(s, &n, r, w, move |world| world.toggle(&pack));
                            },
                        ));
                    }
                    let rw = snapshot_world.clone();
                    let rm_rev = dp.revision;
                    row_el = row_el.child(small_button(
                        format!("dp-remove-{name}"),
                        Some(&crate::icons::TRASH),
                        "Remove",
                        p,
                        !running,
                        move |s: &mut InstanceWin| {
                            s.worlds.datapacks.remove_confirm = Some(RemoveConfirm {
                                revision: rm_rev,
                                world: rw.clone(),
                                pack: remove_pack.clone(),
                            });
                        },
                    ));
                    list = list.child(row_el);
                }
                packs_panel = packs_panel.child(
                    col()
                        .key("dp-packs-scroll")
                        .grow(1.0)
                        .min_h(0.0)
                        .w_full()
                        .child(list)
                        .scroll(ScrollSpec::default()),
                );
            }
            Some((_, Err(e))) => {
                packs_panel = packs_panel.child(
                    text(format!("Could not list data packs: {e}"))
                        .font(type_::BODY)
                        .color(p.danger),
                );
            }
            None => {
                packs_panel = packs_panel.child(if dp.packs_load.is_some() {
                    text("Loading data packs…")
                        .font(type_::BODY)
                        .color(p.muted_text)
                } else {
                    text("Hit Refresh to load this world's data packs.")
                        .font(type_::BODY)
                        .color(p.muted_text)
                });
            }
        }
    } else {
        packs_panel = packs_panel.child(
            text("Pick a world on the left to manage its data packs.")
                .font(type_::BODY)
                .color(p.muted_text),
        );
    }

    root = root.child(
        row()
            .key("dp-body")
            .grow(1.0)
            .min_h(0.0)
            .w_full()
            .child(worlds_panel)
            .child(packs_panel),
    );

    // Remove confirmation modal.
    if let Some(confirm) = &dp.remove_confirm {
        let pack_name = confirm.pack.name().to_owned();
        let world_label = confirm.world.name().to_owned();
        let rev = confirm.revision;
        let cw = confirm.world.clone();
        let cp = confirm.pack.clone();
        let content = col()
            .key("dp-remove-dialog")
            .gap(10.0)
            .child(
                text(format!("Remove {pack_name:?} from world {world_label:?}?"))
                    .font(type_::BODY)
                    .color(p.text),
            )
            .child(
                text("This cannot be undone.")
                    .font(type_::LABEL)
                    .color(p.secondary_text),
            )
            .child(
                row()
                    .key("dp-remove-buttons")
                    .w_full()
                    .justify_end()
                    .gap(8.0)
                    .child(ui::button(
                        "dp-remove-cancel",
                        "Cancel",
                        p,
                        true,
                        |s: &mut InstanceWin| {
                            s.worlds.datapacks.remove_confirm = None;
                        },
                    ))
                    .child(ui::danger_button(
                        "dp-remove-confirm",
                        Some(&crate::icons::TRASH),
                        "Remove",
                        p,
                        true,
                        move |s: &mut InstanceWin| {
                            s.worlds.datapacks.remove_confirm = None;
                            let w = cw.clone();
                            let pack = cp.clone();
                            let n = w.name().to_owned();
                            datapack_action(s, &n, rev, w, move |world| world.remove(&pack));
                        },
                    )),
            );
        root = root.child(
            ui::modal_backdrop::<InstanceWin>(content, p, 380.0, |s: &mut InstanceWin| {
                s.worlds.datapacks.remove_confirm = None;
            })
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)),
        );
    }

    root
}
