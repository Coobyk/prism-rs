//! Rune UI helpers shared by every window: theme bridge, palette, common
//! widgets and dialog scaffolding.
//!
//! The port maps PrismLauncher's theme colors onto a small palette struct
//! built on top of Rune's `tok` theme. Spectra presets replace that neutral
//! base with a richer launcher identity while `Classic` keeps the original
//! behavior. Every window builds the palette once per view pass from the
//! shared settings; theme switching re-runs the view.

use crate::spectra_theme::{SpectraColors, SpectraPreset};
use rune::{col, row, text, Color, El, Transition};

/// Semantic colors used across the launcher UI.
///
/// Some entries are intentional extension points for screens migrated in later
/// waves; in a binary crate those public fields otherwise look unused.
#[allow(dead_code)]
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
    pub preset: SpectraPreset,
    pub dark: bool,
    pub surface_elevated: Color,
    pub surface_glass: Color,
    pub accent_secondary: Color,
    pub accent_tertiary: Color,
    pub glow_a: Color,
    pub glow_b: Color,
    pub glow_c: Color,
    pub gradient_top: Color,
    pub gradient_bottom: Color,
    pub shadow_color: Color,
    pub on_accent: Color,
    pub badge_java: Color,
    pub badge_fabric: Color,
    pub badge_neoforge: Color,
    pub badge_forge: Color,
    pub badge_quilt: Color,
    pub badge_horizon: Color,
    pub badge_sunrise: Color,
}

#[allow(dead_code)]
pub fn hex_color(s: &str) -> Option<Color> {
    rune::color::hex(s)
}

fn rgb(hex: u32) -> Color {
    rgb_opt(hex).unwrap_or(Color::WHITE)
}

fn rgb_opt(hex: u32) -> Option<Color> {
    rune::color::hex(&format!("#{hex:06x}"))
}

fn argb_color(value: u32) -> Option<Color> {
    let a = ((value >> 24) & 0xff) as u32;
    let r = ((value >> 16) & 0xff) as u32;
    let g = ((value >> 8) & 0xff) as u32;
    let b = (value & 0xff) as u32;
    rune::color::hex(&format!("#{r:02x}{g:02x}{b:02x}{a:02x}"))
}

fn materialize_palette(colors: SpectraColors, preset: SpectraPreset, dark: bool) -> Palette {
    Palette {
        window: colors.window,
        panel: colors.panel,
        base: colors.base,
        hover: colors.hover,
        press: colors.press,
        selection: colors.selection,
        border: colors.border,
        strong_border: colors.strong_border,
        text: colors.text,
        secondary_text: colors.secondary_text,
        muted_text: colors.muted_text,
        accent: colors.accent,
        success: colors.success,
        success_bg: colors.success_bg,
        danger: colors.danger,
        warning: colors.warning,
        preset,
        dark,
        surface_elevated: colors.surface_elevated,
        surface_glass: colors.surface_glass,
        accent_secondary: colors.accent_secondary,
        accent_tertiary: colors.accent_tertiary,
        glow_a: colors.glow_a,
        glow_b: colors.glow_b,
        glow_c: colors.glow_c,
        gradient_top: colors.gradient_top,
        gradient_bottom: colors.gradient_bottom,
        shadow_color: colors.shadow_color,
        on_accent: colors.on_accent,
        badge_java: colors.badge_java,
        badge_fabric: colors.badge_fabric,
        badge_neoforge: colors.badge_neoforge,
        badge_forge: colors.badge_forge,
        badge_quilt: colors.badge_quilt,
        badge_horizon: colors.badge_horizon,
        badge_sunrise: colors.badge_sunrise,
    }
}

/// Build the palette for the current appearance. `dark` follows the system
/// unless the theme settings override it. The selected Spectra preset supplies
/// the chromatic base; `Classic` and explicitly selected custom PrismLauncher
/// themes then overlay their `ApplicationTheme` colors.
pub fn palette(dark: bool, paths: &prism_core::Paths) -> Palette {
    let preset = SpectraPreset::load(paths);
    let mut p = materialize_palette(preset.colors(dark), preset, dark);
    if preset == SpectraPreset::Classic || custom_prism_theme_selected(paths) {
        apply_prism_theme(&mut p, dark, paths);
    }
    p
}

fn custom_prism_theme_selected(paths: &prism_core::Paths) -> bool {
    let settings = prism_core::settings::Settings::load(&paths.global_config());
    settings
        .get("ApplicationTheme")
        .is_some_and(|name| !matches!(name, "" | "system" | "dark" | "bright" | "light"))
}

fn prism_theme_color(
    colors: &std::collections::BTreeMap<String, prism_core::themes::Color>,
    keys: &[&str],
) -> Option<Color> {
    keys.iter()
        .find_map(|key| colors.get(*key))
        .and_then(|color| argb_color(color.0))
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
    let color = |keys: &[&str]| prism_theme_color(colors, keys);
    if let Some(c) = color(&["Base", "base"]) {
        p.base = c;
    }
    if let Some(c) = color(&["AlternateBase", "alternateBase", "alternate_base"]) {
        p.panel = c;
    }
    if let Some(c) = color(&["Window", "window"]) {
        p.window = c;
    }
    if let Some(c) = color(&["Button", "button"]) {
        p.panel = c;
        p.surface_elevated = c;
    }
    if let Some(c) = color(&["Text", "WindowText", "text", "windowText"]) {
        p.text = c;
    }
    if let Some(c) = color(&["ButtonText", "buttonText"]) {
        p.on_accent = c;
    }
    if let Some(c) = color(&["Highlight", "highlight"]) {
        p.selection = c.alpha(0.5);
        p.accent = c;
    }
    if let Some(c) = color(&["Link", "link"]) {
        p.accent_secondary = c;
    }
    if let Some(c) = color(&["BrightText", "brightText"]) {
        p.warning = c;
    }
    refresh_prism_derived_colors(p, dark);
}

/// Rebuild translucent and elevation tokens after a Prism theme replaces the
/// opaque roles, so custom themes don't inherit mismatched Spectra surfaces.
fn refresh_prism_derived_colors(p: &mut Palette, dark: bool) {
    p.surface_elevated = if dark {
        perceptual_lift(p.panel, 0.07)
    } else {
        p.panel.mix(Color::BLACK, 0.02)
    };
    p.surface_glass = p.panel.alpha(if dark { 0.78 } else { 0.88 });
    p.hover = p
        .surface_elevated
        .mix(p.accent, if dark { 0.16 } else { 0.10 });
    p.press = p
        .surface_elevated
        .mix(p.accent, if dark { 0.26 } else { 0.17 });
    p.border = p.text.alpha(if dark { 0.14 } else { 0.18 });
    p.strong_border = p.text.alpha(if dark { 0.28 } else { 0.32 });
    p.secondary_text = p.text.mix(p.window, 0.28).alpha(1.0);
    p.muted_text = p.text.mix(p.window, 0.48).alpha(0.78);
    p.gradient_top = p
        .window
        .mix(p.accent_secondary, if dark { 0.045 } else { 0.025 });
    p.gradient_bottom = p.window.mix(p.accent, if dark { 0.035 } else { 0.02 });
    p.shadow_color = if dark { Color::BLACK } else { rgb(0x394152) };
    if p.on_accent == Color::WHITE || p.on_accent == Color::BLACK {
        p.on_accent = if p.accent.luminance() > 0.42 {
            Color::BLACK
        } else {
            Color::WHITE
        };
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

/// Resolve a mod loader, runtime or ecosystem tag to its vibrant badge color.
/// Unknown tags are hashed deterministically around the OKLCH hue wheel so
/// lesser-known ecosystems still receive stable, pleasant spectral colors.
#[allow(dead_code)]
pub fn accent_for_tag(tag: &str, p: &Palette) -> Color {
    let normalized = tag.trim().to_ascii_lowercase();
    if normalized.contains("neoforge") || normalized.contains("neo-forge") {
        return p.badge_neoforge;
    }
    if normalized.contains("fabric") {
        return p.badge_fabric;
    }
    if normalized.contains("forge") {
        return p.badge_forge;
    }
    if normalized.contains("quilt") {
        return p.badge_quilt;
    }
    if normalized.contains("horizon") {
        return p.badge_horizon;
    }
    if normalized.contains("sunrise") {
        return p.badge_sunrise;
    }
    if normalized.contains("java") || normalized.contains("jdk") || normalized.contains("jre") {
        return p.badge_java;
    }
    let hue = (stable_hash(normalized.as_bytes()) % 360) as f32;
    rune::oklch(if p.dark { 0.72 } else { 0.58 }, 0.16, hue)
}

#[allow(dead_code)]
fn stable_hash(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf29ce484222325_u64, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x100000001b3)
    })
}

fn shadow_alpha(p: &Palette, strength: f32) -> Color {
    p.shadow_color.alpha(strength)
}

/// Lift a dark custom-theme panel in perceptual lightness without melting its
/// hue into neutral grey (linear RGB white mixes do exactly that).
fn perceptual_lift(color: Color, lift: f32) -> Color {
    let [lightness, a, b, alpha] = color.to_oklab();
    Color::from_oklab([(lightness + lift).min(0.46), a, b, alpha])
}

/// Vertical sheen colors for elevated chrome. Dark themes step between the
/// hand-tuned elevated surface and the deeper panel; light themes keep a crisp
/// bright top edge.
pub fn elevated_gradient(p: &Palette) -> (Color, Color) {
    if p.dark {
        (p.surface_elevated, p.panel)
    } else {
        (
            p.surface_elevated.mix(Color::WHITE, 0.08),
            p.surface_elevated,
        )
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
        .radius(9.0)
        .child(text(label).font(rune::tok::type_::LABEL).color(if enabled {
            p.text
        } else {
            p.muted_text
        }));
    if enabled {
        b = b
            .fill(p.surface_elevated)
            .gradient(elevated_gradient(p).0, elevated_gradient(p).1)
            .border(1.0, p.border)
            .hover_fill(p.hover)
            .hover_border(p.accent.alpha(0.55))
            .press_fill(p.press)
            .press_border(p.accent)
            .press_scale(0.96)
            .shadow(1.0, 5.0, shadow_alpha(p, if p.dark { 0.18 } else { 0.08 }))
            .on_press(on_press);
    } else {
        b = b.fill(p.panel.alpha(0.5)).border(1.0, p.border.alpha(0.5));
    }
    b
}

/// A full-width sidebar button (instance toolbar style).
#[allow(dead_code)]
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
        .radius(9.0)
        .child(text(label).font(rune::tok::type_::LABEL).color(if enabled {
            p.text
        } else {
            p.muted_text
        }));
    if enabled {
        b = b
            .fill(p.surface_elevated)
            .border(1.0, p.border)
            .hover_fill(p.hover)
            .hover_border(p.accent.alpha(0.5))
            .press_fill(p.press)
            .press_border(p.accent)
            .press_scale(0.96)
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
        .radius(8.0)
        .child(
            text(label)
                .font(rune::tok::type_::LABEL)
                .color(if enabled { p.text } else { p.muted_text })
                .truncate(),
        );
    if enabled {
        b = b
            .fill(Color::TRANSPARENT)
            .hover_fill(p.hover)
            .press_fill(p.press)
            .press_scale(0.96)
            .on_press(on_press);
    } else {
        b = b.fill(Color::TRANSPARENT);
    }
    b
}

/// `strip_button` variant whose handler also receives the frame's `Tx`
/// (file dialogs, clipboard, opening folders).
#[allow(dead_code)]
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
        .radius(8.0)
        .child(
            text(label)
                .font(rune::tok::type_::LABEL)
                .color(if enabled { p.text } else { p.muted_text })
                .truncate(),
        );
    if enabled {
        b = b
            .fill(Color::TRANSPARENT)
            .hover_fill(p.hover)
            .press_fill(p.press)
            .press_scale(0.96)
            .on_press_tx(on_press);
    } else {
        b = b.fill(Color::TRANSPARENT);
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
        .radius(9.0)
        .child(rune::icon(icon, 14.0).color(fg))
        .child(text(label).font(rune::tok::type_::LABEL).color(fg));
    if enabled {
        b = b
            .fill(p.surface_elevated)
            .border(1.0, p.border)
            .hover_fill(p.hover)
            .hover_border(p.accent.alpha(0.55))
            .press_fill(p.press)
            .press_border(p.accent)
            .press_scale(0.96)
            .shadow(1.0, 5.0, shadow_alpha(p, if p.dark { 0.18 } else { 0.08 }))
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
        .radius(8.0)
        .child(rune::icon(icon, 13.0).color(fg))
        .child(
            text(label)
                .font(rune::tok::type_::LABEL)
                .color(fg)
                .truncate(),
        );
    if enabled {
        b = b
            .fill(Color::TRANSPARENT)
            .hover_fill(p.hover)
            .press_fill(p.press)
            .press_scale(0.96)
            .on_press(on_press);
    } else {
        b = b.fill(Color::TRANSPARENT);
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
        .radius(8.0)
        .child(rune::icon(icon, 13.0).color(fg))
        .child(
            text(label)
                .font(rune::tok::type_::LABEL)
                .color(fg)
                .truncate(),
        );
    if enabled {
        b = b
            .fill(Color::TRANSPARENT)
            .hover_fill(p.hover)
            .press_fill(p.press)
            .press_scale(0.96)
            .on_press_tx(on_press);
    } else {
        b = b.fill(Color::TRANSPARENT);
    }
    b
}

/// A standalone small icon for inline use (checkbox ticks, carets, status
/// glyphs), drawn at `size` in `color`.
#[allow(dead_code)]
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
        .w(186.0)
        .h_full()
        .min_h(0.0)
        .padding(8.0)
        .fill(p.panel)
        .gradient(p.surface_elevated, p.panel)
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
        .fill(p.surface_elevated)
        .gradient(elevated_gradient(p).0, elevated_gradient(p).1)
        .border_gradient(1.0, p.accent.alpha(0.5), p.strong_border)
        .radius(14.0)
        .padding(16.0)
        .gap(8.0)
        .shadow(
            18.0,
            44.0,
            shadow_alpha(p, if p.dark { 0.45 } else { 0.22 }),
        )
        .transition(Transition::scale(0.96).combined(Transition::blur(1.5)))
        .modal(true, dismiss)
        .child(content);
    col()
        .key("modal-backdrop")
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .center()
        .fill(Color::BLACK.alpha(if p.dark { 0.52 } else { 0.38 }))
        .child(card)
}

// -- Spectra widgets --------------------------------------------------------

#[allow(dead_code)]
fn add_icon_and_label(
    mut button: El,
    icon: Option<&'static rune::Icon>,
    label: String,
    font: rune::TextStyle,
    fg: Color,
    icon_size: f32,
) -> El {
    if let Some(icon) = icon {
        button = button.child(rune::icon(icon, icon_size).color(fg));
    }
    button.child(text(label).font(font).color(fg))
}

/// Vibrant gradient primary call-to-action with an iridescent rim and glow.
#[allow(dead_code)]
pub fn spectral_button<S: 'static>(
    key: impl Into<String>,
    icon: Option<&'static rune::Icon>,
    label: impl Into<String>,
    p: &Palette,
    enabled: bool,
    on_press: impl Fn(&mut S) + 'static,
) -> El {
    let label = label.into();
    let fg = if enabled { p.on_accent } else { p.muted_text };
    let mut b = row()
        .key(key)
        .role("button")
        .label(label.clone())
        .h(32.0)
        .px(12.0)
        .center()
        .gap(6.0)
        .radius(11.0);
    b = add_icon_and_label(b, icon, label, rune::tok::type_::LABEL, fg, 15.0);
    if enabled {
        b.fill(p.accent)
            .linear_gradient(
                std::f32::consts::FRAC_PI_2,
                [
                    (0.0, p.accent_secondary),
                    (0.52, p.accent),
                    (1.0, p.accent_tertiary),
                ],
            )
            .border_gradient(1.0, Color::WHITE.alpha(0.52), p.accent_tertiary.alpha(0.72))
            .hover_border(Color::WHITE.alpha(0.78))
            .press_border(p.accent_secondary)
            .press_scale(0.95)
            .shadow(5.0, 18.0, p.accent.alpha(if p.dark { 0.34 } else { 0.22 }))
            .on_press(on_press)
    } else {
        b.fill(p.panel.alpha(0.55)).border(1.0, p.border.alpha(0.5))
    }
}

/// `spectral_button` variant whose handler also receives the frame's `Tx`.
#[allow(dead_code)]
pub fn spectral_button_tx<S: 'static>(
    key: impl Into<String>,
    icon: Option<&'static rune::Icon>,
    label: impl Into<String>,
    p: &Palette,
    enabled: bool,
    on_press: impl Fn(&mut S, &mut rune::Tx) + 'static,
) -> El {
    let label = label.into();
    let fg = if enabled { p.on_accent } else { p.muted_text };
    let mut b = row()
        .key(key)
        .role("button")
        .label(label.clone())
        .h(32.0)
        .px(14.0)
        .center()
        .gap(7.0)
        .radius(11.0);
    b = add_icon_and_label(b, icon, label, rune::tok::type_::LABEL, fg, 15.0);
    if enabled {
        b.fill(p.accent)
            .linear_gradient(
                std::f32::consts::FRAC_PI_2,
                [
                    (0.0, p.accent_secondary),
                    (0.52, p.accent),
                    (1.0, p.accent_tertiary),
                ],
            )
            .border_gradient(1.0, Color::WHITE.alpha(0.52), p.accent_tertiary.alpha(0.72))
            .hover_border(Color::WHITE.alpha(0.78))
            .press_border(p.accent_secondary)
            .press_scale(0.95)
            .shadow(5.0, 18.0, p.accent.alpha(if p.dark { 0.34 } else { 0.22 }))
            .on_press_tx(on_press)
    } else {
        b.fill(p.panel.alpha(0.55)).border(1.0, p.border.alpha(0.5))
    }
}

/// Attention-demanding destructive action button, visually distinct from the
/// primary spectral accent while sharing the same tactile behavior.
#[allow(dead_code)]
pub fn danger_button<S: 'static>(
    key: impl Into<String>,
    icon: Option<&'static rune::Icon>,
    label: impl Into<String>,
    p: &Palette,
    enabled: bool,
    on_press: impl Fn(&mut S) + 'static,
) -> El {
    let label = label.into();
    let fg = if enabled { Color::WHITE } else { p.muted_text };
    let mut b = row()
        .key(key)
        .role("button")
        .label(label.clone())
        .h(32.0)
        .px(14.0)
        .center()
        .gap(7.0)
        .radius(11.0);
    b = add_icon_and_label(b, icon, label, rune::tok::type_::LABEL, fg, 15.0);
    if enabled {
        let hot = p.danger.mix(rgb(0xff8a3d), 0.24);
        b.fill(p.danger)
            .linear_gradient(
                std::f32::consts::FRAC_PI_2,
                [
                    (0.0, hot),
                    (0.58, p.danger),
                    (1.0, p.danger.mix(Color::BLACK, 0.18)),
                ],
            )
            .border_gradient(1.0, Color::WHITE.alpha(0.45), p.danger.alpha(0.75))
            .hover_border(Color::WHITE.alpha(0.72))
            .press_scale(0.95)
            .shadow(5.0, 17.0, p.danger.alpha(if p.dark { 0.32 } else { 0.2 }))
            .on_press(on_press)
    } else {
        b.fill(p.panel.alpha(0.55)).border(1.0, p.border.alpha(0.5))
    }
}

/// Rounded capsule badge with a soft tinted fill and legible tinted text.
#[allow(dead_code)]
pub fn pill_badge(label: impl Into<String>, tint: Color, p: &Palette) -> El {
    let label = label.into();
    let fg = tint.mix(p.text, if p.dark { 0.28 } else { 0.18 });
    row()
        .h(20.0)
        .px(8.0)
        .center()
        .radius(999.0)
        .fill(tint.alpha(if p.dark { 0.16 } else { 0.12 }))
        .border(1.0, tint.alpha(if p.dark { 0.38 } else { 0.3 }))
        .child(
            text(label)
                .font(rune::tok::type_::LABEL)
                .color(fg)
                .truncate(),
        )
}

/// `pill_badge` with a leading icon.
#[allow(dead_code)]
pub fn icon_pill_badge(
    icon: &'static rune::Icon,
    label: impl Into<String>,
    tint: Color,
    p: &Palette,
) -> El {
    let label = label.into();
    let fg = tint.mix(p.text, if p.dark { 0.28 } else { 0.18 });
    row()
        .h(20.0)
        .px(8.0)
        .center()
        .gap(5.0)
        .radius(999.0)
        .fill(tint.alpha(if p.dark { 0.16 } else { 0.12 }))
        .border(1.0, tint.alpha(if p.dark { 0.38 } else { 0.3 }))
        .child(rune::icon(icon, 11.0).color(fg))
        .child(
            text(label)
                .font(rune::tok::type_::LABEL)
                .color(fg)
                .truncate(),
        )
}

/// Playful capsule navigation button with an active spectral sheen and glow.
#[allow(dead_code)]
pub fn nav_pill<S: 'static>(
    key: impl Into<String>,
    icon: &'static rune::Icon,
    label: impl Into<String>,
    active: bool,
    p: &Palette,
    on_press: impl Fn(&mut S) + 'static,
) -> El {
    let label = label.into();
    let fg = if active { p.on_accent } else { p.text };
    let mut b = row()
        .key(key)
        .role("button")
        .label(label.clone())
        .h(30.0)
        .px(8.0)
        .center()
        .gap(5.0)
        .radius(999.0)
        .child(rune::icon(icon, 13.0).color(fg))
        .child(
            text(label)
                .font(rune::tok::type_::LABEL)
                .color(fg)
                .truncate(),
        );
    if active {
        b = b
            .fill(p.accent)
            .linear_gradient(
                std::f32::consts::FRAC_PI_2,
                [
                    (0.0, p.accent_secondary),
                    (0.55, p.accent),
                    (1.0, p.accent_tertiary),
                ],
            )
            .border_gradient(1.0, Color::WHITE.alpha(0.45), p.accent_tertiary.alpha(0.7))
            .shadow(3.0, 14.0, p.accent.alpha(if p.dark { 0.3 } else { 0.18 }));
    } else {
        b = b
            .fill(Color::TRANSPARENT)
            .border(1.0, Color::TRANSPARENT)
            .hover_fill(p.hover)
            .hover_border(p.accent.alpha(0.35));
    }
    b.press_fill(p.press).press_scale(0.96).on_press(on_press)
}

/// Icon-only compact navigation pill whose accessible name stays explicit.
#[allow(dead_code)]
pub fn icon_nav_pill<S: 'static>(
    key: impl Into<String>,
    icon: &'static rune::Icon,
    accessibility_label: impl Into<String>,
    active: bool,
    p: &Palette,
    on_press: impl Fn(&mut S) + 'static,
) -> El {
    let accessibility_label = accessibility_label.into();
    let fg = if active { p.on_accent } else { p.text };
    let mut b = row()
        .key(key)
        .role("button")
        .label(accessibility_label)
        .h(30.0)
        .px(8.0)
        .center()
        .radius(999.0)
        .child(rune::icon(icon, 13.0).color(fg));
    if active {
        b = b
            .fill(p.accent)
            .linear_gradient(
                std::f32::consts::FRAC_PI_2,
                [
                    (0.0, p.accent_secondary),
                    (0.55, p.accent),
                    (1.0, p.accent_tertiary),
                ],
            )
            .border_gradient(1.0, Color::WHITE.alpha(0.45), p.accent_tertiary.alpha(0.7))
            .shadow(3.0, 14.0, p.accent.alpha(if p.dark { 0.3 } else { 0.18 }));
    } else {
        b = b
            .fill(Color::TRANSPARENT)
            .border(1.0, Color::TRANSPARENT)
            .hover_fill(p.hover)
            .hover_border(p.accent.alpha(0.35));
    }
    b.press_fill(p.press).press_scale(0.96).on_press(on_press)
}

/// Pinned, non-interactive ambient spectral refraction backdrop.
///
/// The root is explicitly `inert`, so pointer input, focus, scrolling and hover
/// pass through to the real interface below. Rune springs gradient stop colors
/// in Oklab when the caller keeps the same element keys and changes `tint`, so
/// switching instances produces a smooth atmospheric color transition.
#[allow(dead_code)]
pub fn ambient_prism_backdrop(key: impl Into<String>, p: &Palette, tint: Option<Color>) -> El {
    let clear = Color::TRANSPARENT;
    let tint = tint.unwrap_or(p.glow_c);
    col()
        .key(key)
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .inert()
        .child(
            el().key("ambient-glow-a")
                .pin(Some(-110.0), Some(-130.0), None, None)
                .size(430.0, 430.0)
                .radius(999.0)
                .fill(clear)
                .radial_gradient(
                    [0.5, 0.5],
                    215.0,
                    [
                        (0.0, p.glow_a.alpha(0.32)),
                        (0.58, p.glow_a.alpha(0.11)),
                        (1.0, clear),
                    ],
                ),
        )
        .child(
            el().key("ambient-glow-b")
                .pin(None, Some(-80.0), Some(-100.0), None)
                .size(390.0, 390.0)
                .radius(999.0)
                .fill(clear)
                .radial_gradient(
                    [0.5, 0.5],
                    195.0,
                    [
                        (0.0, p.glow_b.alpha(0.27)),
                        (0.62, p.glow_b.alpha(0.09)),
                        (1.0, clear),
                    ],
                ),
        )
        .child(
            el().key("ambient-instance-tint")
                .pin(None, None, Some(-130.0), Some(-110.0))
                .size(460.0, 460.0)
                .radius(999.0)
                .fill(clear)
                .radial_gradient(
                    [0.5, 0.5],
                    230.0,
                    [
                        (0.0, tint.alpha(0.24)),
                        (0.62, tint.alpha(0.08)),
                        (1.0, clear),
                    ],
                ),
        )
}

/// Deterministic procedural tile art for instances without a custom icon.
/// The instance/kind hash picks stable spectral hues, while the monogram and
/// geometric rings keep the tile crisp at small sizes.
#[allow(dead_code)]
pub fn procedural_instance_art(
    name: &str,
    kind: &str,
    running: bool,
    size: f32,
    p: &Palette,
) -> El {
    let seed_input = format!("{name}\n{kind}");
    let seed = stable_hash(seed_input.as_bytes());
    let hue = (seed % 360) as f32;
    let first = rune::oklch(if p.dark { 0.58 } else { 0.52 }, 0.17, hue);
    let second = rune::oklch(if p.dark { 0.68 } else { 0.62 }, 0.15, (hue + 54.0) % 360.0);
    let third = p
        .accent
        .mix(rune::oklch(0.66, 0.14, (hue + 118.0) % 360.0), 0.55);
    let monogram: String = name
        .chars()
        .filter(|c| c.is_alphanumeric())
        .take(2)
        .collect::<String>()
        .to_uppercase();
    let monogram = if monogram.is_empty() {
        "◇".to_string()
    } else {
        monogram
    };
    let radius = (size * 0.22).clamp(5.0, 14.0);
    let font_size = (size
        * if monogram.chars().count() == 1 {
            0.43
        } else {
            0.32
        })
    .max(10.0);
    let mut tile = col()
        .key(format!("procedural-art-{seed_input}"))
        .size(size, size)
        .center()
        .radius(radius)
        .clip_rounded(radius)
        .fill(first)
        .linear_gradient(
            std::f32::consts::FRAC_PI_4,
            [(0.0, second), (0.48, first), (1.0, third)],
        )
        .border_gradient(1.0, Color::WHITE.alpha(0.38), Color::BLACK.alpha(0.18))
        .child(
            el().key("art-orbit-large")
                .pin(None, Some(-size * 0.18), Some(-size * 0.15), None)
                .size(size * 0.66, size * 0.66)
                .radius(999.0)
                .border(1.5, Color::WHITE.alpha(0.18)),
        )
        .child(
            el().key("art-orbit-small")
                .pin(Some(-size * 0.12), None, None, Some(-size * 0.1))
                .size(size * 0.46, size * 0.46)
                .radius(999.0)
                .fill(Color::WHITE.alpha(0.08))
                .border(1.0, Color::WHITE.alpha(0.16)),
        )
        .child(
            text(monogram)
                .font(rune::TextStyle::new(font_size, 800.0))
                .color(Color::WHITE.alpha(0.94)),
        );
    if running {
        tile = tile.shadow(4.0, 18.0, p.success.alpha(0.38)).child(
            el().key("art-running-dot")
                .pin(None, None, Some(size * 0.1), Some(size * 0.1))
                .size((size * 0.18).max(7.0), (size * 0.18).max(7.0))
                .radius(999.0)
                .fill(p.success)
                .border(1.0, Color::WHITE.alpha(0.65))
                .shadow(0.0, 8.0, p.success.alpha(0.5)),
        );
    } else {
        tile = tile.shadow(2.0, 9.0, shadow_alpha(p, if p.dark { 0.28 } else { 0.14 }));
    }
    tile
}

/// Elevated rounded container with a subtle vertical sheen and soft shadow.
#[allow(dead_code)]
pub fn elevated_card(key: impl Into<String>, p: &Palette) -> El {
    col()
        .key(key)
        .radius(14.0)
        .fill(p.surface_elevated)
        .gradient(elevated_gradient(p).0, elevated_gradient(p).1)
        .border(1.0, p.strong_border)
        .shadow(8.0, 24.0, shadow_alpha(p, if p.dark { 0.32 } else { 0.14 }))
}

/// Lively rounded status/progress pill for preparing and running states.
#[allow(dead_code)]
pub fn spectral_progress_pill(label: impl Into<String>, accent: Color, p: &Palette) -> El {
    let label = label.into();
    row()
        .h(24.0)
        .px(10.0)
        .center()
        .gap(7.0)
        .radius(999.0)
        .fill(accent.alpha(if p.dark { 0.2 } else { 0.14 }))
        .linear_gradient(
            std::f32::consts::FRAC_PI_2,
            [
                (0.0, accent.alpha(0.16)),
                (1.0, p.accent_secondary.alpha(0.12)),
            ],
        )
        .border_gradient(1.0, accent.alpha(0.58), p.accent_secondary.alpha(0.36))
        .shadow(2.0, 10.0, accent.alpha(if p.dark { 0.2 } else { 0.1 }))
        .child(
            el().size(7.0, 7.0)
                .radius(999.0)
                .fill(accent)
                .shadow(0.0, 6.0, accent.alpha(0.45)),
        )
        .child(
            text(label)
                .font(rune::tok::type_::LABEL)
                .color(p.text)
                .truncate(),
        )
}

/// Interactive visual preset card with its four-color swatch, title, tagline
/// and active iridescent selection ring.
#[allow(dead_code)]
pub fn preset_swatch_card<S: 'static>(
    preset: SpectraPreset,
    active: bool,
    p: &Palette,
    on_press: impl Fn(&mut S) + 'static,
) -> El {
    let swatch = preset.swatch(p.dark);
    let mut strip = row()
        .key(format!("preset-strip-{}", preset.id()))
        .w_full()
        .h(42.0)
        .radius(9.0)
        .clip_rounded(9.0)
        .border(1.0, Color::WHITE.alpha(if p.dark { 0.12 } else { 0.32 }));
    for color in swatch {
        strip = strip.child(el().grow(1.0).h_full().fill(color));
    }
    let mut card = col()
        .key(format!("preset-card-{}", preset.id()))
        .role("button")
        .label(preset.label())
        .w(204.0)
        .padding(10.0)
        .gap(7.0)
        .radius(13.0)
        .fill(if active {
            p.surface_elevated
        } else {
            p.surface_glass
        })
        .child(strip)
        .child(
            text(preset.label())
                .font(rune::tok::type_::SECTION)
                .color(p.text)
                .truncate(),
        )
        .child(
            text(preset.tagline())
                .font(rune::tok::type_::LABEL)
                .color(p.secondary_text)
                .wrap(),
        );
    if active {
        card = card
            .border_gradient(1.5, p.accent, p.accent_tertiary)
            .shadow(5.0, 18.0, p.accent.alpha(if p.dark { 0.26 } else { 0.14 }));
    } else {
        card = card
            .border(1.0, p.border)
            .hover_border(p.accent.alpha(0.48))
            .hover_fill(p.hover.alpha(0.5));
    }
    card.press_scale(0.96).on_press(on_press)
}
