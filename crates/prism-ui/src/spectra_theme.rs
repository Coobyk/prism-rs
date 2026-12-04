//! Spectra visual identity presets and their persisted selection.
//!
//! A preset owns the chromatic voice of the launcher; `ui::palette` turns these
//! specifications into the semantic widget palette used by the windows.

use rune::Color;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SpectraPreset {
    PrismGlass,
    SunsetArcade,
    CozyOverworld,
    MidnightNeon,
    Classic,
}

/// Complete color specification for one preset in one brightness mode.
///
/// The field names intentionally mirror `ui::Palette` so applying a preset is a
/// straight copy rather than a second layer of theme-dependent names.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpectraColors {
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

impl SpectraPreset {
    pub const SETTING_KEY: &'static str = "SpectraTheme";
    pub const ALL: [SpectraPreset; 5] = [
        SpectraPreset::PrismGlass,
        SpectraPreset::SunsetArcade,
        SpectraPreset::CozyOverworld,
        SpectraPreset::MidnightNeon,
        SpectraPreset::Classic,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::PrismGlass => "prism-glass",
            Self::SunsetArcade => "sunset-arcade",
            Self::CozyOverworld => "cozy-overworld",
            Self::MidnightNeon => "midnight-neon",
            Self::Classic => "classic",
        }
    }

    #[allow(dead_code)]
    pub fn label(self) -> &'static str {
        match self {
            Self::PrismGlass => "Prism Glass",
            Self::SunsetArcade => "Sunset Arcade",
            Self::CozyOverworld => "Cozy Overworld",
            Self::MidnightNeon => "Midnight Neon",
            Self::Classic => "Classic Prism",
        }
    }

    #[allow(dead_code)]
    pub fn tagline(self) -> &'static str {
        match self {
            Self::PrismGlass => "Spectrum in glass",
            Self::SunsetArcade => "High-score sunset energy",
            Self::CozyOverworld => "Meadow-soft crafting comfort",
            Self::MidnightNeon => "Neon after midnight",
            Self::Classic => "Faithful PrismLauncher spirit",
        }
    }

    pub fn from_id(id: &str) -> SpectraPreset {
        Self::ALL
            .into_iter()
            .find(|preset| preset.id() == id)
            .unwrap_or(Self::PrismGlass)
    }

    #[allow(dead_code)]
    pub fn next(self) -> SpectraPreset {
        let index = Self::ALL
            .iter()
            .position(|preset| *preset == self)
            .unwrap_or(0);
        Self::ALL[(index + 1) % Self::ALL.len()]
    }

    pub fn load(paths: &prism_core::Paths) -> SpectraPreset {
        let settings = prism_core::settings::Settings::load(&paths.global_config());
        settings
            .get(Self::SETTING_KEY)
            .map(Self::from_id)
            .unwrap_or_default()
    }

    #[allow(dead_code)]
    pub fn save(self, paths: &prism_core::Paths) -> Result<(), String> {
        let mut settings = prism_core::settings::Settings::load(&paths.global_config());
        settings.set(Self::SETTING_KEY, self.id());
        settings
            .save(&paths.global_config())
            .map_err(|error| error.to_string())
    }

    #[allow(dead_code)]
    pub fn swatch(self, dark: bool) -> [Color; 4] {
        let colors = self.colors(dark);
        [
            colors.window,
            colors.accent,
            colors.accent_secondary,
            colors.accent_tertiary,
        ]
    }

    /// Generate the cohesive dark or light color specification for this preset.
    pub fn colors(self, dark: bool) -> SpectraColors {
        match self {
            Self::PrismGlass if dark => spectral_colors(
                dark,
                hex(0x080b18),
                hex(0x10162d),
                hex(0x0b1022),
                hex(0x161f3d),
                hex(0xf0f7ff),
                hex(0xa9b8da),
                hex(0x68799d),
                hex(0x22d3ee),
                hex(0x8b5cf6),
                hex(0xec4899),
            ),
            Self::PrismGlass => spectral_colors(
                dark,
                hex(0xf2f6ff),
                hex(0xffffff),
                hex(0xe8eefb),
                hex(0xffffff),
                hex(0x121a2e),
                hex(0x465678),
                hex(0x71809f),
                hex(0x0891b2),
                hex(0x7c3aed),
                hex(0xdb2777),
            ),
            Self::SunsetArcade if dark => spectral_colors(
                dark,
                hex(0x1b1022),
                hex(0x2b1932),
                hex(0x211326),
                hex(0x362041),
                hex(0xfff5ee),
                hex(0xd8aec2),
                hex(0x91708a),
                hex(0xfb923c),
                hex(0xfb7185),
                hex(0xfbbf24),
            ),
            Self::SunsetArcade => spectral_colors(
                dark,
                hex(0xfff6ec),
                hex(0xfffdf9),
                hex(0xffeadc),
                hex(0xffffff),
                hex(0x321827),
                hex(0x765065),
                hex(0x9a7689),
                hex(0xea580c),
                hex(0xe11d48),
                hex(0xd97706),
            ),
            Self::CozyOverworld if dark => spectral_colors(
                dark,
                hex(0x0e1915),
                hex(0x182c24),
                hex(0x12211b),
                hex(0x20392f),
                hex(0xf0fff6),
                hex(0xaecdbc),
                hex(0x6f897c),
                hex(0x34d399),
                hex(0x38bdf8),
                hex(0xfacc15),
            ),
            Self::CozyOverworld => spectral_colors(
                dark,
                hex(0xf7f3e7),
                hex(0xfffdf4),
                hex(0xeaf0df),
                hex(0xffffff),
                hex(0x1e3028),
                hex(0x526c5e),
                hex(0x7b8f82),
                hex(0x059669),
                hex(0x0284c7),
                hex(0xca8a04),
            ),
            Self::MidnightNeon if dark => spectral_colors(
                dark,
                hex(0x070812),
                hex(0x11152c),
                hex(0x0b0d1d),
                hex(0x181e3d),
                hex(0xedfbff),
                hex(0x9db5d8),
                hex(0x5e769d),
                hex(0x34f5c5),
                hex(0x22d3ee),
                hex(0xff4fd8),
            ),
            Self::MidnightNeon => spectral_colors(
                dark,
                hex(0xf0f7ff),
                hex(0xffffff),
                hex(0xe3edfb),
                hex(0xffffff),
                hex(0x071527),
                hex(0x415a78),
                hex(0x6d819f),
                hex(0x059669),
                hex(0x0284c7),
                hex(0xdb2777),
            ),
            Self::Classic => classic_colors(dark),
        }
    }
}

impl Default for SpectraPreset {
    fn default() -> Self {
        Self::PrismGlass
    }
}

fn hex(value: u32) -> Color {
    rune::color::hex(&format!("#{value:06x}")).unwrap_or(Color::WHITE)
}

fn spectral_colors(
    dark: bool,
    window: Color,
    panel: Color,
    base: Color,
    surface_elevated: Color,
    text: Color,
    secondary_text: Color,
    muted_text: Color,
    accent: Color,
    accent_secondary: Color,
    accent_tertiary: Color,
) -> SpectraColors {
    let hover = surface_elevated.mix(accent, if dark { 0.12 } else { 0.10 });
    let press = surface_elevated.mix(accent, if dark { 0.22 } else { 0.18 });
    let on_accent = if accent.luminance() > 0.42 {
        Color::BLACK
    } else {
        Color::WHITE
    };
    let success = if dark { hex(0x4ade80) } else { hex(0x15803d) };
    let danger = if dark { hex(0xfb7185) } else { hex(0xbe123c) };
    let warning = if dark { hex(0xfbbf24) } else { hex(0xb45309) };
    SpectraColors {
        window,
        panel,
        base,
        hover,
        press,
        selection: accent.alpha(if dark { 0.34 } else { 0.24 }),
        border: text.alpha(if dark { 0.13 } else { 0.16 }),
        strong_border: accent_secondary
            .mix(text, 0.25)
            .alpha(if dark { 0.36 } else { 0.28 }),
        text,
        secondary_text,
        muted_text,
        accent,
        success,
        success_bg: success.alpha(if dark { 0.13 } else { 0.10 }),
        danger,
        warning,
        surface_elevated,
        surface_glass: panel.alpha(if dark { 0.72 } else { 0.82 }),
        accent_secondary,
        accent_tertiary,
        glow_a: accent,
        glow_b: accent_secondary,
        glow_c: accent_tertiary,
        gradient_top: window.mix(accent_secondary, if dark { 0.035 } else { 0.035 }),
        gradient_bottom: window.mix(accent, if dark { 0.028 } else { 0.025 }),
        shadow_color: if dark { Color::BLACK } else { hex(0x172033) },
        on_accent,
        badge_java: if dark { hex(0xffb35c) } else { hex(0xc2410c) },
        badge_fabric: if dark { hex(0xf0d985) } else { hex(0xa16207) },
        badge_neoforge: if dark { hex(0xff8a4c) } else { hex(0xc2410c) },
        badge_forge: if dark { hex(0xd6a35f) } else { hex(0x92400e) },
        badge_quilt: if dark { hex(0xc4b5fd) } else { hex(0x7c3aed) },
        badge_horizon: if dark { hex(0x67e8f9) } else { hex(0x0e7490) },
        badge_sunrise: if dark { hex(0xfda4af) } else { hex(0xbe123c) },
    }
}

fn classic_colors(dark: bool) -> SpectraColors {
    let t = rune::tok::theme(dark);
    let accent = rune::tok::accent(0, dark);
    let success = if dark { hex(0x4caf50) } else { hex(0x2e7d32) };
    SpectraColors {
        window: t.bg,
        panel: t.card,
        base: t.bg,
        hover: t.hover,
        press: t.press,
        selection: accent.alpha(0.35),
        border: t.separator,
        strong_border: t.card_border,
        text: t.text,
        secondary_text: t.text_secondary,
        muted_text: t.text_secondary.alpha(0.7),
        accent,
        success,
        success_bg: t.control_off,
        danger: if dark { hex(0xe57373) } else { hex(0xc62828) },
        warning: if dark { hex(0xffb74d) } else { hex(0xef6c00) },
        surface_elevated: t.card,
        surface_glass: t.card.alpha(if dark { 0.78 } else { 0.88 }),
        accent_secondary: rune::tok::accent(1, dark),
        accent_tertiary: rune::tok::accent(2, dark),
        glow_a: accent,
        glow_b: rune::tok::accent(1, dark),
        glow_c: rune::tok::accent(2, dark),
        gradient_top: t.bg,
        gradient_bottom: t.bg,
        shadow_color: if dark { Color::BLACK } else { hex(0x394152) },
        on_accent: if accent.luminance() > 0.42 {
            Color::BLACK
        } else {
            Color::WHITE
        },
        badge_java: if dark { hex(0xffb35c) } else { hex(0xc2410c) },
        badge_fabric: if dark { hex(0xf0d985) } else { hex(0xa16207) },
        badge_neoforge: if dark { hex(0xff8a4c) } else { hex(0xc2410c) },
        badge_forge: if dark { hex(0xd6a35f) } else { hex(0x92400e) },
        badge_quilt: if dark { hex(0xc4b5fd) } else { hex(0x7c3aed) },
        badge_horizon: if dark { hex(0x67e8f9) } else { hex(0x0e7490) },
        badge_sunrise: if dark { hex(0xfda4af) } else { hex(0xbe123c) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(dir: &tempfile::TempDir) -> prism_core::Paths {
        prism_core::Paths {
            root: dir.path().to_path_buf(),
        }
    }

    fn assert_color_valid(color: Color) {
        for channel in [color.r, color.g, color.b, color.a] {
            assert!(channel.is_finite(), "non-finite channel in {color:?}");
            assert!(
                (0.0..=1.0).contains(&channel),
                "channel outside sRGB range in {color:?}"
            );
        }
    }

    #[test]
    fn ids_round_trip_every_preset() {
        for preset in SpectraPreset::ALL {
            assert_eq!(SpectraPreset::from_id(preset.id()), preset);
            assert!(!preset.label().is_empty());
            assert!(!preset.tagline().is_empty());
        }
        assert_eq!(
            SpectraPreset::from_id("not-a-theme"),
            SpectraPreset::PrismGlass
        );
    }

    #[test]
    fn next_cycles_through_all_presets() {
        let mut preset = SpectraPreset::PrismGlass;
        let mut seen = vec![preset];
        for _ in 0..SpectraPreset::ALL.len() {
            preset = preset.next();
            seen.push(preset);
        }
        assert_eq!(*seen.last().unwrap(), SpectraPreset::PrismGlass);
        for expected in SpectraPreset::ALL {
            assert!(seen.contains(&expected), "cycle skipped {expected:?}");
        }
    }

    #[test]
    fn persisted_selection_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let paths = paths(&dir);
        assert_eq!(SpectraPreset::load(&paths), SpectraPreset::PrismGlass);
        SpectraPreset::CozyOverworld.save(&paths).unwrap();
        assert_eq!(SpectraPreset::load(&paths), SpectraPreset::CozyOverworld);
    }

    #[test]
    fn swatches_are_valid_and_distinct() {
        for preset in SpectraPreset::ALL {
            for dark in [false, true] {
                let swatch = preset.swatch(dark);
                for color in swatch {
                    assert_color_valid(color);
                }
                assert_ne!(
                    swatch[0], swatch[1],
                    "{preset:?} dark={dark} swatch lacks contrast"
                );
            }
        }
    }

    #[test]
    fn palettes_are_valid_in_dark_and_light_modes() {
        for preset in SpectraPreset::ALL {
            for dark in [false, true] {
                let colors = preset.colors(dark);
                let all = [
                    colors.window,
                    colors.panel,
                    colors.base,
                    colors.hover,
                    colors.press,
                    colors.selection,
                    colors.border,
                    colors.strong_border,
                    colors.text,
                    colors.secondary_text,
                    colors.muted_text,
                    colors.accent,
                    colors.success,
                    colors.success_bg,
                    colors.danger,
                    colors.warning,
                    colors.surface_elevated,
                    colors.surface_glass,
                    colors.accent_secondary,
                    colors.accent_tertiary,
                    colors.glow_a,
                    colors.glow_b,
                    colors.glow_c,
                    colors.gradient_top,
                    colors.gradient_bottom,
                    colors.shadow_color,
                    colors.on_accent,
                    colors.badge_java,
                    colors.badge_fabric,
                    colors.badge_neoforge,
                    colors.badge_forge,
                    colors.badge_quilt,
                    colors.badge_horizon,
                    colors.badge_sunrise,
                ];
                for color in all {
                    assert_color_valid(color);
                }
                let contrast = (colors.text.luminance() - colors.window.luminance()).abs();
                assert!(
                    contrast > 0.25,
                    "{preset:?} dark={dark} text contrast is only {contrast}"
                );
            }
        }
    }
}
