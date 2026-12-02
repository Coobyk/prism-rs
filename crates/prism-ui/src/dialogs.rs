//! In-window modal dialogs for the main window: create instance, import path,
//! quick play. Each dialog is a small state machine owned by the window state;
//! `build` renders it into the overlay layer.

use crate::main_window::MainWin;
use crate::state::{self, Shared};
use crate::ui::{self, Palette};
use rune::tok::type_;
use rune::{col, row, text, text_input, El, ScrollSpec, TextEdit};

pub enum Dialog {
    CreateInstance(CreateInstance),
    ImportPath(TextPrompt),
    QuickPlay(QuickPlay),
}

pub struct CreateInstance {
    pub name: TextEdit,
    pub versions: Vec<String>,
    pub selected_version: Option<usize>,
    pub error: Option<String>,
}

pub struct TextPrompt {
    pub title: &'static str,
    pub field: TextEdit,
    pub error: Option<String>,
}

pub struct QuickPlay {
    pub instance_id: String,
    pub worlds: Vec<String>,
    pub server: TextEdit,
}

impl Dialog {
    pub fn create_instance() -> Dialog {
        Dialog::CreateInstance(CreateInstance {
            name: TextEdit::new(""),
            versions: Vec::new(),
            selected_version: None,
            error: None,
        })
    }

    pub fn import_path() -> Dialog {
        Dialog::ImportPath(TextPrompt {
            title: "Import instance or modpack",
            field: TextEdit::new(""),
            error: None,
        })
    }

    pub fn quick_play(instance_id: String) -> Dialog {
        Dialog::QuickPlay(QuickPlay {
            instance_id,
            worlds: Vec::new(),
            server: TextEdit::new(""),
        })
    }
}

pub fn build(dialog: &Dialog, s: &MainWin, p: &Palette, layer: &mut Vec<El>) {
    let content = match dialog {
        Dialog::CreateInstance(d) => create_instance_view(d, s, p),
        Dialog::ImportPath(d) => import_view(d, s, p),
        Dialog::QuickPlay(d) => quick_play_view(d, s, p),
    };
    layer.push(ui::modal_backdrop::<MainWin>(content, p, 520.0, close_dialog));
}

fn dialog_title(title: &str, p: &Palette) -> El {
    text(title.to_owned()).font(type_::TITLE).color(p.text)
}

fn close_dialog(s: &mut MainWin) {
    s.dialog = None;
}

fn create_instance_view(d: &CreateInstance, s: &MainWin, p: &Palette) -> El {
    let locale = state::lock(&s.shared).locale;
    let manifest_versions: Vec<String> = {
        let shared = state::lock(&s.shared);
        shared
            .manifest
            .as_ref()
            .map(|m| m.versions.iter().take(80).map(|v| v.id.clone()).collect())
            .unwrap_or_default()
    };
    let loading = manifest_versions.is_empty();

    let mut version_list = col().key("ci-versions").gap(2.0);
    for (idx, version) in manifest_versions.iter().enumerate() {
        let selected = d.selected_version == Some(idx);
        version_list = version_list.child(
            row()
                .key(format!("ci-ver-{version}"))
                .w_full()
                .h(26.0)
                .px(8.0)
                .center_y()
                .radius(4.0)
                .fill(if selected { p.selection } else { rune::Color::TRANSPARENT })
                .hover_fill(p.hover)
                .on_press(move |s: &mut MainWin| {
                    if let Some(crate::dialogs::Dialog::CreateInstance(d)) = s.dialog.as_mut() {
                        d.selected_version = Some(idx);
                    }
                })
                .child(text(version.clone()).font(type_::BODY).color(p.text)),
        );
    }

    let name_valid = !d.name.text.trim().is_empty();
    let can_create = name_valid && d.selected_version.is_some();
    let err = d.error.clone();

    let mut content = col()
        .key("create-instance")
        .gap(8.0)
        .child(dialog_title(locale.text("New Instance"), p))
        .child(text(locale.text("Name")).font(type_::LABEL).color(p.secondary_text))
        .child(
            text_input(&d.name, type_::BODY)
                .key("ci-name")
                .single_line()
                .w_full()
                .h(30.0)
                .px(6.0)
                .border(1.0, p.border)
                .radius(6.0)
                .on_edit(|s: &mut MainWin| match s.dialog.as_mut() {
                    Some(Dialog::CreateInstance(d)) => &mut d.name,
                    _ => unreachable!(),
                }),
        )
        .child(
            text(if loading { locale.text("Loading versions…").to_owned() } else { locale.text("Minecraft version").to_owned() })
                .font(type_::LABEL)
                .color(p.secondary_text),
        )
        .child(
            version_list
                .scroll(ScrollSpec::default())
                .h(220.0)
                .w_full()
                .border(1.0, p.border)
                .radius(6.0),
        );
    if let Some(err) = err {
        content = content.child(text(err).font(type_::LABEL).color(p.danger));
    }
    content.child(
        row()
            .key("ci-buttons")
            .w_full()
            .gap(8.0)
            .justify_end()
            .child(ui::button("ci-cancel", locale.text("Cancel"), p, true, close_dialog))
            .child(ui::button("ci-create", locale.text("Create"), p, can_create, move |s: &mut MainWin| {
                let Some(Dialog::CreateInstance(d)) = s.dialog.as_mut() else { return };
                let name = d.name.text.trim().to_owned();
                let Some(idx) = d.selected_version else { return };
                let Some(version) = manifest_versions.get(idx).cloned() else { return };
                let paths = state::lock(&s.shared).paths.clone();
                match prism_core::InstanceList::create(&paths, &name, "default", &version) {
                    Ok(inst) => {
                        let mut shared = state::lock(&s.shared);
                        shared.reload_instances();
                        shared.selected = Some(inst.id.clone());
                        shared.touch();
                        s.dialog = None;
                    }
                    Err(e) => {
                        if let Some(Dialog::CreateInstance(d)) = s.dialog.as_mut() {
                            d.error = Some(format!("Could not create the instance: {e}"));
                        }
                    }
                }
            })),
    )
}

fn import_view(d: &TextPrompt, s: &MainWin, p: &Palette) -> El {
    let locale = state::lock(&s.shared).locale;
    let mut content = col()
        .key("import-dialog")
        .gap(8.0)
        .child(dialog_title(d.title, p))
        .child(
            text(locale.text("Path or URL (.mrpack, CurseForge zip, MultiMC instance, ftb:<id>)"))
                .font(type_::LABEL)
                .color(p.secondary_text),
        )
        .child(
            text_input(&d.field, type_::BODY)
                .key("import-path")
                .single_line()
                .w_full()
                .h(30.0)
                .px(6.0)
                .border(1.0, p.border)
                .radius(6.0)
                .on_edit(|s: &mut MainWin| match s.dialog.as_mut() {
                    Some(Dialog::ImportPath(d)) => &mut d.field,
                    _ => unreachable!(),
                }),
        );
    if let Some(err) = &d.error {
        content = content.child(text(err.clone()).font(type_::LABEL).color(p.danger));
    }
    let valid = !d.field.text.trim().is_empty();
    content.child(
        row()
            .key("import-buttons")
            .w_full()
            .gap(8.0)
            .justify_end()
            .child(ui::button("import-cancel", locale.text("Cancel"), p, true, close_dialog))
            .child(ui::button("import-confirm", locale.text("Import"), p, valid, move |s: &mut MainWin| {
                let Some(Dialog::ImportPath(d)) = s.dialog.as_mut() else { return };
                let path = d.field.text.trim().to_owned();
                let (paths, runtime) = {
                    let shared = state::lock(&s.shared);
                    (shared.paths.clone(), shared.runtime.clone())
                };
                let shared_handle = s.shared.clone();
                runtime.spawn(async move {
                    let downloader = state::lock(&shared_handle).runtime.downloader.clone();
                    let result = prism_core::import::import_source(&paths, &path, &downloader).await;
                    let mut shared = state::lock(&shared_handle);
                    match result {
                        Ok(outcome) => {
                            shared.reload_instances();
                            shared.selected = Some(outcome.instance.id.clone());
                            shared.toast = Some((format!("Imported {}", outcome.instance.name), std::time::Instant::now()));
                        }
                        Err(e) => {
                            shared.toast = Some((format!("Import failed: {e}"), std::time::Instant::now()));
                        }
                    }
                    shared.touch();
                    shared.wake_all();
                });
                s.dialog = None;
            })),
    )
}

fn quick_play_view(d: &QuickPlay, s: &MainWin, p: &Palette) -> El {
    let locale = state::lock(&s.shared).locale;
    let worlds: Vec<String> = {
        let shared = state::lock(&s.shared);
        shared
            .instances
            .get(&d.instance_id)
            .map(|i| i.worlds())
            .unwrap_or_default()
    };
    let mut list = col().key("qp-worlds").gap(2.0);
    for world in &worlds {
        let id = d.instance_id.clone();
        let world_name = world.clone();
        list = list.child(
            row()
                .key(format!("qp-world-{world}"))
                .w_full()
                .h(26.0)
                .px(8.0)
                .center_y()
                .radius(4.0)
                .hover_fill(p.hover)
                .on_press(move |s: &mut MainWin| {
                    let target = prism_core::launch::QuickPlayTarget::Singleplayer {
                        world: world_name.clone(),
                    };
                    Shared::start_launch_with(&s.shared, &id, Some(target));
                    s.dialog = None;
                })
                .child(text(world.clone()).font(type_::BODY).color(p.text)),
        );
    }
    col()
        .key("quick-play")
        .gap(8.0)
        .child(dialog_title(locale.text("Quick Play"), p))
        .child(text(locale.text("Join a world")).font(type_::LABEL).color(p.secondary_text))
        .child(
            list.scroll(ScrollSpec::default())
                .h(160.0)
                .w_full()
                .border(1.0, p.border)
                .radius(6.0),
        )
        .child(
            row()
                .key("qp-buttons")
                .w_full()
                .gap(8.0)
                .justify_end()
                .child(ui::button("qp-cancel", locale.text("Cancel"), p, true, close_dialog)),
        )
}
