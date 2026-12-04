//! External Tools window: external editors and PID-attached profilers.
//!
//! This is intentionally a self-contained dynamic window. It follows the same
//! `SharedHandle` + `AppSpec` + `open_window` pattern as `settings_window.rs`.

use crate::i18n::Locale;
use crate::state::{self, SharedHandle};
use crate::ui::{self, Palette};
use prism_core::settings::Settings;
use prism_core::tools::Tool;
use rune::tok::type_;
use rune::{
    col, row, text, text_input, AppSpec, Cx, El, FileDialogOptions, FileDialogResult, ScrollSpec,
    TextEdit, Tx, Waker,
};
use std::path::Path;

pub struct ExternalToolsWin {
    pub shared: SharedHandle,
    fields: Vec<TextEdit>,
    saved_paths: Vec<String>,
    results: Vec<String>,
    status: String,
    locale: Locale,
    last_revision: u64,
}

impl ExternalToolsWin {
    pub fn new(shared: SharedHandle) -> ExternalToolsWin {
        let (settings, locale) = {
            let shared_state = state::lock(&shared);
            (
                Settings::load(&shared_state.paths.global_config()),
                shared_state.locale,
            )
        };
        let fields: Vec<TextEdit> = Tool::ALL
            .into_iter()
            .map(|tool| TextEdit::new(tool.path(&settings).to_string_lossy().into_owned()))
            .collect();
        let saved_paths = fields.iter().map(|field| field.text.clone()).collect();
        ExternalToolsWin {
            shared,
            fields,
            saved_paths,
            results: vec![String::new(); Tool::ALL.len()],
            status: String::new(),
            locale,
            last_revision: 0,
        }
    }

    fn setup(s: &mut ExternalToolsWin, waker: Waker) {
        state::lock(&s.shared).register_waker(waker);
    }

    fn poll(s: &mut ExternalToolsWin, _clock: f64, _tx: &mut Tx) -> bool {
        let (revision, locale) = {
            let shared = state::lock(&s.shared);
            (shared.revision, shared.locale)
        };
        let revision_changed = revision != s.last_revision;
        s.last_revision = revision;
        if locale != s.locale {
            s.locale = locale;
            s.results.iter_mut().for_each(String::clear);
            s.status.clear();
            return true;
        }
        revision_changed
    }
}

pub fn open(shared: &SharedHandle) {
    let shared2 = shared.clone();
    let spec = AppSpec {
        setup: Some(ExternalToolsWin::setup),
        poll: Some(ExternalToolsWin::poll),
        ..AppSpec::new("External Tools", (640.0, 480.0), || unreachable!(), view)
    };
    let app = rune::App::new(spec).init(move || ExternalToolsWin::new(shared2));
    rune::open_window(rune::WindowSpec::from_app("external-tools", app));
}

fn apply(s: &mut ExternalToolsWin) {
    let (config_path, locale) = {
        let shared = state::lock(&s.shared);
        (shared.paths.global_config(), shared.locale)
    };
    let mut settings = Settings::load(&config_path);
    let mut saved_paths = Vec::with_capacity(Tool::ALL.len());
    for (tool, field) in Tool::ALL.into_iter().zip(&s.fields) {
        let path = field.text.trim().to_owned();
        settings.set(tool.key(), path.clone());
        saved_paths.push(path);
    }
    s.status = match settings.save(&config_path) {
        Ok(()) => {
            s.saved_paths = saved_paths;
            locale.text("Settings saved.").into()
        }
        Err(error) => locale.format("Save failed: {0}", &[&error.to_string()]),
    };
}

fn browse_answer(s: &mut ExternalToolsWin, index: usize, result: FileDialogResult) {
    match result {
        Ok(Some(path)) => match Tool::ALL[index].check(&path) {
            Ok(()) => {
                s.fields[index].replace_text(path.to_string_lossy().into_owned());
                let locale = state::lock(&s.shared).locale;
                s.results[index] =
                    locale.format("{0} is ready to use.", &[Tool::ALL[index].name()]);
            }
            Err(error) => {
                s.results[index] = error.into();
            }
        },
        Ok(None) => {}
        Err(error) => {
            s.results[index] = error.to_string();
        }
    }
}

fn browse_tool(tx: &mut Tx, index: usize, tool: Tool, title: String) {
    let options = FileDialogOptions {
        title,
        ..Default::default()
    };
    if tool == Tool::JVisualVM {
        tx.open_file(options, move |s: &mut ExternalToolsWin, result, _| {
            browse_answer(s, index, result);
        });
    } else {
        tx.open_folder(options, move |s: &mut ExternalToolsWin, result, _| {
            browse_answer(s, index, result);
        });
    }
}

pub fn view(s: &ExternalToolsWin, cx: &mut Cx<ExternalToolsWin>) -> El {
    let p = {
        let paths = state::lock(&s.shared).paths.clone();
        ui::palette(ui::system_dark(&paths, cx.system_dark()), &paths)
    };
    let locale = state::lock(&s.shared).locale;

    let mut tools = col().key("external-tools-list").gap(10.0).w_full();
    for (index, tool) in Tool::ALL.into_iter().enumerate() {
        let result = s.results[index].clone();
        let result_color = if result.starts_with(tool.name()) {
            p.success
        } else {
            p.danger
        };
        let title = locale.format("Select {0}", &[tool.name()]);
        let input = text_input(&s.fields[index], type_::BODY)
            .key(format!("tool-path-{index}"))
            .label(tool.name())
            .placeholder(locale.text("Not configured"), p.muted_text)
            .single_line()
            .w_full()
            .h(30.0)
            .px(6.0)
            .border(1.0, p.border)
            .radius(2.0)
            .on_edit(move |s: &mut ExternalToolsWin| &mut s.fields[index]);

        let mut row_buttons = row()
            .key(format!("tool-actions-{index}"))
            .gap(8.0)
            .center_y()
            .child(action_button_tx(
                format!("browse-tool-{index}"),
                locale.text("Browse…"),
                &p,
                true,
                move |_s: &mut ExternalToolsWin, tx: &mut Tx| {
                    browse_tool(tx, index, tool, title.clone());
                },
            ))
            .child(action_button(
                format!("check-tool-{index}"),
                locale.text("Check"),
                &p,
                true,
                move |s: &mut ExternalToolsWin| {
                    s.results[index] = match tool.check(Path::new(s.fields[index].text.trim())) {
                        Ok(()) => {
                            let locale = state::lock(&s.shared).locale;
                            locale.format("{0} is ready to use.", &[tool.name()])
                        }
                        Err(error) => error.into(),
                    };
                },
            ));
        if !result.is_empty() {
            row_buttons = row_buttons.child(
                text(result)
                    .font(type_::LABEL)
                    .color(result_color)
                    .truncate(),
            );
        }

        tools = tools.child(
            col()
                .key(format!("tool-{index}"))
                .w_full()
                .padding(10.0)
                .gap(7.0)
                .fill(p.panel)
                .border(1.0, p.border)
                .radius(3.0)
                .child(text(tool.name()).font(type_::SECTION).color(p.text))
                .child(input)
                .child(row_buttons),
        );
    }

    let _dirty = s
        .fields
        .iter()
        .zip(&s.saved_paths)
        .any(|(field, saved)| field.text.trim() != saved.trim());
    let status_color = if s.status.starts_with(locale.text("Settings saved.")) {
        p.success
    } else {
        p.danger
    };
    let mut footer = row()
        .key("external-tools-footer")
        .w_full()
        .gap(8.0)
        .center_y()
        .justify_end();
    if !s.status.is_empty() {
        footer = footer.child(
            text(s.status.clone())
                .font(type_::LABEL)
                .color(status_color)
                .grow(1.0)
                .truncate(),
        );
    } else {
        footer = footer.child(rune::spacer());
    }

    col()
        .key("external-tools-window")
        .w_full()
        .h_full()
        .fill(p.window)
        .padding(14.0)
        .gap(10.0)
        .child(
            text(locale.text("External Tools"))
                .font(type_::TITLE)
                .color(p.text),
        )
        .child(
            text(locale.text(
                "External Tools · Apply to save paths. Profilers attach after Minecraft starts.",
            ))
            .font(type_::LABEL)
            .color(p.accent)
            .wrap(),
        )
        .child(
            tools
                .scroll(ScrollSpec::default())
                .grow(1.0)
                .min_h(0.0)
                .w_full(),
        )
        .child(footer.child(ui::button(
            "apply-external-tools",
            locale.text("Apply"),
            &p,
            true,
            apply,
        )))
}

fn action_button(
    key: String,
    label: &'static str,
    p: &Palette,
    enabled: bool,
    on_press: impl Fn(&mut ExternalToolsWin) + 'static,
) -> El {
    let mut button = row()
        .key(key)
        .role("button")
        .label(label)
        .h(28.0)
        .px(10.0)
        .center()
        .radius(2.0)
        .child(
            text(label)
                .font(type_::LABEL)
                .color(if enabled { p.text } else { p.muted_text }),
        );
    if enabled {
        button = button
            .fill(p.base)
            .border(1.0, p.border)
            .hover_fill(p.hover)
            .press_fill(p.press)
            .on_press(on_press);
    } else {
        button = button
            .fill(p.base.alpha(0.5))
            .border(1.0, p.border.alpha(0.5));
    }
    button
}

fn action_button_tx(
    key: String,
    label: &'static str,
    p: &Palette,
    enabled: bool,
    on_press: impl Fn(&mut ExternalToolsWin, &mut Tx) + 'static,
) -> El {
    let mut button = row()
        .key(key)
        .role("button")
        .label(label)
        .h(28.0)
        .px(10.0)
        .center()
        .radius(2.0)
        .child(
            text(label)
                .font(type_::LABEL)
                .color(if enabled { p.text } else { p.muted_text }),
        );
    if enabled {
        button = button
            .fill(p.base)
            .border(1.0, p.border)
            .hover_fill(p.hover)
            .press_fill(p.press)
            .on_press_tx(on_press);
    } else {
        button = button
            .fill(p.base.alpha(0.5))
            .border(1.0, p.border.alpha(0.5));
    }
    button
}

// INTEGRATION NOTES for the integrator (this module is deliberately not
// registered here because this task does not own main.rs):
//
// 1. In `crates/prism-ui/src/main.rs`, add exactly:
//      mod external_tools;
//
// 2. Open the window from the Settings UI with:
//      crate::external_tools::open(&s.shared);
//    In the current `settings_window.rs` that means adding an "External Tools"
//    button/row whose handler is:
//      |s: &mut SettingsWin| crate::external_tools::open(&s.shared)
//
// 3. If the main window also exposes a tools action, its call site is the same:
//      crate::external_tools::open(&s.shared);
//
// 4. Browse needs Rune's file-dialog capability. The integrator must enable
//    `native-file-dialog` on the workspace `rune` dependency (for example
//    `rune = { workspace = true, features = ["native-file-dialog"] }` in
//    `crates/prism-ui/Cargo.toml`). The path fields and Check/Apply buttons work
//    without it, but Browse answers with Rune's unsupported-dialog error.
//
// The window key is already the required unique key `"external-tools"`; no
// other registration or setup is needed.
