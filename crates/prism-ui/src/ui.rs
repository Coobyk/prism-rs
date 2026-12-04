//! Rune UI helpers shared by every window: theme bridge, palette, common
//! widgets and dialog scaffolding.
//!
//! Spectra uses a Material 3 Expressive-inspired token system: tonal surfaces,
//! pill-shaped controls, confident color roles and short springy interaction
//! motion. The vocabulary is deliberately restrained—color comes from a small
//! set of roles rather than per-widget decoration.

use rune::{Color, Curve, Easing, El, col, row, text};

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
    pub surface_low: Color,
    pub surface_high: Color,
    pub surface_highest: Color,
    pub on_accent: Color,
    pub accent_container: Color,
    pub on_accent_container: Color,
    pub secondary: Color,
    pub secondary_container: Color,
    pub on_secondary_container: Color,
    pub tertiary: Color,
    pub tertiary_container: Color,
    pub on_tertiary_container: Color,
    pub outline_variant: Color,
    pub scrim: Color,
    pub shadow: Color,
}

pub fn hex_color(s: &str) -> Option<Color> {
    rune::color::hex(s)
}

/// Derive rune-kit's menu/form tokens from Spectra's palette so overlays and
/// controls do not look like a separate UI framework.
pub fn kit(_dark: bool, p: &Palette) -> rune_kit::Kit {
    rune_kit::Kit::from_palette(rune_kit::PaletteSeed {
        bg: p.window,
        fg: p.text,
        accent: p.accent,
    })
}

fn rgb_opt(hex: u32) -> Option<Color> {
    rune::color::hex(&format!("{:06x}", hex))
}

/// Material-style interaction motion: quick into the press, elastic enough on
/// release to feel physical without calling attention to itself.
pub fn tactile(e: El) -> El {
    e.press_scale(0.975)
        .press_offset(0.0, 1.0)
        .press_motion(
            Curve::tween(0.08, Easing::EASE_OUT),
            Curve::tween(0.18, Easing::EASE_OUT),
        )
}

/// Shared hover timing for every interactive surface in a window.
pub fn expressive_hover(e: El) -> El {
    e.hover_motion_within(
        Curve::tween(0.10, Easing::EASE_OUT),
        Curve::tween(0.16, Easing::EASE_OUT),
    )
}

/// Build the palette for the current appearance. The roles follow Material 3's
/// tonal structure, tuned for Spectra instead of copied wholesale: violet is
/// the primary voice, teal is the successful/game voice, and warm pink is used
/// only as a small expressive counterpoint.
pub fn palette(dark: bool, paths: &prism_core::Paths) -> Palette {
    let p = if dark {
        Palette {
            window: rune::oklch(0.168, 0.018, 286.0),
            panel: rune::oklch(0.215, 0.020, 286.0),
            base: rune::oklch(0.168, 0.018, 286.0),
            hover: rune::oklcha(0.78, 0.11, 286.0, 0.12),
            press: rune::oklcha(0.78, 0.11, 286.0, 0.20),
            selection: rune::oklch(0.355, 0.070, 286.0),
            border: rune::oklcha(0.86, 0.025, 286.0, 0.17),
            strong_border: rune::oklcha(0.86, 0.025, 286.0, 0.28),
            text: rune::oklch(0.94, 0.012, 286.0),
            secondary_text: rune::oklch(0.76, 0.025, 286.0),
            muted_text: rune::oklch(0.61, 0.025, 286.0),
            accent: rune::oklch(0.76, 0.135, 286.0),
            success: rune::oklch(0.78, 0.13, 160.0),
            success_bg: rune::oklch(0.32, 0.055, 160.0),
            danger: rune::oklch(0.72, 0.16, 25.0),
            warning: rune::oklch(0.80, 0.13, 75.0),
            surface_low: rune::oklch(0.190, 0.019, 286.0),
            surface_high: rune::oklch(0.255, 0.023, 286.0),
            surface_highest: rune::oklch(0.305, 0.026, 286.0),
            on_accent: rune::oklch(0.22, 0.055, 286.0),
            accent_container: rune::oklch(0.355, 0.070, 286.0),
            on_accent_container: rune::oklch(0.90, 0.045, 286.0),
            secondary: rune::oklch(0.76, 0.11, 185.0),
            secondary_container: rune::oklch(0.33, 0.055, 185.0),
            on_secondary_container: rune::oklch(0.89, 0.045, 185.0),
            tertiary: rune::oklch(0.78, 0.12, 350.0),
            tertiary_container: rune::oklch(0.36, 0.060, 350.0),
            on_tertiary_container: rune::oklch(0.91, 0.040, 350.0),
            outline_variant: rune::oklcha(0.84, 0.025, 286.0, 0.13),
            scrim: Color::BLACK.alpha(0.58),
            shadow: rune::oklcha(0.05, 0.01, 286.0, 0.42),
        }
    } else {
        Palette {
            window: rune::oklch(0.958, 0.014, 286.0),
            panel: rune::oklch(0.985, 0.007, 286.0),
            base: rune::oklch(0.958, 0.014, 286.0),
            hover: rune::oklcha(0.52, 0.16, 286.0, 0.10),
            press: rune::oklcha(0.52, 0.16, 286.0, 0.16),
            selection: rune::oklch(0.885, 0.065, 286.0),
            border: rune::oklcha(0.32, 0.035, 286.0, 0.20),
            strong_border: rune::oklcha(0.32, 0.035, 286.0, 0.30),
            text: rune::oklch(0.23, 0.025, 286.0),
            secondary_text: rune::oklch(0.43, 0.035, 286.0),
            muted_text: rune::oklch(0.55, 0.030, 286.0),
            accent: rune::oklch(0.52, 0.165, 286.0),
            success: rune::oklch(0.55, 0.13, 160.0),
            success_bg: rune::oklch(0.90, 0.055, 160.0),
            danger: rune::oklch(0.53, 0.17, 25.0),
            warning: rune::oklch(0.57, 0.13, 70.0),
            surface_low: rune::oklch(0.935, 0.018, 286.0),
            surface_high: rune::oklch(0.900, 0.025, 286.0),
            surface_highest: rune::oklch(0.865, 0.032, 286.0),
            on_accent: rune::oklch(0.985, 0.005, 286.0),
            accent_container: rune::oklch(0.885, 0.065, 286.0),
            on_accent_container: rune::oklch(0.29, 0.075, 286.0),
            secondary: rune::oklch(0.53, 0.11, 185.0),
            secondary_container: rune::oklch(0.89, 0.055, 185.0),
            on_secondary_container: rune::oklch(0.27, 0.060, 185.0),
            tertiary: rune::oklch(0.55, 0.14, 350.0),
            tertiary_container: rune::oklch(0.90, 0.055, 350.0),
            on_tertiary_container: rune::oklch(0.31, 0.065, 350.0),
            outline_variant: rune::oklcha(0.32, 0.035, 286.0, 0.14),
            scrim: Color::BLACK.alpha(0.34),
            shadow: rune::oklcha(0.28, 0.04, 286.0, 0.20),
        }
    };
    let mut p = p;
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
        p.surface_low = c;
    }
    if let Some(c) = color("window") {
        p.window = c;
    }
    if let Some(c) = color("text") {
        p.text = c;
    }
    if let Some(c) = color("highlight") {
        p.selection = c.alpha(0.45);
        p.accent = c;
        p.accent_container = c.alpha(if dark { 0.42 } else { 0.24 });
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
    let fg = if enabled { p.text } else { p.muted_text.alpha(0.62) };
    let mut b = row()
        .key(key)
        .role("button")
        .label(label.clone())
        .h(34.0)
        .px(14.0)
        .center()
        .radius(17.0)
        .continuous_corners()
        .child(text(label).font(rune::tok::type_::LABEL).color(fg));
    if enabled {
        b = tactile(b.fill(p.surface_high).hover_fill(p.hover).press_fill(p.press).on_press(on_press));
    } else {
        b = b.fill(p.surface_high.alpha(0.45));
    }
    b
}

/// A filled primary button with Material's high-emphasis color role.
pub fn primary_button<S: 'static>(
    key: &'static str,
    icon: Option<&'static rune::Icon>,
    label: impl Into<String>,
    p: &Palette,
    enabled: bool,
    on_press: impl Fn(&mut S) + 'static,
) -> El {
    let label = label.into();
    let fg = if enabled { p.on_accent } else { p.muted_text };
    let mut content = row().center_y().gap(7.0);
    if let Some(icon) = icon {
        content = content.child(rune::icon(icon, 15.0).color(fg));
    }
    content = content.child(text(label.clone()).font(rune::tok::type_::LABEL).color(fg));
    let mut b = row()
        .key(key)
        .role("button")
        .label(label)
        .h(36.0)
        .px(16.0)
        .center()
        .radius(18.0)
        .continuous_corners()
        .child(content);
    if enabled {
        b = tactile(
            b.fill(p.accent)
                .hover_fill(p.accent.mix(Color::WHITE, 0.08))
                .press_fill(p.accent.mix(Color::BLACK, 0.10))
                .shadow(1.0, 5.0, p.shadow.alpha(0.16))
                .on_press(on_press),
        );
    } else {
        b = b.fill(p.surface_highest.alpha(0.55));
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
        .h(34.0)
        .px(12.0)
        .center_y()
        .radius(14.0)
        .continuous_corners()
        .child(text(label).font(rune::tok::type_::LABEL).color(if enabled { p.text } else { p.muted_text.alpha(0.62) }));
    if enabled {
        b = tactile(b.fill(Color::TRANSPARENT).hover_fill(p.hover).press_fill(p.press).on_press(on_press));
    }
    b
}

/// A full-width, left-aligned text button for the right-hand action strip
/// of the instance management pages.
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
        .h(32.0)
        .px(10.0)
        .center_y()
        .radius(13.0)
        .continuous_corners()
        .child(text(label).font(rune::tok::type_::LABEL).color(if enabled { p.text } else { p.muted_text.alpha(0.62) }).truncate());
    if enabled {
        b = tactile(b.fill(Color::TRANSPARENT).hover_fill(p.hover).press_fill(p.press).on_press(on_press));
    }
    b
}

/// `strip_button` variant whose handler also receives the frame's `Tx`.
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
        .h(32.0)
        .px(10.0)
        .center_y()
        .radius(13.0)
        .continuous_corners()
        .child(text(label).font(rune::tok::type_::LABEL).color(if enabled { p.text } else { p.muted_text.alpha(0.62) }).truncate());
    if enabled {
        b = tactile(b.fill(Color::TRANSPARENT).hover_fill(p.hover).press_fill(p.press).on_press_tx(on_press));
    }
    b
}

/// `button` with a leading Lucide icon.
pub fn icon_button<S: 'static>(
    key: &'static str,
    icon: &'static rune::Icon,
    label: impl Into<String>,
    p: &Palette,
    enabled: bool,
    on_press: impl Fn(&mut S) + 'static,
) -> El {
    let label = label.into();
    let fg = if enabled { p.text } else { p.muted_text.alpha(0.62) };
    let mut b = row()
        .key(key)
        .role("button")
        .label(label.clone())
        .h(34.0)
        .px(12.0)
        .center()
        .gap(7.0)
        .radius(17.0)
        .continuous_corners()
        .child(rune::icon(icon, 15.0).color(fg))
        .child(text(label).font(rune::tok::type_::LABEL).color(fg));
    if enabled {
        b = tactile(b.fill(Color::TRANSPARENT).hover_fill(p.hover).press_fill(p.press).on_press(on_press));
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
    let fg = if enabled { p.text } else { p.muted_text.alpha(0.62) };
    let mut b = row()
        .key(key)
        .role("button")
        .label(label.clone())
        .w_full()
        .h(36.0)
        .px(11.0)
        .center_y()
        .gap(8.0)
        .radius(15.0)
        .continuous_corners()
        .child(rune::icon(icon, 15.0).color(fg))
        .child(text(label).font(rune::tok::type_::LABEL).color(fg).truncate());
    if enabled {
        b = tactile(b.fill(Color::TRANSPARENT).hover_fill(p.hover).press_fill(p.press).on_press(on_press));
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
    let fg = if enabled { p.text } else { p.muted_text.alpha(0.62) };
    let mut b = row()
        .key(key)
        .role("button")
        .label(label.clone())
        .w_full()
        .h(32.0)
        .px(10.0)
        .center_y()
        .gap(7.0)
        .radius(13.0)
        .continuous_corners()
        .child(rune::icon(icon, 14.0).color(fg))
        .child(text(label).font(rune::tok::type_::LABEL).color(fg).truncate());
    if enabled {
        b = tactile(b.fill(Color::TRANSPARENT).hover_fill(p.hover).press_fill(p.press).on_press(on_press));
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
    let fg = if enabled { p.text } else { p.muted_text.alpha(0.62) };
    let mut b = row()
        .key(key)
        .role("button")
        .label(label.clone())
        .w_full()
        .h(32.0)
        .px(10.0)
        .center_y()
        .gap(7.0)
        .radius(13.0)
        .continuous_corners()
        .child(rune::icon(icon, 14.0).color(fg))
        .child(text(label).font(rune::tok::type_::LABEL).color(fg).truncate());
    if enabled {
        b = tactile(b.fill(Color::TRANSPARENT).hover_fill(p.hover).press_fill(p.press).on_press_tx(on_press));
    }
    b
}

/// A small tonal chip used for metadata and status labels.
pub fn chip(key: impl Into<String>, label: impl Into<String>, fill: Color, fg: Color) -> El {
    let key = key.into();
    row()
        .key(key)
        .h_fit()
        .px(8.0)
        .py(3.0)
        .radius(999.0)
        .continuous_corners()
        .fill(fill)
        .child(text(label.into()).font(rune::tok::type_::MONO_CAPTION).color(fg))
}

/// A standalone small icon for inline use.
pub fn small_icon(icon: &'static rune::Icon, size: f32, color: rune::Color) -> El {
    rune::icon(icon, size).color(color)
}

/// A horizontal separator inside an action strip.
pub fn strip_separator(p: &Palette) -> El {
    el().w_full().h(1.0).my(4.0).fill(p.outline_variant)
}

/// The right-hand action strip container of the instance management pages.
pub fn action_strip(key: &'static str, p: &Palette, top: Vec<El>, bottom: Vec<El>) -> El {
    let mut upper = col().key(format!("{key}-top")).w_full().gap(3.0);
    for action in top {
        upper = upper.child(action);
    }
    let mut lower = col().key(format!("{key}-bottom")).w_full().gap(3.0).pt(5.0);
    for action in bottom {
        lower = lower.child(action);
    }
    col()
        .key(key)
        .w(188.0)
        .h_full()
        .min_h(0.0)
        .padding(10.0)
        .fill(p.surface_low)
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
    el().w_full().h(1.0).fill(p.outline_variant)
}

/// A vertical 1pt separator.
pub fn v_separator(p: &Palette) -> El {
    el().w(1.0).h_full().fill(p.outline_variant)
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
        .border(1.0, p.outline_variant)
        .radius(28.0)
        .continuous_corners()
        .shadow(8.0, 30.0, p.shadow)
        .padding(20.0)
        .gap(10.0)
        .modal(true, dismiss)
        .child(content);
    col()
        .key("modal-backdrop")
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .center()
        .fill(p.scrim)
        .child(card)
}
