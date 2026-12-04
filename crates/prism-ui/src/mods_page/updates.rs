//! "Check for Updates" page for installed mods, ported from
//! `legacy/instance_window.rs` `check_mod_updates`, `apply_mod_update` and
//! `render_mod_updates`. Renders inside the Mods page as a sub-view.

use crate::instance_window::InstanceWin;
use crate::state::{self, slot_lock, task_slot, SharedHandle, TaskSlot};
use crate::ui::Palette;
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

    let header = row()
        .key("updates-header")
        .w_full()
        .px(12.0)
        .py(8.0)
        .gap(8.0)
        .items_center()
        .border_sides([0.0, 0.0, 1.0, 0.0], p.border)
        .child(
            col()
                .key("updates-header-text")
                .grow(1.0)
                .min_w(0.0)
                .child(text(subtitle).font(type_::TITLE).color(p.text).truncate()),
        )
        .child(row_button_pub(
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
        .child(row_button_pub(
            "back-to-mods",
            "Back to installed",
            p,
            true,
            move |s: &mut InstanceWin| s.mods.updates = None,
        ));

    let mut list = col()
        .key("mod-updates-list")
        .gap(8.0)
        .w_full()
        .padding(12.0);
    for update in &st.report.updates {
        let row_update = update.clone();
        let filename = update.installed_filename().to_owned();
        list = list.child(
            row()
                .key(format!("update-{filename}"))
                .w_full()
                .px(12.0)
                .py(8.0)
                .gap(12.0)
                .items_center()
                .fill(p.panel)
                .radius(8.0)
                .child(
                    col()
                        .key(format!("update-text-{filename}"))
                        .grow(1.0)
                        .min_w(0.0)
                        .child(
                            text(update.title.clone())
                                .font(type_::BODY)
                                .color(p.text)
                                .truncate(),
                        )
                        .child(
                            text(format!(
                                "{} → {} · {}",
                                update.current_version, update.new_version, update.provider
                            ))
                            .font(type_::LABEL)
                            .color(p.secondary_text)
                            .truncate(),
                        ),
                )
                .child(row_button_pub(
                    format!("apply-update-{filename}"),
                    "Update",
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
        );
    }
    if st.report.locked > 0 || st.report.unmatched > 0 {
        list = list.child(
            text(format!(
                "Skipped: {} locked, {} without a provider match.",
                st.report.locked, st.report.unmatched
            ))
            .font(type_::LABEL)
            .color(p.secondary_text),
        );
    }
    for warning in &st.report.warnings {
        list = list.child(text(warning.clone()).font(type_::LABEL).color(p.warning));
    }

    col()
        .key("mod-updates-page")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .child(header)
        .child(
            text(st.status.clone())
                .font(type_::BODY)
                .color(p.accent)
                .px(12.0)
                .pt(12.0),
        )
        .child(
            list.scroll(ScrollSpec::default())
                .grow(1.0)
                .min_h(0.0)
                .w_full(),
        )
}

fn row_button_pub<S: 'static>(
    key: impl Into<String>,
    label: impl Into<String>,
    p: &Palette,
    enabled: bool,
    on_press: impl Fn(&mut S) + 'static,
) -> El {
    let label = label.into();
    let mut b = row()
        .key(key)
        .role("button")
        .label(label.clone())
        .h(28.0)
        .px(10.0)
        .center()
        .radius(6.0)
        .child(
            text(label)
                .font(type_::LABEL)
                .color(if enabled { p.text } else { p.muted_text }),
        );
    if enabled {
        b = b
            .fill(p.panel)
            .border(1.0, p.border)
            .hover_fill(p.hover)
            .press_fill(p.press)
            .on_press(on_press);
    } else {
        b = b.fill(p.panel.alpha(0.5)).border(1.0, p.border.alpha(0.5));
    }
    b
}
