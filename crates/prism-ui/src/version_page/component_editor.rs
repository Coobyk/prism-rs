//! Page-local component JSON editor, ported from `legacy/component_editor.rs`.
//!
//! The GPUI original opened a separate window; here it is a modal overlay
//! rendered by `version_page::view` through `overlays`.

use super::button;
use crate::instance_window::InstanceWin;
use crate::state;
use crate::ui::{self, Palette};
use prism_core::version_components::Pack;
use rune::tok::type_;
use rune::{col, row, text, text_input, El, ScrollSpec, TextEdit};

pub struct Editor {
    pub uid: Option<String>,
    pub name: TextEdit,
    pub identifier: TextEdit,
    pub text: TextEdit,
    pub original: String,
    pub ready: bool,
    pub busy: bool,
    pub confirming_close: bool,
    pub status: String,
    pub pack: Pack,
}

/// Result of a completed save, applied by `version_page::poll`.
pub struct SaveOutcome {
    pub pack: Pack,
    pub text: String,
    pub uid: String,
    pub added: bool,
}

/// Open the editor for `uid`, or in "add empty component" mode when `None`.
/// Caller (`version_page`) already checked `busy`/running guards for the
/// customize path; repeat them here like the legacy `open_component_editor`.
pub fn open(s: &mut InstanceWin, uid: Option<String>) {
    let Some(pack) = s.version.pack.clone() else {
        return;
    };
    if state::lock(&s.shared).is_running(&s.instance_id) || s.version.busy {
        return;
    }
    let adding = uid.is_none();
    let editor = Editor {
        uid,
        name: TextEdit::new(""),
        identifier: TextEdit::new(""),
        text: TextEdit::new(""),
        original: String::new(),
        ready: adding,
        busy: false,
        confirming_close: false,
        status: String::new(),
        pack,
    };
    if let Some(uid) = editor.uid.clone() {
        let pack = editor.pack.clone();
        let slot = state::task_slot::<Result<String, String>>();
        s.version.editor_load = Some(slot.clone());
        let handle = s.shared.clone();
        let blocking = state::lock(&s.shared).runtime.handle();
        let runtime = state::lock(&s.shared).runtime.clone();
        runtime.spawn(async move {
            let result = blocking
                .spawn_blocking(move || pack.patch_text(&uid).map_err(|e| e.to_string()))
                .await
                .map_err(|e| e.to_string())
                .and_then(|r| r);
            *state::slot_lock(&slot) = Some(result);
            state::wake(&handle);
        });
    }
    s.version.editor = Some(editor);
}

fn dirty(editor: &Editor) -> bool {
    editor.uid.is_some() && editor.text.text != editor.original
}

/// Close request (Cancel/Close/Escape/outside click): confirm when dirty.
pub fn request_close(s: &mut InstanceWin) {
    let Some(editor) = s.version.editor.as_mut() else {
        return;
    };
    if editor.busy || editor.confirming_close {
        return;
    }
    if dirty(editor) {
        editor.confirming_close = true;
    } else {
        s.version.editor = None;
    }
}

pub fn keep_editing(s: &mut InstanceWin) {
    if let Some(editor) = s.version.editor.as_mut() {
        editor.confirming_close = false;
    }
}

pub fn discard(s: &mut InstanceWin) {
    s.version.editor = None;
}

pub fn save(s: &mut InstanceWin) {
    let Some(editor) = s.version.editor.as_ref() else {
        return;
    };
    if editor.busy || !editor.ready {
        return;
    }
    let (uid, text, name, identifier, pack) = (
        editor.uid.clone(),
        editor.text.text.clone(),
        editor.name.text.clone(),
        editor.identifier.text.clone(),
        editor.pack.clone(),
    );
    let running_or_missing = {
        let shared = state::lock(&s.shared);
        shared.is_running(&s.instance_id) || shared.instances.get(&s.instance_id).is_none()
    };
    if running_or_missing {
        if let Some(editor) = s.version.editor.as_mut() {
            editor.status = "The instance is running or no longer exists.".into();
        }
        return;
    }
    let (paths, instance, runtime) = {
        let shared = state::lock(&s.shared);
        let Some(instance) = shared.instances.get(&s.instance_id).cloned() else {
            return;
        };
        (shared.paths.clone(), instance, shared.runtime.clone())
    };
    let saving_text = text.clone();
    let saving_uid = uid.clone().unwrap_or_else(|| identifier.clone());
    let added = uid.is_none();
    let blocking = runtime.handle();
    let slot = state::task_slot::<Result<SaveOutcome, String>>();
    s.version.editor_save = Some(slot.clone());
    if let Some(editor) = s.version.editor.as_mut() {
        editor.busy = true;
    }
    let handle = s.shared.clone();
    runtime.spawn(async move {
        let result = blocking
            .spawn_blocking(move || {
                let _lock = crate::instance_lock::acquire(&paths, &instance)?;
                match uid {
                    Some(uid) => pack.save_patch(&uid, &text),
                    None => pack.add_empty(&identifier, &name),
                }
            })
            .await
            .map_err(|e| e.to_string())
            .and_then(|r| r.map_err(|e| e.to_string()))
            .map(|pack| SaveOutcome {
                pack,
                text: saving_text,
                uid: saving_uid,
                added,
            });
        *state::slot_lock(&slot) = Some(result);
        state::wake(&handle);
    });
    state::wake(&s.shared);
}

fn field(edit: &TextEdit, key: &'static str, placeholder: &str, p: &Palette, disabled: bool) -> El {
    text_input(edit, type_::BODY)
        .key(key)
        .single_line()
        .w_full()
        .h(32.0)
        .px(8.0)
        .fill(p.base)
        .border(1.0, p.border)
        .radius(8.0)
        .placeholder(placeholder.to_owned(), p.muted_text)
        .read_only(disabled)
}

fn editor_view(editor: &Editor, p: &Palette) -> El {
    let adding = editor.uid.is_none();
    let identifier = editor.identifier.text.trim().to_owned();
    let invalid = if adding {
        if identifier.is_empty() {
            Some("Enter a unique component UID.".to_owned())
        } else if let Err(error) = prism_core::component::uid(&identifier) {
            Some(error.to_string())
        } else if editor.pack.components().any(|(uid, _)| uid == identifier) {
            Some("A component with this UID already exists.".into())
        } else {
            None
        }
    } else {
        None
    };
    let message = invalid
        .as_ref()
        .filter(|_| !identifier.is_empty())
        .unwrap_or(&editor.status)
        .clone();
    let invalid_message = invalid.is_some() || message.starts_with("Could not");
    let title = editor
        .uid
        .as_ref()
        .map(|uid| format!("Edit component — {uid}"))
        .unwrap_or_else(|| "Add empty component".into());
    let accent = ui::accent_for_tag(editor.uid.as_deref().unwrap_or("custom component"), p);

    let mut content = col()
        .key("component-editor")
        .w_full()
        .h_full()
        .gap(12.0)
        .child(
        row()
            .key("component-editor-header")
            .w_full()
            .gap(10.0)
            .center_y()
            .child(
                row()
                    .w(36.0)
                    .h(36.0)
                    .center()
                    .radius(10.0)
                    .fill(accent.alpha(if p.dark { 0.17 } else { 0.11 }))
                    .border(1.0, accent.alpha(0.32))
                    .child(rune::icon(&crate::icons::PACKAGE, 17.0).color(accent)),
            )
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(3.0)
                    .child(text(title).font(type_::TITLE).color(p.text).truncate())
                    .child(
                        text(if adding {
                            "Create a blank custom patch in this instance."
                        } else {
                            "Edit the raw component JSON patch. Invalid JSON is rejected on save."
                        })
                        .font(type_::BODY)
                        .color(p.secondary_text),
                    ),
            )
            .child(ui::icon_pill_badge(
                if adding {
                    &crate::icons::PLUS
                } else {
                    &crate::icons::PENCIL
                },
                if adding { "new patch" } else { "custom patch" },
                accent,
                p,
            )),
    );

    if adding {
        let form = ui::elevated_card("editor-identity-card", p)
            .w_full()
            .padding(12.0)
            .gap(8.0)
            .child(
                row()
                    .w_full()
                    .gap(7.0)
                    .center_y()
                    .child(rune::icon(&crate::icons::LAYERS, 14.0).color(accent))
                    .child(
                        text("Component identity")
                            .font(type_::SECTION)
                            .color(p.text),
                    ),
            )
            .child(text("Name").font(type_::LABEL).color(p.secondary_text))
            .child(
                field(
                    &editor.name,
                    "editor-name",
                    "Component name",
                    p,
                    editor.busy || !editor.ready,
                )
                .on_edit(|s: &mut InstanceWin| match s.version.editor.as_mut() {
                    Some(e) => &mut e.name,
                    None => unreachable!(),
                }),
            )
            .child(text("UID").font(type_::LABEL).color(p.secondary_text))
            .child(
                field(
                    &editor.identifier,
                    "editor-uid",
                    "Component UID (e.g. custom.example)",
                    p,
                    editor.busy || !editor.ready,
                )
                .on_edit(|s: &mut InstanceWin| match s.version.editor.as_mut() {
                    Some(e) => &mut e.identifier,
                    None => unreachable!(),
                }),
            );
        content = content.child(form).child(
            ui::elevated_card("editor-blueprint-hint", p)
                .w_full()
                .padding(12.0)
                .child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .center_y()
                        .child(rune::icon(&crate::icons::SPARKLES, 14.0).color(p.accent_secondary))
                        .child(
                            text("After adding it, select the empty component and use Edit to shape its JSON patch.")
                                .font(type_::BODY)
                                .color(p.secondary_text),
                        ),
                ),
        );
    } else {
        let editor_scroll = col()
            .key("editor-json-scroll")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .scroll(ScrollSpec::default())
            .child(
                text_input(&editor.text, type_::BODY.mono())
                    .key("editor-text")
                    .w_full()
                    .read_only(editor.busy || !editor.ready)
                    .on_edit(|s: &mut InstanceWin| match s.version.editor.as_mut() {
                        Some(e) => &mut e.text,
                        None => unreachable!(),
                    }),
            );
        content = content.child(
            ui::elevated_card("editor-json-card", p)
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .padding(8.0)
                .child(editor_scroll),
        );
    }
    if !message.is_empty() {
        content = content.child(
            row()
                .w_full()
                .gap(7.0)
                .center_y()
                .child(
                    rune::icon(
                        if invalid_message {
                            &crate::icons::WARNING
                        } else {
                            &crate::icons::CHECK
                        },
                        13.0,
                    )
                    .color(if invalid_message { p.danger } else { p.success }),
                )
                .child(text(message).font(type_::LABEL).color(if invalid_message {
                    p.danger
                } else {
                    p.secondary_text
                })),
        );
    }
    let name_empty = editor.name.text.trim().is_empty();
    let can_save = editor.ready && !editor.busy && invalid.is_none() && !(adding && name_empty);
    let mut buttons = row().w_full().gap(8.0).justify_end();
    if adding {
        buttons = buttons.child(button(
            "component-cancel",
            "Cancel",
            p,
            !editor.busy,
            |s: &mut InstanceWin| request_close(s),
        ));
    }
    buttons = buttons.child(ui::spectral_button(
        "component-save",
        Some(if adding {
            &crate::icons::PLUS
        } else {
            &crate::icons::CHECK
        }),
        if adding {
            "Add Component"
        } else {
            "Save Patch"
        },
        p,
        can_save,
        |s: &mut InstanceWin| save(s),
    ));
    if !adding {
        buttons = buttons.child(button(
            "component-close",
            "Close",
            p,
            !editor.busy,
            |s: &mut InstanceWin| request_close(s),
        ));
    }
    content.child(buttons)
}

/// Overlay elements for the editor modal: the editor backdrop, plus the
/// discard-changes confirm stacked above it when requested.
pub fn overlays(s: &InstanceWin, p: &Palette) -> Vec<El> {
    let Some(editor) = s.version.editor.as_ref() else {
        return Vec::new();
    };
    let adding = editor.uid.is_none();
    let width = if adding { 480.0 } else { 860.0 };
    let mut out = Vec::new();
    out.push(ui::modal_backdrop::<InstanceWin>(
        editor_view(editor, p),
        p,
        width,
        |s: &mut InstanceWin| request_close(s),
    ));
    if editor.confirming_close {
        let confirm = col()
            .key("component-close-confirm")
            .gap(12.0)
            .child(
                text("Discard unsaved changes?")
                    .font(type_::TITLE)
                    .color(p.text),
            )
            .child(
                text("Your changes have not been saved to the component patch.")
                    .font(type_::BODY)
                    .color(p.secondary_text),
            )
            .child(
                row()
                    .w_full()
                    .gap(8.0)
                    .justify_end()
                    .child(button(
                        "component-keep-editing",
                        "Keep editing",
                        p,
                        true,
                        |s: &mut InstanceWin| keep_editing(s),
                    ))
                    .child(ui::danger_button(
                        "component-discard",
                        Some(&crate::icons::TRASH),
                        "Discard",
                        p,
                        true,
                        |s: &mut InstanceWin| discard(s),
                    )),
            );
        out.push(ui::modal_backdrop::<InstanceWin>(
            confirm,
            p,
            410.0,
            |s: &mut InstanceWin| keep_editing(s),
        ));
    }
    out
}
