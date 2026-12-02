//! Instance window page: shader packs — installed pack list plus the
//! Modrinth shader-pack browser. Same engine as the Mods page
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
        &mut s.shader_packs.list,
        &s.shared,
        &s.instance_id,
        ResourceType::ShaderPack,
    );
    if let Some(b) = s.shader_packs.browser.as_mut() {
        browser::poll(b, &s.shared);
        if b.take_installed() {
            s.shader_packs.list.mark_dirty();
        }
    }
}

pub fn view(s: &InstanceWin, p: &Palette) -> El {
    if let Some(b) = s.shader_packs.browser.as_ref() {
        return browser::view(s, p, Host::ShaderPacks, b);
    }
    let actions = vec![ui::button(
        "browse-shaderpacks",
        "Browse Modrinth",
        p,
        true,
        |s: &mut InstanceWin| {
            s.shader_packs.browser = Some(Browser::new(Provider::Modrinth(
                ResourceType::ShaderPack,
            )));
        },
    )];
    resources::view(s, p, Host::ShaderPacks, ResourceType::ShaderPack, actions)
}
