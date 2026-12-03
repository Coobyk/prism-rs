//! Accounts window: list accounts, add offline accounts, add Microsoft
//! accounts via the MSA device-code flow, remove accounts, set the active
//! account and refresh MSA sessions. Ported from `legacy/accounts_window.rs`;
//! all network work runs on the core tokio runtime (see PORTING.md).
//!
//! RUNE-PORT: the legacy "Manage Skins" button opened `skins_dialog`, which is
//! not ported yet, so it is omitted here.

use crate::state::{self, SharedHandle, TaskSlot};
use crate::ui::{self, Palette};
use prism_core::auth::{AccountType, DeviceCodeStart, MinecraftAccount, MsaClient};
use rune::tok::type_;
use rune::{col, el, row, text, text_input, AppSpec, Cx, El, Image, ImageCache, Pixels, ScrollSpec, TextEdit, Tx, Waker};
use std::collections::HashMap;

pub struct AccountsWin {
    pub shared: SharedHandle,
    pub last_revision: u64,
    pub name_input: TextEdit,
    pub status: String,
    /// The device code the user must enter, once `start_device_flow` resolves.
    pub device_flow: Option<DeviceCodeStart>,
    /// One-shot slot: result of `start_device_flow`.
    pub device_slot: Option<TaskSlot<Result<DeviceCodeStart, String>>>,
    /// One-shot slot: result of the whole device-code login chain.
    pub login_slot: Option<TaskSlot<Result<MinecraftAccount, String>>>,
    pub cache: Option<ImageCache>,
    /// account id -> skin texture bytes download slot.
    pub skin_fetch: HashMap<String, TaskSlot<Result<Vec<u8>, String>>>,
    /// account id -> decoded skin image (waiting for `is_ready`).
    pub skin_images: HashMap<String, Image>,
    /// account id -> cropped face pixels, ready to draw.
    pub skin_faces: HashMap<String, Pixels>,
    /// account id -> in-flight MSA session refresh.
    pub refresh_slots: HashMap<String, TaskSlot<Result<MinecraftAccount, String>>>,
}

impl AccountsWin {
    pub fn new(shared: SharedHandle) -> AccountsWin {
        AccountsWin {
            shared,
            last_revision: 0,
            name_input: TextEdit::new(""),
            status: String::new(),
            device_flow: None,
            device_slot: None,
            login_slot: None,
            cache: None,
            skin_fetch: HashMap::new(),
            skin_images: HashMap::new(),
            skin_faces: HashMap::new(),
            refresh_slots: HashMap::new(),
        }
    }

    fn setup(s: &mut AccountsWin, waker: Waker) {
        s.cache = Some(ImageCache::new(waker.clone()));
        state::lock(&s.shared).register_waker(waker);
    }

    fn poll(s: &mut AccountsWin, _clock: f64, _tx: &mut Tx) -> bool {
        let mut dirty = false;
        let revision = state::lock(&s.shared).revision;
        dirty |= revision != s.last_revision;
        s.last_revision = revision;

        // Device-code flow: the start result arrives first, then the login.
        // `TaskSlot` is an `Arc`, so clone it out before touching `s` again.
        if let Some(slot) = s.device_slot.clone() {
            if let Some(result) = state::slot_lock(&slot).take() {
                s.device_slot = None;
                match result {
                    Ok(start) => {
                        s.device_flow = Some(start.clone());
                        s.status = "Waiting for sign-in…".to_string();
                        let login_slot = state::task_slot::<Result<MinecraftAccount, String>>();
                        s.login_slot = Some(login_slot.clone());
                        let handle = s.shared.clone();
                        state::lock(&s.shared).runtime.spawn(async move {
                            let client = MsaClient::new();
                            let result = async {
                                let (access, refresh, _) = client.poll_token(&start).await?;
                                client.login_with_msa_token(&access, refresh).await
                            }
                            .await
                            .map_err(|e| e.to_string());
                            *state::slot_lock(&login_slot) = Some(result);
                            state::wake(&handle);
                        });
                    }
                    Err(error) => {
                        s.status = format!("Could not start login: {error}");
                    }
                }
                dirty = true;
            }
        }
        if let Some(slot) = s.login_slot.clone() {
            if let Some(result) = state::slot_lock(&slot).take() {
                s.login_slot = None;
                match result {
                    Ok(account) => {
                        let name = account.player_name.clone();
                        let notice = {
                            let mut shared = state::lock(&s.shared);
                            shared.edit_accounts(|accounts| {
                                accounts.accounts.retain(|a| a.id != account.id);
                                accounts.active = Some(account.id.clone());
                                accounts.accounts.push(account);
                            })
                        };
                        s.device_flow = None;
                        s.status = notice.unwrap_or_else(|| format!("Signed in as {name}"));
                    }
                    Err(error) => {
                        s.device_flow = None;
                        s.status = format!("Login failed: {error}");
                    }
                }
                dirty = true;
            }
        }

        dirty |= s.poll_skins();
        s.poll_refreshes();
        dirty
    }

    /// Kick off and drain the skin-texture downloads that back the face icons.
    /// Returns true when visible state changed.
    fn poll_skins(&mut self) -> bool {
        let mut dirty = false;
        let wanted: Vec<(String, String)> = {
            let shared = state::lock(&self.shared);
            shared
                .accounts
                .accounts
                .iter()
                .filter_map(|a| a.skin_url.clone().map(|url| (a.id.clone(), url)))
                .collect()
        };
        for (id, url) in wanted {
            if self.skin_faces.contains_key(&id)
                || self.skin_images.contains_key(&id)
                || self.skin_fetch.contains_key(&id)
            {
                continue;
            }
            let slot = state::task_slot::<Result<Vec<u8>, String>>();
            self.skin_fetch.insert(id.clone(), slot.clone());
            let handle = self.shared.clone();
            let client = state::lock(&self.shared).runtime.downloader.client();
            state::lock(&self.shared).runtime.spawn(async move {
                let result = async {
                    let response = client.get(url.as_str()).send().await.map_err(|e| e.to_string())?;
                    let bytes = response.bytes().await.map_err(|e| e.to_string())?;
                    Ok(bytes.to_vec())
                }
                .await;
                *state::slot_lock(&slot) = Some(result);
                state::wake(&handle);
            });
        }

        // Drained fetches become decode jobs on the window's ImageCache.
        let mut ready = Vec::new();
        for (id, slot) in &self.skin_fetch {
            if let Some(result) = state::slot_lock(slot).take() {
                ready.push((id.clone(), result));
            }
        }
        for (id, result) in ready {
            self.skin_fetch.remove(&id);
            if let (Ok(bytes), Some(cache)) = (result, &self.cache) {
                self.skin_images.insert(id, cache.load(bytes));
                dirty = true;
            }
        }

        // Decoded skins become cropped face pixels.
        let mut faced = Vec::new();
        for (id, image) in &self.skin_images {
            if !image.is_ready() {
                continue;
            }
            if let Some((w, h, rgba)) = image.pixels().to_rgba() {
                if let Some(face) = skin_face_pixels(w, h, &rgba) {
                    faced.push((id.clone(), face));
                }
            }
        }
        for (id, face) in faced {
            self.skin_images.remove(&id);
            self.skin_faces.insert(id, face);
            dirty = true;
        }
        dirty
    }

    fn add_offline(&mut self) {
        let name = self.name_input.text.trim().to_string();
        if name.is_empty() {
            self.status = "Enter a player name first.".to_string();
            return;
        }
        let notice = {
            let mut shared = state::lock(&self.shared);
            shared.edit_accounts(|accounts| {
                accounts.active = Some(accounts.add_offline(&name).id.clone());
            })
        };
        self.status = notice.unwrap_or_else(|| format!("Added offline account: {name}"));
        self.name_input.replace_text("");
    }

    fn start_msa_login(&mut self) {
        self.status = "Starting device-code login…".to_string();
        self.device_flow = None;
        let device_slot = state::task_slot::<Result<DeviceCodeStart, String>>();
        self.device_slot = Some(device_slot.clone());
        let handle = self.shared.clone();
        state::lock(&self.shared).runtime.spawn(async move {
            let client = MsaClient::new();
            let result = client
                .start_device_flow()
                .await
                .map_err(|e| e.to_string());
            *state::slot_lock(&device_slot) = Some(result);
            state::wake(&handle);
        });
    }

    fn refresh_account(&mut self, id: String) {
        let account = {
            let shared = state::lock(&self.shared);
            shared.accounts.accounts.iter().find(|a| a.id == id).cloned()
        };
        let Some(account) = account.filter(|a| a.account_type == AccountType::Msa) else {
            return;
        };
        self.status = format!("Refreshing {}…", account.player_name);
        let slot = state::task_slot::<Result<MinecraftAccount, String>>();
        self.refresh_slots.insert(id, slot.clone());
        let handle = self.shared.clone();
        state::lock(&self.shared).runtime.spawn(async move {
            let client = MsaClient::new();
            let result = client.refresh(&account).await.map_err(|e| e.to_string());
            *state::slot_lock(&slot) = Some(result);
            state::wake(&handle);
        });
    }

    /// Drain finished session refreshes (kept separate from the login slot).
    fn poll_refreshes(&mut self) {
        let mut ready = Vec::new();
        for (id, slot) in &self.refresh_slots {
            if let Some(result) = state::slot_lock(slot).take() {
                ready.push((id.clone(), result));
            }
        }
        for (id, result) in ready {
            self.refresh_slots.remove(&id);
            match result {
                Ok(account) => {
                    let name = account.player_name.clone();
                    let notice = {
                        let mut shared = state::lock(&self.shared);
                        shared.edit_accounts(|accounts| {
                            accounts.accounts.retain(|a| a.id != account.id);
                            accounts.accounts.push(account);
                        })
                    };
                    self.status = notice.unwrap_or_else(|| format!("Refreshed {name}"));
                }
                Err(error) => {
                    self.status = format!("Refresh failed: {error}");
                }
            }
        }
    }

    fn set_active(&mut self, id: String) {
        let notice = {
            let mut shared = state::lock(&self.shared);
            shared.edit_accounts(|accounts| {
                if accounts.accounts.iter().any(|account| account.id == id) {
                    accounts.active = Some(id);
                }
            })
        };
        if let Some(notice) = notice {
            self.status = notice;
        }
    }

    fn remove_account(&mut self, id: String) {
        let notice = {
            let mut shared = state::lock(&self.shared);
            shared.edit_accounts(|accounts| {
                accounts.accounts.retain(|a| a.id != id);
                if accounts.active.as_deref() == Some(id.as_str()) {
                    accounts.active = accounts.accounts.first().map(|a| a.id.clone());
                }
            })
        };
        if let Some(notice) = notice {
            self.status = notice;
        }
        self.skin_fetch.remove(&id);
        self.skin_images.remove(&id);
        self.skin_faces.remove(&id);
    }
}

pub fn open(shared: &SharedHandle) {
    let shared2 = shared.clone();
    let spec = AppSpec {
        setup: Some(AccountsWin::setup),
        poll: Some(AccountsWin::poll),
        ..AppSpec::new("Accounts", (560.0, 460.0), || unreachable!(), view)
    };
    let app = rune::App::new(spec).init(move || AccountsWin::new(shared2));
    rune::open_window(rune::WindowSpec::from_app("accounts", app));
}

/// Open a URL in the system browser (best effort).
fn open_url(url: &str) {
    #[cfg(target_os = "windows")]
    let command = "cmd";
    #[cfg(target_os = "macos")]
    let command = "open";
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let command = "xdg-open";
    let args: &[&str] = if cfg!(target_os = "windows") {
        &["/C", "start", ""]
    } else {
        &[]
    };
    let _ = std::process::Command::new(command)
        .args(args)
        .arg(url)
        .spawn();
}

/// Crop the head of a Minecraft skin texture and scale it to 32×32.
/// The face occupies an 8×8 texel region at (8, 8) in units of `w / 64`.
fn skin_face_pixels(width: u32, height: u32, rgba: &[u8]) -> Option<Pixels> {
    if width == 0 || height < 16 || width % 64 != 0 {
        return None;
    }
    let expected = (width as usize) * (height as usize) * 4;
    if rgba.len() != expected {
        return None;
    }
    let sx = (width / 64) as usize;
    let sy = if height % 64 == 0 { (height / 64) as usize } else { 1 };
    let face_w = 8 * sx;
    let face_h = 8 * sy;
    let x0 = 8 * sx;
    let y0 = 8 * sy;
    let mut out = vec![0u8; 32 * 32 * 4];
    for y in 0..32usize {
        for x in 0..32usize {
            let src_x = x0 + x * face_w / 32;
            let src_y = y0 + y * face_h / 32;
            let si = (src_y * width as usize + src_x) * 4;
            let di = (y * 32 + x) * 4;
            out[di..di + 4].copy_from_slice(&rgba[si..si + 4]);
        }
    }
    let pixels = Pixels::new();
    pixels.set(32, 32, out);
    Some(pixels)
}

fn face_or_letter(s: &AccountsWin, account_id: &str, name: &str, p: &Palette) -> El {
    if let Some(pixels) = s.skin_faces.get(account_id) {
        return el().size(32.0, 32.0).radius(4.0).clip_soft(0.0).pixels(pixels);
    }
    el().size(32.0, 32.0)
        .radius(4.0)
        .fill(p.success_bg)
        .center()
        .child(
            text(name.chars().next().unwrap_or('?').to_uppercase().collect::<String>())
                .font(type_::TITLE)
                .color(p.success),
        )
}

/// A small action button; `key` must be unique within the window.
fn account_button(
    key: String,
    label: String,
    p: &Palette,
    enabled: bool,
    on_press: impl Fn(&mut AccountsWin) + 'static,
) -> El {
    let mut b = row()
        .key(key)
        .role("button")
        .label(label.clone())
        .h(26.0)
        .px(8.0)
        .center()
        .radius(6.0)
        .child(text(label).font(type_::LABEL).color(if enabled { p.text } else { p.muted_text }));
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

fn tx_button(
    key: String,
    label: String,
    p: &Palette,
    on_press: impl Fn(&mut AccountsWin, &mut Tx) + 'static,
) -> El {
    row()
        .key(key)
        .role("button")
        .label(label.clone())
        .h(26.0)
        .px(8.0)
        .center()
        .radius(6.0)
        .fill(p.panel)
        .border(1.0, p.border)
        .hover_fill(p.hover)
        .press_fill(p.press)
        .child(text(label).font(type_::LABEL).color(p.text))
        .on_press_tx(on_press)
}

fn account_row(s: &AccountsWin, account: &MinecraftAccount, active: Option<&str>, p: &Palette) -> El {
    let is_active = active == Some(account.id.as_str());
    let id_use = account.id.clone();
    let id_remove = account.id.clone();
    let id_refresh = account.id.clone();
    let is_msa = account.account_type == AccountType::Msa;
    let name = if is_active {
        format!("● {} (active)", account.player_name)
    } else {
        account.player_name.clone()
    };
    let account_type = match account.account_type {
        AccountType::Msa => "Microsoft",
        AccountType::Offline => "Offline",
    };
    row()
        .key(format!("account-{}", account.id))
        .w_full()
        .px(12.0)
        .py(8.0)
        .gap(8.0)
        .center_y()
        .fill(p.panel)
        .radius(6.0)
        .child(face_or_letter(s, &account.id, &account.player_name, p))
        .child(
            col()
                .key(format!("account-info-{}", account.id))
                .grow(1.0)
                .min_w(0.0)
                .child(text(name).font(type_::BODY).color(p.text).truncate())
                .child(
                    text(account_type.to_owned())
                        .font(type_::LABEL)
                        .color(p.muted_text),
                ),
        )
        .child(account_button(
            format!("use-{}", account.id),
            "Use".to_owned(),
            p,
            !is_active,
            move |s: &mut AccountsWin| s.set_active(id_use.clone()),
        ))
        .child(account_button(
            format!("refresh-{}", account.id),
            "Refresh".to_owned(),
            p,
            is_msa,
            move |s: &mut AccountsWin| s.refresh_account(id_refresh.clone()),
        ))
        .child(account_button(
            format!("rm-{}", account.id),
            "Remove".to_owned(),
            p,
            true,
            move |s: &mut AccountsWin| s.remove_account(id_remove.clone()),
        ))
}

fn device_panel(start: &DeviceCodeStart, p: &Palette) -> El {
    let code = start.user_code.clone();
    let uri = start.verification_uri.clone();
    let code_for_copy = code.clone();
    let uri_for_open = uri.clone();
    col()
        .key("device-flow")
        .w_full()
        .padding(12.0)
        .gap(4.0)
        .fill(p.selection)
        .radius(6.0)
        .child(text("Microsoft sign-in:").font(type_::LABEL).color(p.text))
        .child(
            text(format!("Open {uri} and enter code: {code}"))
                .font(type_::BODY)
                .color(p.text),
        )
        .child(
            row()
                .key("device-buttons")
                .gap(8.0)
                .child(tx_button(
                    "copy-code".to_owned(),
                    "Copy code".to_owned(),
                    p,
                    move |_s: &mut AccountsWin, tx: &mut Tx| tx.copy(code_for_copy.clone()),
                ))
                .child(tx_button(
                    "open-verify".to_owned(),
                    "Open link".to_owned(),
                    p,
                    move |_s: &mut AccountsWin, _tx: &mut Tx| {
                        open_url(&uri_for_open);
                    },
                )),
        )
}

pub fn view(s: &AccountsWin, cx: &mut Cx<AccountsWin>) -> El {
    let (paths, accounts, active) = {
        let shared = state::lock(&s.shared);
        (
            shared.paths.clone(),
            shared.accounts.accounts.clone(),
            shared.accounts.active.clone(),
        )
    };
    let dark = ui::system_dark(&paths, cx.system_dark());
    let p = ui::palette(dark, &paths);

    let mut body = col()
        .key("accounts-window")
        .w_full()
        .h_full()
        .fill(p.window)
        .child(
            row()
                .key("accounts-header")
                .w_full()
                .px(12.0)
                .py(8.0)
                .child(text("Accounts").font(type_::TITLE).color(p.text)),
        )
        .child(ui::h_separator(&p));

    if let Some(start) = &s.device_flow {
        body = body.child(device_panel(start, &p));
    }

    body = body
        .child(
            row()
                .key("add-offline")
                .w_full()
                .gap(8.0)
                .px(12.0)
                .py(8.0)
                .child(
                    el()
                        .grow(1.0)
                        .child(
                            text_input(&s.name_input, type_::BODY)
                                .key("offline-name")
                                .single_line()
                                .w_full()
                                .h(30.0)
                                .px(6.0)
                                .border(1.0, p.border)
                                .radius(6.0)
                                .placeholder("Offline player name".to_owned(), p.muted_text)
                                .on_edit(|s: &mut AccountsWin| &mut s.name_input),
                        ),
                )
                .child(ui::button(
                    "add-offline-btn",
                    "Add Offline".to_owned(),
                    &p,
                    true,
                    |s: &mut AccountsWin| s.add_offline(),
                )),
        )
        .child(
            row()
                .key("add-msa")
                .w_full()
                .px(12.0)
                .py(4.0)
                .child(ui::button(
                    "add-msa-btn",
                    "Add Microsoft Account".to_owned(),
                    &p,
                    s.device_slot.is_none() && s.login_slot.is_none(),
                    |s: &mut AccountsWin| s.start_msa_login(),
                )),
        )
        .child(
            text(s.status.clone())
                .key("accounts-status")
                .font(type_::LABEL)
                .color(p.accent)
                .px(12.0)
                .py(4.0),
        );

    let mut list = col().key("accounts-list").w_full().gap(4.0).padding(8.0);
    for account in &accounts {
        list = list.child(account_row(s, account, active.as_deref(), &p));
    }
    if accounts.is_empty() {
        list = list.child(
            text("No accounts yet")
                .font(type_::BODY)
                .color(p.muted_text)
                .px(12.0)
                .py(8.0),
        );
    }
    body.child(
        list.scroll(ScrollSpec::default())
            .grow(1.0)
            .min_h(0.0)
            .w_full(),
    )
}
