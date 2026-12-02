//! Instance window page: per-instance settings overrides.
//!
//! Ports `legacy/instance_settings_page.rs`: six override groups (memory, Java
//! location, JVM arguments, game window, custom commands, environment
//! variables). Unchecked groups inherit the global launcher settings; checked
//! groups edit per-instance values stored in `instance.cfg`.
//!
//! The form logic (`SettingsForm`, `save_checked`) is a straight port of the
//! legacy code so the on-disk format and validation stay identical.

use crate::instance_window::InstanceWin;
use crate::state;
use crate::ui::Palette;
use prism_core::instance_settings::InstanceSettings;
use prism_core::launch::LaunchSettings;
use prism_core::{Instance, Paths};
use rune::tok::type_;
use rune::{col, edit_access, el, row, text, text_input, El, ScrollSpec, TextEdit};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const GROUP_FIELDS: [&[usize]; 6] = [&[0, 1], &[2], &[3], &[4, 5], &[6, 7, 8], &[]];

const GROUP_TITLES: [&str; 6] = [
    "Memory",
    "Java location",
    "Java arguments",
    "Game window",
    "Custom commands",
    "Environment variables",
];

const LABELS: [&str; 9] = [
    "Minimum memory (MB)",
    "Maximum memory (MB)",
    "Java executable",
    "JVM arguments",
    "Width (px)",
    "Height (px)",
    "Pre-launch",
    "Wrapper",
    "Post-exit",
];

#[derive(Default)]
pub struct State {
    /// Instance id the editor was loaded for; `None` forces a reload.
    loaded_for: Option<String>,
    root: PathBuf,
    baseline: Option<InstanceSettings>,
    loaded_java_path: String,
    overrides: [bool; 6],
    /// Last-known per-instance values, restored when a group is re-enabled.
    draft: Option<SettingsForm>,
    inputs: Vec<TextEdit>,
    env: Vec<(TextEdit, TextEdit)>,
    status: String,
    status_ok: bool,
    load_error: Option<String>,
}

// -- SettingsForm (ported from legacy) ---------------------------------------

#[derive(Clone)]
struct SettingsForm {
    overrides: [bool; 6],
    loaded_java_path: String,
    values: Vec<String>,
    env: Vec<(String, String)>,
}

impl SettingsForm {
    fn local(raw: &InstanceSettings, inherited: &Self) -> Self {
        let mut local = inherited.clone();
        let values = [
            raw.min_memory_mb.map(|n| n.to_string()),
            raw.max_memory_mb.map(|n| n.to_string()),
            raw.legacy_java_path
                .clone()
                .or_else(|| raw.java_path.clone()),
            raw.jvm_args.clone(),
            raw.window_width.map(|n| n.to_string()),
            raw.window_height.map(|n| n.to_string()),
            raw.pre_launch_command.clone(),
            raw.wrapper_command.clone(),
            raw.post_exit_command.clone(),
        ];
        for (index, value) in values.into_iter().enumerate() {
            if let Some(value) = value {
                local.values[index] = value;
            }
        }
        if let Some(env) = &raw.env {
            local.env = env.iter().map(|(key, value)| (key.clone(), value.clone())).collect();
        }
        local
    }

    fn toggle(&mut self, group: usize, enabled: bool, inherited: &Self, draft: &mut Self) {
        if self.overrides[group] {
            for &index in GROUP_FIELDS[group] {
                draft.values[index] = self.values[index].clone();
            }
            if group == 5 {
                draft.env = self.env.clone();
            }
        }
        let source = if enabled { &*draft } else { inherited };
        for &index in GROUP_FIELDS[group] {
            self.values[index] = source.values[index].clone();
        }
        if group == 5 {
            self.env = source.env.clone();
        }
        self.overrides[group] = enabled;
    }

    fn resolved(settings: &LaunchSettings, raw: &InstanceSettings) -> Self {
        Self {
            loaded_java_path: settings.java_path.to_string_lossy().into_owned(),
            overrides: [
                raw.override_memory
                    .unwrap_or(raw.min_memory_mb.is_some() || raw.max_memory_mb.is_some()),
                raw.override_java_location
                    .unwrap_or(raw.java_path.is_some() || raw.legacy_java_path.is_some()),
                raw.override_java_args.unwrap_or(raw.jvm_args.is_some()),
                raw.override_window
                    .unwrap_or(raw.window_width.is_some() || raw.window_height.is_some()),
                raw.override_commands.unwrap_or(
                    raw.pre_launch_command.is_some()
                        || raw.wrapper_command.is_some()
                        || raw.post_exit_command.is_some(),
                ),
                raw.override_env.unwrap_or(raw.env.is_some()),
            ],
            values: vec![
                settings.min_memory_mb.to_string(),
                settings.max_memory_mb.to_string(),
                settings.java_path.to_string_lossy().into_owned(),
                settings.raw_jvm_args.clone(),
                settings.window_width.to_string(),
                settings.window_height.to_string(),
                settings.pre_launch_command.clone(),
                settings.wrapper_command.clone(),
                settings.post_exit_command.clone(),
            ],
            env: settings.env.clone(),
        }
    }

    fn inherited(paths: &Paths) -> Self {
        let global = prism_core::settings::Settings::load(&paths.global_config());
        let java = global
            .get("JavaPath")
            .filter(|v| !v.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| {
                prism_core::java::find_java()
                    .unwrap_or_else(|| "java".into())
                    .to_string_lossy()
                    .into_owned()
            });
        Self {
            overrides: [false; 6],
            loaded_java_path: java.clone(),
            values: vec![
                global.get_int("MinMemAlloc", 512).max(128).to_string(),
                global.get_int("MaxMemAlloc", 4096).max(256).to_string(),
                java,
                global.get_or("JvmArgs", ""),
                global
                    .get_int("MinecraftWinWidth", 854)
                    .max(320)
                    .to_string(),
                global
                    .get_int("MinecraftWinHeight", 480)
                    .max(240)
                    .to_string(),
                global.get_or("PreLaunchCommand", ""),
                global.get_or("WrapperCommand", ""),
                global.get_or("PostExitCommand", ""),
            ],
            env: global
                .get("Env")
                .and_then(|v| serde_json::from_str::<BTreeMap<String, String>>(v).ok())
                .unwrap_or_default()
                .into_iter()
                .collect(),
        }
    }

    fn convert(&self, baseline: &InstanceSettings) -> Result<InstanceSettings, String> {
        let positive = |index: usize| -> Result<u32, String> {
            self.values[index]
                .trim()
                .parse::<u32>()
                .ok()
                .filter(|n| *n > 0)
                .ok_or_else(|| format!("{} must be a positive whole number.", LABELS[index]))
        };
        let mut raw = baseline.clone();
        raw.override_memory = Some(self.overrides[0]);
        raw.override_java_args = Some(self.overrides[2]);
        raw.override_window = Some(self.overrides[3]);
        raw.override_commands = Some(self.overrides[4]);
        raw.override_env = Some(self.overrides[5]);
        if self.overrides[0] {
            let (min, max) = (positive(0)?, positive(1)?);
            if min > max {
                return Err("Minimum memory must not exceed maximum memory.".into());
            }
            raw.min_memory_mb = Some(min);
            raw.max_memory_mb = Some(max);
        }
        let java_was_enabled = baseline.override_java_location.unwrap_or(
            baseline.java_path.is_some() || baseline.legacy_java_path.is_some(),
        );
        if self.overrides[1] != java_was_enabled {
            raw.override_java_location = Some(self.overrides[1]);
        }
        if self.overrides[1]
            && (!java_was_enabled || self.values[2].trim() != self.loaded_java_path.trim())
        {
            raw.override_java_location = Some(true);
            raw.java_path = Some(self.values[2].trim().into());
            raw.legacy_java_path = None;
            if !self.values[2].trim().is_empty() {
                raw.automatic_java = Some(false);
            }
        }
        if self.overrides[2] {
            prism_core::launch::split_args(&self.values[3])
                .map_err(|error| format!("Invalid JVM arguments: {error}"))?;
            raw.jvm_args = Some(self.values[3].trim().into());
        }
        if self.overrides[3] {
            raw.window_width = Some(positive(4)?);
            raw.window_height = Some(positive(5)?);
        }
        if self.overrides[4] {
            prism_core::launch::split_args(&self.values[7])
                .map_err(|error| format!("Invalid wrapper command: {error}"))?;
            raw.pre_launch_command = Some(self.values[6].clone());
            raw.wrapper_command = Some(self.values[7].clone());
            raw.post_exit_command = Some(self.values[8].clone());
        }
        if self.overrides[5] {
            let mut env = BTreeMap::new();
            for (key, value) in &self.env {
                let key = key.trim();
                let mut chars = key.chars();
                if !chars
                    .next()
                    .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
                    || !chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
                {
                    return Err("Environment names must start with a letter or underscore and contain only letters, digits or underscores.".into());
                }
                if value.contains('\0') {
                    return Err("Environment values cannot contain NUL characters.".into());
                }
                if env.insert(key.to_owned(), value.clone()).is_some() {
                    return Err(format!("Duplicate environment name: {key}"));
                }
            }
            raw.env = Some(env);
        }
        Ok(raw)
    }
}

fn save_checked(
    root: &Path,
    baseline: &InstanceSettings,
    updated: &InstanceSettings,
) -> Result<(), String> {
    if !root.join("instance.cfg").is_file() || Instance::load(root).is_none() {
        return Err("This instance was deleted. Settings were not saved.".into());
    }
    let current =
        InstanceSettings::load(root).map_err(|e| format!("Could not reload settings: {e}"))?;
    if &current != baseline {
        return Err("Settings changed in another window. Revert to reload before saving.".into());
    }
    updated.save(root).map_err(|e| format!("Save failed: {e}"))
}

// -- editor actions ----------------------------------------------------------

fn form(st: &State) -> SettingsForm {
    SettingsForm {
        overrides: st.overrides,
        loaded_java_path: st.loaded_java_path.clone(),
        values: st.inputs.iter().map(|e| e.text.clone()).collect(),
        env: st
            .env
            .iter()
            .map(|(key, value)| (key.text.clone(), value.text.clone()))
            .collect(),
    }
}

fn load(s: &mut InstanceWin) {
    let st = &mut s.settings;
    st.load_error = None;
    let (inst, paths) = {
        let shared = state::lock(&s.shared);
        match shared.instances.get(&s.instance_id) {
            Some(inst) => (inst.clone(), shared.paths.clone()),
            None => {
                st.loaded_for = Some(s.instance_id.clone());
                st.status = "This instance was deleted.".into();
                st.status_ok = false;
                return;
            }
        }
    };
    match InstanceSettings::load(&inst.root) {
        Ok(baseline) => {
            let resolved =
                SettingsForm::resolved(&LaunchSettings::for_instance(&inst, &paths), &baseline);
            let draft = SettingsForm::local(&baseline, &SettingsForm::inherited(&paths));
            st.root = inst.root.clone();
            st.loaded_java_path = resolved.loaded_java_path.clone();
            st.overrides = resolved.overrides;
            st.inputs = resolved
                .values
                .iter()
                .map(|v| TextEdit::new(v.clone()))
                .collect();
            st.env = resolved
                .env
                .into_iter()
                .map(|(key, value)| (TextEdit::new(key), TextEdit::new(value)))
                .collect();
            st.draft = Some(draft);
            st.baseline = Some(baseline);
            st.status.clear();
            st.status_ok = false;
            st.loaded_for = Some(s.instance_id.clone());
        }
        Err(e) => {
            st.loaded_for = Some(s.instance_id.clone());
            st.load_error = Some(format!("Load failed: {e}"));
        }
    }
}

pub fn poll(s: &mut InstanceWin) {
    if s.settings.loaded_for.as_deref() != Some(s.instance_id.as_str()) {
        load(s);
    }
}

fn toggle_group(s: &mut InstanceWin, group: usize, enabled: bool) {
    let paths = state::lock(&s.shared).paths.clone();
    let inherited = SettingsForm::inherited(&paths);
    let st = &mut s.settings;
    let Some(baseline) = st.baseline.clone() else {
        return;
    };
    let mut current = form(st);
    let mut draft = st
        .draft
        .take()
        .unwrap_or_else(|| SettingsForm::local(&baseline, &inherited));
    current.toggle(group, enabled, &inherited, &mut draft);
    st.draft = Some(draft);
    for &i in GROUP_FIELDS[group] {
        st.inputs[i].text = current.values[i].clone();
    }
    if group == 5 {
        st.env = current
            .env
            .into_iter()
            .map(|(key, value)| (TextEdit::new(key), TextEdit::new(value)))
            .collect();
    }
    st.overrides[group] = enabled;
    st.status.clear();
}

fn save(s: &mut InstanceWin) {
    let st = &mut s.settings;
    let Some(baseline) = st.baseline.clone() else {
        return;
    };
    let root = st.root.clone();
    let current = form(st);
    let result = current.convert(&baseline).and_then(|updated| {
        save_checked(&root, &baseline, &updated)?;
        Ok((updated, current.values[2].trim().to_owned()))
    });
    match result {
        Ok((updated, java_path)) => {
            st.baseline = Some(updated);
            st.loaded_java_path = java_path;
            st.status = "Settings saved.".into();
            st.status_ok = true;
        }
        Err(error) => {
            st.status = error;
            st.status_ok = false;
        }
    }
}

fn revert(s: &mut InstanceWin) {
    let exists = {
        let shared = state::lock(&s.shared);
        shared
            .instances
            .get(&s.instance_id)
            .map(|inst| inst.root.join("instance.cfg").is_file())
            .unwrap_or(false)
    };
    if exists {
        s.settings.loaded_for = None;
        load(s);
    } else {
        s.settings.status = "This instance was deleted.".into();
        s.settings.status_ok = false;
    }
}

// -- view --------------------------------------------------------------------

/// Small button matching `ui::button` but with a dynamic key.
fn button<S: 'static>(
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
        .h(28.0)
        .px(10.0)
        .center()
        .radius(6.0)
        .child(text(label).font(type_::LABEL).color(if enabled { p.text } else { p.muted_text }));
    if enabled {
        b = b.fill(p.panel)
            .border(1.0, p.border)
            .hover_fill(p.hover)
            .press_fill(p.press)
            .on_press(on_press);
    } else {
        b = b.fill(p.panel.alpha(0.5)).border(1.0, p.border.alpha(0.5));
    }
    b
}

fn override_toggle(group: usize, enabled: bool, p: &Palette) -> El {
    let accent = p.accent;
    let mut box_el = el()
        .size(16.0, 16.0)
        .radius(4.0)
        .border(1.0, if enabled { accent } else { p.border })
        .fill(if enabled { accent } else { rune::Color::TRANSPARENT })
        .center();
    if enabled {
        box_el = box_el.child(
            text("✓")
                .font(type_::MONO_CAPTION)
                .color(p.window),
        );
    }
    row()
        .key(format!("override-{group}"))
        .role("checkbox")
        .checked(enabled)
        .gap(6.0)
        .center_y()
        .on_press(move |s: &mut InstanceWin| toggle_group(s, group, !enabled))
        .child(box_el)
        .child(text("Override global settings").font(type_::LABEL).color(p.text))
}

fn field_input(
    edit: &TextEdit,
    index: usize,
    enabled: bool,
    p: &Palette,
) -> El {
    text_input(edit, type_::BODY)
        .key(format!("settings-input-{index}"))
        .single_line()
        .w_full()
        .h(30.0)
        .px(6.0)
        .fill(p.base)
        .border(1.0, p.border)
        .radius(6.0)
        .color(if enabled { p.text } else { p.muted_text })
        .disabled(!enabled)
        .placeholder(LABELS[index], p.muted_text)
        .on_edit(edit_access(move |s: &mut InstanceWin| {
            &mut s.settings.inputs[index]
        }))
}

fn env_input(edit: &TextEdit, index: usize, key_side: bool, enabled: bool, p: &Palette) -> El {
    text_input(edit, type_::BODY)
        .key(format!("env-{}-{index}", if key_side { "key" } else { "value" }))
        .single_line()
        .w_full()
        .h(30.0)
        .px(6.0)
        .fill(p.base)
        .border(1.0, p.border)
        .radius(6.0)
        .color(if enabled { p.text } else { p.muted_text })
        .disabled(!enabled)
        .placeholder(if key_side { "VARIABLE_NAME" } else { "Value" }, p.muted_text)
        .on_edit(edit_access(move |s: &mut InstanceWin| {
            if key_side {
                &mut s.settings.env[index].0
            } else {
                &mut s.settings.env[index].1
            }
        }))
}

pub fn view(s: &InstanceWin, p: &Palette) -> El {
    let st = &s.settings;

    let page = col()
        .key("settings-page")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .fill(p.window)
        .child(
            col()
                .key("settings-header")
                .w_full()
                .px(16.0)
                .py(12.0)
                .gap(2.0)
                .border_sides([0.0, 0.0, 1.0, 0.0], p.border)
                .child(
                    text("Instance settings")
                        .font(type_::TITLE)
                        .color(p.text),
                )
                .child(
                    text("Unchecked sections inherit launcher defaults. Changes apply to the next launch.")
                        .font(type_::MONO_CAPTION)
                        .color(p.muted_text),
                ),
        );

    if let Some(error) = &st.load_error {
        return page.child(
            col()
                .key("settings-load-error")
                .grow(1.0)
                .min_h(0.0)
                .center()
                .gap(8.0)
                .child(text(error.clone()).font(type_::BODY).color(p.danger))
                .child(button(
                    "settings-retry".to_string(),
                    "Retry",
                    p,
                    true,
                    |s: &mut InstanceWin| {
                        s.settings.loaded_for = None;
                    },
                )),
        );
    }
    if st.baseline.is_none() || st.inputs.len() != LABELS.len() {
        return page.child(
            col()
                .key("settings-loading")
                .grow(1.0)
                .min_h(0.0)
                .center()
                .child(text("Loading…").font(type_::BODY).color(p.muted_text)),
        );
    }

    let mut list = col().key("settings-list").gap(12.0).padding(16.0);
    for group in 0..GROUP_TITLES.len() {
        let enabled = st.overrides[group];
        let mut section = col()
            .key(format!("settings-group-{group}"))
            .gap(8.0)
            .padding(12.0)
            .fill(p.panel)
            .radius(8.0)
            .border(1.0, p.hover);
        section = section.child(
            row()
                .key(format!("settings-group-head-{group}"))
                .w_full()
                .items_center()
                .justify_between()
                .child(
                    text(GROUP_TITLES[group])
                        .font(type_::SECTION)
                        .color(p.text),
                )
                .child(override_toggle(group, enabled, p)),
        );
        for &i in GROUP_FIELDS[group] {
            section = section.child(
                row()
                    .key(format!("settings-field-{i}"))
                    .w_full()
                    .items_center()
                    .gap(12.0)
                    .child(
                        text(LABELS[i])
                            .key(format!("settings-label-{i}"))
                            .w(200.0)
                            .shrink()
                            .font(type_::LABEL)
                            .color(p.secondary_text),
                    )
                    .child(field_input(&st.inputs[i], i, enabled, p)),
            );
        }
        if group == 4 {
            section = section.child(
                text("Use $INST_NAME, $INST_ID, $INST_DIR, $INST_MC_DIR, $INST_JAVA and $INST_JAVA_ARGS in shell commands.")
                    .font(type_::MONO_CAPTION)
                    .color(p.muted_text),
            );
        }
        if group == 5 {
            section = section.child(
                row()
                    .key("env-header")
                    .w_full()
                    .gap(8.0)
                    .child(text("Variable").w(240.0).shrink().font(type_::LABEL).color(p.muted_text))
                    .child(text("Value").grow(1.0).min_w(0.0).font(type_::LABEL).color(p.muted_text)),
            );
            for index in 0..st.env.len() {
                let remove_index = index;
                section = section.child(
                    row()
                        .key(format!("env-row-{index}"))
                        .w_full()
                        .items_center()
                        .gap(8.0)
                        .child(el().w(240.0).shrink().child(env_input(&st.env[index].0, index, true, enabled, p)))
                        .child(el().grow(1.0).min_w(0.0).child(env_input(&st.env[index].1, index, false, enabled, p)))
                        .child(button(
                            format!("remove-env-{index}"),
                            "Remove",
                            p,
                            enabled,
                            move |s: &mut InstanceWin| {
                                let st = &mut s.settings;
                                if remove_index < st.env.len() {
                                    st.env.remove(remove_index);
                                }
                                st.status.clear();
                            },
                        )),
                );
            }
            if st.env.is_empty() {
                section = section.child(
                    text("No environment variables.")
                        .font(type_::MONO_CAPTION)
                        .color(p.muted_text),
                );
            }
            section = section.child(
                col().child(button(
                    "add-env".to_string(),
                    "+ Add variable",
                    p,
                    enabled,
                    |s: &mut InstanceWin| {
                        let st = &mut s.settings;
                        st.env.push((TextEdit::default(), TextEdit::default()));
                        st.status.clear();
                    },
                )),
            );
        }
        list = list.child(section);
    }

    let status_color = if st.status_ok { p.success } else { p.danger };
    page.child(
        list.scroll(ScrollSpec::default())
            .grow(1.0)
            .min_h(0.0)
            .w_full(),
    )
    .child(
        row()
            .key("settings-footer")
            .w_full()
            .px(16.0)
            .py(12.0)
            .gap(8.0)
            .items_center()
            .border_sides([1.0, 0.0, 0.0, 0.0], p.border)
            .child(button(
                "save-instance-settings".to_string(),
                "Save settings",
                p,
                true,
                |s: &mut InstanceWin| {
                    let exists = {
                        let shared = state::lock(&s.shared);
                        shared.instances.get(&s.instance_id).is_some()
                    };
                    if exists {
                        save(s);
                    } else {
                        s.settings.status =
                            "This instance was deleted. Settings were not saved.".into();
                        s.settings.status_ok = false;
                    }
                },
            ))
            .child(button(
                "revert-instance-settings".to_string(),
                "Revert",
                p,
                true,
                |s: &mut InstanceWin| revert(s),
            ))
            .child(
                text(st.status.clone())
                    .key("settings-status")
                    .grow(1.0)
                    .min_w(0.0)
                    .font(type_::LABEL)
                    .color(status_color)
                    .truncate(),
            ),
    )
}
