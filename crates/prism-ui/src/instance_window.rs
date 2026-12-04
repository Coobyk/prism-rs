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
use rune::{col, el, row, text, AppSpec, Cx, El, ImageCache, Spring, Transition, Tx, Waker};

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
                shared.instances.get(&s.instance_id).map(|inst| inst.name.clone()),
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
                .child(button_tx("instance-close-kill", "Kill and Close", p, true, |s: &mut InstanceWin, tx| {
                    let id = s.instance_id.clone();
                    state::lock(&s.shared).kill_instance(&id);
                    s.close_prompt = false;
                    tx.close_window();
                })),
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
        .h(34.0)
        .px(12.0)
        .center()
        .radius(5.0)
        .child(text(label).font(type_::LABEL).color(if enabled { p.text } else { p.muted_text }));
    if enabled {
        b = ui::tactile(
            b.fill(p.surface_high)
                .hover_fill(p.hover)
                .press_fill(p.press),
        )
        .on_press_tx(on_press);
    } else {
        b = b.fill(p.surface_high.alpha(0.45));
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
    s.launch_tools = Some((ok(prism_core::tools::Tool::JProfiler), ok(prism_core::tools::Tool::JVisualVM)));
}

/// The "▾" button next to Launch, opening a menu with the profiling tools.
/// Returns the menu trigger element; the menu surface goes into `layer`.
fn launch_options_menu(s: &InstanceWin, p: &Palette, kit: &rune_kit::Kit, running: bool, layer: &mut Vec<El>) -> El {
    let locale = state::lock(&s.shared).locale;

    let trigger = row()
        .key("launch-options")
        .role("button")
        .label(locale.text("Launch options"))
        .w(36.0)
        .h(36.0)
        .center()
        .radius(5.0)
        .fill(p.accent_container)
        .hover_fill(p.accent_container.mix(rune::Color::WHITE, 0.06))
        .press_fill(p.accent_container.mix(rune::Color::BLACK, 0.06))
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

    for (idx, tool) in [prism_core::tools::Tool::JProfiler, prism_core::tools::Tool::JVisualVM]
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
            locale.format("{0} — not set up; Settings → External Tools", &[tool.name()])
        };
        let enabled = valid && !running;
        menu = menu.item(
            rune_kit::MenuItem::new(label)
                .disabled(!enabled)
                .on_select(move |s: &mut InstanceWin| {
                    s.launch_options_open = false;
                    let id = s.instance_id.clone();
                    Shared::start_launch_profiled(&s.shared, &id, None, Some(tool));
                }),
        );
    }
    menu.build(kit, layer)
}

pub fn view(s: &InstanceWin, cx: &mut Cx<InstanceWin>) -> El {
    let (dark, p) = {
        let paths = state::lock(&s.shared).paths.clone();
        let dark = ui::system_dark(&paths, cx.system_dark());
        (dark, ui::palette(dark, &paths))
    };
    let kit = ui::kit(dark, &p);
    let mut layer = Vec::new();

    let shared = state::lock(&s.shared);
    let locale = shared.locale;
    let inst = shared.instances.get(&s.instance_id).cloned();
    let running = shared.is_running(&s.instance_id);
    drop(shared);

    let Some(inst) = inst else {
        return col()
            .w_full()
            .h_full()
            .fill(p.window)
            .center()
            .child(text("Instance not found").font(type_::BODY).color(p.muted_text));
    };

    // Left page list, spanning the full window height (the bottom button row
    // sits under the content column only, not under this sidebar).
    let mut page_list = col()
        .key("page-list")
        .w(202.0)
        .h_full()
        .padding(10.0)
        .gap(4.0)
        .fill(p.surface_low)
        .border_sides([0.0, 1.0, 0.0, 0.0], p.outline_variant);
    for (page, label) in PAGES {
        let page = *page;
        if page == Page::ManagedPack && !prism_core::managed_pack::ManagedPack::present(&inst) {
            continue;
        }
        let selected = s.page == page;
        // Upstream's page rows are icon+text; icons per page below.
        let icon = match page {
            Page::Log => &crate::icons::TERMINAL,
            Page::Version => &crate::icons::PACKAGE,
            Page::ManagedPack => &crate::icons::HARD_DRIVE,
            Page::Mods => &crate::icons::PUZZLE,
            Page::ResourcePacks => &crate::icons::LAYERS,
            Page::TexturePacks => &crate::icons::IMAGE,
            Page::ShaderPacks => &crate::icons::SPARKLES,
            Page::Notes => &crate::icons::NOTE,
            Page::Worlds => &crate::icons::GLOBE,
            Page::Servers => &crate::icons::SERVER,
            Page::Screenshots => &crate::icons::CAMERA,
            Page::Settings => &crate::icons::SETTINGS,
            Page::OtherLogs => &crate::icons::FILE_TEXT,
        };
        page_list = page_list.child(
            ui::tactile(
                row()
                    .key(format!("page-{}", label.replace(' ', "-")))
                    .role("button")
                    .label(*label)
                    .w_full()
                    .h(38.0)
                    .px(10.0)
                    .center_y()
                    .gap(9.0)
                    .radius(5.0)
                    .fill(if selected { p.accent_container } else { rune::Color::TRANSPARENT })
                    .hover_fill(if selected { p.accent_container.mix(rune::Color::WHITE, 0.04) } else { p.hover })
                    .press_fill(if selected { p.accent_container.mix(rune::Color::BLACK, 0.04) } else { p.press }),
            )
                .on_press(move |s: &mut InstanceWin| s.page = page)
                .child(rune::icon(icon, 18.0).color(if selected { p.on_accent_container } else { p.secondary_text }))
                .child(text(locale.text(label)).font(type_::LABEL).color(if selected { p.on_accent_container } else { p.text }).truncate()),
        );
    }

    // The header shows the current page's display name in bold enlarged text,
    // above the content column only (it does not span the sidebar).
    let page_label = PAGES
        .iter()
        .find(|(page, _)| *page == s.page)
        .map(|(_, label)| *label)
        .unwrap_or("");
    let header = row()
        .key("page-header")
        .w_full()
        .h(52.0)
        .px(16.0)
        .center_y()
        .fill(p.surface_low)
        .border_sides([0.0, 0.0, 1.0, 0.0], p.outline_variant)
        .child(text(locale.text(page_label)).font(PAGE_TITLE).color(p.text));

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

    // Bottom button row: Help on the left, an expanding spacer, then Launch
    // (with the launch-options dropdown), Restart (only while running), Kill
    // (always visible, enabled only while running) and Close.
    let launch_id = s.instance_id.clone();
    let launch_options = launch_options_menu(s, &p, &kit, running, &mut layer);
    let launch_row = row()
        .key("launch-row")
        .gap(6.0)
        .child(
            ui::primary_button("launch", Some(&crate::icons::PLAY), locale.text("Launch"), &p, !running, move |s: &mut InstanceWin| {
                Shared::start_launch(&s.shared, &launch_id);
            })
            .min_w(96.0),
        )
        .child(launch_options);

    let mut buttons = row()
        .key("instance-buttons")
        .w_full()
        .h(56.0)
        .px(14.0)
        .gap(8.0)
        .center_y()
        .fill(p.surface_low)
        .border_sides([1.0, 0.0, 0.0, 0.0], p.outline_variant)
        .child(ui::icon_button("help", &crate::icons::HELP, locale.text("Help"), &p, true, |_: &mut InstanceWin| {
            open_url("https://prismlauncher.org/wiki/");
        }))
        .child(el().grow(1.0).h(1.0))
        .child(launch_row);

    if running {
        buttons = buttons.child(ui::icon_button("restart", &crate::icons::REFRESH, locale.text("Restart"), &p, true, |s: &mut InstanceWin| {
            let id = s.instance_id.clone();
            state::lock(&s.shared).kill_instance(&id);
            // Kill is asynchronous: wait for the process to actually exit
            // before relaunching (start_launch no-ops while the instance is
            // still running, so a stuck process simply never restarts).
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
        }));
    }
    let kill_id = s.instance_id.clone();
    buttons = buttons
        .child(ui::icon_button("kill", &crate::icons::X, locale.text("Kill"), &p, running, move |s: &mut InstanceWin| {
            state::lock(&s.shared).kill_instance(&kill_id);
        }))
        .child(button_tx("close", locale.text("Close"), &p, true, |s: &mut InstanceWin, tx: &mut Tx| {
            if state::lock(&s.shared).is_running(&s.instance_id) {
                s.close_prompt = true;
            } else {
                tx.close_window();
            }
        }));

    if s.close_prompt {
        let content = close_prompt_content(s, &p);
        layer.push(ui::modal_backdrop::<InstanceWin>(content, &p, 430.0, close_prompt_cancel));
    }

    let body = row()
        .key("instance-window")
        .w_full()
        .h_full()
        .fill(p.window)
        .motion(Spring::snappy(0.30, 0.05))
        .child(page_list)
        .child(
            col()
                .key("instance-main")
                .grow(1.0)
                .min_w(0.0)
                .h_full()
                .child(header)
                .child(
                    col()
                        .key("page-content")
                        .w_full()
                        .grow(1.0)
                        .min_h(0.0)
                        .child(
                            col()
                                .key(format!("page-surface-{:?}", s.page))
                                .w_full()
                                .grow(1.0)
                                .min_h(0.0)
                                .transition(Transition::offset(0.0, 10.0).combined(Transition::scale(0.985)))
                                .transition_motion(Spring::new(0.30, 0.12), Spring::new(0.18, 0.0))
                                .child(content),
                        ),
                )
                .child(buttons),
        );
    rune_kit::root(body, layer)
}
