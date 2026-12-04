//! Application state shared across all windows.
//!
//! In the Rune port every window owns its own view state struct but they all
//! share one `Shared` behind an `Arc<Mutex<..>>`. Background work runs on the
//! core tokio runtime; progress lands in shared `Arc<Mutex<..>>` slots and the
//! registered window wakers wake the UI so `poll` can pick it up.

use crate::i18n::{self, Locale};
use prism_core::horizon::HorizonLauncher;
use prism_core::launch::LaunchSettings;
use prism_core::meta::VersionManifest;
use prism_core::net::CoreRuntime;
use prism_core::sunrise::SunriseLauncher;
use prism_core::{AccountList, InstanceKind, InstanceList, Paths};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

/// Handle to the shared launcher state, cloned into every window state and
/// every background task that needs it.
pub type SharedHandle = Arc<Mutex<Shared>>;

#[derive(Debug, Clone, PartialEq)]
pub enum InstanceRunState {
    Idle,
    Preparing,
    Running,
    Crashed(String),
    Finished,
}

#[derive(Clone)]
pub struct RunningInstance {
    pub log: Arc<Mutex<Vec<String>>>,
    pub state: Arc<Mutex<InstanceRunState>>,
    pub pid: Arc<Mutex<Option<u32>>>,
    pub crash: Arc<Mutex<Option<Arc<prism_core::logs::CrashInfo>>>>,
    pub kill_requested: Arc<std::sync::atomic::AtomicBool>,
}

impl RunningInstance {
    fn new() -> RunningInstance {
        RunningInstance {
            log: Arc::new(Mutex::new(Vec::new())),
            state: Arc::new(Mutex::new(InstanceRunState::Preparing)),
            pid: Arc::new(Mutex::new(None)),
            crash: Arc::new(Mutex::new(None)),
            kill_requested: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        }
    }
}

/// A finished background task's result, drained by windows in `poll`.
/// Keys are arbitrary task-scoped strings chosen by the caller.
pub type TaskSlot<T> = Arc<Mutex<Option<T>>>;

pub fn task_slot<T>() -> TaskSlot<T> {
    Arc::new(Mutex::new(None))
}

pub fn slot_lock<T>(slot: &TaskSlot<T>) -> std::sync::MutexGuard<'_, Option<T>> {
    slot.lock().unwrap_or_else(|p| p.into_inner())
}

pub struct Shared {
    pub paths: Paths,
    pub locale: Locale,
    pub language_override: Option<Locale>,
    pub runtime: Arc<CoreRuntime>,
    pub instances: InstanceList,
    pub accounts: AccountList,
    pub skins: Option<prism_core::skins::SkinLibrary>,
    pub curseforge_configured: bool,
    pub selected: Option<String>,
    pub running: BTreeMap<String, RunningInstance>,
    pub manifest: Option<Arc<VersionManifest>>,
    pub manifest_loading: bool,
    pub news: Vec<prism_core::news::NewsEntry>,
    pub toast: Option<(String, std::time::Instant)>,
    /// Set once the startup update check has been kicked off.
    pub update_check_started: bool,
    /// Wakers of all live windows; background threads call `wake_all` after
    /// writing into shared slots.
    pub wakers: Vec<rune::Waker>,
    /// Revision counter bumped on every mutation windows care about; cheap
    /// dirty-tracking for `poll`.
    pub revision: u64,
}

fn minecraft_version_cache() -> &'static Mutex<HashMap<PathBuf, Option<String>>> {
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, Option<String>>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn loader_label_cache() -> &'static Mutex<HashMap<PathBuf, Option<&'static str>>> {
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, Option<&'static str>>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Remove cached metadata for one instance root after an out-of-band edit.
#[allow(dead_code)]
pub fn invalidate_instance_metadata_cache(root: &Path) {
    minecraft_version_cache()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .remove(root);
    loader_label_cache()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .remove(root);
}

fn clear_instance_metadata_caches() {
    minecraft_version_cache()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .clear();
    loader_label_cache()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .clear();
}

/// The instance's Minecraft component version from mmc-pack.json, cached
/// per instance root so callers can use it in frame-rate code paths.
fn minecraft_version_of(inst: &prism_core::instance::Instance) -> Option<String> {
    let root = &inst.root;
    if let Some(hit) = minecraft_version_cache()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .get(root)
        .cloned()
    {
        return hit;
    }
    let version = std::fs::read_to_string(root.join("mmc-pack.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .and_then(|json| {
            json["components"]
                .as_array()?
                .iter()
                .find(|c| c["uid"].as_str() == Some("net.minecraft"))
                .and_then(|c| c["version"].as_str())
                .map(str::to_owned)
        });
    minecraft_version_cache()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .insert(root.clone(), version.clone());
    version
}

/// The instance's mod-loader label from mmc-pack.json, cached per instance
/// root for frame-rate UI paths. Vanilla and external instances have no label.
#[allow(dead_code)]
fn loader_label_of(inst: &prism_core::instance::Instance) -> Option<&'static str> {
    if inst.is_external() {
        return None;
    }
    let root = &inst.root;
    if let Some(hit) = loader_label_cache()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .get(root)
        .copied()
    {
        return hit;
    }
    let label = match prism_core::instance::loader_of(inst) {
        prism_core::loaders::Loader::Fabric { .. } => Some("Fabric"),
        prism_core::loaders::Loader::NeoForge { .. } => Some("NeoForge"),
        prism_core::loaders::Loader::Forge { .. } => Some("Forge"),
        prism_core::loaders::Loader::Quilt { .. } => Some("Quilt"),
        prism_core::loaders::Loader::None => None,
    };
    loader_label_cache()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .insert(root.clone(), label);
    label
}

impl Shared {
    pub fn new() -> Shared {
        let paths = Paths::new();
        if let Err(e) = paths.ensure() {
            tracing::warn!("failed to create data dirs: {e}");
        }
        let accounts = AccountList::load(&paths.accounts_file());
        let instances = InstanceList::load(&paths).unwrap_or_else(|e| {
            tracing::error!("failed to load instances: {e}");
            InstanceList::default()
        });
        let settings = prism_core::settings::Settings::load(&paths.global_config());
        let language_override = Locale::configured(settings.get(i18n::SETTING));
        Shared {
            locale: language_override.unwrap_or_else(|| Locale::resolve(None)),
            language_override,
            runtime: Arc::new(CoreRuntime::new()),
            curseforge_configured: prism_core::modplatform::flame::FlameApi::is_configured(),
            paths,
            instances,
            accounts,
            skins: None,
            selected: None,
            running: BTreeMap::new(),
            manifest: None,
            manifest_loading: false,
            news: Vec::new(),
            toast: None,
            update_check_started: false,
            wakers: Vec::new(),
            revision: 0,
        }
    }

    pub fn handle(self) -> SharedHandle {
        Arc::new(Mutex::new(self))
    }

    /// Register a window's waker (called from its `AppSpec::setup`).
    pub fn register_waker(&mut self, waker: rune::Waker) {
        self.wakers.push(waker);
    }

    /// Wake every registered window. Wakers are `Arc<dyn Fn()>` clones; dead
    /// windows' wakers are harmless no-ops.
    pub fn wake_all(&self) {
        for waker in &self.wakers {
            waker();
        }
    }

    pub fn touch(&mut self) {
        self.revision += 1;
    }

    // -- background fetches -------------------------------------------------

    /// Kick off the news fetch if not already in flight or done. `done` is a
    /// slot windows can drain; the shared copy is stored when it resolves.
    pub fn start_news_fetch(handle: &SharedHandle) {
        let should_start = {
            let shared = lock(handle);
            shared.news.is_empty()
        };
        if !should_start {
            return;
        }
        let (runtime, h2) = {
            let shared = lock(handle);
            (shared.runtime.clone(), handle.clone())
        };
        runtime.spawn(async move {
            let downloader = h2
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .runtime
                .downloader
                .clone();
            let news = prism_core::news::fetch_news(&downloader).await;
            let mut shared = lock(&h2);
            shared.news = news;
            shared.touch();
            shared.wake_all();
        });
    }

    /// Check the latest GitHub release once per launch and surface a toast
    /// when a newer version exists. The same version is not re-announced
    /// within a day (persisted in the global settings file).
    pub fn start_update_check(handle: &SharedHandle) {
        {
            let mut shared = lock(handle);
            if shared.update_check_started {
                return;
            }
            shared.update_check_started = true;
        }
        let (runtime, paths, handle) = {
            let shared = lock(handle);
            (shared.runtime.clone(), shared.paths.clone(), handle.clone())
        };
        runtime.spawn(async move {
            let downloader = lock(&handle).runtime.downloader.clone();
            let Some(tag) = prism_core::update::latest_release_tag(&downloader).await else {
                return;
            };
            if !prism_core::update::is_newer(&tag, env!("CARGO_PKG_VERSION")) {
                return;
            }
            let config_path = paths.global_config();
            let settings = prism_core::settings::Settings::load(&config_path);
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);
            let snoozed = settings.get("UpdateCheckNotifiedVersion") == Some(tag.as_str())
                && now - settings.get_int("UpdateCheckNotifiedAt", 0) < 24 * 60 * 60;
            if snoozed {
                return;
            }
            {
                let mut shared = lock(&handle);
                if shared.toast.is_none() {
                    shared.toast = Some((
                        format!("Update available: {tag} — update via your package manager"),
                        std::time::Instant::now(),
                    ));
                }
                shared.touch();
                shared.wake_all();
            }
            let mut settings = prism_core::settings::Settings::load(&config_path);
            settings.set("UpdateCheckNotifiedVersion", tag);
            settings.set("UpdateCheckNotifiedAt", now.to_string());
            if let Err(e) = settings.save(&config_path) {
                tracing::warn!("could not persist update-check snooze: {e}");
            }
        });
    }

    pub fn start_manifest_fetch(handle: &SharedHandle) {
        {
            let shared = lock(handle);
            if shared.manifest.is_some() || shared.manifest_loading {
                return;
            }
        }
        lock(handle).manifest_loading = true;
        let (runtime, h2) = {
            let shared = lock(handle);
            (shared.runtime.clone(), handle.clone())
        };
        runtime.spawn(async move {
            let downloader = h2
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .runtime
                .downloader
                .clone();
            let result = prism_core::meta::VersionManifest::fetch(&downloader.client()).await;
            let mut shared = lock(&h2);
            match result {
                Ok(m) => shared.manifest = Some(Arc::new(m)),
                Err(e) => tracing::error!("manifest fetch failed: {e}"),
            }
            shared.manifest_loading = false;
            shared.touch();
            shared.wake_all();
        });
    }

    pub fn reload_instances(&mut self) {
        clear_instance_metadata_caches();
        self.instances = InstanceList::load(&self.paths).unwrap_or_else(|e| {
            tracing::error!("failed to load instances: {e}");
            InstanceList::default()
        });
        self.touch();
    }

    pub fn edit_accounts(&mut self, edit: impl FnOnce(&mut AccountList)) -> Option<String> {
        match AccountList::edit(&self.paths.accounts_file(), edit) {
            Ok((accounts, backup)) => {
                self.accounts = accounts;
                self.touch();
                backup.map(|path| {
                    format!(
                        "The account list could not be read and was reset. Backup: {}",
                        path.display()
                    )
                })
            }
            Err(error) => Some(format!("Could not save accounts: {error}")),
        }
    }

    pub fn selected_instance(&self) -> Option<&prism_core::Instance> {
        self.selected
            .as_deref()
            .and_then(|id| self.instances.get(id))
    }

    /// Cached Minecraft version for a Java instance. External Horizon and
    /// Sunrise instances do not have a Prism Minecraft component version.
    pub fn instance_mc_version(&self, inst: &prism_core::instance::Instance) -> Option<String> {
        if inst.is_external() {
            None
        } else {
            minecraft_version_of(inst)
        }
    }

    /// Cached display label for the instance's mod loader, or `None` for
    /// vanilla Java instances and external Horizon/Sunrise instances.
    #[allow(dead_code)]
    pub fn instance_loader_label(
        &self,
        inst: &prism_core::instance::Instance,
    ) -> Option<&'static str> {
        loader_label_of(inst)
    }

    /// Live launch state for an instance, `Idle` when it is not running.
    pub fn instance_run_state(&self, id: &str) -> InstanceRunState {
        self.run_state(id)
    }

    /// Up to `limit` instance ids ordered by most recent launch. Unlaunched
    /// instances sort below launched ones while preserving list order.
    #[allow(dead_code)]
    pub fn recent_instance_ids(&self, limit: usize) -> Vec<String> {
        let mut instances: Vec<&prism_core::Instance> = self.instances.instances.iter().collect();
        instances.sort_by(|a, b| b.last_launch.cmp(&a.last_launch));
        instances
            .into_iter()
            .take(limit)
            .map(|inst| inst.id.clone())
            .collect()
    }

    /// The instance to emphasize in the UI: the valid selection, otherwise
    /// the most recently launched instance, otherwise the first instance.
    #[allow(dead_code)]
    pub fn featured_instance_id(&self) -> Option<String> {
        if let Some(selected) = self.selected.as_deref() {
            if self.instances.get(selected).is_some() {
                return Some(selected.to_owned());
            }
        }
        self.recent_instance_ids(1).into_iter().next()
    }

    /// `(username, skin_url, is_msa)` for the explicitly active account.
    #[allow(dead_code)]
    pub fn active_account_summary(&self) -> Option<(String, Option<String>, bool)> {
        let active = self.accounts.active.as_deref()?;
        let account = self
            .accounts
            .accounts
            .iter()
            .find(|account| account.id == active)?;
        Some((
            account.player_name.clone(),
            account.skin_url.clone(),
            account.account_type == prism_core::auth::AccountType::Msa,
        ))
    }

    /// Status bar description of the selected instance, mirroring
    /// `MainWindow::getStatusbarDescription()`.
    pub fn status_description(&self) -> String {
        match self.selected_instance() {
            Some(inst) => {
                let played = format_play_time(self.locale, inst.total_time_played);
                let mc = self
                    .instance_mc_version(inst)
                    .map(|v| self.locale.format("Minecraft {0}", &[v.as_str()]))
                    .unwrap_or_else(|| inst.name.clone());
                match self.instance_run_state(&inst.id) {
                    InstanceRunState::Preparing => self.locale.format("{0} • Preparing…", &[&mc]),
                    InstanceRunState::Running => self.locale.format("{0} • Running", &[&mc]),
                    InstanceRunState::Crashed(e) => {
                        self.locale.format("{0} • Crashed: {1}", &[&mc, &e])
                    }
                    InstanceRunState::Finished => self.locale.format("{0} • Finished", &[&mc]),
                    InstanceRunState::Idle if inst.total_time_played > 0 => self
                        .locale
                        .format("{0}, total played for {1}", &[&mc, &played]),
                    InstanceRunState::Idle => mc,
                }
            }
            None => self.locale.text("No instance selected").to_owned(),
        }
    }

    pub fn run_state(&self, id: &str) -> InstanceRunState {
        self.running
            .get(id)
            .map(|r| {
                r.state
                    .lock()
                    .map(|s| s.clone())
                    .unwrap_or(InstanceRunState::Idle)
            })
            .unwrap_or(InstanceRunState::Idle)
    }

    pub fn is_running(&self, id: &str) -> bool {
        matches!(
            self.run_state(id),
            InstanceRunState::Preparing | InstanceRunState::Running
        )
    }

    pub fn any_running(&self) -> bool {
        self.running.values().any(|r| {
            matches!(
                r.state
                    .lock()
                    .map(|s| s.clone())
                    .unwrap_or(InstanceRunState::Idle),
                InstanceRunState::Preparing | InstanceRunState::Running
            )
        })
    }

    pub fn instance_icon_path(&self, inst: &prism_core::Instance) -> Option<PathBuf> {
        let dir = self.paths.icons_dir();
        if inst.icon_key == "default" {
            return None;
        }
        for ext in prism_core::icons::EXTENSIONS {
            let p = dir.join(format!("{}.{ext}", inst.icon_key));
            if p.exists() {
                return Some(p);
            }
        }
        None
    }

    /// Kick off launching the instance. The heavy lifting runs on the core
    /// tokio runtime; progress lands in `running[id]` and wakes the windows.
    pub fn start_launch(handle: &SharedHandle, id: &str) {
        Self::start_launch_profiled(handle, id, None, None);
    }

    pub fn start_launch_with(
        handle: &SharedHandle,
        id: &str,
        quick_play: Option<prism_core::launch::QuickPlayTarget>,
    ) {
        Self::start_launch_profiled(handle, id, quick_play, None);
    }

    pub fn start_launch_profiled(
        handle: &SharedHandle,
        id: &str,
        quick_play: Option<prism_core::launch::QuickPlayTarget>,
        profiler: Option<prism_core::tools::Tool>,
    ) {
        let (inst, running, runtime) = {
            let mut shared = lock(handle);
            if shared.is_running(id) {
                return;
            }
            let Some(inst) = shared.instances.get(id).cloned() else {
                return;
            };
            let running = RunningInstance::new();
            shared.running.insert(id.to_string(), running.clone());
            shared.touch();
            (inst, running, shared.runtime.clone())
        };
        let lock_file = {
            let paths = lock(handle).paths.clone();
            match crate::instance_lock::acquire(&paths, &inst) {
                Ok(lock) => lock,
                Err(error) => {
                    let message = format!("Could not launch: {error}");
                    log_lock(&running.log).push(message.clone());
                    mark_crashed(&running, message, Vec::new());
                    wake(handle);
                    return;
                }
            }
        };

        if let InstanceKind::Horizon { id, home, token } = inst.kind {
            let config = lock(handle).paths.global_config();
            log_lock(&running.log).push(format!("Launching Horizon instance {:?}", inst.name));
            let h2 = handle.clone();
            let inst_id = inst.id.clone();
            runtime.handle().spawn_blocking(move || {
                let settings = prism_core::settings::Settings::load(&config);
                let launcher = HorizonLauncher::from_settings(&settings);
                let mut moved_home = None;
                let result = launcher
                    .play_with(&id, token, |command| {
                        crate::instance_lock::spawn(command, &lock_file)
                    })
                    .map(|(child, current_home)| {
                        if home != current_home {
                            moved_home = Some(current_home);
                        }
                        child
                    });
                if let Some(current_home) = moved_home {
                    let mut shared = lock(&h2);
                    if let Some(instance) = shared.instances.get_mut(&inst_id) {
                        if let InstanceKind::Horizon {
                            token: current_token,
                            ..
                        } = &instance.kind
                        {
                            if *current_token == token {
                                if let Err(error) = instance.save_horizon_home(current_home.clone())
                                {
                                    log_lock(&running.log).push(format!(
                                        "Could not save the moved Horizon game folder: {error}"
                                    ));
                                }
                                shared.touch();
                            }
                        }
                    }
                }
                monitor_launch(h2, running, "Horizon", result, lock_file, None, None);
            });
            wake(handle);
            return;
        }

        if let InstanceKind::Sunrise { id, home, token } = inst.kind {
            let config = lock(handle).paths.global_config();
            log_lock(&running.log).push(format!("Launching Sunrise instance {:?}", inst.name));
            let h2 = handle.clone();
            let inst_id = inst.id.clone();
            runtime.handle().spawn_blocking(move || {
                let settings = prism_core::settings::Settings::load(&config);
                let launcher = SunriseLauncher::from_settings(&settings);
                let mut moved_home = None;
                let result = launcher
                    .play_with(&id, token, |command| {
                        crate::instance_lock::spawn(command, &lock_file)
                    })
                    .map(|(child, current_home)| {
                        if home != current_home {
                            moved_home = Some(current_home);
                        }
                        child
                    });
                if let Some(current_home) = moved_home {
                    let mut shared = lock(&h2);
                    if let Some(instance) = shared.instances.get_mut(&inst_id) {
                        if let InstanceKind::Sunrise {
                            token: current_token,
                            ..
                        } = &instance.kind
                        {
                            if *current_token == token {
                                if let Err(error) = instance.save_sunrise_home(current_home.clone())
                                {
                                    log_lock(&running.log).push(format!(
                                        "Could not save the moved Sunrise game folder: {error}"
                                    ));
                                }
                                shared.touch();
                            }
                        }
                    }
                }
                monitor_launch(h2, running, "Sunrise", result, lock_file, None, None);
            });
            wake(handle);
            return;
        }

        let resolved = {
            let shared = lock(handle);
            let mut settings = LaunchSettings::for_instance(&inst, &shared.paths);
            settings.quick_play = quick_play;
            let tool_settings = prism_core::settings::Settings::load(&shared.paths.global_config());
            let accounts_path = shared.paths.accounts_file();
            let accounts = AccountList::load(&accounts_path);
            let launcher = prism_core::launch::Launcher::new(
                shared.paths.clone(),
                shared.runtime.downloader.clone(),
            );
            prism_core::launch_options::resolve_for_instance(settings, &inst.root, &accounts).map(
                |resolved| {
                    let account_id = resolved.account.account_id().map(str::to_owned);
                    (
                        resolved.settings,
                        tool_settings,
                        accounts_path,
                        account_id,
                        launcher,
                    )
                },
            )
        };
        let log = running.log.clone();
        let (mut settings, tool_settings, accounts_path, account_id, launcher) = match resolved {
            Ok(resolved) => resolved,
            Err(error) => {
                log_lock(&log).push(format!("Fatal: {error}"));
                mark_crashed(&running, error, Vec::new());
                wake(handle);
                return;
            }
        };

        log_lock(&log).push(format!(
            "Launching instance \"{}\" (Minecraft {})",
            inst.name, settings.mc_version
        ));

        if let Some(target) = &settings.quick_play {
            let destination = match target {
                prism_core::launch::QuickPlayTarget::Singleplayer { world } => {
                    format!("world {world:?}")
                }
                _ => format!("server {}", target.address()),
            };
            log_lock(&log).push(format!("Quick Play: joining {destination}"));
        }
        let h2 = handle.clone();
        runtime.spawn(async move {
            let loader = prism_core::instance::loader_of(&inst);
            let profile = match launcher
                .prepare_instance(&mut settings, loader, |message| {
                    log_lock(&log).push(message);
                    wake(&h2);
                })
                .await
            {
                Ok(profile) => profile,
                Err(error) => {
                    let message = error.to_string();
                    log_lock(&log).push(format!("Fatal: {message}"));
                    mark_crashed(&running, message, Vec::new());
                    wake(&h2);
                    return;
                }
            };

            let session = match account_id {
                Some(id) => AccountList::session_for_account(&accounts_path, &id).await,
                None => Ok(None),
            };
            let session = match session {
                Ok(session) => session,
                Err(error) => {
                    log_lock(&log).push(format!("Fatal: {error}"));
                    mark_crashed(&running, error.to_string(), Vec::new());
                    wake(&h2);
                    return;
                }
            };
            // Accounts may have been refreshed for the launch; reload them.
            {
                let mut shared = lock(&h2);
                shared.accounts = AccountList::load(&shared.paths.accounts_file());
                shared.touch();
            }
            wake(&h2);
            let prepared = launcher.build_command(&settings, session.as_ref(), &profile);
            let crash_baseline = prism_core::logs::CrashReportSnapshot::capture(&settings.game_dir);
            let result = prepared.spawn_with(
                Some(Box::new(move |line| {
                    log_lock(&log).push(line);
                })),
                |command| crate::instance_lock::spawn(command, &lock_file),
            );
            if let (Some(profiler), Ok(child)) = (profiler, &result) {
                let log = running.log.clone();
                profiler.attach(&tool_settings, child.id(), move |message| {
                    log_lock(&log).push(message)
                });
            }
            monitor_launch(
                h2,
                running,
                "Minecraft",
                result,
                lock_file,
                Some(prepared),
                Some(crash_baseline),
            );
        });
        wake(handle);
    }

    pub fn kill_instance(&mut self, id: &str) {
        if !self
            .instances
            .get(id)
            .is_some_and(|inst| !inst.is_external())
        {
            return;
        }
        if let Some(running) = self.running.get(id) {
            if let Ok(Some(pid)) = running.pid.lock().map(|p| *p) {
                #[cfg(unix)]
                {
                    running
                        .kill_requested
                        .store(true, std::sync::atomic::Ordering::SeqCst);
                    match std::process::Command::new("kill")
                        .arg(pid.to_string())
                        .status()
                    {
                        Ok(status) if status.success() => {}
                        _ => running
                            .kill_requested
                            .store(false, std::sync::atomic::Ordering::SeqCst),
                    }
                }
            }
        }
    }
}

impl Default for Shared {
    fn default() -> Self {
        Self::new()
    }
}

/// Lock the shared state, recovering from poisoning.
pub fn lock(handle: &SharedHandle) -> std::sync::MutexGuard<'_, Shared> {
    handle.lock().unwrap_or_else(|p| p.into_inner())
}

/// Wake all windows without needing mutable access. Also bumps the
/// revision: window `poll` implementations treat a revision change as
/// "redraw", and every async delivery through a task slot relies on this
/// call for its result to become visible.
pub fn wake(handle: &SharedHandle) {
    let mut shared = lock(handle);
    shared.touch();
    shared.wake_all();
}

fn monitor_launch(
    handle: SharedHandle,
    running: RunningInstance,
    game: &str,
    result: Result<std::process::Child, impl std::fmt::Display>,
    lock_file: std::fs::File,
    prepared: Option<prism_core::launch::PreparedLaunch>,
    crash_baseline: Option<prism_core::logs::CrashReportSnapshot>,
) {
    let mut child = match result {
        Ok(child) => child,
        Err(e) => {
            let message = format!("Could not launch {game}: {e}");
            log_lock(&running.log).push(message.clone());
            mark_crashed(&running, message, Vec::new());
            wake(&handle);
            return;
        }
    };
    *pid_lock(&running.pid) = Some(child.id());
    state_lock(&running.state, |state| *state = InstanceRunState::Running);
    log_lock(&running.log).push(format!("{game} process ID: {}", child.id()));
    wake(&handle);

    if let Some(pipe) = child.stdout.take() {
        read_output(pipe, running.log.clone(), handle.clone());
    }
    if let Some(pipe) = child.stderr.take() {
        read_output(pipe, running.log.clone(), handle.clone());
    }
    std::thread::spawn(move || {
        let _lock = lock_file;
        let scan_root = prepared
            .as_ref()
            .map(|prepared| prepared.working_dir.clone());
        let status = child.wait();
        *pid_lock(&running.pid) = None;
        let mut crash_reports = Vec::new();
        if let (Some(baseline), Some(root)) = (crash_baseline, scan_root) {
            match baseline.new_reports(&root) {
                Ok(reports) => crash_reports = reports,
                Err(error) => {
                    log_lock(&running.log).push(format!("Could not inspect crash reports: {error}"))
                }
            }
        }
        if let Some(prepared) = prepared {
            let log = running.log.clone();
            if let Err(error) =
                prepared.run_post_exit_with_output(Box::new(move |line| log_lock(&log).push(line)))
            {
                let message = error.to_string();
                log_lock(&running.log).push(format!("Post-exit command failed: {message}"));
                mark_crashed(&running, message, crash_reports);
                wake(&handle);
                return;
            }
        }
        let killed = running
            .kill_requested
            .load(std::sync::atomic::Ordering::SeqCst);
        match status {
            Ok(code) if killed => {
                log_lock(&running.log).push(format!("Game process stopped by user ({code})"));
                state_lock(&running.state, |state| *state = InstanceRunState::Finished);
            }
            Ok(code) => {
                if let Some(reason) = prism_core::launch::crash_reason(
                    code.success(),
                    &code.to_string(),
                    crash_reports.len(),
                    false,
                ) {
                    log_lock(&running.log).push(format!("Game crashed: {reason}"));
                    mark_crashed(&running, reason, crash_reports);
                } else {
                    log_lock(&running.log).push("Game exited normally".to_string());
                    state_lock(&running.state, |state| *state = InstanceRunState::Finished);
                }
            }
            Err(e) => {
                let message = format!("Process error: {e}");
                log_lock(&running.log).push(message.clone());
                mark_crashed(&running, message, crash_reports);
            }
        }
        wake(&handle);
    });
}

fn read_output(
    pipe: impl std::io::Read + Send + 'static,
    log: Arc<Mutex<Vec<String>>>,
    handle: SharedHandle,
) {
    use std::io::BufRead;
    std::thread::spawn(move || {
        let mut since_wake = 0u32;
        for line in std::io::BufReader::new(pipe).lines().map_while(Result::ok) {
            log_lock(&log).push(line);
            // Wake at most every 32 lines to avoid hammering the event loop
            // during a download burst; `poll` re-arms while anything runs.
            since_wake += 1;
            if since_wake >= 32 {
                wake(&handle);
                since_wake = 0;
            }
        }
        wake(&handle);
    });
}

pub fn format_play_time(locale: Locale, seconds: u64) -> String {
    let hours = seconds / 3600;
    let minutes = (seconds % 3600) / 60;
    if hours > 0 {
        locale.format("{0}h {1}m", &[&hours.to_string(), &minutes.to_string()])
    } else {
        locale.format("{0}m", &[&minutes.to_string()])
    }
}

/// Compact total-playtime label for instance metadata displays.
#[allow(dead_code)]
pub fn format_playtime(secs: u64) -> String {
    if secs == 0 {
        return "Not played yet".to_string();
    }
    if secs < 60 {
        return "< 1m".to_string();
    }
    let hours = secs / 3600;
    let minutes = (secs % 3600) / 60;
    if hours == 0 {
        format!("{minutes}m")
    } else if minutes == 0 {
        format!("{hours}h")
    } else {
        format!("{hours}h {minutes}m")
    }
}

/// Relative last-played label for a Unix timestamp in seconds.
#[allow(dead_code)]
pub fn format_last_played(unix_secs: u64) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    format_last_played_at(unix_secs, now)
}

#[allow(dead_code)]
fn format_last_played_at(unix_secs: u64, now: u64) -> String {
    if unix_secs == 0 {
        return "Never played".to_string();
    }
    const MINUTE: u64 = 60;
    const HOUR: u64 = 60 * MINUTE;
    const DAY: u64 = 24 * HOUR;
    const WEEK: u64 = 7 * DAY;
    const MONTH: u64 = 30 * DAY;
    const YEAR: u64 = 365 * DAY;

    let elapsed = now.saturating_sub(unix_secs);
    if elapsed < MINUTE {
        "Just now".to_string()
    } else if elapsed < HOUR {
        format!("{}m ago", elapsed / MINUTE)
    } else if elapsed < DAY {
        format!("{}h ago", elapsed / HOUR)
    } else if elapsed < 2 * DAY {
        "Yesterday".to_string()
    } else if elapsed < WEEK {
        format!("{}d ago", elapsed / DAY)
    } else if elapsed < MONTH {
        format!("{}w ago", elapsed / WEEK)
    } else if elapsed < YEAR {
        format!("{}mo ago", (elapsed / MONTH).max(1))
    } else {
        format!("{}y ago", (elapsed / YEAR).max(1))
    }
}

pub fn log_lock(log: &Arc<Mutex<Vec<String>>>) -> std::sync::MutexGuard<'_, Vec<String>> {
    log.lock().unwrap_or_else(|p| p.into_inner())
}

fn mark_crashed(
    running: &RunningInstance,
    reason: String,
    reports: Vec<prism_core::logs::CrashReport>,
) {
    *running.crash.lock().unwrap_or_else(|p| p.into_inner()) =
        Some(Arc::new(prism_core::logs::CrashInfo {
            reason: reason.clone(),
            reports,
        }));
    state_lock(&running.state, |state| {
        *state = InstanceRunState::Crashed(reason)
    });
}

fn state_lock(state: &Arc<Mutex<InstanceRunState>>, f: impl FnOnce(&mut InstanceRunState)) {
    let mut guard = state.lock().unwrap_or_else(|p| p.into_inner());
    f(&mut guard);
}

fn pid_lock(pid: &Arc<Mutex<Option<u32>>>) -> std::sync::MutexGuard<'_, Option<u32>> {
    pid.lock().unwrap_or_else(|p| p.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;
    use prism_core::auth::{AccountType, MinecraftAccount};
    use prism_core::{Instance, InstanceGroups};

    fn instance(id: &str, last_launch: u64) -> Instance {
        Instance {
            id: id.to_string(),
            kind: InstanceKind::Java,
            root: PathBuf::from("test-instances").join(id),
            name: id.to_string(),
            icon_key: "default".to_string(),
            notes: String::new(),
            total_time_played: 0,
            last_launch,
            group: None,
        }
    }

    fn shared_with_instances(instances: Vec<Instance>) -> Shared {
        Shared {
            paths: Paths {
                root: PathBuf::new(),
            },
            locale: Locale::English,
            language_override: None,
            runtime: Arc::new(CoreRuntime::new()),
            instances: InstanceList {
                instances,
                groups: InstanceGroups::default(),
            },
            accounts: AccountList::default(),
            skins: None,
            curseforge_configured: false,
            selected: None,
            running: BTreeMap::new(),
            manifest: None,
            manifest_loading: false,
            news: Vec::new(),
            toast: None,
            update_check_started: false,
            wakers: Vec::new(),
            revision: 0,
        }
    }

    fn unique_temp_dir(name: &str) -> PathBuf {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!(
            "prism-ui-state-{name}-{}-{stamp}",
            std::process::id()
        ))
    }

    fn write_pack(root: &Path, mc_version: &str, loader_uid: &str, loader_version: &str) {
        let pack = serde_json::json!({
            "components": [
                { "uid": "net.minecraft", "version": mc_version },
                { "uid": loader_uid, "version": loader_version }
            ],
            "formatVersion": 1
        });
        std::fs::write(
            root.join("mmc-pack.json"),
            serde_json::to_string_pretty(&pack).unwrap(),
        )
        .unwrap();
    }

    #[test]
    fn formats_compact_playtime() {
        assert_eq!(format_playtime(0), "Not played yet");
        assert_eq!(format_playtime(1), "< 1m");
        assert_eq!(format_playtime(59), "< 1m");
        assert_eq!(format_playtime(60), "1m");
        assert_eq!(format_playtime(3599), "59m");
        assert_eq!(format_playtime(3600), "1h");
        assert_eq!(format_playtime(3660), "1h 1m");
        assert_eq!(format_playtime(7320), "2h 2m");
    }

    #[test]
    fn formats_relative_last_played_labels() {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        assert_eq!(format_last_played(0), "Never played");
        assert_eq!(format_last_played(now), "Just now");
        assert_eq!(format_last_played(now - 12 * 60 - 30), "12m ago");
        assert_eq!(format_last_played(now - 3 * 3600 - 30), "3h ago");
        assert_eq!(format_last_played(now - 24 * 3600 - 30 * 60), "Yesterday");
        assert_eq!(format_last_played(now - 5 * 86_400 - 30 * 60), "5d ago");
        assert_eq!(format_last_played(now - 21 * 86_400 - 3600), "3w ago");
        assert_eq!(format_last_played(now - 60 * 86_400 - 3600), "2mo ago");
    }

    #[test]
    fn recent_instances_sort_by_launch_and_fall_back_to_list_order() {
        let shared = shared_with_instances(vec![
            instance("alpha", 100),
            instance("beta", 300),
            instance("gamma", 0),
            instance("delta", 200),
        ]);
        assert_eq!(
            shared.recent_instance_ids(3),
            vec!["beta".to_string(), "delta".to_string(), "alpha".to_string()]
        );
        assert_eq!(
            shared.recent_instance_ids(10),
            vec![
                "beta".to_string(),
                "delta".to_string(),
                "alpha".to_string(),
                "gamma".to_string()
            ]
        );

        let unlaunched = shared_with_instances(vec![instance("first", 0), instance("second", 0)]);
        assert_eq!(
            unlaunched.recent_instance_ids(10),
            vec!["first".to_string(), "second".to_string()]
        );
        assert!(unlaunched.recent_instance_ids(0).is_empty());
    }

    #[test]
    fn featured_instance_prefers_valid_selection_then_recent_then_first() {
        let mut shared = shared_with_instances(vec![
            instance("alpha", 100),
            instance("beta", 300),
            instance("gamma", 0),
        ]);
        assert_eq!(shared.featured_instance_id().as_deref(), Some("beta"));

        shared.selected = Some("alpha".to_string());
        assert_eq!(shared.featured_instance_id().as_deref(), Some("alpha"));

        shared.selected = Some("missing".to_string());
        assert_eq!(shared.featured_instance_id().as_deref(), Some("beta"));

        let unlaunched = shared_with_instances(vec![instance("first", 0), instance("second", 0)]);
        assert_eq!(unlaunched.featured_instance_id().as_deref(), Some("first"));
        assert_eq!(
            shared_with_instances(Vec::new()).featured_instance_id(),
            None
        );
    }

    #[test]
    fn instance_run_state_defaults_to_idle_and_reads_live_state() {
        let mut shared = shared_with_instances(vec![instance("one", 0)]);
        assert_eq!(shared.instance_run_state("one"), InstanceRunState::Idle);
        let running = RunningInstance::new();
        shared.running.insert("one".to_string(), running.clone());
        assert_eq!(
            shared.instance_run_state("one"),
            InstanceRunState::Preparing
        );
        state_lock(&running.state, |state| *state = InstanceRunState::Running);
        assert_eq!(shared.instance_run_state("one"), InstanceRunState::Running);
    }

    #[test]
    fn active_account_summary_uses_the_selected_account() {
        let msa = MinecraftAccount {
            id: "msa-id".to_string(),
            account_type: AccountType::Msa,
            player_name: "Alex".to_string(),
            profile_id: "profile-id".to_string(),
            access_token: "token".to_string(),
            refresh_token: None,
            expires_at: 0,
            skin_url: Some("https://example.invalid/skin.png".to_string()),
        };
        let mut shared = shared_with_instances(Vec::new());
        assert_eq!(shared.active_account_summary(), None);
        shared.accounts.accounts.push(msa);
        shared.accounts.active = Some("msa-id".to_string());
        assert_eq!(
            shared.active_account_summary(),
            Some((
                "Alex".to_string(),
                Some("https://example.invalid/skin.png".to_string()),
                true
            ))
        );
    }

    #[test]
    fn instance_metadata_is_cached_and_invalidated_on_reload() {
        let data_root = unique_temp_dir("metadata");
        let instance_root = data_root.join("instances").join("one");
        let mut inst = instance("one", 0);
        inst.root = instance_root.clone();
        inst.save().unwrap();
        write_pack(
            &instance_root,
            "1.20.1",
            "net.fabricmc.fabric-loader",
            "0.15.0",
        );

        let mut shared = shared_with_instances(Vec::new());
        shared.paths = Paths {
            root: data_root.clone(),
        };
        assert_eq!(shared.instance_mc_version(&inst).as_deref(), Some("1.20.1"));
        assert_eq!(shared.instance_loader_label(&inst), Some("Fabric"));

        write_pack(
            &instance_root,
            "1.20.2",
            "org.quiltmc.quilt-loader",
            "0.24.0",
        );
        assert_eq!(shared.instance_mc_version(&inst).as_deref(), Some("1.20.1"));
        assert_eq!(shared.instance_loader_label(&inst), Some("Fabric"));

        invalidate_instance_metadata_cache(&instance_root);
        assert_eq!(shared.instance_mc_version(&inst).as_deref(), Some("1.20.2"));
        assert_eq!(shared.instance_loader_label(&inst), Some("Quilt"));

        write_pack(&instance_root, "1.20.3", "net.minecraftforge", "47.0.0");
        shared.reload_instances();
        let reloaded = shared.instances.get("one").unwrap();
        assert_eq!(
            shared.instance_mc_version(reloaded).as_deref(),
            Some("1.20.3")
        );
        assert_eq!(shared.instance_loader_label(reloaded), Some("Forge"));

        let mut external = reloaded.clone();
        external.kind = InstanceKind::Horizon {
            id: "horizon-id".to_string(),
            home: instance_root.clone(),
            token: None,
        };
        assert_eq!(shared.instance_mc_version(&external), None);
        assert_eq!(shared.instance_loader_label(&external), None);

        std::fs::remove_dir_all(data_root).unwrap();
    }
}
