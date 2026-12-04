//! Technic modpack browser: search/trending, pack details, build picker,
//! install as a new instance. Port of `legacy/technic_window.rs`.

use crate::state::{self, SharedHandle, TaskSlot};
use crate::ui::{self, Palette};
use prism_core::modplatform::technic::{self, Listing, Modpack};
use prism_core::Instance;
use rune::tok::type_;
use rune::{
    col, row, text, text_input, AppSpec, Cx, El, ScrollSpec, TextEdit, TextStyle, Tx, Waker,
};
use std::sync::Arc;
use std::time::Instant;

const PAGE_SIZE: usize = 50;
const DEBOUNCE_SECS: f64 = 0.4;
const TITLE: TextStyle = TextStyle::new(20.0, 700.0);
const SUBTITLE: TextStyle = TextStyle::new(12.0, 400.0);

pub struct TechnicWin {
    pub shared: SharedHandle,
    search: TextEdit,
    results: Vec<Listing>,
    selected: Option<String>,
    pack: Option<Arc<Modpack>>,
    build: Option<usize>,
    busy: bool,
    status: String,
    visible: usize,
    debounce_text: String,
    debounce_at: f64,
    applied_query: String,
    search_slot: TaskSlot<Result<Vec<Listing>, String>>,
    details_slot: TaskSlot<Result<Modpack, String>>,
    install_slot: TaskSlot<Result<Instance, String>>,
}

impl TechnicWin {
    pub fn new(shared: SharedHandle) -> TechnicWin {
        let mut win = TechnicWin {
            shared,
            search: TextEdit::new(""),
            results: Vec::new(),
            selected: None,
            pack: None,
            build: None,
            busy: false,
            status: String::new(),
            visible: PAGE_SIZE,
            debounce_text: String::new(),
            debounce_at: f64::NEG_INFINITY,
            applied_query: String::new(),
            search_slot: state::task_slot(),
            details_slot: state::task_slot(),
            install_slot: state::task_slot(),
        };
        win.start_search(String::new());
        win
    }

    fn setup(s: &mut TechnicWin, waker: Waker) {
        state::lock(&s.shared).register_waker(waker);
    }

    fn poll(s: &mut TechnicWin, clock: f64, tx: &mut Tx) -> bool {
        let mut changed = false;

        let search = state::slot_lock(&s.search_slot).take();
        if let Some(result) = search {
            s.busy = false;
            s.status = match result {
                Ok(results) => {
                    s.results = results;
                    s.visible = PAGE_SIZE;
                    if s.results.is_empty() {
                        "No packs found.".into()
                    } else {
                        "Select a pack to view its builds.".into()
                    }
                }
                Err(error) => format!("Search failed: {error}"),
            };
            changed = true;
        }

        let details = state::slot_lock(&s.details_slot).take();
        if let Some(result) = details {
            s.busy = false;
            s.status = match result {
                Ok(pack) => {
                    let pack = Arc::new(pack);
                    s.build = Some(
                        pack.builds
                            .iter()
                            .position(|build| build == &pack.recommended)
                            .unwrap_or(0),
                    );
                    s.pack = Some(pack);
                    "Select a build to install.".into()
                }
                Err(error) => format!("Could not load pack details: {error}"),
            };
            changed = true;
        }

        let install = state::slot_lock(&s.install_slot).take();
        if let Some(result) = install {
            s.busy = false;
            s.status = match result {
                Ok(instance) => {
                    let message = format!("Installed {}", instance.name);
                    {
                        let mut shared = state::lock(&s.shared);
                        shared.reload_instances();
                        shared.selected = Some(instance.id.clone());
                        shared.toast = Some((message.clone(), Instant::now()));
                        shared.touch();
                    }
                    message
                }
                Err(error) => format!("Import failed: {error}"),
            };
            changed = true;
        }

        // Debounced search: fire once the query has been stable for DEBOUNCE_SECS.
        if s.search.text != s.debounce_text {
            s.debounce_text = s.search.text.clone();
            s.debounce_at = clock;
            changed = true;
        }
        if s.debounce_text != s.applied_query {
            let elapsed = clock - s.debounce_at;
            if elapsed >= DEBOUNCE_SECS {
                if s.busy {
                    // A search is in flight; retry shortly rather than dropping the query.
                    tx.wake_after(std::time::Duration::from_millis(100));
                } else {
                    let term = s.debounce_text.clone();
                    s.applied_query = term.clone();
                    s.start_search(term);
                    changed = true;
                }
            } else {
                tx.wake_after(std::time::Duration::from_secs_f64(
                    (DEBOUNCE_SECS - elapsed).max(0.01),
                ));
            }
        }

        if s.busy {
            tx.wake_after(std::time::Duration::from_millis(250));
        }
        changed
    }

    fn start_search(&mut self, term: String) {
        if self.busy {
            return;
        }
        let (runtime, downloader) = {
            let shared = state::lock(&self.shared);
            (shared.runtime.clone(), shared.runtime.downloader.clone())
        };
        self.results.clear();
        self.selected = None;
        self.pack = None;
        self.build = None;
        self.busy = true;
        self.status = "Loading Technic packs…".into();
        let slot = self.search_slot.clone();
        let handle = self.shared.clone();
        runtime.spawn(async move {
            let result = technic::search(&downloader, &term)
                .await
                .map_err(|e| e.to_string());
            *state::slot_lock(&slot) = Some(result);
            state::wake(&handle);
        });
    }

    fn select(&mut self, slug: String) {
        if self.busy {
            return;
        }
        let (runtime, downloader) = {
            let shared = state::lock(&self.shared);
            (shared.runtime.clone(), shared.runtime.downloader.clone())
        };
        self.selected = Some(slug.clone());
        self.pack = None;
        self.build = None;
        self.busy = true;
        self.status = "Loading pack details and builds…".into();
        let slot = self.details_slot.clone();
        let handle = self.shared.clone();
        runtime.spawn(async move {
            let result = technic::details(&downloader, &slug)
                .await
                .map_err(|e| e.to_string());
            *state::slot_lock(&slot) = Some(result);
            state::wake(&handle);
        });
    }

    fn start_install(&mut self) {
        if self.busy {
            return;
        }
        let Some(pack) = self.pack.clone() else {
            return;
        };
        let Some(build) = self.build.and_then(|index| pack.builds.get(index)).cloned() else {
            return;
        };
        let (runtime, paths, downloader) = {
            let shared = state::lock(&self.shared);
            (
                shared.runtime.clone(),
                shared.paths.clone(),
                shared.runtime.downloader.clone(),
            )
        };
        self.busy = true;
        self.status = "Downloading and installing Technic pack…".into();
        let slot = self.install_slot.clone();
        let handle = self.shared.clone();
        runtime.spawn(async move {
            let result = technic::install(&paths, &downloader, &pack, &build)
                .await
                .map_err(|e| e.to_string());
            *state::slot_lock(&slot) = Some(result);
            state::wake(&handle);
        });
    }
}

/// Open the Technic pack browser.
pub fn open(shared: &SharedHandle) {
    let shared2 = shared.clone();
    let spec = AppSpec {
        setup: Some(TechnicWin::setup),
        poll: Some(TechnicWin::poll),
        min_size: Some((680.0, 480.0)),
        ..AppSpec::new("Technic Packs", (820.0, 560.0), || unreachable!(), view)
    };
    let app = rune::App::new(spec).init(move || TechnicWin::new(shared2));
    rune::open_window(rune::WindowSpec::from_app("technic", app));
}

pub fn view(s: &TechnicWin, cx: &mut Cx<TechnicWin>) -> El {
    let p = {
        let paths = state::lock(&s.shared).paths.clone();
        ui::palette(ui::system_dark(&paths, cx.system_dark()), &paths)
    };

    let mut panel = col()
        .key("technic-window")
        .w_full()
        .h_full()
        .padding(16.0)
        .gap(12.0)
        .fill(p.window)
        .child(ui::ambient_prism_backdrop(
            "technic-backdrop",
            &p,
            Some(ui::accent_for_tag("technic", &p)),
        ))
        .child(
            col()
                .gap(2.0)
                .child(
                    row()
                        .gap(8.0)
                        .center_y()
                        .child(text("Technic Packs").font(TITLE).color(p.text))
                        .child(ui::icon_pill_badge(
                            &crate::icons::PACKAGE,
                            "Technic",
                            ui::accent_for_tag("technic", &p),
                            &p,
                        )),
                )
                .child(
                    text("Search and install packs from the Technic launcher.")
                        .font(SUBTITLE)
                        .color(p.muted_text),
                ),
        )
        .child(
            row()
                .gap(8.0)
                .center_y()
                .child(
                    text_input(&s.search, type_::BODY)
                        .key("technic-search")
                        .single_line()
                        .grow(1.0)
                        .min_w(0.0)
                        .h(34.0)
                        .px(14.0)
                        .border(1.0, p.border)
                        .radius(999.0)
                        .placeholder("Search Technic packs", p.muted_text)
                        .on_edit(|s: &mut TechnicWin| &mut s.search),
                )
                .child(ui::button(
                    "technic-search-btn",
                    "Search",
                    &p,
                    !s.busy,
                    |s: &mut TechnicWin| {
                        let term = s.search.text.clone();
                        s.debounce_text = term.clone();
                        s.applied_query = term.clone();
                        s.start_search(term);
                    },
                ))
                .child(ui::button(
                    "technic-trending",
                    "Trending",
                    &p,
                    !s.busy,
                    |s: &mut TechnicWin| {
                        s.debounce_text.clear();
                        s.applied_query.clear();
                        s.start_search(String::new());
                    },
                )),
        );

    // Results list.
    let mut results = col()
        .key("technic-results")
        .w(215.0)
        .h_full()
        .min_h(0.0)
        .padding(4.0)
        .gap(4.0)
        .fill(p.base)
        .radius(12.0)
        .border(1.0, p.border)
        .scroll(ScrollSpec::default());
    for (i, listing) in s.results.iter().enumerate().take(s.visible) {
        let slug = listing.slug.clone();
        let selected = s.selected.as_ref() == Some(&slug);
        results = results.child(
            row()
                .key(format!("technic-result-{i}"))
                .role("button")
                .label(listing.name.clone())
                .w_full()
                .px(10.0)
                .py(8.0)
                .radius(12.0)
                .fill(if selected {
                    p.selection
                } else {
                    p.surface_elevated
                })
                .border(1.0, if selected { p.accent } else { p.border })
                .hover_fill(p.hover)
                .press_scale(0.98)
                .on_press(move |s: &mut TechnicWin| {
                    if !s.busy {
                        s.select(slug.clone());
                    }
                })
                .child(
                    text(listing.name.clone())
                        .font(type_::LABEL)
                        .color(p.text)
                        .truncate(),
                ),
        );
    }
    if s.visible < s.results.len() {
        results = results.child(
            row()
                .key("technic-show-more")
                .role("button")
                .w_full()
                .h(28.0)
                .center()
                .radius(999.0)
                .fill(p.surface_elevated)
                .border(1.0, p.border)
                .hover_fill(p.hover)
                .press_scale(0.98)
                .on_press(|s: &mut TechnicWin| s.visible += PAGE_SIZE)
                .child(
                    text(format!("Show more ({} of {})", s.visible, s.results.len()))
                        .font(type_::LABEL)
                        .color(p.text),
                ),
        );
    }

    let detail = match &s.pack {
        Some(pack) => col()
            .key("technic-detail")
            .grow(1.0)
            .min_w(0.0)
            .min_h(0.0)
            .h_full()
            .padding(12.0)
            .gap(8.0)
            .fill(p.surface_elevated)
            .radius(12.0)
            .border(1.0, p.border)
            .child(text(pack.title.clone()).font(TITLE).color(p.text))
            .child(
                (!pack.author.is_empty() || !pack.minecraft.is_empty())
                    .then(|| {
                        let byline =
                            (!pack.author.is_empty()).then(|| format!("By {}", pack.author));
                        let minecraft = (!pack.minecraft.is_empty())
                            .then(|| format!("Minecraft {}", pack.minecraft));
                        text(
                            byline
                                .into_iter()
                                .chain(minecraft)
                                .collect::<Vec<_>>()
                                .join("  •  "),
                        )
                        .font(type_::LABEL)
                        .color(p.muted_text)
                    })
                    .unwrap_or_else(|| text("").font(type_::LABEL)),
            )
            // RUNE-PORT: the GPUI original rendered the description as markdown;
            // Rune renders the sanitized plain text instead.
            .child(
                col()
                    .key("technic-description")
                    .grow(1.0)
                    .min_h(0.0)
                    .padding(10.0)
                    .fill(p.base)
                    .radius(12.0)
                    .border(1.0, p.border)
                    .scroll(ScrollSpec::default())
                    .child(
                        text(plain(&pack.description))
                            .font(type_::BODY)
                            .color(p.text)
                            .wrap(),
                    ),
            )
            .child(text("Builds").font(type_::TITLE).color(p.text))
            .child(
                row()
                    .key("technic-build-list")
                    .max_h(112.0)
                    .gap(8.0)
                    .flex_wrap()
                    .children(pack.builds.iter().enumerate().map(|(index, build)| {
                        let label = if build == &pack.recommended && pack.builds.len() > 1 {
                            format!("{build} (recommended)")
                        } else {
                            build.clone()
                        };
                        chip(
                            format!("technic-build-{index}"),
                            label,
                            &p,
                            s.build == Some(index),
                            !s.busy,
                            move |s: &mut TechnicWin| {
                                if !s.busy {
                                    s.build = Some(index);
                                }
                            },
                        )
                    })),
            ),
        None => col()
            .key("technic-detail-empty")
            .grow(1.0)
            .min_w(0.0)
            .h_full()
            .padding(12.0)
            .center()
            .fill(p.surface_elevated)
            .radius(12.0)
            .border(1.0, p.border)
            .child(
                text("Select a pack to view its builds.")
                    .font(type_::BODY)
                    .color(p.muted_text),
            ),
    };

    panel = panel.child(
        row()
            .key("technic-body")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .gap(12.0)
            .child(results)
            .child(detail),
    );

    let can_install = !s.busy && s.build.is_some();
    panel.child(
        row()
            .key("technic-footer")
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
                    .truncate(),
            )
            .child(ui::spectral_button(
                "technic-install",
                Some(&crate::icons::ROCKET),
                if s.busy { "Working…" } else { "Install Pack" },
                &p,
                can_install,
                |s: &mut TechnicWin| s.start_install(),
            ))
            .child(
                row()
                    .key("technic-close")
                    .role("button")
                    .label("Close")
                    .h(28.0)
                    .px(10.0)
                    .center()
                    .radius(6.0)
                    .fill(p.panel)
                    .border(1.0, p.border)
                    .hover_fill(p.hover)
                    .press_fill(p.press)
                    .on_press_tx(|_s: &mut TechnicWin, tx: &mut Tx| tx.close_window())
                    .child(text("Close").font(type_::LABEL).color(p.text)),
            ),
    )
}

fn chip(
    key: String,
    label: String,
    p: &Palette,
    active: bool,
    enabled: bool,
    on_press: impl Fn(&mut TechnicWin) + 'static,
) -> El {
    let b = row()
        .key(key)
        .role("button")
        .label(label.clone())
        .h(26.0)
        .px(12.0)
        .center()
        .radius(999.0)
        .child(
            text(label)
                .font(type_::LABEL)
                .color(if enabled { p.text } else { p.muted_text }),
        );
    if !enabled {
        return b.fill(p.panel.alpha(0.5)).border(1.0, p.border.alpha(0.5));
    }
    let b = if active {
        b.fill(p.selection).border(1.0, p.accent)
    } else {
        b.fill(p.surface_elevated)
            .border(1.0, p.border)
            .hover_fill(p.hover)
    };
    b.press_scale(0.97).on_press(on_press)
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
