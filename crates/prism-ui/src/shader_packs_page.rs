//! Instance window page: shader packs — installed pack list plus the
//! Modrinth shader-pack browser. Same engine as the Mods page
//! (`mods_page::resources` / `mods_page::browser`).

use crate::instance_window::InstanceWin;
use crate::mods_page::browser::{self, Browser, Provider};
use crate::mods_page::resources::{self, Host, ListState};
use crate::resource_packs_page::{pack_badges, pack_hero};
use crate::ui::{self, Palette};
use prism_core::modplatform::ResourceType;
use rune::{col, El};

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
    let tint = ui::accent_for_tag("shader pack", p);
    let banner = pack_hero(
        "shaderpacks-hero",
        &crate::icons::SPARKLES,
        "Shader Packs",
        "Reimagined lighting, colors and skies — drop .zip packs here or browse Modrinth.",
        tint,
        p,
        pack_badges(
            &crate::icons::SPARKLES,
            "Shader Packs",
            tint,
            &s.shader_packs.list,
            p,
        ),
        Some(ui::spectral_button(
            "browse-shaderpacks",
            Some(&crate::icons::DOWNLOAD),
            "Browse Modrinth",
            p,
            true,
            |s: &mut InstanceWin| {
                s.shader_packs.browser =
                    Some(Browser::new(Provider::Modrinth(ResourceType::ShaderPack)));
            },
        )),
    );
    let body = resources::view(
        s,
        p,
        Host::ShaderPacks,
        ResourceType::ShaderPack,
        Vec::new(),
        Vec::new(),
    );
    col()
        .key("shader-packs-page")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(8.0)
        .child(banner)
        .child(body)
}
