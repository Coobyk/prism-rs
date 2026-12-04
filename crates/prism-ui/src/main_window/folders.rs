//! Folders dropdown menu, mirroring upstream PrismLauncher's `foldersMenu`:
//! launcher root, logs, then the shared per-content folders (instances,
//! icons, central mods, skins, java). Entries open the folder in the system
//! file browser.

use crate::main_window::MainWin;
use crate::state;
use crate::ui::{self, Palette};
use rune::El;
use rune_kit::{Kit, Menu, MenuItem};
use std::path::PathBuf;

fn open_dir(dir: PathBuf) {
    let _ = std::process::Command::new("xdg-open").arg(dir).spawn();
}

fn item(label: String, dir: PathBuf) -> MenuItem {
    MenuItem::new(label).on_select(move |s: &mut MainWin| {
        s.folders_open = false;
        open_dir(dir.clone());
    })
}

/// The Folders dropdown trigger plus its menu surface (pushed into `layer`).
pub fn menu(s: &MainWin, p: &Palette, kit: &Kit, layer: &mut Vec<El>) -> El {
    let (locale, paths) = {
        let shared = state::lock(&s.shared);
        (shared.locale, shared.paths.clone())
    };
    let trigger = ui::nav_pill(
        "folders",
        &crate::icons::FOLDER,
        locale.text("Folders"),
        s.folders_open,
        p,
        |s: &mut MainWin| {
            s.folders_open = !s.folders_open;
        },
    );
    let root = paths.root.clone();
    Menu::new("folders-menu")
        .trigger(trigger)
        .open(s.folders_open)
        .on_close(|s: &mut MainWin| s.folders_open = false)
        .item(item(locale.text("Launcher Root").to_owned(), root.clone()))
        .item(item(
            locale.text("Logs Folder").to_owned(),
            root.join("logs"),
        ))
        .separator()
        .item(item(
            locale.text("Instance Folder").to_owned(),
            paths.instances_dir(),
        ))
        .item(item(
            locale.text("Icons Folder").to_owned(),
            paths.icons_dir(),
        ))
        .item(item(
            locale.text("Central Mods Folder").to_owned(),
            root.join("mods"),
        ))
        .item(item(
            locale.text("Skins Folder").to_owned(),
            root.join("skins"),
        ))
        .item(item(
            locale.text("Java Folder").to_owned(),
            paths.java_dir(),
        ))
        .separator()
        .item(item(
            locale.text("Widget Themes Folder").to_owned(),
            paths.themes_dir(),
        ))
        .item(item(
            locale.text("Icon Themes Folder").to_owned(),
            paths.icon_themes_dir(),
        ))
        .build(kit, layer)
}
