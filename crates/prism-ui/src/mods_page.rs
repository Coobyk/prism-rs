//! Instance window page: mods — installed mod list with enable/disable,
//! delete and open-folder, update checks, the Modrinth/CurseForge mod
//! browser, and the export-mod-list dialog. Ported from
//! `legacy/instance_window.rs` (`render_resources_page` with
//! `ResourceType::Mod`, `render_mod_updates`, `render_mod_browser`) and
//! `legacy/mod_list_dialog.rs`.

pub(crate) mod browser;
pub(crate) mod modlist;
pub(crate) mod resources;
pub(crate) mod updates;

use crate::instance_window::InstanceWin;
use crate::mods_page::browser::{Browser, Provider};
use crate::mods_page::resources::{Host, ListState};
use crate::ui::{self, Palette};
use prism_core::modplatform::ResourceType;
use rune::El;

#[derive(Default)]
pub struct State {
    pub list: ListState,
    pub browser: Option<Browser>,
    pub updates: Option<updates::State>,
    pub export: Option<modlist::State>,
}

pub fn poll(s: &mut InstanceWin) {
    resources::poll(&mut s.mods.list, &s.shared, &s.instance_id, ResourceType::Mod);
    if let Some(b) = s.mods.browser.as_mut() {
        browser::poll(b, &s.shared);
        if b.take_installed() {
            s.mods.list.mark_dirty();
        }
    }
    if let Some(u) = s.mods.updates.as_mut() {
        updates::poll(u, &s.shared);
    }
    if let Some(e) = s.mods.export.as_mut() {
        modlist::poll(e, &s.shared);
    }
}

/// Toolbar buttons specific to the Mods page (legacy header actions plus the
/// Modrinth browser entry that was a sidebar page in GPUI).
fn mod_actions(s: &InstanceWin, p: &Palette) -> Vec<El> {
    let updates_busy = s.mods.updates.as_ref().is_some_and(|u| u.busy);
    vec![
        ui::button("browse-modrinth", "Browse Modrinth", p, true, |s: &mut InstanceWin| {
            s.mods.browser = Some(Browser::new(Provider::Modrinth(ResourceType::Mod)));
        }),
        ui::button("browse-curseforge", "Browse CurseForge", p, true, |s: &mut InstanceWin| {
            s.mods.browser = Some(Browser::new(Provider::CurseForge));
        }),
        ui::button("check-mod-updates", "Check for Updates", p, !updates_busy, |s: &mut InstanceWin| {
            s.mods.updates = Some(updates::State::default());
            let shared = s.shared.clone();
            let id = s.instance_id.clone();
            if let Some(u) = s.mods.updates.as_mut() {
                updates::start_check(u, &shared, &id);
            }
        }),
        ui::button("export-mod-list", "Export Mod List", p, true, |s: &mut InstanceWin| {
            modlist::open(s);
        }),
    ]
}

pub fn view(s: &InstanceWin, p: &Palette) -> El {
    if let Some(b) = s.mods.browser.as_ref() {
        return browser::view(s, p, Host::Mods, b);
    }
    if let Some(u) = s.mods.updates.as_ref() {
        return updates::view(s, p, u);
    }
    let body = resources::view(s, p, Host::Mods, ResourceType::Mod, mod_actions(s, p));
    if s.mods.export.is_some() {
        let mut layer = Vec::new();
        if let Some(card) = modlist::view(s, p) {
            layer.push(ui::modal_backdrop::<InstanceWin>(card, p, 580.0, |s: &mut InstanceWin| {
                s.mods.export = None;
            }));
        }
        return rune_kit::root(body, layer);
    }
    body
}
