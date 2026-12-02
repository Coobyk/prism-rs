//! Shared "installed resources" page engine for the Mods, Resource Packs and
//! Shader Packs pages: background folder scan, enable/disable toggling,
//! delete, and open-folder. Ported from `legacy/instance_window.rs`
//! `render_resources_page`.

use crate::instance_window::InstanceWin;
use crate::state::{self, SharedHandle, TaskSlot, slot_lock, task_slot};
use crate::ui::Palette;
use prism_core::modplatform::{LocalResource, ResourceType};
use rune::tok::type_;
use rune::{El, ScrollSpec, Tx, col, row, text};
use std::path::{Path, PathBuf};

/// Which instance-window page slot a shared helper should read/write.
#[derive(Clone, Copy)]
pub enum Host {
    Mods,
    ResourcePacks,
    ShaderPacks,
}

impl Host {
    pub fn list<'a>(self, s: &'a InstanceWin) -> &'a ListState {
        match self {
            Host::Mods => &s.mods.list,
            Host::ResourcePacks => &s.resource_packs.list,
            Host::ShaderPacks => &s.shader_packs.list,
        }
    }

    pub fn list_mut<'a>(self, s: &'a mut InstanceWin) -> &'a mut ListState {
        match self {
            Host::Mods => &mut s.mods.list,
            Host::ResourcePacks => &mut s.resource_packs.list,
            Host::ShaderPacks => &mut s.shader_packs.list,
        }
    }

    pub fn browser_mut<'a>(
        self,
        s: &'a mut InstanceWin,
    ) -> Option<&'a mut crate::mods_page::browser::Browser> {
        match self {
            Host::Mods => s.mods.browser.as_mut(),
            Host::ResourcePacks => s.resource_packs.browser.as_mut(),
            Host::ShaderPacks => s.shader_packs.browser.as_mut(),
        }
    }
}

/// Page-local state for one installed-resources folder.
#[derive(Default)]
pub struct ListState {
    pub resources: Vec<LocalResource>,
    pub loaded: bool,
    pub loading: bool,
    pub dirty: bool,
    pub error: Option<String>,
    pub toggle_error: Option<String>,
    slot: Option<TaskSlot<Vec<LocalResource>>>,
}

impl ListState {
    /// Ask `poll` to rescan the folder on the next frame.
    pub fn mark_dirty(&mut self) {
        self.dirty = true;
        self.loaded = false;
        self.loading = false;
        self.slot = None;
    }
}

/// Drain the scan slot and kick off a scan when the list is stale. Cheap when
/// idle: one mutex probe plus a couple of branches.
pub fn poll(st: &mut ListState, shared: &SharedHandle, instance_id: &str, rtype: ResourceType) {
    let finished = st.slot.as_ref().and_then(|slot| slot_lock(slot).take());
    if let Some(resources) = finished {
        st.slot = None;
        st.loading = false;
        st.loaded = true;
        st.dirty = false;
        st.resources = resources;
        state::lock(shared).touch();
    }
    if st.slot.is_none() && !st.loading && (st.dirty || !st.loaded) {
        let folder = {
            let shared = state::lock(shared);
            shared
                .instances
                .get(instance_id)
                .map(|inst| inst.game_root().join(rtype.folder()))
        };
        let Some(folder) = folder else {
            st.loaded = true;
            return;
        };
        st.loading = true;
        let slot = task_slot();
        st.slot = Some(slot.clone());
        let runtime = state::lock(shared).runtime.clone();
        let handle = shared.clone();
        runtime.spawn(async move {
            let resources = tokio::task::spawn_blocking(move || {
                prism_core::resources::scan_folder(&folder, rtype)
            })
            .await
            .unwrap_or_default();
            *slot_lock(&slot) = Some(resources);
            state::wake(&handle);
        });
    }
}

/// Rename `path` to toggle the `.disabled` suffix (mirrors
/// `resources::toggle_enabled`).
pub fn toggle(st: &mut ListState, path: PathBuf, file_name: String, enabled: bool) {
    let action = if enabled { "disable" } else { "enable" };
    st.toggle_error = prism_core::resources::toggle_enabled(&path)
        .err()
        .map(|error| format!("Could not {action} {file_name}: {error}"));
    st.mark_dirty();
}

/// Delete an installed resource file, then rescan.
pub fn delete(st: &mut ListState, path: &Path) {
    let _ = std::fs::remove_file(path);
    st.mark_dirty();
}

/// A small chrome button for list rows (ui::button requires a &'static key,
/// which per-row buttons don't have).
fn row_button<S: 'static>(
    key: String,
    label: impl Into<String>,
    p: &Palette,
    enabled: bool,
    on_press: impl Fn(&mut S) + 'static,
) -> El {
    let label = label.into();
    let mut b = row()
        .key(key)
        .role("button")
        .label(label.clone())
        .h(26.0)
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
            .on_press(on_press);
    } else {
        b = b.fill(p.panel.alpha(0.5)).border(1.0, p.border.alpha(0.5));
    }
    b
}

/// The "Open Folder" toolbar action shared by all three pages.
fn open_folder_button(host: Host, folder: PathBuf, p: &Palette) -> El {
    row()
        .key("open-folder")
        .role("button")
        .label("Open Folder")
        .h(28.0)
        .px(10.0)
        .center()
        .radius(6.0)
        .fill(p.panel)
        .border(1.0, p.border)
        .hover_fill(p.hover)
        .press_fill(p.press)
        .on_press_tx(move |s: &mut InstanceWin, tx: &mut Tx| {
            if let Err(error) = tx.open_path(&folder) {
                host.list_mut(s).error =
                    Some(format!("Could not open {}: {error}", folder.display()));
            }
        })
        .child(text("Open Folder").font(type_::LABEL).color(p.text))
}

/// Render the installed-resources page: header with `extra_actions` +
/// "Open Folder", error lines, and the scrollable resource list.
pub fn view(
    s: &InstanceWin,
    p: &Palette,
    host: Host,
    rtype: ResourceType,
    extra_actions: Vec<El>,
) -> El {
    let (name, horizon, folder) = {
        let shared = state::lock(&s.shared);
        match shared.instances.get(&s.instance_id) {
            Some(inst) => (
                inst.name.clone(),
                inst.is_horizon(),
                inst.game_root().join(rtype.folder()),
            ),
            None => (s.instance_id.clone(), false, PathBuf::new()),
        }
    };
    if horizon {
        return col()
            .key("resources-page")
            .grow(1.0)
            .min_w(0.0)
            .h_full()
            .center()
            .child(
                text("This page is not available for Horizon instances.")
                    .font(type_::BODY)
                    .color(p.muted_text),
            );
    }

    let st = host.list(s);

    let mut action_row = row().key("resource-actions").gap(8.0);
    for action in extra_actions {
        action_row = action_row.child(action);
    }
    action_row = action_row.child(open_folder_button(host, folder.clone(), p));

    let header = row()
        .key("resource-header")
        .w_full()
        .px(12.0)
        .py(8.0)
        .gap(8.0)
        .items_center()
        .border_sides([0.0, 0.0, 1.0, 0.0], p.border)
        .child(
            col()
                .key("resource-header-text")
                .grow(1.0)
                .min_w(0.0)
                .child(
                    text(name)
                        .font(type_::TITLE)
                        .color(p.text)
                        .truncate(),
                )
                .child(
                    text(folder.display().to_string())
                        .font(type_::LABEL)
                        .color(p.muted_text)
                        .truncate(),
                ),
        )
        .child(action_row);

    let mut page = col()
        .key("resources-page")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .child(header);

    for error in [&st.error, &st.toggle_error].into_iter().flatten() {
        page = page.child(
            text(error.clone())
                .key(format!("resource-error-{}", error.len()))
                .font(type_::LABEL)
                .color(p.danger)
                .px(12.0)
                .pt(8.0),
        );
    }

    let mut list = col().key("resources-list").gap(4.0).w_full().padding(12.0);
    if !st.loaded {
        list = list.child(
            text("Loading…")
                .font(type_::BODY)
                .color(p.muted_text),
        );
    } else if st.resources.is_empty() {
        list = list.child(
            text(format!("No files in {}", folder.display()))
                .font(type_::BODY)
                .color(p.muted_text),
        );
    }
    for (index, r) in st.resources.iter().enumerate() {
        list = list.child(resource_row(p, host, index, r));
    }

    page.child(
        list.scroll(ScrollSpec::default())
            .grow(1.0)
            .min_h(0.0)
            .w_full(),
    )
}

fn resource_row(p: &Palette, host: Host, index: usize, r: &LocalResource) -> El {
    let enabled = !r.file_name.ends_with(".disabled");
    let display_title = r.title.clone().unwrap_or_else(|| r.file_name.clone());
    let title = if enabled {
        display_title
    } else {
        format!("{display_title} (disabled)")
    };
    let subtitle = format!(
        "{} {} {}",
        r.file_name,
        r.version.clone().unwrap_or_default(),
        r.loader.clone().unwrap_or_default()
    );

    let toggle_path = r.path.clone();
    let toggle_name = r.file_name.clone();
    let delete_path = r.path.clone();
    let toggle_label = if enabled { "Disable" } else { "Enable" };

    row()
        .key(format!("resource-{index}"))
        .w_full()
        .px(12.0)
        .py(8.0)
        .gap(8.0)
        .items_center()
        .fill(p.panel)
        .radius(8.0)
        .child(
            col()
                .key(format!("resource-text-{index}"))
                .grow(1.0)
                .min_w(0.0)
                .child(text(title).font(type_::BODY).color(p.text).truncate())
                .child(
                    text(subtitle)
                        .font(type_::MONO_CAPTION)
                        .color(p.muted_text)
                        .truncate(),
                ),
        )
        .child(row_button(
            format!("toggle-{index}"),
            toggle_label,
            p,
            true,
            move |s: &mut InstanceWin| {
                toggle(host.list_mut(s), toggle_path.clone(), toggle_name.clone(), enabled);
            },
        ))
        .child(row_button(
            format!("delete-{index}"),
            "Delete",
            p,
            true,
            move |s: &mut InstanceWin| {
                delete(host.list_mut(s), &delete_path);
            },
        ))
}
