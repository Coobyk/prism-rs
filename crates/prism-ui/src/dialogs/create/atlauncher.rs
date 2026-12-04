//! Compact ATLauncher browser embedded in the new-instance wizard.

use crate::dialogs::{self, Dialog};
use crate::main_window::MainWin;
use crate::state;
use crate::ui::{self, Palette};
use prism_core::modplatform::atlauncher::{self as atl, IndexedPack, Manifest, Selection};
use rune::tok::type_;
use rune::{col, row, text, El, ScrollSpec};
use std::sync::Arc;

use super::browser::{complete_instance_install, icon_override, installing_toast};
use super::widgets::{self, check_row, chip, empty_note, plain};
use super::{create_mut, suggest_name, CreateInstance};

const PACKS_SHOWN: usize = 50;

pub(super) fn start_list(s: &mut MainWin) {
    let should_start = create_mut(s)
        .map(|d| !d.platforms.atl_started)
        .unwrap_or(false);
    if should_start {
        load_list(s);
    }
}

fn load_list(s: &mut MainWin) {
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
    d.platforms.atl_started = true;
    *state::slot_lock(&d.platforms.atl_list) = None;
    let slot = d.platforms.atl_list.clone();
    runtime.spawn(async move {
        let result = atl::list(&downloader)
            .await
            .map(|packs| Arc::new(packs))
            .map_err(|error| error.to_string());
        *state::slot_lock(&slot) = Some(result);
        state::wake(&handle);
    });
}

fn list_payload(d: &CreateInstance) -> Option<super::browser::AtlListResult> {
    state::slot_lock(&d.platforms.atl_list).clone()
}

fn packs(d: &CreateInstance) -> Option<Arc<Vec<IndexedPack>>> {
    match list_payload(d) {
        Some(Ok(packs)) => Some(packs),
        _ => None,
    }
}

fn manifest_payload(d: &CreateInstance) -> Option<super::browser::AtlManifest> {
    state::slot_lock(&d.platforms.atl_manifest).clone()
}

fn select_pack(s: &mut MainWin, pack: IndexedPack, version: String) {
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
    d.platforms.atl_selected = Some(pack.name.clone());
    d.platforms.atl_version = Some(version.clone());
    d.platforms.atl_manifest_gen += 1;
    let gen = d.platforms.atl_manifest_gen;
    *state::slot_lock(&d.platforms.atl_manifest) = None;
    d.platforms.atl_selection = None;
    d.error = None;
    suggest_name(d, &pack.name);
    let slot = d.platforms.atl_manifest.clone();
    let pack_name = pack.name.clone();
    runtime.spawn(async move {
        let result = atl::manifest(&downloader, &pack.name, &version)
            .await
            .map(|manifest| Arc::new(manifest))
            .map_err(|error| error.to_string());
        let mut guard = state::slot_lock(&slot);
        if guard
            .as_ref()
            .map(|(existing, _, _, _)| *existing)
            .unwrap_or(0)
            < gen
        {
            *guard = Some((gen, pack_name, version, result));
        }
        drop(guard);
        state::wake(&handle);
    });
}

fn current_manifest(d: &CreateInstance) -> Option<Arc<Manifest>> {
    let (gen, pack, version, result) = manifest_payload(d)?;
    if gen != d.platforms.atl_manifest_gen
        || Some(pack.as_str()) != d.platforms.atl_selected.as_deref()
        || Some(version.as_str()) != d.platforms.atl_version.as_deref()
    {
        return None;
    }
    result.ok()
}

fn manifest_error(d: &CreateInstance) -> Option<String> {
    let (gen, pack, version, result) = manifest_payload(d)?;
    if gen != d.platforms.atl_manifest_gen
        || Some(pack.as_str()) != d.platforms.atl_selected.as_deref()
        || Some(version.as_str()) != d.platforms.atl_version.as_deref()
    {
        return None;
    }
    result.err()
}

fn selection(d: &CreateInstance) -> Option<(IndexedPack, String, Arc<Manifest>)> {
    let packs = packs(d)?;
    let selected = d.platforms.atl_selected.as_deref()?;
    let pack = packs.iter().find(|pack| pack.name == selected)?.clone();
    let version = d.platforms.atl_version.clone()?;
    let manifest = current_manifest(d)?;
    Some((pack, version, manifest))
}

pub(super) fn valid(d: &CreateInstance) -> bool {
    selection(d)
        .and_then(|(_, _, manifest)| effective_selection(d, &manifest).ok())
        .is_some()
}

fn effective_selection(d: &CreateInstance, manifest: &Manifest) -> Result<Selection, String> {
    if let Some(selection) = &d.platforms.atl_selection {
        return Ok(selection.clone());
    }
    Selection::defaults(manifest).map_err(|error| error.to_string())
}

/// Toggle an optional mod. The first toggle materializes the manifest's
/// default selection; `Selection::set` then applies dependency expansion.
fn toggle_mod(s: &mut MainWin, name: String) {
    if let Some(d) = create_mut(s) {
        let Some(manifest) = current_manifest(d) else {
            return;
        };
        let base = effective_selection(d, &manifest);
        let result = base.and_then(|mut selection| {
            let enabled = selection.enabled.contains(&name);
            selection
                .set(&manifest, &name, !enabled)
                .map_err(|error| error.to_string())?;
            Ok(selection)
        });
        match result {
            Ok(selection) => {
                d.platforms.atl_selection = Some(selection);
                d.error = None;
            }
            Err(error) => d.error = Some(error),
        }
    }
}

pub(super) fn view(d: &CreateInstance, _s: &MainWin, p: &Palette) -> El {
    let payload = list_payload(d);
    let list_error = payload
        .as_ref()
        .and_then(|result| result.as_ref().err().cloned());
    let loading_list = d.platforms.atl_started && payload.is_none();
    let packs = packs(d);
    let query = d.platforms.atl_query.text.trim().to_lowercase();
    let filtered: Vec<IndexedPack> = packs
        .as_deref()
        .map(|packs| {
            packs
                .iter()
                .filter(|pack| query.is_empty() || pack.name.to_lowercase().contains(&query))
                .cloned()
                .collect()
        })
        .unwrap_or_default();

    let search = row()
        .key("wizard-atl-search-row")
        .w_full()
        .gap(8.0)
        .center_y()
        .child(
            dialogs::field(
                &d.platforms.atl_query,
                "wizard-atl-search",
                "Search ATLauncher packs…",
                p,
                rune::edit_access(|s: &mut MainWin| match s.dialog.as_mut() {
                    Some(Dialog::CreateInstance(d)) => &mut d.platforms.atl_query,
                    _ => unreachable!(),
                }),
            )
            .grow(1.0)
            .min_w(0.0),
        )
        .child(ui::button(
            "wizard-atl-refresh",
            if loading_list {
                "Loading…"
            } else {
                "Refresh"
            },
            p,
            !loading_list,
            load_list,
        ));

    let mut list = col()
        .key("wizard-atl-list")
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
        let Some(version) = pack.versions.first().map(|release| release.version.clone()) else {
            continue;
        };
        let pack_click = pack.clone();
        let version_label = version.clone();
        let selected = d.platforms.atl_selected.as_deref() == Some(pack.name.as_str());
        let title = pack.name.clone();
        list = list.child(
            row()
                .key(format!("wizard-atl-pack-{index}"))
                .role("button")
                .label(title.clone())
                .w_full()
                .px(8.0)
                .py(7.0)
                .gap(8.0)
                .center_y()
                .radius(13.0)
                .fill(if selected {
                    ui::accent_for_tag("fabric", p).alpha(if p.dark { 0.22 } else { 0.13 })
                } else {
                    p.surface_elevated.alpha(if p.dark { 0.78 } else { 0.92 })
                })
                .border(
                    1.0,
                    if selected {
                        ui::accent_for_tag("fabric", p).alpha(0.76)
                    } else {
                        p.border.alpha(0.68)
                    },
                )
                .hover_fill(ui::accent_for_tag("fabric", p).alpha(if p.dark { 0.15 } else { 0.08 }))
                .hover_border(ui::accent_for_tag("fabric", p).alpha(0.48))
                .press_scale(0.98)
                .shadow(
                    2.0,
                    if selected { 12.0 } else { 6.0 },
                    if selected {
                        ui::accent_for_tag("fabric", p).alpha(if p.dark { 0.24 } else { 0.13 })
                    } else {
                        p.shadow_color.alpha(if p.dark { 0.15 } else { 0.06 })
                    },
                )
                .on_press(move |s: &mut MainWin| {
                    select_pack(s, pack_click.clone(), version.clone());
                })
                .child(widgets::pack_icon(
                    title
                        .chars()
                        .next()
                        .map(|c| c.to_uppercase().to_string())
                        .unwrap_or_else(|| "A".into()),
                    &title,
                    ui::accent_for_tag("fabric", p),
                    42.0,
                    p,
                ))
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(3.0)
                        .child(text(title).font(type_::LABEL).color(p.text).truncate())
                        .child(
                            text(format!("{} versions", pack.versions.len()))
                                .font(type_::MONO_CAPTION)
                                .color(p.muted_text)
                                .truncate(),
                        ),
                )
                .child(ui::pill_badge(
                    version_label,
                    ui::accent_for_tag("fabric", p),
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
            .key("wizard-atl-more-note")
            .font(type_::MONO_CAPTION)
            .color(p.muted_text)
            .padding(8.0),
        );
    }
    if filtered.is_empty() && !loading_list {
        list = list.child(
            text(if list_error.is_some() {
                "The pack list could not be loaded."
            } else {
                "No packs match your search."
            })
            .key("wizard-atl-empty")
            .font(type_::BODY)
            .color(p.secondary_text)
            .padding(8.0),
        );
    }

    let selected_pack = packs.as_deref().and_then(|packs| {
        packs
            .iter()
            .find(|pack| Some(pack.name.as_str()) == d.platforms.atl_selected.as_deref())
    });
    let manifest = current_manifest(d);
    let manifest_error = manifest_error(d);
    let loading_manifest =
        d.platforms.atl_selected.is_some() && manifest.is_none() && manifest_error.is_none();

    let mut detail = col()
        .key("wizard-atl-detail")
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

    if let Some(pack) = selected_pack {
        detail =
            detail
                .child(
                    text(pack.name.clone())
                        .font(type_::TITLE)
                        .color(p.text)
                        .wrap(),
                )
                .child(
                    col()
                        .key("wizard-atl-description")
                        .max_h(100.0)
                        .w_full()
                        .padding(8.0)
                        .fill(p.panel)
                        .radius(6.0)
                        .scroll(ScrollSpec::default())
                        .child(
                            text(plain(&pack.description))
                                .font(type_::BODY)
                                .color(p.text)
                                .wrap(),
                        ),
                )
                .child(text("Version").font(type_::SECTION).color(p.secondary_text))
                .child(
                    row()
                        .key("wizard-atl-versions")
                        .w_full()
                        .gap(6.0)
                        .flex_wrap()
                        .children(pack.versions.iter().take(18).enumerate().map(
                            |(index, release)| {
                                let version = release.version.clone();
                                let pack_click = pack.clone();
                                chip(
                                    format!("wizard-atl-version-{index}"),
                                    version.clone(),
                                    d.platforms.atl_version.as_deref() == Some(version.as_str()),
                                    !loading_manifest,
                                    p,
                                    move |s: &mut MainWin| {
                                        select_pack(s, pack_click.clone(), version.clone());
                                    },
                                )
                            },
                        )),
                );
        if let Some(manifest) = manifest {
            let optional_mods: Vec<_> = manifest
                .mods
                .iter()
                .filter(|entry| entry.client && entry.optional && !entry.hidden && !entry.library)
                .collect();
            detail = detail.child(
                text(format!("Minecraft {}", manifest.minecraft))
                    .font(type_::LABEL)
                    .color(p.secondary_text),
            );
            if optional_mods.is_empty() {
                detail = detail.child(
                    text("All required client mods will be installed.")
                        .font(type_::BODY)
                        .color(p.text)
                        .wrap(),
                );
            } else {
                detail = detail.child(
                    text("Optional mods")
                        .font(type_::SECTION)
                        .color(p.secondary_text),
                );
                match effective_selection(d, &manifest) {
                    Ok(selection) => {
                        let mut mods = col()
                            .key("wizard-atl-optional-mods")
                            .max_h(104.0)
                            .w_full()
                            .padding(4.0)
                            .gap(2.0)
                            .fill(p.panel)
                            .radius(6.0)
                            .scroll(ScrollSpec::default());
                        for (index, entry) in optional_mods.iter().enumerate() {
                            let name = entry.name.clone();
                            let checked = selection.enabled.contains(&entry.name);
                            mods = mods.child(check_row(
                                format!("wizard-atl-mod-{index}"),
                                entry.name.clone(),
                                checked,
                                p,
                                move |s: &mut MainWin| toggle_mod(s, name.clone()),
                            ));
                        }
                        detail = detail.child(mods);
                    }
                    Err(error) => {
                        detail =
                            detail.child(text(error).font(type_::LABEL).color(p.danger).wrap());
                    }
                }
            }
            detail = detail.child(
                text("OK installs this pack version as a new instance.")
                    .font(type_::MONO_CAPTION)
                    .color(p.muted_text)
                    .wrap(),
            );
        } else if loading_manifest {
            detail = detail.child(
                text("Loading pack manifest…")
                    .font(type_::BODY)
                    .color(p.secondary_text),
            );
        } else if manifest_error.is_some() {
            detail = detail.child(
                text("Could not load this pack version.")
                    .font(type_::BODY)
                    .color(p.danger),
            );
        }
    } else {
        detail = detail.child(empty_note(
            "Choose an ATLauncher pack",
            "Browse or search public packs, then select a version.",
            p,
        ));
    }

    let mut page = col()
        .key("wizard-atl-page")
        .w_full()
        .h_full()
        .min_h(0.0)
        .gap(8.0)
        .child(search)
        .child(
            row()
                .key("wizard-atl-body")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .gap(10.0)
                .child(list)
                .child(detail),
        );
    if loading_list {
        page = page.child(
            text("Loading ATLauncher packs…")
                .font(type_::LABEL)
                .color(p.secondary_text),
        );
    } else if let Some(error) = list_error.or(manifest_error) {
        page = page.child(text(error).font(type_::LABEL).color(p.danger));
    }
    page
}

pub(super) fn confirm(s: &mut MainWin) -> bool {
    let (pack, version, manifest, requested_name, group, icon) = {
        let Some(d) = create_mut(s) else {
            return false;
        };
        let Some((pack, version, manifest)) = selection(d) else {
            d.error = Some("Select an ATLauncher pack and version.".into());
            return false;
        };
        (
            pack,
            version,
            manifest,
            d.name.text.trim().to_owned(),
            d.group.text.trim().to_owned(),
            icon_override(d),
        )
    };
    let selection = {
        let Some(d) = create_mut(s) else {
            return false;
        };
        match effective_selection(d, &manifest) {
            Ok(selection) => selection,
            Err(error) => {
                d.error = Some(error);
                return false;
            }
        }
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
        let result = atl::install(
            &paths,
            &downloader,
            &pack.name,
            &version,
            &requested_name,
            &manifest,
            &selection,
        )
        .await
        .map_err(|error| error.to_string());
        complete_instance_install(&handle, result, requested_name, group, icon);
    });
    true
}
