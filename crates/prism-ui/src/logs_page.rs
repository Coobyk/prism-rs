//! Instance log page: live console output for a running (or finished) instance.

use crate::instance_window::InstanceWin;
use crate::state;
use crate::ui::Palette;
use rune::tok::type_;
use rune::{col, text, El, ScrollSpec};

pub fn view(s: &InstanceWin, p: &Palette) -> El {
    let shared = state::lock(&s.shared);
    let lines: Vec<String> = shared
        .running
        .get(&s.instance_id)
        .map(|r| state::log_lock(&r.log).clone())
        .unwrap_or_default();
    let run_state = shared.run_state(&s.instance_id);
    let locale = shared.locale;
    drop(shared);

    let mut list = col().key("log-lines").gap(1.0).px(8.0);
    let start = lines.len().saturating_sub(2000);
    for line in &lines[start..] {
        list = list.child(text(line.clone()).font(type_::MONO_CAPTION).color(p.secondary_text));
    }
    if lines.is_empty() {
        list = list.child(
            text(match run_state {
                state::InstanceRunState::Idle => locale.text("The instance is not running").to_owned(),
                _ => locale.text("Waiting for output…").to_owned(),
            })
            .font(type_::BODY)
            .color(p.muted_text),
        );
    }

    col()
        .key("log-page")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .child(
            list.scroll(ScrollSpec::stick_bottom())
                .grow(1.0)
                .min_h(0.0)
                .w_full(),
        )
}
