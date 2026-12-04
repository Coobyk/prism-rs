//! "Export Mod List" dialog, ported from `legacy/mod_list_dialog.rs` into an
//! in-page modal overlay (the Rune port has no per-dialog windows).

use crate::instance_window::InstanceWin;
use crate::state::{self, slot_lock, task_slot, SharedHandle, TaskSlot};
use crate::ui::{self, Palette};
use prism_core::mod_list::{self, Fields, Format, ModListEntry};
use rune::tok::type_;
use rune::{
    col, row, text, text_input, El, FileDialogOptions, FileDialogResult, ScrollSpec, TextEdit,
};
use std::io::Write;
use std::path::PathBuf;

type EntriesSlot = TaskSlot<Vec<ModListEntry>>;

/// Dialog state; `Some` in `mods_page::State` shows the modal.
pub struct State {
    pub name: String,
    pub entries: Option<Vec<ModListEntry>>,
    pub format: Format,
    pub fields: Fields,
    pub template: TextEdit,
    pub destination: TextEdit,
    pub suggested_path: String,
    pub status: String,
    slot: Option<EntriesSlot>,
}

/// Port of `ModListDialog::default_path`.
fn default_path(name: &str, format: Format) -> String {
    let name = name.replace(['/', '\\', '<', '>', ':', '"', '|', '?', '*'], "_");
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map_or_else(|| PathBuf::from("."), PathBuf::from)
        .join(format!("{name}-mods.{}", format.extension()))
        .to_string_lossy()
        .into_owned()
}

/// Open the dialog for the window's instance (legacy `mod_list_dialog::open`).
pub fn open(s: &mut InstanceWin) {
    let (name, mods_dir, runtime, shared) = {
        let guard = state::lock(&s.shared);
        let Some(inst) = guard.instances.get(&s.instance_id).cloned() else {
            return;
        };
        (
            inst.name.clone(),
            inst.mods_dir(),
            guard.runtime.clone(),
            s.shared.clone(),
        )
    };
    let suggested = default_path(&name, Format::Html);
    let mut dialog = State {
        name,
        entries: None,
        format: Format::Html,
        fields: Fields::default(),
        template: TextEdit::new("{name} ({url}) [{version}] by {authors}"),
        destination: TextEdit::new(suggested.clone()),
        suggested_path: suggested,
        status: String::new(),
        slot: None,
    };
    let slot = task_slot();
    dialog.slot = Some(slot.clone());
    let handle = shared.clone();
    runtime.spawn(async move {
        let entries = tokio::task::spawn_blocking(move || mod_list::collect(&mods_dir))
            .await
            .unwrap_or_default();
        *slot_lock(&slot) = Some(entries);
        state::wake(&handle);
    });
    s.mods.export = Some(dialog);
}

/// Drain the entries slot; call from `mods_page::poll`.
pub fn poll(st: &mut State, shared: &SharedHandle) {
    let result = st.slot.as_ref().and_then(|slot| slot_lock(slot).take());
    if let Some(entries) = result {
        st.slot = None;
        st.entries = Some(entries);
        state::lock(shared).touch();
    }
}

fn rendered(st: &State) -> Option<String> {
    Some(mod_list::render(
        st.entries.as_deref()?,
        st.format,
        st.fields,
        st.template.text.as_str(),
    ))
}

/// Port of `ModListDialog::set_format`.
fn set_format(st: &mut State, format: Format) {
    let new_path = default_path(&st.name, format);
    if st.destination.text == st.suggested_path {
        st.destination.replace_text(new_path.clone());
    }
    st.suggested_path = new_path;
    st.format = format;
    st.status.clear();
}

/// Port of `ModListDialog::save` (create-new semantics preserved).
fn save(st: &mut State) {
    let Some(text) = rendered(st) else { return };
    let path = st.destination.text.trim().to_owned();
    if path.is_empty() {
        st.status = "Choose a destination path.".into();
        return;
    }
    st.status = match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .and_then(|mut file| file.write_all(text.as_bytes()))
    {
        Ok(()) => format!("Saved: {path}"),
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            "That file already exists. Choose a different destination.".into()
        }
        Err(error) => format!("Could not save: {error}"),
    };
}

fn chip_button<S: 'static>(
    key: impl Into<String>,
    label: impl Into<String>,
    p: &Palette,
    selected: bool,
    on_press: impl Fn(&mut S) + 'static,
) -> El {
    let label = label.into();
    let base = row()
        .key(key)
        .role("button")
        .label(label.clone())
        .h(30.0)
        .px(12.0)
        .center()
        .radius(999.0)
        .fill(if selected {
            p.accent.alpha(if p.dark { 0.24 } else { 0.16 })
        } else {
            p.surface_elevated
        })
        .border(
            1.0,
            if selected {
                p.accent.alpha(0.62)
            } else {
                p.border
            },
        )
        .hover_fill(p.hover)
        .hover_border(p.accent.alpha(0.42))
        .press_fill(p.press)
        .press_scale(0.96)
        .on_press(on_press)
        .gap(5.0);
    let base = if selected {
        base.child(rune::icon(&crate::icons::CHECK, 12.0).color(p.text))
    } else {
        base
    };
    base.child(text(label).font(type_::LABEL).color(if selected {
        p.text
    } else {
        p.secondary_text
    }))
}

fn action_button<S: 'static>(
    key: &'static str,
    label: &'static str,
    p: &Palette,
    enabled: bool,
    primary: bool,
    on_press: impl Fn(&mut S) + 'static,
) -> El {
    if primary {
        ui::spectral_button(key, None, label, p, enabled, on_press)
    } else {
        ui::button(key, label, p, enabled, on_press)
    }
}

/// Build the dialog card content; the caller wraps it in
/// `ui::modal_backdrop`. Returns `None` when the dialog is closed.
pub fn view(s: &InstanceWin, p: &Palette) -> Option<El> {
    let st = s.mods.export.as_ref()?;
    let ready = st.entries.is_some();
    let preview = rendered(st).unwrap_or_else(|| "Reading installed mods…".into());

    let mut formats = row().key("mod-list-formats").flex_wrap().gap(8.0);
    for format in Format::ALL {
        let selected = st.format == format;
        formats = formats.child(chip_button(
            format!("mod-list-format-{}", format.label()),
            format.label(),
            p,
            selected,
            move |s: &mut InstanceWin| {
                if let Some(d) = s.mods.export.as_mut() {
                    set_format(d, format);
                }
            },
        ));
    }

    let options: El = if st.format == Format::Custom {
        col()
            .key("mod-list-custom-options")
            .gap(4.0)
            .child(
                text("Placeholders: {name}, {mod_id}, {version}, {authors}, {url}, {filename}")
                    .font(type_::LABEL)
                    .color(p.secondary_text),
            )
            .child(
                text_input(&st.template, type_::BODY)
                    .key("mod-list-template")
                    .on_edit(|s: &mut InstanceWin| match s.mods.export.as_mut() {
                        Some(d) => &mut d.template,
                        None => unreachable!(),
                    }),
            )
    } else {
        let fields: [(&str, fn(&mut Fields) -> &mut bool); 4] = [
            ("Version", |f| &mut f.version),
            ("Authors", |f| &mut f.authors),
            ("URL", |f| &mut f.url),
            ("File name", |f| &mut f.filename),
        ];
        let mut chips = row().key("mod-list-field-options").flex_wrap().gap(8.0);
        for (label, field_fn) in fields {
            let mut values = st.fields;
            let selected = *field_fn(&mut values);
            chips = chips.child(chip_button(
                format!("mod-list-field-{label}"),
                label.to_owned(),
                p,
                selected,
                move |s: &mut InstanceWin| {
                    if let Some(d) = s.mods.export.as_mut() {
                        let value = field_fn(&mut d.fields);
                        *value = !*value;
                        d.status.clear();
                    }
                },
            ));
        }
        chips
    };

    let mut content = col()
        .key("mod-list-dialog")
        .gap(8.0)
        .child(
            text(format!("Export Mod List — {}", st.name))
                .font(type_::TITLE)
                .color(p.text),
        )
        .child(formats)
        .child(options)
        .child(text("Preview").font(type_::LABEL).color(p.secondary_text))
        .child(
            col()
                .key("mod-list-preview")
                .w_full()
                .h(180.0)
                .fill(p.base)
                .radius(6.0)
                .scroll(ScrollSpec::default())
                .child(
                    text(preview)
                        .font(type_::MONO_CAPTION.mono())
                        .color(p.text)
                        .w_full()
                        .padding(8.0),
                ),
        )
        .child(
            row()
                .key("mod-list-destination-row")
                .w_full()
                .gap(8.0)
                .items_center()
                .child(
                    text_input(&st.destination, type_::BODY)
                        .key("mod-list-destination")
                        .single_line()
                        .grow(1.0)
                        .min_w(0.0)
                        .h(30.0)
                        .px(6.0)
                        .border(1.0, p.border)
                        .radius(6.0)
                        .on_edit(|s: &mut InstanceWin| match s.mods.export.as_mut() {
                            Some(d) => &mut d.destination,
                            None => unreachable!(),
                        }),
                )
                .child(
                    row()
                        .key("mod-list-browse")
                        .role("button")
                        .label("Browse…")
                        .h(28.0)
                        .px(10.0)
                        .center()
                        .radius(6.0)
                        .fill(p.panel)
                        .border(1.0, p.border)
                        .hover_fill(p.hover)
                        .press_fill(p.press)
                        .on_press_tx(|_s: &mut InstanceWin, tx: &mut rune::Tx| {
                            tx.save_file(
                                FileDialogOptions {
                                    title: "Export Mod List".into(),
                                    ..Default::default()
                                },
                                |s: &mut InstanceWin, result: FileDialogResult, _tx: &mut rune::Tx| {
                                    match result {
                                        Ok(Some(path)) => {
                                            if let Some(d) = s.mods.export.as_mut() {
                                                d.destination
                                                    .replace_text(path.to_string_lossy().into_owned());
                                                d.status.clear();
                                            }
                                        }
                                        Ok(None) => {}
                                        Err(_) => {
                                            if let Some(d) = s.mods.export.as_mut() {
                                                d.status = "Could not open the file picker. Enter a path instead.".into();
                                            }
                                        }
                                    }
                                },
                            );
                        })
                        .child(text("Browse…").font(type_::LABEL).color(p.text)),
                ),
        );

    // Status + action row.
    let status_text = st.status.clone();
    content = content.child(
        row()
            .key("mod-list-actions")
            .w_full()
            .gap(8.0)
            .items_center()
            .child(
                text(status_text)
                    .font(type_::LABEL)
                    .color(p.secondary_text)
                    .grow(1.0)
                    .min_w(0.0)
                    .truncate(),
            )
            .child({
                let mut b = row()
                    .key("mod-list-copy")
                    .role("button")
                    .label("Copy")
                    .h(28.0)
                    .px(10.0)
                    .center()
                    .radius(6.0)
                    .child(text("Copy").font(type_::LABEL).color(if ready {
                        p.text
                    } else {
                        p.muted_text
                    }));
                if ready {
                    b = b
                        .fill(p.panel)
                        .border(1.0, p.border)
                        .hover_fill(p.hover)
                        .press_fill(p.press)
                        .on_press_tx(|s: &mut InstanceWin, tx: &mut rune::Tx| {
                            if let Some(d) = s.mods.export.as_mut() {
                                if let Some(t) = rendered(d) {
                                    tx.copy(t);
                                    d.status = "Copied to clipboard.".into();
                                }
                            }
                        });
                } else {
                    b = b.fill(p.panel.alpha(0.5)).border(1.0, p.border.alpha(0.5));
                }
                b
            })
            .child(action_button(
                "mod-list-save",
                "Save",
                p,
                ready,
                true,
                move |s: &mut InstanceWin| {
                    if let Some(d) = s.mods.export.as_mut() {
                        save(d);
                    }
                },
            ))
            .child(action_button(
                "mod-list-close",
                "Close",
                p,
                true,
                false,
                |s: &mut InstanceWin| {
                    s.mods.export = None;
                },
            )),
    );
    Some(content)
}
