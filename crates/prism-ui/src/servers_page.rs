//! Instance window page: the multiplayer server list stored in the instance's
//! binary NBT `servers.dat`. Ported from upstream `ServersPage`, with the
//! inline name/address editor represented as an add/edit dialog.

use crate::instance_window::{InstanceWin, Page};
use crate::state::{self, Shared, TaskSlot};
use crate::ui::{self, Palette};
use prism_core::instance::Instance;
use prism_core::launch::QuickPlayTarget;
use prism_core::servers::{ServerEntry, ServerList, ServerListSnapshot};
use rune::tok::type_;
use rune::{col, el, row, text, text_input, El, ScrollSpec, TextEdit};
use std::collections::HashMap;
use std::io;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};

type LoadSlot = TaskSlot<Result<(ServerList, ServerListSnapshot), String>>;
type PingBatchHandle = Arc<Mutex<PingBatch>>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PingStatus {
    pub online: u64,
    pub max: Option<u64>,
    pub motd: Option<String>,
}

#[derive(Default)]
struct PingBatch {
    pending: usize,
    results: HashMap<String, Result<PingStatus, String>>,
}

pub struct ServerDialog {
    edit_index: Option<usize>,
    insert_position: usize,
    name: TextEdit,
    address: TextEdit,
    error: Option<String>,
}

pub struct RemoveDialog {
    index: usize,
    name: String,
}

#[derive(Default)]
pub struct State {
    pub list: Option<ServerList>,
    pub selected: Option<usize>,
    pub status: Option<String>,
    pub dialog: Option<ServerDialog>,
    pub remove_dialog: Option<RemoveDialog>,
    /// Instance root the current list was loaded for; changes reset the page.
    pub instance_root: Option<PathBuf>,
    snapshot: Option<ServerListSnapshot>,
    load: Option<LoadSlot>,
    load_attempted: bool,
    was_active: bool,
    ping_batch: Option<PingBatchHandle>,
}

fn batch_lock(batch: &PingBatchHandle) -> MutexGuard<'_, PingBatch> {
    batch
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn current_instance(s: &InstanceWin) -> io::Result<Instance> {
    state::lock(&s.shared)
        .instances
        .get(&s.instance_id)
        .filter(|instance| instance.root.join("instance.cfg").is_file())
        .cloned()
        .ok_or_else(|| io::Error::other("The instance no longer exists"))
}

fn game_root(s: &InstanceWin) -> Option<PathBuf> {
    state::lock(&s.shared)
        .instances
        .get(&s.instance_id)
        .map(|instance| instance.game_root())
}

fn start_load(s: &mut InstanceWin) {
    if s.servers.load.is_some() {
        return;
    }
    s.servers.load_attempted = true;
    let Ok(instance) = current_instance(s) else {
        s.servers.list = None;
        s.servers.status = Some("The instance no longer exists".into());
        return;
    };
    let root = instance.game_root();
    let slot = state::task_slot::<Result<(ServerList, ServerListSnapshot), String>>();
    s.servers.load = Some(slot.clone());
    let runtime = state::lock(&s.shared).runtime.clone();
    let handle = s.shared.clone();
    runtime.handle().spawn_blocking(move || {
        let result = ServerListSnapshot::load(&root)
            .map_err(|error| format!("Could not load servers.dat: {error}"));
        *state::slot_lock(&slot) = Some(result);
        state::wake(&handle);
    });
}

fn start_ping(s: &mut InstanceWin) {
    let Some(list) = &s.servers.list else {
        return;
    };
    let addresses: Vec<String> = list
        .entries
        .iter()
        .map(|entry| entry.address.trim().to_string())
        .filter(|address| !address.is_empty())
        .collect();
    let batch = Arc::new(Mutex::new(PingBatch {
        pending: addresses.len(),
        results: HashMap::new(),
    }));
    s.servers.ping_batch = Some(batch.clone());
    if addresses.is_empty() {
        return;
    }
    let runtime = state::lock(&s.shared).runtime.clone();
    for address in addresses {
        let batch = batch.clone();
        let handle = s.shared.clone();
        let result_address = address.clone();
        runtime.spawn(async move {
            let result = match QuickPlayTarget::parse_server(&address) {
                Ok(QuickPlayTarget::Multiplayer { host, port }) => ping_server(&host, port).await,
                Ok(QuickPlayTarget::Singleplayer { .. }) => unreachable!(),
                Err(error) => Err(error),
            };
            {
                let mut batch = batch_lock(&batch);
                batch.results.insert(result_address, result);
                batch.pending = batch.pending.saturating_sub(1);
            }
            state::wake(&handle);
        });
    }
}

fn clamp_selection(servers: &mut State) {
    let len = servers.list.as_ref().map_or(0, |list| list.entries.len());
    servers.selected = match servers.selected {
        Some(index) if len != 0 => Some(index.min(len - 1)),
        _ => None,
    };
}

/// Save through the snapshot guard. If the game or another launcher process
/// changed `servers.dat` since the page loaded, the external version wins and
/// the in-memory edit is discarded, mirroring upstream's file-watcher model.
fn persist(s: &mut InstanceWin, success: &str) -> bool {
    let Some(root) = game_root(s) else {
        s.servers.status = Some("The instance no longer exists".into());
        return false;
    };
    if state::lock(&s.shared).is_running(&s.instance_id) {
        s.servers.status = Some("Stop Minecraft before changing the server list".into());
        return false;
    }
    let servers = &mut s.servers;
    let (Some(list), Some(snapshot)) = (servers.list.as_mut(), servers.snapshot.as_mut()) else {
        servers.status = Some("The server list has not loaded yet".into());
        return false;
    };
    match snapshot.save_or_reload(&root, list) {
        Ok(false) => {
            clamp_selection(servers);
            servers.status = Some(success.into());
            true
        }
        Ok(true) => {
            clamp_selection(servers);
            servers.status = Some(
                "servers.dat changed outside the launcher; the external version was reloaded"
                    .into(),
            );
            false
        }
        Err(error) => {
            servers.status = Some(format!("Could not save servers.dat: {error}"));
            false
        }
    }
}

fn show_add_dialog(s: &mut InstanceWin) {
    let len = s.servers.list.as_ref().map_or(0, |list| list.entries.len());
    let insert_position = s.servers.selected.map_or(len, |index| (index + 1).min(len));
    let mut name = TextEdit::new("Minecraft Server");
    name.focused = true;
    s.servers.dialog = Some(ServerDialog {
        edit_index: None,
        insert_position,
        name,
        address: TextEdit::new(""),
        error: None,
    });
}

fn show_edit_dialog(s: &mut InstanceWin, index: usize) {
    let Some(entry) = s
        .servers
        .list
        .as_ref()
        .and_then(|list| list.entries.get(index))
    else {
        return;
    };
    let mut name = TextEdit::new(entry.name.clone());
    name.focused = true;
    s.servers.dialog = Some(ServerDialog {
        edit_index: Some(index),
        insert_position: index,
        name,
        address: TextEdit::new(entry.address.clone()),
        error: None,
    });
}

fn apply_dialog(s: &mut InstanceWin) {
    let Some(dialog) = s.servers.dialog.take() else {
        return;
    };
    let name = dialog.name.text.trim().to_string();
    let address = dialog.address.text.trim().to_string();
    let validation = if name.is_empty() {
        Some("Enter a server name.".to_string())
    } else if address.is_empty() {
        Some("Enter a server address.".to_string())
    } else if let Err(error) = QuickPlayTarget::parse_server(&address) {
        Some(format!("Invalid server address: {error}"))
    } else {
        None
    };
    if let Some(error) = validation {
        let mut dialog = dialog;
        dialog.error = Some(error);
        s.servers.dialog = Some(dialog);
        return;
    }

    let edited = {
        let Some(list) = s.servers.list.as_mut() else {
            s.servers.status = Some("The server list has not loaded yet".into());
            return;
        };
        match dialog.edit_index {
            Some(index) if index < list.entries.len() => {
                let entry = &mut list.entries[index];
                entry.name = name;
                entry.address = address;
                Some((index, "Server updated"))
            }
            Some(_) => None,
            None => {
                let position = dialog.insert_position.min(list.entries.len());
                list.entries.insert(
                    position,
                    ServerEntry {
                        name,
                        address,
                        ..Default::default()
                    },
                );
                Some((position, "Server added"))
            }
        }
    };
    let Some((index, message)) = edited else {
        s.servers.status = Some("The selected server no longer exists".into());
        return;
    };
    s.servers.selected = Some(index);
    persist(s, message);
}

fn move_server(s: &mut InstanceWin, index: usize, down: bool) {
    let Some(list) = s.servers.list.as_mut() else {
        return;
    };
    let target = if down {
        index
            .checked_add(1)
            .filter(|target| *target < list.entries.len())
    } else {
        index.checked_sub(1)
    };
    let Some(target) = target else {
        return;
    };
    list.entries.swap(index, target);
    s.servers.selected = Some(target);
    persist(s, "Server moved");
}

fn remove_server(s: &mut InstanceWin, index: usize) {
    let removed = {
        let Some(list) = s.servers.list.as_mut() else {
            return;
        };
        if index >= list.entries.len() {
            return;
        }
        list.entries.remove(index);
        if s.servers.selected == Some(index) {
            s.servers.selected = if list.entries.is_empty() {
                None
            } else {
                Some(index.min(list.entries.len() - 1))
            };
        } else if s.servers.selected.is_some_and(|selected| selected > index) {
            s.servers.selected = s.servers.selected.map(|selected| selected - 1);
        }
        true
    };
    if removed {
        persist(s, "Server removed");
    }
}

fn join_server(s: &mut InstanceWin, index: usize) {
    let Some(address) = s
        .servers
        .list
        .as_ref()
        .and_then(|list| list.entries.get(index))
        .map(|entry| entry.address.clone())
    else {
        return;
    };
    match QuickPlayTarget::parse_server(&address) {
        Ok(target @ QuickPlayTarget::Multiplayer { .. }) => {
            let id = s.instance_id.clone();
            Shared::start_launch_with(&s.shared, &id, Some(target));
        }
        Ok(QuickPlayTarget::Singleplayer { .. }) => unreachable!(),
        Err(error) => {
            s.servers.status = Some(format!("Invalid server address: {error}"));
        }
    }
}

pub fn poll(s: &mut InstanceWin) {
    let root = {
        let shared = state::lock(&s.shared);
        shared
            .instances
            .get(&s.instance_id)
            .map(|instance| instance.root.clone())
    };
    if s.servers.instance_root != root {
        s.servers = State {
            instance_root: root,
            ..Default::default()
        };
    }

    let finished = s
        .servers
        .load
        .as_ref()
        .and_then(|slot| state::slot_lock(slot).take());
    if let Some(result) = finished {
        s.servers.load = None;
        match result {
            Ok((list, snapshot)) => {
                s.servers.snapshot = Some(snapshot);
                s.servers.list = Some(list);
                s.servers.status = None;
                clamp_selection(&mut s.servers);
                start_ping(s);
            }
            Err(error) => {
                s.servers.snapshot = None;
                s.servers.list = None;
                s.servers.status = Some(error);
            }
        }
    }

    let active = s.page == Page::Servers;
    if active && !s.servers.was_active && s.servers.list.is_some() {
        // Upstream pings every time the page is opened.
        start_ping(s);
    }
    if active
        && s.servers.instance_root.is_some()
        && !s.servers.load_attempted
        && s.servers.load.is_none()
    {
        start_load(s);
    }
    s.servers.was_active = active;
}

// -- Server List Ping ---------------------------------------------------------

fn write_varint(out: &mut Vec<u8>, mut value: u32) {
    loop {
        let mut byte = (value & 0x7f) as u8;
        value >>= 7;
        if value != 0 {
            byte |= 0x80;
        }
        out.push(byte);
        if value == 0 {
            break;
        }
    }
}

fn packet(id: u32, payload: &[u8]) -> Vec<u8> {
    let mut body = Vec::new();
    write_varint(&mut body, id);
    body.extend_from_slice(payload);
    let mut out = Vec::new();
    write_varint(&mut out, body.len() as u32);
    out.extend_from_slice(&body);
    out
}

fn handshake_packet(host: &str, port: u16) -> Result<Vec<u8>, String> {
    if host.len() > 32_767 {
        return Err("server host name is too long".into());
    }
    let mut payload = Vec::new();
    // Protocol 47 (Minecraft 1.8) is enough for the status protocol and is
    // accepted by both old and modern servers for a Server List Ping.
    write_varint(&mut payload, 47);
    write_varint(&mut payload, host.len() as u32);
    payload.extend_from_slice(host.as_bytes());
    payload.extend_from_slice(&port.to_be_bytes());
    write_varint(&mut payload, 1);
    Ok(packet(0, &payload))
}

async fn read_varint<S>(stream: &mut S) -> Result<u32, String>
where
    S: AsyncRead + Unpin,
{
    let mut value = 0u32;
    for shift in (0..35).step_by(7) {
        let mut byte = [0u8];
        stream
            .read_exact(&mut byte)
            .await
            .map_err(|error| format!("could not read server response: {error}"))?;
        value |= u32::from(byte[0] & 0x7f) << shift;
        if byte[0] & 0x80 == 0 {
            return Ok(value);
        }
    }
    Err("server sent an invalid VarInt".into())
}

fn chat_text(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::String(text) => text.clone(),
        serde_json::Value::Array(parts) => parts.iter().map(chat_text).collect(),
        serde_json::Value::Object(map) => {
            let mut out = map
                .get("text")
                .and_then(|text| text.as_str())
                .unwrap_or_default()
                .to_string();
            if let Some(extra) = map.get("extra").and_then(|extra| extra.as_array()) {
                out.push_str(&extra.iter().map(chat_text).collect::<String>());
            }
            out
        }
        _ => String::new(),
    }
}

fn parse_status_json(bytes: &[u8]) -> Result<PingStatus, String> {
    let json: serde_json::Value = serde_json::from_slice(bytes)
        .map_err(|error| format!("server sent invalid status JSON: {error}"))?;
    let players = json
        .get("players")
        .and_then(|players| players.as_object())
        .ok_or_else(|| "server status has no players object".to_string())?;
    let online = players
        .get("online")
        .and_then(|online| online.as_u64())
        .ok_or_else(|| "server status has no online player count".to_string())?;
    let max = players.get("max").and_then(|max| max.as_u64());
    let motd = json
        .get("description")
        .map(chat_text)
        .filter(|motd| !motd.trim().is_empty());
    Ok(PingStatus { online, max, motd })
}

async fn ping_inner(host: &str, port: u16) -> Result<PingStatus, String> {
    let mut stream = tokio::net::TcpStream::connect((host, port))
        .await
        .map_err(|error| format!("connect failed: {error}"))?;
    let handshake = handshake_packet(host, port)?;
    stream
        .write_all(&handshake)
        .await
        .map_err(|error| format!("handshake failed: {error}"))?;
    stream
        .write_all(&packet(0, &[]))
        .await
        .map_err(|error| format!("status request failed: {error}"))?;
    stream
        .flush()
        .await
        .map_err(|error| format!("status request failed: {error}"))?;

    let packet_len = read_varint(&mut stream).await?;
    if packet_len == 0 || packet_len > 1024 * 1024 {
        return Err("server sent an invalid response length".into());
    }
    let packet_id = read_varint(&mut stream).await?;
    if packet_id != 0 {
        return Err(format!("server sent unexpected packet {packet_id}"));
    }
    let json_len = read_varint(&mut stream).await?;
    if json_len == 0 || json_len > 1024 * 1024 {
        return Err("server sent an invalid status length".into());
    }
    let mut json = vec![0u8; json_len as usize];
    stream
        .read_exact(&mut json)
        .await
        .map_err(|error| format!("could not read server status: {error}"))?;
    parse_status_json(&json)
}

async fn ping_server(host: &str, port: u16) -> Result<PingStatus, String> {
    match tokio::time::timeout(Duration::from_secs(5), ping_inner(host, port)).await {
        Ok(result) => result,
        Err(_) => Err("ping timed out".into()),
    }
}

// -- view ---------------------------------------------------------------------

fn ping_display<'a>(
    result: Option<&'a Result<PingStatus, String>>,
    pending: bool,
) -> (String, Option<String>) {
    match result {
        Some(Ok(status)) => {
            let players = match status.max {
                Some(max) => format!("{}/{}", status.online, max),
                None => format!("{} online", status.online),
            };
            (players, status.motd.clone())
        }
        Some(Err(_)) => ("Offline".into(), None),
        None if pending => ("…".into(), None),
        None => ("Unknown".into(), None),
    }
}

fn decode_base64(input: &str) -> Option<Vec<u8>> {
    let input = input.trim();
    let input = if input.starts_with("data:") {
        input.rsplit_once(',')?.1
    } else {
        input
    };
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut acc = 0u32;
    let mut bits = 0u32;
    for byte in input.bytes() {
        if byte.is_ascii_whitespace() {
            continue;
        }
        if byte == b'=' {
            break;
        }
        let value = match byte {
            b'A'..=b'Z' => u32::from(byte - b'A'),
            b'a'..=b'z' => u32::from(byte - b'a') + 26,
            b'0'..=b'9' => u32::from(byte - b'0') + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        acc = ((acc << 6) | value) & 0x1fff;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    (!out.is_empty()).then_some(out)
}

fn server_thumbnail(
    index: usize,
    entry: &ServerEntry,
    cache: Option<&rune::ImageCache>,
    p: &Palette,
) -> El {
    let decoded = entry
        .icon
        .as_deref()
        .filter(|icon| icon.len() <= 128 * 1024)
        .and_then(decode_base64);
    if let (Some(cache), Some(bytes)) = (cache, decoded) {
        let image = cache.load_scaled(bytes, 48.0, 2.0);
        el().key(format!("server-icon-image-{index}"))
            .size(48.0, 48.0)
            .radius(10.0)
            .clip_rounded(10.0)
            .fill(p.panel)
            .pixels(image.pixels())
    } else {
        ui::procedural_instance_art(&entry.name, "Server", false, 48.0, p)
    }
}

fn address_chip(index: usize, address: &str, p: &Palette) -> El {
    row()
        .key(format!("server-address-chip-{index}"))
        .h(20.0)
        .px(8.0)
        .center_y()
        .radius(999.0)
        .fill(p.panel.alpha(if p.dark { 0.72 } else { 0.9 }))
        .border(1.0, p.border)
        .child(
            text(address.to_string())
                .font(type_::MONO_CAPTION)
                .color(p.secondary_text)
                .truncate(),
        )
}

fn server_card(
    index: usize,
    entry: &ServerEntry,
    selected: bool,
    join_enabled: bool,
    online: String,
    motd: Option<String>,
    cache: Option<&rune::ImageCache>,
    p: &Palette,
) -> El {
    let online_tint = if online == "Offline" {
        p.danger
    } else if online == "Unknown" || online == "…" {
        p.muted_text
    } else {
        p.success
    };
    let mut meta = col()
        .key(format!("server-card-meta-{index}"))
        .grow(1.0)
        .min_w(0.0)
        .gap(5.0)
        .child(
            text(entry.name.clone())
                .font(type_::TITLE)
                .color(p.text)
                .truncate(),
        )
        .child(
            row()
                .key(format!("server-card-badges-{index}"))
                .gap(6.0)
                .items_center()
                .child(address_chip(index, &entry.address, p))
                .child(ui::icon_pill_badge(
                    &crate::icons::GLOBE,
                    online,
                    online_tint,
                    p,
                )),
        );
    if let Some(motd) = motd.filter(|motd| !motd.trim().is_empty()) {
        meta = meta.child(
            text(motd)
                .font(type_::LABEL)
                .color(p.secondary_text)
                .truncate(),
        );
    } else {
        meta = meta.child(
            text("Ready for one-click multiplayer adventures")
                .font(type_::LABEL)
                .color(p.muted_text)
                .truncate(),
        );
    }

    let join = ui::spectral_button(
        format!("join-server-card-{index}"),
        Some(&crate::icons::PLAY),
        "Join",
        p,
        join_enabled,
        move |s: &mut InstanceWin| {
            join_server(s, index);
        },
    );
    let mut card = ui::elevated_card(format!("server-card-{index}"), p)
        .role("button")
        .label(format!("Join {} at {}", entry.name, entry.address))
        .w_full()
        .radius(12.0)
        .press_scale(0.98)
        .on_press(move |s: &mut InstanceWin| {
            s.servers.selected = Some(index);
        })
        .child(
            row()
                .key(format!("server-card-layout-{index}"))
                .w_full()
                .padding(12.0)
                .gap(12.0)
                .items_center()
                .child(server_thumbnail(index, entry, cache, p))
                .child(meta)
                .child(join),
        );
    if selected {
        card = card.border(1.5, p.accent).shadow(
            7.0,
            22.0,
            p.accent.alpha(if p.dark { 0.22 } else { 0.12 }),
        );
    }
    card
}

fn empty_servers_card(p: &Palette) -> El {
    ui::elevated_card("servers-empty-card", p)
        .w_full()
        .radius(12.0)
        .padding(24.0)
        .gap(8.0)
        .items_center()
        .child(rune::icon(&crate::icons::GLOBE, 30.0).color(p.accent))
        .child(
            text("No servers saved yet")
                .font(type_::TITLE)
                .color(p.text),
        )
        .child(
            text("No servers saved yet — add your favorite multiplayer realm!")
                .font(type_::BODY)
                .color(p.secondary_text)
                .wrap(),
        )
}

fn edit_dialog(dialog: &ServerDialog, p: &Palette) -> El {
    let title = if dialog.edit_index.is_some() {
        "Edit Server"
    } else {
        "Add Server"
    };
    let mut content = col()
        .key("server-dialog")
        .gap(10.0)
        .child(text(title).font(type_::TITLE).color(p.text))
        .child(text("Name").font(type_::LABEL).color(p.secondary_text))
        .child(
            text_input(&dialog.name, type_::BODY)
                .key("server-dialog-name")
                .single_line()
                .w_full()
                .h(30.0)
                .px(6.0)
                .border(1.0, p.border)
                .radius(6.0)
                .placeholder("Minecraft Server", p.muted_text)
                .on_edit(|s: &mut InstanceWin| match s.servers.dialog.as_mut() {
                    Some(dialog) => &mut dialog.name,
                    None => unreachable!(),
                }),
        )
        .child(text("Address").font(type_::LABEL).color(p.secondary_text))
        .child(
            text_input(&dialog.address, type_::BODY)
                .key("server-dialog-address")
                .single_line()
                .w_full()
                .h(30.0)
                .px(6.0)
                .border(1.0, p.border)
                .radius(6.0)
                .placeholder("example.org:25565", p.muted_text)
                .on_edit(|s: &mut InstanceWin| match s.servers.dialog.as_mut() {
                    Some(dialog) => &mut dialog.address,
                    None => unreachable!(),
                }),
        );
    if let Some(error) = &dialog.error {
        content = content.child(text(error.clone()).font(type_::LABEL).color(p.danger));
    }
    content.child(
        row()
            .key("server-dialog-buttons")
            .w_full()
            .justify_end()
            .gap(8.0)
            .child(ui::button(
                "cancel-server-edit",
                "Cancel",
                p,
                true,
                |s: &mut InstanceWin| {
                    s.servers.dialog = None;
                },
            ))
            .child(ui::button(
                "confirm-server-edit",
                title,
                p,
                true,
                apply_dialog,
            )),
    )
}

fn remove_dialog(dialog: &RemoveDialog, p: &Palette) -> El {
    let index = dialog.index;
    col()
        .key("server-remove-dialog")
        .gap(10.0)
        .child(text("Confirm Removal").font(type_::TITLE).color(p.text))
        .child(
            text(format!(
                "You are about to remove {:?}.\nThis is permanent and the server will be gone from your list forever (A LONG TIME).\n\nAre you sure?",
                dialog.name
            ))
            .font(type_::BODY)
            .color(p.text),
        )
        .child(
            row()
                .key("server-remove-buttons")
                .w_full()
                .justify_end()
                .gap(8.0)
                .child(ui::button("cancel-server-remove", "Cancel", p, true, |s: &mut InstanceWin| {
                    s.servers.remove_dialog = None;
                }))
                .child(ui::button("confirm-server-remove", "Remove", p, true, move |s: &mut InstanceWin| {
                    s.servers.remove_dialog = None;
                    remove_server(s, index);
                })),
        )
}

fn servers_body(s: &InstanceWin, p: &Palette) -> El {
    let shared = state::lock(&s.shared);
    let instance = shared.instances.get(&s.instance_id).cloned();
    let running = shared.is_running(&s.instance_id);
    drop(shared);

    let Some(instance) = instance else {
        return col()
            .key("servers-body")
            .grow(1.0)
            .min_w(0.0)
            .h_full()
            .center()
            .child(
                text("The instance no longer exists.")
                    .font(type_::BODY)
                    .color(p.muted_text),
            );
    };
    if instance.is_external() {
        return col()
            .key("servers-body")
            .grow(1.0)
            .min_w(0.0)
            .h_full()
            .center()
            .child(
                text(format!(
                    "This page is not available for {} instances.",
                    instance.kind_label()
                ))
                .font(type_::BODY)
                .color(p.muted_text),
            );
    }

    let list = s.servers.list.as_ref();
    let len = list.map_or(0, |list| list.entries.len());
    let selected = s.servers.selected.filter(|index| *index < len);
    let selected_entry = selected.and_then(|index| list.and_then(|list| list.entries.get(index)));
    let editable = !running && selected.is_some();
    // Java quick-connect is always representable here: modern profiles use
    // quickPlayMultiplayer and prism-core falls back to --server/--port for
    // older profiles. External instances are rejected above.
    let join_enabled = editable
        && selected_entry.is_some_and(|entry| {
            matches!(
                QuickPlayTarget::parse_server(&entry.address),
                Ok(QuickPlayTarget::Multiplayer { .. })
            )
        });
    let can_move_up = editable && selected.is_some_and(|index| index > 0);
    let can_move_down = editable && selected.is_some_and(|index| index + 1 < len);

    let mut strip_top = Vec::new();
    strip_top.push(ui::icon_strip_button(
        "server-add",
        &crate::icons::PLUS,
        "Add",
        p,
        !running && s.servers.list.is_some(),
        |s: &mut InstanceWin| {
            show_add_dialog(s);
        },
    ));
    {
        let index = selected.unwrap_or_default();
        strip_top.push(ui::icon_strip_button(
            "server-edit",
            &crate::icons::PENCIL,
            "Edit",
            p,
            editable,
            move |s: &mut InstanceWin| {
                show_edit_dialog(s, index);
            },
        ));
    }
    {
        let index = selected.unwrap_or_default();
        let name = selected_entry
            .map(|entry| entry.name.clone())
            .unwrap_or_default();
        strip_top.push(ui::icon_strip_button(
            "server-remove",
            &crate::icons::TRASH,
            "Remove",
            p,
            editable,
            move |s: &mut InstanceWin| {
                s.servers.remove_dialog = Some(RemoveDialog {
                    index,
                    name: name.clone(),
                });
            },
        ));
    }
    {
        let index = selected.unwrap_or_default();
        strip_top.push(ui::icon_strip_button(
            "server-move-up",
            &crate::icons::ARROW_UP,
            "Move Up",
            p,
            can_move_up,
            move |s: &mut InstanceWin| {
                move_server(s, index, false);
            },
        ));
    }
    {
        let index = selected.unwrap_or_default();
        strip_top.push(ui::icon_strip_button(
            "server-move-down",
            &crate::icons::ARROW_DOWN,
            "Move Down",
            p,
            can_move_down,
            move |s: &mut InstanceWin| {
                move_server(s, index, true);
            },
        ));
    }
    {
        let index = selected.unwrap_or_default();
        strip_top.push(ui::icon_strip_button(
            "server-join",
            &crate::icons::PLAY,
            "Join",
            p,
            join_enabled,
            move |s: &mut InstanceWin| {
                join_server(s, index);
            },
        ));
    }
    strip_top.push(ui::strip_separator(p));
    strip_top.push(ui::icon_strip_button(
        "server-refresh",
        &crate::icons::REFRESH,
        "Refresh",
        p,
        true,
        |s: &mut InstanceWin| {
            if s.servers.list.is_some() {
                start_ping(s);
            } else {
                s.servers.load_attempted = false;
                start_load(s);
            }
        },
    ));

    let dat_path = instance.game_root().join("servers.dat");
    let mut central = col()
        .key("servers-central")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .child(
            row()
                .key("servers-caption")
                .w_full()
                .px(12.0)
                .py(8.0)
                .child(
                    text(dat_path.display().to_string())
                        .font(type_::MONO_CAPTION)
                        .color(p.muted_text)
                        .truncate(),
                ),
        );
    if running {
        central = central.child(
            text("Minecraft is running; the server list is read-only.")
                .font(type_::LABEL)
                .color(p.secondary_text)
                .px(12.0),
        );
    }
    if let Some(status) = &s.servers.status {
        central = central.child(
            text(status.clone())
                .font(type_::LABEL)
                .color(p.secondary_text)
                .px(12.0),
        );
    }

    let (pending, results) = s
        .servers
        .ping_batch
        .as_ref()
        .map(|batch| {
            let batch = batch_lock(batch);
            (batch.pending, batch.results.clone())
        })
        .unwrap_or_default();
    let mut rows = col().key("server-rows").gap(6.0).px(12.0).py(8.0).w_full();
    match list {
        None if s.servers.load.is_some() || !s.servers.load_attempted => {
            rows = rows.child(
                text("Loading servers…")
                    .font(type_::BODY)
                    .color(p.muted_text),
            );
        }
        None => {
            rows = rows.child(
                text("Could not load servers.dat. Use Refresh to try again.")
                    .font(type_::BODY)
                    .color(p.danger),
            );
        }
        Some(list) if list.entries.is_empty() => {
            rows = rows.child(empty_servers_card(p));
        }
        Some(list) => {
            for (index, entry) in list.entries.iter().enumerate() {
                let result = results.get(entry.address.trim());
                let (online, motd) = ping_display(result, pending != 0);
                let card_join_enabled = !running
                    && matches!(
                        QuickPlayTarget::parse_server(&entry.address),
                        Ok(QuickPlayTarget::Multiplayer { .. })
                    );
                rows = rows.child(server_card(
                    index,
                    entry,
                    selected == Some(index),
                    card_join_enabled,
                    online,
                    motd,
                    s.cache.as_ref(),
                    p,
                ));
            }
        }
    }
    central = central.child(
        rows.scroll(ScrollSpec::default())
            .grow(1.0)
            .min_h(0.0)
            .w_full(),
    );

    row()
        .key("servers-body-strip-layout")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .child(central)
        .child(ui::action_strip("servers-strip", p, strip_top, Vec::new()))
}

pub fn view(s: &InstanceWin, p: &Palette) -> El {
    let mut root = col()
        .key("servers-page")
        .w_full()
        .h_full()
        .min_h(0.0)
        .child(servers_body(s, p).grow(1.0).min_h(0.0));
    if let Some(dialog) = &s.servers.dialog {
        root = root.child(
            ui::modal_backdrop::<InstanceWin>(
                edit_dialog(dialog, p),
                p,
                420.0,
                |s: &mut InstanceWin| {
                    s.servers.dialog = None;
                },
            )
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)),
        );
    }
    if let Some(dialog) = &s.servers.remove_dialog {
        root = root.child(
            ui::modal_backdrop::<InstanceWin>(
                remove_dialog(dialog, p),
                p,
                430.0,
                |s: &mut InstanceWin| {
                    s.servers.remove_dialog = None;
                },
            )
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)),
        );
    }
    root
}

#[cfg(test)]
mod tests {
    use super::*;
    use prism_core::nbt::Tag;
    use prism_core::servers::ResourcePackPolicy;

    #[test]
    fn servers_dat_round_trips_after_page_style_edits() {
        let mut list = ServerList {
            extra: vec![("futureRoot".into(), Tag::Int(7))],
            entries: vec![
                ServerEntry {
                    name: "Alpha".into(),
                    address: "alpha.example.org".into(),
                    icon: Some("icon-data".into()),
                    accept_textures: ResourcePackPolicy::Enabled,
                    extra: vec![("hidden".into(), Tag::Byte(1))],
                },
                ServerEntry {
                    name: "Beta".into(),
                    address: "beta.example.org:25566".into(),
                    ..Default::default()
                },
            ],
        };
        list.entries.swap(0, 1);
        list.entries[1].address = "alpha.example.org:25565".into();
        list.entries.insert(
            1,
            ServerEntry {
                name: "Inserted".into(),
                address: "localhost".into(),
                ..Default::default()
            },
        );
        list.entries.remove(0);

        let bytes = list.to_bytes().unwrap();
        let decoded = ServerList::from_bytes(&bytes).unwrap();
        assert_eq!(decoded, list);
        assert_eq!(
            decoded
                .entries
                .iter()
                .map(|entry| entry.name.as_str())
                .collect::<Vec<_>>(),
            ["Inserted", "Alpha"]
        );
        assert_eq!(decoded.entries[1].icon.as_deref(), Some("icon-data"));
        assert_eq!(
            decoded.entries[1].accept_textures,
            ResourcePackPolicy::Enabled
        );
    }

    #[test]
    fn packet_and_varint_encoding_match_server_list_ping() {
        let mut encoded = Vec::new();
        write_varint(&mut encoded, 0);
        assert_eq!(encoded, [0]);
        encoded.clear();
        write_varint(&mut encoded, 127);
        assert_eq!(encoded, [0x7f]);
        encoded.clear();
        write_varint(&mut encoded, 128);
        assert_eq!(encoded, [0x80, 0x01]);
        assert_eq!(packet(0, &[]), [1, 0]);
        let handshake = handshake_packet("localhost", 25565).unwrap();
        assert_eq!(handshake[0] as usize, handshake.len() - 1);
        assert_eq!(handshake[1], 0);
    }

    #[test]
    fn status_json_extracts_players_and_chat_motd() {
        let status = parse_status_json(
            br#"{
                "players": {"online": 3, "max": 20},
                "description": {"text": "Hello ", "extra": [{"text": "world"}]}
            }"#,
        )
        .unwrap();
        assert_eq!(
            status,
            PingStatus {
                online: 3,
                max: Some(20),
                motd: Some("Hello world".into()),
            }
        );
        let legacy =
            parse_status_json(br#"{"players": {"online": 1}, "description": "plain motd"}"#)
                .unwrap();
        assert_eq!(legacy.motd.as_deref(), Some("plain motd"));
        assert!(parse_status_json(br#"{"description":"missing players"}"#).is_err());
    }
}
