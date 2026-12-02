//! Accounts dropdown menu, mirroring upstream PrismLauncher's `accountsMenu`:
//! a radio list of accounts (active one checked), "No default account",
//! then Manage Skins / Manage Accounts.

use crate::main_window::MainWin;
use crate::state;
use crate::ui::{self, Palette};
use rune::El;
use rune_kit::{Kit, Menu, MenuItem};

/// The Accounts dropdown trigger plus its menu surface (pushed into `layer`).
pub fn menu(s: &MainWin, p: &Palette, kit: &Kit, layer: &mut Vec<El>) -> El {
    let (locale, entries, active) = {
        let shared = state::lock(&s.shared);
        let active = shared.accounts.active.clone();
        let entries: Vec<(String, String)> = shared
            .accounts
            .accounts
            .iter()
            .map(|a| (a.id.clone(), a.player_name.clone()))
            .collect();
        (shared.locale, entries, active)
    };
    let label = active
        .as_deref()
        .and_then(|id| entries.iter().find(|(eid, _)| eid == id).map(|(_, n)| n.clone()))
        .unwrap_or_else(|| locale.text("Accounts").to_owned());
    let trigger = ui::button("accounts", label, p, true, |s: &mut MainWin| {
        s.accounts_open = !s.accounts_open;
    });
    let mut menu = Menu::new("accounts-menu")
        .trigger(trigger)
        .open(s.accounts_open)
        .on_close(|s: &mut MainWin| s.accounts_open = false);
    if entries.is_empty() {
        menu = menu.item(MenuItem::new(locale.text("No accounts added").to_owned()).enabled(false));
    } else {
        for (id, name) in &entries {
            let id2 = id.clone();
            let checked = active.as_deref() == Some(id.as_str());
            let label = if checked { format!("✓ {name}") } else { format!("  {name}") };
            menu = menu.item(MenuItem::new(label).on_select(move |s: &mut MainWin| {
                s.accounts_open = false;
                let id3 = id2.clone();
                state::lock(&s.shared).edit_accounts(|accounts| {
                    accounts.active = Some(id3.clone());
                });
                state::lock(&s.shared).touch();
            }));
        }
    }
    menu = menu.separator();
    menu = menu.item(MenuItem::new(locale.text("No default account").to_owned()).on_select(|s: &mut MainWin| {
        s.accounts_open = false;
        state::lock(&s.shared).edit_accounts(|accounts| {
            accounts.active = None;
        });
        state::lock(&s.shared).touch();
    }));
    menu = menu.separator();
    menu = menu.item(MenuItem::new(locale.text("Manage Skins…").to_owned()).on_select(|s: &mut MainWin| {
        s.accounts_open = false;
        crate::skins_window::open(&s.shared);
    }));
    menu = menu.item(MenuItem::new(locale.text("Manage Accounts…").to_owned()).on_select(|s: &mut MainWin| {
        s.accounts_open = false;
        crate::accounts_window::open(&s.shared);
    }));
    menu.build(kit, layer)
}
