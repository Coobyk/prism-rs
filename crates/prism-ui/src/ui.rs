//! Rune UI helpers shared by every window: theme bridge, palette, common
//! widgets and dialog scaffolding.
//!
//! The port maps PrismLauncher's theme colors onto a small palette struct
//! built on top of Rune's `tok` theme. Every window builds the palette once
//! per view pass from the shared settings; theme switching re-runs the view.

use rune::tok;
use rune::{Color, El, col, row, text};

/// Semantic colors used across the launcher UI.
#[derive(Clone, Copy)]
pub struct Palette {
    pub window: Color,
    pub panel: Color,
    pub base: Color,
    pub hover: Color,
    pub press: Color,
    pub selection: Color,
    pub border: Color,
    pub strong_border: Color,
    pub text: Color,
    pub secondary_text: Color,
    pub muted_text: Color,
    pub accent: Color,
    pub success: Color,
    pub success_bg: Color,
    pub danger: Color,
    pub warning: Color,
}

pub fn hex_color(s: &str) -> Option<Color> {
    rune::color::hex(s)
}

fn rgb(hex: u32) -> Color {
    rgb_opt(hex).unwrap_or(Color::WHITE)
}

fn rgb_opt(hex: u32) -> Option<Color> {
    rune::color::hex(&format!("{:06x}", hex))
}

/// Build the palette for the current appearance. `dark` follows the system
/// unless the theme settings override it; PrismLauncher themes loaded from
/// `themes/<name>/theme.json` override the base colors.
pub fn palette(dark: bool, paths: &prism_core::Paths) -> Palette {
    let t = tok::theme(dark);
    let mut p = Palette {
        window: t.bg,
        panel: t.card,
        base: t.bg,
        hover: t.hover,
        press: t.press,
        selection: tok::accent(0, dark).alpha(0.35),
        border: t.separator,
        strong_border: t.card_border,
        text: t.text,
        secondary_text: t.text_secondary,
        muted_text: t.text_secondary.alpha(0.7),
        accent: tok::accent(0, dark),
        success: if dark { rgb(0x4caf50) } else { rgb(0x2e7d32) },
        success_bg: t.control_off,
        danger: if dark { rgb(0xe57373) } else { rgb(0xc62828) },
        warning: if dark { rgb(0xffb74d) } else { rgb(0xef6c00) },
    };
    apply_prism_theme(&mut p, dark, paths);
    p
}

/// Overlay the configured PrismLauncher theme colors (if any) onto the palette.
fn apply_prism_theme(p: &mut Palette, dark: bool, paths: &prism_core::Paths) {
    let settings = prism_core::settings::Settings::load(&paths.global_config());
    let name = settings.get("ApplicationTheme");
    let Some(name) = name.filter(|n| !n.is_empty() && *n != "system") else {
        return;
    };
    let catalog = prism_core::themes::ThemeCatalog::load(paths);
    let theme = catalog.resolve(name, !dark);
    let colors = &theme.colors;
    let color = |key: &str| colors.get(key).and_then(|c| rgb_opt(c.0));
    if let Some(c) = color("base") {
        p.window = c;
        p.base = c;
    }
    if let Some(c) = color("alternateBase") {
        p.panel = c;
    }
    if let Some(c) = color("window") {
        p.window = c;
    }
    if let Some(c) = color("text") {
        p.text = c;
    }
    if let Some(c) = color("highlight") {
        p.selection = c.alpha(0.5);
        p.accent = c;
    }
}

/// Where the theme follows the system or is explicitly light/dark.
pub fn system_dark(paths: &prism_core::Paths, cx_dark: bool) -> bool {
    let settings = prism_core::settings::Settings::load(&paths.global_config());
    match settings.get("ApplicationTheme") {
        Some("bright") | Some("light") => false,
        Some("dark") => true,
        _ => cx_dark,
    }
}

// -- common widgets ---------------------------------------------------------

/// A text button in the launcher chrome style. `enabled` greys it out and
/// drops the handler.
pub fn button<S: 'static>(
    key: &'static str,
    label: impl Into<String>,
    p: &Palette,
    enabled: bool,
    on_press: impl Fn(&mut S) + 'static,
) -> El {
    let label = label.into();
    let mut b = row()
        .key(key)
        .role("button")
        .label(label.clone())
        .h(28.0)
        .px(10.0)
        .center()
        .radius(6.0)
        .child(text(label).font(rune::tok::type_::LABEL).color(if enabled { p.text } else { p.muted_text }));
    if enabled {
        b = b.fill(p.panel)
            .border(1.0, p.border)
            .hover_fill(p.hover)
            .press_fill(p.press)
            .on_press(on_press);
    } else {
        b = b.fill(p.panel.alpha(0.5)).border(1.0, p.border.alpha(0.5));
    }
    b
}

/// A full-width sidebar button (instance toolbar style).
pub fn sidebar_button<S: 'static>(
    key: &'static str,
    label: impl Into<String>,
    p: &Palette,
    enabled: bool,
    on_press: impl Fn(&mut S) + 'static,
) -> El {
    let label = label.into();
    let mut b = row()
        .key(key)
        .role("button")
        .label(label.clone())
        .w_full()
        .h(28.0)
        .px(8.0)
        .center_y()
        .radius(6.0)
        .child(text(label).font(rune::tok::type_::LABEL).color(if enabled { p.text } else { p.muted_text }));
    if enabled {
        b = b.fill(p.panel)
            .border(1.0, p.border)
            .hover_fill(p.hover)
            .press_fill(p.press)
            .on_press(on_press);
    } else {
        b = b.fill(p.panel.alpha(0.5)).border(1.0, p.border.alpha(0.5));
    }
    b
}

/// A full-width, left-aligned text button for the right-hand action strip
/// of the instance management pages (upstream PrismLauncher's page strip:
/// vertical text buttons, no card chrome beyond hover/press feedback).
pub fn strip_button<S: 'static>(
    key: &'static str,
    label: impl Into<String>,
    p: &Palette,
    enabled: bool,
    on_press: impl Fn(&mut S) + 'static,
) -> El {
    let label = label.into();
    let mut b = row()
        .key(key)
        .role("button")
        .label(label.clone())
        .w_full()
        .h(26.0)
        .px(8.0)
        .center_y()
        .radius(6.0)
        .child(text(label).font(rune::tok::type_::LABEL).color(if enabled { p.text } else { p.muted_text }).truncate());
    if enabled {
        b = b.fill(p.panel)
            .hover_fill(p.hover)
            .press_fill(p.press)
            .on_press(on_press);
    } else {
        b = b.fill(p.panel);
    }
    b
}

/// `strip_button` variant whose handler also receives the frame's `Tx`
/// (file dialogs, clipboard, opening folders).
pub fn strip_button_tx<S: 'static>(
    key: &'static str,
    label: impl Into<String>,
    p: &Palette,
    enabled: bool,
    on_press: impl Fn(&mut S, &mut rune::Tx) + 'static,
) -> El {
    let label = label.into();
    let mut b = row()
        .key(key)
        .role("button")
        .label(label.clone())
        .w_full()
        .h(26.0)
        .px(8.0)
        .center_y()
        .radius(6.0)
        .child(text(label).font(rune::tok::type_::LABEL).color(if enabled { p.text } else { p.muted_text }).truncate());
    if enabled {
        b = b.fill(p.panel)
            .hover_fill(p.hover)
            .press_fill(p.press)
            .on_press_tx(on_press);
    } else {
        b = b.fill(p.panel);
    }
    b
}

/// `button` with a leading Lucide icon (upstream PrismLauncher's toolbar
/// style: icon beside text).
pub fn icon_button<S: 'static>(
    key: &'static str,
    icon: &'static rune::Icon,
    label: impl Into<String>,
    p: &Palette,
    enabled: bool,
    on_press: impl Fn(&mut S) + 'static,
) -> El {
    let label = label.into();
    let fg = if enabled { p.text } else { p.muted_text };
    let mut b = row()
        .key(key)
        .role("button")
        .label(label.clone())
        .h(28.0)
        .px(10.0)
        .center()
        .gap(6.0)
        .radius(6.0)
        .child(rune::icon(icon, 14.0).color(fg))
        .child(text(label).font(rune::tok::type_::LABEL).color(fg));
    if enabled {
        b = b.fill(p.panel)
            .border(1.0, p.border)
            .hover_fill(p.hover)
            .press_fill(p.press)
            .on_press(on_press);
    } else {
        b = b.fill(p.panel.alpha(0.5)).border(1.0, p.border.alpha(0.5));
    }
    b
}

/// `sidebar_button` with a leading Lucide icon.
pub fn icon_sidebar_button<S: 'static>(
    key: &'static str,
    icon: &'static rune::Icon,
    label: impl Into<String>,
    p: &Palette,
    enabled: bool,
    on_press: impl Fn(&mut S) + 'static,
) -> El {
    let label = label.into();
    let fg = if enabled { p.text } else { p.muted_text };
    let mut b = row()
        .key(key)
        .role("button")
        .label(label.clone())
        .w_full()
        .h(28.0)
        .px(8.0)
        .center_y()
        .gap(6.0)
        .radius(6.0)
        .child(rune::icon(icon, 14.0).color(fg))
        .child(text(label).font(rune::tok::type_::LABEL).color(fg).truncate());
    if enabled {
        b = b.fill(p.panel)
            .border(1.0, p.border)
            .hover_fill(p.hover)
            .press_fill(p.press)
            .on_press(on_press);
    } else {
        b = b.fill(p.panel.alpha(0.5)).border(1.0, p.border.alpha(0.5));
    }
    b
}

/// `strip_button` with a leading Lucide icon.
pub fn icon_strip_button<S: 'static>(
    key: &'static str,
    icon: &'static rune::Icon,
    label: impl Into<String>,
    p: &Palette,
    enabled: bool,
    on_press: impl Fn(&mut S) + 'static,
) -> El {
    let label = label.into();
    let fg = if enabled { p.text } else { p.muted_text };
    let mut b = row()
        .key(key)
        .role("button")
        .label(label.clone())
        .w_full()
        .h(26.0)
        .px(8.0)
        .center_y()
        .gap(6.0)
        .radius(6.0)
        .child(rune::icon(icon, 13.0).color(fg))
        .child(text(label).font(rune::tok::type_::LABEL).color(fg).truncate());
    if enabled {
        b = b.fill(p.panel)
            .hover_fill(p.hover)
            .press_fill(p.press)
            .on_press(on_press);
    } else {
        b = b.fill(p.panel);
    }
    b
}

/// `icon_strip_button` variant whose handler also receives the frame's `Tx`.
pub fn icon_strip_button_tx<S: 'static>(
    key: &'static str,
    icon: &'static rune::Icon,
    label: impl Into<String>,
    p: &Palette,
    enabled: bool,
    on_press: impl Fn(&mut S, &mut rune::Tx) + 'static,
) -> El {
    let label = label.into();
    let fg = if enabled { p.text } else { p.muted_text };
    let mut b = row()
        .key(key)
        .role("button")
        .label(label.clone())
        .w_full()
        .h(26.0)
        .px(8.0)
        .center_y()
        .gap(6.0)
        .radius(6.0)
        .child(rune::icon(icon, 13.0).color(fg))
        .child(text(label).font(rune::tok::type_::LABEL).color(fg).truncate());
    if enabled {
        b = b.fill(p.panel)
            .hover_fill(p.hover)
            .press_fill(p.press)
            .on_press_tx(on_press);
    } else {
        b = b.fill(p.panel);
    }
    b
}

/// A standalone small icon for inline use (checkbox ticks, carets, status
/// glyphs), drawn at `size` in `color`.
pub fn small_icon(icon: &'static rune::Icon, size: f32, color: rune::Color) -> El {
    rune::icon(icon, size).color(color)
}

/// A horizontal separator inside an action strip.
pub fn strip_separator(p: &Palette) -> El {
    el().w_full().h(1.0).my(3.0).fill(p.strong_border)
}

/// The right-hand action strip container of the instance management pages:
/// a fixed-width full-height column holding `top` actions (top-aligned, in a
/// scroll region so long strips survive small windows) with `bottom` actions
/// pinned to the strip's lower end, matching upstream PrismLauncher's
/// expanding-spacer layout.
pub fn action_strip(key: &'static str, p: &Palette, top: Vec<El>, bottom: Vec<El>) -> El {
    let mut upper = col().key(format!("{key}-top")).w_full().gap(2.0);
    for action in top {
        upper = upper.child(action);
    }
    let mut lower = col().key(format!("{key}-bottom")).w_full().gap(2.0).pt(4.0);
    for action in bottom {
        lower = lower.child(action);
    }
    col()
        .key(key)
        .w(170.0)
        .h_full()
        .min_h(0.0)
        .padding(8.0)
        .fill(p.panel)
        .border_sides([0.0, 0.0, 0.0, 1.0], p.border)
        .child(
            upper
                .scroll(rune::ScrollSpec::default())
                .grow(1.0)
                .min_h(0.0)
                .w_full(),
        )
        .child(lower)
}

/// A horizontal 1pt separator.
pub fn h_separator(p: &Palette) -> El {
    el().w_full().h(1.0).fill(p.strong_border)
}

/// A vertical 1pt separator.
pub fn v_separator(p: &Palette) -> El {
    el().w(1.0).h_full().fill(p.strong_border)
}

fn el() -> El {
    rune::el()
}

/// The dimmed backdrop of an in-window modal dialog, with the dialog card
/// centered on top. `dismiss` runs on Escape or a click outside the card.
pub fn modal_backdrop<S: 'static>(
    content: El,
    p: &Palette,
    width: f32,
    dismiss: impl Fn(&mut S) + Clone + 'static,
) -> El {
    let card = col()
        .key("modal-card")
        .w(width)
        .h_fit()
        .max_h(700.0)
        .fill(p.panel)
        .border(1.0, p.strong_border)
        .radius(10.0)
        .padding(16.0)
        .gap(8.0)
        .modal(true, dismiss)
        .child(content);
    col()
        .key("modal-backdrop")
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .center()
        .fill(Color::BLACK.alpha(0.45))
        .child(card)
}
