//! Minecraft-native world-select shell.
//!
//! This is intentionally not a conventional launcher dashboard: instances live
//! in a bottom hotbar, the selected instance occupies the center like a world
//! card, launcher chrome is reduced to inventory slots, and the news feed is a
//! splash line under a procedural pixel logo.

use super::{accounts, folders, handle_tile_drag, help, letter_tile_sized, prompts, save_global_setting, MainWin};
use crate::state::{self, Shared};
use crate::ui::{self, Palette};
use rune::tok::type_;
use rune::{col, el, row, text, text_input, Color, Cx, El, Spring, TextStyle, Transition, Tx};

fn px_text_style(size: f32, weight: f32) -> TextStyle {
    TextStyle::new(size, weight).mono().tracking(0.7)
}


fn shadowed_text(value: impl Into<String>, font: TextStyle, color: Color) -> El {
    let value = value.into();
    el()
        .child(
            text(value.clone())
                .font(font)
                .color(Color::BLACK.alpha(0.72))
                .pin(Some(1.5), Some(1.5), None, None)
                .a11y_hidden(),
        )
        .child(text(value).font(font).color(color))
}

fn pixel_word(word: &str, scale: f32, fg: Color, shadow: Color) -> El {
    fn glyph(ch: char) -> [&'static str; 7] {
        match ch {
            'A' => ["01110", "10001", "10001", "11111", "10001", "10001", "10001"],
            'C' => ["01111", "10000", "10000", "10000", "10000", "10000", "01111"],
            'E' => ["11111", "10000", "10000", "11110", "10000", "10000", "11111"],
            'P' => ["11110", "10001", "10001", "11110", "10000", "10000", "10000"],
            'R' => ["11110", "10001", "10001", "11110", "10100", "10010", "10001"],
            'S' => ["01111", "10000", "10000", "01110", "00001", "00001", "11110"],
            'T' => ["11111", "00100", "00100", "00100", "00100", "00100", "00100"],
            _ => ["00000", "00000", "00000", "00000", "00000", "00000", "00000"],
        }
    }
    let advance = 6.0 * scale;
    let width = word.chars().count() as f32 * advance - scale;
    let height = 7.0 * scale + scale;
    let mut out = el().size(width, height);
    for (ci, ch) in word.chars().enumerate() {
        for (y, line) in glyph(ch).into_iter().enumerate() {
            for (x, bit) in line.chars().enumerate() {
                if bit != '1' {
                    continue;
                }
                let left = ci as f32 * advance + x as f32 * scale;
                let top = y as f32 * scale;
                out = out
                    .child(
                        el().pin(Some(left + scale), Some(top + scale), None, None)
                            .size(scale, scale)
                            .fill(shadow)
                            .a11y_hidden(),
                    )
                    .child(
                        el().pin(Some(left), Some(top), None, None)
                            .size(scale, scale)
                            .fill(fg)
                            .a11y_hidden(),
                    );
            }
        }
    }
    out
}

fn world_scene(p: &Palette) -> El {
    let dark = p.window.luminance() < 0.5;
    let sky_hi = rune::oklch(if dark { 0.19 } else { 0.72 }, if dark { 0.040 } else { 0.09 }, 245.0);
    let sky_lo = rune::oklch(if dark { 0.29 } else { 0.62 }, if dark { 0.045 } else { 0.10 }, 220.0);
    let grass = rune::oklch(if dark { 0.43 } else { 0.58 }, 0.10, 145.0);
    let dirt = rune::oklch(if dark { 0.27 } else { 0.43 }, 0.055, 65.0);
    let dirt_dark = rune::oklch(if dark { 0.20 } else { 0.35 }, 0.045, 65.0);
    let leaf = rune::oklch(if dark { 0.30 } else { 0.47 }, 0.075, 145.0);
    let trunk = rune::oklch(if dark { 0.24 } else { 0.36 }, 0.05, 62.0);
    let torch = rune::oklch(0.72, 0.16, 80.0);
    let mut scene = col()
        .key("world-scene")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .w_full()
        .h_full()
        .fill(sky_hi)
        .child(el().key("sky-high").w_full().grow(5.0).fill(sky_hi))
        .child(el().key("sky-low").w_full().grow(2.0).fill(sky_lo.alpha(0.72)))
        .child(el().key("ground-haze").w_full().grow(1.0).fill(grass.mix(sky_lo, 0.55).alpha(0.82)))
        .child(el().key("underground").w_full().grow(1.0).fill(dirt_dark));

    // Pixel clouds: clustered rectangles rather than soft rounded shapes.
    for (i, x, y, w) in [
        (0, 72.0, 90.0, 76.0),
        (1, 214.0, 150.0, 54.0),
        (2, 676.0, 104.0, 88.0),
        (3, 812.0, 186.0, 48.0),
    ] {
        scene = scene
            .child(el().key(format!("cloud-{i}-a")).pin(Some(x), Some(y), None, None).size(w, 10.0).fill(Color::WHITE.alpha(0.055)).a11y_hidden())
            .child(el().key(format!("cloud-{i}-b")).pin(Some(x + w * 0.28), Some(y - 10.0), None, None).size(w * 0.45, 10.0).fill(Color::WHITE.alpha(0.04)).a11y_hidden());
    }

    // Square moon and a handful of stars, deliberately dim so they do not
    // compete with Play.
    scene = scene
        .child(el().key("world-moon").pin(None, Some(92.0), Some(92.0), None).size(42.0, 42.0).fill(rune::oklch(0.80, 0.025, 235.0).alpha(0.16)).a11y_hidden())
        .child(el().key("world-moon-core").pin(None, Some(104.0), Some(104.0), None).size(18.0, 18.0).fill(Color::WHITE.alpha(0.12)).a11y_hidden());
    for i in 0..14u32 {
        let x = 36.0 + (i as f32 * 71.0) % 910.0;
        let y = 34.0 + ((i * 37) % 210) as f32;
        scene = scene.child(
            el().key(format!("star-{i}"))
                .pin(Some(x), Some(y), None, None)
                .size(if i % 3 == 0 { 3.0 } else { 2.0 }, if i % 3 == 0 { 3.0 } else { 2.0 })
                .fill(Color::WHITE.alpha(0.16))
                .a11y_hidden(),
        );
    }

    // Distant stepped terrain.
    for i in 0..15u32 {
        let n = i.wrapping_mul(31).wrapping_add(7);
        let width = 64.0 + ((n % 4) as f32 * 22.0);
        let height = 36.0 + (((n / 5) % 4) as f32 * 16.0);
        let x = i as f32 * 72.0 - 24.0;
        scene = scene
            .child(el().key(format!("far-dirt-{i}")).pin(Some(x), None, None, Some(94.0)).size(width, height).fill(dirt.alpha(0.17)).a11y_hidden())
            .child(el().key(format!("far-grass-{i}")).pin(Some(x), None, None, Some(94.0 + height - 5.0)).size(width, 5.0).fill(grass.alpha(0.22)).a11y_hidden());
    }

    // A few blocky trees in the middle distance.
    for (i, x, h) in [(0, 112.0, 64.0), (1, 438.0, 78.0), (2, 846.0, 58.0)] {
        scene = scene
            .child(el().key(format!("tree-trunk-{i}")).pin(Some(x + 18.0), None, None, Some(100.0)).size(12.0, h).fill(trunk.alpha(0.42)).a11y_hidden())
            .child(el().key(format!("tree-leaf-a-{i}")).pin(Some(x), None, None, Some(100.0 + h - 8.0)).size(48.0, 28.0).fill(leaf.alpha(0.32)).a11y_hidden())
            .child(el().key(format!("tree-leaf-b-{i}")).pin(Some(x + 8.0), None, None, Some(100.0 + h + 16.0)).size(32.0, 20.0).fill(leaf.alpha(0.26)).a11y_hidden());
    }

    // Foreground terrain terraces and sparse torch pixels.
    for i in 0..18u32 {
        let n = i.wrapping_mul(17).wrapping_add(3);
        let width = 58.0 + ((n % 3) as f32 * 22.0);
        let height = 34.0 + (((n / 7) % 4) as f32 * 14.0);
        let x = i as f32 * 58.0 - 12.0;
        scene = scene
            .child(el().key(format!("front-dirt-{i}")).pin(Some(x), None, None, Some(0.0)).size(width, height).fill(if i % 2 == 0 { dirt.alpha(0.50) } else { dirt_dark.alpha(0.58) }).a11y_hidden())
            .child(el().key(format!("front-grass-{i}")).pin(Some(x), None, None, Some(height - 6.0)).size(width, 6.0).fill(grass.alpha(0.50)).a11y_hidden());
        if i % 6 == 2 {
            scene = scene.child(
                el().key(format!("torch-{i}"))
                    .pin(Some(x + width * 0.5), None, None, Some(height + 14.0))
                    .size(5.0, 5.0)
                    .fill(torch.alpha(0.46))
                    .a11y_hidden(),
            );
        }
    }
    scene
}

fn mc_button(
    key: &'static str,
    label: impl Into<String>,
    p: &Palette,
    primary: bool,
    enabled: bool,
    width: f32,
    on_press: impl Fn(&mut MainWin) + 'static,
) -> El {
    let label = label.into();
    let stone = rune::oklch(0.39, 0.018, 150.0);
    let moss = p.accent.mix(Color::BLACK, 0.10);
    let fill = if !enabled {
        p.surface_highest.alpha(0.38)
    } else if primary {
        moss
    } else {
        stone
    };
    let fg = if enabled { Color::WHITE.alpha(0.94) } else { p.muted_text };
    let mut button = ui::hard_bevel(
        row().key(key)
            .role("button")
            .label(label.clone())
            .w(width)
            .h(48.0)
            .center()
            .gap(7.0)
            .fill(fill)
            .border(2.0, Color::BLACK.alpha(0.52))
            .hover_fill(if enabled { fill.mix(Color::WHITE, 0.07) } else { fill })
            .press_fill(if enabled { fill.mix(Color::BLACK, 0.12) } else { fill }),
    );
    if enabled {
        button = ui::tactile(button).on_press(on_press);
    }
    button.child(shadowed_text(label.to_uppercase(), px_text_style(13.0, 800.0), fg))
}

pub(super) fn inventory_slot(
    key: &'static str,
    icon: &'static rune::Icon,
    label: impl Into<String>,
    p: &Palette,
    enabled: bool,
    on_press: impl Fn(&mut MainWin) + 'static,
) -> El {
    let label = label.into();
    let fg = if enabled { p.text.alpha(0.86) } else { p.muted_text.alpha(0.58) };
    let mut slot = row()
        .key(key)
        .role("button")
        .label(label.clone())
        .help(label)
        .size(38.0, 38.0)
        .center()
        .fill(rune::oklch(0.22, 0.012, 150.0).alpha(0.88))
        .border(2.0, Color::BLACK.alpha(0.55))
        .child(el().pin(Some(2.0), Some(2.0), Some(2.0), None).h(2.0).fill(Color::WHITE.alpha(0.08)).a11y_hidden())
        .child(rune::icon(icon, 15.0).color(fg));
    if enabled {
        slot = ui::tactile(slot.hover_fill(p.hover).press_fill(p.press)).on_press(on_press);
    }
    slot
}

fn chrome_slot(
    key: &'static str,
    icon: &'static rune::Icon,
    label: impl Into<String>,
    p: &Palette,
    on_press: impl Fn(&mut MainWin) + 'static,
) -> El {
    inventory_slot(key, icon, label, p, true, on_press)
}

fn floating_chrome(s: &MainWin, p: &Palette, kit: &rune_kit::Kit, layer: &mut Vec<El>) -> El {
    let locale = state::lock(&s.shared).locale;
    let folders_trigger = folders::menu(s, p, kit, layer);
    let help_trigger = help::menu(s, p, kit, layer);
    let accounts_trigger = accounts::menu(s, p, kit, layer);
    row()
        .key("world-chrome")
        .center_y()
        .gap(5.0)
        .child(folders_trigger)
        .child(chrome_slot("world-settings", &crate::icons::SETTINGS, locale.text("Settings"), p, |s: &mut MainWin| {
            crate::settings_window::open(&s.shared);
        }))
        .child(help_trigger)
        .child(accounts_trigger)
        .child(
            row().key("world-cat")
                .role("button")
                .label("Meow")
                .help("It's a fluffy kitty :3")
                .size(38.0, 38.0)
                .center()
                .fill(if s.cat_on { p.tertiary_container } else { rune::oklch(0.22, 0.012, 150.0).alpha(0.88) })
                .border(2.0, Color::BLACK.alpha(0.55))
                .hover_fill(p.hover)
                .press_fill(p.press)
                .on_press(|s: &mut MainWin| {
                    s.cat_on = !s.cat_on;
                    save_global_setting(s, "TheCat", if s.cat_on { "true" } else { "false" });
                })
                .child(rune::icon(&crate::icons::CAT, 15.0).color(if s.cat_on { p.on_tertiary_container } else { p.text.alpha(0.82) })),
        )
}

fn splash_line(s: &MainWin, _p: &Palette) -> El {
    let (title, link) = {
        let shared = state::lock(&s.shared);
        shared.news.first().map(|n| (n.title.clone(), n.link.clone())).unwrap_or_else(|| {
            ("A sharper kind of launcher".to_string(), "https://prismlauncher.org/news/".to_string())
        })
    };
    let gold = rune::oklch(0.76, 0.15, 88.0);
    row()
        .key("world-splash")
        .role("button")
        .label(title.clone())
        .max_w(390.0)
        .center()
        .on_press(move |_s: &mut MainWin| {
            let _ = std::process::Command::new("xdg-open").arg(&link).spawn();
        })
        .child(
            text(title)
                .font(px_text_style(11.0, 700.0))
                .color(gold.alpha(0.88))
                .truncate(),
        )
}

fn top_bar(s: &MainWin, p: &Palette, kit: &rune_kit::Kit, layer: &mut Vec<El>) -> El {
    let logo_fg = rune::oklch(0.76, 0.035, 145.0);
    let logo_shadow = rune::oklch(0.17, 0.035, 145.0);
    row()
        .key("world-top")
        .w_full()
        .h(82.0)
        .px(14.0)
        .center_y()
        .child(el().w(250.0).h(1.0))
        .child(
            col().grow(1.0).min_w(0.0).center().gap(7.0)
                .child(pixel_word("SPECTRA", 4.0, logo_fg, logo_shadow))
                .child(splash_line(s, p)),
        )
        .child(row().w(250.0).justify_end().child(floating_chrome(s, p, kit, layer)))
}

fn item_frame(content: El, size: f32, selected: bool, running: bool, p: &Palette) -> El {
    let border = if running {
        p.success
    } else if selected {
        p.accent.mix(Color::WHITE, 0.22)
    } else {
        rune::oklch(0.48, 0.018, 150.0).alpha(0.70)
    };
    el().size(size, size)
        .fill(rune::oklch(0.17, 0.010, 150.0).alpha(0.90))
        .border(if selected || running { 3.0 } else { 2.0 }, border)
        .center()
        .child(el().pin(Some(2.0), Some(2.0), Some(2.0), None).h(2.0).fill(Color::WHITE.alpha(0.09)).a11y_hidden())
        .child(el().pin(Some(2.0), None, Some(2.0), Some(2.0)).h(2.0).fill(Color::BLACK.alpha(0.18)).a11y_hidden())
        .child(content)
}

fn hotbar_slot(
    s: &MainWin,
    cx: &mut Cx<MainWin>,
    id: String,
    name: String,
    icon_path: Option<std::path::PathBuf>,
    kind: &'static str,
    selected: bool,
    running: bool,
    p: &Palette,
) -> El {
    let key = format!("tile-{id}");
    if let Some(rect) = cx.window_layout(&key) {
        s.layout_rects.borrow_mut().insert(key.clone(), rect);
    }
    let icon = match (&s.cache, &icon_path) {
        (Some(cache), Some(path)) => {
            let image = cache.file(path, 34.0, 2.0);
            el().size(34.0, 34.0).clip_soft(0.0).fill(p.panel).pixels(image.pixels())
        }
        _ => letter_tile_sized(&name, running, p, 34.0),
    };
    let id_press = id.clone();
    let id_open = id.clone();
    let id_drag = id.clone();
    let slot = item_frame(icon, 54.0, selected, running, p)
        .key(key)
        .role("button")
        .label(name.clone())
        .help(format!("{name} — {kind}"));
    ui::tactile(slot)
        .scale(if selected { 1.09 } else { 1.0 })
        .scale_motion(Spring::bouncy(0.28, 0.04))
        .transition(Transition::scale(0.86).combined(Transition::offset(0.0, 10.0)))
        .transition_motion(Spring::new(0.26, 0.15), Spring::new(0.15, 0.0))
        .on_press(move |s: &mut MainWin| {
            let mut shared = state::lock(&s.shared);
            shared.selected = Some(id_press.clone());
            shared.touch();
        })
        .on_double_press(move |s: &mut MainWin| {
            let mut shared = state::lock(&s.shared);
            shared.selected = Some(id_open.clone());
            shared.touch();
            drop(shared);
            crate::instance_window::open(&s.shared, &id_open);
        })
        .on_drag(move |s: &mut MainWin, drag: &mut rune::Drag, _tx: &mut Tx| {
            handle_tile_drag(s, &id_drag, drag);
        })
}

fn hotbar(s: &MainWin, p: &Palette, cx: &mut Cx<MainWin>) -> El {
    s.layout_rects.borrow_mut().clear();
    let shared = state::lock(&s.shared);
    let locale = shared.locale;
    let filter = s.search.text.trim().to_lowercase();
    let selected = shared.selected.clone();
    let instances: Vec<_> = shared
        .instances
        .instances
        .iter()
        .filter(|i| {
            filter.is_empty()
                || i.name.to_lowercase().contains(&filter)
                || i.group.as_deref().is_some_and(|g| g.to_lowercase().contains(&filter))
        })
        .map(|i| {
            (
                i.id.clone(),
                i.name.clone(),
                i.kind_label(),
                shared.instance_icon_path(i),
                shared.is_running(&i.id),
            )
        })
        .collect();
    drop(shared);

    let mut slots = row().key("world-hotbar-slots").center_y();
    for (id, name, kind, icon, running) in instances {
        let is_selected = selected.as_deref() == Some(id.as_str());
        slots = slots.child(hotbar_slot(s, cx, id, name, icon, kind, is_selected, running, p));
    }
    slots = slots.child(
        row().key("hotbar-add")
            .role("button")
            .label(locale.text("Add Instance"))
            .size(54.0, 54.0)
            .center()
            .fill(rune::oklch(0.17, 0.010, 150.0).alpha(0.90))
            .border(2.0, rune::oklch(0.48, 0.018, 150.0).alpha(0.70))
            .hover_fill(p.hover)
            .press_fill(p.press)
            .on_press(|s: &mut MainWin| {
                s.dialog = Some(crate::dialogs::Dialog::create_instance());
            })
            .child(rune::icon(&crate::icons::PLUS, 19.0).color(p.accent)),
    );

    let search = row()
        .key("world-search-shell")
        .w(286.0)
        .h(34.0)
        .px(10.0)
        .center_y()
        .gap(7.0)
        .fill(rune::oklch(0.16, 0.010, 150.0).alpha(0.88))
        .border(2.0, Color::BLACK.alpha(0.48))
        .child(rune::icon(&crate::icons::SEARCH, 13.0).color(p.secondary_text))
        .child(
            text_input(&s.search, type_::LABEL)
                .key("instance-search")
                .label(locale.text("Search instances"))
                .placeholder(locale.text("Search"), p.muted_text)
                .on_edit(|s: &mut MainWin| &mut s.search)
                .animate_edit_layout()
                .grow(1.0)
                .min_w(0.0),
        );

    col()
        .key("world-bottom")
        .w_full()
        .padding(12.0)
        .gap(8.0)
        .center()
        .child(row().w_full().center().child(search))
        .child(
            row().w_full().center().child(
                el().key("hotbar-scroll-shell")
                    .w_full()
                    .max_w(560.0)
                    .h(62.0)
                    .child(slots.scroll_x().h_full().center_y()),
            ),
        )
}

fn frame_corners(mut panel: El, p: &Palette) -> El {
    let stone = rune::oklch(0.48, 0.018, 150.0);
    let moss = p.accent.alpha(0.42);
    for (key, left, top, right, bottom) in [
        ("tl", Some(0.0), Some(0.0), None, None),
        ("tr", None, Some(0.0), Some(0.0), None),
        ("bl", Some(0.0), None, None, Some(0.0)),
        ("br", None, None, Some(0.0), Some(0.0)),
    ] {
        panel = panel
            .child(el().key(format!("corner-{key}")).pin(left, top, right, bottom).size(16.0, 16.0).fill(stone.alpha(0.72)).a11y_hidden())
            .child(el().key(format!("corner-moss-{key}")).pin(left.map(|v| v + 5.0), top.map(|v| v + 5.0), right.map(|v| v + 5.0), bottom.map(|v| v + 5.0)).size(6.0, 6.0).fill(moss).a11y_hidden());
    }
    panel
}

fn selected_world_panel(s: &MainWin, p: &Palette, launch_options: El, export_options: El) -> El {
    let shared = state::lock(&s.shared);
    let locale = shared.locale;
    let selected = shared.selected.clone();
    let inst = selected.as_deref().and_then(|id| shared.instances.get(id).cloned());
    let running = selected.as_deref().is_some_and(|id| shared.is_running(id));
    let first_icon = inst.as_ref().and_then(|i| shared.instance_icon_path(i));
    let status = shared.status_description();
    drop(shared);

    let Some(inst) = inst else {
        let empty = col()
            .key("world-panel-empty")
            .w_full()
            .max_w(560.0)
            .h(250.0)
            .padding(24.0)
            .gap(14.0)
            .center()
            .fill(Color::BLACK.alpha(0.34))
            .border(2.0, rune::oklch(0.48, 0.018, 150.0).alpha(0.58))
            .child(
                text("CHOOSE A WORLD SLOT")
                    .font(px_text_style(20.0, 800.0))
                    .color(p.text),
            )
            .child(
                text(locale.text("Select an instance in the hotbar, or craft a new one.").to_owned())
                    .font(type_::BODY)
                    .color(p.secondary_text),
            )
            .child(mc_button("empty-add-instance", locale.text("Add Instance"), p, true, true, 210.0, |s: &mut MainWin| {
                s.dialog = Some(crate::dialogs::Dialog::create_instance());
            }));
        return frame_corners(empty, p);
    };

    let id = inst.id.clone();
    let name = inst.name.clone();
    let kind = inst.kind_label();
    let played = state::format_play_time(locale, inst.total_time_played);
    let group = inst.group.clone().unwrap_or_else(|| locale.text("Ungrouped").to_owned());
    let icon = match (&s.cache, &first_icon) {
        (Some(cache), Some(path)) => {
            let image = cache.file(path, 72.0, 2.0);
            el().size(72.0, 72.0).clip_soft(0.0).fill(p.panel).pixels(image.pixels())
        }
        _ => letter_tile_sized(&name, running, p, 72.0),
    };
    let icon_id = id.clone();
    let icon_button = ui::tactile(
        item_frame(icon, 94.0, true, running, p)
            .role("button")
            .label(locale.text("Change Icon"))
            .help(locale.text("Change Icon")),
    )
    .on_press(move |s: &mut MainWin| {
        let (inst, icons_dir) = {
            let shared = state::lock(&s.shared);
            (shared.instances.get(&icon_id).cloned(), shared.paths.icons_dir())
        };
        if let Some(inst) = inst {
            s.dialog = Some(crate::dialogs::Dialog::icon_picker(&inst, &icons_dir));
        }
    });

    let launch_id = id.clone();
    let edit_id = id.clone();
    let folder_id = id.clone();
    let export_id = id.clone();
    let copy_id = id.clone();
    let delete_id = id.clone();
    let rename_id = id.clone();
    let group_action_id = id.clone();
    let horizon = inst.is_external();
    let live = !running;

    let play_label = if running { locale.text("Kill").to_owned() } else { locale.text("Play").to_owned() };
    let play = mc_button("launch", play_label, p, true, live || running, 198.0, move |s: &mut MainWin| {
        if running {
            state::lock(&s.shared).kill_instance(&launch_id);
        } else if live {
            s.console_open = true;
            Shared::start_launch(&s.shared, &launch_id);
        }
    });

    let title = ui::tactile(
        shadowed_text(name.clone().to_uppercase(), TextStyle::new(25.0, 800.0).mono().tracking(0.6), p.text)
            .truncate()
            .role("button")
            .label(locale.text("Rename"))
            .help(locale.text("Rename")),
    )
    .on_press(move |s: &mut MainWin| {
        let current = {
            let shared = state::lock(&s.shared);
            shared.instances.get(&rename_id).map(|i| i.name.clone()).unwrap_or_default()
        };
        if !current.is_empty() {
            s.prompt = Some(prompts::Prompt::rename(rename_id.clone(), current));
        }
    });

    let group_chip = ui::tactile(
        row().key("world-group-chip")
            .role("button")
            .label(locale.text("Change Group"))
            .h(25.0)
            .px(8.0)
            .center()
            .fill(rune::oklch(0.24, 0.012, 150.0).alpha(0.86))
            .border(1.0, p.outline_variant.alpha(0.42))
            .child(text(group.to_uppercase()).font(px_text_style(10.0, 700.0)).color(p.secondary_text)),
    )
    .on_press(move |s: &mut MainWin| {
        let current = {
            let shared = state::lock(&s.shared);
            shared.instances.get(&group_action_id).and_then(|i| i.group.clone()).unwrap_or_default()
        };
        s.prompt = Some(prompts::Prompt::change_group(group_action_id.clone(), current));
    });

    let actions = row()
        .key("world-actions")
        .center_y()
        .gap(5.0)
        .child(inventory_slot("hero-edit", &crate::icons::PENCIL, locale.text("Edit"), p, true, move |s: &mut MainWin| {
            crate::instance_window::open(&s.shared, &edit_id);
        }))
        .child(inventory_slot("hero-folder", &crate::icons::FOLDER_OPEN, locale.text("Folder"), p, true, move |s: &mut MainWin| {
            let shared = state::lock(&s.shared);
            if let Some(inst) = shared.instances.get(&folder_id) {
                let _ = std::process::Command::new("xdg-open").arg(inst.game_root()).spawn();
            }
        }))
        .child(inventory_slot("hero-export", &crate::icons::SHARE, locale.text("Export"), p, true, move |s: &mut MainWin| {
            let name = {
                let shared = state::lock(&s.shared);
                shared.instances.get(&export_id).map(|i| i.name.clone()).unwrap_or_default()
            };
            s.prompt = Some(prompts::Prompt::export(export_id.clone(), name));
        }))
        .child(export_options)
        .child(inventory_slot("hero-copy", &crate::icons::COPY, locale.text("Copy"), p, true, move |s: &mut MainWin| {
            let name = {
                let shared = state::lock(&s.shared);
                shared.instances.get(&copy_id).map(|i| i.name.clone()).unwrap_or_default()
            };
            s.prompt = Some(prompts::Prompt::copy(copy_id.clone(), name));
        }))
        .child(inventory_slot(
            "hero-delete",
            &crate::icons::TRASH,
            if horizon { locale.text("Remove from Prism") } else { locale.text("Delete") },
            p,
            !(horizon && running),
            move |s: &mut MainWin| {
                s.prompt = Some(prompts::Prompt::delete(delete_id.clone()));
            },
        ));

    let panel = col()
        .key("world-panel")
        .w_full()
        .max_w(650.0)
        .h(292.0)
        .padding(24.0)
        .gap(15.0)
        .fill(Color::BLACK.alpha(0.38))
        .border(3.0, rune::oklch(0.39, 0.018, 150.0).alpha(0.80))
        .shadow(5.0, 0.0, Color::BLACK.alpha(0.34))
        .motion(Spring::snappy(0.32, 0.06))
        .child(
            row().key("world-identity").w_full().grow(1.0).min_h(0.0).gap(19.0).center_y()
                .child(icon_button)
                .child(
                    col().grow(1.0).min_w(0.0).gap(8.0)
                        .child(title)
                        .child(
                            row().gap(6.0).center_y()
                                .child(ui::chip("world-kind", kind, p.secondary_container, p.on_secondary_container))
                                .child(group_chip)
                                .child(ui::chip(
                                    "world-state",
                                    if running { locale.text("Running").to_owned() } else { locale.text("Ready").to_owned() },
                                    if running { p.success_bg } else { p.accent_container },
                                    if running { p.success } else { p.on_accent_container },
                                )),
                        )
                        .child(text(format!("{}  ·  {}", locale.format("Playtime: {0}", &[&played]), status)).font(type_::BODY).color(p.secondary_text).truncate())
                        .child(text("DOUBLE-CLICK A SLOT TO OPEN ITS INVENTORY").font(px_text_style(10.0, 600.0)).color(p.muted_text.alpha(0.78))),
                ),
        )
        .child(
            row().key("world-play-row").w_full().center().gap(0.0)
                .child(play)
                .child(launch_options),
        )
        .child(row().key("world-tool-row").w_full().center().child(actions));
    frame_corners(panel, p)
}

pub fn world_select(
    s: &MainWin,
    p: &Palette,
    kit: &rune_kit::Kit,
    layer: &mut Vec<El>,
    cx: &mut Cx<MainWin>,
    launch_options: El,
    export_options: El,
) -> El {
    col()
        .key("world-select")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .child(top_bar(s, p, kit, layer))
        .child(el().key("world-sky-space").grow(0.70).min_h(12.0))
        .child(row().key("world-center").w_full().center().child(selected_world_panel(s, p, launch_options, export_options)))
        .child(el().key("world-lower-space").grow(1.0).min_h(14.0))
        .child(hotbar(s, p, cx))
}

pub fn scene(p: &Palette) -> El {
    world_scene(p)
}
