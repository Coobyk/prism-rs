//! Small controls shared by the new-instance wizard pages.

use crate::ui::Palette;
use rune::tok::type_;
use rune::{col, el, row, text, Color, El};

/// A keyboard-accessible checkbox row in the launcher dialog style.
pub(super) fn check_row<S: 'static>(
    key: impl Into<String>,
    label: impl Into<String>,
    checked: bool,
    p: &Palette,
    on_press: impl Fn(&mut S) + 'static,
) -> El {
    let label = label.into();
    let mut mark = el()
        .size(16.0, 16.0)
        .radius(4.0)
        .border(1.0, if checked { p.accent } else { p.muted_text })
        .center();
    if checked {
        mark = mark.fill(p.accent).child(
            text("✓")
                .font(type_::LABEL)
                .color(Color::WHITE),
        );
    }
    row()
        .key(key.into())
        .role("checkbox")
        .label(label.clone())
        .checked(checked)
        .w_full()
        .h(24.0)
        .gap(8.0)
        .center_y()
        .radius(4.0)
        .hover_fill(p.hover)
        .press_fill(p.press)
        .on_press(on_press)
        .child(mark)
        .child(text(label).font(type_::BODY).color(p.text))
}

/// A keyboard-accessible radio row in the launcher dialog style.
pub(super) fn radio_row<S: 'static>(
    key: impl Into<String>,
    label: impl Into<String>,
    checked: bool,
    p: &Palette,
    on_press: impl Fn(&mut S) + 'static,
) -> El {
    let label = label.into();
    let mut control = el()
        .size(16.0, 16.0)
        .radius(8.0)
        .border(1.0, if checked { p.accent } else { p.muted_text })
        .center();
    if checked {
        control = control.child(el().size(7.0, 7.0).radius(4.0).fill(p.accent));
    }
    row()
        .key(key.into())
        .role("radio")
        .label(label.clone())
        .checked(checked)
        .w_full()
        .h(24.0)
        .gap(8.0)
        .center_y()
        .radius(4.0)
        .hover_fill(p.hover)
        .press_fill(p.press)
        .on_press(on_press)
        .child(control)
        .child(text(label).font(type_::BODY).color(p.text))
}

/// A compact selectable pill used for versions and builds.
pub(super) fn chip<S: 'static>(
    key: impl Into<String>,
    label: impl Into<String>,
    active: bool,
    enabled: bool,
    p: &Palette,
    on_press: impl Fn(&mut S) + 'static,
) -> El {
    let label = label.into();
    let mut b = row()
        .key(key.into())
        .role("button")
        .label(label.clone())
        .h(26.0)
        .px(10.0)
        .center()
        .radius(6.0)
        .child(
            text(label)
                .font(type_::LABEL)
                .color(if enabled { p.text } else { p.muted_text }),
        );
    if !enabled {
        return b.fill(p.panel.alpha(0.5)).border(1.0, p.border.alpha(0.5));
    }
    b = if active {
        b.fill(p.selection).border(1.0, p.accent)
    } else {
        b.fill(p.panel).border(1.0, p.border).hover_fill(p.hover)
    };
    b.press_fill(p.press).on_press(on_press)
}

/// A small section heading used inside wizard pages.
pub(super) fn section(label: &str, p: &Palette) -> El {
    text(label.to_owned())
        .font(type_::SECTION)
        .color(p.secondary_text)
}

/// Empty centered space, useful for preserving a two-pane page shape.
pub(super) fn empty_note(title: &str, body: &str, p: &Palette) -> El {
    col()
        .key("wizard-empty-note")
        .grow(1.0)
        .min_h(0.0)
        .center()
        .gap(6.0)
        .child(text(title.to_owned()).font(type_::TITLE).color(p.text))
        .child(
            text(body.to_owned())
                .font(type_::BODY)
                .color(p.muted_text)
                .wrap(),
        )
}

/// Strip the simple HTML/Markdown formatting remote pack descriptions carry.
pub(super) fn plain(value: &str) -> String {
    let mut text = String::new();
    let mut tag = false;
    for ch in value.chars() {
        match ch {
            '<' => {
                tag = true;
                text.push(' ');
            }
            '>' => tag = false,
            _ if !tag => text.push(ch),
            _ => {}
        }
    }
    let text = text
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&nbsp;", " ");
    let mut text = text
        .replace("**", "")
        .replace("__", "")
        .replace("~~", "")
        .replace('`', "");
    while let Some(start) = text.find('[') {
        let Some(end) = text[start..].find("](").map(|n| start + n) else {
            break;
        };
        let Some(close) = text[end + 2..].find(')').map(|n| end + 2 + n) else {
            break;
        };
        let label = text[start + 1..end].to_owned();
        text.replace_range(start..=close, &label);
    }
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Compact human-readable counter (12K, 3.4M) for pack statistics.
pub(super) fn count(value: u64) -> String {
    for (unit, suffix) in [(1_000_000_000, "B"), (1_000_000, "M"), (1_000, "K")] {
        if value >= unit {
            return format!("{:.1}{suffix}", value as f64 / unit as f64);
        }
    }
    value.to_string()
}
