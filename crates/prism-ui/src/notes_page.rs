//! Instance window page: notes — a free-form per-instance notes editor.
//!
//! Legacy rendered the notes read-only; the `notes` key lives in
//! `instance.cfg` and is written through `Instance::save`, so this port adds
//! a multiline editor with an explicit Save (plus dirty tracking).

use crate::instance_window::InstanceWin;
use crate::state;
use crate::ui::{self, Palette};
use rune::tok::type_;
use rune::{col, row, text, text_input, El, TextEdit};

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
        shared.instances.get(&s.instance_id).map(|i| i.notes.clone())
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

pub fn view(s: &InstanceWin, p: &Palette) -> El {
    let st = &s.notes;
    let page = col()
        .key("notes-page")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .fill(p.window)
        .child(
            col()
                .key("notes-header")
                .w_full()
                .px(16.0)
                .py(12.0)
                .gap(2.0)
                .border_sides([0.0, 0.0, 1.0, 0.0], p.border)
                .child(text("Free-form notes").font(type_::TITLE).color(p.text))
                .child(
                    text("Notes are stored in the instance configuration.")
                        .font(type_::MONO_CAPTION)
                        .color(p.muted_text),
                ),
        );

    if !st.has_target {
        return page.child(
            col()
                .key("notes-missing")
                .grow(1.0)
                .min_h(0.0)
                .center()
                .gap(8.0)
                .child(
                    text(if st.status.is_empty() {
                        "Loading…".to_string()
                    } else {
                        st.status.clone()
                    })
                    .font(type_::BODY)
                    .color(p.muted_text),
                )
                .child(ui::button(
                    "notes-retry",
                    "Retry",
                    p,
                    true,
                    |s: &mut InstanceWin| s.notes.loaded_for = None,
                )),
        );
    }

    let dirty = st.dirty;
    page.child(
        col()
            .key("notes-editor")
            .grow(1.0)
            .min_h(0.0)
            .w_full()
            .padding(16.0)
            .child(
                col()
                    .key("notes-area")
                    .grow(1.0)
                    .min_h(0.0)
                    .w_full()
                    .fill(p.panel)
                    .radius(3.0)
                    .border(1.0, p.hover)
                    .padding(10.0)
                    .child(
                        text_input(&st.edit, type_::BODY)
                            .key("notes-input")
                            .w_full()
                            .h_full()
                            .color(p.text)
                            .placeholder("No notes yet.", p.muted_text)
                            .on_edit(|s: &mut InstanceWin| {
                                s.notes.dirty = true;
                                &mut s.notes.edit
                            })
                            .on_submit(|s: &mut InstanceWin, _tx| {
                                // Plain Return inserts a newline in a notes editor.
                                s.notes.edit.insert("\n");
                            }),
                    ),
            ),
    )
    .child(
        row()
            .key("notes-footer")
            .w_full()
            .px(16.0)
            .py(12.0)
            .gap(8.0)
            .items_center()
            .border_sides([1.0, 0.0, 0.0, 0.0], p.border)
            .child(ui::button(
                "save-notes",
                if dirty { "Save notes *" } else { "Save notes" },
                p,
                true,
                |s: &mut InstanceWin| save(s),
            ))
            .child(
                text(st.status.clone())
                    .key("notes-status")
                    .grow(1.0)
                    .min_w(0.0)
                    .font(type_::LABEL)
                    .color(if st.status_ok { p.success } else { p.danger })
                    .truncate(),
            ),
    )
}
