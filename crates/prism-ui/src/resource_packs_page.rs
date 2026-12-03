//! Instance window page: resource packs — installed pack list plus the
//! Modrinth resource-pack browser. Same engine as the Mods page
//! (`mods_page::resources` / `mods_page::browser`).

use crate::instance_window::InstanceWin;
use crate::mods_page::browser::{self, Browser, Provider};
use crate::mods_page::resources::{self, Host, ListState};
use crate::ui::{self, Palette};
use prism_core::modplatform::ResourceType;
use rune::El;

#[derive(Default)]
pub struct State {
    pub list: ListState,
    pub browser: Option<Browser>,
}

pub fn poll(s: &mut InstanceWin) {
    resources::poll(
        &mut s.resource_packs.list,
        &s.shared,
        &s.instance_id,
        ResourceType::ResourcePack,
    );
    if let Some(b) = s.resource_packs.browser.as_mut() {
        browser::poll(b, &s.shared);
        if b.take_installed() {
            s.resource_packs.list.mark_dirty();
        }
    }
}

pub fn view(s: &InstanceWin, p: &Palette) -> El {
    if let Some(b) = s.resource_packs.browser.as_ref() {
        return browser::view(s, p, Host::ResourcePacks, b);
    }
    // RUNE-PORT: resource packs only have a Modrinth browser (no update
    // check or list export exists for them), so the strip's top group is a
    // single download action.
    let actions = vec![ui::strip_button(
        "browse-resourcepacks",
        "Download Resource Packs",
        p,
        true,
        |s: &mut InstanceWin| {
            s.resource_packs.browser = Some(Browser::new(Provider::Modrinth(
                ResourceType::ResourcePack,
            )));
        },
    )];
    resources::view(s, p, Host::ResourcePacks, ResourceType::ResourcePack, actions, Vec::new())
}
