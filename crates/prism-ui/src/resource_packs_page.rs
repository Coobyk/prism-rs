//! Instance window page: resource packs — installed pack list plus the
//! Modrinth resource-pack browser. Same engine as the Mods page
//! (`mods_page::resources` / `mods_page::browser`).

use crate::instance_window::InstanceWin;
use crate::mods_page::browser::{self, Browser, Provider};
use crate::mods_page::resources::{self, Host, ListState};
use crate::ui::{self, Palette};
use prism_core::modplatform::ResourceType;
use rune::tok::type_;
use rune::{col, row, text, Color, El};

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

/// Spectra hero band shown above the shared installed-list chrome: a tinted
/// icon tile, the page title with a hint, playful pill badges and an optional
/// primary action pinned on the right. Shared by the resource, shader and
/// texture pack pages.
pub(crate) fn pack_hero(
    key: &'static str,
    icon: &'static rune::Icon,
    title: &'static str,
    hint: &'static str,
    tint: Color,
    p: &Palette,
    badges: Vec<El>,
    cta: Option<El>,
) -> El {
    let fg = tint.mix(p.text, if p.dark { 0.28 } else { 0.18 });
    let mut band = row()
        .key(key)
        .w_full()
        .items_center()
        .gap(12.0)
        .mx(8.0)
        .mt(8.0)
        .px(14.0)
        .py(10.0)
        .radius(14.0)
        .fill(p.surface_elevated)
        .border(1.0, p.strong_border)
        .shadow(
            6.0,
            18.0,
            p.shadow_color.alpha(if p.dark { 0.26 } else { 0.12 }),
        )
        .child(
            rune::el()
                .size(38.0, 38.0)
                .radius(12.0)
                .center()
                .fill(tint.alpha(if p.dark { 0.22 } else { 0.16 }))
                .border(1.0, tint.alpha(0.4))
                .child(rune::icon(icon, 19.0).color(fg)),
        )
        .child(
            col()
                .key(format!("{key}-text"))
                .grow(1.0)
                .min_w(0.0)
                .child(text(title).font(type_::TITLE).color(p.text).truncate())
                .child(
                    text(hint)
                        .font(type_::LABEL)
                        .color(p.secondary_text)
                        .truncate(),
                ),
        );
    for badge in badges {
        band = band.child(badge);
    }
    if let Some(cta) = cta {
        band = band.child(cta);
    }
    band
}

/// Hero pill badges: the pack-type tag plus the installed count once the
/// folder scan lands.
pub(crate) fn pack_badges(
    icon: &'static rune::Icon,
    tag: &'static str,
    tint: Color,
    list: &ListState,
    p: &Palette,
) -> Vec<El> {
    let mut badges = vec![ui::icon_pill_badge(icon, tag, tint, p)];
    if list.loaded {
        badges.push(ui::pill_badge(
            format!("{} installed", list.resources.len()),
            p.accent_secondary,
            p,
        ));
    }
    badges
}

pub fn view(s: &InstanceWin, p: &Palette) -> El {
    if let Some(b) = s.resource_packs.browser.as_ref() {
        return browser::view(s, p, Host::ResourcePacks, b);
    }
    let tint = ui::accent_for_tag("resource pack", p);
    let banner = pack_hero(
        "resourcepacks-hero",
        &crate::icons::LAYERS,
        "Resource Packs",
        "Stunning textures, sounds and languages — drop .zip packs here or browse Modrinth.",
        tint,
        p,
        pack_badges(
            &crate::icons::LAYERS,
            "Resource Packs",
            tint,
            &s.resource_packs.list,
            p,
        ),
        Some(ui::spectral_button(
            "browse-resourcepacks",
            Some(&crate::icons::DOWNLOAD),
            "Browse Modrinth",
            p,
            true,
            |s: &mut InstanceWin| {
                s.resource_packs.browser =
                    Some(Browser::new(Provider::Modrinth(ResourceType::ResourcePack)));
            },
        )),
    );
    let body = resources::view(
        s,
        p,
        Host::ResourcePacks,
        ResourceType::ResourcePack,
        Vec::new(),
        Vec::new(),
    );
    col()
        .key("resource-packs-page")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(8.0)
        .child(banner)
        .child(body)
}
