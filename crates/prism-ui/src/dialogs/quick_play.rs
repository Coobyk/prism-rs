//! Quick Play dialog, mirroring the legacy `QuickPlayState`: a
//! Singleplayer/Multiplayer tab pair. Singleplayer lists the instance's
//! worlds; Multiplayer takes a server address. Join launches immediately.

use crate::dialogs::{self, Dialog};
use crate::icons;
use crate::main_window::MainWin;
use crate::state::{self, Shared};
use crate::ui::{self, Palette};
use prism_core::launch::QuickPlayTarget;
use rune::tok::type_;
use rune::{col, row, text, El, ScrollSpec, TextEdit};

pub struct QuickPlay {
    instance_id: String,
    selected: Option<String>,
    multiplayer: bool,
    server: TextEdit,
    error: Option<String>,
}

impl QuickPlay {
    pub fn new(instance_id: String) -> QuickPlay {
        QuickPlay {
            instance_id,
            selected: None,
            multiplayer: false,
            server: TextEdit::new(""),
            error: None,
        }
    }
}

pub fn view(d: &QuickPlay, s: &MainWin, p: &Palette) -> El {
    let shared = state::lock(&s.shared);
    let inst = shared.instances.get(&d.instance_id).cloned();
    let name = inst.as_ref().map(|i| i.name.clone()).unwrap_or_default();
    let worlds = inst.map(|i| i.worlds()).unwrap_or_default();
    drop(shared);

    let mut content = col()
        .key("quick-play")
        .gap(10.0)
        .child(dialogs::dialog_title(&format!("Quick Play — {name}"), p));

    // Singleplayer / Multiplayer tabs.
    let mut tabs = row()
        .key("qp-tabs")
        .w_full()
        .padding(2.0)
        .gap(2.0)
        .radius(6.0)
        .fill(p.base);
    for (multiplayer, label) in [(false, "Singleplayer"), (true, "Multiplayer")] {
        let selected = multiplayer == d.multiplayer;
        tabs = tabs.child(
            row()
                .key(if multiplayer {
                    "qp-tab-mp"
                } else {
                    "qp-tab-sp"
                })
                .role("button")
                .label(label)
                .grow(1.0)
                .h(28.0)
                .center()
                .radius(4.0)
                .fill(if selected {
                    p.selection
                } else {
                    rune::Color::TRANSPARENT
                })
                .hover_fill(p.hover)
                .on_press(move |s: &mut MainWin| {
                    if let Some(Dialog::QuickPlay(d)) = s.dialog.as_mut() {
                        d.multiplayer = multiplayer;
                        d.error = None;
                    }
                })
                .child(text(label).font(type_::LABEL).color(p.text)),
        );
    }
    content = content.child(tabs);

    if d.multiplayer {
        content = content.child(
            ui::elevated_card("qp-server-card", p)
                .padding(12.0)
                .gap(8.0)
                .child(
                    row()
                        .w_full()
                        .gap(10.0)
                        .center_y()
                        .child(dialogs::icon_chip(&icons::GLOBE, p.accent_secondary, p))
                        .child(
                            col()
                                .grow(1.0)
                                .min_w(0.0)
                                .child(dialogs::caption("Server address", p))
                                .child(
                                    text("Join a friend's world or a community server")
                                        .font(type_::LABEL)
                                        .color(p.muted_text),
                                ),
                        )
                        .child(ui::pill_badge("Server", p.accent, p)),
                )
                .child(dialogs::field(
                    &d.server,
                    "qp-server",
                    "mc.example.com:25565",
                    p,
                    rune::edit_access(|s: &mut MainWin| match s.dialog.as_mut() {
                        Some(Dialog::QuickPlay(d)) => &mut d.server,
                        _ => unreachable!(),
                    }),
                )),
        );
    } else {
        let mut list = col().key("qp-worlds").gap(8.0);
        if worlds.is_empty() {
            list = list.child(
                col()
                    .w_full()
                    .padding(18.0)
                    .center()
                    .radius(12.0)
                    .fill(p.surface_elevated)
                    .border(1.0, p.border.alpha(0.55))
                    .child(
                        text("No worlds in this instance yet.")
                            .font(type_::LABEL)
                            .color(p.muted_text),
                    ),
            );
        }
        for world in &worlds {
            let selected = d.selected.as_deref() == Some(world.as_str());
            let world_press = world.clone();
            let tint = ui::accent_for_tag(world, p);
            list = list.child(
                row()
                    .key(format!("qp-world-{world}"))
                    .role("button")
                    .label(world.clone())
                    .w_full()
                    .h(46.0)
                    .px(10.0)
                    .gap(10.0)
                    .center_y()
                    .radius(12.0)
                    .fill(if selected {
                        p.selection
                    } else {
                        p.surface_elevated
                    })
                    .border(
                        1.0,
                        if selected {
                            p.accent
                        } else {
                            p.border.alpha(0.55)
                        },
                    )
                    .hover_fill(if selected { p.selection } else { p.hover })
                    .hover_border(p.accent.alpha(0.65))
                    .press_fill(p.press)
                    .press_scale(0.97)
                    .shadow(
                        2.0,
                        10.0,
                        if selected {
                            p.accent.alpha(if p.dark { 0.3 } else { 0.18 })
                        } else {
                            p.shadow_color.alpha(if p.dark { 0.2 } else { 0.1 })
                        },
                    )
                    .on_press(move |s: &mut MainWin| {
                        if let Some(Dialog::QuickPlay(d)) = s.dialog.as_mut() {
                            d.selected = Some(world_press.clone());
                            d.error = None;
                        }
                    })
                    .child(dialogs::icon_chip(&icons::FOLDER, tint, p))
                    .child(
                        col()
                            .grow(1.0)
                            .min_w(0.0)
                            .child(text(world.clone()).font(type_::BODY).color(p.text))
                            .child(text("Saved world").font(type_::LABEL).color(p.muted_text)),
                    )
                    .child(rune::icon(&icons::PLAY, 13.0).color(p.muted_text))
                    .child(ui::pill_badge("World", tint, p)),
            );
        }
        content = content.child(
            list.scroll(ScrollSpec::default())
                .h(220.0)
                .w_full()
                .border(1.0, p.border.alpha(0.5))
                .radius(12.0),
        );
    }

    if let Some(err) = &d.error {
        content = content.child(text(err.clone()).font(type_::LABEL).color(p.danger));
    }

    let join_enabled = if d.multiplayer {
        !d.server.text.trim().is_empty()
    } else {
        d.selected.is_some()
    };
    let join_label = if d.multiplayer {
        "Join Server"
    } else {
        "Join World"
    };
    content.child(
        row()
            .key("qp-buttons")
            .w_full()
            .gap(8.0)
            .justify_end()
            .child(ui::button(
                "qp-cancel",
                "Cancel",
                p,
                true,
                dialogs::close_dialog,
            ))
            .child(ui::spectral_button(
                "qp-join",
                Some(&icons::PLAY),
                join_label,
                p,
                join_enabled,
                move |s: &mut MainWin| {
                    let Some(Dialog::QuickPlay(d)) = s.dialog.as_ref() else {
                        return;
                    };
                    let target = if d.multiplayer {
                        QuickPlayTarget::parse_server(&d.server.text)
                    } else {
                        d.selected
                            .clone()
                            .map(|world| QuickPlayTarget::Singleplayer { world })
                            .ok_or_else(|| "Select a world".to_string())
                    };
                    match target {
                        Ok(target) => {
                            let id = d.instance_id.clone();
                            Shared::start_launch_with(&s.shared, &id, Some(target));
                            s.console_open = true;
                            s.dialog = None;
                        }
                        Err(error) => {
                            if let Some(Dialog::QuickPlay(d)) = s.dialog.as_mut() {
                                d.error = Some(error);
                            }
                        }
                    }
                },
            )),
    )
}
