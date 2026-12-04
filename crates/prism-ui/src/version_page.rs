//! Instance window page: version — ported from `legacy/version_page.rs`.
//!
//! Shows the instance's component pack (Minecraft version, loader, LWJGL,
//! local jar mods / classpath archives) and edits it through prism-core's
//! `version_components::Pack`. The component JSON editor is a page-local
//! modal (`version_page/component_editor.rs`) instead of a separate window.

use crate::instance_window::{InstanceWin, Page};
use crate::state::{self, TaskSlot};
use crate::ui::{self, Palette};
use prism_core::launch::Launcher;
use prism_core::loaders::{self, Loader};
use prism_core::profile::LaunchProfile;
use prism_core::version_components::{version_id, ArchiveKind, Pack, MINECRAFT, LWJGL, LWJGL3};
use rune::tok::type_;
use rune::{col, row, text, text_input, El, ScrollSpec, TextEdit};
use std::collections::BTreeMap;
use std::path::PathBuf;

mod component_editor;

#[derive(Clone, Copy, PartialEq, Eq)]
enum LoaderKind {
    Fabric,
    Quilt,
    Forge,
    NeoForge,
}

impl LoaderKind {
    fn name(self) -> &'static str {
        match self {
            Self::Fabric => "Fabric",
            Self::Quilt => "Quilt",
            Self::Forge => "Forge",
            Self::NeoForge => "NeoForge",
        }
    }

    fn loader(self, version: String) -> Loader {
        match self {
            Self::Fabric => Loader::Fabric { version },
            Self::Quilt => Loader::Quilt { version },
            Self::Forge => Loader::Forge { version },
            Self::NeoForge => Loader::NeoForge { version },
        }
    }
}

#[derive(Clone, Copy)]
enum Edit {
    Minecraft,
    Lwjgl,
    SetLoader(LoaderKind),
    RemoveLoader,
    Add(ArchiveKind),
    Move(usize, isize),
    Remove(usize),
}

impl Edit {
    fn title(self) -> &'static str {
        match self {
            Self::Minecraft => "Change Minecraft version",
            Self::Lwjgl => "Change LWJGL version",
            Self::SetLoader(kind) => kind.name(),
            Self::RemoveLoader => "Remove loader?",
            Self::Add(ArchiveKind::JarMod) => "Add jar mod",
            Self::Add(ArchiveKind::Classpath) => "Add classpath JAR",
            Self::Move(..) => "Move",
            Self::Remove(_) => "Remove archive?",
        }
    }
}

struct Dialog {
    edit: Edit,
    input: TextEdit,
    options: Vec<String>,
    note: String,
    id: u64,
}

#[derive(Clone, Copy)]
enum ComponentAction {
    Customize,
    Revert,
    Remove,
}

#[derive(Clone, Copy)]
enum ComponentFile {
    Json,
    ClientJar,
    Agent,
}

#[derive(Default)]
struct ComponentLabels {
    name: Option<String>,
    subtitle: Option<String>,
}

/// Result of the blocking half of `refresh_version`: the reloaded pack plus
/// the Minecraft version the Customize-availability check should run for.
struct RefreshPack {
    pack: Pack,
    labels: BTreeMap<String, ComponentLabels>,
    check_version: Option<String>,
}

/// The row the user selected in the component/archive list; the action
/// strip's selection-dependent buttons (Change Version, Move, Remove,
/// Customize, Edit, Revert) act on it, like upstream's component list.
#[derive(Clone, PartialEq)]
enum VersionSelection {
    /// Component uid; the empty uid is the synthetic "Minecraft default"
    /// LWJGL row shown when the pack has no LWJGL component.
    Component(String),
    /// Index into `pack.archives()` plus the archive's name, so a rescan or
    /// reorder that shifts indices invalidates the selection instead of
    /// silently pointing at a different archive.
    Archive(usize, String),
}

#[derive(Default)]
pub struct State {
    pack: Option<Pack>,
    busy: bool,
    message: String,
    dialog: Option<Dialog>,
    dialog_id: u64,
    refresh_id: u64,
    customize_reason: Option<String>,
    confirmation: Option<(String, ComponentAction)>,
    component_labels: BTreeMap<String, ComponentLabels>,
    selected: Option<VersionSelection>,
    /// Whether the strip's "Install Loader" expander shows the per-loader
    /// buttons (Fabric/Quilt/Forge/NeoForge).
    loaders_expanded: bool,
    /// Filter box below the component list (upstream placement).
    filter: TextEdit,
    /// Set when the page has been visited since the last load; poll starts a
    /// refresh when it sees the Version page with this cleared.
    fresh: bool,
    /// Page-local component editor modal.
    pub editor: Option<component_editor::Editor>,
    // Background task slots, drained in `poll`.
    refresh: Option<TaskSlot<Result<RefreshPack, String>>>,
    refresh_reason: Option<TaskSlot<(u64, String, Option<String>)>>,
    apply: Option<TaskSlot<Result<(Pack, bool), String>>>,
    component: Option<TaskSlot<Result<Pack, String>>>,
    import: Option<TaskSlot<Result<(Pack, String), String>>>,
    loader_options: Option<TaskSlot<(u64, Result<Vec<String>, String>)>>,
    editor_load: Option<TaskSlot<Result<String, String>>>,
    editor_save: Option<TaskSlot<Result<component_editor::SaveOutcome, String>>>,
}

fn take<T>(slot: &Option<TaskSlot<T>>) -> Option<T> {
    slot.as_ref().and_then(|s| state::slot_lock(s).take())
}

impl State {
    fn finish_customize_check(&mut self, refresh_id: u64, version: &str, reason: Option<String>) -> bool {
        if self.refresh_id != refresh_id
            || self.pack.as_ref().is_none_or(|pack| pack.is_custom(MINECRAFT) || pack.version(MINECRAFT) != Some(version))
        {
            return false;
        }
        self.customize_reason = reason;
        true
    }
}

/// Reload the component pack from disk, then check whether the Minecraft
/// component document is available for "Customize".
fn start_refresh(s: &mut InstanceWin) {
    if s.version.busy {
        return;
    }
    let (root, paths, runtime) = {
        let shared = state::lock(&s.shared);
        let Some(inst) = shared.instances.get(&s.instance_id) else {
            return;
        };
        (inst.root.clone(), shared.paths.clone(), shared.runtime.clone())
    };
    let launcher = Launcher::new(paths.clone(), runtime.downloader.clone());
    let blocking = runtime.handle();
    let slot = state::task_slot::<Result<RefreshPack, String>>();
    let reason_slot = state::task_slot::<(u64, String, Option<String>)>();
    s.version.refresh = Some(slot.clone());
    s.version.refresh_reason = Some(reason_slot.clone());
    s.version.busy = true;
    s.version.refresh_id += 1;
    let refresh_id = s.version.refresh_id;
    let handle = s.shared.clone();
    runtime.spawn(async move {
        let load = blocking.spawn_blocking(move || {
            let pack = Pack::load(&root)?;
            let names = pack
                .components()
                .filter_map(|(uid, _)| {
                    let patch = pack.patch(uid).ok().flatten()?;
                    Some((
                        uid.to_owned(),
                        ComponentLabels {
                            name: patch.0.get("name").and_then(|name| name.as_str()).map(str::to_owned),
                            subtitle: local_jar_subtitle(uid, &patch.0),
                        },
                    ))
                })
                .collect::<BTreeMap<_, _>>();
            let check_version = (!pack.is_custom(MINECRAFT))
                .then(|| pack.version(MINECRAFT).map(str::to_owned))
                .flatten();
            Ok::<_, std::io::Error>(RefreshPack { pack, labels: names, check_version })
        });
        let result = load
            .await
            .map_err(|error| error.to_string())
            .and_then(|result| result.map_err(|error| error.to_string()));
        let check = result.as_ref().ok().and_then(|r| r.check_version.clone());
        *state::slot_lock(&slot) = Some(result);
        state::wake(&handle);
        if let Some(version) = check {
            let reason = launcher
                .component_document(MINECRAFT, &version)
                .await
                .err()
                .map(|error| error.to_string());
            *state::slot_lock(&reason_slot) = Some((refresh_id, version, reason));
            state::wake(&handle);
        }
    });
}

pub fn poll(s: &mut InstanceWin) {
    if s.page != Page::Version {
        // Mirror legacy `on_navigation`: dialogs don't survive a page switch,
        // and coming back to Version reloads the pack.
        s.version.dialog = None;
        s.version.confirmation = None;
        s.version.selected = None;
        s.version.fresh = false;
    } else if !s.version.fresh && !s.version.busy {
        s.version.fresh = true;
        start_refresh(s);
    }

    let mut dirty = false;

    if let Some(result) = take(&s.version.refresh) {
        match result {
            Ok(rp) => {
                s.version.customize_reason = if rp.pack.is_custom(MINECRAFT) {
                    None
                } else if rp.check_version.is_some() {
                    Some("Checking Customize availability…".into())
                } else {
                    Some("Minecraft version is missing.".into())
                };
                s.version.busy = false;
                s.version.pack = Some(rp.pack);
                s.version.component_labels = rp.labels;
            }
            Err(error) => {
                s.version.busy = false;
                s.version.message = format!("Could not read components: {error}");
            }
        }
        dirty = true;
    }
    if let Some((id, version, reason)) = take(&s.version.refresh_reason) {
        if s.version.finish_customize_check(id, &version, reason) {
            dirty = true;
        }
    }
    if let Some(result) = take(&s.version.apply) {
        s.version.busy = false;
        match result {
            Ok((pack, needs_refresh)) => {
                s.version.pack = Some(pack);
                s.version.message = "Version changes saved.".into();
                if needs_refresh {
                    start_refresh(s);
                }
            }
            Err(error) => {
                s.version.message = format!("Could not save changes: {error}")
            }
        }
        dirty = true;
    }
    if let Some(result) = take(&s.version.component) {
        s.version.busy = false;
        match result {
            Ok(pack) => {
                s.version.pack = Some(pack);
                s.version.message = "Component changes saved.".into();
                start_refresh(s);
            }
            Err(error) => s.version.message = error,
        }
        dirty = true;
    }
    if let Some(result) = take(&s.version.import) {
        s.version.busy = false;
        match result {
            Ok((pack, message)) => {
                s.version.pack = Some(pack);
                s.version.message = message;
                start_refresh(s);
            }
            Err(error) => s.version.message = error,
        }
        dirty = true;
    }
    if let Some((id, result)) = take(&s.version.loader_options) {
        if let Some(dialog) = s.version.dialog.as_mut().filter(|dialog| dialog.id == id) {
            if let Ok(options) = result {
                dialog.options = options.into_iter().take(8).collect();
            }
            dirty = true;
        }
    }
    if let Some(result) = take(&s.version.editor_load) {
        if let Some(editor) = s.version.editor.as_mut() {
            match result {
                Ok(value) => {
                    editor.original = value.clone();
                    editor.text.replace_text(value);
                    editor.ready = true;
                }
                Err(error) => editor.status = error,
            }
            dirty = true;
        }
    }
    if let Some(result) = take(&s.version.editor_save) {
        match result {
            Ok(outcome) => {
                let added = outcome.added;
                if let Some(editor) = s.version.editor.as_mut() {
                    editor.busy = false;
                    editor.pack = outcome.pack;
                    if added {
                        s.version.editor = None;
                    } else {
                        editor.original = outcome.text;
                        editor.status = format!("Saved {}.", outcome.uid);
                    }
                }
                start_refresh(s);
            }
            Err(error) => {
                if let Some(editor) = s.version.editor.as_mut() {
                    editor.busy = false;
                    editor.status = format!("Could not save: {error}");
                }
            }
        }
        dirty = true;
    }

    if dirty {
        // Page state isn't shared, but `poll`'s return drives redraws off the
        // shared revision — bump it so applied results repaint.
        state::lock(&s.shared).touch();
    }
}

fn edit_version(s: &mut InstanceWin, edit: Edit) {
    let Some(pack) = s.version.pack.as_ref() else {
        return;
    };
    let mut note = String::new();
    let initial = match edit {
        Edit::Minecraft => {
            if pack.is_custom(MINECRAFT) {
                note = "Changing Minecraft version discards its customized component patch.".into();
            }
            pack.version(MINECRAFT)
        }
        Edit::Lwjgl => {
            note = "Leave blank to use Minecraft’s default LWJGL version.".into();
            pack.lwjgl().map(|(_, version)| version).or(Some(""))
        }
        Edit::SetLoader(kind) => {
            note = "Enter the loader version for this Minecraft release.".into();
            pack.version(kind.loader(String::new()).uid()).or(Some(""))
        }
        Edit::Add(_) => {
            note =
                "Choose a local archive or enter its absolute path. Only add files you trust."
                    .into();
            Some("")
        }
        Edit::Remove(index) => {
            note = format!(
                "Remove {} from this instance? Its local copy will be deleted.",
                pack.archives()[index].name
            );
            None
        }
        Edit::RemoveLoader => {
            note = "Remove the current loader from this instance? Installed mods will not be deleted.".into();
            None
        }
        Edit::Move(..) => return apply_version(s, edit, String::new()),
    };
    let initial = initial.map(str::to_owned);
    s.version.dialog_id += 1;
    let id = s.version.dialog_id;
    let mut input = TextEdit::new(initial.unwrap_or_default());
    input.focused = true;
    s.version.dialog = Some(Dialog {
        edit,
        input,
        options: Vec::new(),
        note,
        id,
    });
    if let Edit::SetLoader(kind @ (LoaderKind::Fabric | LoaderKind::Quilt)) = edit {
        let client = state::lock(&s.shared).runtime.downloader.client();
        let version = s
            .version
            .pack
            .as_ref()
            .unwrap()
            .version(MINECRAFT)
            .unwrap_or("1.20.1")
            .to_owned();
        let slot = state::task_slot::<(u64, Result<Vec<String>, String>)>();
        s.version.loader_options = Some(slot.clone());
        let handle = s.shared.clone();
        state::lock(&s.shared).runtime.spawn(async move {
            let result = loaders::loader_versions(&client, &kind.loader(String::new()), &version).await;
            *state::slot_lock(&slot) = Some((id, result));
            state::wake(&handle);
        });
    }
}

fn apply_version(s: &mut InstanceWin, edit: Edit, text: String) {
    if s.page != Page::Version || s.version.busy {
        return;
    }
    let Some(pack) = s.version.pack.clone() else {
        return;
    };
    let (paths, instance, runtime) = {
        let shared = state::lock(&s.shared);
        let Some(instance) = shared.instances.get(&s.instance_id).cloned() else {
            return;
        };
        (shared.paths.clone(), instance, shared.runtime.clone())
    };
    let launcher = Launcher::new(paths.clone(), runtime.downloader.clone());
    let client = runtime.downloader.client();
    let blocking = runtime.handle();
    s.version.dialog = None;
    s.version.busy = true;
    s.version.message.clear();
    let slot = state::task_slot::<Result<(Pack, bool), String>>();
    s.version.apply = Some(slot.clone());
    let handle = s.shared.clone();
    runtime.spawn(async move {
        let result = async {
            let version = text.trim();
            let mut lwjgl = LWJGL3;
            match edit {
                Edit::Minecraft => {
                    launcher
                        .fetch_version_data(version)
                        .await
                        .map_err(|error| error.to_string())?;
                }
                Edit::Lwjgl if !version.is_empty() => {
                    let mc = pack
                        .version(MINECRAFT)
                        .ok_or("Minecraft version not found")?;
                    let data = launcher
                        .fetch_version_data(mc)
                        .await
                        .map_err(|error| error.to_string())?;
                    let mut profile = LaunchProfile::from_mojang(&data);
                    lwjgl = profile.lwjgl_family().ok_or(
                        "This Minecraft version does not use a supported LWJGL component.",
                    )?;
                    let replacement = launcher
                        .fetch_lwjgl(lwjgl, version)
                        .await
                        .map_err(|error| error.to_string())?;
                    profile
                        .apply_lwjgl(&replacement)
                        .map_err(|error| error.to_string())?;
                }
                Edit::SetLoader(kind) => {
                    version_id(version).map_err(|error| error.to_string())?;
                    if matches!(kind, LoaderKind::Fabric | LoaderKind::Quilt) {
                        let minecraft = pack
                            .version(MINECRAFT)
                            .ok_or("Minecraft version not found")?;
                        loaders::fetch_loader_profile(
                            &client,
                            &kind.loader(version.into()),
                            minecraft,
                        )
                        .await?;
                    }
                }
                _ => {}
            }
            let needs_refresh = matches!(edit, Edit::Minecraft);
            blocking
                .spawn_blocking(move || {
                    let _lock = crate::instance_lock::acquire(&paths, &instance)?;
                    let text = text.trim();
                    match edit {
                        Edit::Minecraft => pack.set_minecraft(text),
                        Edit::Lwjgl => pack.set_lwjgl(lwjgl, (!text.is_empty()).then_some(text)),
                        Edit::SetLoader(kind) => pack.set_loader(&kind.loader(text.into())),
                        Edit::RemoveLoader => pack.set_loader(&Loader::None),
                        Edit::Add(kind) => {
                            let path = PathBuf::from(text);
                            if !path.is_absolute() {
                                return Err(std::io::Error::other(
                                    "Enter the archive’s absolute path.",
                                ));
                            }
                            pack.add_archive(&path, kind)
                        }
                        Edit::Move(index, offset) => pack.move_archive(index, offset),
                        Edit::Remove(index) => pack.remove_archive(index),
                    }
                })
                .await
                .map_err(|error| error.to_string())?
                .map(|pack| (pack, needs_refresh))
                .map_err(|error| error.to_string())
        }
        .await;
        *state::slot_lock(&slot) = Some(result);
        state::wake(&handle);
    });
    state::wake(&s.shared);
}

fn component_action(s: &mut InstanceWin, uid: String, action: ComponentAction) {
    if !matches!(action, ComponentAction::Customize) {
        s.version.confirmation = Some((uid, action));
        return;
    }
    apply_component_action(s, uid, action);
}

fn apply_component_action(s: &mut InstanceWin, uid: String, action: ComponentAction) {
    if s.version.busy || state::lock(&s.shared).is_running(&s.instance_id) {
        return;
    }
    let Some(pack) = s.version.pack.clone() else {
        return;
    };
    let (paths, instance, runtime) = {
        let shared = state::lock(&s.shared);
        let Some(instance) = shared.instances.get(&s.instance_id).cloned() else {
            return;
        };
        (shared.paths.clone(), instance, shared.runtime.clone())
    };
    let launcher = Launcher::new(paths.clone(), runtime.downloader.clone());
    let blocking = runtime.handle();
    s.version.busy = true;
    let slot = state::task_slot::<Result<Pack, String>>();
    s.version.component = Some(slot.clone());
    let handle = s.shared.clone();
    runtime.spawn(async move {
        let result = async {
            let doc = if matches!(action, ComponentAction::Customize) {
                Some(
                    launcher
                        .component_document(&uid, pack.version(&uid).unwrap_or_default())
                        .await
                        .map_err(|e| e.to_string())?,
                )
            } else {
                None
            };
            blocking
                .spawn_blocking(move || {
                    let _lock = crate::instance_lock::acquire(&paths, &instance)?;
                    match action {
                        ComponentAction::Customize => pack.customize(&uid, doc.as_ref().unwrap()),
                        ComponentAction::Revert => pack.revert(&uid),
                        ComponentAction::Remove => pack.remove_component(&uid),
                    }
                })
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| e.to_string())
        }
        .await;
        *state::slot_lock(&slot) = Some(result);
        state::wake(&handle);
    });
    state::wake(&s.shared);
}

/// Shared preamble for file-import actions: guards + marks busy. The actual
/// selection happens through `tx.open_files`/`tx.open_file`, whose answer
/// callback calls `spawn_import`.
fn import_begin(s: &mut InstanceWin) -> bool {
    if s.version.busy || state::lock(&s.shared).is_running(&s.instance_id) {
        return false;
    }
    if s.version.pack.is_none() {
        return false;
    }
    s.version.busy = true;
    true
}

fn import_cancel(s: &mut InstanceWin) {
    s.version.busy = false;
}

fn import_fail(s: &mut InstanceWin, error: String) {
    s.version.busy = false;
    s.version.message = error;
}

/// Open the file picker for an import action, then spawn the import on the
/// core runtime once files are chosen.
fn pick_import(
    s: &mut InstanceWin,
    kind: ComponentFile,
    options: rune::FileDialogOptions,
    multiple: bool,
    tx: &mut rune::Tx,
) {
    if !import_begin(s) {
        return;
    }
    if multiple {
        tx.open_files(options, move |s: &mut InstanceWin, result, _tx| match result {
            Ok(Some(paths)) => spawn_import(s, kind, paths),
            Ok(None) => import_cancel(s),
            Err(error) => import_fail(s, error.to_string()),
        });
    } else {
        tx.open_file(options, move |s: &mut InstanceWin, result, _tx| match result {
            Ok(Some(path)) => spawn_import(s, kind, vec![path]),
            Ok(None) => import_cancel(s),
            Err(error) => import_fail(s, error.to_string()),
        });
    }
}

fn spawn_import(s: &mut InstanceWin, kind: ComponentFile, files: Vec<PathBuf>) {
    let Some(mut pack) = s.version.pack.clone() else {
        import_cancel(s);
        return;
    };
    let instance = {
        let shared = state::lock(&s.shared);
        shared.instances.get(&s.instance_id).cloned()
    };
    let Some(instance) = instance else {
        import_cancel(s);
        return;
    };
    let (paths, runtime) = {
        let shared = state::lock(&s.shared);
        (shared.paths.clone(), shared.runtime.clone())
    };
    let blocking = runtime.handle();
    let slot = state::task_slot::<Result<(Pack, String), String>>();
    s.version.import = Some(slot.clone());
    let handle = s.shared.clone();
    runtime.spawn(async move {
        let result = blocking
            .spawn_blocking(move || -> std::io::Result<_> {
                let _lock = crate::instance_lock::acquire(&paths, &instance)?;
                let mut failures = Vec::new();
                let mut count = 0;
                for file in files {
                    let result = match kind {
                        ComponentFile::Json => pack.clone().import_component(&file),
                        ComponentFile::ClientJar => pack.clone().install_custom_jar(&file),
                        ComponentFile::Agent => pack.clone().install_agent(&file),
                    };
                    match result {
                        Ok(saved) => {
                            pack = saved;
                            count += 1;
                        }
                        Err(error) => failures.push(format!("{}: {error}", file.display())),
                    }
                }
                Ok((pack, import_message(count, &failures)))
            })
            .await
            .map_err(|e| e.to_string())
            .and_then(|r| r.map_err(|e| e.to_string()));
        *state::slot_lock(&slot) = Some(result);
        state::wake(&handle);
    });
}

// -- view --------------------------------------------------------------------

/// A `ui::button` lookalike whose key can be built per row.
fn button<S: 'static>(
    key: impl Into<String>,
    label: impl Into<String>,
    p: &Palette,
    enabled: bool,
    on_press: impl Fn(&mut S) + 'static,
) -> El {
    let label = label.into();
    let mut b = row()
        .key(key.into())
        .role("button")
        .label(label.clone())
        .h(28.0)
        .px(10.0)
        .center()
        .radius(0.0)
        .child(text(label).font(type_::LABEL).color(if enabled { p.text } else { p.muted_text }));
    if enabled {
        b = b.fill(p.panel)
            .border(1.0, p.border)
            .hover_fill(p.hover)
            .press_fill(p.press)
            .on_press(on_press);
    } else {
        b = b.fill(p.panel.alpha(0.5)).border(1.0, p.border.alpha(0.5));
    }
    b
}

/// `button` variant whose handler also gets the frame's `Tx` (file dialogs).
fn button_tx<S: 'static>(
    key: impl Into<String>,
    label: impl Into<String>,
    p: &Palette,
    enabled: bool,
    on_press: impl Fn(&mut S, &mut rune::Tx) + 'static,
) -> El {
    let label = label.into();
    let mut b = row()
        .key(key.into())
        .role("button")
        .label(label.clone())
        .h(28.0)
        .px(10.0)
        .center()
        .radius(0.0)
        .child(text(label).font(type_::LABEL).color(if enabled { p.text } else { p.muted_text }));
    if enabled {
        b = b.fill(p.panel)
            .border(1.0, p.border)
            .hover_fill(p.hover)
            .press_fill(p.press)
            .on_press_tx(on_press);
    } else {
        b = b.fill(p.panel.alpha(0.5)).border(1.0, p.border.alpha(0.5));
    }
    b
}

/// What the strip's "Remove" button targets for the current selection.
#[derive(Clone)]
enum RemoveOp {
    /// The installed loader component (legacy `Edit::RemoveLoader` flow).
    Loader,
    /// A custom component without metadata backup (ComponentAction::Remove).
    Component(String),
    /// A launch archive by `pack.archives()` index.
    Archive(usize),
}

fn component_row(
    key: String,
    uid: &str,
    name: &str,
    subtitle: &str,
    version: &str,
    custom: bool,
    reason: Option<&str>,
    selected: bool,
    p: &Palette,
) -> El {
    let mut info = col()
        .key(format!("{key}-info"))
        .grow(1.0)
        .min_w(0.0)
        .gap(2.0)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(text(name.to_owned()).font(type_::LABEL).color(p.text).truncate())
                .children(custom.then(|| {
                    text("custom").font(rune::tok::type_::MONO_CAPTION).color(p.secondary_text)
                })),
        )
        .child(
            text(if subtitle.is_empty() { "Provided by Minecraft".to_owned() } else { subtitle.to_owned() })
                .font(type_::BODY)
                .color(p.secondary_text)
                .truncate(),
        );
    if let Some(reason) = reason {
        info = info.child(text(reason.to_owned()).font(type_::MONO_CAPTION).color(p.secondary_text).truncate());
    }
    let select_uid = uid.to_owned();
    row()
        .key(key)
        .role("button")
        .label(format!("{name} {version}"))
        .w_full()
        .items_center()
        .gap(8.0)
        .px(12.0)
        .py(8.0)
        .radius(0.0)
        .fill(if selected { p.selection } else { p.panel })
        .hover_fill(p.hover)
        .on_press(move |s: &mut InstanceWin| {
            s.version.selected = Some(VersionSelection::Component(select_uid.clone()));
        })
        .child(info)
        .child(text(version.to_owned()).font(type_::LABEL).color(p.accent))
}

fn archive_row(key: String, index: usize, name: &str, selected: bool, p: &Palette) -> El {
    let select_name = name.to_owned();
    row()
        .key(key)
        .role("button")
        .label(name.to_owned())
        .w_full()
        .items_center()
        .gap(8.0)
        .px(12.0)
        .py(8.0)
        .radius(0.0)
        .fill(if selected { p.selection } else { p.panel })
        .hover_fill(p.hover)
        .on_press(move |s: &mut InstanceWin| {
            s.version.selected = Some(VersionSelection::Archive(index, select_name.clone()));
        })
        .child(text(name.to_owned()).font(type_::LABEL).color(p.text).grow(1.0).min_w(0.0).truncate())
}

pub fn view(s: &InstanceWin, p: &Palette) -> El {
    let st = &s.version;
    let running = state::lock(&s.shared).is_running(&s.instance_id);
    let blocked = st.busy || st.dialog.is_some() || running;
    let filter_query = st.filter.text.trim().to_lowercase();
    let (game_root, libraries_dir) = {
        let shared = state::lock(&s.shared);
        (
            shared.instances.get(&s.instance_id).map(|inst| inst.game_root()),
            shared.paths.libraries_dir(),
        )
    };

    // Resolve the current selection into strip operations, replicating the
    // availability logic the per-row buttons had before the strip layout.
    let mut change_edit: Option<Edit> = None;
    let mut customize_uid: Option<String> = None;
    let mut edit_uid: Option<String> = None;
    let mut revert_uid: Option<String> = None;
    let mut remove_op: Option<RemoveOp> = None;
    let mut move_up: Option<(usize, String)> = None;
    let mut move_down: Option<(usize, String)> = None;
    if let Some(pack) = st.pack.as_ref() {
        match st.selected.as_ref() {
            Some(VersionSelection::Component(uid)) => {
                let uid = uid.as_str();
                let kind = [
                    LoaderKind::Fabric,
                    LoaderKind::Quilt,
                    LoaderKind::Forge,
                    LoaderKind::NeoForge,
                ]
                .into_iter()
                .find(|kind| kind.loader(String::new()).uid() == uid);
                let lwjgl = uid.is_empty() || matches!(uid, LWJGL | LWJGL3);
                let exists = (uid.is_empty() && pack.lwjgl().is_none())
                    || pack.components().any(|(component, _)| component == uid);
                if exists {
                    change_edit = if uid == MINECRAFT {
                        Some(Edit::Minecraft)
                    } else if lwjgl {
                        Some(Edit::Lwjgl)
                    } else {
                        kind.map(Edit::SetLoader)
                    };
                    let custom = pack.is_custom(uid);
                    let reason = if uid == MINECRAFT {
                        st.customize_reason.clone()
                    } else {
                        Some("Equivalent component JSON unavailable".into())
                    };
                    if !custom && !lwjgl && reason.is_none() {
                        customize_uid = Some(uid.to_owned());
                    }
                    if custom {
                        edit_uid = Some(uid.to_owned());
                    }
                    if custom && pack.has_meta(uid) {
                        revert_uid = Some(uid.to_owned());
                    }
                    remove_op = if custom && !pack.has_meta(uid) {
                        Some(RemoveOp::Component(uid.to_owned()))
                    } else if !custom && kind.is_some() {
                        Some(RemoveOp::Loader)
                    } else {
                        None
                    };
                }
            }
            Some(VersionSelection::Archive(index, name)) => {
                let index = *index;
                if let Some(entry) = pack.archives().get(index).filter(|entry| entry.name == *name) {
                    remove_op = Some(RemoveOp::Archive(index));
                    let same_kind: Vec<usize> = pack
                        .archives()
                        .iter()
                        .enumerate()
                        .filter(|(_, other)| other.kind == entry.kind)
                        .map(|(position, _)| position)
                        .collect();
                    let position = same_kind.iter().position(|other| *other == index).unwrap_or(0);
                    if position > 0 {
                        move_up = Some((index, name.clone()));
                    }
                    if position + 1 < same_kind.len() {
                        move_down = Some((index, name.clone()));
                    }
                }
            }
            None => {}
        }
    }

    let mut list = col().key("version-list").padding(12.0).gap(8.0).w_full();
    if st.busy {
        list = list.child(text("Working…").font(type_::BODY).color(p.secondary_text));
    }
    if !st.message.is_empty() {
        list = list.child(text(st.message.clone()).font(type_::BODY).color(p.secondary_text));
    }

    if let Some(pack) = st.pack.as_ref() {
        let mut components: Vec<(String, String)> = pack
            .components()
            .map(|(uid, version)| (uid.to_owned(), version.to_owned()))
            .collect();
        if pack.lwjgl().is_none() {
            let at = components.len().min(1);
            components.insert(at, (String::new(), "Minecraft default".into()));
        }
        for (index, (uid, version)) in components.iter().enumerate() {
            let uid = uid.as_str();
            let version = version.as_str();
            let kind = [
                LoaderKind::Fabric,
                LoaderKind::Quilt,
                LoaderKind::Forge,
                LoaderKind::NeoForge,
            ]
            .into_iter()
            .find(|kind| kind.loader(String::new()).uid() == uid);
            let lwjgl = uid.is_empty() || matches!(uid, LWJGL | LWJGL3);
            let fallback = if uid == MINECRAFT {
                "Minecraft"
            } else if lwjgl {
                "LWJGL"
            } else {
                kind.map(LoaderKind::name).unwrap_or(uid)
            };
            let labels = st.component_labels.get(uid);
            let name = labels
                .and_then(|labels| labels.name.as_deref())
                .filter(|name| !name.trim().is_empty())
                .unwrap_or(fallback);
            let subtitle = labels
                .and_then(|labels| labels.subtitle.as_deref())
                .unwrap_or(uid);
            let custom = pack.is_custom(uid);
            let reason = if uid == MINECRAFT {
                st.customize_reason.clone()
            } else {
                Some("Equivalent component JSON unavailable".into())
            };
            // Selection-dependent actions moved to the right-hand strip;
            // rows are click-to-select like upstream's component list.
            if !filter_query.is_empty() {
                let haystack = format!("{name} {subtitle} {version}").to_lowercase();
                if !haystack.contains(&filter_query) {
                    continue;
                }
            }
            let selected = st.selected.as_ref() == Some(&VersionSelection::Component(uid.to_owned()));
            list = list.child(component_row(
                format!("component-row-{index}"),
                uid,
                name,
                subtitle,
                version,
                custom,
                (!custom && !lwjgl).then_some(reason.as_deref()).flatten(),
                selected,
                p,
            ));
        }

        // Launch archives: jar mods then extra classpath. Rows are
        // click-to-select; the strip's Move Up/Down/Remove act on the
        // selection (upstream style). Adding jar mods is the strip's
        // "Add to Minecraft.jar"; upstream has no classpath concept, so the
        // classpath section keeps its inline add button.
        for (kind, title, detail) in [
            (ArchiveKind::JarMod, "Jar mods", "Later jar mods override earlier ones."),
            (ArchiveKind::Classpath, "Extra classpath", "JARs are appended in the order shown."),
        ] {
            list = list.child(text(title).font(type_::SECTION).color(p.text));
            list = list.child(
                text(detail).font(type_::BODY).color(p.secondary_text),
            );
            if kind == ArchiveKind::Classpath {
                list = list.child(button(
                    "version-add-cp",
                    "Add classpath JAR",
                    p,
                    !blocked,
                    move |s: &mut InstanceWin| edit_version(s, Edit::Add(kind)),
                ));
            }
            let entries: Vec<(usize, &prism_core::version_components::Archive)> = pack
                .archives()
                .iter()
                .enumerate()
                .filter(|(_, entry)| entry.kind == kind)
                .collect();
            for &(index, entry) in entries.iter() {
                if !filter_query.is_empty() && !entry.name.to_lowercase().contains(&filter_query) {
                    continue;
                }
                let selected = st.selected.as_ref()
                    == Some(&VersionSelection::Archive(index, entry.name.clone()));
                list = list.child(archive_row(
                    format!("archive-row-{index}"),
                    index,
                    &entry.name,
                    selected,
                    p,
                ));
            }
        }
    }

    // -- right-hand action strip (upstream PrismLauncher layout) ------------
    let can_change = !blocked && change_edit.is_some();
    let can_up = !blocked && move_up.is_some();
    let can_down = !blocked && move_down.is_some();
    let can_remove = !blocked && remove_op.is_some();
    let can_customize = !blocked && customize_uid.is_some();
    let can_edit = !blocked && edit_uid.is_some();
    let can_revert = !blocked && revert_uid.is_some();
    let can_reload = !(st.busy || st.dialog.is_some());

    let mut strip_top: Vec<El> = Vec::new();
    strip_top.push(ui::icon_strip_button("version-change", &crate::icons::REPLACE, "Change Version", p, can_change, move |s: &mut InstanceWin| {
        if let Some(edit) = change_edit {
            edit_version(s, edit);
        }
    }));
    strip_top.push(ui::icon_strip_button("version-move-up", &crate::icons::ARROW_UP, "Move Up", p, can_up, move |s: &mut InstanceWin| {
        if let Some((index, name)) = move_up.clone() {
            apply_version(s, Edit::Move(index, -1), String::new());
            // Keep the moved archive selected so repeated clicks keep moving it.
            s.version.selected = Some(VersionSelection::Archive(index - 1, name));
        }
    }));
    strip_top.push(ui::icon_strip_button("version-move-down", &crate::icons::ARROW_DOWN, "Move Down", p, can_down, move |s: &mut InstanceWin| {
        if let Some((index, name)) = move_down.clone() {
            apply_version(s, Edit::Move(index, 1), String::new());
            s.version.selected = Some(VersionSelection::Archive(index + 1, name));
        }
    }));
    strip_top.push(ui::icon_strip_button("version-remove", &crate::icons::TRASH, "Remove", p, can_remove, move |s: &mut InstanceWin| {
        match remove_op.clone() {
            Some(RemoveOp::Loader) => edit_version(s, Edit::RemoveLoader),
            Some(RemoveOp::Component(uid)) => component_action(s, uid, ComponentAction::Remove),
            Some(RemoveOp::Archive(index)) => edit_version(s, Edit::Remove(index)),
            None => {}
        }
    }));
    strip_top.push(ui::strip_separator(p));
    strip_top.push(ui::icon_strip_button("version-customize", &crate::icons::SETTINGS, "Customize", p, can_customize, move |s: &mut InstanceWin| {
        if let Some(uid) = customize_uid.clone() {
            component_action(s, uid, ComponentAction::Customize);
        }
    }));
    strip_top.push(ui::icon_strip_button("version-edit", &crate::icons::PENCIL, "Edit", p, can_edit, move |s: &mut InstanceWin| {
        if let Some(uid) = edit_uid.clone() {
            component_editor::open(s, Some(uid));
        }
    }));
    strip_top.push(ui::icon_strip_button("version-revert", &crate::icons::UNDO, "Revert", p, can_revert, move |s: &mut InstanceWin| {
        if let Some(uid) = revert_uid.clone() {
            component_action(s, uid, ComponentAction::Revert);
        }
    }));
    strip_top.push(ui::strip_separator(p));
    // Upstream folds the loaders under a single "Install Loader" action; the
    // port keeps the four per-loader dialogs behind an expander row.
    strip_top.push(ui::icon_strip_button("install-loader", &crate::icons::DOWNLOAD, "Install Loader", p, !blocked, |s: &mut InstanceWin| {
        s.version.loaders_expanded = !s.version.loaders_expanded;
    }));
    if st.loaders_expanded {
        for (kind, key) in [
            (LoaderKind::Fabric, "version-fabric"),
            (LoaderKind::Quilt, "version-quilt"),
            (LoaderKind::Forge, "version-forge"),
            (LoaderKind::NeoForge, "version-neoforge"),
        ] {
            strip_top.push(ui::strip_button(key, kind.name(), p, !blocked, move |s: &mut InstanceWin| {
                edit_version(s, Edit::SetLoader(kind))
            }));
        }
    }
    strip_top.push(ui::icon_strip_button("version-add-mcjar", &crate::icons::PLUS, "Add to Minecraft.jar", p, !blocked, |s: &mut InstanceWin| {
        edit_version(s, Edit::Add(ArchiveKind::JarMod))
    }));
    // RUNE-PORT: legacy used GPUI's `prompt_for_paths`; Rune file dialogs go
    // through `tx.open_files`/`tx.open_file` and need the `native-file-dialog`
    // feature for a real picker — without it the answer callback reports an
    // error into `message`.
    strip_top.push(ui::icon_strip_button_tx("component-client", &crate::icons::REPLACE, "Replace Minecraft.jar", p, !blocked, |s: &mut InstanceWin, tx: &mut rune::Tx| {
        pick_import(
            s,
            ComponentFile::ClientJar,
            rune::FileDialogOptions {
                title: "Replace Minecraft.jar — select a trusted JAR".into(),
                ..Default::default()
            }
            .filter("JAR", &["jar"]),
            false,
            tx,
        )
    }));
    strip_top.push(ui::icon_strip_button_tx("component-agents", &crate::icons::PLUS, "Add Agents", p, !blocked, |s: &mut InstanceWin, tx: &mut rune::Tx| {
        pick_import(
            s,
            ComponentFile::Agent,
            rune::FileDialogOptions {
                title: "Add trusted Java agents".into(),
                ..Default::default()
            }
            .filter("JAR", &["jar"]),
            true,
            tx,
        )
    }));
    strip_top.push(ui::icon_strip_button("component-empty", &crate::icons::PLUS, "Add Empty", p, !blocked, |s: &mut InstanceWin| {
        component_editor::open(s, None)
    }));
    strip_top.push(ui::icon_strip_button_tx("component-import", &crate::icons::DOWNLOAD, "Import Components", p, !blocked, |s: &mut InstanceWin, tx: &mut rune::Tx| {
        pick_import(
            s,
            ComponentFile::Json,
            rune::FileDialogOptions {
                title: "Import component JSON files".into(),
                ..Default::default()
            }
            .filter("Component JSON", &["json"]),
            true,
            tx,
        )
    }));
    strip_top.push(ui::strip_separator(p));
    let minecraft_root = game_root.clone();
    strip_top.push(ui::icon_strip_button_tx("open-minecraft", &crate::icons::FOLDER_OPEN, "Open .minecraft", p, game_root.is_some(), move |s: &mut InstanceWin, tx: &mut rune::Tx| {
        if let Some(root) = minecraft_root.clone() {
            if let Err(error) = tx.open_path(&root) {
                s.version.message = format!("Could not open {}: {error}", root.display());
            }
        }
    }));
    strip_top.push(ui::icon_strip_button_tx("open-libraries", &crate::icons::FOLDER_OPEN, "Open libraries", p, true, move |s: &mut InstanceWin, tx: &mut rune::Tx| {
        if let Err(error) = tx.open_path(&libraries_dir) {
            s.version.message = format!("Could not open {}: {error}", libraries_dir.display());
        }
    }));

    // RUNE-PORT: upstream's bottom-most "Download all" re-downloads every
    // component artifact; prism-core has no equivalent operation, so the
    // strip ends at Reload.
    let strip_bottom: Vec<El> = vec![
        ui::icon_strip_button("version-refresh", &crate::icons::REFRESH, "Reload", p, can_reload, |s: &mut InstanceWin| {
            s.version.message.clear();
            start_refresh(s);
        }),
    ];

    let central = col()
        .key("version-central")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .child(
            row()
                .key("version-header")
                .w_full()
                .h(36.0)
                .px(12.0)
                .center_y()
                .fill(p.panel)
                .border_sides([0.0, 0.0, 1.0, 0.0], p.border)
                .child(text("Installed components and launch archives").font(type_::TITLE).color(p.text)),
        )
        .child(list.scroll(ScrollSpec::default()).grow(1.0).min_h(0.0).w_full())
        .child(
            row()
                .key("version-filter-row")
                .w_full()
                .px(12.0)
                .py(6.0)
                .border_sides([1.0, 0.0, 0.0, 0.0], p.border)
                .child(
                    text_input(&st.filter, type_::BODY)
                        .key("version-filter")
                        .single_line()
                        .w_full()
                        .h(26.0)
                        .px(6.0)
                        .border(1.0, p.border)
                        .radius(0.0)
                        .placeholder("Filter components", p.muted_text)
                        .on_edit(|s: &mut InstanceWin| &mut s.version.filter),
                ),
        );

    let body = row()
        .key("version-page")
        .w_full()
        .h_full()
        .min_h(0.0)
        .fill(p.window)
        .child(central)
        .child(ui::action_strip("version-strip", p, strip_top, strip_bottom));

    let mut layer = Vec::new();
    if let Some(dialog) = st.dialog.as_ref() {
        layer.push(version_dialog(s, dialog, p));
    }
    if let Some(action) = st.confirmation.as_ref().map(|(_, action)| *action) {
        layer.push(component_confirmation(action, p));
    }
    layer.extend(component_editor::overlays(s, p));
    rune_kit::root(body, layer)
}

fn version_dialog(_s: &InstanceWin, dialog: &Dialog, p: &Palette) -> El {
    let edit = dialog.edit;
    let has_input = !matches!(edit, Edit::Remove(_) | Edit::RemoveLoader);
    let mut content = col()
        .key("version-dialog")
        .gap(12.0)
        .child(text(edit.title()).font(type_::TITLE).color(p.text));
    if !dialog.note.is_empty() {
        content = content.child(text(dialog.note.clone()).font(type_::BODY).color(p.secondary_text));
    }
    if has_input {
        content = content.child(
            text_input(&dialog.input, type_::BODY)
                .key("version-input")
                .single_line()
                .w_full()
                .h(30.0)
                .px(6.0)
                .border(1.0, p.border)
                .radius(0.0)
                .on_edit(|s: &mut InstanceWin| match s.version.dialog.as_mut() {
                    Some(dialog) => &mut dialog.input,
                    None => unreachable!(),
                }),
        );
    }
    if !dialog.options.is_empty() {
        content = content.child(
            row()
                .w_full()
                .flex_wrap()
                .gap(4.0)
                .children(dialog.options.iter().enumerate().map(|(index, option)| {
                    let option = option.clone();
                    button(
                        format!("version-option-{index}"),
                        option.clone(),
                        p,
                        true,
                        move |s: &mut InstanceWin| apply_version(s, edit, option.clone()),
                    )
                })),
        );
    }
    let mut buttons = row().w_full().gap(8.0).justify_end();
    if matches!(edit, Edit::Add(_)) {
        buttons = buttons.child(button_tx("version-browse", "Browse…", p, true, |s: &mut InstanceWin, tx: &mut rune::Tx| {
            let Some((id, edit)) = s.version.dialog.as_ref().map(|d| (d.id, d.edit)) else {
                return;
            };
            // RUNE-PORT: `tx.open_file` needs `native-file-dialog` for a real
            // picker; without it the callback reports an error.
            tx.open_file(
                rune::FileDialogOptions {
                    title: "Select archive".into(),
                    ..Default::default()
                }
                .filter("Archive", &["jar", "zip"]),
                move |s: &mut InstanceWin, result, _tx| match result {
                    Ok(Some(path)) => {
                        if s.version.dialog.as_ref().map(|d| d.id) == Some(id) {
                            apply_version(s, edit, path.to_string_lossy().into_owned());
                        }
                    }
                    Ok(None) => {}
                    Err(error) => s.version.message = error.to_string(),
                },
            );
        }));
    }
    buttons = buttons
        .child(button("version-cancel", "Cancel", p, true, |s: &mut InstanceWin| {
            s.version.dialog = None;
        }))
        .child(button(
            "version-save",
            match edit {
                Edit::Remove(_) | Edit::RemoveLoader => "Remove",
                Edit::Add(_) => "Add",
                _ => "Save",
            },
            p,
            true,
            move |s: &mut InstanceWin| {
                let text = s
                    .version
                    .dialog
                    .as_ref()
                    .map(|dialog| dialog.input.text.clone())
                    .unwrap_or_default();
                apply_version(s, edit, text);
            },
        ));
    content = content.child(buttons);
    ui::modal_backdrop::<InstanceWin>(content, p, 410.0, |s: &mut InstanceWin| {
        s.version.dialog = None;
    })
}

fn component_confirmation(action: ComponentAction, p: &Palette) -> El {
    let revert = matches!(action, ComponentAction::Revert);
    let content = col()
        .key("component-confirm")
        .gap(12.0)
        .child(text(if revert { "Revert component?" } else { "Remove component?" }).font(type_::TITLE).color(p.text))
        .child(
            text(if revert {
                "This permanently deletes the local patch and restores the metadata component."
            } else {
                "This permanently deletes the component patch and its unshared local artifacts."
            })
            .font(type_::BODY)
            .color(p.secondary_text),
        )
        .child(
            row()
                .w_full()
                .gap(8.0)
                .justify_end()
                .child(button("component-confirm-cancel", "Cancel", p, true, |s: &mut InstanceWin| {
                    s.version.confirmation = None;
                }))
                .child(button(
                    "component-confirm-apply",
                    if revert { "Revert" } else { "Remove" },
                    p,
                    true,
                    |s: &mut InstanceWin| {
                        if let Some((uid, action)) = s.version.confirmation.take() {
                            apply_component_action(s, uid, action);
                        }
                    },
                )),
        );
    ui::modal_backdrop::<InstanceWin>(content, p, 410.0, |s: &mut InstanceWin| {
        s.version.confirmation = None;
    })
}

fn import_message(count: usize, failures: &[String]) -> String {
    let suffix = if count == 1 { "" } else { "s" };
    let mut message = format!("Imported {count} component{suffix}.");
    if !failures.is_empty() {
        message.push(' ');
        message.push_str(&failures.join("; "));
    }
    message
}

fn local_jar_subtitle(uid: &str, document: &serde_json::Value) -> Option<String> {
    let artifact = if uid.starts_with("custom.agent.") {
        document.get("+agents")?.as_array()?.first()?
    } else if uid == "customjar" {
        document.get("mainJar")?
    } else {
        return None;
    };
    let name = ["MMC-displayname", "MMC-filename"].into_iter().find_map(|key| {
        artifact.get(key)?.as_str().filter(|name| !name.trim().is_empty())
    })?;
    Some(if name.to_ascii_lowercase().ends_with(".jar") {
        name.to_owned()
    } else {
        format!("{name}.jar")
    })
}
