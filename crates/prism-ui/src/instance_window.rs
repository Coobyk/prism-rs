//! Per-instance window: pages for one instance (Log, Version, Mods, resource
//! and shader packs, worlds, screenshots, notes, settings, ...).
//!
//! Architecture: one window per instance, opened dynamically with
//! `rune::open_window`. `PAGE_REGISTRY` lists the pages; each page module
//! renders into the content area and owns a slice of `InstanceWin` state.

use crate::state::{self, SharedHandle};
use crate::ui;
use rune::tok::type_;
use rune::{col, row, text, AppSpec, Cx, El, ImageCache, Tx, Waker};

pub struct InstanceWin {
    pub shared: SharedHandle,
    pub instance_id: String,
    pub page: Page,
    pub cache: Option<ImageCache>,
    pub last_revision: u64,
    pub log_follow: bool,
    pub version: crate::version_page::State,
    pub mods: crate::mods_page::State,
    pub resource_packs: crate::resource_packs_page::State,
    pub shader_packs: crate::shader_packs_page::State,
    pub worlds: crate::worlds_page::State,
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
    ShaderPacks,
    Worlds,
    Screenshots,
    Notes,
    Settings,
    OtherLogs,
    ManagedPack,
}

pub const PAGES: &[(Page, &str)] = &[
    (Page::Log, "Minecraft Log"),
    (Page::Version, "Version"),
    (Page::Mods, "Mods"),
    (Page::ResourcePacks, "Resource Packs"),
    (Page::ShaderPacks, "Shader Packs"),
    (Page::Worlds, "Worlds"),
    (Page::Screenshots, "Screenshots"),
    (Page::Notes, "Notes"),
    (Page::Settings, "Settings"),
    (Page::OtherLogs, "Other Logs"),
    (Page::ManagedPack, "Managed Pack"),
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
            version: Default::default(),
            mods: Default::default(),
            resource_packs: Default::default(),
            shader_packs: Default::default(),
            worlds: Default::default(),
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
        let (revision, running) = {
            let shared = state::lock(&s.shared);
            (shared.revision, shared.is_running(&s.instance_id))
        };
        if running {
            tx.wake_after(std::time::Duration::from_millis(250));
        }
        let changed = revision != s.last_revision;
        s.last_revision = revision;
        crate::version_page::poll(s);
        crate::mods_page::poll(s);
        crate::resource_packs_page::poll(s);
        crate::shader_packs_page::poll(s);
        crate::worlds_page::poll(s);
        crate::screenshots_page::poll(s);
        crate::notes_page::poll(s);
        crate::settings_page::poll(s);
        crate::other_logs_page::poll(s);
        crate::managed_pack_page::poll(s);
        changed
    }
}

/// Open (or focus) the window for an instance.
pub fn open(shared: &SharedHandle, instance_id: &str) {
    let key = format!("instance-{instance_id}");
    let shared2 = shared.clone();
    let id = instance_id.to_owned();
    let app_spec = AppSpec {
        setup: Some(InstanceWin::setup),
        poll: Some(InstanceWin::poll),
        ..AppSpec::new("Instance", (900.0, 600.0), || unreachable!(), view)
    };
    let app = rune::App::new(app_spec).init(move || InstanceWin::new(shared2, id));
    rune::open_window(rune::WindowSpec::from_app(key, app));
}

pub fn view(s: &InstanceWin, cx: &mut Cx<InstanceWin>) -> El {
    let p = {
        let paths = state::lock(&s.shared).paths.clone();
        ui::palette(ui::system_dark(&paths, cx.system_dark()), &paths)
    };
    let shared = state::lock(&s.shared);
    let locale = shared.locale;
    let inst = shared.instances.get(&s.instance_id).cloned();
    drop(shared);

    let Some(inst) = inst else {
        return col()
            .w_full()
            .h_full()
            .fill(p.window)
            .center()
            .child(text("Instance not found").font(type_::BODY).color(p.muted_text));
    };

    // Left page list.
    let mut page_list = col()
        .key("page-list")
        .w(180.0)
        .h_full()
        .padding(8.0)
        .gap(2.0)
        .fill(p.panel)
        .border_sides([0.0, 1.0, 0.0, 0.0], p.border);
    for (page, label) in PAGES {
        let page = *page;
        if page == Page::ManagedPack && !prism_core::managed_pack::ManagedPack::present(&inst) {
            continue;
        }
        let selected = s.page == page;
        page_list = page_list.child(
            row()
                .key(format!("page-{}", label.replace(' ', "-")))
                .w_full()
                .h(28.0)
                .px(8.0)
                .center_y()
                .radius(6.0)
                .fill(if selected { p.selection } else { rune::Color::TRANSPARENT })
                .hover_fill(p.hover)
                .on_press(move |s: &mut InstanceWin| s.page = page)
                .child(text(locale.text(label)).font(type_::LABEL).color(p.text)),
        );
    }

    let content = match s.page {
        Page::Log => crate::logs_page::view(s, &p),
        Page::Version => crate::version_page::view(s, &p),
        Page::Mods => crate::mods_page::view(s, &p),
        Page::ResourcePacks => crate::resource_packs_page::view(s, &p),
        Page::ShaderPacks => crate::shader_packs_page::view(s, &p),
        Page::Worlds => crate::worlds_page::view(s, &p),
        Page::Screenshots => crate::screenshots_page::view(s, &p),
        Page::Notes => crate::notes_page::view(s, &p),
        Page::Settings => crate::settings_page::view(s, &p),
        Page::OtherLogs => crate::other_logs_page::view(s, &p),
        Page::ManagedPack => crate::managed_pack_page::view(s, &p),
    };

    col()
        .key("instance-window")
        .w_full()
        .h_full()
        .fill(p.window)
        .child(
            row()
                .key("instance-header")
                .w_full()
                .h(40.0)
                .px(12.0)
                .center_y()
                .fill(p.panel)
                .border_sides([0.0, 0.0, 1.0, 0.0], p.border)
                .child(text(inst.name.clone()).font(type_::TITLE).color(p.text)),
        )
        .child(
            row()
                .key("instance-body")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .child(page_list)
                .child(content),
        )
}
