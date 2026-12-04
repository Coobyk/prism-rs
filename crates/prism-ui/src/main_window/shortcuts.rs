//! Main-window keyboard shortcuts, following PrismLauncher's upstream bindings.

use crate::main_window::{prompts, MainWin};
use crate::state::{self, Shared};
use rune::{Key, KeyEvent, Tx};

pub fn on_key(s: &mut MainWin, ev: &KeyEvent, _tx: &mut Tx) -> bool {
    // Modal text fields own Enter/Delete while a dialog is open. Ctrl-digit
    // account switching and Ctrl+N remain global, as upstream.
    match &ev.key {
        Key::Command(ch @ '0'..='9') if ev.mods.primary() && !ev.mods.alt => {
            select_account(s, ch.to_digit(10).unwrap() as usize);
            true
        }
        Key::Command('n') if ev.mods.primary() && !ev.mods.alt => {
            s.dialog = Some(crate::dialogs::Dialog::create_instance());
            true
        }
        Key::Command('r') if ev.mods.primary() && !ev.mods.alt => {
            refresh_instances(s);
            true
        }
        Key::Function(5) if !ev.mods.primary() && !ev.mods.alt => {
            refresh_instances(s);
            true
        }
        Key::Delete if s.dialog.is_none() && s.prompt.is_none() && !s.close_prompt => {
            let selected = state::lock(&s.shared).selected.clone();
            if let Some(id) = selected {
                s.prompt = Some(prompts::Prompt::delete(id));
                true
            } else {
                false
            }
        }
        Key::Enter if s.dialog.is_none() && s.prompt.is_none() && !s.close_prompt => {
            let (selected, running) = {
                let shared = state::lock(&s.shared);
                (
                    shared.selected.clone(),
                    shared
                        .selected
                        .as_deref()
                        .is_some_and(|id| shared.is_running(id)),
                )
            };
            if let Some(id) = selected.filter(|_| !running) {
                s.console_open = true;
                Shared::start_launch(&s.shared, &id);
                true
            } else {
                false
            }
        }
        _ => false,
    }
}

fn select_account(s: &mut MainWin, digit: usize) {
    let account_id = {
        let shared = state::lock(&s.shared);
        if digit == 0 {
            None
        } else {
            shared
                .accounts
                .accounts
                .get(digit - 1)
                .map(|account| account.id.clone())
        }
    };
    if digit == 0 || account_id.is_some() {
        state::lock(&s.shared).edit_accounts(|accounts| {
            accounts.active = account_id.clone();
        });
        state::lock(&s.shared).touch();
    }
}

fn refresh_instances(s: &mut MainWin) {
    let mut shared = state::lock(&s.shared);
    shared.reload_instances();
    shared.toast = Some(("Instances refreshed".into(), std::time::Instant::now()));
    shared.touch();
}
