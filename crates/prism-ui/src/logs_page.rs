//! Instance window page: Minecraft Log — the live console output of the
//! running (or last run) instance. Ported from `legacy/logs_page.rs`'s
//! `Source::Console` viewer.
//!
//! RUNE-PORT: `InstanceWin` has no dedicated state slot or `poll` call for
//! this page, so the console viewer lives in `other_logs_page::State::console`
//! and is serviced by `other_logs_page::poll`, which the window calls every
//! frame. Everything else about the page is self-contained here.

pub(crate) mod viewer;

use crate::instance_window::InstanceWin;
use crate::logs_page::viewer::Viewer;
use crate::state;
use crate::ui::{self, Palette};
use prism_core::logs::{upload_log, CrashInfo};
use rune::tok::type_;
use rune::{col, el, row, text, text_input, El, GrowthSpec, ScrollSpec, Tx};
use std::borrow::Cow;
use std::sync::{Arc, Mutex};

/// Console-log state. Stored inside `other_logs_page::State` — see module docs.
#[derive(Default)]
pub struct Console {
    pub viewer: Viewer,
    /// The `RunningInstance::log` currently mirrored, and how many entries
    /// have been appended (each entry may hold several `\n`-separated lines).
    pub log: Option<Arc<Mutex<Vec<String>>>>,
    pub len: usize,
    /// `(content_revision, text)` snapshot awaiting upload confirmation.
    pub upload_confirm: Option<(u64, String)>,
    /// Whether the crash banner's inline crash-report viewer is expanded.
    pub show_crash_report: bool,
}

/// Sync the console viewer with the live log and drain its upload slot.
/// Called every frame from `other_logs_page::poll`.
pub(crate) fn poll_console(s: &mut InstanceWin) {
    let console = &mut s.other_logs.console;

    let current = {
        let shared = state::lock(&s.shared);
        shared
            .running
            .get(&s.instance_id)
            .map(|running| running.log.clone())
    };
    let unchanged = match (&current, &console.log) {
        (Some(a), Some(b)) => Arc::ptr_eq(a, b),
        (None, None) => true,
        _ => false,
    };
    if !unchanged {
        console.viewer.replace(None);
        console.viewer.status.clear();
        console.len = 0;
        console.log = current.clone();
        console.show_crash_report = false;
        state::lock(&s.shared).touch();
    }
    if let Some(current) = current {
        let new_entries: Vec<String> = match current.lock() {
            Ok(log) => {
                if console.len == log.len() {
                    Vec::new()
                } else {
                    let entries = log[console.len..].to_vec();
                    console.len = log.len();
                    entries
                }
            }
            Err(_) => Vec::new(),
        };
        if !new_entries.is_empty() {
            console.viewer.extend(&new_entries);
            // Live log growth must trigger a redraw even when the window is
            // otherwise idle (`poll`'s `changed` only tracks `shared.revision`).
            state::lock(&s.shared).touch();
        }
    }

    console.viewer.poll();
    if console.viewer.drain_upload() {
        state::lock(&s.shared).touch();
    }
}

fn crash_info(s: &InstanceWin) -> Option<Arc<CrashInfo>> {
    let crash = {
        let shared = state::lock(&s.shared);
        shared.running.get(&s.instance_id)?.crash.clone()
    };
    let info = crash.lock().unwrap_or_else(|p| p.into_inner()).clone();
    info
}

fn combined_crash_reports(info: &CrashInfo) -> String {
    if info.reports.len() == 1 {
        return info.reports[0].text.clone();
    }
    info.reports
        .iter()
        .map(|report| format!("---- {} ----\n{}", report.name, report.text))
        .collect::<Vec<_>>()
        .join("\n\n")
}

fn current_crash_report_text(s: &InstanceWin) -> Option<String> {
    let info = crash_info(s)?;
    (!info.reports.is_empty()).then(|| combined_crash_reports(&info))
}

fn queue_crash_report_upload(s: &mut InstanceWin) {
    let Some(text) = current_crash_report_text(s) else {
        return;
    };
    let console = &mut s.other_logs.console;
    if console.viewer.uploading || console.upload_confirm.is_some() {
        return;
    }
    let revision = console.viewer.content_revision;
    console.upload_confirm = Some((revision, text));
}

fn copy_crash_report(s: &mut InstanceWin, tx: &mut Tx) {
    let Some(text) = current_crash_report_text(s) else {
        return;
    };
    tx.copy(text);
    s.other_logs.console.viewer.status = "Crash report copied to clipboard.".into();
}

fn start_console_upload(s: &mut InstanceWin) {
    let Some((rev, text)) = s.other_logs.console.upload_confirm.take() else {
        return;
    };
    let viewer = &mut s.other_logs.console.viewer;
    if viewer.uploading || text.trim().is_empty() {
        return;
    }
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
    let viewer = &mut s.other_logs.console.viewer;
    if let Some(line) = viewer.step(previous) {
        if let Some(row) = viewer.row_of_line(line) {
            tx.scroll_into_view(format!("log-line-{row}"));
        }
    }
}

/// Color-coded log-level filter pill shared by the console and file log
/// toolbars. `active` is the viewer's current [`viewer::LevelFilter`].
pub(crate) fn level_pill<S: 'static>(
    level: viewer::LevelFilter,
    active: viewer::LevelFilter,
    p: &Palette,
    on_press: impl Fn(&mut S) + 'static,
) -> El {
    let (label, tint) = match level {
        viewer::LevelFilter::All => ("All", p.accent),
        viewer::LevelFilter::Errors => ("Errors", p.danger),
        viewer::LevelFilter::Warnings => ("Warnings", p.warning),
        viewer::LevelFilter::Infos => ("Info", p.accent_secondary),
    };
    let selected = active == level;
    let mut pill = row()
        .key(format!("log-level-{label}"))
        .role("button")
        .label(label.to_owned())
        .h(26.0)
        .px(10.0)
        .center()
        .gap(6.0)
        .radius(999.0)
        .child(el().size(7.0, 7.0).radius(999.0).fill(tint))
        .child(text(label).font(type_::LABEL).color(if selected {
            p.text
        } else {
            p.secondary_text
        }));
    if selected {
        pill = pill
            .fill(tint.alpha(if p.dark { 0.22 } else { 0.15 }))
            .border(1.0, tint.alpha(0.6));
    } else {
        pill = pill
            .fill(rune::Color::TRANSPARENT)
            .border(1.0, rune::Color::TRANSPARENT)
            .hover_fill(p.hover)
            .hover_border(tint.alpha(0.45));
    }
    pill.press_fill(p.press)
        .press_scale(0.96)
        .on_press(on_press)
}

fn console_viewer(s: &InstanceWin) -> &Viewer {
    &s.other_logs.console.viewer
}

/// The scrollable log document. `viewer_of` selects which viewer the
/// `virtual_rows` builder reads (the closures only receive `&InstanceWin`).
pub(crate) fn document(
    viewer: &Viewer,
    viewer_of: fn(&InstanceWin) -> &Viewer,
    follow: bool,
    empty_message: &str,
    p: &Palette,
) -> El {
    let count = viewer.visible_len();
    let body = if count == 0 {
        let message = if viewer.lines.is_empty() {
            empty_message.to_owned()
        } else {
            "No lines match the level filter.".to_owned()
        };
        col()
            .key("log-empty")
            .grow(1.0)
            .min_h(0.0)
            .w_full()
            .padding(12.0)
            .child(text(message).font(type_::BODY).color(p.muted_text))
    } else {
        let spec = if follow {
            ScrollSpec::stick_bottom()
        } else {
            ScrollSpec::default()
        };
        let mut scroll = col()
            .key("log-scroll")
            .scroll(spec)
            .grow(1.0)
            .min_h(0.0)
            .w_full()
            .fill(p.base);
        if !viewer.wrap {
            // Unwrapped lines keep their natural width and scroll sideways.
            scroll = scroll.scroll_xy();
        }
        let version = (count, viewer.content_revision, viewer.wrap, viewer.level);
        let palette = p.clone();
        scroll.child(
            col()
                .key("log-rows")
                .growth(GrowthSpec::default())
                .virtual_rows(
                    count,
                    18.0,
                    |_s: &InstanceWin, i| Cow::Owned(format!("log-line-{i}")),
                    move |s: &InstanceWin, i| viewer::line_el(viewer_of(s), i, &palette),
                )
                .virtual_rows_version(version),
        )
    };
    // Crisp rounded terminal card around the log document.
    col()
        .key("log-document")
        .grow(1.0)
        .min_h(0.0)
        .w_full()
        .padding(10.0)
        .child(
            col()
                .key("log-terminal")
                .grow(1.0)
                .min_h(0.0)
                .w_full()
                .radius(12.0)
                .fill(p.base)
                .border(1.0, p.border)
                .clip_rounded(12.0)
                .child(body),
        )
}

/// Status line and share-link row shared by both log viewers.
/// `viewer_of_mut` selects which viewer "Copy Link" writes its status into.
pub(crate) fn status_and_url(
    viewer: &Viewer,
    viewer_of_mut: for<'a> fn(&'a mut InstanceWin) -> &'a mut Viewer,
    p: &Palette,
) -> El {
    let mut col_el = col().key("log-meta").w_full().gap(2.0);
    if !viewer.status.is_empty() {
        col_el = col_el.child(
            text(viewer.status.clone())
                .font(type_::MONO_CAPTION)
                .color(p.secondary_text),
        );
    }
    if let Some(url) = &viewer.url {
        let open_url = url.clone();
        let copy_url = url.clone();
        col_el = col_el.child(
            row()
                .key("log-url-row")
                .gap(8.0)
                .center_y()
                .child(viewer::button_tx(
                    "open-log-url",
                    url.clone(),
                    p,
                    true,
                    move |_s: &mut InstanceWin, tx: &mut Tx| {
                        let _ = tx.open_url(&open_url);
                    },
                ))
                .child(viewer::button_tx(
                    "copy-log-url",
                    "Copy Link",
                    p,
                    true,
                    move |s: &mut InstanceWin, tx: &mut Tx| {
                        tx.copy(copy_url.clone());
                        viewer_of_mut(s).status = "Link copied to clipboard.".into();
                    },
                )),
        );
    }
    col_el
}

pub(crate) fn console_viewer_mut(s: &mut InstanceWin) -> &mut Viewer {
    &mut s.other_logs.console.viewer
}

fn crash_banner(s: &InstanceWin, info: &CrashInfo, p: &Palette) -> El {
    let expanded = s.other_logs.console.show_crash_report;
    let has_reports = !info.reports.is_empty();
    let detail = if has_reports {
        let names = info
            .reports
            .iter()
            .map(|report| report.name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        format!(
            "Crash report{}: {names}",
            if info.reports.len() == 1 { "" } else { "s" }
        )
    } else {
        "Minecraft did not write a crash report file.".to_string()
    };
    let mut banner = col()
        .key("crash-banner")
        .w_full()
        .px(14.0)
        .py(10.0)
        .gap(8.0)
        .linear_gradient(
            std::f32::consts::FRAC_PI_2,
            [
                (0.0, p.danger.alpha(if p.dark { 0.22 } else { 0.14 })),
                (1.0, p.danger.alpha(if p.dark { 0.07 } else { 0.05 })),
            ],
        )
        .border(1.0, p.danger.alpha(0.5))
        .radius(12.0)
        .child(
            row()
                .key("crash-title-row")
                .w_full()
                .gap(10.0)
                .center_y()
                .child(
                    el().size(30.0, 30.0)
                        .radius(15.0)
                        .fill(p.danger.alpha(0.18))
                        .border(1.0, p.danger.alpha(0.45))
                        .center()
                        .child(rune::icon(&crate::icons::WARNING, 16.0).color(p.danger)),
                )
                .child(
                    col()
                        .key("crash-summary")
                        .gap(2.0)
                        .child(text("Minecraft crashed").font(type_::TITLE).color(p.danger))
                        .child(
                            text(info.reason.clone())
                                .font(type_::BODY)
                                .color(p.text)
                                .wrap_anywhere(),
                        ),
                ),
        )
        .child(
            text(detail)
                .font(type_::MONO_CAPTION)
                .color(p.secondary_text)
                .wrap_anywhere(),
        );
    if has_reports {
        let uploading = s.other_logs.console.viewer.uploading;
        banner = banner.child(
            row()
                .key("crash-actions")
                .gap(8.0)
                .flex_wrap()
                .child(ui::button(
                    "toggle-crash-report",
                    if expanded {
                        "Hide crash report"
                    } else {
                        "View crash report"
                    },
                    p,
                    true,
                    |s: &mut InstanceWin| {
                        s.other_logs.console.show_crash_report =
                            !s.other_logs.console.show_crash_report;
                    },
                ))
                .child(viewer::button_tx(
                    "copy-crash-report",
                    "Copy Crash Report",
                    p,
                    true,
                    |s: &mut InstanceWin, tx: &mut Tx| copy_crash_report(s, tx),
                ))
                .child(ui::spectral_button(
                    "upload-crash-report",
                    Some(&crate::icons::UPLOAD),
                    "Upload to mclo.gs",
                    p,
                    !uploading,
                    |s: &mut InstanceWin| queue_crash_report_upload(s),
                )),
        );
    }
    if expanded && has_reports {
        banner = banner.child(
            col()
                .key("crash-report-text")
                .w_full()
                .h(220.0)
                .fill(p.base)
                .border(1.0, p.border)
                .radius(10.0)
                .padding(8.0)
                .scroll(ScrollSpec::default())
                .child(
                    text(combined_crash_reports(info))
                        .font(type_::MONO_CAPTION)
                        .color(p.text)
                        .wrap_anywhere(),
                ),
        );
    }
    banner
}

pub fn view(s: &InstanceWin, p: &Palette) -> El {
    let viewer = &s.other_logs.console.viewer;
    let searchable = !viewer.matches.is_empty();
    let empty = viewer.lines.is_empty();
    let follow = s.log_follow;
    let crash = crash_info(s);

    let level = viewer.level;
    let toolbar = col()
        .key("log-toolbar")
        .w_full()
        .px(12.0)
        .py(8.0)
        .gap(6.0)
        .fill(p.surface_elevated)
        .border(1.0, p.border)
        .radius(12.0)
        .child(
            row()
                .key("log-toolbar-row")
                .w_full()
                .gap(8.0)
                .center_y()
                .flex_wrap()
                .child(rune::icon(&crate::icons::TERMINAL, 14.0).color(p.muted_text))
                .child(level_pill(
                    viewer::LevelFilter::All,
                    level,
                    p,
                    |s: &mut InstanceWin| {
                        s.other_logs
                            .console
                            .viewer
                            .set_level(viewer::LevelFilter::All);
                    },
                ))
                .child(level_pill(
                    viewer::LevelFilter::Errors,
                    level,
                    p,
                    |s: &mut InstanceWin| {
                        s.other_logs
                            .console
                            .viewer
                            .set_level(viewer::LevelFilter::Errors);
                    },
                ))
                .child(level_pill(
                    viewer::LevelFilter::Warnings,
                    level,
                    p,
                    |s: &mut InstanceWin| {
                        s.other_logs
                            .console
                            .viewer
                            .set_level(viewer::LevelFilter::Warnings);
                    },
                ))
                .child(level_pill(
                    viewer::LevelFilter::Infos,
                    level,
                    p,
                    |s: &mut InstanceWin| {
                        s.other_logs
                            .console
                            .viewer
                            .set_level(viewer::LevelFilter::Infos);
                    },
                ))
                .child(
                    text_input(&viewer.query, type_::LABEL)
                        .key("log-search")
                        .single_line()
                        .placeholder("Find in log…", p.muted_text)
                        .w(170.0)
                        .h(28.0)
                        .px(12.0)
                        .fill(p.base)
                        .border(1.0, p.border)
                        .radius(999.0)
                        .on_edit(|s: &mut InstanceWin| &mut s.other_logs.console.viewer.query)
                        .on_submit(|s: &mut InstanceWin, tx: &mut Tx| step_match(s, false, tx)),
                )
                .child(viewer::button_tx(
                    "prev-log-match",
                    "Previous",
                    p,
                    searchable,
                    |s: &mut InstanceWin, tx: &mut Tx| {
                        step_match(s, true, tx);
                    },
                ))
                .child(viewer::button_tx(
                    "next-log-match",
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
                    "copy-log",
                    "Copy All",
                    p,
                    !empty,
                    |s: &mut InstanceWin, tx: &mut Tx| {
                        let viewer = &mut s.other_logs.console.viewer;
                        tx.copy(viewer.text());
                        viewer.status = "Log copied to clipboard.".into();
                    },
                ))
                .child(viewer::button_tx(
                    "upload-log",
                    "Upload",
                    p,
                    !empty && !viewer.uploading,
                    |s: &mut InstanceWin, _tx: &mut Tx| {
                        let viewer = &s.other_logs.console.viewer;
                        if viewer.uploading || viewer.lines.is_empty() {
                            return;
                        }
                        let rev = viewer.content_revision;
                        let text_snapshot = viewer.text();
                        s.other_logs.console.upload_confirm = Some((rev, text_snapshot));
                    },
                ))
                .child(viewer::button(
                    "log-wrap",
                    if viewer.wrap { "Unwrap" } else { "Wrap" },
                    p,
                    true,
                    |s: &mut InstanceWin| {
                        s.other_logs.console.viewer.wrap = !s.other_logs.console.viewer.wrap;
                    },
                ))
                .child(viewer::button(
                    "log-follow",
                    if follow { "Following" } else { "Follow" },
                    p,
                    true,
                    |s: &mut InstanceWin| {
                        s.log_follow = !s.log_follow;
                    },
                )),
        );

    let mut page = col()
        .key("log-page")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .fill(p.window)
        .child(
            row()
                .key("log-header")
                .w_full()
                .h(36.0)
                .px(12.0)
                .center_y()
                .fill(p.panel)
                .border_sides([0.0, 0.0, 1.0, 0.0], p.border)
                .child(text("Console output").font(type_::TITLE).color(p.text)),
        );
    if let Some(info) = crash.as_ref().map(|info| &**info) {
        page = page.child(crash_banner(s, info, p));
    }
    page = page
        .child(toolbar)
        .child(status_and_url(viewer, console_viewer_mut, p))
        .child(document(
            viewer,
            console_viewer,
            follow,
            "No console output yet. Launch the instance to see its log.",
            p,
        ));

    if s.other_logs.console.upload_confirm.is_some() {
        page = page.child(upload_confirm_overlay(s, p));
    }
    page
}

fn upload_confirm_overlay(_s: &InstanceWin, p: &Palette) -> El {
    let content = col()
        .key("upload-confirm")
        .gap(10.0)
        .child(text("Upload this log to mclo.gs?").font(type_::TITLE).color(p.text))
        .child(
            text("Anyone with the link can read it.\nKnown private data is redacted.\nOther private data may remain.")
                .font(type_::BODY)
                .color(p.secondary_text),
        )
        .child(
            row()
                .key("upload-confirm-buttons")
                .w_full()
                .gap(8.0)
                .justify_end()
                .child(ui::button("upload-cancel", "Cancel", p, true, |s: &mut InstanceWin| {
                    s.other_logs.console.upload_confirm = None;
                }))
                .child(ui::button("upload-confirm", "Upload", p, true, |s: &mut InstanceWin| {
                    start_console_upload(s);
                })),
        );
    ui::modal_backdrop::<InstanceWin>(content, p, 420.0, |s: &mut InstanceWin| {
        s.other_logs.console.upload_confirm = None;
    })
}
