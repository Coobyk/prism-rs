//! Compact Feed The Beast browser embedded in the new-instance wizard.

use crate::dialogs::{self, Dialog};
use crate::main_window::MainWin;
use crate::state;
use crate::ui::{self, Palette};
use prism_core::modplatform::ftb::{self, FtbApi, Pack, VersionInfo};
use rune::tok::type_;
use rune::{col, row, text, El, ScrollSpec};
use std::sync::Arc;

use super::browser::{complete_ftb_install, icon_override, installing_toast};
use super::widgets::{self, count, empty_note, plain};
use super::{create_mut, suggest_name, CreateInstance};

const PACKS_SHOWN: usize = 40;

/// Load (or force-reload) the public FTB catalog.
pub(super) fn start_catalog(s: &mut MainWin, force: bool) {
    let (runtime, downloader, handle) = {
        let shared = state::lock(&s.shared);
        (
            shared.runtime.clone(),
            shared.runtime.downloader.clone(),
            s.shared.clone(),
        )
    };
    let Some(d) = create_mut(s) else {
        return;
    };
    if d.platforms.ftb_started && !force {
        return;
    }
    d.platforms.ftb_started = true;
    *state::slot_lock(&d.platforms.ftb_catalog) = None;
    let slot = d.platforms.ftb_catalog.clone();
    runtime.spawn(async move {
        let api = FtbApi::new(downloader);
        let result = api
            .catalog(force)
            .await
            .map(|packs| Arc::new(packs))
            .map_err(|error| error.to_string());
        *state::slot_lock(&slot) = Some(result);
        state::wake(&handle);
    });
}

fn catalog(d: &CreateInstance) -> Option<super::browser::FtbCatalogResult> {
    state::slot_lock(&d.platforms.ftb_catalog).clone()
}

fn packs(d: &CreateInstance) -> Option<Arc<Vec<Pack>>> {
    match catalog(d) {
        Some(Ok(packs)) => Some(packs),
        _ => None,
    }
}

fn effective_version<'a>(d: &CreateInstance, pack: &'a Pack) -> Option<&'a VersionInfo> {
    if let Some(id) = d.platforms.ftb_version {
        if let Some(version) = pack.versions.iter().find(|version| version.id == id) {
            return Some(version);
        }
    }
    pack.versions
        .iter()
        .max_by_key(|version| (version.updated, version.id))
}

fn selected_parts(d: &CreateInstance) -> Option<(u64, u64, String)> {
    let packs = packs(d)?;
    let id = d.platforms.ftb_selected?;
    let pack = packs.iter().find(|pack| pack.id == id)?;
    let version = effective_version(d, pack)?;
    Some((pack.id, version.id, pack.name.clone()))
}

pub(super) fn valid(d: &CreateInstance) -> bool {
    selected_parts(d).is_some()
}

pub(super) fn view(d: &CreateInstance, _s: &MainWin, p: &Palette) -> El {
    let payload = catalog(d);
    let catalog_error = payload
        .as_ref()
        .and_then(|result| result.as_ref().err().cloned());
    let loading = d.platforms.ftb_started && payload.is_none();
    let packs = packs(d);
    let query = d.platforms.ftb_search.text.trim().to_lowercase();
    let filtered = packs
        .as_deref()
        .map(|packs| ftb::filter_catalog(packs, &query, ftb::Sort::Plays))
        .unwrap_or_default();

    let search = row()
        .key("wizard-ftb-search-row")
        .w_full()
        .gap(8.0)
        .center_y()
        .child(
            dialogs::field(
                &d.platforms.ftb_search,
                "wizard-ftb-search",
                "Search FTB packs…",
                p,
                rune::edit_access(|s: &mut MainWin| match s.dialog.as_mut() {
                    Some(Dialog::CreateInstance(d)) => &mut d.platforms.ftb_search,
                    _ => unreachable!(),
                }),
            )
            .grow(1.0)
            .min_w(0.0),
        )
        .child(ui::button(
            "wizard-ftb-refresh",
            if loading { "Loading…" } else { "Refresh" },
            p,
            !loading,
            |s: &mut MainWin| start_catalog(s, true),
        ));

    let mut list = col()
        .key("wizard-ftb-list")
        .w(250.0)
        .h_full()
        .min_h(0.0)
        .padding(7.0)
        .gap(6.0)
        .fill(p.surface_glass)
        .border(1.0, p.border.alpha(0.7))
        .radius(14.0)
        .shadow(
            4.0,
            16.0,
            p.shadow_color.alpha(if p.dark { 0.18 } else { 0.07 }),
        )
        .scroll(ScrollSpec::default());

    for (index, pack) in filtered.iter().take(PACKS_SHOWN).enumerate() {
        let id = pack.id;
        let name = plain(&pack.name);
        let name_click = name.clone();
        let selected = d.platforms.ftb_selected == Some(id);
        let subtitle = format!(
            "{} plays · {} installs",
            count(pack.plays),
            count(pack.installs)
        );
        list = list.child(
            row()
                .key(format!("wizard-ftb-pack-{index}"))
                .role("button")
                .label(name.clone())
                .w_full()
                .px(8.0)
                .py(6.0)
                .gap(8.0)
                .center_y()
                .radius(13.0)
                .fill(if selected {
                    ui::accent_for_tag("forge", p).alpha(if p.dark { 0.22 } else { 0.13 })
                } else {
                    p.surface_elevated.alpha(if p.dark { 0.78 } else { 0.92 })
                })
                .border(
                    1.0,
                    if selected {
                        ui::accent_for_tag("forge", p).alpha(0.76)
                    } else {
                        p.border.alpha(0.68)
                    },
                )
                .hover_fill(ui::accent_for_tag("forge", p).alpha(if p.dark { 0.15 } else { 0.08 }))
                .hover_border(ui::accent_for_tag("forge", p).alpha(0.48))
                .press_scale(0.98)
                .shadow(
                    2.0,
                    if selected { 12.0 } else { 6.0 },
                    if selected {
                        ui::accent_for_tag("forge", p).alpha(if p.dark { 0.24 } else { 0.13 })
                    } else {
                        p.shadow_color.alpha(if p.dark { 0.15 } else { 0.06 })
                    },
                )
                .on_press(move |s: &mut MainWin| {
                    if let Some(d) = create_mut(s) {
                        d.platforms.ftb_selected = Some(id);
                        d.platforms.ftb_version = None;
                        d.error = None;
                        suggest_name(d, &name_click);
                    }
                })
                .child(widgets::pack_icon(
                    name.chars()
                        .next()
                        .map(|c| c.to_uppercase().to_string())
                        .unwrap_or_else(|| "F".into()),
                    &name,
                    ui::accent_for_tag("forge", p),
                    44.0,
                    p,
                ))
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(2.0)
                        .child(text(name).font(type_::LABEL).color(p.text).truncate())
                        .child(
                            text(subtitle)
                                .font(type_::MONO_CAPTION)
                                .color(p.muted_text)
                                .truncate(),
                        ),
                )
                .child(ui::pill_badge(
                    pack.versions
                        .iter()
                        .max_by_key(|version| (version.updated, version.id))
                        .map(|version| plain(&version.name))
                        .unwrap_or_else(|| "latest".into()),
                    ui::accent_for_tag("forge", p),
                    p,
                )),
        );
    }
    if filtered.len() > PACKS_SHOWN {
        list = list.child(
            text(format!(
                "Showing {} of {} packs",
                PACKS_SHOWN,
                filtered.len()
            ))
            .key("wizard-ftb-more-note")
            .font(type_::MONO_CAPTION)
            .color(p.muted_text)
            .padding(8.0),
        );
    }
    if filtered.is_empty() && !loading {
        list = list.child(
            text(if catalog_error.is_some() {
                "The catalog could not be loaded."
            } else {
                "No packs match your search."
            })
            .key("wizard-ftb-empty")
            .font(type_::BODY)
            .color(p.secondary_text)
            .padding(8.0),
        );
    }

    let mut detail = col()
        .key("wizard-ftb-detail")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .padding(14.0)
        .gap(9.0)
        .fill(p.surface_elevated)
        .gradient(
            p.surface_elevated
                .mix(rune::Color::WHITE, if p.dark { 0.035 } else { 0.07 }),
            p.surface_elevated,
        )
        .border(1.0, p.strong_border.alpha(0.72))
        .radius(15.0)
        .shadow(
            6.0,
            22.0,
            p.shadow_color.alpha(if p.dark { 0.28 } else { 0.12 }),
        )
        .scroll(ScrollSpec::default());

    let selected_pack = packs.as_deref().and_then(|packs| {
        packs
            .iter()
            .find(|pack| Some(pack.id) == d.platforms.ftb_selected)
    });
    if let Some(pack) = selected_pack {
        detail = detail
            .child(
                text(plain(&pack.name))
                    .font(type_::TITLE)
                    .color(p.text)
                    .wrap(),
            )
            .child(
                text(plain(&pack.synopsis))
                    .font(type_::BODY)
                    .color(p.text)
                    .wrap(),
            )
            .child(
                text(format!(
                    "By {} · {} plays · {} installs",
                    pack.authors
                        .iter()
                        .map(|author| plain(&author.name))
                        .collect::<Vec<_>>()
                        .join(", "),
                    count(pack.plays),
                    count(pack.installs)
                ))
                .font(type_::MONO_CAPTION)
                .color(p.muted_text)
                .wrap(),
            )
            .child(text("Version").font(type_::SECTION).color(p.secondary_text));

        let mut versions: Vec<_> = pack.versions.iter().collect();
        versions.sort_by_key(|version| std::cmp::Reverse((version.updated, version.id)));
        let effective = effective_version(d, pack).map(|version| version.id);
        let mut version_list = col()
            .key("wizard-ftb-versions")
            .h(132.0)
            .w_full()
            .padding(4.0)
            .gap(2.0)
            .fill(p.panel)
            .radius(6.0)
            .scroll(ScrollSpec::default());
        for (index, version) in versions.iter().enumerate() {
            let id = version.id;
            let selected = effective == Some(id);
            let release = if version.release_type.is_empty() {
                "release".to_string()
            } else {
                plain(&version.release_type)
            };
            let targets = target_label(&version.targets);
            version_list = version_list.child(
                row()
                    .key(format!("wizard-ftb-version-{index}"))
                    .role("button")
                    .label(plain(&version.name))
                    .w_full()
                    .h(25.0)
                    .px(8.0)
                    .gap(8.0)
                    .center_y()
                    .radius(999.0)
                    .fill(if selected {
                        p.accent.alpha(if p.dark { 0.24 } else { 0.14 })
                    } else {
                        rune::Color::TRANSPARENT
                    })
                    .border(
                        1.0,
                        if selected {
                            p.accent.alpha(0.7)
                        } else {
                            rune::Color::TRANSPARENT
                        },
                    )
                    .hover_fill(p.hover)
                    .press_scale(0.98)
                    .on_press(move |s: &mut MainWin| {
                        if let Some(d) = create_mut(s) {
                            d.platforms.ftb_version = Some(id);
                            d.error = None;
                        }
                    })
                    .child(
                        text(plain(&version.name))
                            .font(type_::LABEL)
                            .color(p.text)
                            .w(76.0)
                            .truncate(),
                    )
                    .child(
                        text(release)
                            .font(type_::MONO_CAPTION)
                            .color(p.muted_text)
                            .w(58.0)
                            .truncate(),
                    )
                    .child(
                        text(targets)
                            .font(type_::MONO_CAPTION)
                            .color(p.muted_text)
                            .grow(1.0)
                            .min_w(0.0)
                            .truncate(),
                    ),
            );
        }
        detail = detail.child(version_list).child(
            text("OK installs the selected version as a new instance.")
                .font(type_::MONO_CAPTION)
                .color(p.muted_text)
                .wrap(),
        );
    } else {
        detail = detail.child(empty_note(
            "Choose an FTB pack",
            "Search the catalog, select a pack, then pick one of its versions.",
            p,
        ));
    }

    let mut page = col()
        .key("wizard-ftb-page")
        .w_full()
        .h_full()
        .min_h(0.0)
        .gap(8.0)
        .child(search)
        .child(
            row()
                .key("wizard-ftb-body")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .gap(10.0)
                .child(list)
                .child(detail),
        );
    if loading {
        page = page.child(
            text("Loading the FTB catalog…")
                .font(type_::LABEL)
                .color(p.secondary_text),
        );
    } else if let Some(error) = catalog_error {
        page = page.child(text(error).font(type_::LABEL).color(p.danger));
    }
    page
}

/// Install the selected pack/version asynchronously. The wizard closes as
/// soon as the task starts; completion arrives through the shared toast.
pub(super) fn confirm(s: &mut MainWin) -> bool {
    let (pack_id, version_id, _pack_name, requested_name, group, icon) = {
        let Some(d) = create_mut(s) else {
            return false;
        };
        let Some((pack_id, version_id, pack_name)) = selected_parts(d) else {
            d.error = Some("Select an FTB pack and version.".into());
            return false;
        };
        (
            pack_id,
            version_id,
            pack_name,
            d.name.text.trim().to_owned(),
            d.group.text.trim().to_owned(),
            icon_override(d),
        )
    };
    let (runtime, paths, downloader, handle) = {
        let shared = state::lock(&s.shared);
        (
            shared.runtime.clone(),
            shared.paths.clone(),
            shared.runtime.downloader.clone(),
            s.shared.clone(),
        )
    };
    installing_toast(&handle, &requested_name);
    runtime.spawn(async move {
        let api = FtbApi::new(downloader);
        let result = api
            .install(&paths, pack_id, Some(version_id))
            .await
            .map_err(|error| error.to_string());
        complete_ftb_install(&handle, result, requested_name, group, icon);
    });
    true
}

fn target_label(targets: &[ftb::Target]) -> String {
    targets
        .iter()
        .filter_map(|target| match target.kind.as_str() {
            "game" if target.name == "minecraft" => Some(format!("MC {}", plain(&target.version))),
            "modloader" => Some(format!(
                "{} {}",
                plain(&target.name),
                plain(&target.version)
            )),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join(" · ")
}
