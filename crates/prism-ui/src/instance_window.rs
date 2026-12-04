//! Per-instance window: pages for one instance (Log, Version, Mods, resource
//! and shader packs, worlds, screenshots, notes, settings, ...).
//!
//! Architecture: one window per instance, opened dynamically with
//! `rune::open_window`. `PAGES` lists the pages; each page module renders into
//! the content area and owns a slice of `InstanceWin` state.
//!
//! The chrome mirrors upstream PrismLauncher's `InstanceWindow`: a full-height
//! page list on the left, and a right column with the current page's name in a
//! header, the page content, and a bottom button row (Help — Launch, Restart,
//! Kill, Close) that spans only the content column.

use crate::state::{self, Shared, SharedHandle};
use crate::ui::{self, Palette};
use rune::tok::type_;
use rune::{col, el, row, text, AppSpec, Cx, El, ImageCache, ScrollSpec, Tx, Waker};

/// The page header's display name: bold and enlarged over the body text.
const PAGE_TITLE: rune::TextStyle = rune::TextStyle::new(15.0, 700.0);

pub struct InstanceWin {
    pub shared: SharedHandle,
    pub instance_id: String,
    pub page: Page,
    pub cache: Option<ImageCache>,
    pub last_revision: u64,
    pub log_follow: bool,
    /// The window title last pushed with `tx.set_title` ("Console window for
    /// <instance>"); tracked so `poll` only re-sets it on renames.
    pub window_title: String,
    /// Launch-options (profiler) dropdown state and the cached per-tool
    /// validity (JProfiler, JVisualVM), computed when the menu first opens.
    pub launch_options_open: bool,
    pub launch_tools: Option<(bool, bool)>,
    /// Close confirmation while this instance is running.
    pub close_prompt: bool,
    pub version: crate::version_page::State,
    pub mods: crate::mods_page::State,
    pub resource_packs: crate::resource_packs_page::State,
    pub texture_packs: crate::texture_packs_page::State,
    pub shader_packs: crate::shader_packs_page::State,
    pub worlds: crate::worlds_page::State,
    pub servers: crate::servers_page::State,
    pub screenshots: crate::screenshots_page::State,
    pub notes: crate::notes_page::State,
    pub settings: crate::settings_page::State,
    pub other_logs: crate::other_logs_page::State,
    pub managed_pack: crate::managed_pack_page::State,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Page {
    Log,
    Version,
    Mods,
    ResourcePacks,
    TexturePacks,
    ShaderPacks,
    Worlds,
    Servers,
    Screenshots,
    Notes,
    Settings,
    OtherLogs,
    ManagedPack,
}

/// Sidebar page order matches upstream PrismLauncher's InstanceWindow: log,
/// version, the managed-pack page (Modrinth/CurseForge, only present for
/// managed instances), mods, packs, notes, worlds, screenshots, settings and
/// other logs.
/// DEVIATION: upstream also has Data Packs, CoreMods and Nilmods pages;
/// the port does not implement them, so they are omitted.
pub const PAGES: &[(Page, &str)] = &[
    (Page::Log, "Minecraft Log"),
    (Page::Version, "Version"),
    (Page::ManagedPack, "Managed Pack"),
    (Page::Mods, "Mods"),
    (Page::ResourcePacks, "Resource Packs"),
    (Page::TexturePacks, "Texture Packs"),
    (Page::ShaderPacks, "Shader Packs"),
    (Page::Notes, "Notes"),
    (Page::Worlds, "Worlds"),
    (Page::Servers, "Servers"),
    (Page::Screenshots, "Screenshots"),
    (Page::Settings, "Settings"),
    (Page::OtherLogs, "Other Logs"),
];

impl InstanceWin {
    pub fn new(shared: SharedHandle, instance_id: String) -> InstanceWin {
        InstanceWin {
            shared,
            instance_id,
            page: Page::Log,
            cache: None,
            last_revision: 0,
            log_follow: true,
            window_title: String::new(),
            launch_options_open: false,
            launch_tools: None,
            close_prompt: false,
            version: Default::default(),
            mods: Default::default(),
            resource_packs: Default::default(),
            texture_packs: Default::default(),
            shader_packs: Default::default(),
            worlds: Default::default(),
            servers: Default::default(),
            screenshots: Default::default(),
            notes: Default::default(),
            settings: Default::default(),
            other_logs: Default::default(),
            managed_pack: Default::default(),
        }
    }

    fn setup(s: &mut InstanceWin, waker: Waker) {
        s.cache = Some(ImageCache::new(waker.clone()));
        state::lock(&s.shared).register_waker(waker);
    }

    fn poll(s: &mut InstanceWin, _clock: f64, tx: &mut Tx) -> bool {
        let (revision, running, name, locale) = {
            let shared = state::lock(&s.shared);
            (
                shared.revision,
                shared.is_running(&s.instance_id),
                shared
                    .instances
                    .get(&s.instance_id)
                    .map(|inst| inst.name.clone()),
                shared.locale,
            )
        };
        if let Some(name) = name {
            let title = locale.format("Console window for {0}", &[&name]);
            if s.window_title != title {
                s.window_title = title.clone();
                tx.set_title(title);
            }
        }
        if running {
            tx.wake_after(std::time::Duration::from_millis(250));
        }
        let changed = revision != s.last_revision;
        s.last_revision = revision;
        crate::version_page::poll(s);
        crate::mods_page::poll(s);
        crate::resource_packs_page::poll(s);
        crate::texture_packs_page::poll(s);
        crate::shader_packs_page::poll(s);
        crate::worlds_page::poll(s);
        crate::servers_page::poll(s);
        crate::screenshots_page::poll(s);
        crate::notes_page::poll(s);
        crate::settings_page::poll(s);
        crate::other_logs_page::poll(s);
        crate::managed_pack_page::poll(s);
        changed
    }
}

fn close_request(s: &mut InstanceWin, _tx: &mut Tx) -> rune::CloseResponse {
    if !state::lock(&s.shared).is_running(&s.instance_id) {
        return rune::CloseResponse::Close;
    }
    s.close_prompt = true;
    rune::CloseResponse::Defer
}

fn close_prompt_cancel(s: &mut InstanceWin) {
    s.close_prompt = false;
}

fn close_prompt_content(_s: &InstanceWin, p: &Palette) -> El {
    col()
        .key("instance-close-running")
        .gap(10.0)
        .child(text("Instance is still running").font(type_::TITLE).color(p.text))
        .child(
            text("Closing this window does not have to stop the game. Choose whether to kill it or keep it running.")
                .font(type_::BODY)
                .color(p.secondary_text),
        )
        .child(
            row()
                .key("instance-close-buttons")
                .w_full()
                .gap(8.0)
                .justify_end()
                .child(button_tx("instance-close-cancel", "Cancel", p, true, |s: &mut InstanceWin, _| {
                    s.close_prompt = false;
                }))
                .child(button_tx("instance-close-keep", "Keep Running", p, true, |s: &mut InstanceWin, tx| {
                    s.close_prompt = false;
                    tx.close_window();
                }))
                .child(danger_button_tx(
                    "instance-close-kill",
                    Some(&crate::icons::SQUARE),
                    "Kill and Close",
                    p,
                    true,
                    |s: &mut InstanceWin, tx| {
                        let id = s.instance_id.clone();
                        state::lock(&s.shared).kill_instance(&id);
                        s.close_prompt = false;
                        tx.close_window();
                    },
                )),
        )
}

/// Open (or focus) the window for an instance.
pub fn open(shared: &SharedHandle, instance_id: &str) {
    let key = format!("instance-{instance_id}");
    let shared2 = shared.clone();
    let id = instance_id.to_owned();
    let app_spec = AppSpec {
        setup: Some(InstanceWin::setup),
        poll: Some(InstanceWin::poll),
        // The real title ("Console window for <instance>") is set from `poll`
        // once the instance name is known.
        ..AppSpec::new("Console window", (900.0, 600.0), || unreachable!(), view)
    };
    let app = rune::App::new(app_spec)
        .init(move || InstanceWin::new(shared2, id))
        .on_close_request(close_request);
    rune::open_window(rune::WindowSpec::from_app(key, app));
}

/// Open a URL in the system browser. RUNE-PORT: GPUI's `cx.open_url` maps to
/// `xdg-open`, matching the folder/button handlers in the main window.
fn open_url(url: &str) {
    let _ = std::process::Command::new("xdg-open").arg(url).spawn();
}

/// `ui::button` variant whose handler also receives `Tx` (the Close button's
/// `tx.close_window`). Same look as `ui::button`.
fn button_tx<S: 'static>(
    key: &'static str,
    label: impl Into<String>,
    p: &Palette,
    enabled: bool,
    on_press: impl Fn(&mut S, &mut Tx) + 'static,
) -> El {
    let label = label.into();
    let mut b = row()
        .key(key)
        .role("button")
        .label(label.clone())
        .h(28.0)
        .px(10.0)
        .center()
        .radius(6.0)
        .child(
            text(label)
                .font(type_::LABEL)
                .color(if enabled { p.text } else { p.muted_text }),
        );
    if enabled {
        b = b
            .fill(p.panel)
            .border(1.0, p.border)
            .hover_fill(p.hover)
            .press_fill(p.press)
            .on_press_tx(on_press);
    } else {
        b = b.fill(p.panel.alpha(0.5)).border(1.0, p.border.alpha(0.5));
    }
    b
}

/// Recompute profiler-tool availability (filesystem checks only) and cache it
/// for the open menu.
fn refresh_launch_tools(s: &mut InstanceWin) {
    if s.launch_tools.is_some() {
        return;
    }
    let (settings, horizon) = {
        let shared = state::lock(&s.shared);
        let horizon = shared
            .instances
            .get(&s.instance_id)
            .is_some_and(|inst| inst.is_external());
        (
            prism_core::settings::Settings::load(&shared.paths.global_config()),
            horizon,
        )
    };
    let ok = |tool: prism_core::tools::Tool| !horizon && tool.check(&tool.path(&settings)).is_ok();
    s.launch_tools = Some((
        ok(prism_core::tools::Tool::JProfiler),
        ok(prism_core::tools::Tool::JVisualVM),
    ));
}

/// The "▾" button next to Launch, opening a menu with the profiling tools.
/// Returns the menu trigger element; the menu surface goes into `layer`.
fn launch_options_menu(
    s: &InstanceWin,
    p: &Palette,
    kit: &rune_kit::Kit,
    running: bool,
    layer: &mut Vec<El>,
) -> El {
    let locale = state::lock(&s.shared).locale;

    let trigger = row()
        .key("launch-options")
        .role("button")
        .label(locale.text("Launch options"))
        .w(32.0)
        .h(32.0)
        .center()
        .radius(10.0)
        .fill(p.surface_glass)
        .border(1.0, p.border.alpha(0.86))
        .hover_fill(p.hover)
        .hover_border(p.accent.alpha(0.45))
        .press_fill(p.press)
        .press_scale(0.96)
        .on_press(|s: &mut InstanceWin| {
            s.launch_options_open = !s.launch_options_open;
            if s.launch_options_open {
                refresh_launch_tools(s);
            }
        })
        .child(rune::icon(&crate::icons::CHEVRON_DOWN, 12.0).color(p.text));

    let mut menu = rune_kit::Menu::new("launch-options-menu")
        .trigger(trigger)
        .open(s.launch_options_open)
        .placement(rune_kit::Placement::TopEnd)
        .on_close(|s: &mut InstanceWin| s.launch_options_open = false);

    for (idx, tool) in [
        prism_core::tools::Tool::JProfiler,
        prism_core::tools::Tool::JVisualVM,
    ]
    .iter()
    .enumerate()
    {
        let tool = *tool;
        let valid = s
            .launch_tools
            .as_ref()
            .is_some_and(|(a, b)| if idx == 0 { *a } else { *b });
        let label = if valid {
            locale.format("Launch with {0}", &[tool.name()])
        } else {
            locale.format(
                "{0} — not set up; Settings → External Tools",
                &[tool.name()],
            )
        };
        let enabled = valid && !running;
        menu = menu.item(rune_kit::MenuItem::new(label).disabled(!enabled).on_select(
            move |s: &mut InstanceWin| {
                s.launch_options_open = false;
                let id = s.instance_id.clone();
                Shared::start_launch_profiled(&s.shared, &id, None, Some(tool));
            },
        ));
    }
    menu.build(kit, layer)
}

fn danger_button_tx<S: 'static>(
    key: impl Into<String>,
    icon: Option<&'static rune::Icon>,
    label: impl Into<String>,
    p: &Palette,
    enabled: bool,
    on_press: impl Fn(&mut S, &mut Tx) + 'static,
) -> El {
    let button = ui::danger_button(key, icon, label, p, enabled, |_s: &mut S| {});
    if enabled {
        button.on_press_tx(on_press)
    } else {
        button
    }
}

fn dock_button<S: 'static>(
    key: &'static str,
    icon: &'static rune::Icon,
    label: impl Into<String>,
    p: &Palette,
    enabled: bool,
    on_press: impl Fn(&mut S) + 'static,
) -> El {
    let label = label.into();
    let fg = if enabled { p.text } else { p.muted_text };
    let mut button = row()
        .key(key)
        .role("button")
        .label(label.clone())
        .h(32.0)
        .px(11.0)
        .center()
        .gap(6.0)
        .radius(10.0)
        .fill(if enabled {
            p.surface_glass
        } else {
            p.panel.alpha(0.45)
        })
        .border(
            1.0,
            if enabled {
                p.border.alpha(0.86)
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

fn dock_button_tx<S: 'static>(
    key: &'static str,
    icon: &'static rune::Icon,
    label: impl Into<String>,
    p: &Palette,
    enabled: bool,
    on_press: impl Fn(&mut S, &mut Tx) + 'static,
) -> El {
    let label = label.into();
    let fg = if enabled { p.text } else { p.muted_text };
    let mut button = row()
        .key(key)
        .role("button")
        .label(label.clone())
        .h(32.0)
        .px(11.0)
        .center()
        .gap(6.0)
        .radius(10.0)
        .fill(if enabled {
            p.surface_glass
        } else {
            p.panel.alpha(0.45)
        })
        .border(
            1.0,
            if enabled {
                p.border.alpha(0.86)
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
            .on_press_tx(on_press);
    }
    button
}

fn page_icon(page: Page) -> &'static rune::Icon {
    match page {
        Page::Log => &crate::icons::TERMINAL,
        Page::Version => &crate::icons::LAYERS,
        Page::ManagedPack | Page::Mods => &crate::icons::PACKAGE,
        Page::ResourcePacks | Page::TexturePacks => &crate::icons::IMAGE,
        Page::ShaderPacks => &crate::icons::SPARKLES,
        Page::Notes | Page::OtherLogs => &crate::icons::FILE_TEXT,
        Page::Worlds | Page::Servers => &crate::icons::GLOBE,
        Page::Screenshots => &crate::icons::CAMERA,
        Page::Settings => &crate::icons::SLIDERS,
    }
}

fn identity_art(
    s: &InstanceWin,
    icon_path: Option<&std::path::PathBuf>,
    name: &str,
    ecosystem: &str,
    running: bool,
    size: f32,
    p: &Palette,
) -> El {
    match (&s.cache, icon_path) {
        (Some(cache), Some(path)) => {
            let image = cache.file(path, size, 2.0);
            let mut tile = el()
                .size(size, size)
                .radius(size * 0.2)
                .clip_rounded(size * 0.2)
                .fill(p.panel)
                .border(
                    1.0,
                    if running {
                        p.success.alpha(0.85)
                    } else {
                        rune::Color::WHITE.alpha(0.2)
                    },
                )
                .pixels_fit(image.pixels(), rune::SurfaceFit::Fit);
            tile = tile.shadow(
                3.0,
                if running { 18.0 } else { 13.0 },
                if running {
                    p.success.alpha(0.32)
                } else {
                    p.shadow_color.alpha(0.45)
                },
            );
            tile
        }
        _ => ui::procedural_instance_art(name, ecosystem, running, size, p),
    }
}

fn identity_card(
    s: &InstanceWin,
    p: &Palette,
    inst: &prism_core::Instance,
    icon_path: Option<&std::path::PathBuf>,
    mc_version: Option<&str>,
    ecosystem: &str,
    running: bool,
    tint: rune::Color,
) -> El {
    let art = identity_art(s, icon_path, &inst.name, ecosystem, running, 54.0, p);
    let mc_label = mc_version.unwrap_or(if inst.is_external() {
        inst.kind_label()
    } else {
        "Minecraft"
    });
    col()
        .key("instance-identity-card")
        .w_full()
        .padding(10.0)
        .gap(9.0)
        .radius(13.0)
        .fill(p.surface_glass)
        .border(1.0, tint.alpha(0.34))
        .child(
            row()
                .key("identity-heading")
                .w_full()
                .gap(10.0)
                .center_y()
                .child(art)
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(3.0)
                        .child(
                            text(inst.name.clone())
                                .font(rune::TextStyle::new(15.0, 760.0))
                                .color(p.text)
                                .truncate(),
                        )
                        .child(
                            text(state::format_last_played(inst.last_launch))
                                .font(type_::MONO_CAPTION)
                                .color(p.secondary_text)
                                .truncate(),
                        ),
                ),
        )
        .child(
            row()
                .key("identity-badges")
                .w_full()
                .flex_wrap()
                .gap(5.0)
                .child(ui::icon_pill_badge(
                    &crate::icons::GAMEPAD,
                    mc_label,
                    p.badge_java,
                    p,
                ))
                .child(ui::icon_pill_badge(
                    &crate::icons::SPARKLES,
                    ecosystem,
                    tint,
                    p,
                ))
                .child(ui::icon_pill_badge(
                    &crate::icons::CLOCK,
                    state::format_playtime(inst.total_time_played),
                    p.accent_secondary,
                    p,
                )),
        )
}

fn run_status_pill(run_state: &state::InstanceRunState, p: &Palette) -> Option<El> {
    match run_state {
        state::InstanceRunState::Preparing => {
            Some(ui::spectral_progress_pill("Launching…", p.accent, p))
        }
        state::InstanceRunState::Running => {
            Some(ui::spectral_progress_pill("Running", p.success, p))
        }
        state::InstanceRunState::Crashed(_) => Some(ui::icon_pill_badge(
            &crate::icons::X,
            "Crashed",
            p.danger,
            p,
        )),
        state::InstanceRunState::Idle | state::InstanceRunState::Finished => None,
    }
}

fn page_header(
    page: Page,
    label: &'static str,
    run_state: &state::InstanceRunState,
    p: &Palette,
    tint: rune::Color,
) -> El {
    let mut content = row()
        .key("page-header")
        .w_full()
        .h(52.0)
        .px(14.0)
        .center_y()
        .gap(10.0)
        .child(
            el().size(32.0, 32.0)
                .radius(11.0)
                .center()
                .fill(tint.alpha(if p.dark { 0.18 } else { 0.13 }))
                .border(1.0, tint.alpha(0.36))
                .child(rune::icon(page_icon(page), 16.0).color(tint)),
        )
        .child(text(label).font(PAGE_TITLE).color(p.text).truncate())
        .child(el().grow(1.0).h(1.0));
    if let Some(status) = run_status_pill(run_state, p) {
        content = content.child(status);
    }
    ui::elevated_card("page-header-card", p)
        .w_full()
        .border_gradient(1.0, tint.alpha(0.32), p.accent_tertiary.alpha(0.2))
        .child(content)
}

pub fn view(s: &InstanceWin, cx: &mut Cx<InstanceWin>) -> El {
    let (dark, p) = {
        let paths = state::lock(&s.shared).paths.clone();
        let dark = ui::system_dark(&paths, cx.system_dark());
        (dark, ui::palette(dark, &paths))
    };
    let kit = rune_kit::Kit::neutral(dark);
    let mut layer = Vec::new();

    let (locale, inst, running, run_state, mc_version, loader, icon_path) = {
        let shared = state::lock(&s.shared);
        let inst = shared.instances.get(&s.instance_id).cloned();
        (
            shared.locale,
            inst.clone(),
            shared.is_running(&s.instance_id),
            shared.instance_run_state(&s.instance_id),
            inst.as_ref()
                .and_then(|inst| shared.instance_mc_version(inst)),
            inst.as_ref()
                .and_then(|inst| shared.instance_loader_label(inst)),
            inst.as_ref()
                .and_then(|inst| shared.instance_icon_path(inst)),
        )
    };

    let Some(inst) = inst else {
        return col()
            .w_full()
            .h_full()
            .fill(p.window)
            .child(ui::ambient_prism_backdrop("instance-ambient", &p, None))
            .center()
            .child(
                text("Instance not found")
                    .font(type_::BODY)
                    .color(p.muted_text),
            );
    };

    let ecosystem = loader.unwrap_or(if inst.is_external() {
        inst.kind_label()
    } else {
        "Vanilla"
    });
    let tint = if matches!(&run_state, state::InstanceRunState::Running) {
        p.success
    } else {
        ui::accent_for_tag(ecosystem, &p)
    };

    let identity = identity_card(
        s,
        &p,
        &inst,
        icon_path.as_ref(),
        mc_version.as_deref(),
        ecosystem,
        running,
        tint,
    );

    let mut nav = col().key("instance-nav").w_full().gap(4.0);
    for (page, label) in PAGES {
        let page = *page;
        if page == Page::ManagedPack && !prism_core::managed_pack::ManagedPack::present(&inst) {
            continue;
        }
        let selected = s.page == page;
        nav = nav.child(
            ui::nav_pill(
                format!("page-{}", label.replace(' ', "-")),
                page_icon(page),
                locale.text(label),
                selected,
                &p,
                move |s: &mut InstanceWin| s.page = page,
            )
            .w_full(),
        );
    }

    let page_list = ui::elevated_card("page-list", &p)
        .w(226.0)
        .h_full()
        .padding(10.0)
        .gap(10.0)
        .border_gradient(1.0, tint.alpha(0.38), p.accent_tertiary.alpha(0.22))
        .child(identity)
        .child(
            el().key("instance-nav-divider")
                .w_full()
                .h(1.0)
                .fill(p.border.alpha(0.62)),
        )
        .child(
            col()
                .key("instance-nav-scroll")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .scroll(ScrollSpec::default())
                .child(nav),
        );

    let page_label = PAGES
        .iter()
        .find(|(page, _)| *page == s.page)
        .map(|(_, label)| *label)
        .unwrap_or("");
    let header = page_header(s.page, locale.text(page_label), &run_state, &p, tint);

    let content = match s.page {
        Page::Log => crate::logs_page::view(s, &p),
        Page::Version => crate::version_page::view(s, &p),
        Page::Mods => crate::mods_page::view(s, &p),
        Page::ResourcePacks => crate::resource_packs_page::view(s, &p),
        Page::TexturePacks => crate::texture_packs_page::view(s, &p),
        Page::ShaderPacks => crate::shader_packs_page::view(s, &p),
        Page::Worlds => crate::worlds_page::view(s, &p),
        Page::Servers => crate::servers_page::view(s, &p),
        Page::Screenshots => crate::screenshots_page::view(s, &p),
        Page::Notes => crate::notes_page::view(s, &p),
        Page::Settings => crate::settings_page::view(s, &p),
        Page::OtherLogs => crate::other_logs_page::view(s, &p),
        Page::ManagedPack => crate::managed_pack_page::view(s, &p),
    };

    let launch_id = s.instance_id.clone();
    let launch_options = launch_options_menu(s, &p, &kit, running, &mut layer);
    let mut launch_row = row().key("launch-row").gap(8.0).center_y();
    match &run_state {
        state::InstanceRunState::Preparing => {
            launch_row = launch_row.child(ui::spectral_progress_pill(
                locale.text("Launching…"),
                p.accent,
                &p,
            ));
        }
        state::InstanceRunState::Running => {
            launch_row = launch_row.child(ui::spectral_progress_pill(
                locale.text("Running"),
                p.success,
                &p,
            ));
        }
        state::InstanceRunState::Idle
        | state::InstanceRunState::Finished
        | state::InstanceRunState::Crashed(_) => {
            launch_row = launch_row.child(ui::spectral_button(
                "launch",
                Some(&crate::icons::PLAY),
                locale.text("Launch"),
                &p,
                true,
                move |s: &mut InstanceWin| {
                    Shared::start_launch(&s.shared, &launch_id);
                },
            ));
        }
    }
    launch_row = launch_row.child(launch_options);

    let mut actions = row()
        .key("instance-buttons")
        .w_full()
        .center_y()
        .gap(8.0)
        .child(dock_button(
            "help",
            &crate::icons::HELP,
            locale.text("Help"),
            &p,
            true,
            |_: &mut InstanceWin| {
                open_url("https://prismlauncher.org/wiki/");
            },
        ))
        .child(el().grow(1.0).h(1.0))
        .child(launch_row);

    if running {
        actions = actions.child(dock_button(
            "restart",
            &crate::icons::REFRESH,
            locale.text("Restart"),
            &p,
            true,
            |s: &mut InstanceWin| {
                let id = s.instance_id.clone();
                state::lock(&s.shared).kill_instance(&id);
                let handle = s.shared.clone();
                std::thread::spawn(move || {
                    for _ in 0..120 {
                        if !state::lock(&handle).is_running(&id) {
                            break;
                        }
                        std::thread::sleep(std::time::Duration::from_millis(250));
                    }
                    Shared::start_launch(&handle, &id);
                });
            },
        ));
    }
    let kill_id = s.instance_id.clone();
    actions = actions
        .child(ui::danger_button(
            "kill",
            Some(&crate::icons::SQUARE),
            locale.text("Kill"),
            &p,
            running,
            move |s: &mut InstanceWin| {
                state::lock(&s.shared).kill_instance(&kill_id);
            },
        ))
        .child(dock_button_tx(
            "close",
            &crate::icons::X,
            locale.text("Close"),
            &p,
            true,
            |s: &mut InstanceWin, tx: &mut Tx| {
                if state::lock(&s.shared).is_running(&s.instance_id) {
                    s.close_prompt = true;
                } else {
                    tx.close_window();
                }
            },
        ));

    let dock = ui::elevated_card("instance-control-dock", &p)
        .w_full()
        .padding(8.0)
        .border_gradient(1.0, tint.alpha(0.3), p.accent_tertiary.alpha(0.2))
        .child(actions);

    if s.close_prompt {
        let content = close_prompt_content(s, &p);
        layer.push(ui::modal_backdrop::<InstanceWin>(
            content,
            &p,
            430.0,
            close_prompt_cancel,
        ));
    }

    let main = col()
        .key("instance-main")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .gap(10.0)
        .child(header)
        .child(
            col()
                .key("page-content")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .child(content),
        )
        .child(dock);

    let shell = row()
        .key("instance-window")
        .w_full()
        .h_full()
        .padding(12.0)
        .gap(12.0)
        .child(page_list)
        .child(main);

    let body = col()
        .key("instance-window-base")
        .w_full()
        .h_full()
        .fill(p.window)
        .child(ui::ambient_prism_backdrop(
            "instance-ambient",
            &p,
            Some(tint),
        ))
        .child(shell);
    rune_kit::root(body, layer)
}
