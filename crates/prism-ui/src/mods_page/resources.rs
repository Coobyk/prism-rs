//! Shared "installed resources" page engine for the Mods, Resource Packs,
//! Texture Packs and Shader Packs pages: background folder scan,
//! enable/disable toggling,
//! delete, and open-folder. Ported from `legacy/instance_window.rs`
//! `render_resources_page`.

use crate::instance_window::InstanceWin;
use crate::state::{self, slot_lock, task_slot, SharedHandle, TaskSlot};
use crate::ui::{self, Palette};
use prism_core::modplatform::{metadata_overrides, LocalResource, ResourceType};
use rune::tok::type_;
use rune::{col, el, row, text, text_input, Color, El, ScrollSpec, TextEdit, Tx};
use std::path::{Path, PathBuf};

/// Read/write access to the instance-window state slice backing one
/// installed-resources list. This is a trait rather than only the `Host`
/// enum so pages without a mod-platform browser (texture packs) can reuse
/// the list engine without touching the browser's enum-only state routing.
pub trait ListHost: Copy + 'static {
    fn list<'a>(self, s: &'a InstanceWin) -> &'a ListState;
    fn list_mut<'a>(self, s: &'a mut InstanceWin) -> &'a mut ListState;
    fn supports_metadata_edit(self) -> bool {
        false
    }
}

/// Which browsable instance-window page slot a shared helper should
/// read/write.
#[derive(Clone, Copy)]
pub enum Host {
    Mods,
    ResourcePacks,
    ShaderPacks,
}

impl ListHost for Host {
    fn list<'a>(self, s: &'a InstanceWin) -> &'a ListState {
        match self {
            Host::Mods => &s.mods.list,
            Host::ResourcePacks => &s.resource_packs.list,
            Host::ShaderPacks => &s.shader_packs.list,
        }
    }

    fn list_mut<'a>(self, s: &'a mut InstanceWin) -> &'a mut ListState {
        match self {
            Host::Mods => &mut s.mods.list,
            Host::ResourcePacks => &mut s.resource_packs.list,
            Host::ShaderPacks => &mut s.shader_packs.list,
        }
    }

    fn supports_metadata_edit(self) -> bool {
        matches!(self, Host::Mods)
    }
}

impl Host {
    pub fn browser_mut<'a>(
        self,
        s: &'a mut InstanceWin,
    ) -> Option<&'a mut crate::mods_page::browser::Browser> {
        match self {
            Host::Mods => s.mods.browser.as_mut(),
            Host::ResourcePacks => s.resource_packs.browser.as_mut(),
            Host::ShaderPacks => s.shader_packs.browser.as_mut(),
        }
    }
}

/// Texture packs use the same installed-list engine. They are outside the
/// browser-facing `Host` enum because the mod-platform browser does not
/// route legacy texture-pack projects yet.
#[derive(Clone, Copy)]
pub struct TexturePacksHost;

impl ListHost for TexturePacksHost {
    fn list<'a>(self, s: &'a InstanceWin) -> &'a ListState {
        &s.texture_packs.list
    }

    fn list_mut<'a>(self, s: &'a mut InstanceWin) -> &'a mut ListState {
        &mut s.texture_packs.list
    }
}

/// Page-local state for one installed-resources folder.
#[derive(Default)]
pub struct ListState {
    pub resources: Vec<LocalResource>,
    pub loaded: bool,
    pub loading: bool,
    pub dirty: bool,
    pub error: Option<String>,
    pub toggle_error: Option<String>,
    /// Selected row (by file path, stable across rescans); the action
    /// strip's Remove/Enable/Disable act on it, like upstream's list.
    pub selected: Option<PathBuf>,
    /// Filter box below the list (upstream placement).
    pub filter: TextEdit,
    /// In-page metadata editor for the selected mod (Mods host only).
    pub edit: Option<EditState>,
    /// One-line feedback under the counts (drop installs, errors).
    pub status: Option<String>,
    /// A file drag this page accepts is hovering it (drop highlight).
    pub drop_over: bool,
    install: Option<TaskSlot<Result<usize, String>>>,
    slot: Option<TaskSlot<Vec<LocalResource>>>,
}

/// State for the small per-mod metadata override dialog.
pub struct EditState {
    pub path: PathBuf,
    pub file_name: String,
    pub name: TextEdit,
    pub version: TextEdit,
    pub website: TextEdit,
    pub status: String,
}

impl EditState {
    fn open(resource: &LocalResource) -> EditState {
        EditState {
            path: resource.path.clone(),
            file_name: resource.file_name.clone(),
            name: TextEdit::new(resource.title.clone().unwrap_or_default()),
            version: TextEdit::new(resource.version.clone().unwrap_or_default()),
            website: TextEdit::new(resource.homepage.clone().unwrap_or_default()),
            status: String::new(),
        }
    }

    fn folder(&self) -> PathBuf {
        self.path
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_default()
    }
}

fn open_edit(st: &mut ListState, resource: &LocalResource) {
    st.edit = Some(EditState::open(resource));
}

fn save_edit<H: ListHost>(s: &mut InstanceWin, host: H) {
    let st = host.list_mut(s);
    let Some((folder, file_name, name, version, website)) = st.edit.as_ref().map(|edit| {
        (
            edit.folder(),
            edit.file_name.clone(),
            edit.name.text.clone(),
            edit.version.text.clone(),
            edit.website.text.clone(),
        )
    }) else {
        return;
    };
    match metadata_overrides::save(&folder, &file_name, &name, &version, &website) {
        Ok(()) => {
            st.edit = None;
            st.toggle_error = None;
            st.mark_dirty();
        }
        Err(error) => {
            if let Some(edit) = st.edit.as_mut() {
                edit.status = format!("Could not save metadata: {error}");
            }
        }
    }
}

fn reset_edit<H: ListHost>(s: &mut InstanceWin, host: H) {
    let st = host.list_mut(s);
    let Some((folder, file_name)) = st
        .edit
        .as_ref()
        .map(|edit| (edit.folder(), edit.file_name.clone()))
    else {
        return;
    };
    match metadata_overrides::clear(&folder, &file_name) {
        Ok(()) => {
            st.edit = None;
            st.toggle_error = None;
            st.mark_dirty();
        }
        Err(error) => {
            if let Some(edit) = st.edit.as_mut() {
                edit.status = format!("Could not reset metadata: {error}");
            }
        }
    }
}

impl ListState {
    /// Ask `poll` to rescan the folder on the next frame.
    pub fn mark_dirty(&mut self) {
        self.dirty = true;
        self.loaded = false;
        self.loading = false;
        self.slot = None;
    }
}

/// Drain the scan slot and kick off a scan when the list is stale. Cheap when
/// idle: one mutex probe plus a couple of branches.
pub fn poll(st: &mut ListState, shared: &SharedHandle, instance_id: &str, rtype: ResourceType) {
    let finished = st.slot.as_ref().and_then(|slot| slot_lock(slot).take());
    if let Some(resources) = finished {
        st.slot = None;
        st.loading = false;
        st.loaded = true;
        st.dirty = false;
        st.resources = resources;
        state::lock(shared).touch();
    }
    let installed = st.install.as_ref().and_then(|slot| slot_lock(slot).take());
    if let Some(result) = installed {
        st.install = None;
        match result {
            Ok(count) => {
                st.status = Some(if count == 0 {
                    "No new files installed.".into()
                } else {
                    format!(
                        "Installed {count} file{}.",
                        if count == 1 { "" } else { "s" }
                    )
                });
                st.mark_dirty();
            }
            Err(error) => st.status = Some(format!("Install failed: {error}")),
        }
        state::lock(shared).touch();
    }
    if st.slot.is_none() && !st.loading && (st.dirty || !st.loaded) {
        let folder = {
            let shared = state::lock(shared);
            shared
                .instances
                .get(instance_id)
                .map(|inst| inst.game_root().join(rtype.folder()))
        };
        let Some(folder) = folder else {
            st.loaded = true;
            return;
        };
        st.loading = true;
        let slot = task_slot();
        st.slot = Some(slot.clone());
        let runtime = state::lock(shared).runtime.clone();
        let handle = shared.clone();
        runtime.spawn(async move {
            let resources = tokio::task::spawn_blocking(move || {
                let mut resources = prism_core::resources::scan_folder(&folder, rtype);
                if rtype == ResourceType::Mod {
                    metadata_overrides::apply(&mut resources, &folder);
                    apply_provider_hints(&mut resources, &folder);
                }
                resources
            })
            .await
            .unwrap_or_default();
            *slot_lock(&slot) = Some(resources);
            state::wake(&handle);
        });
    }
}

/// Rename `path` to toggle the `.disabled` suffix (mirrors
/// `resources::toggle_enabled`).
pub fn toggle(st: &mut ListState, path: PathBuf, file_name: String, enabled: bool) {
    let action = if enabled { "disable" } else { "enable" };
    st.toggle_error = prism_core::resources::toggle_enabled(&path)
        .err()
        .map(|error| format!("Could not {action} {file_name}: {error}"));
    st.mark_dirty();
}

/// Delete an installed resource file, then rescan.
pub fn delete(st: &mut ListState, path: &Path) {
    let _ = std::fs::remove_file(path);
    st.mark_dirty();
}

/// Extensions each host page accepts on file drops (`.litemod` is a mod
/// format; packs are jars/zips).
fn accepted_extensions(rtype: ResourceType) -> &'static [&'static str] {
    match rtype {
        ResourceType::Mod => &["jar", "zip", "litemod"],
        _ => &["jar", "zip"],
    }
}

/// Copy dropped files into the page's resource folder off the UI thread,
/// then let `poll` report the result and rescan.
fn install_dropped<H: ListHost>(
    s: &mut InstanceWin,
    host: H,
    rtype: ResourceType,
    files: Vec<PathBuf>,
) {
    let files: Vec<PathBuf> = files.into_iter().filter(|path| path.is_file()).collect();
    if files.is_empty() {
        return;
    }
    let folder = {
        let shared = state::lock(&s.shared);
        shared
            .instances
            .get(&s.instance_id)
            .map(|inst| inst.game_root().join(rtype.folder()))
    };
    let Some(folder) = folder else {
        host.list_mut(s).status = Some("The instance no longer exists.".into());
        return;
    };
    let st = host.list_mut(s);
    if st.install.is_some() {
        st.status = Some("An install is already in progress.".into());
        return;
    }
    let slot = task_slot();
    st.install = Some(slot.clone());
    st.status = None;
    let runtime = state::lock(&s.shared).runtime.clone();
    let handle = s.shared.clone();
    runtime.spawn(async move {
        let target = folder.clone();
        let result = tokio::task::spawn_blocking(move || {
            prism_core::resources::install_files(&target, &files)
        })
        .await
        .unwrap_or_else(|error| Err(std::io::Error::other(error.to_string())));
        *slot_lock(&slot) = Some(result.map_err(|error| error.to_string()));
        state::wake(&handle);
    });
}

/// Read the packwiz `.index` provider metadata just enough to tag rows that
/// were installed from Modrinth or CurseForge. The scan already runs off the
/// UI thread, so these small sidecar reads stay out of the frame path.
fn apply_provider_hints(resources: &mut [LocalResource], folder: &Path) {
    let Ok(entries) = std::fs::read_dir(folder.join(".index")) else {
        return;
    };
    let mut providers = std::collections::HashMap::<String, &'static str>::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.to_string_lossy().ends_with(".pw.toml") {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(path) else {
            continue;
        };
        let filename = text.lines().find_map(|line| {
            let value = line.trim().strip_prefix("filename")?;
            let value = value.trim_start().strip_prefix('=')?.trim();
            value
                .strip_prefix('"')?
                .strip_suffix('"')
                .map(str::to_owned)
        });
        let provider = if text.contains("update.modrinth") {
            "modrinth"
        } else if text.contains("update.curseforge") {
            "curseforge"
        } else {
            continue;
        };
        if let Some(filename) = filename {
            providers.insert(filename, provider);
        }
    }
    if providers.is_empty() {
        return;
    }
    for resource in resources {
        let key = resource.file_name.trim_end_matches(".disabled");
        let Some(provider) = providers.get(key) else {
            continue;
        };
        if resource.homepage.is_none() {
            resource.homepage = Some(match *provider {
                "modrinth" => "https://modrinth.com".into(),
                _ => "https://www.curseforge.com".into(),
            });
        }
    }
}

fn provider_tag(resource: &LocalResource) -> &'static str {
    let homepage = resource.homepage.as_deref().unwrap_or_default();
    if homepage.contains("modrinth.com") {
        "Modrinth"
    } else if homepage.contains("curseforge.com") {
        "CurseForge"
    } else {
        "Local"
    }
}

fn provider_tint(tag: &str, p: &Palette) -> Color {
    match tag {
        "Modrinth" => ui::hex_color("#1bd96a").unwrap_or(p.success),
        "CurseForge" => ui::hex_color("#f16436").unwrap_or(p.warning),
        _ => p.muted_text,
    }
}

fn resource_noun(rtype: ResourceType) -> &'static str {
    match rtype {
        ResourceType::Mod => "mods",
        ResourceType::ResourcePack => "resource packs",
        ResourceType::ShaderPack => "shader packs",
        ResourceType::TexturePack => "texture packs",
        _ => "resources",
    }
}

/// Does `r` survive the filter box query? Matches file name, display title
/// and version, case-insensitively.
fn matches_filter(r: &LocalResource, query: &str) -> bool {
    if query.is_empty() {
        return true;
    }
    let title = r.title.clone().unwrap_or_default();
    let version = r.version.clone().unwrap_or_default();
    format!("{} {title} {version}", r.file_name)
        .to_lowercase()
        .contains(query)
}

/// Render the installed-resources page: header, counts label, the
/// click-to-select resource list with a filter box below it, and the
/// right-hand action strip (upstream PrismLauncher layout). `extra_actions`
/// go at the strip's top (download/update actions), `post_actions` after the
/// Remove/Enable/Disable group (export actions).
pub fn view<H: ListHost>(
    s: &InstanceWin,
    p: &Palette,
    host: H,
    rtype: ResourceType,
    extra_actions: Vec<El>,
    post_actions: Vec<El>,
) -> El {
    let (name, horizon, inst_kind, folder) = {
        let shared = state::lock(&s.shared);
        match shared.instances.get(&s.instance_id) {
            Some(inst) => (
                inst.name.clone(),
                inst.is_external(),
                inst.kind_label(),
                inst.game_root().join(rtype.folder()),
            ),
            None => (s.instance_id.clone(), false, "Java", PathBuf::new()),
        }
    };
    if horizon {
        return col()
            .key("resources-page")
            .grow(1.0)
            .min_w(0.0)
            .h_full()
            .center()
            .child(
                text(format!(
                    "This page is not available for {} instances.",
                    inst_kind
                ))
                .font(type_::BODY)
                .color(p.muted_text),
            );
    }

    let st = host.list(s);
    let filter_query = st.filter.text.trim().to_lowercase();

    // Resolve the selection against the scanned list; the strip's
    // Remove/Enable/Disable act on it (upstream's selection-driven actions).
    let selected = st
        .selected
        .as_ref()
        .and_then(|path| st.resources.iter().find(|r| r.path == *path));
    let sel_path = selected.map(|r| r.path.clone()).unwrap_or_default();
    let sel_name = selected.map(|r| r.file_name.clone()).unwrap_or_default();
    let sel_on = selected.is_some_and(|r| !r.file_name.ends_with(".disabled"));
    let has_sel = selected.is_some();

    // -- right-hand action strip ---------------------------------------------
    let mut strip_top: Vec<El> = Vec::new();
    for action in extra_actions {
        strip_top.push(action);
    }
    if !strip_top.is_empty() {
        strip_top.push(ui::strip_separator(p));
    }
    if host.supports_metadata_edit() {
        let edit_resource = selected.cloned();
        strip_top.push(ui::icon_strip_button(
            "resource-edit",
            &crate::icons::PENCIL,
            "Edit",
            p,
            has_sel,
            move |s: &mut InstanceWin| {
                if let Some(resource) = &edit_resource {
                    open_edit(host.list_mut(s), resource);
                    s.mods.export = None;
                }
            },
        ));
    }
    {
        let path = sel_path.clone();
        strip_top.push(ui::icon_strip_button(
            "resource-remove",
            &crate::icons::TRASH,
            "Remove",
            p,
            has_sel,
            move |s: &mut InstanceWin| {
                delete(host.list_mut(s), &path);
                host.list_mut(s).selected = None;
            },
        ));
    }
    for (key, icon, label, active) in [
        (
            "resource-enable",
            &crate::icons::CHECK,
            "Enable",
            has_sel && !sel_on,
        ),
        (
            "resource-disable",
            &crate::icons::X,
            "Disable",
            has_sel && sel_on,
        ),
    ] {
        let path = sel_path.clone();
        let name = sel_name.clone();
        strip_top.push(ui::icon_strip_button(
            key,
            icon,
            label,
            p,
            active,
            move |s: &mut InstanceWin| {
                toggle(host.list_mut(s), path.clone(), name.clone(), sel_on);
            },
        ));
    }
    if !post_actions.is_empty() {
        strip_top.push(ui::strip_separator(p));
        for action in post_actions {
            strip_top.push(action);
        }
    }
    let strip_folder = folder.clone();
    let strip_bottom: Vec<El> = vec![ui::icon_strip_button_tx(
        "open-folder",
        &crate::icons::FOLDER_OPEN,
        "View Folder",
        p,
        true,
        move |s: &mut InstanceWin, tx: &mut Tx| {
            if let Err(error) = tx.open_path(&strip_folder) {
                host.list_mut(s).error = Some(format!(
                    "Could not open {}: {error}",
                    strip_folder.display()
                ));
            }
        },
    )];

    let header = row()
        .key("resource-header")
        .w_full()
        .px(12.0)
        .py(8.0)
        .gap(8.0)
        .items_center()
        .border_sides([0.0, 0.0, 1.0, 0.0], p.border)
        .child(
            col()
                .key("resource-header-text")
                .grow(1.0)
                .min_w(0.0)
                .child(text(name).font(type_::TITLE).color(p.text).truncate())
                .child(
                    text(folder.display().to_string())
                        .font(type_::LABEL)
                        .color(p.muted_text)
                        .truncate(),
                ),
        );

    let mut central = col()
        .key("resources-central")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .child(header);

    for error in [&st.error, &st.toggle_error].into_iter().flatten() {
        central = central.child(
            text(error.clone())
                .key(format!("resource-error-{}", error.len()))
                .font(type_::LABEL)
                .color(p.danger)
                .px(12.0)
                .pt(8.0),
        );
    }
    if let Some(status) = &st.status {
        central = central.child(
            text(status.clone())
                .key("resource-status")
                .font(type_::LABEL)
                .color(p.secondary_text)
                .px(12.0)
                .pt(8.0),
        );
    }

    let noun = resource_noun(rtype);
    let total = st.resources.len();
    let visible = st
        .resources
        .iter()
        .filter(|r| matches_filter(r, &filter_query))
        .count();
    let counts = if !st.loaded {
        format!("scanning {noun}…")
    } else if visible == total {
        format!("{total} {noun}")
    } else {
        format!("{visible} of {total} {noun}")
    };

    central = central.child(
        row()
            .key("resources-filter-row")
            .w_full()
            .px(12.0)
            .py(9.0)
            .gap(10.0)
            .items_center()
            .fill(p.surface_glass)
            .border_sides([0.0, 0.0, 1.0, 0.0], p.border)
            .child(
                row()
                    .key("resources-filter-pill")
                    .grow(1.0)
                    .min_w(0.0)
                    .h(34.0)
                    .px(11.0)
                    .center_y()
                    .gap(8.0)
                    .radius(999.0)
                    .fill(p.base)
                    .border(1.0, p.border)
                    .hover_border(p.accent.alpha(0.45))
                    .child(rune::icon(&crate::icons::SEARCH, 14.0).color(p.muted_text))
                    .child(
                        text_input(&st.filter, type_::BODY)
                            .key("resources-filter")
                            .single_line()
                            .grow(1.0)
                            .min_w(0.0)
                            .h(24.0)
                            .placeholder("Search installed files", p.muted_text)
                            .on_edit(move |s: &mut InstanceWin| &mut host.list_mut(s).filter),
                    ),
            )
            .child(ui::icon_pill_badge(
                &crate::icons::PACKAGE,
                counts,
                p.accent_secondary,
                p,
            )),
    );

    let mut list = col().key("resources-list").gap(7.0).w_full().padding(12.0);
    if !st.loaded {
        list = list.child(
            ui::elevated_card("resources-loading-card", p)
                .w_full()
                .padding(18.0)
                .center()
                .child(ui::spectral_progress_pill(
                    "Scanning installed files…",
                    p.accent_secondary,
                    p,
                )),
        );
    } else if visible == 0 {
        let (icon, title, hint) = if total == 0 {
            (
                &crate::icons::SPARKLES,
                format!("No {noun} yet"),
                "Drop files here or use the download actions to start building this instance.",
            )
        } else {
            (
                &crate::icons::SEARCH,
                "Nothing matches this search".into(),
                "Try a different name, version, loader, or file name.",
            )
        };
        list = list.child(
            ui::elevated_card("resources-empty-card", p)
                .w_full()
                .padding(22.0)
                .center()
                .gap(8.0)
                .child(
                    el().key("resources-empty-icon")
                        .size(48.0, 48.0)
                        .center()
                        .radius(16.0)
                        .fill(p.accent.alpha(if p.dark { 0.18 } else { 0.12 }))
                        .border(1.0, p.accent.alpha(0.35))
                        .child(rune::icon(icon, 23.0).color(p.accent)),
                )
                .child(text(title).font(type_::SECTION).color(p.text))
                .child(text(hint).font(type_::BODY).color(p.secondary_text).wrap()),
        );
    }
    for (index, r) in st.resources.iter().enumerate() {
        if !matches_filter(r, &filter_query) {
            continue;
        }
        let row_selected = st.selected.as_ref() == Some(&r.path);
        list = list.child(resource_row(p, host, index, r, row_selected));
    }

    central = central.child(
        list.scroll(ScrollSpec::default())
            .grow(1.0)
            .min_h(0.0)
            .w_full(),
    );

    let drop_over = st.drop_over;
    let body = row()
        .key("resources-page")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .border(
            2.0,
            if drop_over {
                p.accent
            } else {
                rune::Color::TRANSPARENT
            },
        )
        .accepts_extensions(accepted_extensions(rtype))
        .on_drop_hover(move |s: &mut InstanceWin, over: bool, _tx: &mut rune::Tx| {
            host.list_mut(s).drop_over = over;
        })
        .on_drop_files(
            move |s: &mut InstanceWin, files: &[PathBuf], _tx: &mut rune::Tx| {
                install_dropped(s, host, rtype, files.to_vec());
            },
        )
        .child(central)
        .child(ui::action_strip(
            "resources-strip",
            p,
            strip_top,
            strip_bottom,
        ));
    if host.supports_metadata_edit() {
        if let Some(card) = edit_dialog(s, p, host) {
            return rune_kit::root(
                body,
                vec![ui::modal_backdrop::<InstanceWin>(
                    card,
                    p,
                    440.0,
                    move |s: &mut InstanceWin| {
                        host.list_mut(s).edit = None;
                    },
                )],
            );
        }
    }
    body
}

fn edit_dialog<H: ListHost>(s: &InstanceWin, p: &Palette, host: H) -> Option<El> {
    let edit = host.list(s).edit.as_ref()?;
    let mut content = col()
        .key("resource-edit-dialog")
        .gap(8.0)
        .child(
            text(format!("Edit Mod — {}", edit.file_name))
                .font(type_::TITLE)
                .color(p.text)
                .truncate(),
        )
        .child(
            text("Overrides are stored in mods/.index-overrides.json for this instance.")
                .font(type_::LABEL)
                .color(p.secondary_text)
                .wrap(),
        );

    for (key, label, value) in [
        ("resource-edit-name", "Display name", &edit.name),
        ("resource-edit-version", "Version", &edit.version),
        ("resource-edit-website", "Website", &edit.website),
    ] {
        content = content.child(
            col()
                .key(format!("{key}-field"))
                .gap(3.0)
                .child(text(label).font(type_::LABEL).color(p.secondary_text))
                .child(
                    text_input(value, type_::BODY)
                        .key(key)
                        .single_line()
                        .w_full()
                        .h(30.0)
                        .px(6.0)
                        .border(1.0, p.border)
                        .radius(6.0)
                        .on_edit(move |s: &mut InstanceWin| {
                            let Some(edit) = host.list_mut(s).edit.as_mut() else {
                                unreachable!("metadata editor closed while editing")
                            };
                            match key {
                                "resource-edit-name" => &mut edit.name,
                                "resource-edit-version" => &mut edit.version,
                                _ => &mut edit.website,
                            }
                        }),
                ),
        );
    }

    if !edit.status.is_empty() {
        content = content.child(
            text(edit.status.clone())
                .font(type_::LABEL)
                .color(p.danger)
                .wrap(),
        );
    }

    Some(
        content.child(
            row()
                .key("resource-edit-actions")
                .w_full()
                .gap(8.0)
                .justify_end()
                .child(ui::button(
                    "resource-edit-reset",
                    "Reset",
                    p,
                    true,
                    move |s: &mut InstanceWin| {
                        reset_edit(s, host);
                    },
                ))
                .child(ui::button(
                    "resource-edit-cancel",
                    "Cancel",
                    p,
                    true,
                    move |s: &mut InstanceWin| {
                        host.list_mut(s).edit = None;
                    },
                ))
                .child(ui::button(
                    "resource-edit-save",
                    "Save",
                    p,
                    true,
                    move |s: &mut InstanceWin| {
                        save_edit(s, host);
                    },
                )),
        ),
    )
}

fn resource_row<H: ListHost>(
    p: &Palette,
    host: H,
    index: usize,
    r: &LocalResource,
    selected: bool,
) -> El {
    let enabled = !r.file_name.ends_with(".disabled");
    let display_title = r.title.clone().unwrap_or_else(|| r.file_name.clone());
    let title = if enabled {
        display_title
    } else {
        format!("{display_title} (disabled)")
    };
    let provider = provider_tag(r);
    let provider_tint = provider_tint(provider, p);
    let mut facts = row()
        .key(format!("resource-facts-{index}"))
        .gap(5.0)
        .items_center()
        .child(ui::pill_badge(provider, provider_tint, p));
    if let Some(loader) = r.loader.as_deref().filter(|loader| !loader.is_empty()) {
        facts = facts.child(ui::pill_badge(loader, ui::accent_for_tag(loader, p), p));
    }
    if let Some(version) = r.version.as_deref().filter(|version| !version.is_empty()) {
        facts = facts.child(ui::pill_badge(format!("v{version}"), p.accent_secondary, p));
    }

    let mut subtitle = r.file_name.clone();
    if let Some(homepage) = &r.homepage {
        subtitle.push_str(" · ");
        subtitle.push_str(homepage);
    }

    let select_path = r.path.clone();
    let toggle_path = r.path.clone();
    let toggle_name = r.file_name.clone();
    let state_tint = if enabled { p.success } else { p.muted_text };
    let row_fill = if selected {
        p.selection
    } else {
        p.surface_elevated.alpha(if p.dark { 0.72 } else { 0.9 })
    };

    row()
        .key(format!("resource-{index}"))
        .role("button")
        .label(title.clone())
        .w_full()
        .px(11.0)
        .py(9.0)
        .gap(10.0)
        .items_center()
        .fill(row_fill)
        .border(
            1.0,
            if selected {
                p.accent.alpha(0.7)
            } else {
                p.border.alpha(0.72)
            },
        )
        .hover_fill(p.hover)
        .hover_border(p.accent.alpha(0.42))
        .press_fill(p.press)
        .press_scale(0.99)
        .radius(10.0)
        .shadow(
            1.5,
            if selected { 10.0 } else { 5.0 },
            if selected {
                p.accent.alpha(0.2)
            } else {
                Color::BLACK.alpha(if p.dark { 0.14 } else { 0.05 })
            },
        )
        .on_press(move |s: &mut InstanceWin| {
            host.list_mut(s).selected = Some(select_path.clone());
        })
        .child(
            el().key(format!("resource-icon-{index}"))
                .size(36.0, 36.0)
                .center()
                .radius(11.0)
                .fill(provider_tint.alpha(if p.dark { 0.18 } else { 0.12 }))
                .border(1.0, provider_tint.alpha(0.36))
                .child(rune::icon(&crate::icons::PACKAGE, 17.0).color(provider_tint)),
        )
        .child(
            col()
                .key(format!("resource-text-{index}"))
                .grow(1.0)
                .min_w(0.0)
                .gap(3.0)
                .child(
                    row()
                        .key(format!("resource-title-row-{index}"))
                        .gap(7.0)
                        .items_center()
                        .child(
                            text(title)
                                .font(type_::BODY)
                                .color(if enabled { p.text } else { p.muted_text })
                                .truncate(),
                        )
                        .child(facts),
                )
                .child(
                    text(subtitle)
                        .font(type_::MONO_CAPTION)
                        .color(p.muted_text)
                        .truncate(),
                ),
        )
        .child(
            row()
                .key(format!("resource-toggle-{index}"))
                .role("button")
                .label(if enabled { "Enabled" } else { "Disabled" })
                .h(25.0)
                .px(9.0)
                .center()
                .gap(5.0)
                .radius(999.0)
                .fill(state_tint.alpha(if enabled { 0.18 } else { 0.1 }))
                .border(1.0, state_tint.alpha(if enabled { 0.5 } else { 0.28 }))
                .hover_border(state_tint.alpha(0.75))
                .press_scale(0.93)
                .on_press(move |s: &mut InstanceWin| {
                    toggle(
                        host.list_mut(s),
                        toggle_path.clone(),
                        toggle_name.clone(),
                        enabled,
                    );
                })
                .child(
                    rune::icon(
                        if enabled {
                            &crate::icons::CHECK
                        } else {
                            &crate::icons::X
                        },
                        11.0,
                    )
                    .color(state_tint),
                )
                .child(
                    text(if enabled { "On" } else { "Off" })
                        .font(type_::LABEL)
                        .color(state_tint),
                ),
        )
}
