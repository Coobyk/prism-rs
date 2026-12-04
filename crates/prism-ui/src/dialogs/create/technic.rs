//! Compact Technic browser embedded in the new-instance wizard.

use crate::dialogs::{self, Dialog};
use crate::main_window::MainWin;
use crate::state;
use crate::ui::{self, Palette};
use prism_core::modplatform::technic::{self, Modpack};
use rune::tok::type_;
use rune::{col, row, text, El, ScrollSpec};
use std::sync::Arc;

use super::browser::{complete_instance_install, icon_override, installing_toast};
use super::widgets::{self, empty_note, plain};
use super::{create_mut, suggest_name, CreateInstance};

const RESULTS_SHOWN: usize = 50;

pub(super) fn start_initial_search(s: &mut MainWin) {
    let should_start = create_mut(s)
        .map(|d| !d.platforms.technic_started)
        .unwrap_or(false);
    if should_start {
        start_search(s);
    }
}

/// Run a Technic search for the current field contents. An empty query is
/// Technic's trending list.
fn start_search(s: &mut MainWin) {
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
    let term = d.platforms.technic_search.text.trim().to_owned();
    d.platforms.technic_started = true;
    d.platforms.technic_selected = None;
    d.platforms.technic_build = None;
    d.platforms.technic_details_gen += 1;
    *state::slot_lock(&d.platforms.technic_results) = None;
    *state::slot_lock(&d.platforms.technic_details) = None;
    let slot = d.platforms.technic_results.clone();
    runtime.spawn(async move {
        let result = technic::search(&downloader, &term)
            .await
            .map(|results| Arc::new(results))
            .map_err(|error| error.to_string());
        *state::slot_lock(&slot) = Some(result);
        state::wake(&handle);
    });
}

fn search_payload(d: &CreateInstance) -> Option<super::browser::TechnicSearchResult> {
    state::slot_lock(&d.platforms.technic_results).clone()
}

fn details_payload(d: &CreateInstance) -> Option<super::browser::TechnicDetails> {
    state::slot_lock(&d.platforms.technic_details).clone()
}

fn select_pack(s: &mut MainWin, slug: String, title: String) {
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
    d.platforms.technic_selected = Some(slug.clone());
    d.platforms.technic_build = None;
    d.platforms.technic_details_gen += 1;
    let gen = d.platforms.technic_details_gen;
    *state::slot_lock(&d.platforms.technic_details) = None;
    d.error = None;
    suggest_name(d, &title);
    let slot = d.platforms.technic_details.clone();
    runtime.spawn(async move {
        let result = technic::details(&downloader, &slug)
            .await
            .map(|pack| Arc::new(pack))
            .map_err(|error| error.to_string());
        let mut guard = state::slot_lock(&slot);
        if guard
            .as_ref()
            .map(|(existing, _, _)| *existing)
            .unwrap_or(0)
            < gen
        {
            *guard = Some((gen, slug, result));
        }
        drop(guard);
        state::wake(&handle);
    });
}

fn current_detail(d: &CreateInstance) -> Option<Arc<Modpack>> {
    let (_, slug, result) = details_payload(d)?;
    if Some(slug.as_str()) != d.platforms.technic_selected.as_deref() {
        return None;
    }
    result.ok()
}

fn detail_error(d: &CreateInstance) -> Option<String> {
    let (_, slug, result) = details_payload(d)?;
    if Some(slug.as_str()) != d.platforms.technic_selected.as_deref() {
        return None;
    }
    result.err()
}

fn effective_build(d: &CreateInstance, pack: &Modpack) -> Option<usize> {
    if let Some(index) = d.platforms.technic_build {
        if index < pack.builds.len() {
            return Some(index);
        }
    }
    if pack.builds.is_empty() {
        return None;
    }
    Some(
        pack.builds
            .iter()
            .position(|build| build == &pack.recommended)
            .unwrap_or(0),
    )
}

pub(super) fn valid(d: &CreateInstance) -> bool {
    current_detail(d)
        .as_deref()
        .and_then(|pack| effective_build(d, pack))
        .is_some()
}

pub(super) fn view(d: &CreateInstance, _s: &MainWin, p: &Palette) -> El {
    let payload = search_payload(d);
    let search_error = payload
        .as_ref()
        .and_then(|result| result.as_ref().err().cloned());
    let loading_search = d.platforms.technic_started && payload.is_none();
    let results = match payload {
        Some(Ok(results)) => results,
        _ => Arc::new(Vec::new()),
    };
    let detail = current_detail(d);
    let detail_error = detail_error(d);
    let loading_detail =
        d.platforms.technic_selected.is_some() && detail.is_none() && detail_error.is_none();

    let search = row()
        .key("wizard-technic-search-row")
        .w_full()
        .gap(8.0)
        .center_y()
        .child(
            dialogs::field(
                &d.platforms.technic_search,
                "wizard-technic-search",
                "Search Technic packs, or leave empty for trending…",
                p,
                rune::edit_access(|s: &mut MainWin| match s.dialog.as_mut() {
                    Some(Dialog::CreateInstance(d)) => &mut d.platforms.technic_search,
                    _ => unreachable!(),
                }),
            )
            .grow(1.0)
            .min_w(0.0),
        )
        .child(ui::button(
            "wizard-technic-search-button",
            if loading_search {
                "Searching…"
            } else {
                "Search"
            },
            p,
            !loading_search,
            start_search,
        ));

    let mut list = col()
        .key("wizard-technic-results")
        .w(240.0)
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
    for (index, listing) in results.iter().take(RESULTS_SHOWN).enumerate() {
        let slug = listing.slug.clone();
        let slug_label = format!("@{slug}");
        let title = plain(&listing.name);
        let title_click = title.clone();
        let selected = d.platforms.technic_selected.as_deref() == Some(slug.as_str());
        list = list.child(
            row()
                .key(format!("wizard-technic-pack-{index}"))
                .role("button")
                .label(title.clone())
                .w_full()
                .px(8.0)
                .py(7.0)
                .gap(8.0)
                .center_y()
                .radius(13.0)
                .fill(if selected {
                    ui::accent_for_tag("neoforge", p).alpha(if p.dark { 0.22 } else { 0.13 })
                } else {
                    p.surface_elevated.alpha(if p.dark { 0.78 } else { 0.92 })
                })
                .border(
                    1.0,
                    if selected {
                        ui::accent_for_tag("neoforge", p).alpha(0.76)
                    } else {
                        p.border.alpha(0.68)
                    },
                )
                .hover_fill(ui::accent_for_tag("neoforge", p).alpha(if p.dark {
                    0.15
                } else {
                    0.08
                }))
                .hover_border(ui::accent_for_tag("neoforge", p).alpha(0.48))
                .press_scale(0.98)
                .shadow(
                    2.0,
                    if selected { 12.0 } else { 6.0 },
                    if selected {
                        ui::accent_for_tag("neoforge", p).alpha(if p.dark { 0.24 } else { 0.13 })
                    } else {
                        p.shadow_color.alpha(if p.dark { 0.15 } else { 0.06 })
                    },
                )
                .on_press(move |s: &mut MainWin| {
                    select_pack(s, slug.clone(), title_click.clone());
                })
                .child(widgets::pack_icon(
                    title
                        .chars()
                        .next()
                        .map(|c| c.to_uppercase().to_string())
                        .unwrap_or_else(|| "T".into()),
                    &title,
                    ui::accent_for_tag("neoforge", p),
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
                            text(slug_label)
                                .font(type_::MONO_CAPTION)
                                .color(p.muted_text)
                                .truncate(),
                        ),
                )
                .child(ui::pill_badge("pack", ui::accent_for_tag("neoforge", p), p)),
        );
    }
    if results.len() > RESULTS_SHOWN {
        list = list.child(
            text(format!(
                "Showing {} of {} packs",
                RESULTS_SHOWN,
                results.len()
            ))
            .key("wizard-technic-more-note")
            .font(type_::MONO_CAPTION)
            .color(p.muted_text)
            .padding(8.0),
        );
    }
    if results.is_empty() && !loading_search {
        list = list.child(
            text(if search_error.is_some() {
                "The search could not be completed."
            } else {
                "No packs found."
            })
            .key("wizard-technic-empty")
            .font(type_::BODY)
            .color(p.secondary_text)
            .padding(8.0),
        );
    }

    let mut detail_pane = col()
        .key("wizard-technic-detail")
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

    if let Some(pack) = detail {
        let byline = [
            (!pack.author.is_empty()).then(|| format!("By {}", plain(&pack.author))),
            (!pack.minecraft.is_empty()).then(|| format!("Minecraft {}", pack.minecraft)),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join("  •  ");
        detail_pane = detail_pane
            .child(
                text(plain(&pack.title))
                    .font(type_::TITLE)
                    .color(p.text)
                    .wrap(),
            )
            .child(text(byline).font(type_::LABEL).color(p.muted_text).wrap())
            .child(
                col()
                    .key("wizard-technic-description")
                    .max_h(104.0)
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
            .child(text("Build").font(type_::SECTION).color(p.secondary_text));

        let effective = effective_build(d, &pack);
        let mut builds = col()
            .key("wizard-technic-builds")
            .h(112.0)
            .w_full()
            .padding(4.0)
            .gap(2.0)
            .fill(p.panel)
            .radius(6.0)
            .scroll(ScrollSpec::default());
        for (index, build) in pack.builds.iter().enumerate() {
            let selected = effective == Some(index);
            let label = if build == &pack.recommended && pack.builds.len() > 1 {
                format!("{build} (recommended)")
            } else {
                build.clone()
            };
            builds = builds.child(
                row()
                    .key(format!("wizard-technic-build-{index}"))
                    .role("button")
                    .label(label.clone())
                    .w_full()
                    .h(25.0)
                    .px(8.0)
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
                            d.platforms.technic_build = Some(index);
                            d.error = None;
                        }
                    })
                    .child(text(label).font(type_::LABEL).color(p.text)),
            );
        }
        detail_pane = detail_pane.child(builds).child(
            text("OK installs the selected build as a new instance.")
                .font(type_::MONO_CAPTION)
                .color(p.muted_text)
                .wrap(),
        );
    } else if loading_detail {
        detail_pane = detail_pane.child(empty_note(
            "Loading pack details…",
            "The available builds will appear here.",
            p,
        ));
    } else if detail_error.is_some() {
        detail_pane = detail_pane.child(empty_note(
            "Could not load this pack",
            "Choose another pack or try the search again.",
            p,
        ));
    } else {
        detail_pane = detail_pane.child(empty_note(
            "Choose a Technic pack",
            "Search or browse trending packs, then select one to see its builds.",
            p,
        ));
    }

    let mut page = col()
        .key("wizard-technic-page")
        .w_full()
        .h_full()
        .min_h(0.0)
        .gap(8.0)
        .child(search)
        .child(
            row()
                .key("wizard-technic-body")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .gap(10.0)
                .child(list)
                .child(detail_pane),
        );
    if loading_search {
        page = page.child(
            text("Loading Technic packs…")
                .font(type_::LABEL)
                .color(p.secondary_text),
        );
    } else if let Some(error) = search_error.or(detail_error) {
        page = page.child(text(error).font(type_::LABEL).color(p.danger));
    }
    page
}

pub(super) fn confirm(s: &mut MainWin) -> bool {
    let (pack, build, requested_name, group, icon) = {
        let Some(d) = create_mut(s) else {
            return false;
        };
        let Some(pack) = current_detail(d) else {
            d.error = Some("Select a Technic pack.".into());
            return false;
        };
        let Some(index) = effective_build(d, &pack) else {
            d.error = Some("Select a Technic build.".into());
            return false;
        };
        let Some(build) = pack.builds.get(index).cloned() else {
            d.error = Some("Select a Technic build.".into());
            return false;
        };
        (
            pack,
            build,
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
        let result = technic::install(&paths, &downloader, &pack, &build)
            .await
            .map_err(|error| error.to_string());
        complete_instance_install(&handle, result, requested_name, group, icon);
    });
    true
}
