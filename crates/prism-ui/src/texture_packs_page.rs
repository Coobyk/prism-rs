//! Instance window page: texture packs — the legacy pre-resource-pack
//! `texturepacks/` folder. Uses the shared installed-resources engine; unlike
//! resource and shader packs there is no browser wiring here yet.

use crate::instance_window::InstanceWin;
use crate::mods_page::resources::{self, ListState, TexturePacksHost};
use crate::ui::Palette;
use prism_core::modplatform::ResourceType;
use rune::El;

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
    // RUNE-PORT: upstream also has texture-pack download/update actions.
    // Those need browser support for the legacy texture-pack type; the
    // installed-list actions match the resource-pack page otherwise.
    resources::view(
        s,
        p,
        TexturePacksHost,
        ResourceType::TexturePack,
        Vec::new(),
        Vec::new(),
    )
}
