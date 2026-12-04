//! About dialog, ported from `legacy/about_dialog.rs`: About / Credits /
//! License tabs inside the main window's modal layer.

use crate::main_window::MainWin;
use crate::ui::{self, Palette};
use rune::tok::type_;
use rune::{col, row, text, El, ScrollSpec};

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
        .center_y()
        .hover_fill(p.hover)
        .on_press(move |_: &mut MainWin| open_url(url))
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
                .color(p.text)
                .w(92.0)
                .shrink(),
        )
        .child(text(value.into()).font(type_::BODY).color(p.text).min_w(0.0))
}

fn section(title: &'static str, description: &'static str, p: &Palette) -> El {
    col()
        .key(format!("about-section-{title}"))
        .gap(4.0)
        .child(text(title).font(type_::SECTION).color(p.text))
        .child(text(description).font(type_::BODY).color(p.secondary_text))
}

fn overview(p: &Palette) -> El {
    let platform = format!("{} ({})", std::env::consts::OS, std::env::consts::ARCH);
    let build = if cfg!(debug_assertions) {
        "Debug assertions enabled"
    } else {
        "Debug assertions disabled"
    };
    col()
        .key("about-overview")
        .gap(16.0)
        .child(
            col()
                .gap(4.0)
                .child(text("Spectra Launcher").font(type_::TITLE).color(p.text))
                .child(
                    text("A Minecraft launcher inspired by Prism Launcher, built in Rust and Rune.")
                        .font(type_::BODY)
                        .color(p.secondary_text),
                ),
        )
        .child(
            col()
                .gap(4.0)
                .child(detail("Version", env!("CARGO_PKG_VERSION"), p))
                .child(detail("Platform", platform, p))
                .child(detail("Build", build, p)),
        )
        .child(link("prism-rs-source", SOURCE, p))
}

fn credits(p: &Palette) -> El {
    col()
        .key("about-credits")
        .gap(16.0)
        .child(
            section("Spectra Launcher", "Created by Coobyk and open-source contributors.", p)
                .child(link("prism-rs-contributors", "https://github.com/Coobyk/prism-rs/graphs/contributors", p)),
        )
        .child(
            section("Prism Launcher", "Thanks to the team and community that inspired Spectra Launcher.", p)
                .child(link("prism-contributors", UPSTREAM_CREDITS, p)),
        )
        .child(
            section("MultiMC and PolyMC", "Thanks to the projects Prism Launcher builds on.", p).child(
                row()
                    .gap(12.0)
                    .child(link("multimc", "https://multimc.org/", p))
                    .child(link("polymc", "https://polymc.org/", p)),
            ),
        )
}

fn license(p: &Palette) -> El {
    let mut paragraphs = LICENSE.trim().split("\n\n");
    let title = paragraphs.next().unwrap_or("MIT License");
    let mut col_el = col()
        .key("about-license")
        .gap(12.0)
        .child(text(title).font(type_::SECTION).color(p.text));
    for paragraph in paragraphs {
        col_el = col_el.child(
            text(paragraph.replace('\n', " "))
                .font(type_::BODY)
                .color(p.text),
        );
    }
    col_el.child(
        section(
            "Upstream licensing",
            "Prism Launcher is licensed separately under GPL-3.0-only and carries additional notices for work from MultiMC and other projects.",
            p,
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
    let mut tabs = row().key("about-tabs").gap(4.0);
    for (index, label) in ["About", "Credits", "License"].iter().enumerate() {
        let selected = index == tab;
        tabs = tabs.child(
            row()
                .key(format!("about-tab-{index}"))
                .role("tab")
                .label(*label)
                .h(28.0)
                .px(12.0)
                .center_y()
                .radius(2.0)
                .fill(if selected { p.selection } else { rune::Color::TRANSPARENT })
                .hover_fill(p.hover)
                .on_press(move |s: &mut MainWin| {
                    if let Some(t) = s.about_tab.as_mut() {
                        *t = index;
                    }
                })
                .child(text(*label).font(type_::LABEL).color(p.text)),
        );
    }
    col()
        .key("about-dialog")
        .gap(12.0)
        .child(
            row()
                .key("about-title-row")
                .w_full()
                .child(text("About Spectra Launcher").font(type_::TITLE).color(p.text))
                .child(tabs),
        )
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
                .child(ui::button("close-about", "Close", p, true, close)),
        )
}
