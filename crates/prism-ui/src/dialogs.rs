//! In-window modal dialogs for the main window: create instance, import,
//! rename/group/export/copy prompts, quick play, icon picker and delete
//! confirmation. Each dialog is a small state machine owned by the window
//! state; `build` renders it into the overlay layer.
//!
//! The create-instance dialog embeds compact ATLauncher, FTB and Technic
//! browsers. The icon picker's "Add Icon" button uses Rune's `tx.open_file`,
//! which needs the `native-file-dialog` feature; without it the callback
//! reports an error in the dialog.

mod create;
mod delete;
mod icon_picker;
mod import;
mod prompt;
mod quick_play;

use crate::main_window::MainWin;
use crate::ui::{self, Palette};
use rune::tok::type_;
use rune::{row, text, text_input, Color, El, TextEdit};

pub use create::CreateInstance;
pub use delete::DeleteInstance;
pub use icon_picker::IconPicker;
pub use import::ImportPath;
pub use prompt::Prompt;
pub use quick_play::QuickPlay;

#[allow(dead_code)] // Prompt/IconPicker/DeleteInstance are opened by the instance-window port.
pub enum Dialog {
    CreateInstance(CreateInstance),
    ImportPath(ImportPath),
    Prompt(Prompt),
    QuickPlay(QuickPlay),
    IconPicker(IconPicker),
    DeleteInstance(DeleteInstance),
}

#[allow(dead_code)] // Constructors are called from window code ported separately.
impl Dialog {
    pub fn create_instance() -> Dialog {
        Dialog::CreateInstance(CreateInstance::new())
    }

    pub fn import_path() -> Dialog {
        Dialog::ImportPath(ImportPath::new())
    }

    pub fn quick_play(instance_id: String) -> Dialog {
        Dialog::QuickPlay(QuickPlay::new(instance_id))
    }

    /// Rename prompt, prefilled with the instance's current name.
    pub fn rename(instance_id: String, name: String) -> Dialog {
        Dialog::Prompt(Prompt::rename(instance_id, name))
    }

    /// Change-group prompt, prefilled with the instance's current group.
    pub fn change_group(instance_id: String, group: String) -> Dialog {
        Dialog::Prompt(Prompt::change_group(instance_id, group))
    }

    /// Export dialog with PrismLauncher-compatible defaults for `inst`.
    pub fn export_instance(inst: &prism_core::Instance) -> Dialog {
        Dialog::Prompt(Prompt::export(inst))
    }

    /// Copy/duplicate dialog for `inst`.
    pub fn copy_instance(inst: &prism_core::Instance) -> Dialog {
        Dialog::Prompt(Prompt::copy(inst))
    }

    /// Confirmation before an instance is moved to the trash (or unlinked,
    /// for Horizon instances).
    pub fn delete_instance(inst: &prism_core::Instance) -> Dialog {
        Dialog::DeleteInstance(DeleteInstance::new(inst))
    }

    /// Icon picker for `inst`; `icons_dir` is `paths.icons_dir()`.
    pub fn icon_picker(inst: &prism_core::Instance, icons_dir: &std::path::Path) -> Dialog {
        Dialog::IconPicker(IconPicker::new(inst, icons_dir))
    }
}

pub fn build(dialog: &Dialog, s: &MainWin, p: &Palette, layer: &mut Vec<El>) {
    // The create-instance wizard owns a nested icon picker. It needs a second
    // top-level overlay so clicks outside the picker do not close the wizard.
    if let Dialog::CreateInstance(d) = dialog {
        let Some((content, width)) = create::view(d, s, p) else {
            return;
        };
        layer.push(ui::modal_backdrop::<MainWin>(
            content,
            p,
            width,
            close_dialog,
        ));
        if let Some(picker) = create::nested_icon_picker(d) {
            layer.push(
                rune::col()
                    .key("wizard-icon-picker-layer")
                    .absolute(0.0, 0.0)
                    .w_full()
                    .h_full()
                    .child(ui::modal_backdrop::<MainWin>(
                        icon_picker::view(picker, s, p),
                        p,
                        560.0,
                        icon_picker::close_active,
                    )),
            );
        }
        return;
    }

    let (content, width) = match dialog {
        Dialog::CreateInstance(_) => unreachable!("create-instance dialog handled above"),
        Dialog::ImportPath(d) => (import::view(d, s, p), 440.0),
        Dialog::Prompt(d) => (prompt::view(d, s, p), prompt::width(d)),
        Dialog::QuickPlay(d) => (quick_play::view(d, s, p), 440.0),
        Dialog::IconPicker(d) => (icon_picker::view(d, s, p), 560.0),
        Dialog::DeleteInstance(d) => (delete::view(d, s, p), 400.0),
    };
    layer.push(ui::modal_backdrop::<MainWin>(
        content,
        p,
        width,
        close_dialog,
    ));
}

pub(crate) fn dialog_title(title: &str, p: &Palette) -> El {
    text(title.to_owned()).font(type_::TITLE).color(p.text)
}

pub(crate) fn close_dialog(s: &mut MainWin) {
    s.dialog = None;
}

/// A single-line text field in the dialog style. `on_edit` routes edits back
/// into the matching `TextEdit` inside `s.dialog`.
pub(crate) fn field(
    edit: &TextEdit,
    key: &'static str,
    placeholder: &str,
    p: &Palette,
    on_edit: impl for<'a> Fn(&'a mut MainWin) -> &'a mut TextEdit + 'static,
) -> El {
    text_input(edit, type_::BODY)
        .key(key)
        .single_line()
        .w_full()
        .h(30.0)
        .px(6.0)
        .border(1.0, p.border)
        .radius(8.0)
        .placeholder(placeholder, p.muted_text)
        .on_edit(on_edit)
}

/// Cancel plus a spectral primary action for confirms that deserve the launcher accent.
pub(crate) fn spectral_buttons(
    ok_label: &str,
    ok_icon: Option<&'static rune::Icon>,
    ok_enabled: bool,
    on_ok: impl Fn(&mut MainWin) + 'static,
    p: &Palette,
) -> El {
    row()
        .key("dialog-buttons")
        .w_full()
        .gap(8.0)
        .justify_end()
        .child(ui::button("dlg-cancel", "Cancel", p, true, close_dialog))
        .child(ui::spectral_button(
            "dlg-ok", ok_icon, ok_label, p, ok_enabled, on_ok,
        ))
}

/// A small rounded icon tile giving each dialog a friendly visual anchor.
pub(crate) fn icon_chip(icon: &'static rune::Icon, tint: Color, p: &Palette) -> El {
    rune::el()
        .size(34.0, 34.0)
        .radius(10.0)
        .fill(tint.alpha(if p.dark { 0.2 } else { 0.14 }))
        .border(1.0, tint.alpha(0.45))
        .center()
        .child(rune::icon(icon, 16.0).color(tint.mix(p.text, 0.15)))
}

/// A small caption label used above dialog fields.
pub(crate) fn caption(text_label: &str, p: &Palette) -> El {
    text(text_label.to_owned())
        .font(type_::LABEL)
        .color(p.secondary_text)
}
