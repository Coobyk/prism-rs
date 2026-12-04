//! ATLauncher public pack browser: pack list, version picker, optional-mod
//! selection and install as a new instance. Port of the ATLauncher section of
//! `legacy/atlauncher_dialog.rs` as a standalone dynamic window.

use crate::state::{self, SharedHandle, TaskSlot};
use crate::ui::{self, Palette};
use prism_core::modplatform::atlauncher::{self as atl, IndexedPack, Manifest, Selection};
use prism_core::Instance;
use rune::tok::type_;
use rune::{
    col, row, text, text_input, AppSpec, Color, Cx, El, ScrollSpec, TextEdit, TextStyle, Tx, Waker,
};

const PAGE_SIZE: usize = 50;
const TITLE: TextStyle = TextStyle::new(20.0, 700.0);
const SUBTITLE: TextStyle = TextStyle::new(12.0, 400.0);
const NOTICE: TextStyle = TextStyle::new(15.0, 600.0);

pub struct AtWin {
    pub shared: SharedHandle,
    query: TextEdit,
    name: TextEdit,
    group: TextEdit,
    packs: Vec<IndexedPack>,
    pack: Option<IndexedPack>,
    version: String,
    manifest: Option<Manifest>,
    selection: Selection,
    error: Option<String>,
    status: String,
    loading: bool,
    installing: bool,
    warning: Option<(String, String)>,
    pending_selection: Option<Selection>,
    visible: usize,
    list_slot: TaskSlot<Result<Vec<IndexedPack>, String>>,
    manifest_slot: TaskSlot<Result<(String, String, Manifest), String>>,
    install_slot: TaskSlot<Result<(Instance, String), String>>,
}

impl AtWin {
    pub fn new(shared: SharedHandle) -> AtWin {
        let mut win = AtWin {
            shared,
            query: TextEdit::new(""),
            name: TextEdit::new(""),
            group: TextEdit::new(""),
            packs: Vec::new(),
            pack: None,
            version: String::new(),
            manifest: None,
            selection: Selection::default(),
            error: None,
            status: String::new(),
            loading: true,
            installing: false,
            warning: None,
            pending_selection: None,
            visible: PAGE_SIZE,
            list_slot: state::task_slot(),
            manifest_slot: state::task_slot(),
            install_slot: state::task_slot(),
        };
        win.start_list();
        win
    }

    fn setup(s: &mut AtWin, waker: Waker) {
        state::lock(&s.shared).register_waker(waker);
    }

    fn poll(s: &mut AtWin, _clock: f64, _tx: &mut Tx) -> bool {
        let mut changed = false;

        let list = state::slot_lock(&s.list_slot).take();
        if let Some(result) = list {
            s.loading = false;
            match result {
                Ok(packs) => s.packs = packs,
                Err(e) => s.error = Some(e),
            }
            changed = true;
        }

        let manifest = state::slot_lock(&s.manifest_slot).take();
        if let Some(result) = manifest {
            // A newer selection may have superseded this response; drop stale
            // results without clearing `loading` (the newer request is pending).
            let stale = matches!(
                &result,
                Ok((pack_name, version, _))
                    if !(s.pack.as_ref().is_some_and(|p| p.name == *pack_name)
                        && s.version == *version)
            );
            if !stale {
                s.loading = false;
                match result {
                    Ok((_, _, m)) => match Selection::defaults(&m) {
                        Ok(selection) => {
                            s.selection = selection;
                            s.manifest = Some(m);
                        }
                        Err(e) => s.error = Some(e.to_string()),
                    },
                    Err(e) => s.error = Some(e),
                }
                changed = true;
            }
        }

        let install = state::slot_lock(&s.install_slot).take();
        if let Some(result) = install {
            s.installing = false;
            match result {
                Ok((instance, group)) => {
                    let message = format!("Installed: {}", instance.name);
                    {
                        let mut shared = state::lock(&s.shared);
                        if !group.is_empty() {
                            shared
                                .instances
                                .groups
                                .set_group(&instance.id, Some(&group));
                            let _ = shared.instances.groups.save(&shared.paths.instances_dir());
                        }
                        shared.reload_instances();
                        shared.selected = Some(instance.id.clone());
                        shared.touch();
                    }
                    s.status = message;
                }
                Err(e) => s.error = Some(e),
            }
            changed = true;
        }

        changed
    }

    fn start_list(&mut self) {
        let (runtime, downloader) = {
            let shared = state::lock(&self.shared);
            (shared.runtime.clone(), shared.runtime.downloader.clone())
        };
        let slot = self.list_slot.clone();
        let handle = self.shared.clone();
        runtime.spawn(async move {
            let result = atl::list(&downloader).await.map_err(|e| e.to_string());
            *state::slot_lock(&slot) = Some(result);
            state::wake(&handle);
        });
    }

    /// Select a pack version and fetch its manifest (legacy `load`).
    fn select(&mut self, pack: IndexedPack, version: String) {
        if self.installing || self.warning.is_some() {
            return;
        }
        self.pack = Some(pack.clone());
        self.version = version.clone();
        self.manifest = None;
        self.loading = true;
        self.error = None;
        self.warning = None;
        self.pending_selection = None;
        let (runtime, downloader) = {
            let shared = state::lock(&self.shared);
            (shared.runtime.clone(), shared.runtime.downloader.clone())
        };
        let key = (pack.name.clone(), version.clone());
        let slot = self.manifest_slot.clone();
        let handle = self.shared.clone();
        runtime.spawn(async move {
            let result = atl::manifest(&downloader, &pack.name, &version)
                .await
                .map(|m| (key.0.clone(), key.1.clone(), m))
                .map_err(|e| e.to_string());
            *state::slot_lock(&slot) = Some(result);
            state::wake(&handle);
        });
    }

    /// Clear the right-hand detail pane back to the pack list (legacy "Packs").
    fn clear_selection(&mut self) {
        self.pack = None;
        self.manifest = None;
        self.loading = false;
    }

    /// Toggle a mod, surfacing dependency warnings first (legacy `modify`).
    fn modify(&mut self, name: &str, confirmed: bool) {
        if !confirmed {
            self.pending_selection = None;
        }
        if confirmed {
            if let Some(selection) = self.pending_selection.take() {
                self.selection = selection;
                return;
            }
        }
        if let Some(m) = &self.manifest {
            let enable = !self.selection.enabled.contains(name);
            if enable && !confirmed {
                let mut next = self.selection.clone();
                if let Err(e) = next.set(m, name, true) {
                    self.error = Some(e.to_string());
                    return;
                }
                let warnings: Vec<String> = m
                    .mods
                    .iter()
                    .filter(|e| {
                        next.enabled.contains(&e.name) && !self.selection.enabled.contains(&e.name)
                    })
                    .filter_map(|e| m.warnings.get(&e.warning).cloned())
                    .collect();
                if !warnings.is_empty() {
                    self.warning = Some((name.into(), warnings.join("\n\n")));
                    return;
                }
            }
            if let Err(e) = self.selection.set(m, name, enable) {
                self.error = Some(e.to_string());
            }
        }
    }

    fn recommended(&mut self) {
        let Some(m) = &self.manifest else { return };
        match Selection::recommended(m) {
            Ok(selection) => {
                let warnings: Vec<String> = m
                    .mods
                    .iter()
                    .filter(|e| {
                        selection.enabled.contains(&e.name)
                            && !self.selection.enabled.contains(&e.name)
                    })
                    .filter_map(|e| m.warnings.get(&e.warning).cloned())
                    .collect();
                if warnings.is_empty() {
                    self.selection = selection;
                } else {
                    self.pending_selection = Some(selection);
                    self.warning = Some((String::new(), warnings.join("\n\n")));
                }
            }
            Err(e) => self.error = Some(e.to_string()),
        }
    }

    fn clear_optional(&mut self) {
        let Some(m) = &self.manifest else { return };
        match Selection::clear(m) {
            Ok(selection) => self.selection = selection,
            Err(e) => self.error = Some(e.to_string()),
        }
    }

    fn start_install(&mut self) {
        if self.installing {
            return;
        }
        let name = self.name.text.trim().to_string();
        let group = self.group.text.trim().to_string();
        if name.is_empty() {
            self.error = Some("Enter an instance name".into());
            return;
        }
        let (Some(p), Some(m)) = (self.pack.clone(), self.manifest.clone()) else {
            return;
        };
        let version = self.version.clone();
        let selection = self.selection.clone();
        self.installing = true;
        self.error = None;
        let (runtime, paths, downloader) = {
            let shared = state::lock(&self.shared);
            (
                shared.runtime.clone(),
                shared.paths.clone(),
                shared.runtime.downloader.clone(),
            )
        };
        let slot = self.install_slot.clone();
        let handle = self.shared.clone();
        runtime.spawn(async move {
            let result = atl::install(
                &paths,
                &downloader,
                &p.name,
                &version,
                &name,
                &m,
                &selection,
            )
            .await
            .map(|instance| (instance, group))
            .map_err(|e| e.to_string());
            *state::slot_lock(&slot) = Some(result);
            state::wake(&handle);
        });
    }
}

/// Open the ATLauncher pack browser.
pub fn open(shared: &SharedHandle) {
    let shared2 = shared.clone();
    let spec = AppSpec {
        setup: Some(AtWin::setup),
        poll: Some(AtWin::poll),
        min_size: Some((760.0, 560.0)),
        ..AppSpec::new("ATLauncher Packs", (1000.0, 700.0), || unreachable!(), view)
    };
    let app = rune::App::new(spec).init(move || AtWin::new(shared2));
    rune::open_window(rune::WindowSpec::from_app("atlauncher", app));
}

pub fn view(s: &AtWin, cx: &mut Cx<AtWin>) -> El {
    let p = {
        let paths = state::lock(&s.shared).paths.clone();
        ui::palette(ui::system_dark(&paths, cx.system_dark()), &paths)
    };
    let busy = s.installing || s.warning.is_some();

    let mut panel = col()
        .key("atlauncher-window")
        .w_full()
        .h_full()
        .padding(16.0)
        .gap(12.0)
        .fill(p.window)
        .child(ui::ambient_prism_backdrop(
            "atlauncher-backdrop",
            &p,
            Some(ui::accent_for_tag("atlauncher", &p)),
        ))
        .child(
            col()
                .gap(2.0)
                .child(
                    row()
                        .gap(8.0)
                        .center_y()
                        .child(text("ATLauncher Packs").font(TITLE).color(p.text))
                        .child(ui::icon_pill_badge(
                            &crate::icons::PACKAGE,
                            "ATLauncher",
                            ui::accent_for_tag("atlauncher", &p),
                            &p,
                        )),
                )
                .child(
                    text("Browse public ATLauncher packs and install them as new instances.")
                        .font(SUBTITLE)
                        .color(p.muted_text),
                ),
        )
        .child(
            row()
                .gap(12.0)
                .child(
                    col()
                        .gap(4.0)
                        .grow(1.0)
                        .min_w(0.0)
                        .child(
                            text("Instance name")
                                .font(type_::LABEL)
                                .color(p.secondary_text),
                        )
                        .child(
                            text_input(&s.name, type_::BODY)
                                .key("atl-name")
                                .single_line()
                                .w_full()
                                .h(32.0)
                                .px(10.0)
                                .border(1.0, p.border)
                                .radius(10.0)
                                .on_edit(|s: &mut AtWin| &mut s.name),
                        ),
                )
                .child(
                    col()
                        .gap(4.0)
                        .grow(1.0)
                        .min_w(0.0)
                        .child(
                            text("Group (optional)")
                                .font(type_::LABEL)
                                .color(p.secondary_text),
                        )
                        .child(
                            text_input(&s.group, type_::BODY)
                                .key("atl-group")
                                .single_line()
                                .w_full()
                                .h(32.0)
                                .px(10.0)
                                .border(1.0, p.border)
                                .radius(10.0)
                                .on_edit(|s: &mut AtWin| &mut s.group),
                        ),
                ),
        );

    // Pack list column.
    let query = s.query.text.to_lowercase();
    let packs = col()
        .key("atl-packs")
        .w(300.0)
        .h_full()
        .min_h(0.0)
        .gap(6.0)
        .child(
            text_input(&s.query, type_::BODY)
                .key("atl-query")
                .single_line()
                .w_full()
                .h(34.0)
                .px(14.0)
                .border(1.0, p.border)
                .radius(999.0)
                .placeholder("Search ATLauncher packs…", p.muted_text)
                .on_edit(|s: &mut AtWin| &mut s.query),
        )
        .child(
            text(format!(
                "{} public {}",
                s.packs
                    .iter()
                    .filter(|p| p.name.to_lowercase().contains(&query))
                    .count(),
                if s.packs
                    .iter()
                    .filter(|p| p.name.to_lowercase().contains(&query))
                    .count()
                    == 1
                {
                    "pack"
                } else {
                    "packs"
                }
            ))
            .font(type_::LABEL)
            .color(p.muted_text),
        )
        .child(
            col()
                .key("atl-packs-list")
                .grow(1.0)
                .min_h(0.0)
                .padding(4.0)
                .gap(4.0)
                .fill(p.base)
                .radius(12.0)
                .border(1.0, p.border)
                .scroll(ScrollSpec::default())
                .children(pack_rows(s, &p, &query)),
        );

    // Detail column.
    let mut body = col()
        .key("atl-detail")
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .h_full()
        .padding(12.0)
        .gap(8.0)
        .fill(p.surface_elevated)
        .radius(12.0)
        .border(1.0, p.border)
        .scroll(ScrollSpec::default());

    if let Some(pack) = &s.pack {
        body = body
            .child(text(pack.name.clone()).font(TITLE).color(p.text))
            .child(
                text("Pack version")
                    .font(type_::LABEL)
                    .color(p.secondary_text),
            )
            .child(
                row()
                    .gap(6.0)
                    .flex_wrap()
                    .children(pack.versions.iter().enumerate().map(|(i, r)| {
                        let v = r.version.clone();
                        let pack = pack.clone();
                        chip(
                            format!("atl-version-{i}"),
                            v.clone(),
                            &p,
                            s.version == v,
                            !busy && !s.loading,
                            move |s: &mut AtWin| s.select(pack.clone(), v.clone()),
                        )
                    })),
            )
            .child(
                text("About this pack · scroll to read more")
                    .font(type_::LABEL)
                    .color(p.muted_text),
            )
            .child(
                col()
                    .key("atl-description")
                    .max_h(160.0)
                    .padding(10.0)
                    .fill(p.base)
                    .radius(12.0)
                    .border(1.0, p.border)
                    .scroll(ScrollSpec::default())
                    // RUNE-PORT: the GPUI original rendered the description as
                    // HTML/markdown; Rune shows sanitized plain text.
                    .child(
                        text(plain(&pack.description))
                            .font(type_::BODY)
                            .color(p.text)
                            .wrap(),
                    ),
            );

        if let Some(m) = &s.manifest {
            let selected_count = m
                .mods
                .iter()
                .filter(|e| {
                    e.client
                        && e.optional
                        && !e.hidden
                        && !e.library
                        && s.selection.enabled.contains(&e.name)
                })
                .count();
            body = body.child(
                text(format!(
                    "Minecraft {} · Optional mods selected: {}",
                    m.minecraft, selected_count
                ))
                .font(type_::LABEL)
                .color(p.secondary_text),
            );
            if let Some(message) = m.messages.get("install") {
                body = body.child(text(plain(message)).font(type_::BODY).color(p.text).wrap());
            }
            let optional_count = m
                .mods
                .iter()
                .filter(|e| e.client && e.optional && !e.hidden && !e.library)
                .count();
            if optional_count == 0 {
                body = body.child(
                    text("No optional mods. All required client mods will be installed.")
                        .font(type_::BODY)
                        .color(p.secondary_text),
                );
            } else {
                body = body.child(text("Optional mods").font(TITLE).color(p.text));
                body = body.child(
                    row()
                        .gap(8.0)
                        .child(ui::button(
                            "atl-recommended",
                            "Recommended",
                            &p,
                            !busy,
                            |s: &mut AtWin| s.recommended(),
                        ))
                        .child(ui::button(
                            "atl-clear",
                            "Clear optional",
                            &p,
                            !busy,
                            |s: &mut AtWin| s.clear_optional(),
                        )),
                );
                for (i, e) in m
                    .mods
                    .iter()
                    .enumerate()
                    .filter(|(_, e)| e.client && e.optional && !e.hidden && !e.library)
                {
                    let name = e.name.clone();
                    let checked = s.selection.enabled.contains(&e.name);
                    let colour = mod_color(m, &e.colour, p.text);
                    let mut entry = col().gap(2.0).child(
                        row()
                            .key(format!("atl-mod-{i}"))
                            .role("checkbox")
                            .label(e.name.clone())
                            .gap(8.0)
                            .center_y()
                            .fill(Color::TRANSPARENT)
                            .on_press(move |s: &mut AtWin| {
                                if !s.installing && s.warning.is_none() {
                                    s.modify(&name, false);
                                }
                            })
                            .child(checkbox_square(checked, &p))
                            .child(
                                col()
                                    .grow(1.0)
                                    .min_w(0.0)
                                    .child(text(e.name.clone()).font(type_::LABEL).color(colour))
                                    .child(mod_details(e, &p)),
                            ),
                    );
                    if !e.description.is_empty() {
                        entry = entry.child(
                            text(plain(&e.description))
                                .font(type_::MONO_CAPTION)
                                .color(p.muted_text)
                                .wrap(),
                        );
                    }
                    body = body.child(entry);
                }
            }
        } else if s.loading {
            body = body.child(
                text("Loading pack details…")
                    .font(type_::BODY)
                    .color(p.muted_text),
            );
        }
    } else {
        body = body
            .child(text("Choose a pack").font(NOTICE).color(p.text))
            .child(
                text("Browse public ATLauncher packs or search by name. Select a pack to see its versions and optional mods.")
                    .font(type_::BODY)
                    .color(p.muted_text)
                    .wrap(),
            );
        if s.loading {
            body = body.child(
                text("Loading ATLauncher…")
                    .font(type_::BODY)
                    .color(p.muted_text),
            );
        }
    }

    if s.installing {
        body = body.child(
            col()
                .key("atl-installing")
                .padding(10.0)
                .fill(p.base)
                .border(1.0, p.border)
                .radius(12.0)
                .child(
                    text("Installing… Downloading and verifying pack files. This may take a few minutes.")
                        .font(type_::BODY)
                        .color(p.text)
                        .wrap(),
                ),
        );
    }

    if let Some((warn_name, warning)) = s.warning.clone() {
        body = body
            .child(
                text(plain(&warning))
                    .font(type_::BODY)
                    .color(p.warning)
                    .wrap(),
            )
            .child(
                row()
                    .gap(8.0)
                    .child(ui::button(
                        "atl-warning-yes",
                        "Enable anyway",
                        &p,
                        true,
                        move |s: &mut AtWin| {
                            s.warning = None;
                            s.modify(&warn_name, true);
                        },
                    ))
                    .child(ui::button(
                        "atl-warning-no",
                        "Cancel warning",
                        &p,
                        true,
                        |s: &mut AtWin| {
                            s.warning = None;
                            s.pending_selection = None;
                        },
                    )),
            );
    }

    panel = panel.child(
        row()
            .key("atl-body")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .gap(12.0)
            .child(packs)
            .child(body),
    );

    if let Some(err) = &s.error {
        panel = panel.child(text(err.clone()).font(type_::LABEL).color(p.danger));
    }
    if !s.status.is_empty() {
        panel = panel.child(
            text(s.status.clone())
                .font(type_::MONO_CAPTION)
                .color(p.secondary_text),
        );
    }

    let can_install = s.manifest.is_some() && !s.loading && s.warning.is_none() && !busy;
    panel.child(
        row()
            .key("atl-footer")
            .w_full()
            .pt(10.0)
            .gap(8.0)
            .center_y()
            .border_sides([1.0, 0.0, 0.0, 0.0], p.border)
            .child(ui::button(
                "atl-packs-btn",
                "Packs",
                &p,
                !busy,
                |s: &mut AtWin| s.clear_selection(),
            ))
            .child(
                row()
                    .key("atl-close")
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
                    .on_press_tx(|_s: &mut AtWin, tx: &mut Tx| tx.close_window())
                    .child(text("Close").font(type_::LABEL).color(p.text)),
            )
            .child(ui::spectral_button(
                "atl-install",
                Some(&crate::icons::DOWNLOAD),
                if s.installing {
                    "Installing…"
                } else {
                    "Install"
                },
                &p,
                can_install,
                |s: &mut AtWin| s.start_install(),
            )),
    )
}

fn pack_rows(s: &AtWin, p: &Palette, query: &str) -> Vec<El> {
    let mut rows = Vec::new();
    let mut shown = 0usize;
    let mut total = 0usize;
    for (i, pack) in s
        .packs
        .iter()
        .enumerate()
        .filter(|(_, p)| p.name.to_lowercase().contains(query))
    {
        total += 1;
        if shown >= s.visible {
            continue;
        }
        shown += 1;
        let selected = s.pack.as_ref().is_some_and(|sel| sel.name == pack.name);
        let name = pack.name.clone();
        let version = pack.versions[0].version.clone();
        let pack = pack.clone();
        rows.push(
            row()
                .key(format!("atl-pack-{i}"))
                .role("button")
                .label(name.clone())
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
                .on_press(move |s: &mut AtWin| {
                    if !s.installing && s.warning.is_none() {
                        s.select(pack.clone(), version.clone());
                    }
                })
                .child(text(name).font(type_::LABEL).color(p.text).truncate()),
        );
    }
    if total == 0 && !s.loading {
        rows.push(
            text("No packs match your search.")
                .key("atl-no-packs")
                .font(type_::BODY)
                .color(p.secondary_text)
                .padding(8.0),
        );
    }
    if s.visible < total {
        rows.push(
            row()
                .key("atl-show-more")
                .role("button")
                .w_full()
                .h(28.0)
                .center()
                .radius(999.0)
                .fill(p.surface_elevated)
                .border(1.0, p.border)
                .hover_fill(p.hover)
                .press_scale(0.98)
                .on_press(|s: &mut AtWin| s.visible += PAGE_SIZE)
                .child(
                    text(format!("Show more ({} of {})", s.visible, total))
                        .font(type_::LABEL)
                        .color(p.text),
                ),
        );
    }
    rows
}

fn checkbox_square(checked: bool, p: &Palette) -> El {
    let mut b = rune::el()
        .size(16.0, 16.0)
        .radius(4.0)
        .border(1.0, if checked { p.accent } else { p.muted_text });
    if checked {
        b = b.fill(p.accent);
    }
    let box_el = b.center();
    if checked {
        box_el.child(rune::icon(&crate::icons::CHECK, 11.0).color(Color::WHITE))
    } else {
        box_el
    }
}

fn mod_details(e: &atl::Mod, p: &Palette) -> El {
    let mut details = Vec::new();
    if !e.group.is_empty() {
        details.push(format!("Group: {} (choose one)", e.group));
    }
    if !e.depends.is_empty() {
        details.push(format!("Requires: {}", e.depends.join(", ")));
    }
    if details.is_empty() {
        return rune::el().w(0.0).h(0.0);
    }
    text(details.join(" · "))
        .font(type_::MONO_CAPTION)
        .color(p.secondary_text)
        .wrap()
}

fn mod_color(m: &Manifest, key: &str, fallback: Color) -> Color {
    m.colours
        .get(key)
        .and_then(|s| u32::from_str_radix(s.trim_start_matches('#'), 16).ok())
        .and_then(|value| ui::hex_color(&format!("{value:06x}")))
        .unwrap_or(fallback)
}

fn chip(
    key: String,
    label: String,
    p: &Palette,
    active: bool,
    enabled: bool,
    on_press: impl Fn(&mut AtWin) + 'static,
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
