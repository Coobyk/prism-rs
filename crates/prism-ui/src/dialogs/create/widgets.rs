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
        mark = mark
            .fill(p.accent)
            .child(rune::icon(&crate::icons::CHECK, 11.0).color(Color::WHITE));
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
        .px(11.0)
        .center()
        .radius(999.0)
        .shadow(
            1.0,
            4.0,
            p.shadow_color.alpha(if p.dark { 0.16 } else { 0.07 }),
        )
        .child(
            text(label)
                .font(type_::LABEL)
                .color(if enabled { p.text } else { p.muted_text }),
        );
    if !enabled {
        return b.fill(p.panel.alpha(0.5)).border(1.0, p.border.alpha(0.5));
    }
    b = if active {
        b.fill(p.accent.alpha(if p.dark { 0.26 } else { 0.16 }))
            .border(1.0, p.accent.alpha(0.72))
            .hover_border(p.accent)
    } else {
        b.fill(p.surface_elevated)
            .border(1.0, p.border)
            .hover_fill(p.hover)
            .hover_border(p.accent.alpha(0.42))
    };
    b.press_fill(p.press).press_scale(0.96).on_press(on_press)
}

/// A compact selectable capsule tinted by the feature it controls.
pub(super) fn tinted_chip<S: 'static>(
    key: impl Into<String>,
    label: impl Into<String>,
    active: bool,
    tint: Color,
    p: &Palette,
    on_press: impl Fn(&mut S) + 'static,
) -> El {
    let label = label.into();
    row()
        .key(key.into())
        .role("button")
        .label(label.clone())
        .h(27.0)
        .px(11.0)
        .center()
        .radius(999.0)
        .fill(if active {
            tint.alpha(if p.dark { 0.28 } else { 0.16 })
        } else {
            p.surface_elevated.alpha(if p.dark { 0.72 } else { 0.9 })
        })
        .border(1.0, if active { tint.alpha(0.82) } else { p.border })
        .hover_fill(tint.alpha(if p.dark { 0.2 } else { 0.11 }))
        .hover_border(tint.alpha(0.58))
        .press_fill(tint.alpha(if p.dark { 0.36 } else { 0.24 }))
        .press_scale(0.95)
        .shadow(
            1.0,
            if active { 8.0 } else { 4.0 },
            if active {
                tint.alpha(if p.dark { 0.24 } else { 0.14 })
            } else {
                p.shadow_color.alpha(if p.dark { 0.14 } else { 0.06 })
            },
        )
        .on_press(on_press)
        .child(text(label).font(type_::LABEL).color(if active {
            tint.mix(p.text, if p.dark { 0.36 } else { 0.2 })
        } else {
            p.text
        }))
}

/// Rounded, colorful monogram tile used in place of remote pack artwork.
pub(super) fn pack_icon(initial: String, seed: &str, tint: Color, size: f32, p: &Palette) -> El {
    let hue_shift = seed.bytes().fold(0_u8, |acc, b| acc.wrapping_add(b)) as f32;
    let radius = (size * 0.28).clamp(8.0, 15.0);
    el().key(format!("wizard-pack-icon-{seed}"))
        .size(size, size)
        .center()
        .radius(radius)
        .clip_rounded(radius)
        .fill(tint.alpha(0.88))
        .linear_gradient(
            std::f32::consts::FRAC_PI_4,
            [
                (0.0, tint.mix(Color::WHITE, 0.2)),
                (0.56, tint),
                (1.0, p.accent.mix(tint, hue_shift / 510.0)),
            ],
        )
        .border_gradient(1.0, Color::WHITE.alpha(0.42), Color::BLACK.alpha(0.18))
        .shadow(2.0, 9.0, tint.alpha(if p.dark { 0.25 } else { 0.15 }))
        .child(
            text(initial)
                .font(type_::TITLE)
                .color(Color::WHITE.alpha(0.96)),
        )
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
