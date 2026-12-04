//! Accounts dropdown menu, mirroring upstream PrismLauncher's `accountsMenu`:
//! a radio list of accounts (active one checked), "No default account",
//! then Manage Skins / Manage Accounts.

use crate::main_window::MainWin;
use crate::state;
use crate::ui::Palette;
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
        .and_then(|id| {
            entries
                .iter()
                .find(|(eid, _)| eid == id)
                .map(|(_, n)| n.clone())
        })
        .unwrap_or_else(|| locale.text("Accounts").to_owned());
    let monogram = label
        .chars()
        .find(|c| c.is_alphanumeric())
        .map(|c| c.to_uppercase().to_string())
        .unwrap_or_else(|| "?".to_string());
    let trigger = rune::row()
        .key("accounts")
        .role("button")
        .label(label.clone())
        .help("Choose the active player")
        .h(34.0)
        .pl(4.0)
        .pr(8.0)
        .gap(5.0)
        .center_y()
        .radius(999.0)
        .fill(if s.accounts_open {
            p.selection
        } else {
            p.surface_glass
        })
        .border(1.0, if s.accounts_open { p.accent } else { p.border })
        .hover_fill(p.hover)
        .hover_border(p.accent.alpha(0.45))
        .press_scale(0.96)
        .on_press(|s: &mut MainWin| {
            s.accounts_open = !s.accounts_open;
        })
        .child(
            rune::el()
                .size(26.0, 26.0)
                .radius(999.0)
                .center()
                .fill(p.accent.alpha(0.22))
                .border(1.0, p.accent.alpha(0.4))
                .child(
                    rune::text(monogram)
                        .font(rune::tok::type_::LABEL)
                        .color(p.text),
                ),
        )
        .child(
            rune::col()
                .gap(0.0)
                .child(
                    rune::text(label.clone())
                        .font(rune::tok::type_::LABEL)
                        .color(p.text)
                        .truncate(),
                )
                .child(
                    rune::text(if entries.is_empty() {
                        "Add account"
                    } else {
                        "Player"
                    })
                    .font(rune::tok::type_::MONO_CAPTION)
                    .color(p.muted_text),
                ),
        );
    let mut menu = Menu::new("accounts-menu")
        .trigger(trigger)
        .open(s.accounts_open)
        .on_close(|s: &mut MainWin| s.accounts_open = false);
    if entries.is_empty() {
        menu = menu.item(MenuItem::new(locale.text("No accounts added").to_owned()));
    } else {
        for (id, name) in &entries {
            let id2 = id.clone();
            let checked = active.as_deref() == Some(id.as_str());
            menu = menu.item(MenuItem::new(name.clone()).checked(checked).on_select(
                move |s: &mut MainWin| {
                    s.accounts_open = false;
                    let id3 = id2.clone();
                    state::lock(&s.shared).edit_accounts(|accounts| {
                        accounts.active = Some(id3.clone());
                    });
                    state::lock(&s.shared).touch();
                },
            ));
        }
    }
    menu = menu.separator();
    menu = menu.item(
        MenuItem::new(locale.text("No default account").to_owned()).on_select(|s: &mut MainWin| {
            s.accounts_open = false;
            state::lock(&s.shared).edit_accounts(|accounts| {
                accounts.active = None;
            });
            state::lock(&s.shared).touch();
        }),
    );
    menu = menu.separator();
    menu = menu.item(
        MenuItem::new(locale.text("Manage Skins…").to_owned()).on_select(|s: &mut MainWin| {
            s.accounts_open = false;
            crate::skins_window::open(&s.shared);
        }),
    );
    menu = menu.item(
        MenuItem::new(locale.text("Manage Accounts…").to_owned()).on_select(|s: &mut MainWin| {
            s.accounts_open = false;
            crate::accounts_window::open(&s.shared);
        }),
    );
    menu.build(kit, layer)
}
