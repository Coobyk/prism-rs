//! Instance window page: texture packs — the legacy pre-resource-pack
//! `texturepacks/` folder. Uses the shared installed-resources engine; unlike
//! resource and shader packs there is no browser wiring here yet.

use crate::instance_window::InstanceWin;
use crate::mods_page::resources::{self, ListHost, ListState, TexturePacksHost};
use crate::resource_packs_page::{pack_badges, pack_hero};
use crate::ui::{self, Palette};
use prism_core::modplatform::ResourceType;
use rune::{col, El};

#[derive(Default)]
pub struct State {
    pub list: ListState,
}

pub fn poll(s: &mut InstanceWin) {
    resources::poll(
        &mut s.texture_packs.list,
        &s.shared,
        &s.instance_id,
        ResourceType::TexturePack,
    );
}

pub fn view(s: &InstanceWin, p: &Palette) -> El {
    let tint = ui::accent_for_tag("texture pack", p);
    // RUNE-PORT: upstream also has texture-pack download/update actions.
    // Those need browser support for the legacy texture-pack type; the hero
    // CTA opens the packs folder instead.
    let folder = {
        let shared = crate::state::lock(&s.shared);
        shared
            .instances
            .get(&s.instance_id)
            .map(|inst| inst.game_root().join(ResourceType::TexturePack.folder()))
    };
    let cta = folder.map(|dir| {
        ui::spectral_button_tx(
            "texturepacks-open-folder",
            Some(&crate::icons::FOLDER_OPEN),
            "Open Folder",
            p,
            true,
            move |s: &mut InstanceWin, tx: &mut rune::Tx| {
                if let Err(error) = tx.open_path(&dir) {
                    let host = TexturePacksHost;
                    host.list_mut(s).error =
                        Some(format!("Could not open {}: {error}", dir.display()));
                }
            },
        )
    });
    let banner = pack_hero(
        "texturepacks-hero",
        &crate::icons::IMAGE,
        "Texture Packs",
        "Classic texture overrides — drop .zip/.jar packs here or open the folder.",
        tint,
        p,
        pack_badges(
            &crate::icons::IMAGE,
            "Texture Packs",
            tint,
            &s.texture_packs.list,
            p,
        ),
        cta,
    );
    let body = resources::view(
        s,
        p,
        TexturePacksHost,
        ResourceType::TexturePack,
        Vec::new(),
        Vec::new(),
    );
    col()
        .key("texture-packs-page")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(8.0)
        .child(banner)
        .child(body)
}
