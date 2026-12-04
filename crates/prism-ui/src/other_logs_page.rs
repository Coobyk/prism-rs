//! Instance window page: Other Logs — log files on disk under the instance's
//! `logs/` directory. Ported from `legacy/logs_page.rs`'s `Source::Other`
//! viewer plus `refresh_other_logs` / `select_log` / `confirm_log_delete`.
//!
//! RUNE-PORT: this page's `State` also hosts the Minecraft Log page's console
//! viewer (`console`), because `InstanceWin` has no state slot for
//! `logs_page`; `poll` services both. See `logs_page.rs` module docs.

use crate::instance_window::{InstanceWin, Page};
use crate::logs_page::viewer::{self, Viewer};
use crate::state;
use crate::ui::{self, Palette};
use prism_core::logs::{upload_log, LogFile};
use rune::tok::type_;
use rune::{col, row, text, text_input, El, ScrollSpec, Tx};

#[derive(Default)]
pub struct State {
    pub files: Vec<LogFile>,
    pub selected: Option<LogFile>,
    pub revision: u64,
    pub deleting: bool,
    pub files_status: String,
    pub viewer: Viewer,
    pub list_slot: Option<state::TaskSlot<(u64, Result<Vec<LogFile>, String>)>>,
    /// `(revision, result)` for the in-flight file read.
    pub read_slot: Option<state::TaskSlot<(u64, Result<String, String>)>>,
    /// `(revision, result)` for the in-flight delete.
    pub delete_slot: Option<state::TaskSlot<Result<(), String>>>,
    pub confirm: Option<Confirm>,
    /// The initial `LogFile::list` has been requested (page lazy-loads).
    pub list_started: bool,
    /// File name `start_list` should re-select once the listing returns.
    pub pending_name: Option<String>,
    /// Minecraft Log page state — see module docs.
    pub console: crate::logs_page::Console,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Confirm {
    Upload,
    Delete,
}

fn other_viewer(s: &InstanceWin) -> &Viewer {
    &s.other_logs.viewer
}

fn other_viewer_mut(s: &mut InstanceWin) -> &mut Viewer {
    &mut s.other_logs.viewer
}

fn game_root(s: &InstanceWin) -> Option<std::path::PathBuf> {
    let shared = state::lock(&s.shared);
    shared
        .instances
        .get(&s.instance_id)
        .filter(|instance| !instance.is_external())
        .map(|instance| instance.game_root())
}

fn start_list(s: &mut InstanceWin) {
    let root = game_root(s);
    let name = s
        .other_logs
        .selected
        .as_ref()
        .map(|file| file.name().to_owned());
    s.other_logs.revision += 1;
    let revision = s.other_logs.revision;
    s.other_logs.files.clear();
    s.other_logs.selected = None;
    s.other_logs.viewer.replace(None);
    s.other_logs.viewer.status.clear();
    let Some(root) = root else {
        s.other_logs.files_status = "The Java instance no longer exists.".into();
        return;
    };
    s.other_logs.files_status = "Loading logs…".into();
    s.other_logs.pending_name = name;
    let slot = state::task_slot::<(u64, Result<Vec<LogFile>, String>)>();
    s.other_logs.list_slot = Some(slot.clone());
    let handle = s.shared.clone();
    let runtime = state::lock(&s.shared).runtime.clone();
    runtime.handle().spawn_blocking(move || {
        let result = LogFile::list(&root).map_err(|error| error.to_string());
        *state::slot_lock(&slot) = Some((revision, result));
        state::wake(&handle);
    });
}

fn start_read(s: &mut InstanceWin, file: LogFile) {
    s.other_logs.revision += 1;
    let revision = s.other_logs.revision;
    s.other_logs.selected = Some(file.clone());
    s.other_logs.viewer.replace(None);
    s.other_logs.viewer.status = "Reading log…".into();
    let slot = state::task_slot::<(u64, Result<String, String>)>();
    s.other_logs.read_slot = Some(slot.clone());
    let handle = s.shared.clone();
    let runtime = state::lock(&s.shared).runtime.clone();
    runtime.handle().spawn_blocking(move || {
        let result = file.read().map_err(|error| error.to_string());
        *state::slot_lock(&slot) = Some((revision, result));
        state::wake(&handle);
    });
}

fn start_delete(s: &mut InstanceWin) {
    let Some(file) = s.other_logs.selected.clone() else {
        return;
    };
    s.other_logs.deleting = true;
    let (paths, instance, runtime) = {
        let shared = state::lock(&s.shared);
        let Some(instance) = shared
            .instances
            .get(&s.instance_id)
            .filter(|instance| !instance.is_external() && instance.game_root() == file.game_root())
            .cloned()
        else {
            drop(shared);
            s.other_logs.deleting = false;
            s.other_logs.files_status = "The instance game folder changed.".into();
            return;
        };
        if !instance.root.join("instance.cfg").is_file() || shared.is_running(&s.instance_id) {
            drop(shared);
            s.other_logs.deleting = false;
            s.other_logs.files_status =
                "Stop Minecraft before deleting logs, and check that the instance still exists."
                    .into();
            return;
        }
        (shared.paths.clone(), instance, shared.runtime.clone())
    };
    let lock = match crate::instance_lock::acquire(&paths, &instance) {
        Ok(lock) => lock,
        Err(error) => {
            s.other_logs.deleting = false;
            s.other_logs.files_status = format!("Could not delete log: {error}");
            return;
        }
    };
    let slot = state::task_slot::<Result<(), String>>();
    s.other_logs.delete_slot = Some(slot.clone());
    let handle = s.shared.clone();
    runtime.handle().spawn_blocking(move || {
        let _lock = lock;
        let result = file.delete().map_err(|error| error.to_string());
        *state::slot_lock(&slot) = Some(result);
        state::wake(&handle);
    });
}

fn start_upload(s: &mut InstanceWin) {
    let Some(confirm) = s.other_logs.confirm.take() else {
        return;
    };
    if confirm != Confirm::Upload {
        return;
    }
    let viewer = &mut s.other_logs.viewer;
    if viewer.uploading || viewer.lines.is_empty() {
        return;
    }
    let rev = viewer.content_revision;
    let text = viewer.text();
    viewer.uploading = true;
    viewer.upload_rev = rev;
    viewer.url = None;
    viewer.status = "Uploading log…".into();
    let slot = state::task_slot::<(u64, Result<String, String>)>();
    viewer.upload_slot = Some(slot.clone());
    let handle = s.shared.clone();
    let runtime = state::lock(&s.shared).runtime.clone();
    runtime.spawn(async move {
        let result = upload_log(&text)
            .await
            .map(|url| url.to_string())
            .map_err(|error| error);
        *state::slot_lock(&slot) = Some((rev, result));
        state::wake(&handle);
    });
}

fn step_match(s: &mut InstanceWin, previous: bool, tx: &mut Tx) {
    if let Some(line) = s.other_logs.viewer.step(previous) {
        if let Some(row) = s.other_logs.viewer.row_of_line(line) {
            tx.scroll_into_view(format!("log-line-{row}"));
        }
    }
}

pub fn poll(s: &mut InstanceWin) {
    // The Minecraft Log page has no poll of its own; its state lives here.
    crate::logs_page::poll_console(s);

    if s.page == Page::OtherLogs && !s.other_logs.list_started {
        s.other_logs.list_started = true;
        start_list(s);
        state::lock(&s.shared).touch();
    }

    if let Some(slot) = s.other_logs.list_slot.clone() {
        let result = state::slot_lock(&slot).take();
        if result.is_some() {
            state::lock(&s.shared).touch();
        }
        if let Some((revision, result)) = result {
            if revision == s.other_logs.revision {
                match result {
                    Ok(files) => {
                        let name = s.other_logs.pending_name.take();
                        let selected = name.and_then(|name| {
                            files.iter().find(|file| file.name() == name).cloned()
                        });
                        s.other_logs.files = files;
                        s.other_logs.files_status.clear();
                        if let Some(file) = selected {
                            start_read(s, file);
                        }
                    }
                    Err(error) => {
                        s.other_logs.files_status = format!("Could not list logs: {error}")
                    }
                }
            }
        }
    }

    if let Some(slot) = s.other_logs.read_slot.clone() {
        let result = state::slot_lock(&slot).take();
        if result.is_some() {
            state::lock(&s.shared).touch();
        }
        if let Some((revision, result)) = result {
            if revision == s.other_logs.revision {
                match result {
                    Ok(text) => {
                        s.other_logs.viewer.status.clear();
                        s.other_logs.viewer.replace(Some(text));
                    }
                    Err(error) => {
                        s.other_logs.viewer.status = format!("Could not read log: {error}")
                    }
                }
            }
        }
    }

    if let Some(slot) = s.other_logs.delete_slot.clone() {
        let result = state::slot_lock(&slot).take();
        if result.is_some() {
            state::lock(&s.shared).touch();
        }
        if let Some(result) = result {
            s.other_logs.deleting = false;
            match result {
                Ok(()) => start_list(s),
                Err(error) => s.other_logs.files_status = format!("Could not delete log: {error}"),
            }
        }
    }

    s.other_logs.viewer.poll();
    if s.other_logs.viewer.drain_upload() {
        state::lock(&s.shared).touch();
    }
}

pub fn view(s: &InstanceWin, p: &Palette) -> El {
    let viewer = &s.other_logs.viewer;
    let searchable = !viewer.matches.is_empty();
    let empty = viewer.lines.is_empty();
    let running = {
        let shared = state::lock(&s.shared);
        shared.is_running(&s.instance_id)
    };
    let files_status = s.other_logs.files_status.clone();

    let level = viewer.level;
    let toolbar = col()
        .key("olog-toolbar")
        .w_full()
        .px(12.0)
        .py(8.0)
        .gap(6.0)
        .fill(p.surface_elevated)
        .border(1.0, p.border)
        .radius(12.0)
        .child(
            row()
                .key("olog-toolbar-row")
                .w_full()
                .gap(8.0)
                .center_y()
                .flex_wrap()
                .child(rune::icon(&crate::icons::FILE_TEXT, 14.0).color(p.muted_text))
                .child(crate::logs_page::level_pill(
                    viewer::LevelFilter::All,
                    level,
                    p,
                    |s: &mut InstanceWin| {
                        s.other_logs.viewer.set_level(viewer::LevelFilter::All);
                    },
                ))
                .child(crate::logs_page::level_pill(
                    viewer::LevelFilter::Errors,
                    level,
                    p,
                    |s: &mut InstanceWin| {
                        s.other_logs.viewer.set_level(viewer::LevelFilter::Errors);
                    },
                ))
                .child(crate::logs_page::level_pill(
                    viewer::LevelFilter::Warnings,
                    level,
                    p,
                    |s: &mut InstanceWin| {
                        s.other_logs.viewer.set_level(viewer::LevelFilter::Warnings);
                    },
                ))
                .child(crate::logs_page::level_pill(
                    viewer::LevelFilter::Infos,
                    level,
                    p,
                    |s: &mut InstanceWin| {
                        s.other_logs.viewer.set_level(viewer::LevelFilter::Infos);
                    },
                ))
                .child(
                    text_input(&viewer.query, type_::LABEL)
                        .key("olog-search")
                        .single_line()
                        .placeholder("Find in log…", p.muted_text)
                        .w(170.0)
                        .h(28.0)
                        .px(12.0)
                        .fill(p.base)
                        .border(1.0, p.border)
                        .radius(999.0)
                        .on_edit(|s: &mut InstanceWin| &mut s.other_logs.viewer.query)
                        .on_submit(|s: &mut InstanceWin, tx: &mut Tx| step_match(s, false, tx)),
                )
                .child(viewer::button_tx(
                    "prev-olog-match",
                    "Previous",
                    p,
                    searchable,
                    |s: &mut InstanceWin, tx: &mut Tx| {
                        step_match(s, true, tx);
                    },
                ))
                .child(viewer::button_tx(
                    "next-olog-match",
                    "Next",
                    p,
                    searchable,
                    |s: &mut InstanceWin, tx: &mut Tx| {
                        step_match(s, false, tx);
                    },
                ))
                .child(
                    text(viewer.match_count_label())
                        .font(type_::MONO_CAPTION)
                        .color(p.muted_text),
                )
                .child(viewer::button_tx(
                    "copy-olog",
                    "Copy All",
                    p,
                    !empty,
                    |s: &mut InstanceWin, tx: &mut Tx| {
                        let viewer = &mut s.other_logs.viewer;
                        tx.copy(viewer.text());
                        viewer.status = "Log copied to clipboard.".into();
                    },
                ))
                .child(viewer::button_tx(
                    "upload-olog",
                    "Upload",
                    p,
                    !empty && !viewer.uploading,
                    |s: &mut InstanceWin, _tx: &mut Tx| {
                        let viewer = &s.other_logs.viewer;
                        if viewer.uploading
                            || viewer.lines.is_empty()
                            || s.other_logs.confirm.is_some()
                        {
                            return;
                        }
                        s.other_logs.confirm = Some(Confirm::Upload);
                    },
                ))
                .child(viewer::button(
                    "olog-wrap",
                    if viewer.wrap { "Unwrap" } else { "Wrap" },
                    p,
                    true,
                    |s: &mut InstanceWin| {
                        s.other_logs.viewer.wrap = !s.other_logs.viewer.wrap;
                    },
                ))
                .child(viewer::button(
                    "refresh-logs",
                    "Refresh",
                    p,
                    true,
                    |s: &mut InstanceWin| {
                        start_list(s);
                    },
                ))
                .child(viewer::button(
                    "delete-log",
                    "Delete",
                    p,
                    s.other_logs.selected.is_some() && !s.other_logs.deleting && !running,
                    move |s: &mut InstanceWin| {
                        if s.other_logs.selected.is_some() && !s.other_logs.deleting && !running {
                            s.other_logs.confirm = Some(Confirm::Delete);
                        }
                    },
                )),
        );

    // File list column.
    let mut file_list = col()
        .key("log-files")
        .w(200.0)
        .h_full()
        .fill(p.panel)
        .border_sides([0.0, 1.0, 0.0, 0.0], p.border)
        .scroll(ScrollSpec::default())
        .padding(4.0)
        .gap(2.0);
    if s.other_logs.files.is_empty() {
        file_list = file_list.child(
            text("No log files.")
                .font(type_::BODY)
                .color(p.muted_text)
                .padding(8.0),
        );
    }
    for (index, file) in s.other_logs.files.iter().enumerate() {
        let selected = s.other_logs.selected.as_ref() == Some(file);
        let name = file.name().to_owned();
        let file_clone = file.clone();
        file_list = file_list.child(
            row()
                .key(format!("log-file-{index}"))
                .role("button")
                .label(name.clone())
                .w_full()
                .h(26.0)
                .px(8.0)
                .center_y()
                .radius(4.0)
                .fill(if selected {
                    p.selection
                } else {
                    rune::Color::TRANSPARENT
                })
                .hover_fill(p.hover)
                .on_press(move |s: &mut InstanceWin| {
                    if s.other_logs.selected.as_ref() != Some(&file_clone) {
                        start_read(s, file_clone.clone());
                    }
                })
                .child(text(name).font(type_::BODY).color(p.text).truncate()),
        );
    }

    let empty_message = if s.other_logs.selected.is_some() {
        "No log contents to display."
    } else {
        "Select a log to view it."
    };
    let document = crate::logs_page::document(viewer, other_viewer, false, empty_message, p);

    let body = row()
        .key("olog-body")
        .grow(1.0)
        .min_h(0.0)
        .w_full()
        .child(file_list)
        .child(
            col()
                .key("olog-viewer")
                .grow(1.0)
                .min_w(0.0)
                .h_full()
                .min_h(0.0)
                .child(document),
        );

    let mut page = col()
        .key("other-logs-page")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .fill(p.window)
        .child(
            row()
                .key("olog-header")
                .w_full()
                .h(36.0)
                .px(12.0)
                .center_y()
                .fill(p.panel)
                .border_sides([0.0, 0.0, 1.0, 0.0], p.border)
                .child(text("Other Logs · logs/").font(type_::TITLE).color(p.text)),
        )
        .child(toolbar)
        .child(crate::logs_page::status_and_url(
            viewer,
            other_viewer_mut,
            p,
        ));
    if !files_status.is_empty() {
        page = page.child(
            text(files_status)
                .font(type_::MONO_CAPTION)
                .color(p.secondary_text)
                .px(12.0),
        );
    }
    page = page.child(body);

    if let Some(confirm) = s.other_logs.confirm {
        page = page.child(confirm_overlay(confirm, s, p));
    }
    page
}

fn confirm_overlay(confirm: Confirm, s: &InstanceWin, p: &Palette) -> El {
    let (title, message, action_label): (String, &str, &str) = match confirm {
        Confirm::Upload => (
            "Upload this log to mclo.gs?".to_owned(),
            "Anyone with the link can read it.\nKnown private data is redacted.\nOther private data may remain.",
            "Upload",
        ),
        Confirm::Delete => {
            let name = s
                .other_logs
                .selected
                .as_ref()
                .map(|file| file.name().to_owned())
                .unwrap_or_default();
            (
                format!("Delete {name}?"),
                "This permanently removes\nthe selected log.",
                "Delete",
            )
        }
    };
    let content = col()
        .key("olog-confirm")
        .gap(10.0)
        .child(text(title).font(type_::TITLE).color(p.text))
        .child(
            text(message.to_owned())
                .font(type_::BODY)
                .color(p.secondary_text),
        )
        .child(
            row()
                .key("olog-confirm-buttons")
                .w_full()
                .gap(8.0)
                .justify_end()
                .child(ui::button(
                    "olog-confirm-cancel",
                    "Cancel",
                    p,
                    true,
                    |s: &mut InstanceWin| {
                        s.other_logs.confirm = None;
                    },
                ))
                .child(ui::button(
                    "olog-confirm-ok",
                    action_label,
                    p,
                    true,
                    move |s: &mut InstanceWin| match confirm {
                        Confirm::Upload => start_upload(s),
                        Confirm::Delete => {
                            s.other_logs.confirm = None;
                            start_delete(s);
                        }
                    },
                )),
        );
    ui::modal_backdrop::<InstanceWin>(content, p, 420.0, |s: &mut InstanceWin| {
        s.other_logs.confirm = None;
    })
}
