//! Create-instance dialog, mirroring the legacy `CreateInstanceState`:
//! name/group fields, Java vs Horizon game type, a filterable Minecraft
//! version list (release/snapshot), optional loader selection and an icon
//! picker. Java creation is synchronous; Horizon creation runs on a blocking
//! thread and reports through `horizon_slot`.

use crate::dialogs::{self, Dialog};
use crate::main_window::MainWin;
use crate::state::{self, TaskSlot};
use crate::ui::{self, Palette};
use prism_core::loaders::Loader;
use rune::tok::type_;
use rune::{col, row, text, El, ScrollSpec, TextEdit};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum LoaderKind {
    Vanilla,
    Fabric,
    Quilt,
    Forge,
    NeoForge,
}

impl LoaderKind {
    const ALL: [LoaderKind; 5] = [
        LoaderKind::Vanilla,
        LoaderKind::Fabric,
        LoaderKind::Quilt,
        LoaderKind::Forge,
        LoaderKind::NeoForge,
    ];

    fn label(self) -> &'static str {
        match self {
            LoaderKind::Vanilla => "Vanilla",
            LoaderKind::Fabric => "Fabric",
            LoaderKind::Quilt => "Quilt",
            LoaderKind::Forge => "Forge",
            LoaderKind::NeoForge => "NeoForge",
        }
    }

    fn loader(self, version: &str) -> Option<Loader> {
        match self {
            LoaderKind::Vanilla => None,
            LoaderKind::Fabric => Some(Loader::Fabric { version: version.to_string() }),
            LoaderKind::Quilt => Some(Loader::Quilt { version: version.to_string() }),
            LoaderKind::Forge => Some(Loader::Forge { version: version.to_string() }),
            LoaderKind::NeoForge => Some(Loader::NeoForge { version: version.to_string() }),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ReleaseFilter {
    All,
    Release,
    Snapshot,
}

/// `(generation, result)` written by loader-version fetches; the generation
/// lets the view ignore stale responses.
pub type LoaderVersions = (u64, Result<Vec<String>, String>);

pub struct CreateInstance {
    name: TextEdit,
    group: TextEdit,
    version_filter: TextEdit,
    selected_version: Option<String>,
    release_filter: ReleaseFilter,
    horizon: bool,
    creating: bool,
    error: Option<String>,
    /// Set once the async Horizon creation finishes; `Ok` hides the dialog.
    horizon_slot: TaskSlot<Result<(), String>>,
    loader_kind: LoaderKind,
    /// Latest loader-version request `(gen, kind, minecraft version)`.
    loader_request: Option<(u64, LoaderKind, String)>,
    loader_selected: Option<String>,
    loader_slot: TaskSlot<LoaderVersions>,
    loader_gen: u64,
    icon_key: String,
    icons: Vec<prism_core::icons::Icon>,
    icons_error: Option<String>,
    show_icons: bool,
}

impl CreateInstance {
    pub fn new() -> CreateInstance {
        CreateInstance {
            name: TextEdit::new(""),
            group: TextEdit::new(""),
            version_filter: TextEdit::new(""),
            selected_version: None,
            release_filter: ReleaseFilter::All,
            horizon: false,
            creating: false,
            error: None,
            horizon_slot: state::task_slot(),
            loader_kind: LoaderKind::Vanilla,
            loader_request: None,
            loader_selected: None,
            loader_slot: state::task_slot(),
            loader_gen: 0,
            icon_key: "default".to_string(),
            icons: Vec::new(),
            icons_error: None,
            show_icons: false,
        }
    }
}

/// `Some((content, width))` to render, `None` when the dialog is finished
/// (a completed Horizon create closes itself).
pub fn view(d: &CreateInstance, s: &MainWin, p: &Palette) -> Option<(El, f32)> {
    let horizon_done = state::slot_lock(&d.horizon_slot)
        .as_ref()
        .is_some_and(|r| r.is_ok());
    if horizon_done {
        return None;
    }
    let horizon_error = state::slot_lock(&d.horizon_slot)
        .as_ref()
        .and_then(|r| r.as_ref().err().cloned());
    let creating = d.creating && horizon_error.is_none();
    let error = d.error.clone().or(horizon_error);

    let shared = state::lock(&s.shared);
    let manifest_loading = shared.manifest_loading;
    let versions: Vec<(String, String)> = shared
        .manifest
        .as_ref()
        .map(|m| {
            m.versions
                .iter()
                .take(300)
                .map(|v| (v.id.clone(), v.version_type.clone()))
                .collect()
        })
        .unwrap_or_default();
    let icons_dir = shared.paths.icons_dir();
    drop(shared);

    let filter = d.version_filter.text.to_lowercase();
    let version_rows: Vec<(String, String)> = versions
        .iter()
        .filter(|(id, vtype)| {
            (filter.is_empty() || id.to_lowercase().contains(&filter))
                && match d.release_filter {
                    ReleaseFilter::All => true,
                    ReleaseFilter::Release => vtype == "release",
                    ReleaseFilter::Snapshot => vtype == "snapshot",
                }
        })
        .cloned()
        .collect();

    let mut content = col()
        .key("create-instance")
        .gap(8.0)
        .child(dialogs::dialog_title("Create Instance", p))
        .child(dialogs::field(
            &d.name,
            "ci-name",
            "Instance name",
            p,
            rune::edit_access(|s: &mut MainWin| match s.dialog.as_mut() {
                Some(Dialog::CreateInstance(d)) => &mut d.name,
                _ => unreachable!(),
            }),
        ))
        .child(dialogs::field(
            &d.group,
            "ci-group",
            "Group (optional)",
            p,
            rune::edit_access(|s: &mut MainWin| match s.dialog.as_mut() {
                Some(Dialog::CreateInstance(d)) => &mut d.group,
                _ => unreachable!(),
            }),
        ));

    // Game type: Java or Horizon.
    let mut types = row().key("ci-types").gap(8.0).items_center();
    for (horizon, label) in [(false, "Minecraft: Java Edition"), (true, "Horizon")] {
        let selected = horizon == d.horizon;
        types = types.child(chip(
            if horizon { "ci-type-horizon" } else { "ci-type-java" },
            label,
            selected,
            !creating,
            move |s: &mut MainWin| {
                if let Some(Dialog::CreateInstance(d)) = s.dialog.as_mut() {
                    if d.horizon != horizon {
                        d.horizon = horizon;
                        d.error = None;
                    }
                }
            },
            p,
        ));
    }
    content = content.child(row().gap(6.0).items_center().child(
        text("Game:").font(type_::LABEL).color(p.secondary_text),
    ).child(types));

    if d.horizon {
        content = content.child(
            text("Creates a Horizon game folder through the official Horizon launcher. Install Horizon and sign in there before playing.")
                .font(type_::LABEL)
                .color(p.secondary_text),
        );
    } else {
        content = content.child(
            col()
                .gap(4.0)
                .child(dialogs::caption(
                    &if manifest_loading {
                        "Loading versions…".to_string()
                    } else {
                        format!(
                            "Minecraft Version{}",
                            d.selected_version
                                .as_ref()
                                .map(|v| format!(": {v}"))
                                .unwrap_or_default()
                        )
                    },
                    p,
                ))
                .child(dialogs::field(
                    &d.version_filter,
                    "ci-version-filter",
                    "Filter versions…",
                    p,
                    rune::edit_access(|s: &mut MainWin| match s.dialog.as_mut() {
                        Some(Dialog::CreateInstance(d)) => &mut d.version_filter,
                        _ => unreachable!(),
                    }),
                )),
        );

        // Release/snapshot filter chips.
        let mut rf = row().key("ci-rf").gap(6.0);
        for (filter, label) in [
            (ReleaseFilter::All, "All"),
            (ReleaseFilter::Release, "Release"),
            (ReleaseFilter::Snapshot, "Snapshot"),
        ] {
            rf = rf.child(chip(
                match filter {
                    ReleaseFilter::All => "ci-rf-all",
                    ReleaseFilter::Release => "ci-rf-release",
                    ReleaseFilter::Snapshot => "ci-rf-snapshot",
                },
                label,
                d.release_filter == filter,
                !creating,
                move |s: &mut MainWin| {
                    if let Some(Dialog::CreateInstance(d)) = s.dialog.as_mut() {
                        d.release_filter = filter;
                    }
                },
                p,
            ));
        }
        content = content.child(rf);

        let mut list = col().key("ci-versions").gap(2.0);
        for (id, vtype) in &version_rows {
            let selected = d.selected_version.as_deref() == Some(id.as_str());
            let id_click = id.clone();
            list = list.child(
                row()
                    .key(format!("ci-ver-{id}"))
                    .role("button")
                    .label(id.clone())
                    .w_full()
                    .h(26.0)
                    .px(8.0)
                    .gap(8.0)
                    .center_y()
                    .radius(4.0)
                    .fill(if selected { p.selection } else { rune::Color::TRANSPARENT })
                    .hover_fill(p.hover)
                    .on_press(move |s: &mut MainWin| {
                        if let Some(Dialog::CreateInstance(d)) = s.dialog.as_mut() {
                            d.selected_version = Some(id_click.clone());
                            d.error = None;
                        }
                        refresh_loader(s);
                    })
                    .child(text(id.clone()).font(type_::BODY).color(p.text).grow(1.0).min_w(0.0).truncate())
                    .child(
                        text(vtype.clone())
                            .font(type_::MONO_CAPTION)
                            .color(p.muted_text),
                    ),
            );
        }
        content = content.child(
            list.scroll(ScrollSpec::default())
                .h(170.0)
                .w_full()
                .border(1.0, p.border)
                .radius(6.0),
        );

        content = content.child(loader_section(d, s, p));
        content = content.child(icon_section(d, s, &icons_dir, p));
    }

    if let Some(err) = error {
        content = content.child(text(err).font(type_::LABEL).color(p.danger));
    }
    if creating {
        content = content.child(text("Creating…").font(type_::LABEL).color(p.secondary_text));
    }

    let name_valid = !d.name.text.trim().is_empty();
    let version_valid = d.horizon || d.selected_version.is_some();
    let loader_valid = d.horizon
        || d.loader_kind == LoaderKind::Vanilla
        || d.loader_selected.is_some();
    let can_create = name_valid && version_valid && loader_valid && !creating;
    let ok_label = if creating { "Creating…" } else { "OK" };
    Some((
        content.child(dialogs::buttons(ok_label, can_create, confirm_create, p)),
        640.0,
    ))
}

/// Small toggle-style button used for the game-type, release-filter and
/// loader-kind pickers.
fn chip(
    key: &'static str,
    label: &str,
    selected: bool,
    enabled: bool,
    on_press: impl Fn(&mut MainWin) + 'static,
    p: &Palette,
) -> El {
    let mut b = row()
        .key(key)
        .role("button")
        .label(label.to_owned())
        .h(26.0)
        .px(10.0)
        .center()
        .radius(6.0)
        .child(
            text(label.to_owned())
                .font(type_::LABEL)
                .color(if enabled { p.text } else { p.muted_text }),
        );
    if enabled {
        b = b
            .fill(if selected { p.selection } else { p.panel })
            .border(1.0, if selected { p.accent } else { p.border })
            .hover_fill(p.hover)
            .press_fill(p.press)
            .on_press(on_press);
    } else {
        b = b.fill(p.panel.alpha(0.5)).border(1.0, p.border.alpha(0.5));
    }
    b
}

// -- loader selection --------------------------------------------------------

/// Re-fetch loader versions whenever the kind or Minecraft version changes.
/// Cheap to call from any dialog handler; it no-ops for Vanilla/Horizon.
fn refresh_loader(s: &mut MainWin) {
    let Some(Dialog::CreateInstance(d)) = s.dialog.as_mut() else {
        return;
    };
    let request = if d.horizon || d.loader_kind == LoaderKind::Vanilla {
        None
    } else {
        d.selected_version.clone().map(|mc| {
            d.loader_gen += 1;
            (d.loader_gen, d.loader_kind, mc)
        })
    };
    let Some((gen, kind, mc)) = request else {
        d.loader_request = None;
        d.loader_selected = None;
        *state::slot_lock(&d.loader_slot) = None;
        return;
    };
    d.loader_request = Some((gen, kind, mc.clone()));
    let slot = d.loader_slot.clone();
    let (runtime, client, handle) = {
        let shared = state::lock(&s.shared);
        (
            shared.runtime.clone(),
            shared.runtime.downloader.client(),
            s.shared.clone(),
        )
    };
    runtime.spawn(async move {
        let result = match kind {
            LoaderKind::Fabric | LoaderKind::Quilt => {
                let probe = kind.loader("").expect("fabric/quilt loader");
                prism_core::loaders::loader_versions(&client, &probe, &mc).await
            }
            LoaderKind::Forge => prism_core::loaders::forge_versions(&client, &mc).await,
            LoaderKind::NeoForge => prism_core::loaders::neoforge_versions(&client, &mc).await,
            LoaderKind::Vanilla => Ok(Vec::new()),
        };
        // Only the newest request may write its result.
        let mut guard = state::slot_lock(&slot);
        if guard.as_ref().map(|(g, _)| *g).unwrap_or(0) < gen {
            *guard = Some((gen, result));
        }
        drop(guard);
        state::wake(&handle);
    });
}

fn loader_section(d: &CreateInstance, _s: &MainWin, p: &Palette) -> El {
    let mut kinds = row().key("ci-loader-kinds").gap(6.0).flex_wrap();
    for kind in LoaderKind::ALL {
        let kind_copy = kind;
        kinds = kinds.child(chip(
            match kind {
                LoaderKind::Vanilla => "ci-loader-vanilla",
                LoaderKind::Fabric => "ci-loader-fabric",
                LoaderKind::Quilt => "ci-loader-quilt",
                LoaderKind::Forge => "ci-loader-forge",
                LoaderKind::NeoForge => "ci-loader-neoforge",
            },
            kind.label(),
            d.loader_kind == kind,
            true,
            move |s: &mut MainWin| {
                if let Some(Dialog::CreateInstance(d)) = s.dialog.as_mut() {
                    d.loader_kind = kind_copy;
                    d.loader_selected = None;
                    d.error = None;
                }
                refresh_loader(s);
            },
            p,
        ));
    }
    let mut section = col()
        .gap(4.0)
        .child(row().gap(6.0).items_center().child(
            text("Loader:").font(type_::LABEL).color(p.secondary_text),
        ).child(kinds));

    if d.loader_kind != LoaderKind::Vanilla {
        let request_gen = d.loader_request.as_ref().map(|(gen, _, _)| *gen);
        let payload = state::slot_lock(&d.loader_slot).clone();
        let current = payload
            .filter(|(gen, _)| Some(*gen) == request_gen)
            .map(|(_, result)| result);
        match current {
            Some(Ok(versions)) if !versions.is_empty() => {
                let mut list = col().key("ci-loader-versions").gap(2.0);
                for version in versions.iter().take(200) {
                    let selected = d.loader_selected.as_deref() == Some(version.as_str());
                    let version_click = version.clone();
                    list = list.child(
                        row()
                            .key(format!("ci-loader-{version}"))
                            .role("button")
                            .label(version.clone())
                            .w_full()
                            .h(24.0)
                            .px(8.0)
                            .center_y()
                            .radius(4.0)
                            .fill(if selected { p.selection } else { rune::Color::TRANSPARENT })
                            .hover_fill(p.hover)
                            .on_press(move |s: &mut MainWin| {
                                if let Some(Dialog::CreateInstance(d)) = s.dialog.as_mut() {
                                    d.loader_selected = Some(version_click.clone());
                                }
                            })
                            .child(
                                text(version.clone())
                                    .font(type_::BODY)
                                    .color(p.text),
                            ),
                    );
                }
                section = section.child(
                    list.scroll(ScrollSpec::default())
                        .h(110.0)
                        .w_full()
                        .border(1.0, p.border)
                        .radius(6.0),
                );
            }
            Some(Ok(_)) => {
                section = section.child(
                    text("No loader versions found for this Minecraft version.")
                        .font(type_::LABEL)
                        .color(p.muted_text),
                );
            }
            Some(Err(e)) => {
                section = section.child(text(e).font(type_::LABEL).color(p.danger));
            }
            None => {
                section = section.child(
                    text("Loading loaders…")
                        .font(type_::LABEL)
                        .color(p.secondary_text),
                );
            }
        }
    }
    section
}

// -- icon choice -------------------------------------------------------------

fn icon_section(d: &CreateInstance, s: &MainWin, icons_dir: &std::path::Path, p: &Palette) -> El {
    let preview_path = if d.icon_key == "default" {
        None
    } else {
        super::icon_picker::icon_file(icons_dir, &d.icon_key)
    };
    let preview = icon_visual(
        preview_path.as_deref(),
        initial_for(&d.name.text),
        s,
        28.0,
        p,
    );
    let mut section = col().gap(4.0).child(
        row()
            .key("ci-icon-row")
            .gap(8.0)
            .items_center()
            .child(dialogs::caption("Icon:", p))
            .child(preview)
            .child(ui::button(
                "ci-icon-choose",
                if d.show_icons { "Done" } else { "Choose…" },
                p,
                true,
                move |s: &mut MainWin| {
                    if let Some(Dialog::CreateInstance(d)) = s.dialog.as_mut() {
                        d.show_icons = !d.show_icons;
                        if d.show_icons {
                            let dir = state::lock(&s.shared).paths.icons_dir();
                            match super::icon_picker::scan_icons(&dir) {
                                Ok(icons) => {
                                    d.icons = icons;
                                    d.icons_error = None;
                                }
                                Err(e) => d.icons_error = Some(e.to_string()),
                            }
                        }
                    }
                },
            )),
    );
    if d.show_icons {
        // The "default" tile plus every scanned icon.
        let mut tiles: Vec<(String, Option<std::path::PathBuf>)> =
            vec![("default".to_string(), None)];
        tiles.extend(d.icons.iter().map(|i| (i.key.clone(), Some(i.path.clone()))));
        let mut wrap = row().key("ci-icon-wrap").w_full().flex_wrap().gap(6.0);
        for (key, path) in tiles {
            let selected = d.icon_key == key;
            let key_click = key.clone();
            let fallback = initial_for(&key);
            wrap = wrap.child(
                col()
                    .key(format!("ci-icon-{key}"))
                    .w(72.0)
                    .padding(4.0)
                    .gap(2.0)
                    .items_center()
                    .radius(6.0)
                    .fill(if selected { p.selection } else { p.hover })
                    .role("button")
                    .label(key.clone())
                    .on_press(move |s: &mut MainWin| {
                        if let Some(Dialog::CreateInstance(d)) = s.dialog.as_mut() {
                            d.icon_key = key_click.clone();
                        }
                    })
                    .child(icon_visual(
                        path.as_deref(),
                        fallback,
                        s,
                        44.0,
                        p,
                    ))
                    .child(
                        text(key.clone())
                            .font(type_::MONO_CAPTION)
                            .color(p.secondary_text)
                            .max_w(64.0)
                            .truncate(),
                    ),
            );
        }
        section = section.child(
            col()
                .key("ci-icon-grid")
                .gap(4.0)
                .child(wrap.scroll(ScrollSpec::default()).h(120.0).w_full())
                .children(d.icons_error.as_ref().map(|e| {
                    text(e.clone()).font(type_::LABEL).color(p.danger)
                })),
        );
    }
    section
}

/// Icon pixels when the file loads, otherwise the letter fallback tile.
fn icon_visual(
    path: Option<&std::path::Path>,
    initial: String,
    s: &MainWin,
    size: f32,
    p: &Palette,
) -> El {
    if let (Some(cache), Some(path)) = (&s.cache, path) {
        if let Ok(bytes) = std::fs::read(path) {
            let image = cache.load_scaled(bytes, size, 2.0);
            return rune::el()
                .size(size, size)
                .radius(6.0)
                .clip_soft(0.0)
                .pixels(image.pixels());
        }
    }
    letter_tile(initial, size, p)
}

fn letter_tile(initial: String, size: f32, p: &Palette) -> rune::El {
    rune::el()
        .size(size, size)
        .radius(6.0)
        .fill(p.success_bg)
        .center()
        .child(text(initial).font(type_::TITLE).color(p.success))
}

fn initial_for(name: &str) -> String {
    name.chars()
        .next()
        .map(|c| c.to_uppercase().to_string())
        .unwrap_or_else(|| "?".to_string())
}

// -- confirm ------------------------------------------------------------------

fn confirm_create(s: &mut MainWin) {
    // Surface a finished Horizon attempt before doing anything else.
    let horizon_error = {
        let Some(Dialog::CreateInstance(d)) = s.dialog.as_mut() else {
            return;
        };
        let err = state::slot_lock(&d.horizon_slot)
            .as_ref()
            .and_then(|r| r.as_ref().err().cloned());
        if let Some(e) = err.clone() {
            *state::slot_lock(&d.horizon_slot) = None;
            d.error = Some(e);
            d.creating = false;
        }
        err
    };
    if horizon_error.is_some() {
        return;
    }

    let Some(Dialog::CreateInstance(d)) = s.dialog.as_mut() else {
        return;
    };
    if d.creating {
        return;
    }
    let name = d.name.text.trim().to_owned();
    let group = d.group.text.trim().to_owned();
    if name.is_empty() {
        d.error = Some("Please enter a name.".to_string());
        return;
    }

    if d.horizon {
        start_horizon_create(s, name, group);
        return;
    }

    let Some(version) = d.selected_version.clone() else {
        d.error = Some("Please select a Minecraft version.".to_string());
        return;
    };
    let loader = if d.loader_kind == LoaderKind::Vanilla {
        None
    } else {
        match &d.loader_selected {
            Some(v) => d.loader_kind.loader(v),
            None => {
                d.error = Some("Please select a loader version.".to_string());
                return;
            }
        }
    };

    let paths = state::lock(&s.shared).paths.clone();
    match prism_core::InstanceList::create(&paths, &name, &d.icon_key, &version) {
        Ok(inst) => {
            if let Some(loader) = loader {
                if let Err(e) = prism_core::instance::set_loader(&inst, &loader) {
                    let mut shared = state::lock(&s.shared);
                    shared.toast = Some((
                        format!("Created, but could not set the loader: {e}"),
                        std::time::Instant::now(),
                    ));
                    shared.touch();
                }
            }
            let mut shared = state::lock(&s.shared);
            if !group.is_empty() {
                shared
                    .instances
                    .groups
                    .set_group(&inst.id, Some(group.as_str()));
                let _ = shared
                    .instances
                    .groups
                    .save(&shared.paths.instances_dir());
            }
            shared.reload_instances();
            shared.selected = Some(inst.id.clone());
            shared.touch();
            s.dialog = None;
        }
        Err(e) => {
            if let Some(Dialog::CreateInstance(d)) = s.dialog.as_mut() {
                d.error = Some(format!("Failed to create instance: {e}"));
            }
        }
    }
}

/// Horizon creation is blocking IPC with the Horizon launcher; run it off
/// the UI thread and report through `horizon_slot`.
fn start_horizon_create(s: &mut MainWin, name: String, group: String) {
    let Some(Dialog::CreateInstance(d)) = s.dialog.as_mut() else {
        return;
    };
    d.creating = true;
    d.error = None;
    let slot = d.horizon_slot.clone();
    *state::slot_lock(&slot) = None;
    let (paths, runtime, handle) = {
        let shared = state::lock(&s.shared);
        (
            shared.paths.clone(),
            shared.runtime.clone(),
            s.shared.clone(),
        )
    };
    runtime.handle().spawn_blocking(move || {
        let result = (|| -> Result<(), String> {
            let settings = prism_core::settings::Settings::load(&paths.global_config());
            let launcher = prism_core::horizon::HorizonLauncher::from_settings(&settings);
            let horizon = launcher.create(&name).map_err(|e| e.to_string())?;
            let inst = prism_core::InstanceList::link_horizon(&paths, horizon)
                .map_err(|e| {
                    format!("Horizon created the game folder, but Prism could not save its link: {e}")
                })?;
            let mut shared = state::lock(&handle);
            if !group.is_empty() {
                shared
                    .instances
                    .groups
                    .set_group(&inst.id, Some(group.as_str()));
                let _ = shared
                    .instances
                    .groups
                    .save(&shared.paths.instances_dir());
            }
            shared.reload_instances();
            shared.selected = Some(inst.id.clone());
            shared.touch();
            drop(shared);
            Ok(())
        })();
        *state::slot_lock(&slot) = Some(result);
        state::wake(&handle);
    });
}
