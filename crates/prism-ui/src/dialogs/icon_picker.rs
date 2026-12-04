//! Change-icon dialog, mirroring the legacy `IconPickerDialog`: a wrap grid
//! of the global icons plus a default letter tile, with add/remove/open
//! folder actions. Single click selects, double click confirms.

use crate::dialogs::{self, Dialog};
use crate::main_window::MainWin;
use crate::state;
use crate::ui::{self, Palette};
use prism_core::icons::{self, Icon};
use rune::tok::type_;
use rune::{col, row, text, El, FileDialogOptions, ScrollSpec};

use super::create;

#[derive(Clone, Debug, PartialEq, Eq)]
enum IconPickerTarget {
    /// Change the icon of an existing instance id.
    Instance(String),
    /// Choose the icon stored in the new-instance wizard.
    NewInstance,
}

pub struct IconPicker {
    target: IconPickerTarget,
    initial: String,
    selected: String,
    icons: Vec<Icon>,
    error: Option<String>,
}

#[allow(dead_code)] // Opened by the instance-window port.
impl IconPicker {
    pub fn new(inst: &prism_core::Instance, dir: &std::path::Path) -> IconPicker {
        let mut picker = IconPicker {
            target: IconPickerTarget::Instance(inst.id.clone()),
            initial: inst
                .name
                .chars()
                .next()
                .map(|c| c.to_uppercase().to_string())
                .unwrap_or_else(|| "?".into()),
            selected: inst.icon_key.clone(),
            icons: Vec::new(),
            error: None,
        };
        match scan_icons(dir) {
            Ok(icons) => picker.icons = icons,
            Err(e) => picker.error = Some(e.to_string()),
        }
        picker
    }

    /// Picker nested inside the create-instance wizard. Confirming it stores
    /// the key in the wizard rather than writing an existing instance.
    pub fn new_instance(initial: String, selected: String, dir: &std::path::Path) -> IconPicker {
        let mut picker = IconPicker {
            target: IconPickerTarget::NewInstance,
            initial,
            selected,
            icons: Vec::new(),
            error: None,
        };
        match scan_icons(dir) {
            Ok(icons) => picker.icons = icons,
            Err(e) => picker.error = Some(e.to_string()),
        }
        picker
    }

    fn reload(&mut self, dir: &std::path::Path) {
        match scan_icons(dir) {
            Ok(icons) => {
                self.icons = icons;
                self.error = None;
            }
            Err(e) => self.error = Some(e.to_string()),
        }
    }
}

/// Scan `dir` for usable icons: no `default` key, sorted by key then
/// extension preference, deduplicated — same ordering as legacy.
pub(crate) fn scan_icons(dir: &std::path::Path) -> std::io::Result<Vec<Icon>> {
    let mut icons = icons::scan(dir)?;
    icons.retain(|icon| icon.key != "default");
    icons.sort_by_key(|icon| {
        let ext = icon.path.extension().and_then(|ext| ext.to_str());
        (
            icon.key.clone(),
            icons::EXTENSIONS
                .iter()
                .position(|candidate| Some(*candidate) == ext),
        )
    });
    icons.dedup_by(|a, b| a.key == b.key);
    Ok(icons)
}

/// First existing file for `key` in `dir`, trying every supported extension.
pub(crate) fn icon_file(dir: &std::path::Path, key: &str) -> Option<std::path::PathBuf> {
    icons::EXTENSIONS
        .iter()
        .map(|ext| dir.join(format!("{key}.{ext}")))
        .find(|p| p.is_file())
}

/// The active picker is either the standalone dialog or the nested picker
/// stored inside the create-instance wizard.
fn active_picker_mut(s: &mut MainWin) -> Option<&mut IconPicker> {
    match s.dialog.as_mut() {
        Some(Dialog::IconPicker(picker)) => Some(picker),
        Some(Dialog::CreateInstance(d)) => create::icon_picker_mut(d),
        _ => None,
    }
}

/// Close the active picker. In the wizard this closes only the nested picker;
/// as a standalone dialog it closes the dialog itself.
pub(crate) fn close_active(s: &mut MainWin) {
    if matches!(s.dialog.as_ref(), Some(Dialog::IconPicker(_))) {
        s.dialog = None;
        return;
    }
    if let Some(Dialog::CreateInstance(d)) = s.dialog.as_mut() {
        create::close_icon_picker(d);
    }
}

pub fn view(d: &IconPicker, s: &MainWin, p: &Palette) -> El {
    let mut tiles: Vec<(String, Option<std::path::PathBuf>)> = vec![("default".to_string(), None)];
    tiles.extend(
        d.icons
            .iter()
            .map(|i| (i.key.clone(), Some(i.path.clone()))),
    );

    let mut wrap = row().key("icon-grid").w_full().flex_wrap().gap(10.0);
    for (key, path) in tiles {
        let selected = d.selected == key;
        let key_press = key.clone();
        let key_double = key.clone();
        wrap = wrap.child(
            col()
                .key(format!("icon-{key}"))
                .w(96.0)
                .padding(8.0)
                .gap(6.0)
                .items_center()
                .radius(12.0)
                .fill(if selected {
                    p.selection
                } else {
                    p.surface_elevated
                })
                .border(
                    if selected { 1.5 } else { 1.0 },
                    if selected {
                        p.accent
                    } else {
                        p.border.alpha(0.55)
                    },
                )
                .hover_fill(p.hover)
                .hover_border(p.accent.alpha(0.6))
                .press_fill(p.press)
                .press_scale(0.94)
                .shadow(
                    0.0,
                    14.0,
                    if selected {
                        p.accent.alpha(if p.dark { 0.45 } else { 0.28 })
                    } else {
                        p.shadow_color.alpha(if p.dark { 0.22 } else { 0.1 })
                    },
                )
                .role("button")
                .label(key.clone())
                .on_press(move |s: &mut MainWin| {
                    if let Some(d) = active_picker_mut(s) {
                        d.selected = key_press.clone();
                    }
                })
                .on_double_press(move |s: &mut MainWin| {
                    if let Some(d) = active_picker_mut(s) {
                        d.selected = key_double.clone();
                    }
                    confirm_icon(s);
                })
                .child(icon_tile(&key, path.as_deref(), &d.initial, s, p))
                .child(
                    text(key.clone())
                        .font(type_::MONO_CAPTION)
                        .color(if selected { p.text } else { p.secondary_text })
                        .max_w(84.0)
                        .truncate(),
                ),
        );
    }

    let mut content = col()
        .key("icon-picker")
        .gap(10.0)
        .child(
            row()
                .w_full()
                .gap(10.0)
                .center_y()
                .child(dialogs::icon_chip(
                    &crate::icons::IMAGE,
                    p.accent_tertiary,
                    p,
                ))
                .child(dialogs::dialog_title("Change Icon", p)),
        )
        .child(
            ui::elevated_card("icon-grid-card", p)
                .padding(10.0)
                .child(wrap.scroll(ScrollSpec::default()).h(280.0).w_full()),
        );
    if let Some(err) = &d.error {
        content = content.child(text(err.clone()).font(type_::LABEL).color(p.danger));
    }
    content
        .child(
            row()
                .key("icon-actions")
                .w_full()
                .gap(8.0)
                .child(add_icon_button(p))
                .child(ui::button(
                    "icon-remove",
                    "Remove Icon",
                    p,
                    d.selected != "default",
                    |s: &mut MainWin| {
                        let dir = state::lock(&s.shared).paths.icons_dir();
                        let Some(d) = active_picker_mut(s) else {
                            return;
                        };
                        if d.selected == "default" {
                            return;
                        }
                        match icons::remove_icon(&dir, &d.selected) {
                            Ok(()) => {
                                d.selected = "default".into();
                                d.reload(&dir);
                            }
                            Err(e) => d.error = Some(e.to_string()),
                        }
                    },
                ))
                .child(ui::button(
                    "icon-folder",
                    "Open Folder",
                    p,
                    true,
                    |s: &mut MainWin| {
                        let dir = state::lock(&s.shared).paths.icons_dir();
                        let _ = std::fs::create_dir_all(&dir);
                        let _ = std::process::Command::new("xdg-open").arg(dir).spawn();
                    },
                )),
        )
        .child(
            row()
                .key("icon-buttons")
                .w_full()
                .gap(8.0)
                .justify_end()
                .child(ui::button("icon-cancel", "Cancel", p, true, close_active))
                .child(ui::spectral_button(
                    "icon-ok",
                    Some(&crate::icons::CHECK),
                    "OK",
                    p,
                    true,
                    confirm_icon,
                )),
        )
}

/// "Add Icon…" needs `Tx::open_file`, so it uses `spectral_button_tx`.
fn add_icon_button(p: &Palette) -> El {
    ui::spectral_button_tx(
        "icon-add",
        Some(&crate::icons::IMAGE),
        "Add Icon…",
        p,
        true,
        |_s: &mut MainWin, tx: &mut rune::Tx| {
            let options = FileDialogOptions {
                title: "Add Icon".into(),
                ..Default::default()
            }
            .filter("Images", icons::EXTENSIONS);
            tx.open_file(options, |s: &mut MainWin, result, _tx| {
                let dir = state::lock(&s.shared).paths.icons_dir();
                let Some(d) = active_picker_mut(s) else {
                    return;
                };
                match result {
                    Ok(Some(path)) => match icons::add_icon(&dir, &path) {
                        Ok(key) => {
                            d.selected = key;
                            d.reload(&dir);
                        }
                        Err(e) => d.error = Some(e.to_string()),
                    },
                    Ok(None) => {}
                    Err(e) => d.error = Some(e.to_string()),
                }
            });
        },
    )
}

fn icon_tile(
    key: &str,
    path: Option<&std::path::Path>,
    initial: &str,
    s: &MainWin,
    p: &Palette,
) -> El {
    let size = 64.0;
    if let (Some(cache), Some(path)) = (&s.cache, path) {
        if let Ok(bytes) = std::fs::read(path) {
            let image = cache.load_scaled(bytes, size, 2.0);
            return rune::el()
                .size(size, size)
                .radius(10.0)
                .clip_soft(0.0)
                .pixels(image.pixels());
        }
    }
    // Default tile (and decode fallback): the instance's letter.
    let letter = if key == "default" {
        initial.to_string()
    } else {
        key.chars()
            .next()
            .map(|c| c.to_uppercase().to_string())
            .unwrap_or_else(|| "?".to_string())
    };
    rune::el()
        .size(size, size)
        .radius(10.0)
        .fill(p.success_bg)
        .center()
        .child(text(letter).font(type_::TITLE).color(p.success))
}

fn confirm_icon(s: &mut MainWin) {
    let Some((target, key)) =
        active_picker_mut(s).map(|picker| (picker.target.clone(), picker.selected.clone()))
    else {
        return;
    };

    if target == IconPickerTarget::NewInstance {
        if let Some(Dialog::CreateInstance(d)) = s.dialog.as_mut() {
            create::confirm_icon_picker(d, key);
        }
        return;
    }
    let IconPickerTarget::Instance(target) = target else {
        return;
    };

    let mut shared = state::lock(&s.shared);
    let result = match shared
        .instances
        .get_mut(&target)
        .filter(|inst| inst.root.join("instance.cfg").is_file())
    {
        Some(inst) => {
            let mut updated = inst.clone();
            updated.icon_key = key;
            match updated.save() {
                Ok(()) => {
                    *inst = updated;
                    Ok(())
                }
                Err(e) => Err(e.to_string()),
            }
        }
        None => Err("Instance no longer exists".to_string()),
    };
    match result {
        Ok(()) => {
            shared.touch();
            shared.wake_all();
            drop(shared);
            s.dialog = None;
        }
        Err(e) => {
            drop(shared);
            if let Some(d) = active_picker_mut(s) {
                d.error = Some(e);
            }
        }
    }
}
