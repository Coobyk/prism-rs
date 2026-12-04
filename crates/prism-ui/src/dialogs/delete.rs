//! Delete-instance confirmation. The legacy sidebar deleted immediately;
//! the port asks first since deletion is destructive (the instance is moved
//! to the `.trash` folder, and external game instances are only unlinked).

use crate::dialogs::{self, Dialog};
use crate::icons;
use crate::main_window::MainWin;
use crate::state;
use crate::ui::{self, Palette};
use rune::tok::type_;
use rune::{col, row, text, El};

pub struct DeleteInstance {
    id: String,
    name: String,
    external: bool,
    kind: &'static str,
}

#[allow(dead_code)] // Opened by the instance-window port.
impl DeleteInstance {
    pub fn new(inst: &prism_core::Instance) -> DeleteInstance {
        DeleteInstance {
            id: inst.id.clone(),
            name: inst.name.clone(),
            external: inst.is_external(),
            kind: inst.kind_label(),
        }
    }
}

pub fn view(d: &DeleteInstance, _s: &MainWin, p: &Palette) -> El {
    let (title, icon, tint) = if d.external {
        (
            "Remove Instance",
            &icons::LINK,
            ui::accent_for_tag(d.kind, p),
        )
    } else {
        ("Delete Instance", &icons::TRASH, p.danger)
    };
    let message = if d.external {
        format!(
            "Remove \"{}\" from Prism? The {} game folder is left in place.",
            d.name, d.kind
        )
    } else {
        format!(
            "Delete \"{}\"? The instance is moved to the trash folder and can be restored manually.",
            d.name
        )
    };
    let badge = if d.external {
        ui::icon_pill_badge(&icons::FOLDER, "Game files stay untouched", p.success, p)
    } else {
        ui::icon_pill_badge(
            &icons::FOLDER,
            "Files move to trash — recoverable",
            p.warning,
            p,
        )
    };
    col()
        .key("delete-dialog")
        .gap(12.0)
        .child(
            row()
                .w_full()
                .gap(10.0)
                .center_y()
                .child(dialogs::icon_chip(icon, tint, p))
                .child(
                    col().grow(1.0).min_w(0.0).child(
                        row()
                            .gap(8.0)
                            .center_y()
                            .child(dialogs::dialog_title(title, p))
                            .child(ui::pill_badge(d.kind, tint, p)),
                    ),
                ),
        )
        .child(
            ui::elevated_card("delete-card", p)
                .padding(12.0)
                .gap(10.0)
                .child(text(message).font(type_::BODY).color(p.text))
                .child(badge),
        )
        .child(
            row()
                .key("delete-buttons")
                .w_full()
                .gap(8.0)
                .justify_end()
                .child(ui::button(
                    "delete-cancel",
                    "Cancel",
                    p,
                    true,
                    dialogs::close_dialog,
                ))
                .child(if d.external {
                    ui::spectral_button(
                        "delete-confirm",
                        Some(&icons::LINK),
                        "Unlink",
                        p,
                        true,
                        confirm_delete,
                    )
                } else {
                    ui::danger_button(
                        "delete-confirm",
                        Some(&icons::TRASH),
                        "Delete",
                        p,
                        true,
                        confirm_delete,
                    )
                }),
        )
}

fn confirm_delete(s: &mut MainWin) {
    let id = {
        let Some(Dialog::DeleteInstance(d)) = s.dialog.as_ref() else {
            return;
        };
        d.id.clone()
    };
    let mut shared = state::lock(&s.shared);
    let Some(inst) = shared.instances.get(&id).cloned() else {
        drop(shared);
        s.dialog = None;
        return;
    };
    let lock = match crate::instance_lock::acquire(&shared.paths, &inst) {
        Ok(lock) => lock,
        Err(error) => {
            shared.toast = Some((
                shared
                    .locale
                    .format("Could not remove instance: {0}", &[&error.to_string()]),
                std::time::Instant::now(),
            ));
            shared.touch();
            shared.wake_all();
            drop(shared);
            s.dialog = None;
            return;
        }
    };
    let _lock = lock;
    match prism_core::InstanceList::remove(&shared.paths, &id) {
        Ok(_) => {
            if shared.selected.as_deref() == Some(id.as_str()) {
                shared.selected = None;
            }
            shared.reload_instances();
            shared.touch();
            shared.wake_all();
        }
        Err(error) => {
            shared.toast = Some((
                format!("Could not remove instance: {error}"),
                std::time::Instant::now(),
            ));
            shared.touch();
            shared.wake_all();
        }
    }
    drop(shared);
    s.dialog = None;
}
