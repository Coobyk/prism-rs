//! Main window: the launcher shell.
//!
//! Layout mirrors PrismLauncher's `MainWindow.ui`:
//! - top main toolbar (Add Instance | Import | pack imports, Folders, Skins,
//!   Tools, Settings, Help | Check for Updates | Accounts)
//! - central instance library with a Jump Back In hero, expressive grouped
//!   instance cards and an integrated quick-action strip
//! - bottom news bar, status bar and a live console panel.

mod about;
mod accounts;
mod cat;
mod dnd;
mod folders;
mod help;
mod platforms;
mod prompts;
mod shortcuts;

const SPECTRA_ICON_BYTES: &[u8] = include_bytes!("assets/spectra-icon.png");

use crate::spectra_theme::SpectraPreset;
use crate::state::{self, Shared, SharedHandle};
use crate::ui::{self, Palette};
use rune::tok::type_;
use rune::{
    col, el, row, text, text_input, AppSpec, Cx, El, Image, ImageCache, ScrollSpec, TextEdit, Tx,
    Waker,
};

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
    /// Platform browser dropdown menu state.
    pub platforms_open: bool,
    /// Accounts dropdown menu state.
    pub accounts_open: bool,
    /// Collapsed instance groups in the grid.
    pub collapsed_groups: std::collections::HashSet<String>,
    /// The cat toggle (upstream `TheCat` setting); persisted in launcher settings.
    pub cat_on: bool,
    /// Cached decoded cat image, loaded once in setup.
    pub cat_visual: Option<cat::CatVisual>,
    /// True for detailed rows, false for card grids (persisted).
    pub list_view: bool,
    /// True for the compact grid when `list_view` is false (persisted).
    pub compact_grid: bool,
    /// Spectra prism mark decoded once in setup.
    spectra_icon: Option<Image>,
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
    /// News bar dismissal state.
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
            platforms_open: false,
            accounts_open: false,
            collapsed_groups: std::collections::HashSet::new(),
            cat_on: false,
            cat_visual: None,
            list_view: false,
            compact_grid: false,
            spectra_icon: None,
            layout_rects: std::cell::RefCell::new(std::collections::HashMap::new()),
            tile_drag: None,
            close_prompt: false,
            export_options_open: false,
            launch_options_open: false,
            launch_tools: None,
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
            s.compact_grid = settings.get_bool("InstanceCompactGrid", false);
            if let Some(cache) = &s.cache {
                s.spectra_icon = Some(cache.load_scaled(SPECTRA_ICON_BYTES, 64.0, 2.0));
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
        ..AppSpec::new(
            "Spectra Launcher",
            (1000.0, 640.0),
            move || unreachable!(),
            view,
        )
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
        shared.toast = Some((
            format!("Could not save settings: {error}"),
            std::time::Instant::now(),
        ));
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
        .child(
            text("Instances are still running")
                .font(type_::TITLE)
                .color(p.text),
        )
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
                .child(close_button(
                    "close-cancel",
                    "Cancel",
                    p,
                    |s: &mut MainWin, _| {
                        s.close_prompt = false;
                    },
                ))
                .child(close_button(
                    "close-keep",
                    "Keep Running",
                    p,
                    |s: &mut MainWin, tx| {
                        s.close_prompt = false;
                        tx.close_window();
                    },
                ))
                .child(close_button(
                    "close-kill",
                    "Kill and Close",
                    p,
                    move |s: &mut MainWin, tx| {
                        {
                            let mut shared = state::lock(&s.shared);
                            for id in &running {
                                shared.kill_instance(id);
                            }
                        }
                        s.close_prompt = false;
                        tx.close_window();
                    },
                )),
        )
}

pub fn view(s: &MainWin, cx: &mut Cx<MainWin>) -> El {
    let (dark, p) = theme(s, cx);
    let kit = rune_kit::Kit::neutral(dark);
    let mut layer = Vec::new();

    let launch_options = launch_options_menu(s, &p, &kit, &mut layer);
    let export_options = export_options_menu(s, &p, &kit, &mut layer);
    let toolbar_el = toolbar(s, &p, &kit, &mut layer);
    let active_tint = active_library_tint(s, &p);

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
        .child(ui::ambient_prism_backdrop(
            "main-ambient",
            &p,
            Some(active_tint),
        ))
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
                .fill(p.surface_glass),
        );
    }
    body = body
        .child(instance_grid(s, &p, cx, launch_options, export_options))
        .child(console_panel(s, &p))
        .child(news_bar(s, &p))
        .child(status_bar(s, &p));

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
                .px(12.0)
                .py(8.0)
                .radius(12.0)
                .fill(p.success_bg)
                .border(1.0, p.success.alpha(0.45))
                .shadow(5.0, 18.0, p.shadow_color)
                .child(text(message).font(type_::LABEL).color(p.text)),
        );
    }

    if let Some(dialog) = &s.dialog {
        crate::dialogs::build(dialog, s, &p, &mut layer);
    }
    if let Some(prompt) = &s.prompt {
        let content = prompts::content(prompt, s, &p, &kit);
        let width = if prompt.kind == prompts::PromptKind::Export {
            460.0
        } else {
            400.0
        };
        layer.push(ui::modal_backdrop::<MainWin>(
            content,
            &p,
            width,
            prompts::close,
        ));
    }
    if let Some(tab) = s.about_tab {
        let _ = tab;
        let content = about::content(s, &p);
        layer.push(ui::modal_backdrop::<MainWin>(
            content,
            &p,
            560.0,
            about::close,
        ));
    }
    if s.close_prompt {
        let content = close_prompt_content(s, &p);
        layer.push(ui::modal_backdrop::<MainWin>(
            content,
            &p,
            430.0,
            close_prompt_cancel,
        ));
    }
    rune_kit::root(body, layer)
}

fn active_library_tint(s: &MainWin, p: &Palette) -> rune::Color {
    let shared = state::lock(&s.shared);
    let Some(id) = shared.featured_instance_id() else {
        return p.glow_c;
    };
    let Some(inst) = shared.instances.get(&id) else {
        return p.glow_c;
    };
    if matches!(
        shared.instance_run_state(&id),
        state::InstanceRunState::Preparing | state::InstanceRunState::Running
    ) {
        return p.success;
    }
    let tag = shared
        .instance_loader_label(inst)
        .unwrap_or(inst.kind_label());
    ui::accent_for_tag(tag, p)
}

// -- floating header ---------------------------------------------------------

fn density_label(s: &MainWin) -> (&'static str, &'static rune::Icon) {
    if s.list_view {
        ("Detailed List", &crate::icons::LIST)
    } else if s.compact_grid {
        ("Compact Grid", &crate::icons::LAYOUT_GRID)
    } else {
        ("Showcase", &crate::icons::SPARKLES)
    }
}

fn cycle_density(s: &mut MainWin) {
    if !s.list_view && !s.compact_grid {
        s.compact_grid = true;
    } else if s.compact_grid {
        s.compact_grid = false;
        s.list_view = true;
    } else {
        s.list_view = false;
        s.compact_grid = false;
    }
    save_global_setting(
        s,
        "InstanceViewMode",
        if s.list_view { "list" } else { "icon" },
    );
    save_global_setting(
        s,
        "InstanceCompactGrid",
        if s.compact_grid { "true" } else { "false" },
    );
}

fn cycle_theme(s: &mut MainWin) {
    let paths = state::lock(&s.shared).paths.clone();
    let next = SpectraPreset::load(&paths).next();
    let message = match next.save(&paths) {
        Ok(()) => format!("{} theme — {}", next.label(), next.tagline()),
        Err(error) => format!("Could not save theme: {error}"),
    };
    let mut shared = state::lock(&s.shared);
    shared.toast = Some((message, std::time::Instant::now()));
    shared.touch();
}

fn spectra_mark(s: &MainWin, size: f32, p: &Palette) -> El {
    match &s.spectra_icon {
        Some(image) => el()
            .key(format!("spectra-mark-{size}"))
            .size(size, size)
            .radius(size * 0.28)
            .clip_rounded(size * 0.28)
            .shadow(2.0, 10.0, p.accent.alpha(0.28))
            .pixels_fit(image.pixels(), rune::SurfaceFit::Fit),
        None => el()
            .key(format!("spectra-mark-{size}"))
            .size(size, size)
            .radius(size * 0.28)
            .center()
            .fill(p.accent.alpha(0.16))
            .border(1.0, p.accent.alpha(0.45))
            .child(rune::icon(&crate::icons::SPARKLES, size * 0.58).color(p.accent)),
    }
}

fn search_pill(s: &MainWin, p: &Palette) -> El {
    let searching = !s.search.text.is_empty();
    let mut pill = row()
        .key("instance-search-pill")
        .h(34.0)
        .w(118.0)
        .px(7.0)
        .gap(5.0)
        .center_y()
        .radius(999.0)
        .fill(p.base.alpha(if p.dark { 0.52 } else { 0.72 }))
        .border(
            1.0,
            if searching {
                p.accent.alpha(0.55)
            } else {
                p.border
            },
        )
        .child(rune::icon(&crate::icons::SEARCH, 14.0).color(if searching {
            p.accent
        } else {
            p.muted_text
        }))
        .child(
            text_input(&s.search, type_::LABEL)
                .key("instance-search")
                .single_line()
                .grow(1.0)
                .min_w(0.0)
                .placeholder("Filter instances…", p.muted_text)
                .label("Filter instances")
                .on_edit(|s: &mut MainWin| &mut s.search),
        );
    if searching {
        pill = pill.child(
            row()
                .key("search-clear")
                .role("button")
                .label("Clear search")
                .size(20.0, 20.0)
                .center()
                .radius(999.0)
                .hover_fill(p.hover)
                .press_fill(p.press)
                .on_press(|s: &mut MainWin| s.search.replace_text(""))
                .child(rune::icon(&crate::icons::X, 11.0).color(p.secondary_text)),
        );
    }
    pill
}

fn toolbar(s: &MainWin, p: &Palette, kit: &rune_kit::Kit, layer: &mut Vec<El>) -> El {
    let locale = state::lock(&s.shared).locale;
    let (density, density_icon) = density_label(s);
    let preset = p.preset;
    let folders_trigger = folders::menu(s, p, kit, layer);
    let platforms_trigger = platforms::menu(s, p, kit, layer);
    let help_trigger = help::menu(s, p, kit, layer);
    let accounts_trigger = accounts::menu(s, p, kit, layer);
    row().key("main-toolbar").w_full().px(12.0).py(8.0).child(
        row()
            .key("main-toolbar-glass")
            .w_full()
            .min_h(52.0)
            .flex_wrap()
            .px(8.0)
            .gap(4.0)
            .center_y()
            .radius(18.0)
            .fill(p.surface_glass)
            .border(1.0, p.strong_border.alpha(0.75))
            .shadow(6.0, 20.0, p.shadow_color)
            .child(
                row()
                    .key("spectra-brand")
                    .h(34.0)
                    .px(6.0)
                    .gap(6.0)
                    .center_y()
                    .radius(999.0)
                    .fill(p.accent.alpha(0.08))
                    .border(1.0, p.accent.alpha(0.18))
                    .child(spectra_mark(s, 25.0, p))
                    .child(text("Spectra").font(type_::TITLE).color(p.text)),
            )
            .child(search_pill(s, p))
            .child(el().grow(1.0).h(1.0))
            .child(ui::spectral_button(
                "add-instance",
                Some(&crate::icons::PLUS),
                locale.text("New"),
                p,
                true,
                |s: &mut MainWin| {
                    s.dialog = Some(crate::dialogs::Dialog::create_instance());
                },
            ))
            .child(ui::nav_pill(
                "import",
                &crate::icons::DOWNLOAD,
                locale.text("Import"),
                false,
                p,
                |s: &mut MainWin| {
                    s.dialog = Some(crate::dialogs::Dialog::import_path());
                },
            ))
            .child(platforms_trigger)
            .child(folders_trigger)
            .child(ui::nav_pill(
                "settings",
                &crate::icons::SETTINGS,
                locale.text("Settings"),
                false,
                p,
                |s: &mut MainWin| crate::settings_window::open(&s.shared),
            ))
            .child(help_trigger)
            .child(
                ui::icon_nav_pill(
                    "theme-cycle",
                    &crate::icons::PALETTE,
                    preset.label(),
                    false,
                    p,
                    cycle_theme,
                )
                .w(34.0),
            )
            .child(
                ui::icon_nav_pill(
                    "view-mode",
                    density_icon,
                    density,
                    s.list_view,
                    p,
                    cycle_density,
                )
                .w(34.0),
            )
            .child(ui::nav_pill(
                "cat",
                &crate::icons::CAT,
                "Cat",
                s.cat_on,
                p,
                |s: &mut MainWin| {
                    s.cat_on = !s.cat_on;
                    save_global_setting(s, "TheCat", if s.cat_on { "true" } else { "false" });
                },
            ))
            .child(accounts_trigger),
    )
}

// -- instance library ---------------------------------------------------------

#[derive(Clone)]
struct InstanceCard {
    id: String,
    name: String,
    group: Option<String>,
    kind: &'static str,
    icon_path: Option<std::path::PathBuf>,
    mc_version: Option<String>,
    loader: Option<&'static str>,
    run_state: state::InstanceRunState,
    total_played: u64,
    last_launch: u64,
    external: bool,
}

fn card_of(shared: &Shared, inst: &prism_core::Instance) -> InstanceCard {
    InstanceCard {
        id: inst.id.clone(),
        name: inst.name.clone(),
        group: inst.group.clone(),
        kind: inst.kind_label(),
        icon_path: shared.instance_icon_path(inst),
        mc_version: shared.instance_mc_version(inst),
        loader: shared.instance_loader_label(inst),
        run_state: shared.instance_run_state(&inst.id),
        total_played: inst.total_time_played,
        last_launch: inst.last_launch,
        external: inst.is_external(),
    }
}

fn instance_grid(
    s: &MainWin,
    p: &Palette,
    cx: &mut Cx<MainWin>,
    launch_options: El,
    export_options: El,
) -> El {
    s.layout_rects.borrow_mut().clear();
    let shared = state::lock(&s.shared);
    let filter = s.search.text.trim().to_lowercase();
    let all_cards: Vec<InstanceCard> = shared
        .instances
        .instances
        .iter()
        .map(|inst| card_of(&shared, inst))
        .collect();
    let cards: Vec<InstanceCard> = all_cards
        .iter()
        .filter(|card| {
            filter.is_empty()
                || card.name.to_lowercase().contains(&filter)
                || card
                    .group
                    .as_deref()
                    .is_some_and(|group| group.to_lowercase().contains(&filter))
        })
        .cloned()
        .collect();
    let featured_id = shared.featured_instance_id();
    let featured = featured_id
        .as_deref()
        .and_then(|id| all_cards.iter().find(|card| card.id == id).cloned());
    let group_order: std::collections::HashMap<String, Vec<String>> = shared
        .instances
        .groups
        .groups
        .iter()
        .map(|(name, group)| (name.clone(), group.instances.clone()))
        .collect();
    let locale = shared.locale;
    drop(shared);

    let column = col()
        .key("instance-list")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .accepts_files(|path: &std::path::Path| dnd::is_modpack(path))
        .on_drop_files(|s: &mut MainWin, files, _tx| {
            if let Some(path) = dnd::first_modpack(files) {
                s.dialog = Some(crate::dialogs::Dialog::ImportPath(
                    crate::dialogs::ImportPath::with_path(path.to_string_lossy().into_owned()),
                ));
            }
        });

    if all_cards.is_empty() {
        return column.child(empty_state(s, p));
    }

    let mut container = col()
        .key("instance-scroll")
        .grow(1.0)
        .min_h(0.0)
        .w_full()
        .gap(14.0)
        .padding(14.0)
        .scroll(ScrollSpec::default());

    if let Some(featured) = featured {
        container = container.child(hero_stage(s, p, featured, launch_options, export_options));
    } else {
        drop((launch_options, export_options));
    }

    if cards.is_empty() {
        return column.child(
            container.child(
                ui::elevated_card("no-filter-matches", p)
                    .w_full()
                    .padding(22.0)
                    .items_center()
                    .gap(8.0)
                    .child(rune::icon(&crate::icons::SEARCH, 26.0).color(p.accent))
                    .child(
                        text(locale.text("No instances match the filter").to_owned())
                            .font(type_::TITLE)
                            .color(p.text),
                    )
                    .child(
                        text("Try a different name or clear the search pill above.")
                            .font(type_::BODY)
                            .color(p.secondary_text),
                    ),
            ),
        );
    }

    let mut ordered: Vec<(String, Vec<usize>)> = Vec::new();
    for (idx, card) in cards.iter().enumerate() {
        let key = card.group.clone().unwrap_or_default();
        match ordered.iter_mut().find(|(group, _)| *group == key) {
            Some((_, list)) => list.push(idx),
            None => ordered.push((key, vec![idx])),
        }
    }
    for (group, indices) in &mut ordered {
        if let Some(order) = group_order.get(group) {
            indices.sort_by_key(|idx| {
                let id = &cards[*idx].id;
                order
                    .iter()
                    .position(|entry| entry == id)
                    .unwrap_or(usize::MAX / 2)
            });
        }
    }

    for (group, indices) in ordered {
        let label = if group.is_empty() {
            locale.text("Ungrouped").to_owned()
        } else {
            group.clone()
        };
        let collapsed = s.collapsed_groups.contains(&group);
        let group_key = format!("group-{group}");
        if let Some(rect) = cx.window_layout(&group_key) {
            s.layout_rects.borrow_mut().insert(group_key.clone(), rect);
        }
        let toggle_group = group.clone();
        container = container.child(
            row()
                .key(group_key)
                .role("button")
                .label(label.clone())
                .w_full()
                .h(32.0)
                .px(7.0)
                .gap(8.0)
                .center_y()
                .radius(999.0)
                .hover_fill(p.hover)
                .press_fill(p.press)
                .on_press(move |s: &mut MainWin| {
                    if !s.collapsed_groups.remove(&toggle_group) {
                        s.collapsed_groups.insert(toggle_group.clone());
                    }
                })
                .child(
                    el().size(22.0, 22.0)
                        .radius(999.0)
                        .center()
                        .fill(p.surface_glass)
                        .border(1.0, p.border)
                        .child(
                            rune::icon(
                                if collapsed {
                                    &crate::icons::CHEVRON_RIGHT
                                } else {
                                    &crate::icons::CHEVRON_DOWN
                                },
                                13.0,
                            )
                            .color(p.secondary_text),
                        ),
                )
                .child(text(label).font(type_::SECTION).color(p.text))
                .child(ui::pill_badge(indices.len().to_string(), p.accent, p))
                .child(el().grow(1.0).h(1.0).fill(p.border.alpha(0.55))),
        );
        if collapsed {
            continue;
        }
        if s.list_view {
            let mut rows = col().key(format!("list-{group}")).w_full().gap(6.0);
            for idx in indices {
                rows = rows.child(instance_row(s, cx, cards[idx].clone(), p));
            }
            container = container.child(rows);
        } else {
            let mut grid = row()
                .key(format!("grid-{group}"))
                .w_full()
                .flex_wrap()
                .gap(if s.compact_grid { 8.0 } else { 12.0 });
            for idx in indices {
                grid = grid.child(instance_tile(s, cx, cards[idx].clone(), p));
            }
            container = container.child(grid);
        }
    }

    let mut content = col().key("instance-content").grow(1.0).min_h(0.0).w_full();
    if s.cat_on {
        if let Some(cat) = &s.cat_visual {
            content = content.child(cat::overlay(cat, p));
        }
    }
    column.child(content.child(container))
}

fn empty_state(s: &MainWin, p: &Palette) -> El {
    let cards = [
        (
            "empty-vanilla",
            &crate::icons::GAMEPAD,
            "Vanilla / Modded",
            "Create a fresh Minecraft instance",
            p.badge_java,
        ),
        (
            "empty-import",
            &crate::icons::DOWNLOAD,
            "Import Modpack",
            "Bring in a Prism, Modrinth or CurseForge pack",
            p.accent_secondary,
        ),
        (
            "empty-horizon",
            &crate::icons::COMPASS,
            "Link Horizon",
            "Connect an existing Horizon game",
            p.badge_horizon,
        ),
        (
            "empty-sunrise",
            &crate::icons::SUN,
            "Link Sunrise",
            "Connect a Sunrise ecosystem game",
            p.badge_sunrise,
        ),
    ];
    let mut quick = row()
        .key("empty-quick-cards")
        .flex_wrap()
        .gap(10.0)
        .center();
    for (key, icon, title, subtitle, tint) in cards {
        let import = key == "empty-import";
        quick = quick.child(
            col()
                .key(key)
                .role("button")
                .label(title)
                .w(200.0)
                .padding(12.0)
                .pr(16.0)
                .gap(7.0)
                .radius(14.0)
                .fill(p.surface_glass)
                .border(1.0, tint.alpha(0.34))
                .hover_fill(p.hover)
                .hover_border(tint.alpha(0.62))
                .press_scale(0.96)
                .on_press(move |s: &mut MainWin| {
                    s.dialog = Some(if import {
                        crate::dialogs::Dialog::import_path()
                    } else {
                        crate::dialogs::Dialog::create_instance()
                    });
                })
                .child(rune::icon(icon, 24.0).color(tint))
                .child(text(title).font(type_::LABEL).color(p.text))
                .child(
                    text(subtitle)
                        .font(type_::MONO_CAPTION)
                        .color(p.secondary_text)
                        .wrap(),
                ),
        );
    }
    col()
        .key("instance-empty")
        .grow(1.0)
        .min_h(0.0)
        .w_full()
        .center()
        .padding(24.0)
        .child(
            ui::elevated_card("empty-welcome-card", p)
                .w(620.0)
                .max_w(760.0)
                .padding(24.0)
                .items_center()
                .gap(13.0)
                .child(spectra_mark(s, 68.0, p))
                .child(text("Ready for a new adventure?").font(type_::TITLE).color(p.text))
                .child(
                    text("Build a modded masterpiece, import a pack, or link your favorite ecosystem — Spectra will make it shine.")
                        .font(type_::BODY)
                        .color(p.secondary_text),
                )
                .child(quick),
        )
}

fn instance_art(s: &MainWin, card: &InstanceCard, size: f32, p: &Palette) -> El {
    match (&s.cache, &card.icon_path) {
        (Some(cache), Some(path)) => {
            let image = cache.file(path, size, 2.0);
            el().size(size, size)
                .radius(size * 0.2)
                .clip_rounded(size * 0.2)
                .fill(p.panel)
                .border(1.0, rune::Color::WHITE.alpha(0.2))
                .shadow(3.0, 13.0, p.shadow_color)
                .pixels_fit(image.pixels(), rune::SurfaceFit::Fit)
        }
        _ => ui::procedural_instance_art(
            &card.name,
            card.kind,
            matches!(
                card.run_state,
                state::InstanceRunState::Preparing | state::InstanceRunState::Running
            ),
            size,
            p,
        ),
    }
}

fn card_meta_label(card: &InstanceCard) -> String {
    card.loader
        .map(str::to_owned)
        .or_else(|| card.mc_version.clone())
        .unwrap_or_else(|| card.kind.to_owned())
}

fn instance_row(s: &MainWin, cx: &mut Cx<MainWin>, card: InstanceCard, p: &Palette) -> El {
    let key = format!("tile-{}", card.id);
    if let Some(rect) = cx.window_layout(&key) {
        s.layout_rects.borrow_mut().insert(key.clone(), rect);
    }
    let selected = state::lock(&s.shared).selected.as_deref() == Some(card.id.as_str());
    let running = matches!(
        card.run_state,
        state::InstanceRunState::Preparing | state::InstanceRunState::Running
    );
    let meta = card_meta_label(&card);
    let tint = ui::accent_for_tag(&meta, p);
    instance_interactive_row(
        key,
        card.id.clone(),
        selected,
        running,
        p,
        row()
            .w_full()
            .h(50.0)
            .px(9.0)
            .gap(10.0)
            .center_y()
            .child(instance_art(s, &card, 32.0, p))
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(3.0)
                    .child(
                        text(card.name.clone())
                            .font(type_::LABEL)
                            .color(p.text)
                            .truncate(),
                    )
                    .child(
                        text(card.group.clone().unwrap_or_else(|| "Ungrouped".into()))
                            .font(type_::MONO_CAPTION)
                            .color(p.secondary_text)
                            .truncate(),
                    ),
            )
            .child(ui::pill_badge(meta, tint, p))
            .child(ui::pill_badge(
                state::format_playtime(card.total_played),
                p.accent_tertiary,
                p,
            )),
    )
}

fn instance_interactive_row(
    key: String,
    id: String,
    selected: bool,
    running: bool,
    p: &Palette,
    content: El,
) -> El {
    let id_press = id.clone();
    let id_open = id.clone();
    let id_drag = id.clone();
    content
        .key(key)
        .radius(13.0)
        .fill(if selected {
            p.selection
        } else {
            p.surface_glass
        })
        .border(
            1.0,
            if running {
                p.success
            } else if selected {
                p.accent.alpha(0.7)
            } else {
                p.border.alpha(0.65)
            },
        )
        .hover_fill(p.hover)
        .press_scale(0.98)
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
        .on_drag(
            move |s: &mut MainWin, drag: &mut rune::Drag, _tx: &mut Tx| {
                handle_tile_drag(s, &id_drag, drag);
            },
        )
}

fn handle_tile_drag(s: &mut MainWin, id: &str, drag: &mut rune::Drag) {
    match drag.phase {
        rune::Phase::Down => {
            let start = {
                let rects = s.layout_rects.borrow();
                rects
                    .get(&format!("tile-{id}"))
                    .map(|rect| (rect[0] + drag.x, rect[1] + drag.y))
            };
            if let Some(start) = start {
                s.tile_drag = Some(dnd::TileDrag {
                    id: id.to_string(),
                    start,
                });
            }
        }
        rune::Phase::Move => {}
        rune::Phase::Up => {
            let Some(active) = s.tile_drag.take() else {
                return;
            };
            if drag.cancelled() || active.id != id {
                return;
            }
            let point = dnd::point(&active, drag);
            let (target_tile, target_group) = {
                let rects = s.layout_rects.borrow();
                (
                    dnd::tile_at(&rects, point).filter(|hit| hit != id),
                    dnd::group_at(&rects, point),
                )
            };
            let result = if let Some(before) = target_tile {
                let group = {
                    let shared = state::lock(&s.shared);
                    shared
                        .instances
                        .get(&before)
                        .and_then(|inst| inst.group.clone())
                };
                dnd::move_instance(&s.shared, id, group.as_deref(), Some(&before))
            } else if let Some(group) = target_group {
                let group = if group.is_empty() {
                    None
                } else {
                    Some(group.as_str())
                };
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

fn instance_tile(s: &MainWin, cx: &mut Cx<MainWin>, card: InstanceCard, p: &Palette) -> El {
    let key = format!("tile-{}", card.id);
    if let Some(rect) = cx.window_layout(&key) {
        s.layout_rects.borrow_mut().insert(key.clone(), rect);
    }
    let selected = state::lock(&s.shared).selected.as_deref() == Some(card.id.as_str());
    let running = matches!(
        card.run_state,
        state::InstanceRunState::Preparing | state::InstanceRunState::Running
    );
    let compact = s.compact_grid;
    let width = if compact { 108.0 } else { 148.0 };
    let art = if compact { 46.0 } else { 62.0 };
    let meta = card_meta_label(&card);
    let tint = ui::accent_for_tag(&meta, p);
    let dragging = s.tile_drag.as_ref().is_some_and(|drag| drag.id == card.id);
    let id_press = card.id.clone();
    let id_open = card.id.clone();
    let id_drag = card.id.clone();
    let mut tile = col()
        .key(format!("tile-{}", card.id))
        .w(width)
        .padding(if compact { 7.0 } else { 9.0 })
        .gap(if compact { 5.0 } else { 7.0 })
        .items_center()
        .radius(14.0)
        .fill(if selected {
            p.selection
        } else {
            p.surface_glass
        })
        .border(
            1.0,
            if running {
                p.success
            } else if selected {
                p.accent.alpha(0.78)
            } else {
                p.border.alpha(0.58)
            },
        )
        .shadow(
            4.0,
            if running { 20.0 } else { 14.0 },
            if running {
                p.success.alpha(0.24)
            } else {
                p.shadow_color.alpha(0.55)
            },
        )
        .hover_fill(p.hover)
        .hover_border(if running {
            p.success
        } else {
            p.accent.alpha(0.52)
        })
        .press_scale(0.96)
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
        .on_drag(
            move |s: &mut MainWin, drag: &mut rune::Drag, _tx: &mut Tx| {
                handle_tile_drag(s, &id_drag, drag);
            },
        )
        .child(instance_art(s, &card, art, p))
        .child(
            text(card.name.clone())
                .key(format!("tile-name-{}", card.id))
                .font(type_::LABEL)
                .color(p.text)
                .max_w(width - 16.0)
                .truncate(),
        );
    if dragging {
        tile = tile.rotate(0.03);
    }
    tile.child(ui::pill_badge(meta, tint, p))
}

// -- Jump Back In hero --------------------------------------------------------

fn hero_action(
    key: &'static str,
    icon: &'static rune::Icon,
    label: impl Into<String>,
    p: &Palette,
    enabled: bool,
    on_press: impl Fn(&mut MainWin) + 'static,
) -> El {
    let label = label.into();
    let fg = if enabled { p.text } else { p.muted_text };
    let mut button = row()
        .key(key)
        .role("button")
        .label(label.clone())
        .h(30.0)
        .px(10.0)
        .gap(6.0)
        .center()
        .radius(999.0)
        .fill(if enabled {
            p.surface_glass
        } else {
            p.panel.alpha(0.45)
        })
        .border(
            1.0,
            if enabled {
                p.border
            } else {
                p.border.alpha(0.45)
            },
        )
        .child(rune::icon(icon, 13.0).color(fg))
        .child(text(label).font(type_::LABEL).color(fg).truncate());
    if enabled {
        button = button
            .hover_fill(p.hover)
            .hover_border(p.accent.alpha(0.45))
            .press_fill(p.press)
            .press_scale(0.96)
            .on_press(on_press);
    }
    button
}

fn hero_stage(
    s: &MainWin,
    p: &Palette,
    card: InstanceCard,
    launch_options: El,
    export_options: El,
) -> El {
    let id = card.id.clone();
    let running = matches!(
        card.run_state,
        state::InstanceRunState::Preparing | state::InstanceRunState::Running
    );
    let tint = ui::accent_for_tag(card.loader.unwrap_or(card.kind), p);

    let mut badges = row().key("hero-badges").flex_wrap().gap(6.0);
    if let Some(mc) = &card.mc_version {
        badges = badges.child(ui::icon_pill_badge(
            &crate::icons::GAMEPAD,
            format!("Minecraft {mc}"),
            p.badge_java,
            p,
        ));
    }
    if let Some(loader) = card.loader {
        badges = badges.child(ui::pill_badge(loader, ui::accent_for_tag(loader, p), p));
    }
    if card.external {
        badges = badges.child(ui::pill_badge(card.kind, tint, p));
    }
    badges = badges
        .child(ui::icon_pill_badge(
            &crate::icons::CLOCK,
            state::format_playtime(card.total_played),
            p.accent_secondary,
            p,
        ))
        .child(ui::pill_badge(
            state::format_last_played(card.last_launch),
            p.accent_tertiary,
            p,
        ));

    let title_id = id.clone();
    let art_id = id.clone();
    let art_icon = row()
        .key("sidebar-icon")
        .role("button")
        .label("Change Icon")
        .help("Change instance icon")
        .on_press(move |s: &mut MainWin| {
            let (inst, icons_dir) = {
                let shared = state::lock(&s.shared);
                (
                    shared.instances.get(&art_id).cloned(),
                    shared.paths.icons_dir(),
                )
            };
            if let Some(inst) = inst {
                s.dialog = Some(crate::dialogs::Dialog::icon_picker(&inst, &icons_dir));
            }
        })
        .child(instance_art(s, &card, 68.0, p));

    let title = row()
        .key("sidebar-name")
        .role("button")
        .label("Rename instance")
        .help("Rename instance")
        .radius(8.0)
        .px(3.0)
        .hover_fill(p.hover)
        .on_press(move |s: &mut MainWin| {
            let current = {
                let shared = state::lock(&s.shared);
                shared
                    .instances
                    .get(&title_id)
                    .map(|inst| inst.name.clone())
                    .unwrap_or_default()
            };
            if !current.is_empty() {
                s.prompt = Some(prompts::Prompt::rename(title_id.clone(), current));
            }
        })
        .child(
            text(card.name.clone())
                .font(type_::TITLE)
                .color(p.text)
                .truncate(),
        );

    let launch_id = id.clone();
    let mut cta = row().key("hero-launch-cta").gap(7.0).center_y();
    match &card.run_state {
        state::InstanceRunState::Preparing => {
            let kill_id = id.clone();
            cta = cta
                .child(ui::spectral_progress_pill("Launching…", p.accent, p))
                .child(ui::danger_button(
                    "kill",
                    Some(&crate::icons::SQUARE),
                    "Kill",
                    p,
                    true,
                    move |s: &mut MainWin| state::lock(&s.shared).kill_instance(&kill_id),
                ))
                .child(ui::nav_pill(
                    "logs",
                    &crate::icons::TERMINAL,
                    "Logs",
                    false,
                    p,
                    {
                        let logs_id = id.clone();
                        move |s: &mut MainWin| {
                            state::lock(&s.shared).selected = Some(logs_id.clone());
                            s.console_open = true;
                        }
                    },
                ));
        }
        state::InstanceRunState::Running => {
            let kill_id = id.clone();
            cta = cta
                .child(ui::spectral_progress_pill("Running", p.success, p))
                .child(ui::danger_button(
                    "kill",
                    Some(&crate::icons::SQUARE),
                    "Kill",
                    p,
                    true,
                    move |s: &mut MainWin| state::lock(&s.shared).kill_instance(&kill_id),
                ))
                .child(ui::nav_pill(
                    "logs",
                    &crate::icons::TERMINAL,
                    "Logs",
                    false,
                    p,
                    {
                        let logs_id = id.clone();
                        move |s: &mut MainWin| {
                            state::lock(&s.shared).selected = Some(logs_id.clone());
                            s.console_open = true;
                        }
                    },
                ));
        }
        state::InstanceRunState::Crashed(reason) => {
            cta = cta
                .child(
                    ui::spectral_progress_pill(format!("Crashed — {reason}"), p.danger, p)
                        .max_w(280.0),
                )
                .child(ui::danger_button(
                    "crash-log",
                    Some(&crate::icons::TERMINAL),
                    "View Crash Log",
                    p,
                    true,
                    {
                        let crash_id = id.clone();
                        move |s: &mut MainWin| {
                            state::lock(&s.shared).selected = Some(crash_id.clone());
                            s.console_open = true;
                        }
                    },
                ));
        }
        state::InstanceRunState::Idle | state::InstanceRunState::Finished => {
            cta = cta
                .child(ui::spectral_button(
                    "launch",
                    Some(&crate::icons::PLAY),
                    "Play",
                    p,
                    true,
                    move |s: &mut MainWin| {
                        {
                            let mut shared = state::lock(&s.shared);
                            shared.selected = Some(launch_id.clone());
                            shared.touch();
                        }
                        s.console_open = true;
                        Shared::start_launch(&s.shared, &launch_id);
                    },
                ))
                .child(launch_options)
                .child(ui::nav_pill(
                    "logs",
                    &crate::icons::TERMINAL,
                    "Logs",
                    false,
                    p,
                    {
                        let logs_id = id.clone();
                        move |s: &mut MainWin| {
                            state::lock(&s.shared).selected = Some(logs_id.clone());
                            s.console_open = true;
                        }
                    },
                ));
        }
    }

    let edit_id = id.clone();
    let quick_id = id.clone();
    let folder_id = id.clone();
    let copy_id = id.clone();
    let export_id = id.clone();
    let group_id = id.clone();
    let delete_id = id.clone();
    let shortcut_id = id.clone();
    let export_row = if card.external {
        el().key("export-row").w(0.0).h(0.0)
    } else {
        row()
            .key("export-row")
            .gap(0.0)
            .center_y()
            .child(hero_action(
                "export",
                &crate::icons::SHARE,
                "Export",
                p,
                true,
                move |s: &mut MainWin| {
                    let name = {
                        let shared = state::lock(&s.shared);
                        shared
                            .instances
                            .get(&export_id)
                            .map(|inst| inst.name.clone())
                            .unwrap_or_default()
                    };
                    s.prompt = Some(prompts::Prompt::export(export_id.clone(), name));
                },
            ))
            .child(export_options)
    };
    let delete_label = if card.external { "Unlink" } else { "Delete" };
    let delete_enabled = !(card.external && running);
    let mut actions = row()
        .key("hero-actions")
        .w_full()
        .flex_wrap()
        .gap(7.0)
        .child(hero_action(
            "edit",
            &crate::icons::PENCIL,
            "Edit Instance",
            p,
            true,
            move |s: &mut MainWin| crate::instance_window::open(&s.shared, &edit_id),
        ))
        .child(hero_action(
            "quick-play",
            &crate::icons::GAMEPAD,
            "Quick Play",
            p,
            !card.external,
            move |s: &mut MainWin| {
                s.dialog = Some(crate::dialogs::Dialog::quick_play(quick_id.clone()));
            },
        ))
        .child(hero_action(
            "view-folder",
            &crate::icons::FOLDER,
            "Folder",
            p,
            true,
            move |s: &mut MainWin| {
                let shared = state::lock(&s.shared);
                if let Some(inst) = shared.instances.get(&folder_id) {
                    let _ = std::process::Command::new("xdg-open")
                        .arg(inst.game_root())
                        .spawn();
                }
            },
        ))
        .child(hero_action(
            "copy",
            &crate::icons::COPY,
            "Copy",
            p,
            !card.external,
            move |s: &mut MainWin| {
                let name = {
                    let shared = state::lock(&s.shared);
                    shared
                        .instances
                        .get(&copy_id)
                        .map(|inst| inst.name.clone())
                        .unwrap_or_default()
                };
                s.prompt = Some(prompts::Prompt::copy(copy_id.clone(), name));
            },
        ))
        .child(export_row)
        .child(hero_action(
            "change-group",
            &crate::icons::LAYERS,
            "Group",
            p,
            true,
            move |s: &mut MainWin| {
                let current = {
                    let shared = state::lock(&s.shared);
                    shared
                        .instances
                        .get(&group_id)
                        .and_then(|inst| inst.group.clone())
                        .unwrap_or_default()
                };
                s.prompt = Some(prompts::Prompt::change_group(group_id.clone(), current));
            },
        ));
    #[cfg(target_os = "linux")]
    {
        actions = actions.child(hero_action(
            "shortcut",
            &crate::icons::LINK,
            "Shortcut",
            p,
            true,
            move |s: &mut MainWin| {
                let shared = state::lock(&s.shared);
                if let Some(inst) = shared.instances.get(&shortcut_id) {
                    let paths = shared.paths.clone();
                    let locale = shared.locale;
                    let message =
                        match crate::shortcut::create(&paths, inst) {
                            Ok(path) => locale
                                .format("Created shortcut: {0}", &[&path.display().to_string()]),
                            Err(error) => locale
                                .format("Could not create shortcut: {0}", &[&error.to_string()]),
                        };
                    drop(shared);
                    let mut shared = state::lock(&s.shared);
                    shared.toast = Some((message, std::time::Instant::now()));
                    shared.touch();
                }
            },
        ));
    }
    actions = actions.child(hero_action(
        "delete",
        &crate::icons::TRASH,
        delete_label,
        p,
        delete_enabled,
        move |s: &mut MainWin| {
            s.prompt = Some(prompts::Prompt::delete(delete_id.clone()));
        },
    ));

    ui::elevated_card("jump-back-in", p)
        .w_full()
        .radius(16.0)
        .padding(16.0)
        .gap(13.0)
        .border_gradient(1.0, tint.alpha(0.48), p.accent_tertiary.alpha(0.34))
        .child(
            row()
                .key("hero-heading")
                .center_y()
                .gap(7.0)
                .child(rune::icon(&crate::icons::ROCKET, 15.0).color(p.accent))
                .child(
                    text("Jump back in")
                        .font(type_::SECTION)
                        .color(p.secondary_text),
                )
                .child(el().grow(1.0).h(1.0))
                .child(ui::pill_badge(
                    if running { "Live now" } else { "Featured" },
                    if running { p.success } else { tint },
                    p,
                )),
        )
        .child(
            row()
                .key("hero-main")
                .w_full()
                .flex_wrap()
                .gap(15.0)
                .center_y()
                .child(art_icon)
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(8.0)
                        .child(title)
                        .child(badges),
                )
                .child(cta),
        )
        .child(actions)
}

/// Export-format dropdown trigger + menu, following the launch-options
/// pattern: the trigger is the split-button arrow, the menu surface is
/// pushed into `layer` positioned against it.
fn export_options_menu(s: &MainWin, p: &Palette, kit: &rune_kit::Kit, layer: &mut Vec<El>) -> El {
    use prompts::ExportFormat;
    let locale = state::lock(&s.shared).locale;
    let enabled = state::lock(&s.shared).featured_instance_id().is_some();
    let trigger = row()
        .key("export-options")
        .role("button")
        .label(locale.text("Export format"))
        .w(26.0)
        .h(30.0)
        .center()
        .radius(999.0)
        .fill(if enabled {
            p.accent.alpha(0.12)
        } else {
            p.panel.alpha(0.5)
        })
        .border(
            1.0,
            if enabled {
                p.accent.alpha(0.28)
            } else {
                p.border
            },
        )
        .hover_fill(p.hover)
        .press_fill(p.press)
        .on_press(move |s: &mut MainWin| {
            if enabled {
                s.export_options_open = !s.export_options_open;
            }
        })
        .child(
            rune::icon(&crate::icons::CHEVRON_DOWN, 12.0).color(if enabled {
                p.text
            } else {
                p.muted_text
            }),
        );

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
        menu = menu.item(
            rune_kit::MenuItem::new(label).on_select(move |s: &mut MainWin| {
                s.export_options_open = false;
                if let Some(id) = state::lock(&s.shared).featured_instance_id() {
                    let name = {
                        let shared = state::lock(&s.shared);
                        shared
                            .instances
                            .get(&id)
                            .map(|i| i.name.clone())
                            .unwrap_or_default()
                    };
                    let mut prompt = prompts::Prompt::export(id.clone(), name);
                    prompt.export_format = format;
                    s.prompt = Some(prompt);
                }
            }),
        );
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
    match result
        .and_then(|_| prism_core::InstanceList::remove(&paths, id).map_err(|e| e.to_string()))
    {
        Ok(_) => {
            let mut shared = state::lock(&s.shared);
            if shared.selected.as_deref() == Some(id) {
                shared.selected = None;
            }
            shared.reload_instances();
            shared.toast = Some((
                locale.text("Instance deleted").to_owned(),
                std::time::Instant::now(),
            ));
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
    let (horizon, can_open) = {
        let shared = state::lock(&s.shared);
        let featured = shared.featured_instance_id();
        (
            featured
                .as_deref()
                .and_then(|id| shared.instances.get(id))
                .is_some_and(|i| i.is_external()),
            featured.is_some(),
        )
    };

    let trigger = row()
        .key("launch-options")
        .role("button")
        .label(locale.text("Launch options"))
        .w(30.0)
        .h(32.0)
        .center()
        .radius(10.0)
        .fill(if can_open {
            p.accent.alpha(0.16)
        } else {
            p.panel.alpha(0.5)
        })
        .border(
            1.0,
            if can_open {
                p.accent.alpha(0.3)
            } else {
                p.border
            },
        )
        .hover_fill(p.hover)
        .press_fill(p.press)
        .on_press(move |s: &mut MainWin| {
            if !can_open {
                return;
            }
            s.launch_options_open = !s.launch_options_open;
            if s.launch_options_open {
                refresh_launch_tools(s);
            }
        })
        .child(
            rune::icon(&crate::icons::CHEVRON_DOWN, 12.0).color(if can_open {
                p.text
            } else {
                p.muted_text
            }),
        );

    let mut menu = rune_kit::Menu::new("launch-options-menu")
        .trigger(trigger)
        .open(s.launch_options_open)
        .placement(rune_kit::Placement::BottomEnd)
        .on_close(|s: &mut MainWin| s.launch_options_open = false);

    for (idx, tool) in [
        prism_core::tools::Tool::JProfiler,
        prism_core::tools::Tool::JVisualVM,
    ]
    .iter()
    .enumerate()
    {
        let tool = *tool;
        let valid = !horizon
            && s.launch_tools
                .as_ref()
                .is_some_and(|(_, a, b)| if idx == 0 { *a } else { *b });
        let label = if valid {
            locale.format("Launch with {0}", &[tool.name()])
        } else {
            locale.format(
                "{0} — not set up; Settings → External Tools",
                &[tool.name()],
            )
        };
        let enabled = can_open && valid;
        menu = menu.item(rune_kit::MenuItem::new(label).disabled(!enabled).on_select(
            move |s: &mut MainWin| {
                s.launch_options_open = false;
                if let Some(id) = state::lock(&s.shared).featured_instance_id() {
                    state::lock(&s.shared).selected = Some(id.clone());
                    Shared::start_launch_profiled(&s.shared, &id, None, Some(tool));
                }
            },
        ));
    }
    menu.build(kit, layer)
}

/// Recompute profiler-tool availability for the selected instance (filesystem
/// checks only) and cache it for the open menu.
fn refresh_launch_tools(s: &mut MainWin) {
    let (id, horizon) = {
        let shared = state::lock(&s.shared);
        (
            shared.featured_instance_id(),
            shared
                .featured_instance_id()
                .as_deref()
                .and_then(|id| shared.instances.get(id))
                .is_some_and(|i| i.is_external()),
        )
    };
    let Some(id) = id else { return };
    if s.launch_tools
        .as_ref()
        .is_some_and(|(cached, ..)| *cached == id)
    {
        return;
    }
    let settings = {
        let shared = state::lock(&s.shared);
        prism_core::settings::Settings::load(&shared.paths.global_config())
    };
    let ok = |tool: prism_core::tools::Tool| !horizon && tool.check(&tool.path(&settings)).is_ok();
    s.launch_tools = Some((
        id,
        ok(prism_core::tools::Tool::JProfiler),
        ok(prism_core::tools::Tool::JVisualVM),
    ));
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
                r.state
                    .lock()
                    .map(|s| s.clone())
                    .unwrap_or(state::InstanceRunState::Idle),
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
        .px(12.0)
        .py(6.0)
        .fill(rune::Color::TRANSPARENT)
        .child(
            col()
                .key("console-surface")
                .w_full()
                .h_full()
                .radius(16.0)
                .clip_rounded(16.0)
                .fill(p.surface_glass)
                .border(1.0, p.strong_border.alpha(0.72))
                .shadow(5.0, 20.0, p.shadow_color)
                .child(
                    row()
                        .key("console-header")
                        .w_full()
                        .h(28.0)
                        .px(8.0)
                        .gap(8.0)
                        .center_y()
                        .fill(rune::Color::TRANSPARENT)
                        .child(
                            text(locale.text("Console"))
                                .font(type_::LABEL)
                                .color(p.text)
                                .grow(1.0),
                        )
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
                                .radius(999.0)
                                .fill(p.panel.alpha(0.45))
                                .hover_fill(p.hover)
                                .press_scale(0.95)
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
                ),
        )
}

// -- news + status bars ------------------------------------------------------

fn news_bar(s: &MainWin, p: &Palette) -> El {
    if s.news_dismissed {
        return el().key("news-bar").h(0.0).w(0.0);
    }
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
        .mx(12.0)
        .mt(5.0)
        .px(9.0)
        .center_y()
        .gap(7.0)
        .radius(999.0)
        .fill(p.surface_glass)
        .border(1.0, p.border)
        .shadow(3.0, 14.0, p.shadow_color)
        .child(
            row()
                .key("news-title")
                .role("button")
                .label(headline.clone())
                .grow(1.0)
                .h(22.0)
                .px(6.0)
                .gap(6.0)
                .center_y()
                .radius(999.0)
                .hover_fill(if live {
                    p.hover
                } else {
                    rune::Color::TRANSPARENT
                })
                .on_press(move |_s: &mut MainWin| {
                    if let Some(link) = &link {
                        open_url(link);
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
                .h(22.0)
                .px(8.0)
                .center_y()
                .gap(4.0)
                .radius(4.0)
                .border(1.0, p.border)
                .fill(p.panel)
                .hover_fill(p.hover)
                .on_press(|_s: &mut MainWin| {
                    open_url("https://prismlauncher.org/news/");
                })
                .child(rune::icon(&crate::icons::NEWSPAPER, 14.0).color(p.secondary_text))
                .child(
                    text(locale.text("More News"))
                        .font(type_::LABEL)
                        .color(p.text),
                ),
        )
        .child(
            row()
                .key("news-dismiss")
                .role("button")
                .label("Dismiss news")
                .size(22.0, 22.0)
                .center()
                .radius(999.0)
                .hover_fill(p.hover)
                .press_fill(p.press)
                .on_press(|s: &mut MainWin| s.news_dismissed = true)
                .child(rune::icon(&crate::icons::X, 11.0).color(p.muted_text)),
        )
}

fn status_bar(s: &MainWin, p: &Palette) -> El {
    let shared = state::lock(&s.shared);
    let description = shared.status_description();
    let total_played: u64 = shared
        .instances
        .instances
        .iter()
        .map(|i| i.total_time_played)
        .sum();
    let running_count = shared
        .running
        .values()
        .filter(|r| {
            matches!(
                r.state
                    .lock()
                    .map(|s| s.clone())
                    .unwrap_or(state::InstanceRunState::Idle),
                state::InstanceRunState::Preparing | state::InstanceRunState::Running
            )
        })
        .count();
    let locale = shared.locale;
    drop(shared);

    let mut bar = row()
        .key("status-bar")
        .w_full()
        .h(34.0)
        .px(12.0)
        .center_y()
        .gap(8.0)
        .fill(rune::Color::TRANSPARENT)
        .child(
            text(description)
                .font(type_::MONO_CAPTION)
                .color(p.secondary_text)
                .grow(1.0)
                .min_w(0.0)
                .truncate(),
        );
    bar = bar.child(
        row()
            .key("console-toggle")
            .role("button")
            .label("Toggle console")
            .help("Show or hide the live console")
            .h(24.0)
            .px(8.0)
            .gap(5.0)
            .center()
            .radius(999.0)
            .fill(if s.console_open {
                p.selection
            } else {
                p.surface_glass
            })
            .border(
                1.0,
                if s.console_open {
                    p.accent.alpha(0.55)
                } else {
                    p.border
                },
            )
            .hover_fill(p.hover)
            .press_scale(0.96)
            .on_press(|s: &mut MainWin| s.console_open = !s.console_open)
            .child(
                rune::icon(&crate::icons::TERMINAL, 12.0).color(if s.console_open {
                    p.accent
                } else {
                    p.secondary_text
                }),
            )
            .child(
                text("Console")
                    .font(type_::MONO_CAPTION)
                    .color(p.secondary_text),
            ),
    );
    if running_count > 0 {
        bar = bar.child(
            text(locale.format("{0} running", &[&running_count.to_string()]))
                .font(type_::MONO_CAPTION)
                .color(p.success),
        );
    }
    bar.child(
        text(locale.format(
            "Total playtime: {0}",
            &[&state::format_play_time(locale, total_played)],
        ))
        .font(type_::MONO_CAPTION)
        .color(p.muted_text),
    )
}
