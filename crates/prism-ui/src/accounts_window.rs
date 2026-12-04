//! Accounts window: list accounts, add offline accounts, add Microsoft
//! accounts via the MSA device-code flow, remove accounts, set the active
//! account and refresh MSA sessions. Ported from `legacy/accounts_window.rs`;
//! all network work runs on the core tokio runtime (see PORTING.md).
//!
//! The Spectra presentation keeps the same account model and asynchronous
//! flows, but presents each player as a tactile profile card.

use crate::icons::{
    CHECK, COPY, EXTERNAL_LINK, PALETTE, PLUS, REFRESH, SPARKLES, STAR, TRASH, USER,
};
use crate::state::{self, SharedHandle, TaskSlot};
use crate::ui::{self, Palette};
use prism_core::auth::{AccountType, DeviceCodeStart, MinecraftAccount, MsaClient};
use rune::tok::type_;
use rune::{
    col, el, row, text, text_input, AppSpec, Cx, El, Image, ImageCache, Pixels, ScrollSpec,
    TextEdit, Tx, Waker,
};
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
                    let response = client
                        .get(url.as_str())
                        .send()
                        .await
                        .map_err(|e| e.to_string())?;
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
            let result = client.start_device_flow().await.map_err(|e| e.to_string());
            *state::slot_lock(&device_slot) = Some(result);
            state::wake(&handle);
        });
    }

    fn refresh_account(&mut self, id: String) {
        let account = {
            let shared = state::lock(&self.shared);
            shared
                .accounts
                .accounts
                .iter()
                .find(|a| a.id == id)
                .cloned()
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
    let sy = if height % 64 == 0 {
        (height / 64) as usize
    } else {
        1
    };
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
        return el()
            .size(44.0, 44.0)
            .radius(11.0)
            .clip_rounded(11.0)
            .border(1.0, p.strong_border)
            .shadow(
                2.0,
                8.0,
                p.shadow_color.alpha(if p.dark { 0.24 } else { 0.12 }),
            )
            .pixels(pixels);
    }
    ui::procedural_instance_art(name, "player", false, 44.0, p)
}

/// Compact icon action used inside a profile card; unlike the header buttons,
/// it stays visually quiet until hovered.
fn card_action(
    key: String,
    icon: &'static rune::Icon,
    label: &'static str,
    p: &Palette,
    enabled: bool,
    on_press: impl Fn(&mut AccountsWin) + 'static,
) -> El {
    let fg = if enabled { p.text } else { p.muted_text };
    let mut b = row()
        .key(key)
        .role("button")
        .label(label)
        .h(32.0)
        .px(10.0)
        .center()
        .gap(6.0)
        .radius(10.0)
        .child(rune::icon(icon, 14.0).color(fg))
        .child(text(label).font(type_::LABEL).color(fg));
    if enabled {
        b = b
            .fill(p.surface_glass)
            .border(1.0, p.border)
            .hover_fill(p.hover)
            .hover_border(p.accent.alpha(0.55))
            .press_fill(p.press)
            .press_border(p.accent)
            .press_scale(0.96)
            .on_press(on_press);
    } else {
        b = b
            .fill(p.panel.alpha(0.45))
            .border(1.0, p.border.alpha(0.45));
    }
    b
}

fn account_card(
    s: &AccountsWin,
    account: &MinecraftAccount,
    active: Option<&str>,
    p: &Palette,
) -> El {
    let is_active = active == Some(account.id.as_str());
    let is_msa = account.account_type == AccountType::Msa;
    let id_use = account.id.clone();
    let id_skins = account.id.clone();
    let id_refresh = account.id.clone();
    let id_remove = account.id.clone();
    let type_label = if is_msa { "Microsoft" } else { "Offline" };
    let type_tint = if is_msa { p.accent } else { p.accent_secondary };

    let mut badges = row()
        .key(format!("account-badges-{}", account.id))
        .gap(6.0)
        .flex_wrap();
    if is_active {
        badges = badges.child(ui::icon_pill_badge(&STAR, "Active", p.success, p));
    }
    badges = badges.child(ui::pill_badge(type_label, type_tint, p));

    let mut actions = row()
        .key(format!("account-actions-{}", account.id))
        .w_full()
        .gap(8.0)
        .flex_wrap()
        .child(ui::spectral_button(
            format!("use-{}", account.id),
            Some(&CHECK),
            "Set Active",
            p,
            !is_active,
            move |s: &mut AccountsWin| s.set_active(id_use.clone()),
        ));
    if is_msa {
        actions = actions.child(card_action(
            format!("skins-{}", account.id),
            &PALETTE,
            "Skins",
            p,
            true,
            move |s: &mut AccountsWin| {
                crate::skins_window::open_for(&s.shared, &id_skins);
            },
        ));
    }
    actions = actions
        .child(card_action(
            format!("refresh-{}", account.id),
            &REFRESH,
            "Refresh",
            p,
            is_msa,
            move |s: &mut AccountsWin| s.refresh_account(id_refresh.clone()),
        ))
        .child(ui::danger_button(
            format!("rm-{}", account.id),
            Some(&TRASH),
            "Remove",
            p,
            true,
            move |s: &mut AccountsWin| s.remove_account(id_remove.clone()),
        ));

    ui::elevated_card(format!("account-card-{}", account.id), p)
        .w_full()
        .padding(12.0)
        .gap(10.0)
        .border_gradient(
            1.0,
            if is_active {
                p.success.alpha(0.72)
            } else {
                p.accent.alpha(0.24)
            },
            if is_active {
                p.accent_tertiary.alpha(0.48)
            } else {
                p.strong_border
            },
        )
        .child(
            row()
                .key(format!("account-head-{}", account.id))
                .w_full()
                .gap(12.0)
                .center_y()
                .child(face_or_letter(s, &account.id, &account.player_name, p))
                .child(
                    col()
                        .key(format!("account-info-{}", account.id))
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(4.0)
                        .child(
                            text(account.player_name.clone())
                                .font(rune::TextStyle::new(16.0, 750.0))
                                .color(p.text)
                                .truncate(),
                        )
                        .child(badges),
                ),
        )
        .child(actions)
}

fn device_panel(start: &DeviceCodeStart, p: &Palette) -> El {
    let code = start.user_code.clone();
    let uri = start.verification_uri.clone();
    let code_for_copy = code.clone();
    let uri_for_open = uri.clone();
    let copy_pill = row()
        .key("device-code-copy")
        .role("button")
        .label(format!("Copy sign-in code {code}"))
        .h(46.0)
        .px(16.0)
        .center()
        .gap(10.0)
        .radius(14.0)
        .fill(p.accent.alpha(if p.dark { 0.2 } else { 0.13 }))
        .border_gradient(
            1.5,
            p.accent_secondary.alpha(0.85),
            p.accent_tertiary.alpha(0.72),
        )
        .hover_border(rune::Color::WHITE.alpha(0.7))
        .press_scale(0.97)
        .shadow(3.0, 16.0, p.accent.alpha(if p.dark { 0.26 } else { 0.14 }))
        .child(rune::icon(&COPY, 17.0).color(p.accent))
        .child(
            text(code.clone())
                .font(rune::TextStyle::new(22.0, 850.0))
                .color(p.text),
        )
        .on_press_tx(move |_s: &mut AccountsWin, tx: &mut Tx| {
            tx.copy(code_for_copy.clone());
        });

    ui::elevated_card("device-flow", p)
        .w_full()
        .padding(16.0)
        .gap(12.0)
        .border_gradient(
            1.5,
            p.accent_secondary.alpha(0.82),
            p.accent_tertiary.alpha(0.66),
        )
        .shadow(5.0, 24.0, p.accent.alpha(if p.dark { 0.22 } else { 0.12 }))
        .radial_gradient(
            [0.18, 0.0],
            360.0,
            [
                (
                    0.0,
                    p.accent_secondary.alpha(if p.dark { 0.24 } else { 0.15 }),
                ),
                (0.55, p.accent.alpha(0.08)),
                (1.0, rune::Color::TRANSPARENT),
            ],
        )
        .child(
            row()
                .key("device-heading")
                .w_full()
                .gap(10.0)
                .center_y()
                .child(
                    el().size(34.0, 34.0)
                        .radius(999.0)
                        .fill(p.accent.alpha(0.18))
                        .center()
                        .child(rune::icon(&SPARKLES, 18.0).color(p.accent)),
                )
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .child(
                            text("Microsoft sign-in is ready")
                                .font(type_::SECTION)
                                .color(p.text),
                        )
                        .child(
                            text(format!("Open {uri}, then enter this one-time code."))
                                .font(type_::LABEL)
                                .color(p.secondary_text)
                                .truncate(),
                        ),
                ),
        )
        .child(
            row()
                .key("device-code-row")
                .w_full()
                .gap(12.0)
                .center_y()
                .flex_wrap()
                .child(copy_pill)
                .child(ui::spectral_button_tx(
                    "open-verify",
                    Some(&EXTERNAL_LINK),
                    "Open Microsoft Sign-In",
                    p,
                    true,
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
    let auth_busy = s.device_slot.is_some() || s.login_slot.is_some();

    let mut body = col()
        .key("accounts-window")
        .w_full()
        .h_full()
        .fill(p.window)
        .child(ui::ambient_prism_backdrop("accounts-ambient", &p, None))
        .child(
            row()
                .key("accounts-header")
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
                        .border(1.0, p.accent.alpha(0.36))
                        .center()
                        .child(rune::icon(&USER, 19.0).color(p.accent)),
                )
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .child(text("Accounts").font(type_::TITLE).color(p.text))
                        .child(
                            text("Choose the player identity Spectra launches with.")
                                .font(type_::LABEL)
                                .color(p.secondary_text)
                                .truncate(),
                        ),
                )
                .child(ui::spectral_button(
                    "add-msa-btn",
                    Some(&SPARKLES),
                    "Add Microsoft",
                    &p,
                    !auth_busy,
                    |s: &mut AccountsWin| s.start_msa_login(),
                )),
        );

    let mut composer = ui::elevated_card("account-composer", &p)
        .w_full()
        .mx(16.0)
        .padding(12.0)
        .gap(10.0)
        .child(
            row()
                .key("add-offline")
                .w_full()
                .gap(8.0)
                .center_y()
                .child(
                    el().grow(1.0).min_w(0.0).child(
                        text_input(&s.name_input, type_::BODY)
                            .key("offline-name")
                            .single_line()
                            .w_full()
                            .h(34.0)
                            .px(10.0)
                            .fill(p.surface_glass)
                            .border(1.0, p.border)
                            .radius(10.0)
                            .placeholder("Offline player name".to_owned(), p.muted_text)
                            .on_edit(|s: &mut AccountsWin| &mut s.name_input),
                    ),
                )
                .child(ui::icon_button(
                    "add-offline-btn",
                    &PLUS,
                    "Add Offline",
                    &p,
                    true,
                    |s: &mut AccountsWin| s.add_offline(),
                )),
        );
    if !s.status.is_empty() {
        composer = composer.child(
            text(s.status.clone())
                .key("accounts-status")
                .font(type_::LABEL)
                .color(
                    if s.status.contains("failed") || s.status.contains("Could not") {
                        p.danger
                    } else {
                        p.accent
                    },
                )
                .wrap(),
        );
    }
    body = body.child(composer);

    if let Some(start) = &s.device_flow {
        body = body.child(
            col()
                .key("device-flow-shell")
                .w_full()
                .px(16.0)
                .pt(10.0)
                .child(device_panel(start, &p)),
        );
    }

    let mut list = col().key("accounts-list").w_full().gap(10.0).padding(16.0);
    for account in &accounts {
        list = list.child(account_card(s, account, active.as_deref(), &p));
    }
    if accounts.is_empty() {
        list = list.child(
            ui::elevated_card("accounts-empty", &p)
                .w_full()
                .padding(18.0)
                .gap(6.0)
                .items_center()
                .child(rune::icon(&USER, 28.0).color(p.accent_secondary))
                .child(text("No players yet").font(type_::SECTION).color(p.text))
                .child(
                    text("Add an offline player or sign in with Microsoft to begin.")
                        .font(type_::BODY)
                        .color(p.secondary_text),
                ),
        );
    }
    body.child(
        list.scroll(ScrollSpec::default())
            .grow(1.0)
            .min_h(0.0)
            .w_full(),
    )
}
