//! FTB (Feed The Beast) modpack browser and FTB App instance importer.
//!
//! Port of `legacy/ftb_page.rs`: two modes share one window implementation —
//! `open` browses the public FTB catalog and installs packs as new instances,
//! `open_app_import` scans a local FTB App instances directory and imports one.

use crate::state::{self, SharedHandle, TaskSlot};
use crate::ui::{self, Palette};
use prism_core::import::ImportOutcome;
use prism_core::import_ftb::AppInstance;
use prism_core::modplatform::ftb::{self, filter_catalog, FtbApi, Pack, Sort};
use rune::tok::type_;
use rune::{
    col, el, row, text, text_input, AppSpec, Cx, El, FileDialogOptions, ImageCache, ScrollSpec,
    TextEdit, TextStyle, Tx, Waker,
};
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Instant;

const PAGE_SIZE: usize = 50;
const TITLE: TextStyle = TextStyle::new(20.0, 700.0);
const SUBTITLE: TextStyle = TextStyle::new(12.0, 400.0);

type CatalogResult = Result<(Vec<Pack>, Vec<AppInstance>), String>;
type ArtworkResult = HashMap<u64, PathBuf>;

pub struct FtbWin {
    pub shared: SharedHandle,
    local: bool,
    api: FtbApi,
    cache: Option<ImageCache>,
    search: TextEdit,
    root: TextEdit,
    packs: Vec<Pack>,
    filtered: Vec<Pack>,
    filtered_query: String,
    filtered_sort: Sort,
    packs_dirty: bool,
    last_query: String,
    artwork: HashMap<u64, PathBuf>,
    instances: Vec<AppInstance>,
    selected: Option<u64>,
    version: Option<u64>,
    selected_local: Option<PathBuf>,
    sort: Sort,
    visible: usize,
    busy: bool,
    status: String,
    catalog_slot: TaskSlot<CatalogResult>,
    artwork_slot: TaskSlot<ArtworkResult>,
    install_slot: TaskSlot<Result<ImportOutcome, String>>,
    progress_slot: TaskSlot<String>,
}

impl FtbWin {
    pub fn new(shared: SharedHandle, local: bool) -> FtbWin {
        let discover = prism_core::import_ftb::discover_root();
        let downloader = state::lock(&shared).runtime.downloader.clone();
        let mut win = FtbWin {
            shared,
            local,
            api: FtbApi::new(downloader),
            cache: None,
            search: TextEdit::new(""),
            root: TextEdit::new(
                discover
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_default(),
            ),
            packs: Vec::new(),
            filtered: Vec::new(),
            filtered_query: String::new(),
            filtered_sort: Sort::Plays,
            packs_dirty: true,
            last_query: String::new(),
            artwork: HashMap::new(),
            instances: Vec::new(),
            selected: None,
            version: None,
            selected_local: None,
            sort: Sort::Plays,
            visible: PAGE_SIZE,
            busy: false,
            status: String::new(),
            catalog_slot: state::task_slot(),
            artwork_slot: state::task_slot(),
            install_slot: state::task_slot(),
            progress_slot: state::task_slot(),
        };
        win.start_load(false);
        win
    }

    fn setup(s: &mut FtbWin, waker: Waker) {
        s.cache = Some(ImageCache::new(waker.clone()));
        state::lock(&s.shared).register_waker(waker);
    }

    fn poll(s: &mut FtbWin, _clock: f64, tx: &mut Tx) -> bool {
        let mut changed = false;

        let catalog = state::slot_lock(&s.catalog_slot).take();
        if let Some(result) = catalog {
            s.busy = false;
            match result {
                Ok((packs, instances)) => {
                    s.status = if packs.is_empty() && instances.is_empty() {
                        "No instances or packs found.".into()
                    } else if s.local {
                        "Select an instance to import.".into()
                    } else {
                        "Select a pack to import.".into()
                    };
                    s.packs = packs;
                    s.instances = instances;
                    s.packs_dirty = true;
                    s.visible = PAGE_SIZE;
                    if !s.local {
                        s.start_artwork();
                    }
                }
                Err(error) => s.status = format!("Could not load FTB: {error}"),
            }
            changed = true;
        }

        let artwork = state::slot_lock(&s.artwork_slot).take();
        if let Some(map) = artwork {
            s.artwork = map;
            changed = true;
        }

        let progress = state::slot_lock(&s.progress_slot).take();
        if let Some(message) = progress {
            if s.busy {
                s.status = message;
                changed = true;
            }
        }

        let install = state::slot_lock(&s.install_slot).take();
        if let Some(result) = install {
            s.busy = false;
            match result {
                Ok(outcome) => {
                    let message = if outcome.missing_files.is_empty() {
                        format!("Imported: {}", outcome.instance.name)
                    } else {
                        format!(
                            "Imported: {} — {} manual downloads required; see curseforge-missing-files.txt in the instance folder.",
                            outcome.instance.name,
                            outcome.missing_files.len()
                        )
                    };
                    {
                        let mut shared = state::lock(&s.shared);
                        shared.reload_instances();
                        shared.selected = Some(outcome.instance.id.clone());
                        shared.toast = Some((message.clone(), Instant::now()));
                        shared.touch();
                    }
                    s.status = message;
                }
                Err(error) => s.status = format!("Import failed: {error}"),
            }
            changed = true;
        }

        // Keep the client-side catalog filter fresh for the current query/sort.
        if s.search.text != s.last_query {
            s.last_query = s.search.text.clone();
            s.visible = PAGE_SIZE;
            changed = true;
        }
        if !s.local
            && (s.packs_dirty || s.search.text != s.filtered_query || s.sort != s.filtered_sort)
        {
            s.filtered = filter_catalog(&s.packs, &s.search.text, s.sort);
            s.filtered_query = s.search.text.clone();
            s.filtered_sort = s.sort;
            s.packs_dirty = false;
            s.visible = PAGE_SIZE;
            changed = true;
        }

        if s.busy {
            tx.wake_after(std::time::Duration::from_millis(250));
        }
        changed
    }

    fn start_load(&mut self, force: bool) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.status = if self.local {
            "Scanning instances…".into()
        } else {
            "Loading FTB catalog…".into()
        };
        self.selected = None;
        self.selected_local = None;
        self.visible = PAGE_SIZE;

        let (runtime, api, root, local) = {
            let shared = state::lock(&self.shared);
            (
                shared.runtime.clone(),
                self.api.clone(),
                PathBuf::from(self.root.text.clone()),
                self.local,
            )
        };
        let slot = self.catalog_slot.clone();
        let handle = self.shared.clone();
        runtime.spawn(async move {
            let result = if local {
                tokio::task::spawn_blocking(move || prism_core::import_ftb::scan(&root))
                    .await
                    .map_err(|e| e.to_string())
                    .and_then(|r| r.map_err(|e| e.to_string()))
                    .map(|instances| (Vec::new(), instances))
            } else {
                api.catalog(force)
                    .await
                    .map(|packs| (packs, Vec::new()))
                    .map_err(|e| e.to_string())
            };
            *state::slot_lock(&slot) = Some(result);
            state::wake(&handle);
        });
    }

    fn start_artwork(&mut self) {
        let (runtime, downloader, paths) = {
            let shared = state::lock(&self.shared);
            (
                shared.runtime.clone(),
                shared.runtime.downloader.clone(),
                shared.paths.clone(),
            )
        };
        let cache_dir = paths.cache_dir().join("ftb-artwork");
        let images: HashMap<u64, (String, PathBuf)> = self
            .packs
            .iter()
            .filter_map(|pack| {
                pack.art.iter().find(|art| art.kind == "square").map(|art| {
                    (
                        pack.id,
                        (art.url.clone(), cache_dir.join(format!("{}.png", pack.id))),
                    )
                })
            })
            .collect();
        if images.is_empty() {
            return;
        }
        let slot = self.artwork_slot.clone();
        let handle = self.shared.clone();
        runtime.spawn(async move {
            let requests: Vec<prism_core::net::DownloadRequest> = images
                .values()
                .map(|(url, path)| prism_core::net::DownloadRequest::new(url.clone(), path.clone()))
                .collect();
            let _ = downloader.download_all(requests, 3, |_| {}).await;
            let map: ArtworkResult = images
                .into_iter()
                .filter_map(|(id, (_, path))| path.is_file().then_some((id, path)))
                .collect();
            *state::slot_lock(&slot) = Some(map);
            state::wake(&handle);
        });
    }

    fn choose_directory(&mut self, tx: &mut Tx) {
        tx.open_folder(
            FileDialogOptions {
                title: "Select FTB App instances directory".into(),
                ..Default::default()
            },
            |s: &mut FtbWin, result, _tx| match result {
                Ok(Some(path)) => {
                    s.root.replace_text(path.to_string_lossy().into_owned());
                    s.start_load(false);
                }
                Ok(None) => {}
                Err(_) => {
                    s.status =
                        "Could not open directory picker; enter a path and click Scan.".into()
                }
            },
        );
    }

    fn start_install(&mut self) {
        if self.busy {
            return;
        }
        let source = if self.local {
            let Some(path) = &self.selected_local else {
                return;
            };
            path.to_string_lossy().into_owned()
        } else {
            let (Some(pack), Some(version)) = (self.selected, self.version) else {
                return;
            };
            format!("ftb:{pack}:{version}")
        };
        self.busy = true;
        self.status =
            "Importing… downloading and verifying files. This may take several minutes.".into();

        let (runtime, paths, downloader, api) = {
            let shared = state::lock(&self.shared);
            (
                shared.runtime.clone(),
                shared.paths.clone(),
                shared.runtime.downloader.clone(),
                self.api.clone(),
            )
        };
        let progress = self.progress_slot.clone();
        let api = api.with_progress(move |message| {
            *state::slot_lock(&progress) = Some(message);
        });
        let slot = self.install_slot.clone();
        let handle = self.shared.clone();
        runtime.spawn(async move {
            let result = match ftb::Source::parse(&source) {
                Ok(Some(source)) => api
                    .install(&paths, source.pack, source.version)
                    .await
                    .map_err(|e| e.to_string()),
                Ok(None) => prism_core::import::import_source(&paths, &source, &downloader)
                    .await
                    .map_err(|e| e.to_string()),
                Err(e) => Err(e.to_string()),
            };
            *state::slot_lock(&slot) = Some(result);
            state::wake(&handle);
        });
    }
}

/// Open the FTB modpack catalog browser.
pub fn open(shared: &SharedHandle) {
    open_mode(shared, false);
}

/// Open the FTB App instances importer.
pub fn open_app_import(shared: &SharedHandle) {
    open_mode(shared, true);
}

fn open_mode(shared: &SharedHandle, local: bool) {
    let (key, title) = if local {
        ("ftb-app", "FTB App Import")
    } else {
        ("ftb", "FTB Modpacks")
    };
    let shared2 = shared.clone();
    let spec = AppSpec {
        setup: Some(FtbWin::setup),
        poll: Some(FtbWin::poll),
        min_size: Some((780.0, 620.0)),
        ..AppSpec::new(title, (980.0, 640.0), || unreachable!(), view)
    };
    let app = rune::App::new(spec).init(move || FtbWin::new(shared2, local));
    rune::open_window(rune::WindowSpec::from_app(key, app));
}

pub fn view(s: &FtbWin, cx: &mut Cx<FtbWin>) -> El {
    let p = {
        let paths = state::lock(&s.shared).paths.clone();
        ui::palette(ui::system_dark(&paths, cx.system_dark()), &paths)
    };
    let scale = cx.env().scale;

    let mut panel = col()
        .key("ftb-window")
        .w_full()
        .h_full()
        .padding(16.0)
        .gap(12.0)
        .fill(p.window)
        .child(ui::ambient_prism_backdrop(
            "ftb-backdrop",
            &p,
            Some(ui::accent_for_tag("ftb", &p)),
        ))
        .child(
            row()
                .key("ftb-header")
                .w_full()
                .center_y()
                .child(
                    col()
                        .gap(2.0)
                        .grow(1.0)
                        .child(
                            row()
                                .gap(8.0)
                                .center_y()
                                .child(
                                    text(if s.local { "FTB App Import" } else { "FTB Modpacks" })
                                        .font(TITLE)
                                        .color(p.text),
                                )
                                .child(ui::icon_pill_badge(
                                    &crate::icons::FLAME,
                                    if s.local { "FTB App" } else { "FTB" },
                                    ui::accent_for_tag("ftb", &p),
                                    &p,
                                )),
                        )
                        .child(
                            text(if s.local {
                                "Bring your worlds, settings and playtime into Spectra Launcher."
                            } else {
                                "Discover your next adventure. Install a pack directly from Feed The Beast."
                            })
                            .font(SUBTITLE)
                            .color(p.muted_text),
                        ),
                )
                .child(ui::button("ftb-app-import", "FTB App Import", &p, !s.local, |s: &mut FtbWin| {
                    open_app_import(&s.shared);
                })),
        );

    if s.local {
        panel = panel.child(
            col()
                .gap(6.0)
                .child(
                    text("FTB APP INSTANCES DIRECTORY")
                        .font(type_::SECTION)
                        .color(p.muted_text),
                )
                .child(
                    row()
                        .gap(8.0)
                        .center_y()
                        .child(
                            text_input(&s.root, type_::BODY)
                                .key("ftb-root")
                                .single_line()
                                .grow(1.0)
                                .min_w(0.0)
                                .h(30.0)
                                .px(8.0)
                                .border(1.0, p.border)
                                .radius(6.0)
                                .placeholder("FTB App instances directory", p.muted_text)
                                .on_edit(|s: &mut FtbWin| &mut s.root),
                        )
                        .child(button_tx(
                            "ftb-directory",
                            "Choose…",
                            &p,
                            !s.busy,
                            |s: &mut FtbWin, tx: &mut Tx| s.choose_directory(tx),
                        ))
                        .child(ui::button(
                            "ftb-scan",
                            "Rescan",
                            &p,
                            !s.busy,
                            |s: &mut FtbWin| s.start_load(false),
                        )),
                ),
        );
        panel = panel.child(
            text_input(&s.search, type_::BODY)
                .key("ftb-local-search")
                .single_line()
                .w_full()
                .h(34.0)
                .px(14.0)
                .border(1.0, p.border)
                .radius(999.0)
                .placeholder("Search by name…", p.muted_text)
                .on_edit(|s: &mut FtbWin| &mut s.search),
        );
    } else {
        let mut sorts = row()
            .gap(8.0)
            .center_y()
            .child(text("Sort by").font(type_::LABEL).color(p.muted_text));
        for (sort, label, id) in [
            (Sort::Plays, "Plays", "ftb-plays"),
            (Sort::Installs, "Installs", "ftb-installs"),
            (Sort::Name, "Name", "ftb-name"),
        ] {
            sorts = sorts.child(chip(
                id,
                label,
                &p,
                s.sort == sort,
                move |s: &mut FtbWin| s.sort = sort,
            ));
        }
        panel = panel.child(
            row()
                .gap(10.0)
                .center_y()
                .child(
                    text_input(&s.search, type_::BODY)
                        .key("ftb-search")
                        .single_line()
                        .grow(1.0)
                        .min_w(0.0)
                        .h(34.0)
                        .px(14.0)
                        .border(1.0, p.border)
                        .radius(999.0)
                        .placeholder("Search by name…", p.muted_text)
                        .on_edit(|s: &mut FtbWin| &mut s.search),
                )
                .child(sorts)
                .child(ui::button(
                    "ftb-retry",
                    if s.busy && s.packs.is_empty() {
                        "Loading…"
                    } else {
                        "Refresh"
                    },
                    &p,
                    !s.busy,
                    |s: &mut FtbWin| s.start_load(true),
                )),
        );
    }

    let mut list = col()
        .key("ftb-list")
        .w(310.0)
        .h_full()
        .min_h(0.0)
        .padding(4.0)
        .gap(2.0)
        .fill(p.base)
        .radius(12.0)
        .border(1.0, p.border)
        .scroll(ScrollSpec::default());

    let query = s.search.text.trim().to_lowercase();
    if s.local {
        let mut shown = 0usize;
        let mut total = 0usize;
        for (i, instance) in s.instances.iter().enumerate() {
            if !instance.name.to_lowercase().contains(&query) {
                continue;
            }
            total += 1;
            if shown >= s.visible {
                continue;
            }
            shown += 1;
            let path = instance.path.clone();
            let selected = s.selected_local.as_ref() == Some(&path);
            let name = plain(&instance.name);
            let subtitle = format!(
                "Minecraft {} · {}",
                instance.minecraft,
                local_loader(instance)
            );
            list = list.child(
                row()
                    .key(format!("ftb-local-{i}"))
                    .role("button")
                    .label(name.clone())
                    .w_full()
                    .px(10.0)
                    .py(8.0)
                    .gap(8.0)
                    .center_y()
                    .radius(12.0)
                    .fill(if selected {
                        p.selection
                    } else {
                        p.surface_elevated
                    })
                    .border(1.0, if selected { p.accent } else { p.border })
                    .hover_fill(p.hover)
                    .press_scale(0.98)
                    .on_press(move |s: &mut FtbWin| {
                        if !s.busy {
                            s.selected_local = Some(path.clone());
                            s.status = "Ready to import into a new instance.".into();
                        }
                    })
                    .child(
                        col()
                            .grow(1.0)
                            .min_w(0.0)
                            .gap(2.0)
                            .child(text(name).font(type_::LABEL).color(p.text).truncate())
                            .child(text(subtitle).font(type_::MONO_CAPTION).color(p.muted_text)),
                    ),
            );
        }
        if s.visible < total {
            list = list.child(show_more(&p, s.visible, total, |s: &mut FtbWin| {
                s.visible += PAGE_SIZE
            }));
        }
    } else {
        for (i, pack) in s.filtered.iter().enumerate().take(s.visible) {
            let id = pack.id;
            let selected = s.selected == Some(id);
            let name = plain(&pack.name);
            let plays = format!("{} plays", count(pack.plays));
            let artwork = s.artwork.get(&id).cloned();
            let icon = match (artwork, &s.cache) {
                (Some(path), Some(cache)) => {
                    let image = cache.file(path, 42.0, scale);
                    el().size(42.0, 42.0)
                        .radius(6.0)
                        .clip_soft(0.0)
                        .pixels(image.pixels())
                }
                _ => el().size(42.0, 42.0).radius(6.0).fill(p.hover),
            };
            list = list.child(
                row()
                    .key(format!("ftb-pack-{i}"))
                    .role("button")
                    .label(name.clone())
                    .w_full()
                    .px(8.0)
                    .py(8.0)
                    .gap(8.0)
                    .center_y()
                    .radius(12.0)
                    .fill(if selected {
                        p.selection
                    } else {
                        p.surface_elevated
                    })
                    .border(1.0, if selected { p.accent } else { p.border })
                    .hover_fill(p.hover)
                    .press_scale(0.98)
                    .on_press(move |s: &mut FtbWin| {
                        if s.busy {
                            return;
                        }
                        s.selected = Some(id);
                        s.status = "Choose a version, then install into a new instance.".into();
                        s.version = None;
                    })
                    .child(icon)
                    .child(
                        col()
                            .grow(1.0)
                            .min_w(0.0)
                            .gap(2.0)
                            .child(text(name).font(type_::LABEL).color(p.text).truncate())
                            .child(text(plays).font(type_::MONO_CAPTION).color(p.muted_text)),
                    ),
            );
        }
        if s.visible < s.filtered.len() {
            list = list.child(show_more(
                &p,
                s.visible,
                s.filtered.len(),
                |s: &mut FtbWin| s.visible += PAGE_SIZE,
            ));
        }
    }

    let mut detail = col()
        .key("ftb-detail")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .padding(16.0)
        .gap(10.0)
        .fill(p.surface_elevated)
        .radius(12.0)
        .border(1.0, p.border)
        .scroll(ScrollSpec::default());

    if let Some(pack) = s.packs.iter().find(|p| Some(p.id) == s.selected) {
        detail = detail
            .child(text(plain(&pack.name)).font(TITLE).color(p.text).wrap())
            .child(
                text(plain(&pack.synopsis))
                    .font(type_::BODY)
                    .color(p.text)
                    .wrap(),
            )
            .child(
                text(format!(
                    "By {}",
                    pack.authors
                        .iter()
                        .map(|a| plain(&a.name))
                        .collect::<Vec<_>>()
                        .join(", ")
                ))
                .font(type_::LABEL)
                .color(p.muted_text),
            )
            .child(
                text(format!(
                    "{} plays  ·  {} installs",
                    count(pack.plays),
                    count(pack.installs)
                ))
                .font(type_::MONO_CAPTION)
                .color(p.secondary_text),
            );
        if !pack.tags.is_empty() {
            detail = detail.child(row().gap(6.0).flex_wrap().children(
                pack.tags.iter().enumerate().map(|(i, tag)| {
                    el().key(format!("ftb-tag-{i}"))
                        .px(8.0)
                        .py(2.0)
                        .radius(999.0)
                        .fill(p.surface_elevated)
                        .border(1.0, p.border)
                        .child(
                            text(plain(&tag.name))
                                .font(type_::SECTION)
                                .color(p.secondary_text),
                        )
                }),
            ));
        }
        detail = detail.child(text("Choose a version").font(type_::TITLE).color(p.text));
        let mut versions: Vec<_> = pack.versions.iter().collect();
        versions.sort_by_key(|v| std::cmp::Reverse((v.updated, v.id)));
        let mut picker = col()
            .key("ftb-versions")
            .h(208.0)
            .padding(4.0)
            .gap(2.0)
            .fill(p.base)
            .radius(12.0)
            .border(1.0, p.border)
            .scroll(ScrollSpec::default());
        for (i, version) in versions.iter().enumerate() {
            let id = version.id;
            let selected = s.version == Some(id);
            let release = if version.release_type.is_empty() {
                "Release".to_string()
            } else {
                plain(&version.release_type)
            };
            let targets = target_label(&version.targets);
            let release_tint = ui::accent_for_tag(&release, &p);
            picker = picker.child(
                row()
                    .key(format!("ftb-version-{i}"))
                    .role("button")
                    .label(plain(&version.name))
                    .w_full()
                    .px(10.0)
                    .py(6.0)
                    .gap(10.0)
                    .center_y()
                    .radius(8.0)
                    .fill(if selected {
                        p.selection
                    } else {
                        rune::Color::TRANSPARENT
                    })
                    .hover_fill(p.hover)
                    .on_press(move |s: &mut FtbWin| {
                        if !s.busy {
                            s.version = Some(id);
                            s.status = "Ready to install into a new instance.".into();
                        }
                    })
                    .child(
                        text(plain(&version.name))
                            .font(type_::LABEL)
                            .color(p.text)
                            .w(80.0)
                            .truncate(),
                    )
                    .child(ui::pill_badge(release, release_tint, &p))
                    .child(
                        text(targets)
                            .font(type_::MONO_CAPTION)
                            .color(p.muted_text)
                            .grow(1.0)
                            .min_w(0.0)
                            .truncate(),
                    ),
            );
        }
        detail = detail.child(picker).child(
            text("A new instance will be created. Your existing instances are not changed.")
                .font(type_::MONO_CAPTION)
                .color(p.muted_text)
                .wrap(),
        );
    }

    if let Some(instance) = s
        .instances
        .iter()
        .find(|i| Some(&i.path) == s.selected_local.as_ref())
    {
        detail = detail
            .child(text(plain(&instance.name)).font(TITLE).color(p.text).wrap())
            .child(
                text(format!(
                    "Minecraft {}  ·  Pack version {}",
                    instance.minecraft, instance.version
                ))
                .font(type_::BODY)
                .color(p.text),
            )
            .child(text(local_loader(instance)).font(type_::LABEL).color(p.muted_text))
            .child(
                text(instance.path.display().to_string())
                    .font(type_::MONO_CAPTION)
                    .color(p.secondary_text)
                    .wrap(),
            )
            .child(
                text("Copies worlds, mods, settings, JVM arguments and playtime into a new instance. Your FTB App installation stays untouched.")
                    .font(type_::BODY)
                    .color(p.text)
                    .wrap(),
            );
    }

    if s.selected.is_none() && s.selected_local.is_none() {
        detail = detail
            .child(
                text(if s.local {
                    "Select an instance"
                } else {
                    "Find your next modpack"
                })
                .font(TextStyle::new(15.0, 600.0))
                .color(p.text),
            )
            .child(
                text(if s.local {
                    "Choose an FTB App instance from the list to see its details."
                } else {
                    "Search the catalog, then choose a pack and version to install."
                })
                .font(type_::BODY)
                .color(p.muted_text)
                .wrap(),
            );
    }

    panel = panel.child(
        row()
            .key("ftb-body")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .gap(10.0)
            .child(list)
            .child(detail),
    );

    let can_install = !s.busy
        && if s.local {
            s.selected_local.is_some()
        } else {
            s.selected.is_some() && s.version.is_some()
        };
    panel.child(
        row()
            .key("ftb-footer")
            .w_full()
            .pt(10.0)
            .gap(10.0)
            .center_y()
            .border_sides([1.0, 0.0, 0.0, 0.0], p.border)
            .child(
                text(s.status.clone())
                    .font(type_::MONO_CAPTION)
                    .color(p.secondary_text)
                    .grow(1.0)
                    .min_w(0.0)
                    .wrap(),
            )
            .child(button_tx(
                "ftb-close",
                "Close",
                &p,
                true,
                |_s: &mut FtbWin, tx: &mut Tx| tx.close_window(),
            ))
            .child(ui::spectral_button(
                "ftb-install",
                Some(&crate::icons::DOWNLOAD),
                if s.busy {
                    "Working…"
                } else if s.local {
                    "Import"
                } else {
                    "Install"
                },
                &p,
                can_install,
                |s: &mut FtbWin| s.start_install(),
            )),
    )
}

fn chip<S: 'static>(
    key: &'static str,
    label: &'static str,
    p: &Palette,
    active: bool,
    on_press: impl Fn(&mut S) + 'static,
) -> El {
    let b = row()
        .key(key)
        .role("button")
        .label(label)
        .h(26.0)
        .px(12.0)
        .center()
        .radius(999.0)
        .child(text(label).font(type_::LABEL).color(p.text));
    let b = if active {
        b.fill(p.selection).border(1.0, p.accent)
    } else {
        b.fill(p.surface_elevated)
            .border(1.0, p.border)
            .hover_fill(p.hover)
    };
    b.press_scale(0.97).on_press(on_press)
}

fn button_tx(
    key: &'static str,
    label: &'static str,
    p: &Palette,
    enabled: bool,
    on_press: impl Fn(&mut FtbWin, &mut Tx) + 'static,
) -> El {
    let b = row()
        .key(key)
        .role("button")
        .label(label)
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
        b.fill(p.panel)
            .border(1.0, p.border)
            .hover_fill(p.hover)
            .press_fill(p.press)
            .on_press_tx(on_press)
    } else {
        b.fill(p.panel.alpha(0.5)).border(1.0, p.border.alpha(0.5))
    }
}

fn show_more(
    p: &Palette,
    shown: usize,
    total: usize,
    on_press: impl Fn(&mut FtbWin) + 'static,
) -> El {
    row()
        .key("show-more")
        .role("button")
        .label("Show more")
        .w_full()
        .h(28.0)
        .center()
        .radius(999.0)
        .fill(p.surface_elevated)
        .border(1.0, p.border)
        .hover_fill(p.hover)
        .press_scale(0.98)
        .on_press(on_press)
        .child(
            text(format!("Show more ({} of {})", shown, total))
                .font(type_::LABEL)
                .color(p.text),
        )
}

fn plain(value: &str) -> String {
    let mut text = String::new();
    let mut tag = false;
    for ch in value.chars() {
        match ch {
            '<' => {
                tag = true;
                text.push(' ');
            }
            '>' => tag = false,
            _ if !tag => text.push(ch),
            _ => {}
        }
    }
    let text = text
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&nbsp;", " ");
    let mut text = text
        .replace("**", "")
        .replace("__", "")
        .replace("~~", "")
        .replace('`', "");
    while let Some(start) = text.find('[') {
        let Some(end) = text[start..].find("](").map(|n| start + n) else {
            break;
        };
        let Some(close) = text[end + 2..].find(')').map(|n| end + 2 + n) else {
            break;
        };
        let label = text[start + 1..end].to_owned();
        text.replace_range(start..=close, &label);
    }
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn count(value: u64) -> String {
    for (unit, suffix) in [(1_000_000_000, "B"), (1_000_000, "M"), (1_000, "K")] {
        if value >= unit {
            return format!("{:.1}{suffix}", value as f64 / unit as f64);
        }
    }
    value.to_string()
}

fn local_loader(instance: &AppInstance) -> String {
    use prism_core::loaders::Loader;
    match instance.loader() {
        Ok(Loader::None) => "Vanilla".into(),
        Ok(loader) => format!(
            "{} {}",
            match &loader {
                Loader::Fabric { .. } => "Fabric",
                Loader::Quilt { .. } => "Quilt",
                Loader::Forge { .. } => "Forge",
                Loader::NeoForge { .. } => "NeoForge",
                Loader::None => unreachable!(),
            },
            loader.version().unwrap_or_default()
        ),
        Err(_) => "Loader unavailable".into(),
    }
}

fn target_label(targets: &[ftb::Target]) -> String {
    targets
        .iter()
        .filter_map(|target| match target.kind.as_str() {
            "game" if target.name == "minecraft" => Some(format!("MC {}", plain(&target.version))),
            "modloader" => Some(format!(
                "{} {}",
                plain(&target.name),
                plain(&target.version)
            )),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join(" · ")
}

#[cfg(test)]
mod tests {
    use super::{count, plain, target_label};
    use prism_core::modplatform::ftb;

    #[test]
    fn formats_counts_and_version_targets() {
        assert_eq!(count(0), "0");
        assert_eq!(count(999), "999");
        assert_eq!(count(14_500_000), "14.5M");
        assert_eq!(count(2_500), "2.5K");
        assert_eq!(target_label(&[]), "");
        let targets: Vec<ftb::Target> = serde_json::from_str(
            r#"[{"type":"game","name":"minecraft","version":"1.20.1"},{"type":"modloader","name":"fabric","version":"0.14.21"}]"#,
        )
        .unwrap();
        assert_eq!(target_label(&targets), "MC 1.20.1 · fabric 0.14.21");
    }

    #[test]
    fn remote_text_never_uses_a_markup_renderer() {
        assert_eq!(plain("<b>FTB</b> <a href='x'>Pack</a>"), "FTB Pack");
        assert_eq!(plain("A plain synopsis"), "A plain synopsis");
        assert_eq!(plain(""), "");
        assert_eq!(plain("**FTB** [Pack](https://example.com)"), "FTB Pack");
    }
}
