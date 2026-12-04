//! Help dropdown menu, ported from `legacy/help_menu.rs`. The About dialog
//! lives in `about.rs`.

use crate::main_window::MainWin;
use crate::state;
use crate::ui::{self, Palette};
use rune::El;
use rune_kit::{Kit, Menu, MenuItem};

fn open_url(url: &str) {
    let _ = std::process::Command::new("xdg-open").arg(url).spawn();
}

fn link_item(label: &'static str, url: &'static str) -> MenuItem {
    MenuItem::new(label).on_select(move |s: &mut MainWin| {
        s.help_open = false;
        open_url(url);
    })
}

/// The Help dropdown trigger plus its menu surface (pushed into `layer`).
pub fn menu(s: &MainWin, p: &Palette, kit: &Kit, layer: &mut Vec<El>) -> El {
    let locale = state::lock(&s.shared).locale;
    let trigger = ui::nav_pill(
        "help",
        &crate::icons::HELP,
        locale.text("Help"),
        s.help_open,
        p,
        |s: &mut MainWin| {
            s.help_open = !s.help_open;
        },
    );
    Menu::new("help-menu")
        .trigger(trigger)
        .open(s.help_open)
        .on_close(|s: &mut MainWin| s.help_open = false)
        .item(
            MenuItem::new(locale.text("Clear Metadata Cache…")).on_select(|s: &mut MainWin| {
                s.help_open = false;
                s.prompt = Some(crate::main_window::prompts::Prompt::clear_cache());
            }),
        )
        .separator()
        .item(link_item(
            "Report a Bug",
            "https://github.com/Coobyk/prism-rs/issues",
        ))
        .item(link_item(
            "Prism Launcher Matrix",
            "https://prismlauncher.org/matrix",
        ))
        .item(link_item(
            "Prism Launcher Discord",
            "https://prismlauncher.org/discord",
        ))
        .item(link_item(
            "Prism Launcher Reddit",
            "https://prismlauncher.org/reddit",
        ))
        .separator()
        .item(link_item(
            "Prism Launcher News",
            "https://prismlauncher.org/news/",
        ))
        .item(link_item(
            "Spectra Launcher Changelog",
            "https://github.com/Coobyk/prism-rs/commits/main/",
        ))
        .item(link_item(
            "Spectra Launcher Help",
            "https://github.com/Coobyk/prism-rs#readme",
        ))
        .item(link_item(
            "Prism Launcher Wiki",
            "https://prismlauncher.org/wiki/",
        ))
        .separator()
        .item(
            MenuItem::new(locale.text("About Spectra Launcher")).on_select(|s: &mut MainWin| {
                s.help_open = false;
                s.about_tab = Some(0);
            }),
        )
        .build(kit, layer)
}
