//! Rune UI helpers shared by every window: theme bridge, palette, common
//! widgets and dialog scaffolding.
//!
//! Spectra uses a restrained stone-and-moss visual language: flat mineral
//! surfaces, compact blocky controls, and a small set of semantic colors. The
//! expressiveness lives in physics—springy presses, animated state changes and
//! spatial transitions—rather than decorative color.

use rune::{Color, El, MotionIntent, Spring, col, row, text};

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
    let mut kit = rune_kit::Kit::from_palette(rune_kit::PaletteSeed {
        bg: p.window,
        fg: p.text,
        accent: p.accent,
    });
    kit.radius.xs = 0.0;
    kit.radius.sm = 0.0;
    kit.radius.md = 0.0;
    kit.radius.lg = 0.0;
    kit.radius.xl = 0.0;
    kit
}

fn rgb_opt(hex: u32) -> Option<Color> {
    rune::color::hex(&format!("{:06x}", hex))
}

/// Physical interaction motion: quick into the press, then a lightly
/// under-damped release. State and fill changes use the same snappy spring so
/// controls feel like one material object instead of recoloring instantly.
pub fn tactile(e: El) -> El {
    e.press_scale(0.955)
        .press_offset(0.0, 1.5)
        .press_motion(Spring::new(0.11, 0.0), Spring::new(0.34, 0.34))
        .hover_motion(Spring::new(0.14, 0.0), Spring::new(0.24, 0.12))
        .motion(Spring::snappy(0.28, 0.04))
        .motion_intent(MotionIntent::OVERSHOOT)
}

/// Shared hover timing for every interactive surface in a window.
pub fn expressive_hover(e: El) -> El {
    e.hover_motion_within(Spring::new(0.14, 0.0), Spring::new(0.24, 0.12))
}

/// Build the palette for the current appearance. The roles are deliberately
/// mineral and low-chroma: stone surfaces, moss-green actions, and only small
/// amounts of ore-like secondary color.
pub fn palette(dark: bool, paths: &prism_core::Paths) -> Palette {
    let p = if dark {
        Palette {
            window: rune::oklch(0.175, 0.007, 150.0),
            panel: rune::oklch(0.232, 0.008, 150.0),
            base: rune::oklch(0.175, 0.007, 150.0),
            hover: rune::oklcha(0.72, 0.10, 145.0, 0.10),
            press: rune::oklcha(0.72, 0.10, 145.0, 0.18),
            selection: rune::oklch(0.300, 0.040, 145.0),
            border: rune::oklcha(0.82, 0.014, 150.0, 0.22),
            strong_border: rune::oklcha(0.84, 0.016, 150.0, 0.36),
            text: rune::oklch(0.91, 0.010, 150.0),
            secondary_text: rune::oklch(0.72, 0.014, 150.0),
            muted_text: rune::oklch(0.56, 0.012, 150.0),
            accent: rune::oklch(0.72, 0.125, 145.0),
            success: rune::oklch(0.74, 0.12, 145.0),
            success_bg: rune::oklch(0.285, 0.045, 145.0),
            danger: rune::oklch(0.68, 0.15, 25.0),
            warning: rune::oklch(0.76, 0.11, 75.0),
            surface_low: rune::oklch(0.198, 0.007, 150.0),
            surface_high: rune::oklch(0.270, 0.009, 150.0),
            surface_highest: rune::oklch(0.322, 0.010, 150.0),
            on_accent: rune::oklch(0.15, 0.025, 145.0),
            accent_container: rune::oklch(0.300, 0.040, 145.0),
            on_accent_container: rune::oklch(0.86, 0.055, 145.0),
            secondary: rune::oklch(0.70, 0.065, 215.0),
            secondary_container: rune::oklch(0.285, 0.025, 215.0),
            on_secondary_container: rune::oklch(0.83, 0.032, 215.0),
            tertiary: rune::oklch(0.70, 0.09, 45.0),
            tertiary_container: rune::oklch(0.295, 0.035, 45.0),
            on_tertiary_container: rune::oklch(0.84, 0.040, 45.0),
            outline_variant: rune::oklcha(0.82, 0.014, 150.0, 0.15),
            scrim: Color::BLACK.alpha(0.62),
            shadow: rune::oklcha(0.04, 0.005, 150.0, 0.34),
        }
    } else {
        Palette {
            window: rune::oklch(0.885, 0.008, 150.0),
            panel: rune::oklch(0.925, 0.007, 150.0),
            base: rune::oklch(0.885, 0.008, 150.0),
            hover: rune::oklcha(0.45, 0.11, 145.0, 0.10),
            press: rune::oklcha(0.45, 0.11, 145.0, 0.17),
            selection: rune::oklch(0.760, 0.050, 145.0),
            border: rune::oklcha(0.28, 0.018, 150.0, 0.26),
            strong_border: rune::oklcha(0.27, 0.018, 150.0, 0.42),
            text: rune::oklch(0.22, 0.015, 150.0),
            secondary_text: rune::oklch(0.39, 0.016, 150.0),
            muted_text: rune::oklch(0.51, 0.014, 150.0),
            accent: rune::oklch(0.46, 0.12, 145.0),
            success: rune::oklch(0.48, 0.12, 145.0),
            success_bg: rune::oklch(0.83, 0.045, 145.0),
            danger: rune::oklch(0.48, 0.15, 25.0),
            warning: rune::oklch(0.52, 0.11, 70.0),
            surface_low: rune::oklch(0.845, 0.009, 150.0),
            surface_high: rune::oklch(0.800, 0.010, 150.0),
            surface_highest: rune::oklch(0.755, 0.011, 150.0),
            on_accent: rune::oklch(0.96, 0.008, 145.0),
            accent_container: rune::oklch(0.760, 0.050, 145.0),
            on_accent_container: rune::oklch(0.22, 0.045, 145.0),
            secondary: rune::oklch(0.46, 0.065, 215.0),
            secondary_container: rune::oklch(0.78, 0.026, 215.0),
            on_secondary_container: rune::oklch(0.23, 0.032, 215.0),
            tertiary: rune::oklch(0.48, 0.09, 45.0),
            tertiary_container: rune::oklch(0.80, 0.040, 45.0),
            on_tertiary_container: rune::oklch(0.25, 0.038, 45.0),
            outline_variant: rune::oklcha(0.28, 0.018, 150.0, 0.18),
            scrim: Color::BLACK.alpha(0.38),
            shadow: rune::oklcha(0.20, 0.012, 150.0, 0.18),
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

/// Minecraft-like rectangular bevel: a bright top/left edge and dark
/// bottom/right edge. These are decorative overlays and do not affect layout.
pub fn hard_bevel(e: El) -> El {
    e.child(
        el().pin(Some(0.0), Some(0.0), Some(0.0), None)
            .h(2.0)
            .fill(Color::WHITE.alpha(0.12))
            .a11y_hidden(),
    )
    .child(
        el().pin(Some(0.0), Some(0.0), None, Some(0.0))
            .w(2.0)
            .fill(Color::WHITE.alpha(0.055))
            .a11y_hidden(),
    )
    .child(
        el().pin(Some(0.0), None, Some(0.0), Some(0.0))
            .h(2.0)
            .fill(Color::BLACK.alpha(0.22))
            .a11y_hidden(),
    )
    .child(
        el().pin(None, Some(0.0), Some(0.0), Some(0.0))
            .w(2.0)
            .fill(Color::BLACK.alpha(0.12))
            .a11y_hidden(),
    )
}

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
        .radius(0.0)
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
        .radius(0.0)
        .border(1.0, Color::BLACK.alpha(0.35))
        .shadow(2.0, 0.0, Color::BLACK.alpha(0.30))
        .child(content);
    b = hard_bevel(b);
    if enabled {
        b = tactile(
            b.fill(p.accent)
                .hover_fill(p.accent.mix(Color::WHITE, 0.08))
                .press_fill(p.accent.mix(Color::BLACK, 0.10))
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
        .radius(0.0)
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
        .radius(0.0)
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
        .radius(0.0)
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
    let fg = if enabled { p.secondary_text } else { p.muted_text.alpha(0.62) };
    let mut b = row()
        .key(key)
        .role("button")
        .label(label.clone())
        .h(34.0)
        .px(10.0)
        .center()
        .gap(7.0)
        .radius(0.0)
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
        .radius(0.0)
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
        .radius(0.0)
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
        .radius(0.0)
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
        .radius(0.0)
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
        .radius(0.0)
        .shadow(3.0, 14.0, p.shadow.alpha(0.28))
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
