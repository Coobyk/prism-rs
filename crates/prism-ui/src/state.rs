//! Application state shared across all windows.
//!
//! In the Rune port every window owns its own view state struct but they all
//! share one `Shared` behind an `Arc<Mutex<..>>`. Background work runs on the
//! core tokio runtime; progress lands in shared `Arc<Mutex<..>>` slots and the
//! registered window wakers wake the UI so `poll` can pick it up.

use crate::i18n::{self, Locale};
use prism_core::horizon::HorizonLauncher;
use prism_core::sunrise::SunriseLauncher;
use prism_core::launch::LaunchSettings;
use prism_core::meta::VersionManifest;
use prism_core::net::CoreRuntime;
use prism_core::{AccountList, InstanceKind, InstanceList, Paths};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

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


/// The instance's Minecraft component version from mmc-pack.json, cached
/// per instance root so callers can use it in frame-rate code paths.
fn minecraft_version_of(inst: &prism_core::instance::Instance) -> Option<String> {
    static CACHE: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<std::path::PathBuf, Option<String>>>> =
        std::sync::OnceLock::new();
    let cache = CACHE.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()));
    let root = inst.root.clone();
    if let Some(hit) = cache.lock().ok().and_then(|c| c.get(&root).cloned()) {
        return hit;
    }
    let text = std::fs::read_to_string(root.join("mmc-pack.json")).ok()?;
    let json: serde_json::Value = serde_json::from_str(&text).ok()?;
    let version = json["components"]
        .as_array()?
        .iter()
        .find(|c| c["uid"].as_str() == Some("net.minecraft"))
        .and_then(|c| c["version"].as_str())
        .map(str::to_owned);
    if let Ok(mut c) = cache.lock() {
        c.insert(root, version.clone());
    }
    version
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
            let downloader = h2.lock().unwrap_or_else(|p| p.into_inner()).runtime.downloader.clone();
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
            let downloader = h2.lock().unwrap_or_else(|p| p.into_inner()).runtime.downloader.clone();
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
                backup.map(|path| format!("The account list could not be read and was reset. Backup: {}", path.display()))
            }
            Err(error) => Some(format!("Could not save accounts: {error}")),
        }
    }

    pub fn selected_instance(&self) -> Option<&prism_core::Instance> {
        self.selected.as_deref().and_then(|id| self.instances.get(id))
    }

    /// Status bar description of the selected instance, mirroring
    /// `MainWindow::getStatusbarDescription()`.
    pub fn status_description(&self) -> String {
        match self.selected_instance() {
            Some(inst) => {
                let played = format_play_time(self.locale, inst.total_time_played);
                let mc = minecraft_version_of(inst)
                    .map(|v| self.locale.format("Minecraft {0}", &[v.as_str()]))
                    .unwrap_or_else(|| inst.name.clone());
                match self.run_state(&inst.id) {
                    InstanceRunState::Preparing => self.locale.format("{0} • Preparing…", &[&mc]),
                    InstanceRunState::Running => self.locale.format("{0} • Running", &[&mc]),
                    InstanceRunState::Crashed(e) => self.locale.format("{0} • Crashed: {1}", &[&mc, &e]),
                    InstanceRunState::Finished => self.locale.format("{0} • Finished", &[&mc]),
                    InstanceRunState::Idle if inst.total_time_played > 0 => {
                        self.locale.format("{0}, total played for {1}", &[&mc, &played])
                    }
                    InstanceRunState::Idle => mc,
                }
            }
            None => self.locale.text("No instance selected").to_owned(),
        }
    }

    pub fn run_state(&self, id: &str) -> InstanceRunState {
        self.running
            .get(id)
            .map(|r| r.state.lock().map(|s| s.clone()).unwrap_or(InstanceRunState::Idle))
            .unwrap_or(InstanceRunState::Idle)
    }

    pub fn is_running(&self, id: &str) -> bool {
        matches!(self.run_state(id), InstanceRunState::Preparing | InstanceRunState::Running)
    }

    pub fn any_running(&self) -> bool {
        self.running.values().any(|r| {
            matches!(
                r.state.lock().map(|s| s.clone()).unwrap_or(InstanceRunState::Idle),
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

    pub fn start_launch_with(handle: &SharedHandle, id: &str, quick_play: Option<prism_core::launch::QuickPlayTarget>) {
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
                let result = launcher.play_with(&id, token, |command| crate::instance_lock::spawn(command, &lock_file)).map(|(child, current_home)| {
                    if home != current_home {
                        moved_home = Some(current_home);
                    }
                    child
                });
                if let Some(current_home) = moved_home {
                    let mut shared = lock(&h2);
                    if let Some(instance) = shared.instances.get_mut(&inst_id) {
                        if let InstanceKind::Horizon { token: current_token, .. } = &instance.kind {
                            if *current_token == token {
                                if let Err(error) = instance.save_horizon_home(current_home.clone()) {
                                    log_lock(&running.log).push(format!("Could not save the moved Horizon game folder: {error}"));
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
                let result = launcher.play_with(&id, token, |command| crate::instance_lock::spawn(command, &lock_file)).map(|(child, current_home)| {
                    if home != current_home {
                        moved_home = Some(current_home);
                    }
                    child
                });
                if let Some(current_home) = moved_home {
                    let mut shared = lock(&h2);
                    if let Some(instance) = shared.instances.get_mut(&inst_id) {
                        if let InstanceKind::Sunrise { token: current_token, .. } = &instance.kind {
                            if *current_token == token {
                                if let Err(error) = instance.save_sunrise_home(current_home.clone()) {
                                    log_lock(&running.log).push(format!("Could not save the moved Sunrise game folder: {error}"));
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
            let launcher = prism_core::launch::Launcher::new(shared.paths.clone(), shared.runtime.downloader.clone());
            prism_core::launch_options::resolve_for_instance(settings, &inst.root, &accounts)
                .map(|resolved| {
                    let account_id = resolved.account.account_id().map(str::to_owned);
                    (resolved.settings, tool_settings, accounts_path, account_id, launcher)
                })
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
            let profile = match launcher.prepare_instance(&mut settings, loader, |message| {
                log_lock(&log).push(message);
                wake(&h2);
            }).await {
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
            monitor_launch(h2, running, "Minecraft", result, lock_file, Some(prepared), Some(crash_baseline));
        });
        wake(handle);
    }

    pub fn kill_instance(&mut self, id: &str) {
        if !self.instances.get(id).is_some_and(|inst| !inst.is_external()) {
            return;
        }
        if let Some(running) = self.running.get(id) {
            if let Ok(Some(pid)) = running.pid.lock().map(|p| *p) {
                #[cfg(unix)]
                {
                    running.kill_requested.store(true, std::sync::atomic::Ordering::SeqCst);
                    match std::process::Command::new("kill")
                        .arg(pid.to_string())
                        .status()
                    {
                        Ok(status) if status.success() => {}
                        _ => running.kill_requested.store(false, std::sync::atomic::Ordering::SeqCst),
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
        let scan_root = prepared.as_ref().map(|prepared| prepared.working_dir.clone());
        let status = child.wait();
        *pid_lock(&running.pid) = None;
        let mut crash_reports = Vec::new();
        if let (Some(baseline), Some(root)) = (crash_baseline, scan_root) {
            match baseline.new_reports(&root) {
                Ok(reports) => crash_reports = reports,
                Err(error) => log_lock(&running.log).push(format!(
                    "Could not inspect crash reports: {error}"
                )),
            }
        }
        if let Some(prepared) = prepared {
            let log = running.log.clone();
            if let Err(error) = prepared.run_post_exit_with_output(Box::new(move |line| log_lock(&log).push(line)))
            {
                let message = error.to_string();
                log_lock(&running.log).push(format!("Post-exit command failed: {message}"));
                mark_crashed(&running, message, crash_reports);
                wake(&handle);
                return;
            }
        }
        let killed = running.kill_requested.load(std::sync::atomic::Ordering::SeqCst);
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
    state_lock(&running.state, |state| *state = InstanceRunState::Crashed(reason));
}

fn state_lock(state: &Arc<Mutex<InstanceRunState>>, f: impl FnOnce(&mut InstanceRunState)) {
    let mut guard = state.lock().unwrap_or_else(|p| p.into_inner());
    f(&mut guard);
}

fn pid_lock(pid: &Arc<Mutex<Option<u32>>>) -> std::sync::MutexGuard<'_, Option<u32>> {
    pid.lock().unwrap_or_else(|p| p.into_inner())
}
