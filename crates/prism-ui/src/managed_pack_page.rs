//! Instance window page: managed Modrinth packs.
//!
//! The GPUI implementation used a native confirmation prompt and a markdown
//! widget. Rune has no native prompt in its window API and this crate does not
//! enable rune-kit's optional markdown feature, so this port uses an in-page
//! confirmation overlay and a small markdown/HTML subset renderer that keeps
//! links clickable.
// RUNE-PORT: changelog images are not loaded; image markup is stripped.

mod changelog;
use crate::instance_window::{InstanceWin, Page};
use crate::state::{self, TaskSlot};
use crate::ui::{self, Palette};
use prism_core::managed_pack::{self, ManagedPack, Snapshot, Version};
use rune::tok::type_;
use rune::{col, row, text, Color, El, ScrollSpec};
use std::sync::Arc;

type LoadTask = TaskSlot<LoadOutcome>;
type UpdateTask = TaskSlot<UpdateOutcome>;

enum LoadOutcome {
    Loaded {
        snapshot: Snapshot,
        versions: Result<Vec<Version>, String>,
    },
    NotManaged,
    Failed(String),
}

enum UpdateOutcome {
    Updated {
        pack: ManagedPack,
        snapshot: Option<Snapshot>,
    },
    Failed(String),
}

#[derive(Clone)]
struct ConfirmUpdate {
    snapshot: Arc<Snapshot>,
    version: Version,
}

#[derive(Default)]
pub struct State {
    loaded: bool,
    available: Option<bool>,
    snapshot: Option<Arc<Snapshot>>,
    current: Option<ManagedPack>,
    versions: Vec<Version>,
    selected: Option<usize>,
    busy: bool,
    status: String,
    load_task: Option<LoadTask>,
    update_task: Option<UpdateTask>,
    confirm: Option<ConfirmUpdate>,
}

pub fn poll(s: &mut InstanceWin) {
    drain_load(s);
    drain_update(s);
    if s.page == Page::ManagedPack && !s.managed_pack.loaded && !s.managed_pack.busy {
        refresh(s);
    }
}

fn drain_load(s: &mut InstanceWin) {
    let Some(slot) = s.managed_pack.load_task.clone() else {
        return;
    };
    let Some(outcome) = state::slot_lock(&slot).take() else {
        return;
    };
    s.managed_pack.load_task = None;
    let page = &mut s.managed_pack;
    page.busy = false;
    match outcome {
        LoadOutcome::Loaded { snapshot, versions } => {
            page.available = Some(true);
            page.current = Some(snapshot.pack.clone());
            page.snapshot = Some(Arc::new(snapshot));
            page.status = match versions {
                Ok(versions) if !versions.is_empty() => {
                    page.selected = Some(0);
                    page.versions = versions;
                    String::new()
                }
                Ok(_) => "No releases found.".into(),
                Err(error) => format!("Could not load versions: {error}"),
            };
        }
        LoadOutcome::NotManaged => {
            page.available = Some(false);
            page.current = None;
            page.snapshot = None;
            page.versions.clear();
            page.selected = None;
            page.status = "This instance is not a managed pack.".into();
        }
        LoadOutcome::Failed(error) => {
            page.available = None;
            page.status = format!("Could not load pack: {error}");
        }
    }
}

fn drain_update(s: &mut InstanceWin) {
    let Some(slot) = s.managed_pack.update_task.clone() else {
        return;
    };
    let Some(outcome) = state::slot_lock(&slot).take() else {
        return;
    };
    s.managed_pack.update_task = None;
    let page = &mut s.managed_pack;
    page.busy = false;
    match outcome {
        UpdateOutcome::Updated { pack, snapshot } => {
            page.status = format!("Updated to {}.", pack.version);
            page.current = Some(pack);
            page.snapshot = snapshot.map(Arc::new);
        }
        UpdateOutcome::Failed(error) => {
            page.status = format!("Update failed: {error}");
        }
    }
}

fn refresh(s: &mut InstanceWin) {
    if s.managed_pack.busy {
        return;
    }
    let (instance, downloader, runtime, handle) = {
        let shared = state::lock(&s.shared);
        let Some(instance) = shared.instances.get(&s.instance_id).cloned() else {
            drop(shared);
            s.managed_pack.loaded = true;
            s.managed_pack.status = "The instance no longer exists.".into();
            return;
        };
        (
            instance,
            shared.runtime.downloader.clone(),
            shared.runtime.clone(),
            s.shared.clone(),
        )
    };

    let slot = state::task_slot::<LoadOutcome>();
    let page = &mut s.managed_pack;
    page.load_task = Some(slot.clone());
    page.loaded = true;
    page.busy = true;
    page.available = None;
    page.snapshot = None;
    page.versions.clear();
    page.selected = None;
    page.confirm = None;
    page.status = "Fetching pack releases…".into();

    runtime.spawn(async move {
        let outcome = if !ManagedPack::present(&instance) {
            LoadOutcome::NotManaged
        } else {
            match Snapshot::load(instance) {
                Ok(snapshot) => {
                    let versions = managed_pack::versions(&downloader, &snapshot.pack.project_id)
                        .await
                        .map_err(|error| error.to_string());
                    LoadOutcome::Loaded { snapshot, versions }
                }
                Err(error) => LoadOutcome::Failed(error.to_string()),
            }
        };
        *state::slot_lock(&slot) = Some(outcome);
        let mut shared = state::lock(&handle);
        shared.touch();
        shared.wake_all();
    });
}

fn update_managed_pack(s: &mut InstanceWin, snapshot: Arc<Snapshot>, version: Version) {
    if s.managed_pack.busy
        || !s
            .managed_pack
            .snapshot
            .as_ref()
            .is_some_and(|current| Arc::ptr_eq(current, &snapshot))
    {
        return;
    }

    let (instance, paths, downloader, runtime, handle) = {
        let shared = state::lock(&s.shared);
        if shared.is_running(&s.instance_id) {
            drop(shared);
            s.managed_pack.status = "Close Minecraft before updating this pack.".into();
            return;
        }
        let Some(instance) = shared.instances.get(&s.instance_id).cloned() else {
            drop(shared);
            s.managed_pack.status = "The instance no longer exists.".into();
            return;
        };
        (
            instance,
            shared.paths.clone(),
            shared.runtime.downloader.clone(),
            shared.runtime.clone(),
            s.shared.clone(),
        )
    };

    let lock = match crate::instance_lock::acquire(&paths, &instance) {
        Ok(lock) => lock,
        Err(error) => {
            s.managed_pack.status = format!("Could not lock instance: {error}");
            return;
        }
    };

    let slot = state::task_slot::<UpdateOutcome>();
    let page = &mut s.managed_pack;
    page.update_task = Some(slot.clone());
    page.busy = true;
    page.status = format!("Installing {}…", version.version_number);

    runtime.spawn(async move {
        let _lock = lock;
        let outcome = match snapshot.update(&downloader, &version).await {
            Ok(pack) => UpdateOutcome::Updated {
                pack,
                snapshot: Snapshot::load(instance).ok(),
            },
            Err(error) => UpdateOutcome::Failed(error.to_string()),
        };
        *state::slot_lock(&slot) = Some(outcome);
        let mut shared = state::lock(&handle);
        shared.touch();
        shared.wake_all();
    });
}

fn cancel_update(s: &mut InstanceWin) {
    s.managed_pack.confirm = None;
}

fn accept_update(s: &mut InstanceWin) {
    let Some(confirm) = s.managed_pack.confirm.take() else {
        return;
    };
    update_managed_pack(s, confirm.snapshot, confirm.version);
}

pub fn view(s: &InstanceWin, p: &Palette) -> El {
    let page = &s.managed_pack;
    if page.available == Some(false) {
        return col()
            .key("managed-pack-page")
            .grow(1.0)
            .min_w(0.0)
            .h_full()
            .center()
            .child(
                ui::elevated_card("managed-pack-unavailable-card", p)
                    .padding(24.0)
                    .center()
                    .gap(8.0)
                    .child(rune::icon(&crate::icons::PACKAGE, 30.0).color(p.muted_text))
                    .child(
                        text(page.status.clone())
                            .font(type_::BODY)
                            .color(p.secondary_text),
                    ),
            );
    }

    let running = state::lock(&s.shared).is_running(&s.instance_id);
    let current = page.current.as_ref();
    let selected = page.selected.and_then(|index| page.versions.get(index));
    let can_update = !running
        && !page.busy
        && page.snapshot.is_some()
        && current
            .zip(selected)
            .is_some_and(|(current, selected)| current.version_id != selected.id);

    let mut versions = col().key("pack-release-list").gap(5.0).w_full();
    for (index, version) in page.versions.iter().enumerate() {
        let installed = current.is_some_and(|pack| pack.version_id == version.id);
        let selected_row = page.selected == Some(index);
        let label = version.version_number.clone();
        let mut row_content = row()
            .key(format!("pack-release-content-{index}"))
            .grow(1.0)
            .min_w(0.0)
            .gap(6.0)
            .items_center()
            .child(
                text(label)
                    .font(type_::LABEL)
                    .color(if installed { p.accent } else { p.text })
                    .truncate(),
            );
        if installed {
            row_content = row_content.child(ui::icon_pill_badge(
                &crate::icons::CHECK,
                "installed",
                p.success,
                p,
            ));
        }
        versions = versions.child(
            row()
                .key(format!("pack-release-{index}"))
                .role("button")
                .label(version.version_number.clone())
                .w_full()
                .h(34.0)
                .px(9.0)
                .center_y()
                .radius(10.0)
                .fill(if selected_row {
                    p.selection
                } else {
                    Color::TRANSPARENT
                })
                .border(
                    1.0,
                    if selected_row {
                        p.accent.alpha(0.58)
                    } else {
                        Color::TRANSPARENT
                    },
                )
                .hover_fill(p.hover)
                .press_fill(p.press)
                .press_scale(0.98)
                .on_press(move |s: &mut InstanceWin| {
                    if !s.managed_pack.busy {
                        s.managed_pack.selected = Some(index);
                    }
                })
                .child(row_content),
        );
    }

    let title = current
        .map(|pack| pack.name.clone())
        .unwrap_or_else(|| "Managed Pack".into());
    let installed_version = current
        .map(|pack| pack.version.clone())
        .unwrap_or_else(|| "unknown".into());
    let latest = page.versions.first();
    let up_to_date = current
        .zip(latest)
        .is_some_and(|(current, latest)| current.version_id == latest.id);
    let status = if running {
        "Close Minecraft before updating this pack.".to_owned()
    } else {
        page.status.clone()
    };
    let status_color = if status.starts_with("Updated") {
        p.success
    } else if status.starts_with("Could") || status.starts_with("Update failed") {
        p.danger
    } else {
        p.secondary_text
    };

    let changelog_title = selected
        .map(|version| format!("Changelog — {}", version.name))
        .unwrap_or_else(|| "Changelog".into());
    let changelog = selected
        .and_then(|version| version.changelog.as_deref())
        .filter(|text| !text.is_empty())
        .unwrap_or("No changelog available.");

    let mut summary_badges = row()
        .key("managed-pack-summary-badges")
        .gap(6.0)
        .items_center()
        .child(ui::icon_pill_badge(
            &crate::icons::PACKAGE,
            "Modrinth",
            ui::hex_color("#1bd96a").unwrap_or(p.success),
            p,
        ))
        .child(ui::pill_badge(
            format!("installed {installed_version}"),
            p.accent_secondary,
            p,
        ));
    if let Some(latest) = latest {
        summary_badges = summary_badges.child(ui::icon_pill_badge(
            if up_to_date {
                &crate::icons::CHECK
            } else {
                &crate::icons::SPARKLES
            },
            if up_to_date {
                format!("up to date · {}", latest.version_number)
            } else {
                format!("update {} available", latest.version_number)
            },
            if up_to_date { p.success } else { p.warning },
            p,
        ));
    }

    let mut content = col()
        .key("managed-pack-page")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .padding(16.0)
        .gap(12.0)
        .child(
            ui::elevated_card("managed-pack-summary", p)
                .w_full()
                .padding(16.0)
                .gap(10.0)
                .child(
                    row()
                        .key("managed-pack-title-row")
                        .w_full()
                        .gap(10.0)
                        .items_center()
                        .child(
                            row()
                                .key("managed-pack-icon")
                                .size(46.0, 46.0)
                                .center()
                                .radius(14.0)
                                .fill(p.accent.alpha(0.15))
                                .border(1.0, p.accent.alpha(0.36))
                                .child(rune::icon(&crate::icons::PACKAGE, 22.0).color(p.accent)),
                        )
                        .child(
                            col()
                                .key("managed-pack-title-text")
                                .grow(1.0)
                                .min_w(0.0)
                                .gap(4.0)
                                .child(text(title).font(type_::TITLE).color(p.text).truncate())
                                .child(summary_badges),
                        ),
                )
                .child(
                    row()
                        .key("managed-pack-actions")
                        .gap(8.0)
                        .items_center()
                        .child(ui::button(
                            "refresh-managed-pack",
                            "Refresh",
                            p,
                            !page.busy,
                            refresh,
                        ))
                        .child(ui::spectral_button(
                            "update-managed-pack",
                            Some(&crate::icons::DOWNLOAD),
                            if page.busy {
                                "Working…"
                            } else {
                                "Update Pack"
                            },
                            p,
                            can_update,
                            |s: &mut InstanceWin| {
                                let page = &s.managed_pack;
                                let Some(snapshot) = page.snapshot.clone() else {
                                    return;
                                };
                                let Some(version) = page
                                    .selected
                                    .and_then(|index| page.versions.get(index))
                                    .cloned()
                                else {
                                    return;
                                };
                                if version.id != snapshot.pack.version_id {
                                    s.managed_pack.confirm =
                                        Some(ConfirmUpdate { snapshot, version });
                                }
                            },
                        ))
                        .child(
                            text(status)
                                .font(type_::LABEL)
                                .color(status_color)
                                .grow(1.0)
                                .min_w(0.0)
                                .truncate(),
                        ),
                ),
        )
        .child(
            row()
                .key("managed-pack-details")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .gap(12.0)
                .child(
                    ui::elevated_card("managed-pack-versions", p)
                        .w(230.0)
                        .h_full()
                        .min_h(0.0)
                        .padding(10.0)
                        .gap(8.0)
                        .child(
                            row()
                                .key("managed-pack-versions-title")
                                .gap(6.0)
                                .items_center()
                                .child(
                                    rune::icon(&crate::icons::STAR, 14.0).color(p.accent_secondary),
                                )
                                .child(text("Pack versions").font(type_::SECTION).color(p.text)),
                        )
                        .child(
                            versions
                                .scroll(ScrollSpec::default())
                                .grow(1.0)
                                .min_h(0.0)
                                .w_full(),
                        ),
                )
                .child(
                    ui::elevated_card("managed-pack-changelog-card", p)
                        .grow(1.0)
                        .min_w(0.0)
                        .h_full()
                        .min_h(0.0)
                        .padding(12.0)
                        .gap(8.0)
                        .child(
                            row()
                                .key("managed-pack-changelog-title-row")
                                .gap(6.0)
                                .items_center()
                                .child(rune::icon(&crate::icons::SPARKLES, 14.0).color(p.accent))
                                .child(
                                    text(changelog_title)
                                        .font(type_::SECTION)
                                        .color(p.text)
                                        .truncate(),
                                ),
                        )
                        .child(
                            col()
                                .key("pack-changelog")
                                .grow(1.0)
                                .min_h(0.0)
                                .w_full()
                                .padding(10.0)
                                .fill(p.base.alpha(if p.dark { 0.7 } else { 0.88 }))
                                .border(1.0, p.border.alpha(0.72))
                                .radius(10.0)
                                .scroll(ScrollSpec::default())
                                .child(changelog::render_changelog(changelog, p)),
                        ),
                ),
        );

    if let Some(confirm) = &page.confirm {
        let message = format!(
            "Change {} from {} to {}?\n\nPack-owned files and overrides may change or be removed. Existing saves and other user files are kept.",
            confirm.snapshot.pack.name, confirm.snapshot.pack.version, confirm.version.version_number
        );
        let dialog = col()
            .key("confirm-pack-update")
            .gap(10.0)
            .child(text("Update Pack").font(type_::TITLE).color(p.text))
            .child(text(message).font(type_::BODY).color(p.text).wrap())
            .child(
                row()
                    .key("confirm-pack-update-buttons")
                    .w_full()
                    .gap(8.0)
                    .justify_end()
                    .child(ui::button(
                        "cancel-pack-update",
                        "Cancel",
                        p,
                        true,
                        cancel_update,
                    ))
                    .child(ui::spectral_button(
                        "confirm-pack-update",
                        Some(&crate::icons::DOWNLOAD),
                        "Update Pack",
                        p,
                        true,
                        accept_update,
                    )),
            );
        content = content.child(
            ui::modal_backdrop::<InstanceWin>(dialog, p, 460.0, cancel_update).pin(
                Some(0.0),
                Some(0.0),
                Some(0.0),
                Some(0.0),
            ),
        );
    }

    content
}
