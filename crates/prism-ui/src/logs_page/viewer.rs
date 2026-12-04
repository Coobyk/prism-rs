//! Shared log-document viewer used by the Minecraft Log page (live console
//! output) and the Other Logs page (log files on disk). Ported from
//! `legacy/logs_page.rs`'s `Viewer`: incremental search with prev/next
//! navigation, copy-all, mclo.gs upload and optional line wrapping.
//!
//! Rune differences from the GPUI original:
//! - Rows are built through `El::virtual_rows`, so the row key is the index
//!   (`log-line-{i}`); `Tx::scroll_into_view` reveals matches by that key.
//! - Search-match highlighting renders as segmented text only when lines are
//!   unwrapped; wrapped lines draw plainly (segment-per-range wrapping is not
//!   expressible). Matches and navigation still work either way.
//! - Rebuilds happen lazily in `poll` (the query `TextEdit` is the source of
//!   truth) rather than in an input-event subscription.

use crate::state;
use crate::ui::Palette;
use rune::tok::type_;
use rune::{el, row, text, El, TextEdit};
use std::ops::Range;

/// Result slot for a finished mclo.gs upload: `(content_revision, result)`.
pub type UploadSlot = state::TaskSlot<(u64, Result<String, String>)>;

/// Toolbar log-level filter. `All` shows every line; the others keep lines
/// classified at that level plus unmarked context lines (stack traces,
/// continuation output) so filtering never hides the interesting surroundings.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum LevelFilter {
    #[default]
    All,
    Errors,
    Warnings,
    Infos,
}

impl LevelFilter {
    fn of_line(line: &str) -> Option<Self> {
        let lower = line.to_ascii_lowercase();
        if lower.contains("error") || lower.contains("fatal") {
            Some(Self::Errors)
        } else if lower.contains("warn") {
            Some(Self::Warnings)
        } else if lower.contains("info") || lower.contains("debug") {
            Some(Self::Infos)
        } else {
            None
        }
    }

    /// Whether `line` survives `level`: unmarked lines are always visible.
    fn accepts(level: Self, line: &str) -> bool {
        level == Self::All || Self::of_line(line).is_none_or(|l| l == level)
    }
}

#[derive(Clone)]
pub struct LogMatch {
    pub line: usize,
    pub bytes: Range<usize>,
}

#[derive(Default)]
pub struct Viewer {
    pub lines: Vec<String>,
    /// Exact file contents when the viewer shows a whole file; `None` for the
    /// live console, whose text is `lines.join("\n")`.
    pub exact_text: Option<String>,
    pub query: TextEdit,
    query_raw: String,
    pub needle: String,
    pub matches: Vec<LogMatch>,
    pub active: Option<usize>,
    pub status: String,
    pub url: Option<String>,
    pub uploading: bool,
    pub content_revision: u64,
    /// Content revision captured when the in-flight upload started.
    pub upload_rev: u64,
    pub upload_slot: Option<UploadSlot>,
    /// Line wrapping toggle (off = single-line rows, horizontal scroll).
    pub wrap: bool,
    /// Active level filter; `display` holds the visible line indices.
    pub level: LevelFilter,
    display: Vec<usize>,
}

impl Viewer {
    pub fn replace(&mut self, text: Option<String>) {
        self.content_revision += 1;
        self.url = None;
        self.lines = text
            .as_deref()
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect();
        self.exact_text = text;
        self.rebuild_display();
        self.rebuild_search();
    }

    /// Append raw log entries (each may itself contain `\n`s), as the console
    /// sink delivers them.
    pub fn extend(&mut self, entries: &[String]) {
        if entries.is_empty() {
            return;
        }
        self.content_revision += 1;
        let offset = self.lines.len();
        for entry in entries {
            self.lines.extend(entry.split('\n').map(str::to_owned));
        }
        let level = self.level;
        let mut added = Vec::new();
        for index in offset..self.lines.len() {
            if LevelFilter::accepts(level, &self.lines[index]) {
                added.push(index);
            }
        }
        self.display.extend(added);
        self.append_matches(offset);
        if self.active.is_none() && !self.matches.is_empty() {
            self.active = Some(0);
        }
    }

    pub fn text(&self) -> String {
        self.exact_text
            .clone()
            .unwrap_or_else(|| self.lines.join("\n"))
    }

    pub fn finish_upload(&mut self, rev: u64, result: Result<String, String>) {
        self.uploading = false;
        if self.content_revision != rev {
            return;
        }
        match result {
            Ok(url) => {
                self.status = "Log uploaded to mclo.gs.".into();
                self.url = Some(url);
            }
            Err(error) => self.status = format!("Upload failed: {error}"),
        }
    }

    /// Drain the upload slot, if any. Called from the owning page's `poll`.
    /// Returns true when a result was delivered (caller should redraw).
    pub fn drain_upload(&mut self) -> bool {
        let Some(slot) = self.upload_slot.clone() else {
            return false;
        };
        let result = state::slot_lock(&slot).take();
        if let Some((rev, result)) = result {
            self.finish_upload(rev, result);
            return true;
        }
        false
    }

    /// Cheap per-frame maintenance: pick up query edits and rebuild search.
    pub fn poll(&mut self) {
        if self.query.text != self.query_raw {
            self.set_query(self.query.text.clone());
        }
    }

    pub fn set_query(&mut self, query: String) {
        self.query_raw = query.clone();
        self.needle = query.to_ascii_lowercase();
        self.rebuild_search();
    }

    /// Switch the level filter and recompute rows, matches and active match.
    pub fn set_level(&mut self, level: LevelFilter) {
        if self.level == level {
            return;
        }
        self.level = level;
        self.rebuild_display();
        self.rebuild_search();
    }

    /// Number of rows the document should lay out (post level filter).
    pub fn visible_len(&self) -> usize {
        self.display.len()
    }

    /// The source line index behind display row `row`.
    pub fn row_line(&self, row: usize) -> Option<usize> {
        self.display.get(row).copied()
    }

    /// The display row showing source line `line`, for scroll reveals.
    pub fn row_of_line(&self, line: usize) -> Option<usize> {
        self.display.binary_search(&line).ok()
    }

    fn rebuild_display(&mut self) {
        let level = self.level;
        let display: Vec<usize> = (0..self.lines.len())
            .filter(|&index| LevelFilter::accepts(level, &self.lines[index]))
            .collect();
        self.display = display;
    }

    fn rebuild_search(&mut self) {
        self.matches.clear();
        self.append_matches(0);
        self.active = (!self.matches.is_empty()).then_some(0);
    }

    fn append_matches(&mut self, start: usize) {
        if self.needle.is_empty() {
            return;
        }
        for (index, line) in self.lines.iter().enumerate().skip(start) {
            if self.display.binary_search(&index).is_err() {
                continue;
            }
            for (start, matched) in line.to_ascii_lowercase().match_indices(&self.needle) {
                self.matches.push(LogMatch {
                    line: index,
                    bytes: start..start + matched.len(),
                });
            }
        }
    }

    /// Move the active match; returns the line index to reveal, if any.
    pub fn step(&mut self, previous: bool) -> Option<usize> {
        let count = self.matches.len();
        if count == 0 {
            return None;
        }
        self.active = Some(match (self.active, previous) {
            (None | Some(0), true) => count - 1,
            (None, false) => 0,
            (Some(index), true) => index - 1,
            (Some(index), false) => (index + 1) % count,
        });
        self.matches.get(self.active.unwrap_or(0)).map(|m| m.line)
    }

    pub fn match_count_label(&self) -> String {
        if self.needle.is_empty() {
            return String::new();
        }
        format!(
            "{} / {}",
            self.active.map_or(0, |index| index + 1),
            self.matches.len()
        )
    }
}

/// Build one log line for `virtual_rows`. `index` is a display row; the
/// viewer's level filter maps it back to a source line. Matched lines render
/// as highlighted segments when unwrapped; wrapped lines render plainly (see
/// module docs).
pub(crate) fn line_el(viewer: &Viewer, index: usize, p: &Palette) -> El {
    let Some(line_index) = viewer.row_line(index) else {
        return el();
    };
    let Some(line) = viewer.lines.get(line_index).cloned() else {
        return el();
    };
    let style_el = |text_el: El| {
        let mut e = text_el.font(type_::MONO_CAPTION).color(p.text);
        if viewer.wrap {
            e = e.w_full().wrap_anywhere();
        }
        e
    };
    let start = viewer.matches.partition_point(|m| m.line < line_index);
    let end = viewer.matches.partition_point(|m| m.line <= line_index);
    if viewer.wrap || start == end {
        return style_el(text(line));
    }
    let mut segments = row().gap(0.0);
    let mut cursor = 0usize;
    for m in start..end {
        let range = viewer.matches[m].bytes.clone();
        if range.start > cursor {
            segments = segments.child(style_el(text(line[cursor..range.start].to_owned())));
        }
        let is_active = viewer.active == Some(m);
        let (fg, bg) = if is_active {
            (p.window, p.warning)
        } else {
            (p.text, p.warning.alpha(0.3))
        };
        segments = segments.child(
            el().fill(bg).child(
                text(line[range.clone()].to_owned())
                    .font(type_::MONO_CAPTION)
                    .color(fg),
            ),
        );
        cursor = range.end;
    }
    if cursor < line.len() {
        segments = segments.child(style_el(text(line[cursor..].to_owned())));
    }
    segments
}

/// Pill-shaped toolbar button for actions that do not need the frame `Tx`.
pub(crate) fn button<S: 'static>(
    key: &'static str,
    label: impl Into<String>,
    p: &Palette,
    enabled: bool,
    on_press: impl Fn(&mut S) + 'static,
) -> El {
    let label = label.into();
    let mut b = rune::row()
        .key(key)
        .role("button")
        .label(label.clone())
        .h(28.0)
        .px(12.0)
        .center()
        .radius(999.0)
        .child(
            text(label)
                .font(type_::LABEL)
                .color(if enabled { p.text } else { p.muted_text }),
        );
    if enabled {
        b = b
            .fill(p.surface_elevated)
            .border(1.0, p.border)
            .hover_fill(p.hover)
            .hover_border(p.accent.alpha(0.45))
            .press_fill(p.press)
            .press_border(p.accent)
            .press_scale(0.96)
            .on_press(on_press);
    } else {
        b = b.fill(p.panel.alpha(0.5)).border(1.0, p.border.alpha(0.5));
    }
    b
}

/// `ui::button` variant whose handler also receives `Tx`, for clipboard writes
/// (`tx.copy`) and link opens (`tx.open_url`).
pub(crate) fn button_tx<S: 'static>(
    key: &'static str,
    label: impl Into<String>,
    p: &Palette,
    enabled: bool,
    on_press: impl Fn(&mut S, &mut rune::Tx) + 'static,
) -> El {
    let label = label.into();
    let mut b = rune::row()
        .key(key)
        .role("button")
        .label(label.clone())
        .h(28.0)
        .px(12.0)
        .center()
        .radius(999.0)
        .child(
            text(label)
                .font(type_::LABEL)
                .color(if enabled { p.text } else { p.muted_text }),
        );
    if enabled {
        b = b
            .fill(p.surface_elevated)
            .border(1.0, p.border)
            .hover_fill(p.hover)
            .hover_border(p.accent.alpha(0.45))
            .press_fill(p.press)
            .press_border(p.accent)
            .press_scale(0.96)
            .on_press_tx(on_press);
    } else {
        b = b.fill(p.panel.alpha(0.5)).border(1.0, p.border.alpha(0.5));
    }
    b
}

#[cfg(test)]
mod tests {
    use super::Viewer;

    #[test]
    fn replacing_or_clearing_a_log_discards_its_share_link() {
        let mut viewer = Viewer::default();
        for replacement in [None, Some("another log")] {
            viewer.replace(Some("shared log".into()));
            viewer.url = Some("https://mclo.gs/Test123".into());
            viewer.replace(replacement.map(str::to_owned));
            assert!(viewer.url.is_none());
        }
    }

    #[test]
    fn a_previous_logs_upload_cannot_restore_its_share_link() {
        let mut viewer = Viewer::default();
        viewer.replace(Some("shared log".into()));
        let previous_revision = viewer.content_revision;
        viewer.uploading = true;
        viewer.replace(Some("another log".into()));
        viewer.status = "Current log status".into();
        viewer.finish_upload(previous_revision, Ok("https://mclo.gs/Old123".into()));
        assert!(!viewer.uploading);
        assert!(viewer.url.is_none());
        assert_eq!(viewer.status, "Current log status");

        viewer.finish_upload(
            viewer.content_revision,
            Ok("https://mclo.gs/Current123".into()),
        );
        assert_eq!(viewer.url.as_deref(), Some("https://mclo.gs/Current123"));
    }

    #[test]
    fn search_keeps_utf8_ranges_and_wraps_in_both_directions() {
        let mut viewer = Viewer::default();
        let text = "🌲 First error\r\nNext: ERROR, error\n";
        viewer.replace(Some(text.into()));
        viewer.set_query("Error".into());
        assert_eq!(viewer.text(), text);
        assert_eq!(viewer.matches.len(), 3);
        let first = &viewer.matches[0];
        assert_eq!(&viewer.lines[first.line][first.bytes.clone()], "error");
        assert_eq!(viewer.active, Some(0));
        assert_eq!(viewer.step(true), Some(1));
        assert_eq!(viewer.step(false), Some(0));
        viewer.set_query("missing".into());
        assert_eq!(viewer.active, None);
    }
}
