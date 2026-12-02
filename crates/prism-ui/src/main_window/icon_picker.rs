//! Instance icon picker, ported from `legacy/dialogs.rs::IconPickerDialog`.
//! "Add Icon…" stays disabled: there is no file-picker in the Rune port yet.

use crate::main_window::MainWin;
use crate::state;
use crate::ui::{self, Palette};
use rune::tok::type_;
use rune::{col, el, row, text, El, ImageCache, ScrollSpec};
use rune_kit::Kit;

pub struct IconPicker {
    pub target: String,
    /// Letter shown on the "default" tile (first letter of the instance name).
    pub initial: String,
    pub selected: String,
    pub icons: Vec<prism_core::icons::Icon>,
    pub error: Option<String>,
}

impl IconPicker {
    pub fn new(inst: &prism_core::Instance, dir: &std::path::Path) -> IconPicker {
        let mut picker = IconPicker {
            target: inst.id.clone(),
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
        picker.reload(dir);
        picker
    }

    fn reload(&mut self, dir: &std::path::Path) {
        match prism_core::icons::scan(dir) {
            Ok(mut icons) => {
                icons.retain(|icon| icon.key != "default");
                icons.sort_by_key(|icon| {
                    let ext = icon.path.extension().and_then(|ext| ext.to_str());
                    (
                        icon.key.clone(),
                        prism_core::icons::EXTENSIONS
                            .iter()
                            .position(|candidate| Some(*candidate) == ext),
                    )
                });
                icons.dedup_by(|a, b| a.key == b.key);
                self.icons = icons;
            }
            Err(e) => self.error = Some(e.to_string()),
        }
    }
}

pub fn close(s: &mut MainWin) {
    s.icon_picker = None;
}

fn confirm(s: &mut MainWin) {
    let Some(picker) = s.icon_picker.as_ref() else { return };
    let target = picker.target.clone();
    let key = picker.selected.clone();
    let result = {
        let mut shared = state::lock(&s.shared);
        match shared.instances.get_mut(&target) {
            Some(inst) if inst.root.join("instance.cfg").is_file() => {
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
            _ => Err("Instance no longer exists".to_string()),
        }
    };
    match result {
        Ok(()) => {
            state::lock(&s.shared).reload_instances();
            s.icon_picker = None;
        }
        Err(e) => {
            if let Some(picker) = s.icon_picker.as_mut() {
                picker.error = Some(e);
            }
        }
    }
}

fn tile_image(cache: Option<&ImageCache>, path: Option<&std::path::Path>, p: &Palette) -> El {
    match (cache, path) {
        (Some(cache), Some(path)) => {
            let image = cache.file(path, 64.0, 2.0);
            el()
                .size(64.0, 64.0)
                .radius(8.0)
                .clip_soft(0.0)
                .fill(p.panel)
                .pixels(image.pixels())
        }
        _ => el().size(64.0, 64.0),
    }
}

pub fn content(picker: &IconPicker, s: &MainWin, p: &Palette, _kit: &Kit) -> El {
    let mut grid = row()
        .key("icon-grid")
        .w_full()
        .flex_wrap()
        .gap(8.0);
    let tiles = std::iter::once(("default".to_string(), None)).chain(
        picker
            .icons
            .iter()
            .map(|icon| (icon.key.clone(), Some(icon.path.clone()))),
    );
    for (key, path) in tiles {
        let selected = picker.selected == key;
        let key_press = key.clone();
        let key_open = key.clone();
        let mut tile = col()
            .key(format!("icon-{key}"))
            .w(96.0)
            .padding(8.0)
            .gap(4.0)
            .items_center()
            .radius(8.0)
            .fill(if selected { p.selection } else { p.hover })
            .on_press(move |s: &mut MainWin| {
                if let Some(picker) = s.icon_picker.as_mut() {
                    picker.selected = key_press.clone();
                }
            })
            .on_double_press(move |s: &mut MainWin| {
                if let Some(picker) = s.icon_picker.as_mut() {
                    picker.selected = key_open.clone();
                }
                confirm(s);
            });
        tile = match path {
            Some(path) => tile.child(tile_image(s.cache.as_ref(), Some(&path), p)),
            None => tile.child(
                el().size(64.0, 64.0)
                    .radius(8.0)
                    .fill(p.success_bg)
                    .center()
                    .child(
                        text(picker.initial.clone())
                            .font(rune::tok::type_::TITLE)
                            .color(p.success),
                    ),
            ),
        };
        grid = grid.child(tile.child(
            text(key).font(type_::LABEL).color(p.text).max_w(80.0).truncate(),
        ));
    }

    let mut body = col()
        .key("icon-picker")
        .gap(12.0)
        .child(text("Change Icon").font(type_::TITLE).color(p.text))
        .child(
            grid.scroll(ScrollSpec::default())
                .h(300.0)
                .w_full()
                .min_h(0.0),
        );
    if let Some(error) = &picker.error {
        body = body.child(text(error.clone()).font(type_::LABEL).color(p.danger));
    }
    body.child(
        row()
            .key("icon-picker-buttons")
            .w_full()
            .gap(8.0)
            .child(ui::button(
                "add-icon",
                "Add Icon…",
                p,
                false,
                |_: &mut MainWin| {},
            ))
            .child(
                ui::button(
                    "remove-icon",
                    "Remove Icon",
                    p,
                    picker.selected != "default",
                    |s: &mut MainWin| {
                        let dir = state::lock(&s.shared).paths.icons_dir();
                        let selected = s
                            .icon_picker
                            .as_ref()
                            .map(|p| p.selected.clone())
                            .unwrap_or_default();
                        if selected == "default" {
                            return;
                        }
                        match prism_core::icons::remove_icon(&dir, &selected) {
                            Ok(()) => {
                                if let Some(picker) = s.icon_picker.as_mut() {
                                    picker.selected = "default".into();
                                    picker.error = None;
                                    picker.reload(&dir);
                                }
                            }
                            Err(e) => {
                                if let Some(picker) = s.icon_picker.as_mut() {
                                    picker.error = Some(e.to_string());
                                }
                            }
                        }
                    },
                )
                .help("Removes the icon file from the icons folder"),
            )
            .child(rune::spacer().grow(1.0))
            .child(ui::button("cancel-icon", "Cancel", p, true, close))
            .child(ui::button("ok-icon", "OK", p, true, confirm)),
    )
}
