//! Main window: the launcher shell.
//!
//! Layout mirrors PrismLauncher's `MainWindow.ui`:
//! - top main toolbar (Add Instance | Import | pack imports, Folders, Skins,
//!   Tools, Settings, Help | Check for Updates | Accounts)
//! - central instance view (grouped icon grid + search) with a right-side
//!   instance toolbar (Launch, Kill, Edit, Copy, Export, ...)
//! - bottom news bar, status bar and a live console panel.

mod about;
mod cat;
mod dnd;
mod accounts;
mod folders;
mod help;
mod prompts;
mod shortcuts;

use crate::state::{self, Shared, SharedHandle};
use crate::ui::{self, Palette};
use rune::tok::type_;
use rune::{col, el, row, text, text_input, AppSpec, Color, Cx, El, ImageCache, ScrollSpec, TextEdit, Tx, Waker};

pub struct MainWin {
    pub shared: SharedHandle,
    pub console_open: bool,
    pub console_filter: TextEdit,
    /// Instance grid search filter.
    pub search: TextEdit,
    pub cache: Option<ImageCache>,
    pub dialog: Option<crate::dialogs::Dialog>,
    /// One-field/multi-field prompts owned by this window (rename, group,
    /// copy, export, cache clearing).
    pub prompt: Option<prompts::Prompt>,
    /// Help dropdown menu state.
    pub help_open: bool,
    /// Folders dropdown menu state.
    pub folders_open: bool,
    /// Accounts dropdown menu state.
    pub accounts_open: bool,
    /// Collapsed instance groups in the grid.
    pub collapsed_groups: std::collections::HashSet<String>,
    /// The cat toggle (upstream `TheCat` setting); persisted in launcher settings.
    pub cat_on: bool,
    /// Cached decoded cat image, loaded once in setup.
    pub cat_visual: Option<cat::CatVisual>,
    /// True for detailed rows, false for the icon grid (persisted).
    pub list_view: bool,
    /// Window-space layout rectangles of tiles/group headers, refreshed during view.
    pub layout_rects: std::cell::RefCell<dnd::LayoutRects>,
    /// Active in-window tile drag.
    pub tile_drag: Option<dnd::TileDrag>,
    /// Close confirmation shown while one or more instances are running.
    pub close_prompt: bool,
    /// Export-format dropdown state.
    pub export_options_open: bool,
    /// Launch-options (profiler) dropdown state and the last computed
    /// per-tool validity, keyed by the selected instance id.
    pub launch_options_open: bool,
    pub launch_tools: Option<(String, bool, bool)>,
    /// News bar rotation state.
    pub news_index: usize,
    pub news_dismissed: bool,
    /// About dialog: `Some(tab)` while open.
    pub about_tab: Option<usize>,
    /// Theme catalog warnings shown under the toolbar (loaded once).
    pub warnings: Vec<String>,
    pub last_revision: u64,
}

impl MainWin {
    pub fn new(shared: SharedHandle) -> MainWin {
        MainWin {
            shared,
            console_open: false,
            console_filter: TextEdit::new(""),
            search: TextEdit::new(""),
            cache: None,
            dialog: None,
            prompt: None,
            help_open: false,
            folders_open: false,
            accounts_open: false,
            collapsed_groups: std::collections::HashSet::new(),
            cat_on: false,
            cat_visual: None,
            list_view: false,
            layout_rects: std::cell::RefCell::new(std::collections::HashMap::new()),
            tile_drag: None,
            close_prompt: false,
            export_options_open: false,
            launch_options_open: false,
            launch_tools: None,
            news_index: 0,
            news_dismissed: false,
            about_tab: None,
            warnings: Vec::new(),
            last_revision: 0,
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
        {
            let mut shared = state::lock(&s.shared);
            let settings = prism_core::settings::Settings::load(&shared.paths.global_config());
            s.cat_on = settings.get_bool("TheCat", false);
            s.list_view = settings.get_or("InstanceViewMode", "icon") == "list";
            if let Some(cache) = &s.cache {
                if settings.get_bool("EnableCat", true) {
                    s.cat_visual = Some(cat::load(cache, &shared.paths));
                }
            }
            shared.register_waker(waker);
            s.warnings = prism_core::themes::ThemeCatalog::load(&shared.paths).warnings;
        }
        Shared::start_manifest_fetch(&s.shared);
        Shared::start_news_fetch(&s.shared);
        Shared::start_update_check(&s.shared);
    }
}

pub fn spec(_shared: SharedHandle) -> AppSpec<MainWin> {
    AppSpec {
        setup: Some(MainWin::setup),
        poll: Some(MainWin::poll),
        on_key: Some(shortcuts::on_key),
        ..AppSpec::new("Spectra Launcher", (1000.0, 640.0), move || unreachable!(), view)
    }
}

/// The app boot uses `App::init`, so `spec` only carries the fn pointers.
pub fn app(shared: SharedHandle) -> rune::App<MainWin> {
    let mut spec = spec(shared.clone());
    spec.init = || unreachable!();
    rune::App::new(spec)
        .init(move || MainWin::new(shared))
        .on_close_request(close_request)
}

fn theme(s: &MainWin, cx: &Cx<MainWin>) -> (bool, Palette) {
    let paths = state::lock(&s.shared).paths.clone();
    let dark = ui::system_dark(&paths, cx.system_dark());
    (dark, ui::palette(dark, &paths))
}

/// Open a URL in the system browser. RUNE-PORT: GPUI's `cx.open_url` maps to
/// `xdg-open`, matching the folder buttons already in this window.
fn open_url(url: &str) {
    let _ = std::process::Command::new("xdg-open").arg(url).spawn();
}

/// Persist one global launcher setting. Settings writes are user-event work,
/// never frame-loop work; errors surface as launcher toasts.
fn save_global_setting(s: &mut MainWin, key: &str, value: impl Into<String>) {
    let paths = state::lock(&s.shared).paths.clone();
    let path = paths.global_config();
    let mut settings = prism_core::settings::Settings::load(&path);
    settings.set(key, value);
    if let Err(error) = settings.save(&path) {
        let mut shared = state::lock(&s.shared);
        shared.toast = Some((format!("Could not save settings: {error}"), std::time::Instant::now()));
        shared.touch();
    }
}


fn close_request(s: &mut MainWin, _tx: &mut Tx) -> rune::CloseResponse {
    if !state::lock(&s.shared).any_running() {
        return rune::CloseResponse::Close;
    }
    s.close_prompt = true;
    rune::CloseResponse::Defer
}

fn close_prompt_cancel(s: &mut MainWin) {
    s.close_prompt = false;
}

fn close_button(
    key: &'static str,
    label: &'static str,
    p: &Palette,
    on_press: impl Fn(&mut MainWin, &mut Tx) + 'static,
) -> El {
    row()
        .key(key)
        .role("button")
        .label(label)
        .h(28.0)
        .px(10.0)
        .center()
        .radius(6.0)
        .fill(p.panel)
        .border(1.0, p.border)
        .hover_fill(p.hover)
        .press_fill(p.press)
        .on_press_tx(on_press)
        .child(text(label).font(type_::LABEL).color(p.text))
}

fn close_prompt_content(s: &MainWin, p: &Palette) -> El {
    let running = {
        let shared = state::lock(&s.shared);
        shared
            .running
            .keys()
            .filter(|id| shared.is_running(id))
            .cloned()
            .collect::<Vec<_>>()
    };
    let count = running.len();
    col()
        .key("close-running-prompt")
        .gap(10.0)
        .child(text("Instances are still running").font(type_::TITLE).color(p.text))
        .child(
            text(format!(
                "{count} instance{} still running. What should happen when the launcher closes?",
                if count == 1 { " is" } else { "s are" }
            ))
            .font(type_::BODY)
            .color(p.secondary_text),
        )
        .child(
            row()
                .key("close-running-buttons")
                .w_full()
                .gap(8.0)
                .justify_end()
                .child(close_button("close-cancel", "Cancel", p, |s: &mut MainWin, _| {
                    s.close_prompt = false;
                }))
                .child(close_button("close-keep", "Keep Running", p, |s: &mut MainWin, tx| {
                    s.close_prompt = false;
                    tx.close_window();
                }))
                .child(close_button("close-kill", "Kill and Close", p, move |s: &mut MainWin, tx| {
                    {
                        let mut shared = state::lock(&s.shared);
                        for id in &running {
                            shared.kill_instance(id);
                        }
                    }
                    s.close_prompt = false;
                    tx.close_window();
                })),
        )
}

pub fn view(s: &MainWin, cx: &mut Cx<MainWin>) -> El {
    let (dark, p) = theme(s, cx);
    let kit = ui::kit(dark, &p);
    let mut layer = Vec::new();

    let launch_options = launch_options_menu(s, &p, &kit, &mut layer);
    let export_options = export_options_menu(s, &p, &kit, &mut layer);
    let toolbar_el = toolbar(s, &p, &kit, &mut layer);

    let mut body = col()
        .key("main")
        .w_full()
        .h_full()
        .fill(p.window)
        .accepts_files(|path: &std::path::Path| dnd::is_modpack(path))
        .on_drop_files(|s: &mut MainWin, files, _tx| {
            if let Some(path) = dnd::first_modpack(files) {
                s.dialog = Some(crate::dialogs::Dialog::ImportPath(
                    crate::dialogs::ImportPath::with_path(path.to_string_lossy().into_owned()),
                ));
            }
        })
        .child(toolbar_el);
    for warning in &s.warnings {
        body = body.child(
            text(warning.clone())
                .key(format!("warning-{warning}"))
                .font(type_::LABEL)
                .color(p.warning)
                .w_full()
                .px(12.0)
                .py(4.0)
                .fill(p.panel),
        );
    }
    body = body
        .child(
            row()
                .key("center")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .child(instance_grid(s, &p, cx))
                .child(instance_sidebar(s, &p, launch_options, export_options)),
        )
        .child(console_panel(s, &p))
        .child(news_bar(s, &p))
        .child(status_bar(s, &p));

    // Toast: floating bottom-left, above the bottom bars.
    let toast = {
        let shared = state::lock(&s.shared);
        shared.toast.clone()
    };
    if let Some((message, _)) = toast {
        body = body.child(
            col()
                .key("toast")
                .pin(Some(16.0), None, None, Some(64.0))
                .h_fit()
                .max_w(420.0)
                .px(14.0)
                .py(10.0)
                .radius(18.0)
                .continuous_corners()
                .fill(p.success_bg)
                .border(1.0, p.success.alpha(0.45))
                .shadow(2.0, 10.0, p.shadow.alpha(0.18))
                .child(text(message).font(type_::LABEL).color(p.text)),
        );
    }

    if let Some(dialog) = &s.dialog {
        crate::dialogs::build(dialog, s, &p, &mut layer);
    }
    if let Some(prompt) = &s.prompt {
        let content = prompts::content(prompt, s, &p, &kit);
        let width = if prompt.kind == prompts::PromptKind::Export { 460.0 } else { 400.0 };
        layer.push(ui::modal_backdrop::<MainWin>(content, &p, width, prompts::close));
    }
    if let Some(tab) = s.about_tab {
        let _ = tab;
        let content = about::content(s, &p);
        layer.push(ui::modal_backdrop::<MainWin>(content, &p, 560.0, about::close));
    }
    if s.close_prompt {
        let content = close_prompt_content(s, &p);
        layer.push(ui::modal_backdrop::<MainWin>(content, &p, 430.0, close_prompt_cancel));
    }
    rune_kit::root(body, layer)
}

// -- toolbar ---------------------------------------------------------------

fn toolbar(s: &MainWin, p: &Palette, kit: &rune_kit::Kit, layer: &mut Vec<El>) -> El {
    let locale = state::lock(&s.shared).locale;
    let folders_trigger = folders::menu(s, p, kit, layer);
    let help_trigger = help::menu(s, p, kit, layer);
    let accounts_trigger = accounts::menu(s, p, kit, layer);
    let search_input = row()
        .key("instance-search-shell")
        .w(176.0)
        .h(34.0)
        .px(10.0)
        .center_y()
        .gap(6.0)
        .radius(17.0)
        .continuous_corners()
        .fill(p.surface_high)
        .hover_fill(p.surface_highest)
        .child(rune::icon(&crate::icons::SEARCH, 14.0).color(p.secondary_text))
        .child(
            text_input(&s.search, type_::LABEL)
                .key("instance-search")
                .label(locale.text("Search instances"))
                .placeholder(locale.text("Search instances"), p.muted_text)
                .on_edit(|s: &mut MainWin| &mut s.search)
                .grow(1.0)
                .min_w(0.0),
        );
    row()
        .key("main-toolbar")
        .w_full()
        .h(58.0)
        .px(12.0)
        .gap(6.0)
        .center_y()
        .fill(p.surface_low)
        .child(
            row()
                .key("brand")
                .h(38.0)
                .px(4.0)
                .center_y()
                .gap(8.0)
                .child(
                    el()
                        .size(32.0, 32.0)
                        .radius(13.0)
                        .continuous_corners()
                        .linear_gradient(0.8, [(0.0, p.accent), (1.0, p.secondary)])
                        .center()
                        .child(text("S").font(type_::TITLE).color(p.on_accent)),
                )
                .child(text("Spectra").font(type_::TITLE).color(p.text)),
        )
        .child(ui::primary_button("add-instance", Some(&crate::icons::PLUS), locale.text("Add Instance"), p, true, |s: &mut MainWin| {
            s.dialog = Some(crate::dialogs::Dialog::create_instance());
        }))
        .child(folders_trigger)
        .child(ui::icon_button("settings", &crate::icons::SETTINGS, locale.text("Settings"), p, true, |s: &mut MainWin| {
            crate::settings_window::open(&s.shared);
        }))
        .child(help_trigger)
        .child(
            // Upstream `actionCAT`; `EnableCat` is the hidden availability setting.
            row()
                .key("cat")
                .role("button")
                .label("Meow")
                .help("It's a fluffy kitty :3")
                .size(34.0, 34.0)
                .center()
                .radius(17.0)
                .continuous_corners()
                .fill(if s.cat_on { p.tertiary_container } else { Color::TRANSPARENT })
                .hover_fill(p.hover)
                .press_fill(p.press)
                .on_press(|s: &mut MainWin| {
                    s.cat_on = !s.cat_on;
                    save_global_setting(s, "TheCat", if s.cat_on { "true" } else { "false" });
                })
                .child(rune::icon(&crate::icons::CAT, 16.0).color(if s.cat_on { p.on_tertiary_container } else { p.secondary_text })),
        )
        .child(
            row()
                .key("view-mode")
                .role("button")
                .label(if s.list_view { "List view" } else { "Icon view" })
                .help("Toggle detailed list view")
                .size(34.0, 34.0)
                .center()
                .radius(17.0)
                .continuous_corners()
                .fill(if s.list_view { p.accent_container } else { Color::TRANSPARENT })
                .hover_fill(p.hover)
                .press_fill(p.press)
                .on_press(|s: &mut MainWin| {
                    s.list_view = !s.list_view;
                    save_global_setting(s, "InstanceViewMode", if s.list_view { "list" } else { "icon" });
                })
                .child(rune::icon(&crate::icons::LAYERS, 16.0).color(if s.list_view { p.on_accent_container } else { p.secondary_text })),
        )
        .child(el().grow(1.0).h(1.0))
        .child(search_input)
        .child(accounts_trigger)
}

// -- instance grid ----------------------------------------------------------

fn instance_grid(s: &MainWin, p: &Palette, cx: &mut Cx<MainWin>) -> El {
    s.layout_rects.borrow_mut().clear();
    let shared = state::lock(&s.shared);
    let filter = s.search.text.trim().to_lowercase();
    let instances: Vec<(String, String, Option<String>, &'static str)> = shared
        .instances
        .instances
        .iter()
        .filter(|i| {
            filter.is_empty()
                || i.name.to_lowercase().contains(&filter)
                || i.group.as_deref().is_some_and(|g| g.to_lowercase().contains(&filter))
        })
        .map(|i| (i.id.clone(), i.name.clone(), i.group.clone(), i.kind_label()))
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
    let group_order: std::collections::HashMap<String, Vec<String>> = shared
        .instances
        .groups
        .groups
        .iter()
        .map(|(name, group)| (name.clone(), group.instances.clone()))
        .collect();
    let locale = shared.locale;
    drop(shared);

    // InstanceList itself is alphabetical for stable scanning. The view applies
    // the persisted per-group order from instgroups.json, which is what tile
    // dragging edits; ids absent from that list keep their alphabetical place.

    let mut column = col()
        .key("instance-list")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .fill(p.window)
        .linear_gradient(1.57, [(0.0, p.window), (1.0, p.surface_low)])
        .accepts_files(|path: &std::path::Path| dnd::is_modpack(path))
        .on_drop_files(|s: &mut MainWin, files, _tx| {
            if let Some(path) = dnd::first_modpack(files) {
                s.dialog = Some(crate::dialogs::Dialog::ImportPath(
                    crate::dialogs::ImportPath::with_path(path.to_string_lossy().into_owned()),
                ));
            }
        });

    if instances.is_empty() {
        let welcome = filter.is_empty();
        return column.child(
            col()
                .key("instance-empty")
                .grow(1.0)
                .min_h(0.0)
                .w_full()
                .center()
                .child(
                    col()
                        .key("empty-card")
                        .w(340.0)
                        .padding(28.0)
                        .gap(12.0)
                        .items_center()
                        .radius(32.0)
                        .continuous_corners()
                        .fill(p.surface_high)
                        .border(1.0, p.outline_variant)
                        .shadow(2.0, 14.0, p.shadow.alpha(0.16))
                        .child(
                            el()
                                .size(72.0, 72.0)
                                .radius(26.0)
                                .continuous_corners()
                                .linear_gradient(0.8, [(0.0, p.accent), (1.0, p.secondary)])
                                .center()
                                .child(rune::icon(if welcome { &crate::icons::PLUS } else { &crate::icons::SEARCH }, 30.0).color(p.on_accent)),
                        )
                        .child(
                            text(if welcome { locale.text("Build your library").to_owned() } else { locale.text("No instances match").to_owned() })
                                .font(type_::TITLE)
                                .color(p.text),
                        )
                        .child(
                            text(if welcome {
                                locale.text("Click \"Add Instance\" to create your first Spectra instance.").to_owned()
                            } else {
                                locale.text("Try a different search or clear the filter.").to_owned()
                            })
                            .font(type_::BODY)
                            .color(p.secondary_text),
                        ),
                ),
        );
    }

    // Group instances, preserving first-seen group order then ungrouped.
    let mut ordered: Vec<(String, Vec<usize>)> = Vec::new();
    for (idx, (_, _, group, _)) in instances.iter().enumerate() {
        let key = group.clone().unwrap_or_default();
        match ordered.iter_mut().find(|(g, _)| *g == key) {
            Some((_, list)) => list.push(idx),
            None => ordered.push((key, vec![idx])),
        }
    }
    for (group, indices) in &mut ordered {
        if let Some(order) = group_order.get(group) {
            indices.sort_by_key(|idx| {
                let id = &instances[*idx].0;
                order.iter().position(|entry| entry == id).unwrap_or(usize::MAX / 2)
            });
        }
    }

    let mut container = col()
        .key("instance-scroll")
        .grow(1.0)
        .min_h(0.0)
        .w_full()
        .gap(18.0)
        .padding(16.0)
        .scroll(ScrollSpec::default());
    for (group, indices) in ordered {
        let label = if group.is_empty() { locale.text("Ungrouped").to_owned() } else { group.clone() };
        let collapsed = s.collapsed_groups.contains(&group);
        let group_key = format!("group-{group}");
        if let Some(rect) = cx.window_layout(&group_key) {
            s.layout_rects.borrow_mut().insert(group_key.clone(), rect);
        }
        let g2 = group.clone();
        let count = indices.len();
        container = container.child(
            row()
                .key(group_key)
                .role("button")
                .label(label.clone())
                .w_full()
                .h(30.0)
                .px(8.0)
                .gap(7.0)
                .center_y()
                .radius(15.0)
                .continuous_corners()
                .hover_fill(p.hover)
                .press_fill(p.press)
                .on_press(move |s: &mut MainWin| {
                    if !s.collapsed_groups.remove(&g2) {
                        s.collapsed_groups.insert(g2.clone());
                    }
                })
                .child(
                    rune::icon(if collapsed { &crate::icons::CHEVRON_RIGHT } else { &crate::icons::CHEVRON_DOWN }, 14.0)
                        .font(type_::LABEL)
                        .color(p.accent),
                )
                .child(text(label).font(type_::SECTION).color(p.text))
                .child(ui::chip(format!("group-count-{group}"), count.to_string(), p.accent_container, p.on_accent_container))
                .child(el().grow(1.0).h(1.0).fill(p.outline_variant)),
        );
        if collapsed {
            continue;
        }
        if s.list_view {
            let mut rows = col().key(format!("list-{group}")).w_full().gap(2.0);
            for idx in indices {
                let (id, name, group_name, kind) = instances[idx].clone();
                let icon = icons.iter().find(|(iid, _)| *iid == id).and_then(|(_, p)| p.clone());
                let is_selected = selected.as_deref() == Some(id.as_str());
                let is_running = running.contains(&id);
                rows = rows.child(instance_row(s, cx, id, name, group_name, icon, kind, is_selected, is_running, p));
            }
            container = container.child(rows);
        } else {
            let mut grid = row().key(format!("grid-{group}")).w_full().flex_wrap().gap(10.0);
            for idx in indices {
                let (id, name, _, kind) = instances[idx].clone();
                let icon = icons.iter().find(|(iid, _)| *iid == id).and_then(|(_, p)| p.clone());
                let is_selected = selected.as_deref() == Some(id.as_str());
                let is_running = running.contains(&id);
                grid = grid.child(instance_tile(s, cx, id, name, icon, kind, is_selected, is_running, p));
            }
            container = container.child(grid);
        }
    }

    let mut content = col().key("instance-content").grow(1.0).min_h(0.0).w_full();
    if s.cat_on {
        if let Some(cat) = &s.cat_visual {
            let cat_el = if cat.fit == "fill" || cat.fit == "stretch" {
                let base = el()
                    .key("cat-background")
                    .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0));
                if cat.fit == "fill" {
                    base.pixels_fit(cat.image.pixels(), rune::SurfaceFit::Fill)
                } else {
                    base.pixels(cat.image.pixels())
                }
            } else {
                let (width, height) = cat
                    .image
                    .intrinsic_size()
                    .map(|[w, h]| {
                        let scale = (256.0 / w.max(1.0)).min(1.0);
                        (w * scale, h * scale)
                    })
                    .unwrap_or((192.0, 168.0));
                el()
                    .key("cat-background")
                    .pin(None, None, Some(18.0), Some(18.0))
                    .size(width, height)
                    .pixels_fit(cat.image.pixels(), rune::SurfaceFit::Fit)
            };
            content = content.child(cat_el.pixels_tint(p.text).opacity(cat.opacity));
        }
    }
    column
        .child(
            el()
                .key("ambient-primary")
                .pin(None, Some(10.0), Some(10.0), None)
                .size(300.0, 190.0)
                .radius(95.0)
                .radial_gradient([0.5, 0.5], [150.0, 95.0], [(0.0, p.accent.alpha(0.11)), (1.0, p.accent.alpha(0.0))]),
        )
        .child(
            el()
                .key("ambient-secondary")
                .pin(Some(40.0), None, None, Some(30.0))
                .size(260.0, 170.0)
                .radius(85.0)
                .radial_gradient([0.5, 0.5], [130.0, 85.0], [(0.0, p.secondary.alpha(0.09)), (1.0, p.secondary.alpha(0.0))]),
        )
        .child(content.child(container))
}

fn instance_row(
    s: &MainWin,
    cx: &mut Cx<MainWin>,
    id: String,
    name: String,
    group: Option<String>,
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
    let icon_el = match (&s.cache, &icon_path) {
        (Some(cache), Some(path)) => {
            let image = cache.file(path, 20.0, 2.0);
            el().size(20.0, 20.0).radius(4.0).clip_soft(0.0).fill(p.panel).pixels(image.pixels())
        }
        _ => el().size(28.0, 28.0).radius(11.0).continuous_corners().fill(p.secondary_container).center()
            .child(text(name.chars().next().unwrap_or('?').to_uppercase().to_string()).font(type_::MONO_CAPTION).color(p.on_secondary_container)),
    };
    instance_interactive_row(
        key,
        id,
        selected,
        running,
        p,
        row()
            .w_full()
            .h(40.0)
            .px(8.0)
            .gap(10.0)
            .center_y()
            .child(icon_el)
            .child(text(name).font(type_::LABEL).color(if selected { p.on_accent_container } else { p.text }).w(220.0).truncate())
            .child(text(group.unwrap_or_else(|| "-".into())).font(type_::MONO_CAPTION).color(p.secondary_text).w(130.0).truncate())
            .child(text(kind).font(type_::MONO_CAPTION).color(p.muted_text).grow(1.0)),
    )
}

fn instance_interactive_row(key: String, id: String, selected: bool, running: bool, p: &Palette, content: El) -> El {
    let tile_bg = if selected { p.accent_container } else { p.surface_high };
    let id_press = id.clone();
    let id_open = id.clone();
    let id_drag = id.clone();
    ui::tactile(
        content
            .key(key)
            .radius(16.0)
            .continuous_corners()
            .fill(tile_bg)
            .border(1.0, if running { p.success } else if selected { p.accent } else { p.outline_variant })
            .hover_fill(if selected { p.accent_container.mix(Color::WHITE, 0.04) } else { p.surface_highest })
            .press_fill(if selected { p.accent_container.mix(Color::BLACK, 0.05) } else { p.surface_high.mix(Color::BLACK, 0.04) }),
    )
        .on_press(move |s: &mut MainWin| {
            let mut shared = state::lock(&s.shared);
            shared.selected = if shared.selected.as_deref() == Some(id_press.as_str()) {
                None
            } else {
                Some(id_press.clone())
            };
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

fn handle_tile_drag(s: &mut MainWin, id: &str, drag: &mut rune::Drag) {
    match drag.phase {
        rune::Phase::Down => {
            let start = {
                let rects = s.layout_rects.borrow();
                rects.get(&format!("tile-{id}")).map(|rect| (rect[0] + drag.x, rect[1] + drag.y))
            };
            if let Some(start) = start {
                s.tile_drag = Some(dnd::TileDrag { id: id.to_string(), start });
            }
        }
        rune::Phase::Move => {}
        rune::Phase::Up => {
            let Some(active) = s.tile_drag.take() else { return };
            if drag.cancelled() || active.id != id {
                return;
            }
            let point = dnd::point(&active, drag);
            let (target_tile, target_group) = {
                let rects = s.layout_rects.borrow();
                (dnd::tile_at(&rects, point).filter(|hit| hit != id), dnd::group_at(&rects, point))
            };
            let result = if let Some(before) = target_tile {
                let group = {
                    let shared = state::lock(&s.shared);
                    shared.instances.get(&before).and_then(|inst| inst.group.clone())
                };
                dnd::move_instance(&s.shared, id, group.as_deref(), Some(&before))
            } else if let Some(group) = target_group {
                let group = if group.is_empty() { None } else { Some(group.as_str()) };
                dnd::move_instance(&s.shared, id, group, None)
            } else {
                Ok(())
            };
            if let Err(error) = result {
                let mut shared = state::lock(&s.shared);
                shared.toast = Some((error, std::time::Instant::now()));
                shared.touch();
            }
        }
    }
}

fn instance_tile(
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
    let tile_bg = if selected { p.accent_container } else { p.surface_high };
    let id_press = id.clone();
    let id_open = id.clone();
    let id_drag = id.clone();

    let icon_el = match (&s.cache, &icon_path) {
        (Some(cache), Some(path)) => {
            let image = cache.file(path, 52.0, 2.0);
            el()
                .size(52.0, 52.0)
                .radius(17.0)
                .continuous_corners()
                .clip_soft(0.0)
                .fill(p.panel)
                .pixels(image.pixels())
        }
        _ => letter_tile(&name, running, p),
    };

    let mut tile = ui::tactile(
        col()
            .key(key)
            .w(112.0)
            .padding(8.0)
            .gap(6.0)
            .items_center()
            .radius(22.0)
            .continuous_corners()
            .fill(tile_bg)
            .border(
                if running || selected { 1.5 } else { 1.0 },
                if running { p.success } else if selected { p.accent } else { p.outline_variant },
            )
            .shadow(1.0, 5.0, p.shadow.alpha(if selected { 0.18 } else { 0.10 }))
            .hover_fill(if selected { p.accent_container.mix(Color::WHITE, 0.04) } else { p.surface_highest })
            .press_fill(if selected { p.accent_container.mix(Color::BLACK, 0.05) } else { p.surface_high.mix(Color::BLACK, 0.04) }),
    )
    .on_press(move |s: &mut MainWin| {
        let mut shared = state::lock(&s.shared);
        shared.selected = if shared.selected.as_deref() == Some(id_press.as_str()) {
            None
        } else {
            Some(id_press.clone())
        };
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
    .child(icon_el)
    .child(
        text(name.clone())
            .key(format!("tile-name-{id}"))
            .font(type_::LABEL)
            .color(if selected { p.on_accent_container } else { p.text })
            .max_w(96.0)
            .truncate(),
    );
    if kind != "Java" {
        tile = tile.child(ui::chip(format!("tile-kind-{id}"), kind, p.secondary_container, p.on_secondary_container));
    }
    tile
}

fn name_hue(name: &str) -> f32 {
    let hash = name.bytes().fold(0u32, |acc, byte| acc.wrapping_mul(31).wrapping_add(byte as u32));
    (hash % 360) as f32
}

/// Generated instance artwork for the default icon: a stable two-tone OKLCH
/// gradient with the instance initial. It is intentionally small and geometric,
/// more like a Material avatar than a fake Minecraft asset.
fn letter_tile(name: &str, running: bool, p: &Palette) -> El {
    letter_tile_sized(name, running, p, 52.0)
}

fn letter_tile_sized(name: &str, running: bool, p: &Palette, size: f32) -> El {
    let hue = name_hue(name);
    let dark = p.window.luminance() < 0.5;
    let hi = rune::oklch(if dark { 0.55 } else { 0.74 }, 0.13, hue);
    let lo = rune::oklch(if dark { 0.34 } else { 0.52 }, 0.15, (hue + 42.0) % 360.0);
    let fg = if dark { rune::oklch(0.96, 0.01, hue) } else { Color::WHITE };
    let tile = el()
        .size(size, size)
        .radius(size * 0.35)
        .continuous_corners()
        .fill(hi)
        .linear_gradient(0.8, [(0.0, hi), (1.0, lo)])
        .shadow(1.0, 4.0, p.shadow.alpha(0.16))
        .center();
    if running {
        tile.child(rune::icon(&crate::icons::PLAY, 28.0).color(fg))
    } else {
        let letter = name.chars()
            .next()
            .map(|c| c.to_uppercase().to_string())
            .unwrap_or_else(|| "?".to_string());
        tile.child(text(letter).font(rune::tok::type_::TITLE).color(fg))
    }
}

// -- sidebar ----------------------------------------------------------------

fn instance_sidebar(s: &MainWin, p: &Palette, launch_options: El, export_options: El) -> El {
    let shared = state::lock(&s.shared);
    let locale = shared.locale;
    let selected = shared.selected.clone();
    let inst = selected
        .as_deref()
        .and_then(|id| shared.instances.get(id))
        .cloned();
    let enabled = inst.is_some();
    let horizon = inst.as_ref().is_some_and(|i| i.is_external());
    let is_running = selected
        .as_deref()
        .map(|id| shared.is_running(id))
        .unwrap_or(false);
    let name = inst.as_ref().map(|i| i.name.clone()).unwrap_or_default();
    let icon_path = inst.as_ref().and_then(|i| shared.instance_icon_path(i));
    drop(shared);

    let edit_id = selected.clone();
    let folder_id = selected.clone();
    let icon_id = selected.clone();
    let group_id = selected.clone();
    let export_id = selected.clone();
    let copy_id = selected.clone();
    let delete_id = selected.clone();
    let shortcut_id = selected.clone();
    let rename_id = selected.clone();

    // -- info header: big clickable instance icon + name, per upstream ------
    let big_icon = {
        let inner: El = match (&s.cache, &icon_path) {
            (Some(cache), Some(path)) => {
                let image = cache.file(path, 80.0, 2.0);
                el().size(80.0, 80.0).center().pixels(image.pixels())
            }
            _ if enabled => letter_tile_sized(&name, is_running, p, 64.0),
            _ => el()
                .size(64.0, 64.0)
                .radius(23.0)
                .continuous_corners()
                .fill(p.surface_highest.alpha(0.55))
                .center()
                .child(rune::icon(&crate::icons::LAYERS, 28.0).color(p.muted_text)),
        };
        ui::tactile(
            row()
                .key("sidebar-icon")
                .role("button")
                .label(locale.text("Change Icon"))
                .w_full()
                .h(104.0)
                .center()
                .radius(24.0)
                .continuous_corners()
                .fill(if enabled { p.surface_high } else { p.surface_high.alpha(0.5) })
                .linear_gradient(0.7, [(0.0, p.accent_container.alpha(0.55)), (1.0, p.surface_high)])
                .border(1.0, if enabled { p.outline_variant } else { p.outline_variant.alpha(0.5) })
                .shadow(1.0, 5.0, p.shadow.alpha(0.12))
                .hover_fill(p.surface_highest)
                .press_fill(p.surface_high),
        )
            .on_press(move |s: &mut MainWin| {
                if let Some(id) = &icon_id {
                    let (inst, icons_dir) = {
                        let shared = state::lock(&s.shared);
                        (shared.instances.get(id).cloned(), shared.paths.icons_dir())
                    };
                    if let Some(inst) = inst {
                        s.dialog = Some(crate::dialogs::Dialog::icon_picker(&inst, &icons_dir));
                    }
                }
            })
            .child(inner)
    };

    let name_label = {
        let rename_id2 = rename_id.clone();
        row()
            .key("sidebar-name")
            .role("button")
            .label(locale.text("Rename"))
            .w_full()
            .h(34.0)
            .center()
            .radius(17.0)
            .continuous_corners()
            .hover_fill(p.hover)
            .press_fill(p.press)
            .on_press(move |s: &mut MainWin| {
                if let Some(id) = &rename_id2 {
                    let current = {
                        let shared = state::lock(&s.shared);
                        shared.instances.get(id).map(|i| i.name.clone()).unwrap_or_default()
                    };
                    if !current.is_empty() {
                        s.prompt = Some(prompts::Prompt::rename(id.clone(), current));
                    }
                }
            })
            .child(
                text(if name.is_empty() { locale.text("No Instance Selected").to_owned() } else { name.clone() })
                    .font(type_::LABEL)
                    .color(if enabled { p.text } else { p.muted_text })
                    .truncate(),
            )
    };

    let mut side = col()
        .key("instance-sidebar")
        .w(216.0)
        .h_full()
        .padding(10.0)
        .gap(7.0)
        .fill(p.surface_low)
        .border_sides([0.0, 0.0, 0.0, 1.0], p.outline_variant)
        .scroll(ScrollSpec::default())
        .child(big_icon)
        .child(name_label)
        .child(
            row()
                .key("sidebar-state")
                .w_full()
                .center()
                .child(if is_running {
                    ui::chip("sidebar-running", locale.text("Running"), p.success_bg, p.success)
                } else if enabled {
                    ui::chip("sidebar-ready", locale.text("Ready"), p.secondary_container, p.on_secondary_container)
                } else {
                    ui::chip("sidebar-none", locale.text("No selection"), p.surface_highest, p.muted_text)
                }),
        )
        .child(el().h(3.0).w_full());

    // Launch split button + Kill
    side = side.child(
        row()
            .key("launch-row")
            .w_full()
            .gap(6.0)
            .child({
                let launch_id = selected.clone();
                let live = enabled && !is_running;
                ui::tactile(
                    row()
                        .key("launch")
                        .role("button")
                        .label(locale.text("Launch"))
                        .grow(1.0)
                        .h(44.0)
                        .px(12.0)
                        .center()
                        .radius(22.0)
                        .continuous_corners()
                        .fill(if live { p.accent } else { p.surface_highest.alpha(0.55) })
                        .hover_fill(if live { p.accent.mix(Color::WHITE, 0.08) } else { p.surface_highest.alpha(0.55) })
                        .press_fill(if live { p.accent.mix(Color::BLACK, 0.10) } else { p.surface_highest.alpha(0.55) })
                        .shadow(1.0, 6.0, p.shadow.alpha(if live { 0.20 } else { 0.0 })),
                )
                    .on_press(move |s: &mut MainWin| {
                        if live {
                            if let Some(id) = &launch_id {
                                s.console_open = true;
                                Shared::start_launch(&s.shared, id);
                            }
                        }
                    })
                    .gap(7.0)
                    .child(rune::icon(&crate::icons::PLAY, 17.0).color(if live { p.on_accent } else { p.muted_text }))
                    .child(
                        text(locale.text("Launch"))
                            .font(type_::TITLE)
                            .color(if live { p.on_accent } else { p.muted_text }),
                    )
            })
            .child(launch_options),
    );
    side = side.child({
        let kill_id = selected.clone();
        ui::icon_sidebar_button("kill", &crate::icons::X, locale.text("Kill"), p, is_running, move |s: &mut MainWin| {
            if let Some(id) = &kill_id {
                state::lock(&s.shared).kill_instance(id);
            }
        })
    });

    side = side
        .child(ui::h_separator(p))
        .child(ui::icon_sidebar_button("edit", &crate::icons::PENCIL, locale.text("Edit"), p, enabled, move |s: &mut MainWin| {
            if let Some(id) = &edit_id {
                crate::instance_window::open(&s.shared, id);
            }
        }))
        .child(ui::icon_sidebar_button("change-group", &crate::icons::LAYERS, locale.text("Change Group"), p, enabled, move |s: &mut MainWin| {
            if let Some(id) = &group_id {
                let current = {
                    let shared = state::lock(&s.shared);
                    shared.instances.get(id).and_then(|i| i.group.clone()).unwrap_or_default()
                };
                s.prompt = Some(prompts::Prompt::change_group(id.clone(), current));
            }
        }))
        .child(ui::icon_sidebar_button("view-folder", &crate::icons::FOLDER_OPEN, locale.text("Folder"), p, enabled, move |s: &mut MainWin| {
            if let Some(id) = &folder_id {
                let shared = state::lock(&s.shared);
                if let Some(inst) = shared.instances.get(id) {
                    let _ = std::process::Command::new("xdg-open").arg(inst.game_root()).spawn();
                }
            }
        }));

    // Export split button: main action = Prism zip, dropdown = format choice.
    if !horizon {
        side = side.child(
            row()
                .key("export-row")
                .w_full()
                .gap(6.0)
                .child({
                    let export_id2 = export_id.clone();
                    ui::tactile(
                        row()
                            .key("export")
                            .role("button")
                            .label(locale.text("Export"))
                            .grow(1.0)
                            .h(36.0)
                            .px(10.0)
                            .center_y()
                            .radius(18.0)
                            .continuous_corners()
                            .fill(if enabled { p.secondary_container } else { p.surface_highest.alpha(0.45) })
                            .hover_fill(if enabled { p.secondary_container.mix(Color::WHITE, 0.06) } else { p.surface_highest.alpha(0.45) })
                            .press_fill(if enabled { p.secondary_container.mix(Color::BLACK, 0.06) } else { p.surface_highest.alpha(0.45) }),
                    )
                        .on_press(move |s: &mut MainWin| {
                            if let Some(id) = &export_id2 {
                                let name = {
                                    let shared = state::lock(&s.shared);
                                    shared.instances.get(id).map(|i| i.name.clone()).unwrap_or_default()
                                };
                                s.prompt = Some(prompts::Prompt::export(id.clone(), name));
                            }
                        })
                        .gap(7.0)
                        .child(rune::icon(&crate::icons::SHARE, 14.0).color(if enabled { p.on_secondary_container } else { p.muted_text }))
                        .child(
                            text(locale.text("Export"))
                                .font(type_::LABEL)
                                .color(if enabled { p.on_secondary_container } else { p.muted_text }),
                        )
                })
                .child(export_options),
        );
        side = side.child(ui::icon_sidebar_button("copy", &crate::icons::COPY, locale.text("Copy"), p, enabled, move |s: &mut MainWin| {
            if let Some(id) = &copy_id {
                let name = {
                    let shared = state::lock(&s.shared);
                    shared.instances.get(id).map(|i| i.name.clone()).unwrap_or_default()
                };
                s.prompt = Some(prompts::Prompt::copy(id.clone(), name));
            }
        }));
    }
    side = side.child(ui::icon_sidebar_button(
        "delete",
        &crate::icons::TRASH,
        if horizon { locale.text("Remove from Prism") } else { locale.text("Delete") },
        p,
        enabled && !(horizon && is_running),
        move |s: &mut MainWin| {
            if let Some(id) = &delete_id {
                s.prompt = Some(prompts::Prompt::delete(id.clone()));
            }
        },
    ));
    #[cfg(target_os = "linux")]
    {
        side = side.child(ui::icon_sidebar_button("shortcut", &crate::icons::LINK, locale.text("Create Shortcut"), p, enabled, move |s: &mut MainWin| {
            if let Some(id) = &shortcut_id {
                let shared = state::lock(&s.shared);
                if let Some(inst) = shared.instances.get(id) {
                    let paths = shared.paths.clone();
                    let locale = shared.locale;
                    let message = match crate::shortcut::create(&paths, inst) {
                        Ok(path) => locale.format("Created shortcut: {0}", &[&path.display().to_string()]),
                        Err(error) => locale.format("Could not create shortcut: {0}", &[&error.to_string()]),
                    };
                    drop(shared);
                    let mut shared = state::lock(&s.shared);
                    shared.toast = Some((message, std::time::Instant::now()));
                    shared.touch();
                }
            }
        }));
    }
    side
}

/// Export-format dropdown trigger + menu, following the launch-options
/// pattern: the trigger is the split-button arrow, the menu surface is
/// pushed into `layer` positioned against it.
fn export_options_menu(s: &MainWin, p: &Palette, kit: &rune_kit::Kit, layer: &mut Vec<El>) -> El {
    use prompts::ExportFormat;
    let locale = state::lock(&s.shared).locale;
    let enabled = state::lock(&s.shared).selected.is_some();
    let trigger = row()
        .key("export-options")
        .role("button")
        .label(locale.text("Export format"))
        .w(36.0)
        .h(36.0)
        .center()
        .radius(18.0)
        .continuous_corners()
        .fill(if enabled { p.secondary_container } else { p.surface_highest.alpha(0.45) })
        .hover_fill(if enabled { p.secondary_container.mix(Color::WHITE, 0.06) } else { p.surface_highest.alpha(0.45) })
        .press_fill(if enabled { p.secondary_container.mix(Color::BLACK, 0.06) } else { p.surface_highest.alpha(0.45) })
        .on_press(move |s: &mut MainWin| {
            if enabled {
                s.export_options_open = !s.export_options_open;
            }
        })
        .child(rune::icon(&crate::icons::CHEVRON_DOWN, 12.0).color(if enabled { p.text } else { p.muted_text }));

    let formats = [
        (ExportFormat::Prism, "Prism Launcher (zip)"),
        (ExportFormat::Modrinth, "Modrinth (mrpack)"),
        (ExportFormat::CurseForge, "CurseForge (zip)"),
    ];
    let mut menu = rune_kit::Menu::new("export-options-menu")
        .trigger(trigger)
        .open(s.export_options_open)
        .placement(rune_kit::Placement::BottomEnd)
        .on_close(|s: &mut MainWin| s.export_options_open = false);
    for (format, label) in formats {
        menu = menu.item(rune_kit::MenuItem::new(label).on_select(move |s: &mut MainWin| {
            s.export_options_open = false;
            if let Some(id) = state::lock(&s.shared).selected.clone() {
                let name = {
                    let shared = state::lock(&s.shared);
                    shared.instances.get(&id).map(|i| i.name.clone()).unwrap_or_default()
                };
                let mut prompt = prompts::Prompt::export(id.clone(), name);
                prompt.export_format = format;
                s.prompt = Some(prompt);
            }
        }));
    }
    menu.build(kit, layer)
}

/// Delete the selected instance (moves it to the trash folder, like legacy).
fn delete_instance(s: &mut MainWin, id: &str) {
    let (paths, locale) = {
        let shared = state::lock(&s.shared);
        (shared.paths.clone(), shared.locale)
    };
    let result = (|| {
        let shared = state::lock(&s.shared);
        let Some(inst) = shared.instances.get(id) else {
            return Err("Instance no longer exists".to_string());
        };
        let _lock = crate::instance_lock::acquire(&paths, inst)
            .map_err(|e| format!("Could not remove instance: {e}"))?;
        Ok(())
    })();
    match result.and_then(|_| {
        prism_core::InstanceList::remove(&paths, id).map_err(|e| e.to_string())
    }) {
        Ok(_) => {
            let mut shared = state::lock(&s.shared);
            if shared.selected.as_deref() == Some(id) {
                shared.selected = None;
            }
            shared.reload_instances();
            shared.toast = Some((locale.text("Instance deleted").to_owned(), std::time::Instant::now()));
            shared.touch();
        }
        Err(e) => {
            let mut shared = state::lock(&s.shared);
            shared.toast = Some((e, std::time::Instant::now()));
            shared.touch();
        }
    }
}

// -- launch options ----------------------------------------------------------

/// The "▾" button next to Launch, opening a menu with the profiling tools.
/// Returns the menu trigger element; the menu surface goes into `layer`.
fn launch_options_menu(s: &MainWin, p: &Palette, kit: &rune_kit::Kit, layer: &mut Vec<El>) -> El {
    let locale = state::lock(&s.shared).locale;
    let horizon = state::lock(&s.shared)
        .selected_instance()
        .is_some_and(|i| i.is_external());
    let can_open = state::lock(&s.shared).selected.is_some();

    let trigger = row()
        .key("launch-options")
        .role("button")
        .label(locale.text("Launch options"))
        .w(44.0)
        .h(44.0)
        .center()
        .radius(22.0)
        .continuous_corners()
        .fill(if can_open { p.accent_container } else { p.surface_highest.alpha(0.45) })
        .hover_fill(if can_open { p.accent_container.mix(Color::WHITE, 0.06) } else { p.surface_highest.alpha(0.45) })
        .press_fill(if can_open { p.accent_container.mix(Color::BLACK, 0.06) } else { p.surface_highest.alpha(0.45) })
        .on_press(move |s: &mut MainWin| {
            s.launch_options_open = !s.launch_options_open;
            if s.launch_options_open {
                refresh_launch_tools(s);
            }
        })
        .child(rune::icon(&crate::icons::CHEVRON_DOWN, 12.0).color(if can_open { p.text } else { p.muted_text }));

    let mut menu = rune_kit::Menu::new("launch-options-menu")
        .trigger(trigger)
        .open(s.launch_options_open)
        .placement(rune_kit::Placement::BottomEnd)
        .on_close(|s: &mut MainWin| s.launch_options_open = false);

    for (idx, tool) in [prism_core::tools::Tool::JProfiler, prism_core::tools::Tool::JVisualVM]
        .iter()
        .enumerate()
    {
        let tool = *tool;
        let valid = !horizon
            && s
                .launch_tools
                .as_ref()
                .is_some_and(|(_, a, b)| if idx == 0 { *a } else { *b });
        let label = if valid {
            locale.format("Launch with {0}", &[tool.name()])
        } else {
            locale.format("{0} — not set up; Settings → External Tools", &[tool.name()])
        };
        let enabled = can_open && valid;
        menu = menu.item(
            rune_kit::MenuItem::new(label)
                .disabled(!enabled)
                .on_select(move |s: &mut MainWin| {
                    s.launch_options_open = false;
                    if let Some(id) = state::lock(&s.shared).selected.clone() {
                        Shared::start_launch_profiled(&s.shared, &id, None, Some(tool));
                    }
                }),
        );
    }
    menu.build(kit, layer)
}

/// Recompute profiler-tool availability for the selected instance (filesystem
/// checks only) and cache it for the open menu.
fn refresh_launch_tools(s: &mut MainWin) {
    let (id, horizon) = {
        let shared = state::lock(&s.shared);
        (
            shared.selected.clone(),
            shared.selected_instance().is_some_and(|i| i.is_external()),
        )
    };
    let Some(id) = id else { return };
    if s.launch_tools.as_ref().is_some_and(|(cached, ..)| *cached == id) {
        return;
    }
    let settings = {
        let shared = state::lock(&s.shared);
        prism_core::settings::Settings::load(&shared.paths.global_config())
    };
    let ok = |tool: prism_core::tools::Tool| !horizon && tool.check(&tool.path(&settings)).is_ok();
    s.launch_tools = Some((id, ok(prism_core::tools::Tool::JProfiler), ok(prism_core::tools::Tool::JVisualVM)));
}

// -- console ----------------------------------------------------------------

fn console_panel(s: &MainWin, p: &Palette) -> El {
    let shared = state::lock(&s.shared);
    let locale = shared.locale;
    let selected = shared.selected.clone();
    let (log_lines, run_state) = selected
        .as_deref()
        .and_then(|id| shared.running.get(id))
        .map(|r| {
            (
                state::log_lock(&r.log).clone(),
                r.state.lock().map(|s| s.clone()).unwrap_or(state::InstanceRunState::Idle),
            )
        })
        .unwrap_or_else(|| (Vec::new(), state::InstanceRunState::Idle));
    drop(shared);

    if !s.console_open {
        return el().key("console-closed").h(0.0).w(0.0);
    }
    let filter = s.console_filter.text.clone();
    let needle = filter.to_lowercase();
    let mut list = col().key("console-log").gap(1.0);
    let mut lines: Vec<String> = log_lines;
    lines.push(format!("--- {run_state:?} ---"));
    for line in lines.iter().rev().take(500).rev() {
        if !needle.is_empty() && !line.to_lowercase().contains(&needle) {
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
        .h(200.0)
        .fill(p.base)
        .border_sides([1.0, 0.0, 0.0, 0.0], p.outline_variant)
        .child(
            row()
                .key("console-header")
                .w_full()
                .h(34.0)
                .px(10.0)
                .gap(8.0)
                .center_y()
                .fill(p.surface_high)
                .child(text(locale.text("Console")).font(type_::LABEL).color(p.text).grow(1.0))
                .child(
                    text_input(&s.console_filter, type_::LABEL)
                        .key("console-filter")
                        .placeholder(locale.text("Filter"), p.muted_text)
                        .on_edit(|s: &mut MainWin| &mut s.console_filter),
                )
                .child(
                    row()
                        .key("console-close")
                        .role("button")
                        .label("Close")
                        .w(24.0)
                        .h(24.0)
                        .center()
                        .radius(4.0)
                        .hover_fill(p.hover)
                        .on_press(|s: &mut MainWin| s.console_open = false)
                        .child(rune::icon(&crate::icons::X, 12.0).color(p.text)),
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
    let entry = shared.news.first().cloned();
    let loading = shared.news.is_empty();
    drop(shared);

    // Upstream layout: expanding headline button (icon + newest title) with
    // the "More News" action pinned to the right. No rotation controls.
    let (headline, live) = match &entry {
        Some(e) => (e.title.clone(), true),
        None if loading => (locale.text("Loading news...").to_owned(), false),
        None => (locale.text("No news available.").to_owned(), false),
    };
    let link = entry.as_ref().map(|e| e.link.clone());
    row()
        .key("news-bar")
        .w_full()
        .h(34.0)
        .px(8.0)
        .center_y()
        .gap(8.0)
        .fill(p.surface_low)
        .border_sides([1.0, 0.0, 0.0, 0.0], p.outline_variant)
        .child(
            row()
                .key("news-title")
                .role("button")
                .label(headline.clone())
                .grow(1.0)
                .h(26.0)
                .px(8.0)
                .gap(7.0)
                .center_y()
                .radius(13.0)
                .continuous_corners()
                .hover_fill(if live { p.hover } else { rune::Color::TRANSPARENT })
                .press_fill(if live { p.press } else { rune::Color::TRANSPARENT })
                .on_press(move |_s: &mut MainWin| {
                    if let Some(link) = &link {
                        let _ = std::process::Command::new("xdg-open").arg(link).spawn();
                    }
                })
                .child(rune::icon(&crate::icons::NEWSPAPER, 14.0).color(p.secondary_text))
                .child(
                    text(headline)
                        .font(type_::LABEL)
                        .color(if live { p.text } else { p.muted_text })
                        .truncate(),
                ),
        )
        .child(
            row()
                .key("news-more")
                .role("button")
                .label(locale.text("More News"))
                .h(26.0)
                .px(9.0)
                .center_y()
                .gap(5.0)
                .radius(13.0)
                .continuous_corners()
                .fill(p.accent_container)
                .hover_fill(p.accent_container.mix(Color::WHITE, 0.06))
                .press_fill(p.accent_container.mix(Color::BLACK, 0.06))
                .on_press(|_s: &mut MainWin| {
                    let _ = std::process::Command::new("xdg-open").arg("https://prismlauncher.org/news/").spawn();
                })
                .child(rune::icon(&crate::icons::NEWSPAPER, 14.0).color(p.secondary_text))
                .child(text(locale.text("More News")).font(type_::LABEL).color(p.on_accent_container)),
        )
}

fn status_bar(s: &MainWin, p: &Palette) -> El {
    let shared = state::lock(&s.shared);
    let description = shared.status_description();
    let total_played: u64 = shared.instances.instances.iter().map(|i| i.total_time_played).sum();
    let running_count = shared
        .running
        .values()
        .filter(|r| {
            matches!(
                r.state.lock().map(|s| s.clone()).unwrap_or(state::InstanceRunState::Idle),
                state::InstanceRunState::Preparing | state::InstanceRunState::Running
            )
        })
        .count();
    let locale = shared.locale;
    drop(shared);

    let mut bar = row()
        .key("status-bar")
        .w_full()
        .h(28.0)
        .px(10.0)
        .center_y()
        .gap(10.0)
        .fill(p.surface_low)
        .border_sides([1.0, 0.0, 0.0, 0.0], p.outline_variant)
        .child(
            text(description)
                .font(type_::MONO_CAPTION)
                .color(p.secondary_text)
                .grow(1.0)
                .min_w(0.0)
                .truncate(),
        );
    if running_count > 0 {
        bar = bar.child(
            text(locale.format("{0} running", &[&running_count.to_string()]))
                .font(type_::MONO_CAPTION)
                .color(p.success),
        );
    }
    bar.child(
        text(locale.format("Total playtime: {0}", &[&state::format_play_time(locale, total_played)]))
            .font(type_::MONO_CAPTION)
            .color(p.muted_text),
    )
}
