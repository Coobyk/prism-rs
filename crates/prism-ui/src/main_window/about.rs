//! About dialog, ported from `legacy/about_dialog.rs`: About / Credits /
//! License tabs inside the main window's modal layer.

use crate::icons;
use crate::main_window::MainWin;
use crate::ui::{self, Palette};
use rune::tok::type_;
use rune::{col, row, text, Color, El, ScrollSpec};

const SOURCE: &str = "https://github.com/Coobyk/prism-rs";
const UPSTREAM_CREDITS: &str = "https://prismlauncher.org/about/";
const UPSTREAM_LICENSE: &str =
    "https://github.com/PrismLauncher/PrismLauncher/blob/develop/COPYING.md";
const LICENSE: &str = include_str!("../../../../LICENSE");

/// Open a URL in the system browser (same convention as the folder buttons).
fn open_url(url: &str) {
    let _ = std::process::Command::new("xdg-open").arg(url).spawn();
}

fn link(label: &'static str, url: &'static str, p: &Palette) -> El {
    row()
        .key(format!("link-{label}"))
        .role("link")
        .label(label)
        .h(22.0)
        .px(4.0)
        .center_y()
        .gap(5.0)
        .hover_fill(p.hover)
        .on_press(move |_: &mut MainWin| open_url(url))
        .child(rune::icon(&icons::EXTERNAL_LINK, 12.0).color(p.accent))
        .child(text(label).font(type_::BODY).color(p.accent))
}

fn detail(label: &'static str, value: impl Into<String>, p: &Palette) -> El {
    row()
        .key(format!("detail-{label}"))
        .w_full()
        .gap(12.0)
        .child(
            text(label)
                .font(type_::LABEL)
                .color(p.secondary_text)
                .w(92.0)
                .shrink(),
        )
        .child(
            text(value.into())
                .font(type_::BODY)
                .color(p.text)
                .min_w(0.0),
        )
}

/// A rounded elevated sub-card for the About tab sections.
fn card(key: impl Into<String>, p: &Palette) -> El {
    col()
        .key(key)
        .radius(12.0)
        .fill(p.surface_elevated)
        .gradient(ui::elevated_gradient(p).0, ui::elevated_gradient(p).1)
        .border(1.0, p.border)
        .padding(12.0)
        .gap(8.0)
}

fn section(title: &'static str, description: &'static str, p: &Palette) -> El {
    card(format!("about-section-{title}"), p)
        .gap(6.0)
        .child(text(title).font(type_::SECTION).color(p.text))
        .child(text(description).font(type_::BODY).color(p.secondary_text))
}

fn build_label() -> &'static str {
    if cfg!(debug_assertions) {
        "Debug assertions enabled"
    } else {
        "Debug assertions disabled"
    }
}

fn build_badge() -> &'static str {
    if cfg!(debug_assertions) {
        "Debug"
    } else {
        "Release"
    }
}

fn overview(p: &Palette) -> El {
    let platform = format!("{} ({})", std::env::consts::OS, std::env::consts::ARCH);
    col()
        .key("about-overview")
        .gap(12.0)
        .child(
            card("about-details", p)
                .child(detail("Version", env!("CARGO_PKG_VERSION"), p))
                .child(detail("Platform", platform, p))
                .child(detail("Build", build_label(), p))
                .child(ui::h_separator(p))
                .child(link("prism-rs-source", SOURCE, p)),
        )
        .child(
            card("about-community", p)
                .child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .center_y()
                        .child(rune::icon(&icons::CAT, 16.0).color(p.accent))
                        .child(
                            text("Crafted with love by Coobyk and the open-source community.")
                                .font(type_::BODY)
                                .color(p.secondary_text),
                        ),
                )
                .child(link(
                    "prism-rs-contributors",
                    "https://github.com/Coobyk/prism-rs/graphs/contributors",
                    p,
                )),
        )
}

fn credits(p: &Palette) -> El {
    col()
        .key("about-credits")
        .gap(12.0)
        .child(
            section(
                "Spectra Launcher",
                "Created by Coobyk and open-source contributors.",
                p,
            )
            .child(link(
                "prism-rs-contributors",
                "https://github.com/Coobyk/prism-rs/graphs/contributors",
                p,
            )),
        )
        .child(
            section(
                "Prism Launcher",
                "Thanks to the team and community that inspired Spectra Launcher.",
                p,
            )
            .child(link("prism-contributors", UPSTREAM_CREDITS, p)),
        )
        .child(
            section(
                "MultiMC and PolyMC",
                "Thanks to the projects Prism Launcher builds on.",
                p,
            )
            .child(
                row()
                    .gap(16.0)
                    .child(link("multimc", "https://multimc.org/", p))
                    .child(link("polymc", "https://polymc.org/", p)),
            ),
        )
}

fn license(p: &Palette) -> El {
    let mut paragraphs = LICENSE.trim().split("\n\n");
    let title = paragraphs.next().unwrap_or("MIT License");
    let mut card_el =
        card("about-license", p).child(text(title).font(type_::SECTION).color(p.text));
    for paragraph in paragraphs {
        card_el = card_el.child(
            text(paragraph.replace('\n', " "))
                .font(type_::BODY)
                .color(p.secondary_text),
        );
    }
    col()
        .key("about-license-wrap")
        .gap(12.0)
        .child(card_el.child(ui::h_separator(p)))
        .child(
            card("about-upstream-license", p)
                .gap(6.0)
                .child(text("Upstream licensing").font(type_::SECTION).color(p.text))
                .child(
                    text("Prism Launcher is licensed separately under GPL-3.0-only and carries additional notices for work from MultiMC and other projects.")
                        .font(type_::BODY)
                        .color(p.secondary_text),
                )
                .child(link("upstream-license", UPSTREAM_LICENSE, p)),
        )
}

pub fn close(s: &mut MainWin) {
    s.about_tab = None;
}

/// The About dialog body (tabs + scrollable content). `s.about_tab` selects
/// the tab; the caller wraps this in `ui::modal_backdrop`.
pub fn content(s: &MainWin, p: &Palette) -> El {
    let tab = s.about_tab.unwrap_or(0);
    let body = match tab {
        1 => credits(p),
        2 => license(p),
        _ => overview(p),
    };

    // Spectra showcase header: prism badge, title, tagline and pill badges.
    let badge = col()
        .key("about-badge")
        .size(54.0, 54.0)
        .center()
        .radius(15.0)
        .fill(p.accent)
        .linear_gradient(
            std::f32::consts::FRAC_PI_4,
            [
                (0.0, p.accent_secondary),
                (0.5, p.accent),
                (1.0, p.accent_tertiary),
            ],
        )
        .border_gradient(1.0, Color::WHITE.alpha(0.5), p.accent_tertiary.alpha(0.7))
        .shadow(4.0, 14.0, p.accent.alpha(if p.dark { 0.35 } else { 0.22 }))
        .child(rune::icon(&icons::SPARKLES, 26.0).color(p.on_accent));

    let header = row()
        .key("about-header")
        .w_full()
        .center_y()
        .gap(14.0)
        .child(badge)
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(6.0)
                .child(text("Spectra Launcher").font(type_::TITLE).color(p.text))
                .child(
                    text(
                        "A Minecraft launcher inspired by Prism Launcher, built in Rust and Rune.",
                    )
                    .font(type_::BODY)
                    .color(p.secondary_text),
                )
                .child(
                    row()
                        .gap(6.0)
                        .child(ui::pill_badge(
                            format!("v{}", env!("CARGO_PKG_VERSION")),
                            p.accent,
                            p,
                        ))
                        .child(ui::pill_badge("Rust + Rune", p.accent_secondary, p))
                        .child(ui::pill_badge(build_badge(), p.accent_tertiary, p)),
                ),
        );

    // Pill-style tabs with press feedback.
    let mut tabs = row().key("about-tabs").gap(6.0);
    for (index, (label, icon)) in [
        ("About", &icons::INFO),
        ("Credits", &icons::STAR),
        ("License", &icons::FILE_TEXT),
    ]
    .into_iter()
    .enumerate()
    {
        tabs = tabs.child(ui::nav_pill(
            format!("about-tab-{index}"),
            icon,
            label,
            index == tab,
            p,
            move |s: &mut MainWin| {
                if let Some(t) = s.about_tab.as_mut() {
                    *t = index;
                }
            },
        ));
    }

    col()
        .key("about-dialog")
        .gap(12.0)
        .child(header)
        .child(tabs)
        .child(
            body.scroll(ScrollSpec::default())
                .h(320.0)
                .w_full()
                .min_h(0.0)
                .pr(8.0),
        )
        .child(
            row()
                .key("about-buttons")
                .w_full()
                .justify_end()
                .child(ui::spectral_button(
                    "close-about",
                    Some(&icons::X),
                    "Close",
                    p,
                    true,
                    close,
                )),
        )
}
