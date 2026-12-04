//! "Check for Updates" page for installed mods, ported from
//! `legacy/instance_window.rs` `check_mod_updates`, `apply_mod_update` and
//! `render_mod_updates`. Renders inside the Mods page as a sub-view.

use crate::instance_window::InstanceWin;
use crate::state::{self, slot_lock, task_slot, SharedHandle, TaskSlot};
use crate::ui::{self, Palette};
use prism_core::loaders::Loader;
use prism_core::modplatform::updates::{self, ModUpdate, UpdateReport};
use rune::tok::type_;
use rune::{col, row, text, El, ScrollSpec};
use std::path::PathBuf;

type CheckSlot = TaskSlot<Result<UpdateReport, String>>;
type ApplySlot = TaskSlot<Result<prism_core::modplatform::dependencies::DependencyReport, String>>;

/// Update-check state; `Some` in `mods_page::State` shows the updates view.
#[derive(Default)]
pub struct State {
    pub target: Option<(PathBuf, String, Loader)>,
    pub report: UpdateReport,
    pub busy: bool,
    pub status: String,
    pub applying: Option<(String, String)>, // (installed filename, title)
    check_slot: Option<CheckSlot>,
    apply_slot: Option<ApplySlot>,
}

/// Port of `check_mod_updates`: kick off `updates::check` on the runtime.
pub fn start_check(st: &mut State, shared: &SharedHandle, instance_id: &str) {
    if st.busy {
        return;
    }
    let guard = state::lock(shared);
    let Some(inst) = guard
        .instances
        .get(instance_id)
        .cloned()
        .filter(|i| !i.is_external())
    else {
        return;
    };
    let paths = guard.paths.clone();
    let runtime = guard.runtime.clone();
    let downloader = guard.runtime.downloader.clone();
    drop(guard);

    let root = inst.game_root();
    let mc = prism_core::launch::LaunchSettings::for_instance(&inst, &paths).mc_version;
    let loader = prism_core::instance::loader_of(&inst);
    *st = State {
        target: Some((root.clone(), mc.clone(), loader.clone())),
        busy: true,
        status: "Checking installed mods…".into(),
        ..State::default()
    };
    let slot = task_slot();
    st.check_slot = Some(slot.clone());
    let handle = shared.clone();
    runtime.spawn(async move {
        let result = updates::check(&root, &mc, &loader, &downloader)
            .await
            .map_err(|e| e.to_string());
        *slot_lock(&slot) = Some(result);
        state::wake(&handle);
    });
}

/// Port of `apply_mod_update`.
pub fn apply(st: &mut State, shared: &SharedHandle, instance_id: &str, update: ModUpdate) {
    if st.busy {
        return;
    }
    let guard = state::lock(shared);
    let Some(inst) = guard
        .instances
        .get(instance_id)
        .cloned()
        .filter(|i| !i.is_external())
    else {
        return;
    };
    let paths = guard.paths.clone();
    let runtime = guard.runtime.clone();
    let downloader = guard.runtime.downloader.clone();
    drop(guard);

    let target = (
        inst.game_root(),
        prism_core::launch::LaunchSettings::for_instance(&inst, &paths).mc_version,
        prism_core::instance::loader_of(&inst),
    );
    if st.target.as_ref() != Some(&target) {
        st.status = "Instance settings changed. Check for updates again.".into();
        st.report.updates.clear();
        return;
    }
    let lock = match crate::instance_lock::acquire(&paths, &inst) {
        Ok(lock) => lock,
        Err(error) => {
            st.status = format!("Could not update {}: {error}", update.title);
            return;
        }
    };
    let filename = update.installed_filename().to_owned();
    let title = update.title.clone();
    st.busy = true;
    st.status = format!("Updating {title}…");
    st.applying = Some((filename.clone(), title.clone()));
    let slot = task_slot();
    st.apply_slot = Some(slot.clone());
    let handle = shared.clone();
    let mc_version = target.1.clone();
    let loader_kind = target.2.clone();
    runtime.spawn(async move {
        let _lock = lock;
        let result = update
            .apply_with_dependencies(&downloader, &mc_version, &loader_kind)
            .await
            .map_err(|e| e.to_string());
        *slot_lock(&slot) = Some(result);
        state::wake(&handle);
    });
}

/// Drain task slots; call from `mods_page::poll`.
pub fn poll(st: &mut State, shared: &SharedHandle) {
    let check_result = st
        .check_slot
        .as_ref()
        .and_then(|slot| slot_lock(slot).take());
    if let Some(result) = check_result {
        {
            st.check_slot = None;
            st.busy = false;
            st.status = match result {
                Ok(report) => {
                    let count = report.updates.len();
                    let status = if count > 0 {
                        format!(
                            "{count} compatible update{} available.",
                            if count == 1 { "" } else { "s" }
                        )
                    } else if report.warnings.is_empty() && report.unmatched == 0 {
                        "No compatible updates found.".into()
                    } else {
                        "No updates found for mods that could be checked.".into()
                    };
                    st.report = report;
                    status
                }
                Err(error) => format!("Could not check for updates: {error}"),
            };
            state::lock(shared).touch();
        }
    }
    let apply_result = st
        .apply_slot
        .as_ref()
        .and_then(|slot| slot_lock(slot).take());
    if let Some(result) = apply_result {
        {
            st.apply_slot = None;
            st.busy = false;
            let Some((filename, title)) = st.applying.take() else {
                return;
            };
            st.status = match result {
                Ok(report) => {
                    st.report
                        .updates
                        .retain(|row| row.installed_filename() != filename);
                    let mut status = format!("Updated {title}.");
                    let summary = report.summary();
                    if !summary.is_empty() {
                        status.push_str(&format!(" Dependencies: {summary}."));
                    }
                    if let Some(warning) = report.warnings.first() {
                        status.push_str(&format!(" First dependency warning: {warning}"));
                    }
                    status
                }
                Err(error) => format!("Could not update {title}: {error}"),
            };
            state::lock(shared).touch();
        }
    }
}

/// Render the updates sub-view (legacy `render_mod_updates`).
pub fn view(s: &InstanceWin, p: &Palette, st: &State) -> El {
    let running = state::lock(&s.shared).is_running(&s.instance_id);
    let subtitle = st
        .target
        .as_ref()
        .map(|(_, mc, _)| format!("Mod Updates · Minecraft {mc}"))
        .unwrap_or_else(|| "Mod Updates".into());
    let count = st.report.updates.len();

    let header = row()
        .key("updates-header")
        .w_full()
        .px(12.0)
        .py(10.0)
        .gap(9.0)
        .items_center()
        .fill(p.surface_glass)
        .border_sides([0.0, 0.0, 1.0, 0.0], p.border)
        .child(
            col()
                .key("updates-header-text")
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(text(subtitle).font(type_::TITLE).color(p.text).truncate())
                .child(
                    text(if count == 0 {
                        "Everything is checked against its upstream provider".to_string()
                    } else {
                        format!(
                            "{count} compatible update{} ready",
                            if count == 1 { "" } else { "s" }
                        )
                    })
                    .font(type_::LABEL)
                    .color(p.muted_text)
                    .truncate(),
                ),
        )
        .child(ui::pill_badge(
            format!("{count} update{}", if count == 1 { "" } else { "s" }),
            if count == 0 {
                p.success
            } else {
                p.accent_secondary
            },
            p,
        ))
        .child(ui::button(
            "recheck-mod-updates",
            "Check again",
            p,
            !st.busy,
            move |s: &mut InstanceWin| {
                let shared = s.shared.clone();
                let id = s.instance_id.clone();
                if let Some(u) = s.mods.updates.as_mut() {
                    start_check(u, &shared, &id);
                }
            },
        ))
        .child(ui::button(
            "back-to-mods",
            "Back to installed",
            p,
            true,
            move |s: &mut InstanceWin| s.mods.updates = None,
        ));

    let mut list = col()
        .key("mod-updates-list")
        .gap(10.0)
        .w_full()
        .padding(12.0);

    if count == 0 && !st.busy {
        list = list.child(
            ui::elevated_card("updates-empty-card", p)
                .w_full()
                .padding(22.0)
                .center()
                .gap(8.0)
                .child(
                    row()
                        .key("updates-empty-icon")
                        .size(50.0, 50.0)
                        .center()
                        .radius(16.0)
                        .fill(p.success.alpha(0.14))
                        .border(1.0, p.success.alpha(0.34))
                        .child(rune::icon(&crate::icons::SPARKLES, 24.0).color(p.success)),
                )
                .child(
                    text("All shiny and up to date")
                        .font(type_::SECTION)
                        .color(p.text),
                )
                .child(
                    text("No compatible updates were found for the installed mods that could be checked.")
                        .font(type_::BODY)
                        .color(p.secondary_text)
                        .wrap(),
                ),
        );
    }

    for update in &st.report.updates {
        let row_update = update.clone();
        let filename = update.installed_filename().to_owned();
        let provider_tint = if update.provider.contains("Modrinth") {
            ui::hex_color("#1bd96a").unwrap_or(p.success)
        } else if update.provider.contains("CurseForge") {
            ui::hex_color("#f16436").unwrap_or(p.warning)
        } else {
            p.muted_text
        };
        list = list.child(
            ui::elevated_card(format!("update-{filename}"), p)
                .w_full()
                .padding(12.0)
                .radius(12.0)
                .child(
                    row()
                        .key(format!("update-row-{filename}"))
                        .w_full()
                        .gap(10.0)
                        .items_center()
                        .child(
                            row()
                                .key(format!("update-icon-{filename}"))
                                .size(40.0, 40.0)
                                .center()
                                .radius(12.0)
                                .fill(provider_tint.alpha(0.14))
                                .border(1.0, provider_tint.alpha(0.36))
                                .child(
                                    rune::icon(&crate::icons::DOWNLOAD, 18.0).color(provider_tint),
                                ),
                        )
                        .child(
                            col()
                                .key(format!("update-text-{filename}"))
                                .grow(1.0)
                                .min_w(0.0)
                                .gap(5.0)
                                .child(
                                    row()
                                        .key(format!("update-title-row-{filename}"))
                                        .gap(7.0)
                                        .items_center()
                                        .child(
                                            text(update.title.clone())
                                                .font(type_::SECTION)
                                                .color(p.text)
                                                .truncate(),
                                        )
                                        .child(ui::pill_badge(update.provider, provider_tint, p)),
                                )
                                .child(
                                    row()
                                        .key(format!("update-version-pills-{filename}"))
                                        .gap(6.0)
                                        .items_center()
                                        .child(ui::pill_badge(
                                            update.current_version.clone(),
                                            p.muted_text,
                                            p,
                                        ))
                                        .child(
                                            text("→").font(type_::LABEL).color(p.accent_secondary),
                                        )
                                        .child(ui::icon_pill_badge(
                                            &crate::icons::SPARKLES,
                                            update.new_version.clone(),
                                            p.accent_secondary,
                                            p,
                                        )),
                                ),
                        )
                        .child(ui::spectral_button(
                            format!("apply-update-{filename}"),
                            Some(&crate::icons::DOWNLOAD),
                            if st.busy {
                                "Updating…"
                            } else {
                                "Update Selected"
                            },
                            p,
                            !st.busy && !running,
                            move |s: &mut InstanceWin| {
                                let shared = s.shared.clone();
                                let id = s.instance_id.clone();
                                if let Some(u) = s.mods.updates.as_mut() {
                                    apply(u, &shared, &id, row_update.clone());
                                }
                            },
                        )),
                ),
        );
    }
    if st.report.locked > 0 || st.report.unmatched > 0 {
        list = list.child(row().key("updates-skipped-pill").child(ui::pill_badge(
            format!(
                "Skipped: {} locked, {} without a provider match",
                st.report.locked, st.report.unmatched
            ),
            p.warning,
            p,
        )));
    }
    for warning in &st.report.warnings {
        list = list.child(
            ui::elevated_card(format!("update-warning-{}", warning.len()), p)
                .w_full()
                .padding(10.0)
                .border(1.0, p.warning.alpha(0.45))
                .child(
                    text(warning.clone())
                        .font(type_::LABEL)
                        .color(p.warning)
                        .wrap(),
                ),
        );
    }

    col()
        .key("mod-updates-page")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .child(header)
        .child(
            row()
                .key("updates-status-row")
                .px(12.0)
                .pt(10.0)
                .child(ui::icon_pill_badge(
                    if st.busy {
                        &crate::icons::REFRESH
                    } else {
                        &crate::icons::CHECK
                    },
                    st.status.clone(),
                    if st.status.starts_with("Could") {
                        p.danger
                    } else {
                        p.accent
                    },
                    p,
                )),
        )
        .child(
            list.scroll(ScrollSpec::default())
                .grow(1.0)
                .min_h(0.0)
                .w_full(),
        )
}
