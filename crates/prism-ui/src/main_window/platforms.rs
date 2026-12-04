//! Platform browser dropdown: ATLauncher, FTB, Technic and external tools.

use crate::main_window::MainWin;
use crate::ui::{self, Palette};
use rune::El;
use rune_kit::{Kit, Menu, MenuItem};

fn item(
    label: &'static str,
    icon: &'static rune::Icon,
    open: fn(&crate::state::SharedHandle),
) -> MenuItem {
    MenuItem::new(label)
        .icon(icon)
        .on_select(move |s: &mut MainWin| {
            s.platforms_open = false;
            open(&s.shared);
        })
}

/// The Platforms dropdown trigger plus its menu surface (pushed into `layer`).
pub fn menu(s: &MainWin, p: &Palette, kit: &Kit, layer: &mut Vec<El>) -> El {
    let trigger = ui::nav_pill(
        "platforms",
        &crate::icons::PACKAGE,
        "Browse",
        s.platforms_open,
        p,
        |s: &mut MainWin| {
            s.platforms_open = !s.platforms_open;
        },
    );
    Menu::new("platforms-menu")
        .trigger(trigger)
        .open(s.platforms_open)
        .on_close(|s: &mut MainWin| s.platforms_open = false)
        .item(item(
            "ATLauncher Packs",
            &crate::icons::PACKAGE,
            crate::atlauncher_window::open,
        ))
        .item(item(
            "FTB Packs",
            &crate::icons::LAYERS,
            crate::ftb_window::open,
        ))
        .item(item(
            "Technic Packs",
            &crate::icons::PUZZLE,
            crate::technic_window::open,
        ))
        .separator()
        .item(item(
            "External Tools",
            &crate::icons::TERMINAL,
            crate::external_tools::open,
        ))
        .build(kit, layer)
}
