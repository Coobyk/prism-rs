//! Main window: the launcher shell.
//!
//! Layout mirrors PrismLauncher's `MainWindow.ui`:
//! - top main toolbar (Add Instance | Import | Folders, Settings, Help | Accounts)
//! - central instance view (grouped icon grid) with a right-side instance toolbar
//! - bottom news bar, status bar and a live console panel.

use crate::state::{self, Shared, SharedHandle};
use crate::ui::{self, Palette};
use rune::tok::{self, type_};
use rune::{AppSpec, col, el, row, text, text_input, Cx, El, ImageCache, ScrollSpec, TextEdit, Tx, Waker};

pub struct MainWin {
    pub shared: SharedHandle,
    pub console_open: bool,
    pub console_filter: TextEdit,
    pub cache: Option<ImageCache>,
    pub dialog: Option<crate::dialogs::Dialog>,
    pub last_revision: u64,
    pub dark: bool,
}

impl MainWin {
    pub fn new(shared: SharedHandle) -> MainWin {
        MainWin {
            shared,
            console_open: false,
            console_filter: TextEdit::new(""),
            cache: None,
            dialog: None,
            last_revision: 0,
            dark: true,
        }
    }

    fn poll(s: &mut MainWin, _clock: f64, tx: &mut Tx) -> bool {
        let (revision, any_running, toast_expired) = {
            let shared = state::lock(&s.shared);
            (
                shared.revision,
                shared.any_running(),
                shared
                    .toast
                    .as_ref()
                    .map(|(_, at)| at.elapsed().as_secs() > 8)
                    .unwrap_or(false),
            )
        };
        if toast_expired {
            let mut shared = state::lock(&s.shared);
            shared.toast = None;
            shared.touch();
        }
        if any_running {
            tx.wake_after(std::time::Duration::from_millis(250));
        }
        let changed = revision != s.last_revision || toast_expired;
        s.last_revision = revision;
        changed
    }

    fn setup(s: &mut MainWin, waker: Waker) {
        s.cache = Some(ImageCache::new(waker.clone()));
        state::lock(&s.shared).register_waker(waker);
        Shared::start_manifest_fetch(&s.shared);
        Shared::start_news_fetch(&s.shared);
    }
}

pub fn spec(shared: SharedHandle) -> AppSpec<MainWin> {
    AppSpec {
        setup: Some(MainWin::setup),
        poll: Some(MainWin::poll),
        ..AppSpec::new("prism-rs", (1000.0, 640.0), move || unreachable!(), view)
    }
}

/// The app boot uses `App::init`, so `spec` only carries the fn pointers.
pub fn app(shared: SharedHandle) -> rune::App<MainWin> {
    let mut spec = spec(shared.clone());
    spec.init = || unreachable!();
    rune::App::new(spec).init(move || MainWin::new(shared))
}

fn palette_for(s: &MainWin, cx: &Cx<MainWin>) -> Palette {
    let paths = state::lock(&s.shared).paths.clone();
    ui::palette(ui::system_dark(&paths, cx.system_dark()), &paths)
}

pub fn view(s: &MainWin, cx: &mut Cx<MainWin>) -> El {
    let p = palette_for(s, cx);
    let mut layer = Vec::new();
    let body = col()
        .key("main")
        .w_full()
        .h_full()
        .fill(p.window)
        .child(toolbar(s, &p))
        .child(
            row()
                .key("center")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .child(instance_grid(s, &p))
                .child(instance_sidebar(s, &p)),
        )
        .child(console_panel(s, &p))
        .child(news_bar(s, &p))
        .child(status_bar(s, &p));

    if let Some(dialog) = &s.dialog {
        crate::dialogs::build(dialog, s, &p, &mut layer);
    }
    rune_kit::root(body, layer)
}

// -- toolbar ---------------------------------------------------------------

fn toolbar(s: &MainWin, p: &Palette) -> El {
    let locale = state::lock(&s.shared).locale;
    let accounts_label = {
        let shared = state::lock(&s.shared);
        match shared.accounts.active_account() {
            Some(acc) => format!("👤 {}", acc.player_name),
            None => locale.text("Accounts").to_owned(),
        }
    };
    row()
        .key("main-toolbar")
        .w_full()
        .h(40.0)
        .px(8.0)
        .gap(4.0)
        .center_y()
        .fill(p.panel)
        .border_sides([0.0, 0.0, 1.0, 0.0], p.border)
        .child(ui::button("add-instance", locale.text("Add Instance"), p, true, |s: &mut MainWin| {
            s.dialog = Some(crate::dialogs::Dialog::create_instance());
        }))
        .child(ui::button("import-instance", locale.text("Import"), p, true, |s: &mut MainWin| {
            s.dialog = Some(crate::dialogs::Dialog::import_path());
        }))
        .child(ui::button("folders", locale.text("Folders"), p, true, |s: &mut MainWin| {
            let dir = state::lock(&s.shared).paths.instances_dir();
            let _ = std::process::Command::new("xdg-open").arg(dir).spawn();
        }))
        .child(ui::button("settings", locale.text("Settings"), p, true, |s: &mut MainWin| {
            crate::settings_window::open(&s.shared);
        }))
        .child(ui::button("accounts", accounts_label, p, true, |s: &mut MainWin| {
            crate::accounts_window::open(&s.shared);
        }))
}

// -- instance grid ----------------------------------------------------------

fn instance_grid(s: &MainWin, p: &Palette) -> El {
    let shared = state::lock(&s.shared);
    let instances: Vec<(String, String, Option<String>, bool)> = shared
        .instances
        .instances
        .iter()
        .map(|i| (i.id.clone(), i.name.clone(), i.group.clone(), i.is_horizon()))
        .collect();
    let selected = shared.selected.clone();
    let icons: Vec<(String, Option<std::path::PathBuf>)> = shared
        .instances
        .instances
        .iter()
        .map(|i| (i.id.clone(), shared.instance_icon_path(i)))
        .collect();
    let running: Vec<String> = instances
        .iter()
        .map(|(id, ..)| id.clone())
        .filter(|id| shared.is_running(id))
        .collect();
    let locale = shared.locale;
    drop(shared);

    if instances.is_empty() {
        return col()
            .key("instance-list")
            .grow(1.0)
            .min_w(0.0)
            .h_full()
            .center()
            .child(
                text(locale.text("Add an instance to get started"))
                    .font(type_::BODY)
                    .color(p.muted_text),
            );
    }

    // Group instances, preserving group order then ungrouped.
    let mut ordered: Vec<(String, Vec<usize>)> = Vec::new();
    for (idx, (_, _, group, _)) in instances.iter().enumerate() {
        let key = group.clone().unwrap_or_default();
        match ordered.iter_mut().find(|(g, _)| *g == key) {
            Some((_, list)) => list.push(idx),
            None => ordered.push((key, vec![idx])),
        }
    }

    let mut container = col()
        .key("instance-list")
        .grow(1.0)
        .min_w(0.0)
        .gap(12.0)
        .padding(12.0)
        .scroll(ScrollSpec::default());
    for (group, indices) in ordered {
        if !group.is_empty() {
            container = container.child(
                text(group.clone())
                    .key(format!("group-{group}"))
                    .font(type_::SECTION)
                    .color(p.secondary_text),
            );
        }
        let mut grid = row().key(format!("grid-{group}")).w_full().flex_wrap().gap(8.0);
        for idx in indices {
            let (id, name, _, horizon) = instances[idx].clone();
            let icon = icons.iter().find(|(iid, _)| *iid == id).and_then(|(_, p)| p.clone());
            let is_selected = selected.as_deref() == Some(id.as_str());
            let is_running = running.contains(&id);
            grid = grid.child(instance_tile(s, id, name, icon, horizon, is_selected, is_running, p));
        }
        container = container.child(grid);
    }
    container
}

fn instance_tile(
    s: &MainWin,
    id: String,
    name: String,
    icon_path: Option<std::path::PathBuf>,
    horizon: bool,
    selected: bool,
    running: bool,
    p: &Palette,
) -> El {
    let tile_bg = if selected { p.selection } else { p.panel };
    let id_press = id.clone();
    let id_double = id.clone();

    // Icon: a 64pt image when the instance has one, otherwise a letter tile.
    let icon_el = if let (Some(cache), Some(path)) = (&s.cache, &icon_path) {
        if let Ok(bytes) = std::fs::read(path) {
            let image = cache.load_scaled(bytes, 64.0, 2.0);
            el().size(64.0, 64.0).radius(8.0).clip_soft(0.0).pixels(image.pixels())
        } else {
            letter_tile(&name, running, p)
        }
    } else {
        letter_tile(&name, running, p)
    };

    let mut tile = col()
        .key(format!("tile-{id}"))
        .w(110.0)
        .padding(8.0)
        .gap(4.0)
        .items_center()
        .radius(8.0)
        .fill(tile_bg)
        .hover_fill(p.hover)
        .on_press(move |s: &mut MainWin| {
            let mut shared = state::lock(&s.shared);
            shared.selected = if shared.selected.as_deref() == Some(id_press.as_str()) {
                None
            } else {
                Some(id_press.clone())
            };
            shared.touch();
        })
        .child(icon_el)
        .child(
            text(name.clone())
                .key(format!("tile-name-{id}"))
                .font(type_::LABEL)
                .color(p.text)
                .max_w(100.0)
                .truncate(),
        );
    if horizon {
        tile = tile.child(text("Horizon").font(type_::MONO_CAPTION).color(p.muted_text));
    }
    let _ = id_double;
    tile
}

fn letter_tile(name: &str, running: bool, p: &Palette) -> El {
    let letter = if running {
        "▶".to_string()
    } else {
        name.chars()
            .next()
            .map(|c| c.to_uppercase().to_string())
            .unwrap_or_else(|| "?".to_string())
    };
    el().size(64.0, 64.0)
        .radius(8.0)
        .fill(p.success_bg)
        .center()
        .child(text(letter).font(rune::tok::type_::TITLE).color(p.success))
}

// -- sidebar ----------------------------------------------------------------

fn instance_sidebar(s: &MainWin, p: &Palette) -> El {
    let shared = state::lock(&s.shared);
    let locale = shared.locale;
    let selected = shared.selected.clone();
    let inst = selected
        .as_deref()
        .and_then(|id| shared.instances.get(id))
        .cloned();
    let enabled = inst.is_some();
    let horizon = inst.as_ref().is_some_and(|i| i.is_horizon());
    let is_running = selected
        .as_deref()
        .map(|id| shared.is_running(id))
        .unwrap_or(false);
    let name = inst.as_ref().map(|i| i.name.clone()).unwrap_or_default();
    let group = inst.as_ref().and_then(|i| i.group.clone()).unwrap_or_default();
    drop(shared);

    let launch_id = selected.clone();
    let kill_id = selected.clone();
    let edit_id = selected.clone();
    let folder_id = selected.clone();

    let mut side = col()
        .key("instance-sidebar")
        .w(232.0)
        .h_full()
        .padding(8.0)
        .gap(4.0)
        .fill(p.panel)
        .border_sides([0.0, 0.0, 0.0, 1.0], p.border)
        .scroll(ScrollSpec::default())
        .child(
            text(if name.is_empty() { locale.text("No selection").to_owned() } else { name })
                .key("sidebar-name")
                .font(type_::TITLE)
                .color(p.text)
                .truncate(),
        )
        .child(
            text(if group.is_empty() { locale.text("No group").to_owned() } else { group })
                .font(type_::MONO_CAPTION)
                .color(p.muted_text),
        )
        .child(ui::h_separator(p))
        .child(ui::sidebar_button("launch", locale.text("Launch"), p, enabled && !is_running, move |s: &mut MainWin| {
            if let Some(id) = &launch_id {
                Shared::start_launch(&s.shared, id);
            }
        }));
    if !horizon {
        let qp_id = selected.clone();
        side = side.child(ui::sidebar_button("quick-play", locale.text("Quick Play…"), p, enabled && !is_running, move |s: &mut MainWin| {
            if let Some(id) = &qp_id {
                s.dialog = Some(crate::dialogs::Dialog::quick_play(id.clone()));
            }
        }));
        side = side.child(ui::sidebar_button("kill", locale.text("Kill"), p, is_running, move |s: &mut MainWin| {
            if let Some(id) = &kill_id {
                state::lock(&s.shared).kill_instance(id);
            }
        }));
    }
    side = side
        .child(ui::h_separator(p))
        .child(ui::sidebar_button("edit", locale.text("Edit"), p, enabled, move |s: &mut MainWin| {
            if let Some(id) = &edit_id {
                crate::instance_window::open(&s.shared, id);
            }
        }))
        .child(ui::sidebar_button("rename", locale.text("Rename"), p, enabled, move |s: &mut MainWin| {
            let _ = s;
        }))
        .child(ui::sidebar_button("change-group", locale.text("Change Group"), p, enabled, move |s: &mut MainWin| {
            let _ = s;
        }))
        .child(ui::sidebar_button("view-folder", locale.text("View Folder"), p, enabled, move |s: &mut MainWin| {
            if let Some(id) = &folder_id {
                let shared = state::lock(&s.shared);
                if let Some(inst) = shared.instances.get(id) {
                    let _ = std::process::Command::new("xdg-open").arg(inst.game_root()).spawn();
                }
            }
        }));
    side
}

// -- console ----------------------------------------------------------------

fn console_panel(s: &MainWin, p: &Palette) -> El {
    let shared = state::lock(&s.shared);
    let locale = shared.locale;
    let selected = shared.selected.clone();
    let log_lines: Vec<String> = selected
        .as_deref()
        .and_then(|id| shared.running.get(id))
        .map(|r| state::log_lock(&r.log).clone())
        .unwrap_or_default();
    drop(shared);

    if !s.console_open {
        return el().key("console-closed").h(0.0).w(0.0);
    }
    let filter = s.console_filter.text.clone();
    let mut list = col().key("console-log").gap(1.0);
    for line in log_lines.iter().rev().take(500).rev() {
        if !filter.is_empty() && !line.to_lowercase().contains(&filter.to_lowercase()) {
            continue;
        }
        list = list.child(
            text(line.clone())
                .font(type_::MONO_CAPTION)
                .color(p.secondary_text),
        );
    }
    col()
        .key("console")
        .w_full()
        .h(180.0)
        .fill(p.base)
        .border_sides([1.0, 0.0, 0.0, 0.0], p.border)
        .child(
            row()
                .key("console-header")
                .w_full()
                .h(28.0)
                .px(8.0)
                .gap(8.0)
                .center_y()
                .child(text(locale.text("Minecraft Log")).font(type_::LABEL).color(p.text))
                .child(
                    text_input(&s.console_filter, type_::LABEL)
                        .key("console-filter")
                        .placeholder(locale.text("Filter"), p.muted_text)
                        .on_edit(|s: &mut MainWin| &mut s.console_filter),
                ),
        )
        .child(
            list.scroll(ScrollSpec::stick_bottom())
                .grow(1.0)
                .min_h(0.0)
                .w_full()
                .px(8.0),
        )
}

// -- news + status bars ------------------------------------------------------

fn news_bar(s: &MainWin, p: &Palette) -> El {
    let shared = state::lock(&s.shared);
    let locale = shared.locale;
    let headline = shared
        .news
        .first()
        .map(|n| n.title.clone())
        .unwrap_or_else(|| locale.text("News").to_owned());
    drop(shared);
    row()
        .key("news-bar")
        .w_full()
        .h(24.0)
        .px(8.0)
        .center_y()
        .fill(p.panel)
        .border_sides([1.0, 0.0, 0.0, 0.0], p.border)
        .child(text(headline).font(type_::MONO_CAPTION).color(p.secondary_text).truncate())
}

fn status_bar(s: &MainWin, p: &Palette) -> El {
    let shared = state::lock(&s.shared);
    let description = shared.status_description();
    let toast = shared.toast.as_ref().map(|(t, _)| t.clone());
    drop(shared);
    let mut bar = row()
        .key("status-bar")
        .w_full()
        .h(24.0)
        .px(8.0)
        .center_y()
        .gap(8.0)
        .fill(p.panel)
        .border_sides([1.0, 0.0, 0.0, 0.0], p.border)
        .child(text(description).font(type_::MONO_CAPTION).color(p.secondary_text).grow(1.0).truncate());
    if let Some(toast) = toast {
        bar = bar.child(text(toast).font(type_::MONO_CAPTION).color(p.warning).truncate());
    }
    bar
}
