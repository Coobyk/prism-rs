//! Instance window page: notes — a free-form per-instance notes editor.
//!
//! Legacy rendered the notes read-only; the `notes` key lives in
//! `instance.cfg` and is written through `Instance::save`, so this port adds
//! a multiline editor with an explicit Save (plus dirty tracking).

use crate::instance_window::InstanceWin;
use crate::state;
use crate::ui::{self, Palette};
use rune::tok::type_;
use rune::{col, el, row, text, text_input, El, TextEdit};

#[derive(Default)]
pub struct State {
    /// Instance id the editor was loaded for; `None` forces a reload.
    loaded_for: Option<String>,
    /// Whether the instance exists and `edit` holds its notes.
    has_target: bool,
    edit: TextEdit,
    dirty: bool,
    status: String,
    status_ok: bool,
}

pub fn poll(s: &mut InstanceWin) {
    if s.notes.loaded_for.as_deref() == Some(s.instance_id.as_str()) {
        return;
    }
    let notes = {
        let shared = state::lock(&s.shared);
        shared
            .instances
            .get(&s.instance_id)
            .map(|i| i.notes.clone())
    };
    match notes {
        Some(notes) => {
            s.notes.edit = TextEdit::new(notes);
            s.notes.has_target = true;
            s.notes.dirty = false;
            s.notes.status.clear();
            s.notes.status_ok = false;
        }
        None => {
            s.notes.has_target = false;
            s.notes.status = "This instance was deleted.".into();
            s.notes.status_ok = false;
        }
    }
    s.notes.loaded_for = Some(s.instance_id.clone());
}

fn save(s: &mut InstanceWin) {
    let text = s.notes.edit.text.clone();
    let mut inst = {
        let shared = state::lock(&s.shared);
        shared.instances.get(&s.instance_id).cloned()
    };
    let Some(inst) = inst.as_mut() else {
        s.notes.status = "This instance was deleted.".into();
        s.notes.status_ok = false;
        return;
    };
    inst.notes = text;
    match inst.save() {
        Ok(()) => {
            let mut shared = state::lock(&s.shared);
            if let Some(current) = shared.instances.get_mut(&s.instance_id) {
                current.notes = inst.notes.clone();
            }
            shared.touch();
            drop(shared);
            s.notes.dirty = false;
            s.notes.status = "Notes saved.".into();
            s.notes.status_ok = true;
        }
        Err(e) => {
            s.notes.status = format!("Save failed: {e}");
            s.notes.status_ok = false;
        }
    }
}

fn missing_card(s: &InstanceWin, p: &Palette) -> El {
    ui::elevated_card("notes-missing-card", p)
        .w_full()
        .max_w(520.0)
        .padding(24.0)
        .center()
        .gap(10.0)
        .child(rune::icon(&crate::icons::NOTE, 28.0).color(p.accent_secondary))
        .child(
            text(if s.notes.status.is_empty() {
                "Opening notebook…".to_string()
            } else {
                s.notes.status.clone()
            })
            .font(type_::BODY)
            .color(p.secondary_text),
        )
        .child(ui::button(
            "notes-retry",
            "Try again",
            p,
            true,
            |s: &mut InstanceWin| s.notes.loaded_for = None,
        ))
}

pub fn view(s: &InstanceWin, p: &Palette) -> El {
    let st = &s.notes;
    let page = col()
        .key("notes-page")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .fill(p.window)
        .padding(16.0);

    if !st.has_target {
        return page.center().child(missing_card(s, p));
    }

    let dirty = st.dirty;
    let save_enabled = dirty || !st.edit.text.is_empty();
    page.child(
        ui::elevated_card("notes-notebook", p)
            .key("notes-notebook")
            .grow(1.0)
            .min_h(0.0)
            .w_full()
            .radius(14.0)
            .padding(16.0)
            .gap(12.0)
            .child(
                row()
                    .key("notes-header")
                    .w_full()
                    .gap(10.0)
                    .center_y()
                    .child(
                        el().size(38.0, 38.0)
                            .radius(12.0)
                            .fill(p.accent_secondary.alpha(if p.dark { 0.2 } else { 0.13 }))
                            .border(1.0, p.accent_secondary.alpha(0.35))
                            .center()
                            .child(
                                rune::icon(&crate::icons::NOTE, 18.0).color(p.accent_secondary),
                            ),
                    )
                    .child(
                        col()
                            .key("notes-heading")
                            .grow(1.0)
                            .min_w(0.0)
                            .gap(2.0)
                            .child(
                                text("Instance notebook")
                                    .font(type_::TITLE)
                                    .color(p.text)
                                    .truncate(),
                            )
                            .child(
                                text("Keep launch reminders, server trivia, and little bits of hard-won wisdom here.")
                                    .font(type_::LABEL)
                                    .color(p.secondary_text)
                                    .truncate(),
                            ),
                    )
                    .child(ui::pill_badge(
                        if dirty { "Unsaved changes" } else { "Saved" },
                        if dirty { p.warning } else { p.success },
                        p,
                    )),
            )
            .child(
                col()
                    .key("notes-paper")
                    .grow(1.0)
                    .min_h(0.0)
                    .w_full()
                    .fill(p.base)
                    .radius(12.0)
                    .border(1.0, p.border)
                    .padding(12.0)
                    .child(
                        text_input(&st.edit, type_::BODY)
                            .key("notes-input")
                            .w_full()
                            .h_full()
                            .color(p.text)
                            .placeholder(
                                "Write something useful for future you…",
                                p.muted_text,
                            )
                            .on_edit(|s: &mut InstanceWin| {
                                s.notes.dirty = true;
                                &mut s.notes.edit
                            })
                            .on_submit(|s: &mut InstanceWin, _tx| {
                                // Plain Return inserts a newline in a notes editor.
                                s.notes.edit.insert("\n");
                            }),
                    ),
            )
            .child(
                row()
                    .key("notes-footer")
                    .w_full()
                    .gap(10.0)
                    .center_y()
                    .child(
                        text(if st.status.is_empty() {
                            "Stored in instance.cfg".to_string()
                        } else {
                            st.status.clone()
                        })
                        .key("notes-status")
                        .grow(1.0)
                        .min_w(0.0)
                        .font(type_::LABEL)
                        .color(if st.status.is_empty() {
                            p.muted_text
                        } else if st.status_ok {
                            p.success
                        } else {
                            p.danger
                        })
                        .truncate(),
                    )
                    .child(ui::spectral_button(
                        "save-notes",
                        Some(&crate::icons::CHECK),
                        "Save Notes",
                        p,
                        save_enabled,
                        |s: &mut InstanceWin| save(s),
                    )),
            ),
    )
}
