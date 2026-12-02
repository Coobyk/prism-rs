//! Skins manager window: local skin library, Mojang skin/cape upload and
//! per-account apply flow. Ported from `legacy/skins_dialog.rs`.
//!
//! Opened per account via [`open_for`] (the accounts window's "Manage Skins"
//! button) or [`open`] for the active Microsoft account. Window key is
//! `skins-<account id>` so each account gets its own window.

mod previews;

use crate::state::{self, SharedHandle, TaskSlot};
use crate::ui::{self, Palette};
use prism_core::auth::AccountType;
use prism_core::skins::{
    MinecraftProfile, Skin, SkinClient, SkinError, SkinLibrary, SkinModel,
};
use prism_core::AccountList;
use rune::tok::type_;
use rune::{
    col, el, row, text, text_input, AppSpec, Color, Cx, El, FileDialogOptions, Image,
    ImageCache, Pixels, ScrollSpec, TextEdit, TextStyle, Tx, Waker,
};
use std::collections::HashMap;
use std::path::PathBuf;

struct Preview {
    texture: image::RgbaImage,
    classic: Image,
    slim: Image,
}

struct Download {
    name: String,
    bytes: Vec<u8>,
    model: SkinModel,
    url: Option<String>,
}

/// Result of the profile fetch plus the side downloads it triggered.
struct ProfileLoad {
    profile: MinecraftProfile,
    download: Option<Result<Download, String>>,
    capes: Vec<(String, image::RgbaImage)>,
}

pub struct SkinsWin {
    pub shared: SharedHandle,
    pub account_id: String,
    pub cache: Option<ImageCache>,
    pub last_revision: u64,
    pub busy: bool,
    pub error: Option<String>,
    pub notice: Option<String>,
    pub confirm_delete: bool,
    source: TextEdit,
    name: TextEdit,
    profile: Option<MinecraftProfile>,
    selected: Option<String>,
    previews: HashMap<String, Preview>,
    cape_previews: HashMap<String, Image>,
    cape_textures: HashMap<String, image::RgbaImage>,
    large_previews: HashMap<(String, bool, String), Image>,
    no_cape_preview: Pixels,
    previews_dirty: bool,
    close_after_apply: bool,
    apply_name: String,
    load_slot: Option<TaskSlot<Result<ProfileLoad, String>>>,
    remote_slot: Option<TaskSlot<Result<Download, String>>>,
    apply_slot: Option<TaskSlot<Result<MinecraftProfile, String>>>,
}

impl SkinsWin {
    fn new(shared: SharedHandle, account_id: String) -> SkinsWin {
        let library_error = {
            let mut shared = state::lock(&shared);
            if shared.skins.is_none() {
                let paths = shared.paths.clone();
                match SkinLibrary::load(&paths) {
                    Ok(library) => {
                        shared.skins = Some(library);
                        shared.touch();
                        None
                    }
                    Err(e) => Some(skin_error(e)),
                }
            } else {
                None
            }
        };
        let mut no_cape = Pixels::new();
        no_cape.set(20, 32, previews::no_cape_icon().into_raw());
        let mut this = SkinsWin {
            shared,
            account_id,
            cache: None,
            last_revision: 0,
            busy: false,
            error: library_error,
            notice: None,
            confirm_delete: false,
            source: TextEdit::new(""),
            name: TextEdit::new(""),
            profile: None,
            selected: None,
            previews: HashMap::new(),
            cape_previews: HashMap::new(),
            cape_textures: HashMap::new(),
            large_previews: HashMap::new(),
            no_cape_preview: no_cape,
            previews_dirty: true,
            close_after_apply: false,
            apply_name: String::new(),
            load_slot: None,
            remote_slot: None,
            apply_slot: None,
        };
        if this.error.is_none() {
            this.load_profile();
        }
        this
    }

    fn setup(s: &mut SkinsWin, waker: Waker) {
        s.cache = Some(ImageCache::new(waker.clone()));
        state::lock(&s.shared).register_waker(waker);
    }

    fn poll(s: &mut SkinsWin, _clock: f64, tx: &mut Tx) -> bool {
        let mut changed = false;
        let revision = state::lock(&s.shared).revision;
        if revision != s.last_revision {
            s.last_revision = revision;
            s.previews_dirty = true;
            changed = true;
        }
        if s.busy || s.load_slot.is_some() || s.remote_slot.is_some() || s.apply_slot.is_some() {
            tx.wake_after(std::time::Duration::from_millis(250));
        }
        if let Some(slot) = s.load_slot.clone() {
            if let Some(result) = state::slot_lock(&slot).take() {
                s.load_slot = None;
                s.finish_load_profile(result);
                changed = true;
            }
        }
        if let Some(slot) = s.remote_slot.clone() {
            if let Some(result) = state::slot_lock(&slot).take() {
                s.remote_slot = None;
                s.finish_remote_import(result);
                changed = true;
            }
        }
        if let Some(slot) = s.apply_slot.clone() {
            if let Some(result) = state::slot_lock(&slot).take() {
                s.apply_slot = None;
                s.finish_apply(result, tx);
                changed = true;
            }
        }
        if s.previews_dirty && s.cache.is_some() {
            s.previews_dirty = false;
            s.cache_missing();
            changed = true;
        }
        changed
    }

    // -- shared state helpers -------------------------------------------------

    fn account_exists(&self) -> bool {
        state::lock(&self.shared)
            .accounts
            .accounts
            .iter()
            .any(|a| a.id == self.account_id && a.account_type == AccountType::Msa)
    }

    /// Mirrors the legacy `ready()`: refuses to act while busy or once the
    /// Microsoft account is gone, clearing stale status otherwise.
    fn ready(&mut self) -> bool {
        if self.busy {
            return false;
        }
        if !self.account_exists() {
            self.error = Some("This Microsoft account has been removed. Close this window.".into());
            return false;
        }
        self.error = None;
        self.notice = None;
        true
    }

    /// Whether the window accepts input right now (not busy, account present,
    /// library loaded).
    fn interactive(&self) -> bool {
        !self.busy && self.account_exists() && state::lock(&self.shared).skins.is_some()
    }

    fn skins(&self) -> Vec<Skin> {
        state::lock(&self.shared)
            .skins
            .as_ref()
            .map(|l| l.list().to_vec())
            .unwrap_or_default()
    }

    fn selected_skin(&self) -> Option<Skin> {
        self.skins()
            .into_iter()
            .find(|s| Some(&s.name) == self.selected.as_ref())
    }

    fn edit_library<T>(
        &mut self,
        edit: impl FnOnce(&mut SkinLibrary) -> Result<T, SkinError>,
    ) -> Option<T> {
        let result = {
            let mut shared = state::lock(&self.shared);
            let result = shared.skins.as_mut().map(edit);
            shared.touch();
            result
        };
        match result {
            Some(Ok(value)) => {
                self.previews_dirty = true;
                Some(value)
            }
            Some(Err(e)) => {
                self.error = Some(skin_error(e));
                None
            }
            None => {
                self.error = Some("Skin library is unavailable".into());
                None
            }
        }
    }

    fn refresh_accounts(&mut self) {
        let mut shared = state::lock(&self.shared);
        shared.accounts = AccountList::load(&shared.paths.accounts_file());
        shared.touch();
    }

    fn select(&mut self, name: String) {
        self.selected = Some(name.clone());
        self.name.replace_text(name);
        self.confirm_delete = false;
    }

    // -- previews ---------------------------------------------------------------

    fn image(&self, skin: &Skin, thumbnail: bool) -> Option<&Image> {
        if !thumbnail {
            return self.large_previews.get(&(
                skin.name.clone(),
                skin.model == SkinModel::Slim,
                skin.cape_id.clone(),
            ));
        }
        self.previews.get(&skin.name).map(|p| match skin.model {
            SkinModel::Classic => &p.classic,
            SkinModel::Slim => &p.slim,
        })
    }

    fn cache_missing(&mut self) {
        if self.cache.is_none() {
            return;
        }
        let entries: Vec<(Skin, Option<PathBuf>)> = {
            let shared = state::lock(&self.shared);
            match &shared.skins {
                Some(library) => library
                    .list()
                    .iter()
                    .map(|s| (s.clone(), library.path(&s.name).ok()))
                    .collect(),
                None => Vec::new(),
            }
        };
        self.previews
            .retain(|name, _| entries.iter().any(|(s, _)| &s.name == name));
        self.large_previews
            .retain(|(name, _, _), _| entries.iter().any(|(s, _)| &s.name == name));
        for (skin, path) in &entries {
            if self.previews.contains_key(&skin.name) {
                continue;
            }
            let texture = path
                .as_ref()
                .and_then(|p| image::open(p).ok())
                .map(|i| i.into_rgba8());
            if let Some(texture) =
                texture.filter(|t| t.width() == 64 && [32, 64].contains(&t.height()))
            {
                let Some(cache) = &self.cache else { return };
                self.previews.insert(
                    skin.name.clone(),
                    Preview {
                        classic: cache.rgba(
                            32,
                            64,
                            previews::thumb(&texture, SkinModel::Classic, 2).into_raw(),
                        ),
                        slim: cache.rgba(
                            32,
                            64,
                            previews::thumb(&texture, SkinModel::Slim, 2).into_raw(),
                        ),
                        texture,
                    },
                );
            }
        }
        for (skin, _) in &entries {
            let key = (
                skin.name.clone(),
                skin.model == SkinModel::Slim,
                skin.cape_id.clone(),
            );
            if self.large_previews.contains_key(&key) {
                continue;
            }
            let Some(preview) = self.previews.get(&skin.name) else {
                continue;
            };
            let cape = self
                .profile
                .as_ref()
                .and_then(|p| p.capes.iter().find(|c| c.id == skin.cape_id))
                .and_then(|c| self.cape_textures.get(&c.url));
            let pixels = previews::paired_preview(&preview.texture, skin.model, cape);
            let Some(cache) = &self.cache else { return };
            self.large_previews
                .insert(key, cache.rgba(288, 256, pixels.into_raw()));
        }
    }

    // -- async work -------------------------------------------------------------

    fn load_profile(&mut self) {
        if !self.ready() {
            return;
        }
        self.busy = true;
        let (path, id, urls, cached_capes) = {
            let shared = state::lock(&self.shared);
            let urls: Vec<String> = shared
                .skins
                .as_ref()
                .map(|l| l.list().iter().filter_map(|s| s.url.clone()).collect())
                .unwrap_or_default();
            (
                shared.paths.accounts_file(),
                self.account_id.clone(),
                urls,
                self.cape_previews.keys().cloned().collect::<Vec<_>>(),
            )
        };
        let runtime = state::lock(&self.shared).runtime.clone();
        let handle = self.shared.clone();
        let slot = state::task_slot();
        self.load_slot = Some(slot.clone());
        runtime.spawn(async move {
            let result = async {
                let profile = SkinClient::new()
                    .fetch_profile(&path, &id)
                    .await
                    .map_err(skin_error)?;
                let mut download = None;
                if let Some(skin) = profile.skins.iter().find(|s| s.state == "ACTIVE") {
                    if !urls.contains(&skin.url) {
                        download = Some(
                            SkinLibrary::download_url(&skin.url)
                                .await
                                .map(|bytes| Download {
                                    name: profile.name.clone(),
                                    bytes,
                                    model: skin.variant,
                                    url: Some(skin.url.clone()),
                                })
                                .map_err(skin_error),
                        );
                    }
                }
                let mut capes = Vec::new();
                for cape in &profile.capes {
                    if !cached_capes.contains(&cape.url) {
                        if let Ok(bytes) = SkinLibrary::download_url(&cape.url).await {
                            if let Ok(texture) = image::load_from_memory(&bytes) {
                                let texture = texture.into_rgba8();
                                if texture.dimensions() == (64, 32) {
                                    capes.push((cape.url.clone(), texture));
                                }
                            }
                        }
                    }
                }
                Ok::<_, String>(ProfileLoad { profile, download, capes })
            }
            .await;
            *state::slot_lock(&slot) = Some(result);
            state::wake(&handle);
        });
    }

    fn finish_load_profile(&mut self, result: Result<ProfileLoad, String>) {
        self.busy = false;
        self.refresh_accounts();
        if !self.account_exists() {
            self.ready();
            return;
        }
        match result {
            Ok(load) => {
                for (url, texture) in load.capes {
                    if let Some(front) = previews::cape_front(&texture) {
                        if let Some(cache) = &self.cache {
                            self.cape_previews
                                .insert(url.clone(), cache.rgba(20, 32, front.into_raw()));
                        }
                    }
                    self.cape_textures.insert(url, texture);
                }
                if let Some(download) = load.download {
                    match download {
                        Ok(data) => {
                            if !self.skins().iter().any(|s| s.url == data.url) {
                                self.import(data);
                            }
                        }
                        Err(e) => self.error = Some(e),
                    }
                }
                let active = load.profile.skins.iter().find(|s| s.state == "ACTIVE");
                let selected = self.skins().into_iter().find(|s| {
                    active.is_some_and(|a| s.url.as_deref() == Some(a.url.as_str()))
                });
                if let Some(skin) = selected {
                    let cape = load
                        .profile
                        .capes
                        .iter()
                        .find(|c| c.state == "ACTIVE")
                        .map(|c| c.id.as_str())
                        .unwrap_or("");
                    if let Some(variant) = active.map(|a| a.variant) {
                        self.edit_library(|l| l.set_model(&skin.name, variant));
                    }
                    self.edit_library(|l| l.set_cape(&skin.name, cape));
                    self.select(skin.name);
                }
                self.profile = Some(load.profile);
                self.large_previews.clear();
                self.previews_dirty = true;
            }
            Err(e) => self.error = Some(e),
        }
    }

    fn import(&mut self, data: Download) {
        if let Some(skin) = self.edit_library(|l| {
            l.import_bytes(&data.name, &data.bytes, data.model, data.url)
        }) {
            self.select(skin.name);
        }
    }

    fn import_remote(&mut self, username: bool) {
        if !self.ready() {
            return;
        }
        let source = self.source.text.trim().to_string();
        if source.is_empty() {
            self.error = Some("Enter a URL or username first".into());
            return;
        }
        self.busy = true;
        let name = if username {
            source.clone()
        } else {
            "Downloaded skin".to_string()
        };
        let runtime = state::lock(&self.shared).runtime.clone();
        let handle = self.shared.clone();
        let slot = state::task_slot();
        self.remote_slot = Some(slot.clone());
        runtime.spawn(async move {
            let result = if username {
                SkinLibrary::download_username(&source)
                    .await
                    .map(|(bytes, model, url)| Download {
                        name,
                        bytes,
                        model,
                        url: Some(url),
                    })
                    .map_err(skin_error)
            } else {
                SkinLibrary::download_url(&source)
                    .await
                    .map(|bytes| Download {
                        name,
                        bytes,
                        model: SkinModel::Classic,
                        url: Some(source.clone()),
                    })
                    .map_err(skin_error)
            };
            *state::slot_lock(&slot) = Some(result);
            state::wake(&handle);
        });
    }

    fn finish_remote_import(&mut self, result: Result<Download, String>) {
        self.busy = false;
        if !self.ready() {
            return;
        }
        match result {
            Ok(data) => self.import(data),
            Err(e) => self.error = Some(e),
        }
    }

    fn import_file(&mut self, tx: &mut Tx) {
        if !self.ready() {
            return;
        }
        self.busy = true;
        let options = FileDialogOptions {
            title: "Import Skin PNG".into(),
            ..Default::default()
        }
        .filter("Skin PNG", &["png"]);
        tx.open_file(options, |s: &mut SkinsWin, result, _tx| {
            s.busy = false;
            if !s.ready() {
                return;
            }
            match result {
                Ok(Some(path)) => {
                    if let Some(skin) = s.edit_library(|l| l.import_file(&path)) {
                        s.select(skin.name);
                    }
                }
                Ok(None) => {}
                Err(e) => s.error = Some(e.to_string()),
            }
        });
    }

    fn apply(&mut self, close: bool) {
        if !self.ready() {
            return;
        }
        let (Some(skin), Some(profile)) = (self.selected_skin(), self.profile.clone()) else {
            return;
        };
        let active = profile.skins.iter().find(|s| s.state == "ACTIVE");
        let upload = !active.is_some_and(|a| {
            skin.url.as_deref() == Some(a.url.as_str()) && skin.model == a.variant
        });
        let active_cape = profile
            .capes
            .iter()
            .find(|c| c.state == "ACTIVE")
            .map(|c| c.id.as_str())
            .unwrap_or("");
        let change_cape = active_cape != skin.cape_id;
        let (path, id, file) = {
            let shared = state::lock(&self.shared);
            let file = shared
                .skins
                .as_ref()
                .and_then(|l| l.path(&skin.name).ok());
            (shared.paths.accounts_file(), self.account_id.clone(), file)
        };
        let Some(file) = file else { return };
        self.busy = true;
        self.close_after_apply = close;
        self.apply_name = skin.name.clone();
        let runtime = state::lock(&self.shared).runtime.clone();
        let handle = self.shared.clone();
        let slot = state::task_slot();
        self.apply_slot = Some(slot.clone());
        runtime.spawn(async move {
            let client = SkinClient::new();
            let result = async {
                if upload {
                    client
                        .upload_skin(&path, &id, &skin, &file)
                        .await
                        .map_err(skin_error)?;
                }
                if change_cape {
                    if skin.cape_id.is_empty() {
                        client.hide_cape(&path, &id).await
                    } else {
                        client.set_active_cape(&path, &id, &skin.cape_id).await
                    }
                    .map_err(skin_error)?;
                }
                client.fetch_profile(&path, &id).await.map_err(skin_error)
            }
            .await;
            *state::slot_lock(&slot) = Some(result);
            state::wake(&handle);
        });
    }

    fn finish_apply(&mut self, result: Result<MinecraftProfile, String>, tx: &mut Tx) {
        self.busy = false;
        self.refresh_accounts();
        if !self.ready() {
            self.close_after_apply = false;
            return;
        }
        match result {
            Ok(profile) => {
                if let Some(active) = profile.skins.iter().find(|s| s.state == "ACTIVE") {
                    let name = self.apply_name.clone();
                    let (url, id) = (active.url.clone(), active.id.clone());
                    self.edit_library(|l| l.set_texture(&name, &url, &id));
                }
                self.profile = Some(profile);
                self.notice = Some("Skin and cape applied".into());
                if self.close_after_apply && self.error.is_none() {
                    tx.close_window();
                }
            }
            Err(e) => {
                self.error = Some(e);
                self.profile = None;
            }
        }
        self.close_after_apply = false;
    }

    fn rename(&mut self) {
        if !self.ready() {
            return;
        }
        let Some(skin) = self.selected_skin() else {
            return;
        };
        let name = self.name.text.trim().to_string();
        if name.is_empty() {
            self.error = Some("Enter a new skin name".into());
        } else if let Some(name) = self.edit_library(|l| l.rename(&skin.name, &name)) {
            self.select(name);
        }
        self.confirm_delete = false;
    }

    fn delete(&mut self) {
        if !self.ready() {
            return;
        }
        let Some(skin) = self.selected_skin() else {
            return;
        };
        if self.profile.as_ref().is_some_and(|p| {
            p.skins
                .iter()
                .any(|a| a.state == "ACTIVE" && skin.url.as_deref() == Some(a.url.as_str()))
        }) {
            self.error = Some("Cannot delete the skin currently in use".into());
        } else if !self.confirm_delete {
            self.confirm_delete = true;
        } else if self.edit_library(|l| l.delete(&skin.name)).is_some() {
            self.selected = None;
            self.name.replace_text("");
            self.confirm_delete = false;
        }
    }

    fn open_folder(&mut self) {
        let dir = state::lock(&self.shared).paths.skins_dir();
        if let Err(error) = open_folder(dir) {
            self.error = Some(format!("Could not open skin folder: {error}"));
        }
    }
}

fn skin_error(error: SkinError) -> String {
    match error {
        SkinError::Http(error) => skin_http_error(error.status().map(|s| s.as_u16())).into(),
        error => error.to_string(),
    }
}

fn skin_http_error(status: Option<u16>) -> &'static str {
    match status {
        Some(429) => "Minecraft's skin service is busy. Please try again shortly.",
        Some(404) => "That player or skin could not be found. Check the name or URL.",
        Some(401) => "Your session has expired. Please sign in again.",
        Some(403) => "The skin service denied this request. Please try again later.",
        _ => "Could not contact the skin service. Check your connection and try again.",
    }
}

fn open_folder(path: PathBuf) -> std::io::Result<()> {
    #[cfg(target_os = "linux")]
    let child = std::process::Command::new("xdg-open").arg(path).spawn();
    #[cfg(target_os = "macos")]
    let child = std::process::Command::new("open").arg(path).spawn();
    #[cfg(target_os = "windows")]
    let child = std::process::Command::new("explorer").arg(path).spawn();
    child.map(|_| ())
}

/// Open the skins manager for the active Microsoft account (or an empty
/// account id, which the window reports as removed).
pub fn open(shared: &SharedHandle) {
    let account_id = {
        let shared = state::lock(shared);
        shared
            .accounts
            .active_account()
            .filter(|a| a.account_type == AccountType::Msa)
            .map(|a| a.id.clone())
            .unwrap_or_default()
    };
    open_for(shared, &account_id);
}

/// Open the skins manager for a specific account.
pub fn open_for(shared: &SharedHandle, account_id: &str) {
    let key = if account_id.is_empty() {
        "skins".to_string()
    } else {
        format!("skins-{account_id}")
    };
    let shared2 = shared.clone();
    let id = account_id.to_owned();
    let spec = AppSpec {
        min_size: Some((820.0, 680.0)),
        setup: Some(SkinsWin::setup),
        poll: Some(SkinsWin::poll),
        ..AppSpec::new("Manage Skins", (960.0, 720.0), || unreachable!(), view)
    };
    let app = rune::App::new(spec).init(move || SkinsWin::new(shared2, id));
    rune::open_window(rune::WindowSpec::from_app(key, app));
}

// -- view ---------------------------------------------------------------------

fn heading(p: &Palette, text_value: &str) -> El {
    text(text_value)
        .font(TextStyle::new(13.0, 600.0))
        .color(p.text)
}

/// Radio-style row used for the model and cape pickers.
#[allow(clippy::too_many_arguments)]
fn choice(
    key: String,
    label: String,
    checked: bool,
    enabled: bool,
    grow: bool,
    thumb: Option<El>,
    p: &Palette,
    on_press: impl Fn(&mut SkinsWin) + 'static,
) -> El {
    let dot = if checked {
        el().size(8.0, 8.0).radius(4.0).fill(p.text)
    } else {
        el().size(0.0, 0.0)
    };
    let mut b = row()
        .key(key)
        .role("radio")
        .label(label.clone())
        .py(6.0)
        .px(10.0)
        .gap(8.0)
        .radius(6.0)
        .items_center()
        .border(1.0, if checked { p.accent } else { p.strong_border })
        .fill(if checked { p.selection } else { p.base })
        .child(
            el()
                .size(16.0, 16.0)
                .radius(8.0)
                .border(1.0, p.secondary_text)
                .center()
                .child(dot),
        )
        .children(thumb)
        .child(
            text(label)
                .font(type_::BODY)
                .color(if enabled { p.text } else { p.muted_text })
                .truncate()
                .grow(1.0)
                .min_w(0.0),
        );
    if grow {
        b = b.grow(1.0);
    } else {
        b = b.w_full();
    }
    if enabled {
        b = b.hover_fill(p.hover).on_press(on_press);
    }
    b
}

/// A flat action button with Tx access (file dialogs, window close).
fn button_tx(
    key: &'static str,
    label: &str,
    p: &Palette,
    enabled: bool,
    on_press: impl Fn(&mut SkinsWin, &mut Tx) + 'static,
) -> El {
    let label = label.to_string();
    let mut b = row()
        .key(key)
        .role("button")
        .label(label.clone())
        .h(28.0)
        .px(10.0)
        .center()
        .radius(6.0)
        .child(text(label).font(type_::LABEL).color(if enabled { p.text } else { p.muted_text }));
    if enabled {
        b = b
            .fill(p.panel)
            .border(1.0, p.border)
            .hover_fill(p.hover)
            .press_fill(p.press)
            .on_press_tx(on_press);
    } else {
        b = b.fill(p.panel.alpha(0.5)).border(1.0, p.border.alpha(0.5));
    }
    b
}

pub fn view(s: &SkinsWin, cx: &mut Cx<SkinsWin>) -> El {
    let p = {
        let paths = state::lock(&s.shared).paths.clone();
        ui::palette(ui::system_dark(&paths, cx.system_dark()), &paths)
    };
    let (skins, removed, library_loaded) = {
        let shared = state::lock(&s.shared);
        (
            shared
                .skins
                .as_ref()
                .map(|l| l.list().to_vec())
                .unwrap_or_default(),
            !shared
                .accounts
                .accounts
                .iter()
                .any(|a| a.id == s.account_id && a.account_type == AccountType::Msa),
            shared.skins.is_some(),
        )
    };
    let busy = s.busy || removed || !library_loaded;
    let selected = s.selected_skin();
    let interactive = s.interactive();

    // -- skin library list ------------------------------------------------------
    let mut list = col()
        .key("skin-list")
        .grow(1.0)
        .min_h(0.0)
        .gap(4.0)
        .scroll(ScrollSpec::default());
    for (i, skin) in skins.iter().enumerate() {
        let active = s.selected.as_ref() == Some(&skin.name);
        let mut row_el = row()
            .key(format!("skin-{i}"))
            .w_full()
            .py(6.0)
            .px(8.0)
            .gap(8.0)
            .radius(6.0)
            .fill(if active { p.selection } else { Color::TRANSPARENT })
            .hover_fill(p.hover);
        if interactive {
            let name = skin.name.clone();
            row_el = row_el.on_press(move |s: &mut SkinsWin| {
                if s.interactive() {
                    s.select(name.clone());
                }
            });
        }
        if let Some(image) = s.image(skin, true) {
            row_el = row_el.child(el().w(32.0).h(64.0).pixels(image.pixels()));
        }
        list = list.child(row_el.child(
            text(skin.name.clone())
                .font(type_::BODY)
                .color(p.text)
                .truncate()
                .grow(1.0)
                .min_w(0.0),
        ));
    }

    let library_panel = col()
        .key("skin-library")
        .w(300.0)
        .h_full()
        .min_h(0.0)
        .padding(12.0)
        .gap(8.0)
        .fill(p.panel)
        .radius(8.0)
        .child(heading(&p, "Skin Library"))
        .child(list.shrink().min_h(0.0));

    // -- detail pane ------------------------------------------------------------
    let mut detail = col()
        .key("skin-details")
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .padding(16.0)
        .gap(12.0)
        .fill(p.panel)
        .radius(8.0)
        .items_center()
        .scroll(ScrollSpec::default());

    if let Some(skin) = &selected {
        if let Some(image) = s.image(skin, false) {
            detail = detail.child(
                col()
                    .gap(4.0)
                    .child(el().w(288.0).h(256.0).pixels(image.pixels()))
                    .child(
                        row()
                            .gap(32.0)
                            .child(col().w(128.0).center().child(text("Front").color(p.secondary_text)))
                            .child(col().w(128.0).center().child(text("Back").color(p.secondary_text))),
                    ),
            );
        }
        // Model picker.
        let skin_name = skin.name.clone();
        let mut models = row().gap(8.0);
        for (label, model) in [("Classic", SkinModel::Classic), ("Slim", SkinModel::Slim)] {
            let name = skin_name.clone();
            models = models.child(choice(
                format!("model-{label}"),
                label.to_string(),
                skin.model == model,
                interactive,
                true,
                None,
                &p,
                move |s: &mut SkinsWin| {
                    if s.ready() {
                        s.edit_library(|l| l.set_model(&name, model));
                    }
                },
            ));
        }
        detail = detail.child(
            col()
                .w_full()
                .max_w(400.0)
                .gap(8.0)
                .child(heading(&p, "Model"))
                .child(models),
        );
        // Cape picker.
        let mut capes: Vec<(String, String, String)> = vec![(
            String::new(),
            "No Cape".to_string(),
            String::new(),
        )];
        if let Some(profile) = &s.profile {
            for cape in &profile.capes {
                capes.push((cape.id.clone(), cape.alias.clone(), cape.url.clone()));
            }
        }
        let mut cape_list = col().w_full().gap(4.0);
        for (i, (cape_id, alias, url)) in capes.into_iter().enumerate() {
            let name = skin.name.clone();
            let thumb = if cape_id.is_empty() {
                Some(el().w(20.0).h(32.0).pixels(&s.no_cape_preview))
            } else {
                s.cape_previews
                    .get(&url)
                    .map(|image| el().w(20.0).h(32.0).pixels(image.pixels()))
            };
            cape_list = cape_list.child(choice(
                format!("cape-{i}"),
                alias,
                skin.cape_id == cape_id,
                interactive,
                false,
                thumb,
                &p,
                move |s: &mut SkinsWin| {
                    if s.ready() {
                        s.edit_library(|l| l.set_cape(&name, &cape_id));
                    }
                },
            ));
        }
        detail = detail.child(
            col()
                .w_full()
                .max_w(400.0)
                .gap(8.0)
                .pt(4.0)
                .child(heading(&p, "Cape"))
                .child(cape_list),
        );
    } else {
        detail = detail.child(
            text("Select or import a skin")
                .font(type_::BODY)
                .color(p.secondary_text),
        );
    }

    // -- bottom controls ---------------------------------------------------------
    let mut panel = col()
        .key("skins-panel")
        .w_full()
        .h_full()
        .padding(16.0)
        .gap(12.0)
        .fill(p.window)
        .child(
            text("Manage Skins")
                .font(TextStyle::new(20.0, 600.0))
                .color(p.text),
        );
    if busy {
        panel = panel.child(
            text("Loading / working…")
                .font(type_::BODY)
                .color(p.secondary_text),
        );
    }
    if removed {
        panel = panel.child(
            text("This Microsoft account has been removed. Close this window.")
                .font(type_::BODY)
                .color(p.danger),
        );
    }
    if let Some(error) = &s.error {
        panel = panel.child(
            text(error.clone())
                .font(type_::BODY)
                .color(p.danger),
        );
    }
    if let Some(notice) = &s.notice {
        panel = panel.child(text(notice.clone()).font(type_::BODY).color(p.text));
    }
    panel = panel.child(
        row()
            .key("skin-body")
            .grow(1.0)
            .min_h(0.0)
            .gap(16.0)
            .child(library_panel)
            .child(detail),
    );

    // Import row.
    panel = panel.child(
        col()
            .key("skin-import")
            .gap(6.0)
            .child(
                text("Import from URL or username")
                    .font(type_::LABEL)
                    .color(p.text),
            )
            .child(
                row()
                    .gap(8.0)
                    .items_center()
                    .child(
                        text_input(&s.source, type_::BODY)
                            .key("skin-source")
                            .label("Skin URL or username")
                            .single_line()
                            .placeholder("Skin URL or Minecraft username", p.muted_text)
                            .color(p.text)
                            .on_edit(|s: &mut SkinsWin| &mut s.source)
                            .grow(1.0)
                            .min_w(0.0),
                    )
                    .child(ui::button("skin-url", "URL", &p, interactive, |s: &mut SkinsWin| {
                        s.import_remote(false)
                    }))
                    .child(ui::button("skin-user", "Username", &p, interactive, |s: &mut SkinsWin| {
                        s.import_remote(true)
                    })),
            ),
    );

    // Selected-skin name row.
    let has_selection = selected.is_some();
    panel = panel.child(
        col()
            .key("skin-name")
            .gap(6.0)
            .child(
                text("Selected skin name")
                    .font(type_::LABEL)
                    .color(p.text),
            )
            .child(
                row()
                    .gap(8.0)
                    .items_center()
                    .child(
                        text_input(&s.name, type_::BODY)
                            .key("skin-name-input")
                            .label("Selected skin name")
                            .single_line()
                            .placeholder("Skin name", p.muted_text)
                            .color(p.text)
                            .on_edit(|s: &mut SkinsWin| &mut s.name)
                            .grow(1.0)
                            .min_w(0.0),
                    )
                    .child(ui::button("skin-rename", "Rename", &p, interactive && has_selection, |s: &mut SkinsWin| {
                        s.rename()
                    }))
                    .child(ui::button(
                        "skin-delete",
                        if s.confirm_delete { "Confirm Delete" } else { "Delete" },
                        &p,
                        interactive && has_selection,
                        |s: &mut SkinsWin| s.delete(),
                    )),
            ),
    );

    if s.confirm_delete {
        panel = panel.child(
            row()
                .gap(8.0)
                .items_center()
                .child(
                    text("Permanently delete the selected skin?")
                        .font(type_::BODY)
                        .color(p.text),
                )
                .child(ui::button("skin-keep", "Keep Skin", &p, interactive, |s: &mut SkinsWin| {
                    s.confirm_delete = false;
                })),
        );
    }

    // Footer buttons.
    panel = panel.child(
        row()
            .key("skin-footer")
            .pt(4.0)
            .gap(8.0)
            .items_center()
            .child(button_tx("skin-file", "Import File…", &p, interactive, |s, tx| {
                s.import_file(tx)
            }))
            .child(ui::button("skin-folder", "Open Folder", &p, interactive, |s: &mut SkinsWin| {
                s.open_folder()
            }))
            .child(el().grow(1.0))
            .child(ui::button("skin-reload", "Refresh Profile", &p, interactive, |s: &mut SkinsWin| {
                s.load_profile()
            }))
            .child(ui::button("skin-apply", "Apply", &p, interactive && has_selection && s.profile.is_some(), |s: &mut SkinsWin| {
                s.apply(false)
            }))
            .child(ui::button("skin-ok", "OK", &p, interactive && has_selection && s.profile.is_some(), |s: &mut SkinsWin| {
                s.apply(true)
            }))
            .child(button_tx("skin-cancel", "Cancel", &p, !s.busy, |_s, tx| {
                tx.close_window()
            })),
    );
    panel
}
