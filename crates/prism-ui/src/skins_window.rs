//! Skins manager window: local skin library, Mojang skin/cape upload and
//! per-account apply flow. Ported from `legacy/skins_dialog.rs`.
//!
//! Opened per account via [`open_for`] (the accounts window's "Manage Skins"
//! button) or [`open`] for the active Microsoft account. Window key is
//! `skins-<account id>` so each account gets its own window.

mod previews;

use crate::icons::{CHECK, IMAGE, PALETTE, PLUS, REFRESH, SPARKLES, TRASH, USER};
use crate::state::{self, SharedHandle, TaskSlot};
use crate::ui::{self, Palette};
use prism_core::auth::AccountType;
use prism_core::skins::{MinecraftProfile, Skin, SkinClient, SkinError, SkinLibrary, SkinModel};
use prism_core::AccountList;
use rune::tok::type_;
use rune::{
    col, el, row, text, text_input, AppSpec, Color, Cx, El, FileDialogOptions, Image, ImageCache,
    Pixels, ScrollSpec, TextEdit, TextStyle, Tx, Waker,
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
        let no_cape = Pixels::new();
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
                Ok::<_, String>(ProfileLoad {
                    profile,
                    download,
                    capes,
                })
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
                let selected = self
                    .skins()
                    .into_iter()
                    .find(|s| active.is_some_and(|a| s.url.as_deref() == Some(a.url.as_str())));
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
        if let Some(skin) =
            self.edit_library(|l| l.import_bytes(&data.name, &data.bytes, data.model, data.url))
        {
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
            let file = shared.skins.as_ref().and_then(|l| l.path(&skin.name).ok());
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
        .font(TextStyle::new(13.0, 650.0))
        .color(p.text)
}

/// Capsule toggle used by the Classic/Slim model picker.
fn model_pill(
    key: String,
    label: &'static str,
    checked: bool,
    enabled: bool,
    p: &Palette,
    on_press: impl Fn(&mut SkinsWin) + 'static,
) -> El {
    let fg = if checked {
        p.on_accent
    } else if enabled {
        p.text
    } else {
        p.muted_text
    };
    let mut b = row()
        .key(key)
        .role("button")
        .label(label)
        .h(30.0)
        .px(14.0)
        .center()
        .radius(999.0)
        .child(text(label).font(type_::LABEL).color(fg));
    if checked {
        b = b
            .fill(p.accent)
            .linear_gradient(
                std::f32::consts::FRAC_PI_2,
                [
                    (0.0, p.accent_secondary),
                    (0.55, p.accent),
                    (1.0, p.accent_tertiary),
                ],
            )
            .border_gradient(1.0, Color::WHITE.alpha(0.48), p.accent_tertiary.alpha(0.7))
            .shadow(3.0, 14.0, p.accent.alpha(if p.dark { 0.28 } else { 0.15 }));
    } else {
        b = b
            .fill(if enabled {
                p.surface_glass
            } else {
                p.panel.alpha(0.45)
            })
            .border(
                1.0,
                if enabled {
                    p.border
                } else {
                    p.border.alpha(0.45)
                },
            )
            .hover_fill(p.hover)
            .hover_border(p.accent.alpha(0.48));
    }
    if enabled {
        b = b.press_fill(p.press).press_scale(0.96).on_press(on_press);
    }
    b
}

/// Rounded cape row with a thumbnail, check mark and tactile press feedback.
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
    let mut b = row()
        .key(key)
        .role("radio")
        .label(label.clone())
        .py(7.0)
        .px(10.0)
        .gap(9.0)
        .radius(10.0)
        .items_center()
        .fill(if checked {
            p.selection
        } else {
            p.surface_glass
        })
        .child(
            el().size(18.0, 18.0)
                .radius(999.0)
                .fill(if checked {
                    p.accent
                } else {
                    Color::TRANSPARENT
                })
                .border(1.0, if checked { p.accent } else { p.strong_border })
                .center()
                .child(rune::icon(&CHECK, 11.0).color(if checked {
                    p.on_accent
                } else {
                    Color::TRANSPARENT
                })),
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
    if checked {
        b = b
            .border_gradient(1.0, p.accent.alpha(0.82), p.accent_tertiary.alpha(0.58))
            .shadow(2.0, 10.0, p.accent.alpha(if p.dark { 0.18 } else { 0.09 }));
    } else {
        b = b.border(1.0, p.border);
    }
    if grow {
        b = b.grow(1.0);
    } else {
        b = b.w_full();
    }
    if enabled {
        b = b
            .hover_fill(p.hover)
            .hover_border(p.accent.alpha(0.45))
            .press_fill(p.press)
            .press_scale(0.97)
            .on_press(on_press);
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
        .h(30.0)
        .px(11.0)
        .center()
        .radius(10.0)
        .child(
            text(label)
                .font(type_::LABEL)
                .color(if enabled { p.text } else { p.muted_text }),
        );
    if enabled {
        b = b
            .fill(p.surface_glass)
            .border(1.0, p.border)
            .hover_fill(p.hover)
            .hover_border(p.accent.alpha(0.5))
            .press_fill(p.press)
            .press_scale(0.96)
            .on_press_tx(on_press);
    } else {
        b = b.fill(p.panel.alpha(0.5)).border(1.0, p.border.alpha(0.5));
    }
    b
}

fn wardrobe_card(s: &SkinsWin, skin: &Skin, active: bool, interactive: bool, p: &Palette) -> El {
    let name = skin.name.clone();
    let preview = if let Some(image) = s.image(skin, true) {
        el().size(52.0, 104.0)
            .radius(9.0)
            .clip_rounded(9.0)
            .border(1.0, p.strong_border.alpha(0.7))
            .fill(p.base)
            .pixels(image.pixels())
    } else {
        el().size(52.0, 104.0)
            .radius(9.0)
            .clip_rounded(9.0)
            .border(1.0, p.border)
            .fill(p.base)
            .center()
            .child(rune::icon(&IMAGE, 22.0).color(p.muted_text))
    };
    let model = if skin.model == SkinModel::Slim {
        "Slim"
    } else {
        "Classic"
    };
    let mut card = col()
        .key(format!("wardrobe-card-{}", skin.name))
        .role("button")
        .label(skin.name.clone())
        .w(102.0)
        .padding(8.0)
        .gap(7.0)
        .items_center()
        .radius(12.0)
        .fill(if active {
            p.surface_elevated
        } else {
            p.surface_glass
        })
        .press_scale(0.96)
        .child(preview)
        .child(
            text(skin.name.clone())
                .font(type_::LABEL)
                .color(p.text)
                .max_w(86.0)
                .truncate(),
        )
        .child(ui::pill_badge(model, p.accent_secondary, p));
    if active {
        card = card
            .border_gradient(1.5, p.accent, p.accent_tertiary)
            .shadow(4.0, 18.0, p.accent.alpha(if p.dark { 0.3 } else { 0.16 }));
    } else {
        card = card
            .border(1.0, p.border)
            .hover_border(p.accent.alpha(0.55))
            .hover_fill(p.hover.alpha(0.65))
            .shadow(
                2.0,
                8.0,
                p.shadow_color.alpha(if p.dark { 0.18 } else { 0.08 }),
            );
    }
    if interactive {
        card = card.on_press(move |s: &mut SkinsWin| {
            if s.interactive() {
                s.select(name.clone());
            }
        });
    }
    card
}

fn preview_stage(s: &SkinsWin, selected: Option<&Skin>, can_apply: bool, p: &Palette) -> El {
    let mut stage = ui::elevated_card("skin-preview-stage", p)
        .w_full()
        .padding(14.0)
        .gap(10.0)
        .items_center()
        .radial_gradient(
            [0.5, 0.06],
            360.0,
            [
                (
                    0.0,
                    p.accent_secondary.alpha(if p.dark { 0.28 } else { 0.17 }),
                ),
                (0.55, p.accent.alpha(0.1)),
                (1.0, Color::TRANSPARENT),
            ],
        )
        .child(
            row()
                .key("preview-stage-heading")
                .w_full()
                .gap(9.0)
                .center_y()
                .child(
                    el().size(30.0, 30.0)
                        .radius(999.0)
                        .fill(p.accent.alpha(0.16))
                        .center()
                        .child(rune::icon(&SPARKLES, 16.0).color(p.accent)),
                )
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .child(heading(p, "Preview Stage"))
                        .child(
                            text("Front and back with the selected cape")
                                .font(type_::LABEL)
                                .color(p.secondary_text)
                                .truncate(),
                        ),
                )
                .children(selected.map(|skin| {
                    ui::pill_badge(
                        if skin.model == SkinModel::Slim {
                            "Slim"
                        } else {
                            "Classic"
                        },
                        p.accent,
                        p,
                    )
                })),
        );

    if let Some(skin) = selected {
        if let Some(image) = s.image(skin, false) {
            stage = stage.child(
                col()
                    .key("preview-stage-render")
                    .gap(5.0)
                    .items_center()
                    .child(
                        el().w(288.0)
                            .h(256.0)
                            .radius(14.0)
                            .clip_rounded(14.0)
                            .border_gradient(
                                1.0,
                                Color::WHITE.alpha(if p.dark { 0.2 } else { 0.42 }),
                                p.strong_border.alpha(0.6),
                            )
                            .shadow(
                                10.0,
                                28.0,
                                p.shadow_color.alpha(if p.dark { 0.34 } else { 0.16 }),
                            )
                            .pixels(image.pixels()),
                    )
                    .child(
                        row()
                            .w(288.0)
                            .justify_between()
                            .child(text("Front").font(type_::LABEL).color(p.secondary_text))
                            .child(text("Back").font(type_::LABEL).color(p.secondary_text)),
                    ),
            );
        } else {
            stage = stage.child(
                el().w_full().h(190.0).center().child(
                    text("Preparing preview…")
                        .font(type_::BODY)
                        .color(p.secondary_text),
                ),
            );
        }
    } else {
        stage = stage.child(
            el().w_full().h(190.0).center().child(
                col()
                    .items_center()
                    .gap(7.0)
                    .child(rune::icon(&IMAGE, 30.0).color(p.accent_secondary))
                    .child(
                        text("Select a wardrobe card")
                            .font(type_::SECTION)
                            .color(p.text),
                    )
                    .child(
                        text("Your skin and cape preview will appear here.")
                            .font(type_::BODY)
                            .color(p.secondary_text),
                    ),
            ),
        );
    }

    if can_apply {
        stage = stage.child(text("Ready to wear").font(type_::LABEL).color(p.success));
    }
    stage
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
    let has_selection = selected.is_some();
    let can_apply = interactive && has_selection && s.profile.is_some();

    // -- tactile wardrobe grid --------------------------------------------------
    let mut grid = row()
        .key("skin-wardrobe-grid")
        .w_full()
        .flex_wrap()
        .gap(10.0);
    for skin in &skins {
        grid = grid.child(wardrobe_card(
            s,
            skin,
            s.selected.as_ref() == Some(&skin.name),
            interactive,
            &p,
        ));
    }
    let mut library_scroll = col()
        .key("skin-library-scroll")
        .scroll(ScrollSpec::default())
        .grow(1.0)
        .min_h(0.0)
        .w_full();
    library_scroll = if skins.is_empty() {
        library_scroll.child(
            col()
                .key("skin-library-empty")
                .w_full()
                .padding(18.0)
                .gap(7.0)
                .items_center()
                .child(rune::icon(&IMAGE, 28.0).color(p.accent_secondary))
                .child(text("Wardrobe empty").font(type_::SECTION).color(p.text))
                .child(
                    text("Import a PNG, URL or player skin below.")
                        .font(type_::BODY)
                        .color(p.secondary_text),
                ),
        )
    } else {
        library_scroll.child(grid)
    };

    let library_panel = ui::elevated_card("skin-library", &p)
        .w(352.0)
        .h_full()
        .min_h(0.0)
        .padding(12.0)
        .gap(10.0)
        .child(
            row()
                .key("skin-library-heading")
                .w_full()
                .gap(9.0)
                .center_y()
                .child(
                    el().size(30.0, 30.0)
                        .radius(999.0)
                        .fill(p.accent_secondary.alpha(0.15))
                        .center()
                        .child(rune::icon(&PALETTE, 16.0).color(p.accent_secondary)),
                )
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .child(heading(&p, "Wardrobe"))
                        .child(
                            text("Choose a skin silhouette")
                                .font(type_::LABEL)
                                .color(p.secondary_text)
                                .truncate(),
                        ),
                )
                .child(ui::pill_badge(
                    format!("{} skins", skins.len()),
                    p.accent_secondary,
                    &p,
                )),
        )
        .child(library_scroll);

    // -- preview stage and outfit controls --------------------------------------
    let mut detail = col()
        .key("skin-details")
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .gap(12.0)
        .scroll(ScrollSpec::default())
        .child(preview_stage(s, selected.as_ref(), can_apply, &p));

    if let Some(skin) = &selected {
        let skin_name = skin.name.clone();
        let mut models = row().key("skin-model-pills").gap(8.0);
        for (label, model) in [("Classic", SkinModel::Classic), ("Slim", SkinModel::Slim)] {
            let name = skin_name.clone();
            models = models.child(model_pill(
                format!("model-{label}"),
                label,
                skin.model == model,
                interactive,
                &p,
                move |s: &mut SkinsWin| {
                    if s.ready() {
                        s.edit_library(|l| l.set_model(&name, model));
                    }
                },
            ));
        }

        let mut capes: Vec<(String, String, String)> =
            vec![(String::new(), "No Cape".to_string(), String::new())];
        if let Some(profile) = &s.profile {
            for cape in &profile.capes {
                capes.push((cape.id.clone(), cape.alias.clone(), cape.url.clone()));
            }
        }
        let mut cape_list = col().w_full().gap(5.0);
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
            ui::elevated_card("skin-outfit-controls", &p)
                .w_full()
                .padding(14.0)
                .gap(12.0)
                .child(
                    row()
                        .key("skin-model-row")
                        .w_full()
                        .gap(8.0)
                        .center_y()
                        .flex_wrap()
                        .child(heading(&p, "Model"))
                        .child(models)
                        .child(el().grow(1.0))
                        .child(ui::spectral_button(
                            "skin-apply",
                            Some(&CHECK),
                            "Apply Skin",
                            &p,
                            can_apply,
                            |s: &mut SkinsWin| s.apply(false),
                        )),
                )
                .child(
                    col()
                        .key("skin-cape-section")
                        .w_full()
                        .gap(7.0)
                        .child(heading(&p, "Cape"))
                        .child(cape_list),
                ),
        );
    }

    // -- root chrome, status and import/library controls -------------------------
    let mut panel = col()
        .key("skins-panel")
        .w_full()
        .h_full()
        .fill(p.window)
        .child(ui::ambient_prism_backdrop("skins-ambient", &p, None))
        .child(
            row()
                .key("skins-header")
                .w_full()
                .px(16.0)
                .pt(14.0)
                .pb(10.0)
                .gap(12.0)
                .center_y()
                .child(
                    el().size(38.0, 38.0)
                        .radius(13.0)
                        .fill(p.accent.alpha(0.16))
                        .border(1.0, p.accent.alpha(0.34))
                        .center()
                        .child(rune::icon(&PALETTE, 19.0).color(p.accent)),
                )
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .child(
                            text("Skins Wardrobe")
                                .font(TextStyle::new(20.0, 700.0))
                                .color(p.text),
                        )
                        .child(
                            text("Dress up your Microsoft player profile.")
                                .font(type_::LABEL)
                                .color(p.secondary_text)
                                .truncate(),
                        ),
                )
                .children(if busy {
                    Some(ui::spectral_progress_pill(
                        if removed { "Unavailable" } else { "Working" },
                        if removed { p.danger } else { p.accent },
                        &p,
                    ))
                } else {
                    None
                }),
        );

    if removed {
        panel = panel.child(
            text("This Microsoft account has been removed. Close this window.")
                .key("skin-removed")
                .font(type_::BODY)
                .color(p.danger)
                .px(16.0)
                .pb(4.0),
        );
    }
    if let Some(error) = &s.error {
        panel = panel.child(
            text(error.clone())
                .key("skin-error")
                .font(type_::BODY)
                .color(p.danger)
                .px(16.0)
                .pb(4.0)
                .wrap(),
        );
    }
    if let Some(notice) = &s.notice {
        panel = panel.child(
            text(notice.clone())
                .key("skin-notice")
                .font(type_::BODY)
                .color(p.success)
                .px(16.0)
                .pb(4.0),
        );
    }

    panel = panel.child(
        row()
            .key("skin-body")
            .grow(1.0)
            .min_h(0.0)
            .w_full()
            .px(16.0)
            .gap(14.0)
            .child(library_panel)
            .child(detail),
    );

    let controls = ui::elevated_card("skin-controls", &p)
        .w_full()
        .mx(16.0)
        .my(10.0)
        .padding(11.0)
        .gap(9.0)
        .child(
            row()
                .key("skin-import")
                .w_full()
                .gap(8.0)
                .items_center()
                .child(
                    text_input(&s.source, type_::BODY)
                        .key("skin-source")
                        .label("Skin URL or username")
                        .single_line()
                        .placeholder("Skin URL or Minecraft username", p.muted_text)
                        .color(p.text)
                        .fill(p.surface_glass)
                        .h(32.0)
                        .px(9.0)
                        .radius(10.0)
                        .border(1.0, p.border)
                        .on_edit(|s: &mut SkinsWin| &mut s.source)
                        .grow(1.0)
                        .min_w(0.0),
                )
                .child(ui::icon_button(
                    "skin-url",
                    &PLUS,
                    "URL",
                    &p,
                    interactive,
                    |s: &mut SkinsWin| s.import_remote(false),
                ))
                .child(ui::icon_button(
                    "skin-user",
                    &USER,
                    "Username",
                    &p,
                    interactive,
                    |s: &mut SkinsWin| s.import_remote(true),
                )),
        )
        .child(
            row()
                .key("skin-name")
                .w_full()
                .gap(8.0)
                .items_center()
                .child(
                    text_input(&s.name, type_::BODY)
                        .key("skin-name-input")
                        .label("Selected skin name")
                        .single_line()
                        .placeholder("Selected skin name", p.muted_text)
                        .color(p.text)
                        .fill(p.surface_glass)
                        .h(32.0)
                        .px(9.0)
                        .radius(10.0)
                        .border(1.0, p.border)
                        .on_edit(|s: &mut SkinsWin| &mut s.name)
                        .grow(1.0)
                        .min_w(0.0),
                )
                .child(ui::button(
                    "skin-rename",
                    "Rename",
                    &p,
                    interactive && has_selection,
                    |s: &mut SkinsWin| s.rename(),
                ))
                .child(ui::danger_button(
                    "skin-delete",
                    Some(&TRASH),
                    if s.confirm_delete {
                        "Confirm"
                    } else {
                        "Delete"
                    },
                    &p,
                    interactive && has_selection,
                    |s: &mut SkinsWin| s.delete(),
                )),
        )
        .children(if s.confirm_delete {
            Some(
                row()
                    .key("skin-delete-confirm")
                    .gap(8.0)
                    .items_center()
                    .child(
                        text("Permanently delete the selected skin?")
                            .font(type_::LABEL)
                            .color(p.text),
                    )
                    .child(ui::button(
                        "skin-keep",
                        "Keep Skin",
                        &p,
                        interactive,
                        |s: &mut SkinsWin| {
                            s.confirm_delete = false;
                        },
                    )),
            )
        } else {
            None
        });
    panel = panel.child(controls);

    panel.child(
        row()
            .key("skin-footer")
            .w_full()
            .px(16.0)
            .pb(14.0)
            .gap(8.0)
            .items_center()
            .child(button_tx(
                "skin-file",
                "Import File…",
                &p,
                interactive,
                |s, tx| s.import_file(tx),
            ))
            .child(ui::button(
                "skin-folder",
                "Open Folder",
                &p,
                interactive,
                |s: &mut SkinsWin| s.open_folder(),
            ))
            .child(el().grow(1.0))
            .child(ui::icon_button(
                "skin-reload",
                &REFRESH,
                "Refresh Profile",
                &p,
                interactive,
                |s: &mut SkinsWin| s.load_profile(),
            ))
            .child(ui::button(
                "skin-ok",
                "Apply & Close",
                &p,
                can_apply,
                |s: &mut SkinsWin| s.apply(true),
            ))
            .child(button_tx("skin-cancel", "Cancel", &p, !s.busy, |_s, tx| {
                tx.close_window()
            })),
    )
}
