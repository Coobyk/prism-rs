//! Mod/resource/shader pack browser: search Modrinth and CurseForge for
//! projects compatible with the instance's Minecraft version and loader,
//! pick a version, and install into the instance's resource folder.
//! Ported from `legacy/instance_window.rs` `BrowserState`, `start_search`,
//! `install_project`, `render_mod_browser` — extended with pagination and a
//! per-project version picker.

use crate::instance_window::InstanceWin;
use crate::mods_page::resources::Host;
use crate::state::{self, slot_lock, task_slot, SharedHandle, TaskSlot};
use crate::ui::{self, Palette};
use prism_core::instance::Instance;
use prism_core::loaders::Loader;
use prism_core::modplatform::flame::{FlameApi, FlameFile, FlameSearchHit, API_KEY_ENV};
use prism_core::modplatform::modrinth::{ModVersion, ModrinthApi, SearchResult};
use prism_core::modplatform::{dependencies, ResourceType};
use prism_core::Paths;
use rune::tok::type_;
use rune::{col, el, row, text, text_input, Color, El, ScrollSpec, TextEdit};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

const PAGE_SIZE: u32 = 25;
const MAX_PAGE: u32 = 100;
const MAX_VERSIONS: usize = 50;

/// Which provider a browser instance talks to.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Provider {
    Modrinth(ResourceType),
    CurseForge,
}

impl Provider {
    /// Port of `Browser::prerequisite`.
    fn prerequisite(self, loader: &Loader, curseforge_configured: bool) -> Option<String> {
        if self != Provider::CurseForge {
            return None;
        }
        if *loader == Loader::None {
            return Some("Install a mod loader before browsing CurseForge mods.".into());
        }
        (!curseforge_configured).then(|| {
            format!("Add a key in Settings → API Keys or set {API_KEY_ENV} to browse CurseForge.")
        })
    }

    fn resource_type(self) -> ResourceType {
        match self {
            Provider::Modrinth(rtype) => rtype,
            Provider::CurseForge => ResourceType::Mod,
        }
    }
}

/// A search hit from either provider.
#[derive(Clone)]
pub enum Project {
    Modrinth(SearchResult),
    CurseForge(FlameSearchHit),
}

impl Project {
    /// (id, title, description, downloads) — port of `BrowserProject::details`.
    fn details(&self) -> (String, String, String, u64) {
        match self {
            Project::Modrinth(p) => (
                p.project_id.clone(),
                p.title.clone(),
                p.description.clone(),
                p.downloads,
            ),
            Project::CurseForge(p) => (
                p.id.to_string(),
                p.name.clone(),
                p.summary.clone(),
                p.downloads,
            ),
        }
    }

    fn key(&self) -> String {
        self.details().0
    }
}

/// The instance fingerprint a search/install is valid for (legacy
/// `BrowserTarget`).
#[derive(Clone, PartialEq)]
pub struct Target {
    pub game_root: PathBuf,
    pub mc_version: String,
    pub loader: Loader,
}

impl Target {
    fn new(inst: &Instance, paths: &Paths) -> Target {
        Target {
            game_root: inst.game_root(),
            mc_version: prism_core::launch::LaunchSettings::for_instance(inst, paths).mc_version,
            loader: prism_core::instance::loader_of(inst),
        }
    }
}

/// What an install button will do once clicked.
#[derive(Clone)]
pub enum PendingInstall {
    /// Modrinth: first compatible version via `install_compatible` (writes
    /// the `.index` update metadata, like legacy).
    ModrinthLatest { project: SearchResult },
    /// Modrinth: a user-picked version via `install_file`.
    ModrinthVersion {
        project: SearchResult,
        version: ModVersion,
    },
    /// CurseForge: `install_mod` picks the newest compatible release and
    /// writes the `.index` entry (legacy path).
    CurseForgeLatest { project_id: i64, name: String },
    /// CurseForge: a user-picked file via `install_file`.
    CurseForgeFile { project_id: i64, file: FlameFile },
}

impl PendingInstall {
    fn title(&self) -> String {
        match self {
            PendingInstall::ModrinthLatest { project } => project.title.clone(),
            PendingInstall::ModrinthVersion { project, .. } => project.title.clone(),
            PendingInstall::CurseForgeLatest { name, .. } => name.clone(),
            PendingInstall::CurseForgeFile { file, .. } => {
                if file.displayName.is_empty() {
                    file.fileName.clone()
                } else {
                    file.displayName.clone()
                }
            }
        }
    }

    fn key(&self) -> String {
        match self {
            PendingInstall::ModrinthLatest { project } => project.project_id.clone(),
            PendingInstall::ModrinthVersion { project, version } => {
                format!("{}-{}", project.project_id, version.id)
            }
            PendingInstall::CurseForgeLatest { project_id, .. } => project_id.to_string(),
            PendingInstall::CurseForgeFile { project_id, file } => {
                format!("cf-{project_id}-{}", file.id)
            }
        }
    }
}

/// One row in the expanded version picker.
#[derive(Clone)]
pub struct VersionOption {
    pub key: String,
    pub label: String,
    pub pending: PendingInstall,
}

/// The expanded per-project version list.
pub struct Expanded {
    pub project_key: String,
    pub loading: bool,
    pub status: String,
    pub options: Vec<VersionOption>,
    slot: Option<VersionsSlot>,
}

type SearchSlot = TaskSlot<Result<(Vec<Project>, u32), String>>;
type InstallSlot = TaskSlot<Result<String, String>>;
type VersionsSlot = TaskSlot<Result<Vec<VersionOption>, String>>;

/// Browser state owned by a page's `State` (one per provider at a time).
pub struct Browser {
    pub provider: Provider,
    pub query: TextEdit,
    pub target: Option<Target>,
    pub results: Vec<Project>,
    pub total_hits: u32,
    pub limit: u32,
    pub searching: bool,
    pub search_status: String,
    pub installing: HashSet<String>,
    pub install_status: String,
    pub expanded: Option<Expanded>,
    search_slot: Option<SearchSlot>,
    install_slots: HashMap<String, InstallSlot>,
    /// Set when an install succeeded; the owning page reloads its list.
    installed_any: bool,
}

impl Browser {
    pub fn new(provider: Provider) -> Browser {
        Browser {
            provider,
            query: TextEdit::new(""),
            target: None,
            results: Vec::new(),
            total_hits: 0,
            limit: PAGE_SIZE,
            searching: false,
            search_status: String::new(),
            installing: HashSet::new(),
            install_status: String::new(),
            expanded: None,
            search_slot: None,
            install_slots: HashMap::new(),
            installed_any: false,
        }
    }

    pub fn take_installed(&mut self) -> bool {
        std::mem::take(&mut self.installed_any)
    }
}

/// Port of `InstanceWindow::start_search`, plus `load_more` pagination.
pub fn start_search(b: &mut Browser, shared: &SharedHandle, instance_id: &str, load_more: bool) {
    if b.searching {
        return;
    }
    let (inst, paths, curseforge_configured) = {
        let guard = state::lock(shared);
        (
            guard
                .instances
                .get(instance_id)
                .cloned()
                .filter(|i| !i.is_external()),
            guard.paths.clone(),
            guard.curseforge_configured,
        )
    };
    let Some(inst) = inst else { return };
    let target = Target::new(&inst, &paths);
    if let Some(message) = b
        .provider
        .prerequisite(&target.loader, curseforge_configured)
    {
        b.search_status = message;
        return;
    }
    if !load_more {
        b.limit = PAGE_SIZE;
        b.results.clear();
        b.expanded = None;
    } else {
        b.limit = (b.limit + PAGE_SIZE).min(MAX_PAGE);
    }
    b.searching = true;
    b.target = Some(target.clone());
    b.search_status = "Searching…".into();
    let query = b.query.text.trim().to_string();
    let provider = b.provider;
    let limit = b.limit;
    let slot = task_slot();
    b.search_slot = Some(slot.clone());
    let runtime = state::lock(shared).runtime.clone();
    let downloader = state::lock(shared).runtime.downloader.clone();
    let handle = shared.clone();
    runtime.spawn(async move {
        let result = match provider {
            Provider::Modrinth(rtype) => ModrinthApi::with_client(downloader.client())
                .search(&query, rtype, Some(&target.mc_version), limit)
                .await
                .map(|r| {
                    (
                        r.hits
                            .into_iter()
                            .map(Project::Modrinth)
                            .collect::<Vec<_>>(),
                        r.total_hits,
                    )
                })
                .map_err(|e| e.to_string()),
            Provider::CurseForge => FlameApi::new()
                .search_mods(&query, &target.mc_version, &target.loader)
                .await
                .map(|hits| {
                    let total = hits.len() as u32;
                    (
                        hits.into_iter()
                            .map(Project::CurseForge)
                            .collect::<Vec<_>>(),
                        total,
                    )
                })
                .map_err(|e| e.to_string()),
        };
        *slot_lock(&slot) = Some(result);
        state::wake(&handle);
    });
}

/// Port of `InstanceWindow::install_project`, generalized to version picks.
pub fn install(b: &mut Browser, shared: &SharedHandle, instance_id: &str, pending: PendingInstall) {
    let key = pending.key();
    if b.installing.contains(&key) {
        return;
    }
    let guard = state::lock(shared);
    let Some(inst) = guard
        .instances
        .get(instance_id)
        .cloned()
        .filter(|i| !i.is_external())
    else {
        return;
    };
    let paths = guard.paths.clone();
    let runtime = guard.runtime.clone();
    let downloader = guard.runtime.downloader.clone();
    let target = Target::new(&inst, &paths);
    drop(guard);
    if b.target.as_ref() != Some(&target) {
        b.install_status =
            "This instance's version or loader changed. Search again before installing.".into();
        return;
    }
    let lock = match crate::instance_lock::acquire(&paths, &inst) {
        Ok(lock) => lock,
        Err(error) => {
            b.install_status = format!("Could not install {}: {error}", pending.title());
            return;
        }
    };
    let title = pending.title();
    b.installing.insert(key.clone());
    b.install_status.clear();
    let rtype = b.provider.resource_type();
    let slot = task_slot();
    b.install_slots.insert(key.clone(), slot.clone());
    let handle = shared.clone();
    runtime.spawn(async move {
        let _lock = lock;
        let result: Result<String, String> = match pending {
            PendingInstall::ModrinthLatest { project } => {
                dependencies::install_modrinth_with_dependencies(
                    &ModrinthApi::with_client(downloader.client()),
                    &downloader,
                    &target.game_root,
                    &project,
                    None,
                    rtype,
                    &target.mc_version,
                    &target.loader,
                )
                .await
                .map(|outcome| dependency_note(&outcome.dependencies))
                .map_err(|e| e.to_string())
            }
            PendingInstall::ModrinthVersion { project, version } => {
                dependencies::install_modrinth_with_dependencies(
                    &ModrinthApi::with_client(downloader.client()),
                    &downloader,
                    &target.game_root,
                    &project,
                    Some(version),
                    rtype,
                    &target.mc_version,
                    &target.loader,
                )
                .await
                .map(|outcome| dependency_note(&outcome.dependencies))
                .map_err(|e| e.to_string())
            }
            PendingInstall::CurseForgeLatest { project_id, .. } => {
                dependencies::install_curseforge_with_dependencies(
                    &FlameApi::new(),
                    &downloader,
                    &target.game_root,
                    project_id,
                    None,
                    &target.mc_version,
                    &target.loader,
                )
                .await
                .map(|outcome| dependency_note(&outcome.dependencies))
                .map_err(|e| e.to_string())
            }
            PendingInstall::CurseForgeFile { project_id, file } => {
                dependencies::install_curseforge_with_dependencies(
                    &FlameApi::new(),
                    &downloader,
                    &target.game_root,
                    project_id,
                    Some(file),
                    &target.mc_version,
                    &target.loader,
                )
                .await
                .map(|outcome| dependency_note(&outcome.dependencies))
                .map_err(|e| e.to_string())
            }
        };
        *slot_lock(&slot) = Some(result.map(|note| format!("Installed {title}{note}")));
        state::wake(&handle);
    });
}

fn dependency_note(report: &dependencies::DependencyReport) -> String {
    let mut note = report.summary();
    if !report.warnings.is_empty() {
        if !note.is_empty() {
            note.push_str(": ");
        }
        note.push_str(&report.warnings.join("; "));
    }
    if note.is_empty() {
        String::new()
    } else {
        format!(" — dependencies: {note}")
    }
}

/// Expand a project's version list (or collapse it if already open).
pub fn toggle_versions(b: &mut Browser, shared: &SharedHandle, instance_id: &str, index: usize) {
    let Some(project) = b.results.get(index).cloned() else {
        return;
    };
    let project_key = project.key();
    if b.expanded
        .as_ref()
        .is_some_and(|e| e.project_key == project_key)
    {
        b.expanded = None;
        return;
    }
    let guard = state::lock(shared);
    let Some(inst) = guard
        .instances
        .get(instance_id)
        .cloned()
        .filter(|i| !i.is_external())
    else {
        return;
    };
    let paths = guard.paths.clone();
    let runtime = guard.runtime.clone();
    let target = Target::new(&inst, &paths);
    let provider = b.provider;
    drop(guard);

    let slot = task_slot();
    b.expanded = Some(Expanded {
        project_key,
        loading: true,
        status: "Loading versions…".into(),
        options: Vec::new(),
        slot: Some(slot.clone()),
    });
    let handle = shared.clone();
    runtime.spawn(async move {
        let result = fetch_versions(&project, provider, &target).await;
        *slot_lock(&slot) = Some(result);
        state::wake(&handle);
    });
}

async fn fetch_versions(
    project: &Project,
    provider: Provider,
    target: &Target,
) -> Result<Vec<VersionOption>, String> {
    match project {
        Project::Modrinth(p) => {
            let rtype = match provider {
                Provider::Modrinth(rtype) => rtype,
                Provider::CurseForge => ResourceType::Mod,
            };
            let loaders = modrinth_loaders(rtype, &target.loader);
            let game_versions = [target.mc_version.as_str()];
            let versions = ModrinthApi::new()
                .versions(&p.project_id, &loaders, &game_versions)
                .await
                .map_err(|e| e.to_string())?;
            Ok(versions
                .into_iter()
                .take(MAX_VERSIONS)
                .map(|version| VersionOption {
                    key: format!("{}-{}", p.project_id, version.id),
                    label: format!("{} ({})", version.name, version.version_number),
                    pending: PendingInstall::ModrinthVersion {
                        project: p.clone(),
                        version,
                    },
                })
                .collect())
        }
        Project::CurseForge(hit) => {
            let mut files = FlameApi::new()
                .files(hit.id)
                .await
                .map_err(|e| e.to_string())?
                .into_iter()
                .filter(|file| {
                    file.gameVersions.iter().any(|v| v == &target.mc_version)
                        && is_jar_name(&file.fileName)
                        && (1..=3).contains(&file.release_type)
                        && file.downloadUrl.as_deref().is_some_and(|u| !u.is_empty())
                        && flame_sha1(file).is_some()
                })
                .collect::<Vec<_>>();
            files.sort_by(|a, b| b.file_date.cmp(&a.file_date));
            Ok(files
                .into_iter()
                .take(MAX_VERSIONS)
                .map(|file| {
                    let name = if file.displayName.is_empty() {
                        file.fileName.clone()
                    } else {
                        file.displayName.clone()
                    };
                    VersionOption {
                        key: format!("cf-{}-{}", hit.id, file.id),
                        label: format!("{name} — {}", file.fileName),
                        pending: PendingInstall::CurseForgeFile {
                            project_id: hit.id,
                            file,
                        },
                    }
                })
                .collect())
        }
    }
}

/// Mirror of `modrinth::modrinth_loader` (private to prism-core).
fn modrinth_loaders(resource_type: ResourceType, loader: &Loader) -> Vec<&'static str> {
    if resource_type != ResourceType::Mod {
        return Vec::new();
    }
    match loader {
        Loader::Fabric { .. } => vec!["fabric"],
        Loader::Quilt { .. } => vec!["quilt"],
        Loader::Forge { .. } => vec!["forge"],
        Loader::NeoForge { .. } => vec!["neoforge"],
        Loader::None => Vec::new(),
    }
}

fn is_jar_name(name: &str) -> bool {
    !name.contains(['/', '\\', ':']) && name.to_ascii_lowercase().ends_with(".jar")
}

/// Mirror of `flame::FlameFile::sha1` (pub(super) in prism-core).
fn flame_sha1(file: &FlameFile) -> Option<&str> {
    file.hashes
        .iter()
        .find(|hash| hash.algo == 1)
        .map(|hash| hash.value.as_str())
}

/// Drain search/version/install slots into the browser state.
pub fn poll(b: &mut Browser, shared: &SharedHandle) {
    let search_result = b
        .search_slot
        .as_ref()
        .and_then(|slot| slot_lock(slot).take());
    if let Some(result) = search_result {
        {
            b.search_slot = None;
            b.searching = false;
            b.search_status = match result {
                Ok((results, _)) if results.is_empty() => "No compatible projects found.".into(),
                Ok((results, total)) => {
                    b.results = results;
                    b.total_hits = total;
                    String::new()
                }
                Err(error) => format!("Search failed: {error}"),
            };
            state::lock(shared).touch();
        }
    }
    if let Some(expanded) = &mut b.expanded {
        let version_result = expanded
            .slot
            .as_ref()
            .and_then(|slot| slot_lock(slot).take());
        if let Some(result) = version_result {
            expanded.slot = None;
            expanded.loading = false;
            match result {
                Ok(options) if options.is_empty() => {
                    expanded.status = "No compatible versions found.".into();
                }
                Ok(options) => {
                    expanded.options = options;
                    expanded.status = String::new();
                }
                Err(error) => expanded.status = format!("Could not load versions: {error}"),
            }
            state::lock(shared).touch();
        }
    }
    let mut finished = Vec::new();
    for (key, slot) in &b.install_slots {
        if slot_lock(slot).is_some() {
            finished.push(key.clone());
        }
    }
    for key in finished {
        if let Some(slot) = b.install_slots.remove(&key) {
            if let Some(result) = slot_lock(&slot).take() {
                b.installing.remove(&key);
                match result {
                    Ok(message) => {
                        b.install_status = message;
                        b.installed_any = true;
                    }
                    Err(error) => b.install_status = error,
                }
                state::lock(shared).touch();
            }
        }
    }
}

// -- press plumbing -----------------------------------------------------------

pub fn press_search(s: &mut InstanceWin, host: Host, load_more: bool) {
    let shared = s.shared.clone();
    let id = s.instance_id.clone();
    if let Some(b) = host.browser_mut(s) {
        start_search(b, &shared, &id, load_more);
    }
}

pub fn press_install(s: &mut InstanceWin, host: Host, index: usize) {
    let shared = s.shared.clone();
    let id = s.instance_id.clone();
    let Some(b) = host.browser_mut(s) else { return };
    let Some(project) = b.results.get(index).cloned() else {
        return;
    };
    let pending = match (&b.provider, project) {
        (Provider::Modrinth(_), Project::Modrinth(p)) => {
            PendingInstall::ModrinthLatest { project: p }
        }
        (Provider::CurseForge, Project::CurseForge(h)) => PendingInstall::CurseForgeLatest {
            project_id: h.id,
            name: h.name,
        },
        _ => return,
    };
    install(b, &shared, &id, pending);
}

pub fn press_versions(s: &mut InstanceWin, host: Host, index: usize) {
    let shared = s.shared.clone();
    let id = s.instance_id.clone();
    if let Some(b) = host.browser_mut(s) {
        toggle_versions(b, &shared, &id, index);
    }
}

pub fn press_install_option(s: &mut InstanceWin, host: Host, option: usize) {
    let shared = s.shared.clone();
    let id = s.instance_id.clone();
    let Some(b) = host.browser_mut(s) else { return };
    let Some(pending) = b
        .expanded
        .as_ref()
        .and_then(|e| e.options.get(option))
        .map(|o| o.pending.clone())
    else {
        return;
    };
    install(b, &shared, &id, pending);
}

// -- view ---------------------------------------------------------------------

pub fn view(s: &InstanceWin, p: &Palette, host: Host, b: &Browser) -> El {
    let (name, mc_version, loader, running, curseforge_configured) = {
        let shared = state::lock(&s.shared);
        let inst = shared.instances.get(&s.instance_id).cloned();
        (
            inst.as_ref()
                .map(|i| i.name.clone())
                .unwrap_or_else(|| s.instance_id.clone()),
            inst.as_ref()
                .map(|i| {
                    prism_core::launch::LaunchSettings::for_instance(i, &shared.paths).mc_version
                })
                .unwrap_or_default(),
            inst.as_ref()
                .map(prism_core::instance::loader_of)
                .unwrap_or(Loader::None),
            shared.is_running(&s.instance_id),
            shared.curseforge_configured,
        )
    };
    let provider_label = match b.provider {
        Provider::Modrinth(ResourceType::Mod) => "Modrinth mod browser",
        Provider::Modrinth(ResourceType::ResourcePack) => "Modrinth resource packs",
        Provider::Modrinth(ResourceType::ShaderPack) => "Modrinth shader packs",
        Provider::Modrinth(_) => "Modrinth browser",
        Provider::CurseForge => "CurseForge mod browser",
    };
    let subtitle = format!("{provider_label} · Minecraft {mc_version}");

    let mut header = row()
        .key("browser-header")
        .w_full()
        .px(12.0)
        .py(10.0)
        .gap(10.0)
        .items_center()
        .fill(p.surface_glass)
        .border_sides([0.0, 0.0, 1.0, 0.0], p.border)
        .child(ui::button(
            "browser-back",
            "← Installed",
            p,
            true,
            move |s: &mut InstanceWin| match host {
                Host::Mods => s.mods.browser = None,
                Host::ResourcePacks => s.resource_packs.browser = None,
                Host::ShaderPacks => s.shader_packs.browser = None,
            },
        ))
        .child(
            col()
                .key("browser-header-text")
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(text(name).font(type_::TITLE).color(p.text).truncate())
                .child(
                    text(subtitle)
                        .font(type_::LABEL)
                        .color(p.muted_text)
                        .truncate(),
                ),
        );

    let modrinth_provider = Provider::Modrinth(b.provider.resource_type());
    let mut tabs = row().key("browser-provider-tabs").gap(5.0).items_center();
    tabs = tabs.child(ui::nav_pill(
        "browser-provider-modrinth",
        &crate::icons::PACKAGE,
        "Modrinth",
        matches!(b.provider, Provider::Modrinth(_)),
        p,
        move |s: &mut InstanceWin| select_provider(s, host, modrinth_provider),
    ));
    if matches!(host, Host::Mods) {
        tabs = tabs.child(ui::nav_pill(
            "browser-provider-curseforge",
            &crate::icons::FLAME,
            "CurseForge",
            b.provider == Provider::CurseForge,
            p,
            move |s: &mut InstanceWin| select_provider(s, host, Provider::CurseForge),
        ));
    }
    header = header.child(tabs);

    let mut page = col()
        .key("mod-browser")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .child(header);

    if let Some(message) = b.provider.prerequisite(&loader, curseforge_configured) {
        return page.child(
            ui::elevated_card("browser-prerequisite-card", p)
                .padding(18.0)
                .center()
                .gap(8.0)
                .child(rune::icon(&crate::icons::FLAME, 28.0).color(p.warning))
                .child(text(message).font(type_::BODY).color(p.text).wrap()),
        );
    }

    page = page.child(
        row()
            .key("browser-search-row")
            .w_full()
            .px(12.0)
            .py(10.0)
            .gap(9.0)
            .items_center()
            .child(
                row()
                    .key("browser-search-pill")
                    .grow(1.0)
                    .min_w(0.0)
                    .h(36.0)
                    .px(12.0)
                    .center_y()
                    .gap(8.0)
                    .radius(999.0)
                    .fill(p.base)
                    .border(1.0, p.border)
                    .hover_border(p.accent.alpha(0.48))
                    .child(rune::icon(&crate::icons::SEARCH, 15.0).color(p.muted_text))
                    .child(
                        text_input(&b.query, type_::BODY)
                            .key("browser-query")
                            .single_line()
                            .grow(1.0)
                            .min_w(0.0)
                            .h(25.0)
                            .placeholder("Search mods, packs, authors…", p.muted_text)
                            .on_edit(move |s: &mut InstanceWin| match host.browser_mut(s) {
                                Some(b) => &mut b.query,
                                None => unreachable!("browser closed while editing"),
                            }),
                    ),
            )
            .child(ui::spectral_button(
                "browser-search",
                Some(&crate::icons::SEARCH),
                if b.searching {
                    "Searching…"
                } else {
                    "Search"
                },
                p,
                !b.searching,
                move |s: &mut InstanceWin| press_search(s, host, false),
            )),
    );

    for status in [&b.search_status, &b.install_status] {
        if status.is_empty() {
            continue;
        }
        let tint = if status.starts_with("Installed") {
            p.success
        } else if status.contains("failed") || status.contains("Could not") {
            p.danger
        } else {
            p.accent
        };
        page = page.child(
            row()
                .key(format!("browser-status-{}", status.len()))
                .px(12.0)
                .pb(5.0)
                .child(ui::pill_badge(status.clone(), tint, p)),
        );
    }

    let mut list = col()
        .key("browser-results")
        .gap(10.0)
        .w_full()
        .padding(12.0);
    if b.results.is_empty() && !b.searching {
        list = list.child(
            ui::elevated_card("browser-empty-card", p)
                .w_full()
                .padding(22.0)
                .center()
                .gap(8.0)
                .child(
                    el().key("browser-empty-icon")
                        .size(50.0, 50.0)
                        .center()
                        .radius(16.0)
                        .fill(p.accent_secondary.alpha(0.14))
                        .border(1.0, p.accent_secondary.alpha(0.34))
                        .child(rune::icon(&crate::icons::SPARKLES, 24.0).color(p.accent_secondary)),
                )
                .child(
                    text("Discover something delightful")
                        .font(type_::SECTION)
                        .color(p.text),
                )
                .child(
                    text("Search above, open Versions on a result for a specific release, then Install.")
                        .font(type_::BODY)
                        .color(p.secondary_text)
                        .wrap(),
                ),
        );
    }

    for (index, project) in b.results.iter().enumerate() {
        let (id, title, description, downloads) = project.details();
        let key = project.key();
        let is_installing = b.installing.contains(&key);
        let expanded_here = b.expanded.as_ref().is_some_and(|e| e.project_key == key);
        let tint = provider_tint(b.provider, p);
        let category = project_category(project);

        let mut facts = row()
            .key(format!("browser-project-facts-{index}"))
            .gap(5.0)
            .items_center()
            .child(ui::icon_pill_badge(
                &crate::icons::DOWNLOAD,
                compact_downloads(downloads),
                tint,
                p,
            ));
        if let Some(category) = category {
            facts = facts.child(ui::pill_badge(category, ui::accent_for_tag(category, p), p));
        }

        let mut card = ui::elevated_card(format!("browser-project-{index}"), p)
            .key(format!("browser-project-{index}"))
            .w_full()
            .padding(12.0)
            .radius(12.0)
            .gap(9.0)
            .child(
                row()
                    .key(format!("browser-project-main-{index}"))
                    .w_full()
                    .gap(10.0)
                    .items_center()
                    .child(
                        el().key(format!("browser-project-icon-{index}"))
                            .size(42.0, 42.0)
                            .center()
                            .radius(12.0)
                            .fill(tint.alpha(if p.dark { 0.18 } else { 0.12 }))
                            .border(1.0, tint.alpha(0.38))
                            .child(
                                rune::icon(
                                    if b.provider == Provider::CurseForge {
                                        &crate::icons::FLAME
                                    } else {
                                        &crate::icons::PACKAGE
                                    },
                                    20.0,
                                )
                                .color(tint),
                            ),
                    )
                    .child(
                        col()
                            .key(format!("browser-project-text-{index}"))
                            .grow(1.0)
                            .min_w(0.0)
                            .gap(4.0)
                            .child(
                                row()
                                    .key(format!("browser-project-title-row-{index}"))
                                    .gap(7.0)
                                    .items_center()
                                    .child(
                                        text(title).font(type_::SECTION).color(p.text).truncate(),
                                    )
                                    .child(facts),
                            )
                            .child(
                                text(description)
                                    .font(type_::BODY)
                                    .color(p.secondary_text)
                                    .truncate(),
                            ),
                    )
                    .child(
                        col()
                            .key(format!("browser-project-actions-{index}"))
                            .gap(5.0)
                            .child(ui::spectral_button(
                                format!("install-{id}"),
                                Some(&crate::icons::DOWNLOAD),
                                if is_installing {
                                    "Installing…"
                                } else {
                                    "Install"
                                },
                                p,
                                !running && !is_installing,
                                move |s: &mut InstanceWin| press_install(s, host, index),
                            ))
                            .child(row_button_pub(
                                format!("versions-{id}"),
                                if expanded_here {
                                    "Hide versions"
                                } else {
                                    "Versions"
                                },
                                p,
                                true,
                                move |s: &mut InstanceWin| press_versions(s, host, index),
                            )),
                    ),
            );

        if expanded_here {
            let mut versions_panel = col()
                .key(format!("browser-version-panel-{index}"))
                .w_full()
                .gap(4.0)
                .padding(8.0)
                .fill(p.base.alpha(if p.dark { 0.72 } else { 0.9 }))
                .border(1.0, p.border.alpha(0.75))
                .radius(10.0);
            if let Some(expanded) = &b.expanded {
                if expanded.loading {
                    versions_panel = versions_panel.child(ui::spectral_progress_pill(
                        "Loading compatible versions…",
                        p.accent_secondary,
                        p,
                    ));
                }
                if !expanded.status.is_empty() {
                    versions_panel = versions_panel.child(
                        text(expanded.status.clone())
                            .font(type_::LABEL)
                            .color(p.warning)
                            .padding(4.0),
                    );
                }
                for (option_index, option) in expanded.options.iter().enumerate() {
                    let option_installing = b.installing.contains(&option.key);
                    versions_panel = versions_panel.child(
                        row()
                            .key(format!("browser-version-{index}-{option_index}"))
                            .w_full()
                            .px(8.0)
                            .py(5.0)
                            .gap(8.0)
                            .items_center()
                            .radius(8.0)
                            .hover_fill(p.hover)
                            .child(
                                text(option.label.clone())
                                    .font(type_::BODY)
                                    .color(p.secondary_text)
                                    .grow(1.0)
                                    .min_w(0.0)
                                    .truncate(),
                            )
                            .child(row_button_pub(
                                format!("install-version-{}", option.key),
                                if option_installing {
                                    "Installing…"
                                } else {
                                    "Install"
                                },
                                p,
                                !running && !option_installing,
                                move |s: &mut InstanceWin| {
                                    press_install_option(s, host, option_index)
                                },
                            )),
                    );
                }
            }
            card = card.child(versions_panel);
        }
        list = list.child(card);
    }

    if matches!(b.provider, Provider::Modrinth(_))
        && b.results.len() < b.total_hits as usize
        && !b.searching
    {
        list = list.child(row().key("browser-load-more-row").w_full().center().child(
            ui::spectral_button(
                "browser-load-more",
                Some(&crate::icons::ARROW_DOWN),
                "Load more results",
                p,
                true,
                move |s: &mut InstanceWin| press_search(s, host, true),
            ),
        ));
    }

    page.child(
        list.scroll(ScrollSpec::default())
            .grow(1.0)
            .min_h(0.0)
            .w_full(),
    )
}

fn select_provider(s: &mut InstanceWin, host: Host, provider: Provider) {
    let next = Browser::new(provider);
    match host {
        Host::Mods => s.mods.browser = Some(next),
        Host::ResourcePacks => s.resource_packs.browser = Some(next),
        Host::ShaderPacks => s.shader_packs.browser = Some(next),
    }
}

fn provider_tint(provider: Provider, p: &Palette) -> Color {
    match provider {
        Provider::Modrinth(_) => ui::hex_color("#1bd96a").unwrap_or(p.success),
        Provider::CurseForge => ui::hex_color("#f16436").unwrap_or(p.warning),
    }
}

fn project_category(project: &Project) -> Option<&str> {
    match project {
        Project::Modrinth(project) => project.categories.first().map(String::as_str),
        Project::CurseForge(_) => Some("CurseForge"),
    }
}

fn compact_downloads(downloads: u64) -> String {
    if downloads >= 1_000_000 {
        format!("{:.1}M downloads", downloads as f32 / 1_000_000.0)
    } else if downloads >= 1_000 {
        format!("{:.1}K downloads", downloads as f32 / 1_000.0)
    } else {
        format!("{downloads} downloads")
    }
}

/// Same as `resources::row_button` but with a public key so browser rows can
/// use it (resources' helper is private to that module).
fn row_button_pub<S: 'static>(
    key: impl Into<String>,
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
        .px(10.0)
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
