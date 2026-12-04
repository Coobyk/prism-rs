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
use crate::ui::{self, Palette};
use prism_core::instance_settings::InstanceSettings;
use prism_core::java::JavaInstall;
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
    ignore_java_compatibility: bool,
    java_installs: Vec<JavaInstall>,
    java_task: Option<state::TaskSlot<Vec<JavaInstall>>>,
    java_detection_started: bool,
    quick_join: bool,
    /// false = join a server, true = start into a singleplayer world.
    quick_world: bool,
    quick_server: TextEdit,
    quick_world_name: TextEdit,
    use_instance_account: bool,
    instance_account_id: String,
    status: String,
    status_ok: bool,
    load_error: Option<String>,
    /// 0 shows every section; other values select one category tab.
    selected_section: usize,
}

// -- SettingsForm (ported from legacy) ---------------------------------------

#[derive(Clone)]
struct SettingsForm {
    overrides: [bool; 6],
    loaded_java_path: String,
    ignore_java_compatibility: bool,
    values: Vec<String>,
    env: Vec<(String, String)>,
    quick_join: bool,
    quick_world: bool,
    quick_server: String,
    quick_world_name: String,
    use_instance_account: bool,
    instance_account_id: String,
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
        // A Java path recorded by automatic installation is metadata, not a
        // manual pin. Keep automatic selection automatic when a preserved
        // override is re-enabled instead of turning the stale path explicit.
        if raw.automatic_java == Some(true) {
            local.values[2].clear();
        }
        if let Some(env) = &raw.env {
            local.env = env
                .iter()
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect();
        }
        if let Some(ignore) = raw.ignore_java_compatibility {
            local.ignore_java_compatibility = ignore;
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
            if group == 1 {
                draft.ignore_java_compatibility = self.ignore_java_compatibility;
            }
        }
        let source = if enabled { &*draft } else { inherited };
        for &index in GROUP_FIELDS[group] {
            self.values[index] = source.values[index].clone();
        }
        if group == 5 {
            self.env = source.env.clone();
        }
        if group == 1 {
            self.ignore_java_compatibility = source.ignore_java_compatibility;
        }
        self.overrides[group] = enabled;
    }

    fn resolved(settings: &LaunchSettings, raw: &InstanceSettings) -> Self {
        Self {
            loaded_java_path: settings.java_path.to_string_lossy().into_owned(),
            ignore_java_compatibility: settings.ignore_java_compatibility,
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
            quick_join: raw.join_server_on_launch.unwrap_or(false),
            quick_world: raw
                .join_world_on_launch
                .as_deref()
                .is_some_and(|world| !world.trim().is_empty())
                && raw
                    .join_server_on_launch_address
                    .as_deref()
                    .is_none_or(|address| address.trim().is_empty()),
            quick_server: raw
                .join_server_on_launch_address
                .clone()
                .unwrap_or_default(),
            quick_world_name: raw.join_world_on_launch.clone().unwrap_or_default(),
            use_instance_account: raw.use_account_for_instance.unwrap_or(false),
            instance_account_id: raw.instance_account_id.clone().unwrap_or_default(),
        }
    }

    fn inherited(paths: &Paths) -> Self {
        let global = prism_core::settings::Settings::load(&paths.global_config());
        // JavaPath is a raw setting here: empty means automatic selection.
        // Displaying the auto-resolved executable would make it impossible to
        // distinguish "auto" from a manually pinned path in the editor.
        let java = global.get("JavaPath").unwrap_or_default().to_owned();
        Self {
            overrides: [false; 6],
            loaded_java_path: java.clone(),
            ignore_java_compatibility: global.get_bool("IgnoreJavaCompatibility", false),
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
            quick_join: false,
            quick_world: false,
            quick_server: String::new(),
            quick_world_name: String::new(),
            use_instance_account: false,
            instance_account_id: String::new(),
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
        let java_was_enabled = baseline
            .override_java_location
            .unwrap_or(baseline.java_path.is_some() || baseline.legacy_java_path.is_some());
        if self.overrides[1] != java_was_enabled {
            raw.override_java_location = Some(self.overrides[1]);
        }
        if self.overrides[1]
            && (!java_was_enabled || self.values[2].trim() != self.loaded_java_path.trim())
        {
            raw.override_java_location = Some(true);
            let java_path = self.values[2].trim();
            raw.java_path = (!java_path.is_empty()).then(|| java_path.to_owned());
            raw.legacy_java_path = None;
            // An empty per-instance Java path means automatic selection; a
            // manually entered or detected binary is explicit.
            raw.automatic_java = Some(java_path.is_empty());
        }
        // IgnoreJavaCompatibility is grouped with the Java location upstream.
        // Unlike the legacy key-preserving values, this one must be removed
        // while inheritance is enabled because launch.rs reads it directly.
        raw.ignore_java_compatibility = self.overrides[1].then_some(self.ignore_java_compatibility);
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

        raw.join_server_on_launch = Some(self.quick_join);
        if self.quick_join {
            if self.quick_world {
                let world = self.quick_world_name.trim();
                prism_core::launch_options::validate_world_name(world)?;
                raw.join_world_on_launch = Some(world.to_owned());
                raw.join_server_on_launch_address = None;
            } else {
                let address = self.quick_server.trim();
                if address.is_empty() {
                    return Err("Enter a server address to join on launch.".into());
                }
                prism_core::launch::QuickPlayTarget::parse_server(address)?;
                raw.join_server_on_launch_address = Some(address.to_owned());
                raw.join_world_on_launch = None;
            }
        } else {
            raw.join_server_on_launch_address = None;
            raw.join_world_on_launch = None;
        }

        raw.use_account_for_instance = Some(self.use_instance_account);
        raw.instance_account_id = (self.use_instance_account
            && !self.instance_account_id.trim().is_empty())
        .then(|| self.instance_account_id.trim().to_owned());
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
        ignore_java_compatibility: st.ignore_java_compatibility,
        quick_join: st.quick_join,
        quick_world: st.quick_world,
        quick_server: st.quick_server.text.clone(),
        quick_world_name: st.quick_world_name.text.clone(),
        use_instance_account: st.use_instance_account,
        instance_account_id: st.instance_account_id.clone(),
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
            let inherited = SettingsForm::inherited(&paths);
            let mut resolved =
                SettingsForm::resolved(&LaunchSettings::for_instance(&inst, &paths), &baseline);
            if resolved.overrides[1] {
                let configured = baseline
                    .legacy_java_path
                    .clone()
                    .or_else(|| baseline.java_path.clone())
                    .unwrap_or_default();
                if baseline.automatic_java == Some(true) || configured.trim().is_empty() {
                    resolved.values[2].clear();
                } else {
                    resolved.values[2] = configured;
                }
            } else {
                resolved.values[2] = inherited.values[2].clone();
            }
            resolved.loaded_java_path = resolved.values[2].clone();
            let draft = SettingsForm::local(&baseline, &inherited);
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
            st.ignore_java_compatibility = resolved.ignore_java_compatibility;
            st.quick_join = resolved.quick_join;
            st.quick_world = resolved.quick_world;
            st.quick_server = TextEdit::new(resolved.quick_server.clone());
            st.quick_world_name = TextEdit::new(resolved.quick_world_name.clone());
            st.use_instance_account = resolved.use_instance_account;
            st.instance_account_id = resolved.instance_account_id.clone();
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

fn start_java_detection(s: &mut InstanceWin) {
    if s.settings.java_task.is_some() {
        return;
    }
    let (runtime, java_dir, handle) = {
        let shared = state::lock(&s.shared);
        (
            shared.runtime.clone(),
            shared.paths.java_dir(),
            s.shared.clone(),
        )
    };
    let slot = state::task_slot::<Vec<JavaInstall>>();
    s.settings.java_task = Some(slot.clone());
    runtime.handle().spawn_blocking(move || {
        let installs = prism_core::java::detect_installs(&[java_dir]);
        *state::slot_lock(&slot) = Some(installs);
        state::wake(&handle);
    });
}

pub fn poll(s: &mut InstanceWin) {
    if !s.settings.java_detection_started {
        s.settings.java_detection_started = true;
        start_java_detection(s);
    }
    if let Some(slot) = s.settings.java_task.clone() {
        let installs = { state::slot_lock(&slot).take() };
        if let Some(installs) = installs {
            s.settings.java_installs = installs;
            s.settings.java_task = None;
        }
    }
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
    if group == 1 {
        st.ignore_java_compatibility = current.ignore_java_compatibility;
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
        .radius(999.0)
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

fn override_toggle(group: usize, enabled: bool, p: &Palette) -> El {
    let accent = p.accent;
    let mut box_el = el()
        .size(16.0, 16.0)
        .radius(4.0)
        .border(1.0, if enabled { accent } else { p.border })
        .fill(if enabled {
            accent
        } else {
            rune::Color::TRANSPARENT
        })
        .center();
    if enabled {
        box_el = box_el.child(rune::icon(&crate::icons::CHECK, 11.0).color(p.window));
    }
    row()
        .key(format!("override-{group}"))
        .role("checkbox")
        .checked(enabled)
        .gap(6.0)
        .center_y()
        .on_press(move |s: &mut InstanceWin| toggle_group(s, group, !enabled))
        .child(box_el)
        .child(
            text("Override global settings")
                .font(type_::LABEL)
                .color(p.text),
        )
}

fn field_input(edit: &TextEdit, index: usize, enabled: bool, p: &Palette) -> El {
    text_input(edit, type_::BODY)
        .key(format!("settings-input-{index}"))
        .single_line()
        .w_full()
        .h(30.0)
        .px(10.0)
        .fill(p.base)
        .border(1.0, p.border)
        .radius(9.0)
        .color(if enabled { p.text } else { p.muted_text })
        .disabled(!enabled)
        .placeholder(LABELS[index], p.muted_text)
        .on_edit(edit_access(move |s: &mut InstanceWin| {
            &mut s.settings.inputs[index]
        }))
}

fn env_input(edit: &TextEdit, index: usize, key_side: bool, enabled: bool, p: &Palette) -> El {
    text_input(edit, type_::BODY)
        .key(format!(
            "env-{}-{index}",
            if key_side { "key" } else { "value" }
        ))
        .single_line()
        .w_full()
        .h(30.0)
        .px(10.0)
        .fill(p.base)
        .border(1.0, p.border)
        .radius(9.0)
        .color(if enabled { p.text } else { p.muted_text })
        .disabled(!enabled)
        .placeholder(
            if key_side { "VARIABLE_NAME" } else { "Value" },
            p.muted_text,
        )
        .on_edit(edit_access(move |s: &mut InstanceWin| {
            if key_side {
                &mut s.settings.env[index].0
            } else {
                &mut s.settings.env[index].1
            }
        }))
}

fn checkbox_row(
    key: impl Into<String>,
    label: impl Into<String>,
    checked: bool,
    enabled: bool,
    p: &Palette,
    on_press: impl Fn(&mut InstanceWin) + 'static,
) -> El {
    let label = label.into();
    let mut mark = el()
        .size(16.0, 16.0)
        .radius(4.0)
        .border(1.0, if checked { p.accent } else { p.border })
        .center();
    if checked {
        mark = mark
            .fill(p.accent)
            .child(rune::icon(&crate::icons::CHECK, 11.0).color(p.window));
    }
    let mut row_el = row()
        .key(key.into())
        .role("checkbox")
        .label(label.clone())
        .checked(checked)
        .w_full()
        .h(24.0)
        .gap(8.0)
        .center_y()
        .radius(4.0)
        .child(mark)
        .child(
            text(label)
                .font(type_::BODY)
                .color(if enabled { p.text } else { p.muted_text }),
        );
    if enabled {
        row_el = row_el
            .hover_fill(p.hover)
            .press_fill(p.press)
            .on_press(on_press);
    }
    row_el
}

fn radio_row(
    key: impl Into<String>,
    label: impl Into<String>,
    checked: bool,
    enabled: bool,
    p: &Palette,
    on_press: impl Fn(&mut InstanceWin) + 'static,
) -> El {
    let label = label.into();
    let mut control = el()
        .size(16.0, 16.0)
        .radius(8.0)
        .border(1.0, if checked { p.accent } else { p.border })
        .center();
    if checked {
        control = control.child(el().size(7.0, 7.0).radius(4.0).fill(p.accent));
    }
    let mut row_el = row()
        .key(key.into())
        .role("radio")
        .label(label.clone())
        .checked(checked)
        .w_full()
        .min_h(24.0)
        .py(2.0)
        .gap(8.0)
        .center_y()
        .radius(4.0)
        .child(control)
        .child(
            text(label)
                .font(type_::BODY)
                .color(if enabled { p.text } else { p.muted_text })
                .truncate()
                .grow(1.0)
                .min_w(0.0),
        );
    if enabled {
        row_el = row_el
            .hover_fill(p.hover)
            .press_fill(p.press)
            .on_press(on_press);
    }
    row_el
}

fn single_input(
    edit: &TextEdit,
    key: &'static str,
    placeholder: &'static str,
    enabled: bool,
    p: &Palette,
    access: impl for<'a> Fn(&'a mut InstanceWin) -> &'a mut TextEdit + 'static,
) -> El {
    text_input(edit, type_::BODY)
        .key(key)
        .single_line()
        .w_full()
        .h(30.0)
        .px(10.0)
        .fill(p.base)
        .border(1.0, p.border)
        .radius(9.0)
        .color(if enabled { p.text } else { p.muted_text })
        .disabled(!enabled)
        .placeholder(placeholder, p.muted_text)
        .on_edit(edit_access(access))
}

fn section_card(key: &str, title: &str, p: &Palette) -> El {
    ui::elevated_card(key.to_owned(), p)
        .w_full()
        .radius(12.0)
        .padding(14.0)
        .gap(10.0)
        .child(text(title.to_owned()).font(type_::SECTION).color(p.text))
}

pub fn view(s: &InstanceWin, p: &Palette) -> El {
    let st = &s.settings;
    let (accounts, worlds) = {
        let shared = state::lock(&s.shared);
        (
            shared.accounts.clone(),
            shared
                .instances
                .get(&s.instance_id)
                .map(|inst| inst.worlds())
                .unwrap_or_default(),
        )
    };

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

    let selected_section = st.selected_section;
    let tabs: [(&'static rune::Icon, &str); 9] = [
        (&crate::icons::SLIDERS, "All"),
        (&crate::icons::HARD_DRIVE, "Memory"),
        (&crate::icons::COMPASS, "Java"),
        (&crate::icons::TERMINAL, "JVM Args"),
        (&crate::icons::LAYOUT_GRID, "Window"),
        (&crate::icons::WAND, "Commands"),
        (&crate::icons::LIST, "Environment"),
        (&crate::icons::ROCKET, "Quick Play"),
        (&crate::icons::USER, "Account"),
    ];
    let mut nav = row()
        .key("settings-category-nav")
        .w_full()
        .px(16.0)
        .py(8.0)
        .gap(6.0)
        .center_y()
        .flex_wrap()
        .fill(p.panel)
        .border_sides([0.0, 0.0, 1.0, 0.0], p.border);
    for (index, (icon, label)) in tabs.iter().enumerate() {
        nav = nav.child(ui::nav_pill(
            format!("settings-category-{index}"),
            *icon,
            *label,
            selected_section == index,
            p,
            move |s: &mut InstanceWin| {
                s.settings.selected_section = index;
            },
        ));
    }
    let page = page.child(nav);

    let mut list = col().key("settings-list").gap(12.0).padding(16.0);
    for group in 0..GROUP_TITLES.len() {
        if selected_section != 0 && selected_section != group + 1 {
            continue;
        }
        let enabled = st.overrides[group];
        let mut section = ui::elevated_card(format!("settings-group-{group}"), p)
            .w_full()
            .radius(12.0)
            .padding(14.0)
            .gap(10.0);
        let mut trailing = row()
            .key(format!("settings-group-actions-{group}"))
            .gap(8.0)
            .center_y();
        trailing = trailing.child(ui::pill_badge(
            if enabled {
                "Override active"
            } else {
                "Inherited"
            },
            if enabled {
                p.accent_secondary
            } else {
                p.muted_text
            },
            p,
        ));
        trailing = trailing.child(override_toggle(group, enabled, p));
        section = section.child(
            row()
                .key(format!("settings-group-head-{group}"))
                .w_full()
                .items_center()
                .justify_between()
                .gap(12.0)
                .child(
                    col()
                        .key(format!("settings-group-heading-{group}"))
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(2.0)
                        .child(
                            text(GROUP_TITLES[group])
                                .font(type_::SECTION)
                                .color(p.text)
                                .truncate(),
                        )
                        .child(
                            text(if enabled {
                                "These values replace the launcher defaults for this instance."
                            } else {
                                "Currently inheriting the launcher defaults."
                            })
                            .font(type_::LABEL)
                            .color(p.secondary_text)
                            .truncate(),
                        ),
                )
                .child(trailing),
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
        if group == 1 {
            section = section
                .child(
                    text("Leave the Java executable empty to select a compatible Java automatically.")
                        .font(type_::MONO_CAPTION)
                        .color(p.muted_text),
                )
                .child(checkbox_row(
                    "ignore-java-compatibility",
                    "Skip Java compatibility check",
                    st.ignore_java_compatibility,
                    enabled,
                    p,
                    |s: &mut InstanceWin| {
                        s.settings.ignore_java_compatibility = !s.settings.ignore_java_compatibility;
                        s.settings.status.clear();
                    },
                ))
                .child(
                    row()
                        .key("java-auto-detect-row")
                        .w_full()
                        .justify_end()
                        .child(ui::spectral_button(
                            "auto-detect-java",
                            Some(&crate::icons::WAND),
                            "Auto-Detect",
                            p,
                            enabled && st.java_task.is_none(),
                            |s: &mut InstanceWin| {
                                s.settings.java_installs.clear();
                                start_java_detection(s);
                            },
                        )),
                )
                .child(
                    text("Detected Java installations")
                        .font(type_::LABEL)
                        .color(p.secondary_text),
                )
                .child(radio_row(
                    "java-auto",
                    "Automatic selection",
                    st.inputs[2].text.trim().is_empty(),
                    enabled,
                    p,
                    |s: &mut InstanceWin| {
                        s.settings.inputs[2].replace_text("");
                        s.settings.status.clear();
                    },
                ));
            if st.java_task.is_some() {
                section = section.child(
                    text("Detecting Java installations…")
                        .font(type_::MONO_CAPTION)
                        .color(p.muted_text),
                );
            } else if st.java_installs.is_empty() {
                section = section.child(
                    text("No Java installations were detected; enter a path manually.")
                        .font(type_::MONO_CAPTION)
                        .color(p.muted_text),
                );
            } else {
                for (index, install) in st.java_installs.iter().enumerate() {
                    let path = install.path.to_string_lossy().into_owned();
                    let selected = st.inputs[2].text.trim() == path;
                    let label = format!("Java {} — {}", install.version.raw, path);
                    let picked = path.clone();
                    section = section.child(radio_row(
                        format!("java-choice-{index}"),
                        label,
                        selected,
                        enabled,
                        p,
                        move |s: &mut InstanceWin| {
                            s.settings.inputs[2].replace_text(picked.clone());
                            s.settings.status.clear();
                        },
                    ));
                }
            }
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
                    .child(
                        text("Variable")
                            .w(240.0)
                            .shrink()
                            .font(type_::LABEL)
                            .color(p.muted_text),
                    )
                    .child(
                        text("Value")
                            .grow(1.0)
                            .min_w(0.0)
                            .font(type_::LABEL)
                            .color(p.muted_text),
                    ),
            );
            for index in 0..st.env.len() {
                let remove_index = index;
                section = section.child(
                    row()
                        .key(format!("env-row-{index}"))
                        .w_full()
                        .items_center()
                        .gap(8.0)
                        .child(el().w(240.0).shrink().child(env_input(
                            &st.env[index].0,
                            index,
                            true,
                            enabled,
                            p,
                        )))
                        .child(el().grow(1.0).min_w(0.0).child(env_input(
                            &st.env[index].1,
                            index,
                            false,
                            enabled,
                            p,
                        )))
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
            section = section.child(col().child(button(
                "add-env".to_string(),
                "+ Add variable",
                p,
                enabled,
                |s: &mut InstanceWin| {
                    let st = &mut s.settings;
                    st.env.push((TextEdit::default(), TextEdit::default()));
                    st.status.clear();
                },
            )));
        }
        list = list.child(section);
    }

    // Quick play is intentionally not a global override: upstream stores it
    // only on the instance and a one-shot Quick Play/CLI target takes
    // precedence for that launch.
    let mut quick = section_card("quick-play-settings", "Quick Play", p).child(checkbox_row(
        "quick-join-enabled",
        "Join a world or server on launch",
        st.quick_join,
        true,
        p,
        |s: &mut InstanceWin| {
            s.settings.quick_join = !s.settings.quick_join;
            s.settings.status.clear();
        },
    ));
    let quick_enabled = st.quick_join;
    quick = quick
        .child(radio_row(
            "quick-target-server",
            "Join server",
            !st.quick_world,
            quick_enabled,
            p,
            |s: &mut InstanceWin| {
                s.settings.quick_world = false;
                s.settings.status.clear();
            },
        ))
        .child(
            row()
                .key("quick-server-row")
                .w_full()
                .items_center()
                .gap(12.0)
                .child(
                    text("Server address")
                        .w(200.0)
                        .shrink()
                        .font(type_::LABEL)
                        .color(p.secondary_text),
                )
                .child(single_input(
                    &st.quick_server,
                    "quick-server-input",
                    "mc.example.com:25565",
                    quick_enabled && !st.quick_world,
                    p,
                    |s: &mut InstanceWin| &mut s.settings.quick_server,
                )),
        )
        .child(radio_row(
            "quick-target-world",
            "Start into world",
            st.quick_world,
            quick_enabled,
            p,
            |s: &mut InstanceWin| {
                s.settings.quick_world = true;
                s.settings.status.clear();
            },
        ))
        .child(
            row()
                .key("quick-world-row")
                .w_full()
                .items_center()
                .gap(12.0)
                .child(
                    text("World name")
                        .w(200.0)
                        .shrink()
                        .font(type_::LABEL)
                        .color(p.secondary_text),
                )
                .child(single_input(
                    &st.quick_world_name,
                    "quick-world-input",
                    "World folder name",
                    quick_enabled && st.quick_world,
                    p,
                    |s: &mut InstanceWin| &mut s.settings.quick_world_name,
                )),
        );
    if !worlds.is_empty() {
        quick = quick.child(
            text("Detected worlds; choose one to fill the world name:")
                .font(type_::MONO_CAPTION)
                .color(p.muted_text),
        );
        let mut choices = row()
            .key("quick-world-choices")
            .w_full()
            .flex_wrap()
            .gap(6.0);
        for world in worlds.iter().take(8) {
            let picked = world.clone();
            choices = choices.child(button(
                format!("quick-world-choice-{world}"),
                world.clone(),
                p,
                quick_enabled,
                move |s: &mut InstanceWin| {
                    s.settings.quick_world = true;
                    s.settings.quick_world_name.replace_text(picked.clone());
                    s.settings.status.clear();
                },
            ));
        }
        quick = quick.child(choices);
    }
    quick = quick.child(
        text("A one-shot Quick Play launch overrides this saved target for that launch only.")
            .font(type_::MONO_CAPTION)
            .color(p.muted_text),
    );
    if selected_section == 0 || selected_section == 7 {
        list = list.child(quick);
    }

    let default_account = accounts.active_account();
    let default_account_id = default_account.map(|account| account.id.clone());
    let mut account_section =
        section_card("instance-account-settings", "Account", p).child(checkbox_row(
            "use-instance-account",
            "Use an account for this instance",
            st.use_instance_account,
            !accounts.accounts.is_empty(),
            p,
            move |s: &mut InstanceWin| {
                let enabled = !s.settings.use_instance_account;
                s.settings.use_instance_account = enabled;
                if enabled && s.settings.instance_account_id.is_empty() {
                    if let Some(id) = default_account_id.clone() {
                        s.settings.instance_account_id = id;
                    }
                }
                s.settings.status.clear();
            },
        ));
    if accounts.accounts.is_empty() {
        account_section = account_section.child(
            text("No accounts are configured. Add an offline or Microsoft account in the Accounts window.")
                .font(type_::MONO_CAPTION)
                .color(p.muted_text),
        );
    } else {
        if let Some(account) = default_account {
            account_section = account_section.child(
                text(format!(
                    "Launcher default: {} ({})",
                    account.player_name,
                    match account.account_type {
                        prism_core::auth::AccountType::Msa => "Microsoft",
                        prism_core::auth::AccountType::Offline => "offline",
                    }
                ))
                .font(type_::MONO_CAPTION)
                .color(p.muted_text),
            );
        }
        for (index, account) in accounts.accounts.iter().enumerate() {
            let account_id = account.id.clone();
            let label = format!(
                "{} — {}",
                account.player_name,
                match account.account_type {
                    prism_core::auth::AccountType::Msa => "Microsoft",
                    prism_core::auth::AccountType::Offline => "offline",
                }
            );
            account_section = account_section.child(radio_row(
                format!("instance-account-{index}"),
                label,
                st.instance_account_id == account.id
                    || st.instance_account_id == account.profile_id,
                st.use_instance_account,
                p,
                move |s: &mut InstanceWin| {
                    s.settings.instance_account_id = account_id.clone();
                    s.settings.status.clear();
                },
            ));
        }
        if st.use_instance_account
            && !st.instance_account_id.is_empty()
            && !accounts.accounts.iter().any(|account| {
                account.id == st.instance_account_id || account.profile_id == st.instance_account_id
            })
        {
            account_section = account_section.child(
                text("The configured account no longer exists; the launcher default will be used.")
                    .font(type_::MONO_CAPTION)
                    .color(p.danger),
            );
        }
    }
    account_section = account_section.child(
        text("Offline accounts launch without Microsoft authentication; with no account, launch metadata falls back to an offline player.")
            .font(type_::MONO_CAPTION)
            .color(p.muted_text),
    );
    if selected_section == 0 || selected_section == 8 {
        list = list.child(account_section);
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
            .child(ui::spectral_button(
                "save-instance-settings",
                Some(&crate::icons::CHECK),
                "Save Settings",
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

#[cfg(test)]
mod tests {
    use super::*;

    fn empty_form() -> SettingsForm {
        SettingsForm {
            overrides: [false; 6],
            loaded_java_path: String::new(),
            ignore_java_compatibility: false,
            values: (0..LABELS.len()).map(|_| String::new()).collect(),
            env: Vec::new(),
            quick_join: false,
            quick_world: false,
            quick_server: String::new(),
            quick_world_name: String::new(),
            use_instance_account: false,
            instance_account_id: String::new(),
        }
    }

    #[test]
    fn automatic_java_draft_does_not_become_a_manual_pin() {
        let mut raw = InstanceSettings::default();
        raw.automatic_java = Some(true);
        raw.java_path = Some("/opt/auto-java/bin/java".into());
        let local = SettingsForm::local(&raw, &empty_form());
        assert_eq!(local.values[2], "");
    }

    #[test]
    fn convert_validates_and_keeps_quick_play_and_account_fields() {
        let mut form = empty_form();
        form.quick_join = true;
        form.quick_server = "mc.example.org".into();
        form.use_instance_account = true;
        form.instance_account_id = "profile-id".into();
        let raw = form.convert(&InstanceSettings::default()).unwrap();
        assert_eq!(raw.join_server_on_launch, Some(true));
        assert_eq!(
            raw.join_server_on_launch_address.as_deref(),
            Some("mc.example.org")
        );
        assert_eq!(raw.join_world_on_launch, None);
        assert_eq!(raw.use_account_for_instance, Some(true));
        assert_eq!(raw.instance_account_id.as_deref(), Some("profile-id"));

        form.quick_world = true;
        form.quick_world_name = "bad/name".into();
        assert!(form.convert(&InstanceSettings::default()).is_err());
        form.quick_world_name = "World".into();
        let raw = form.convert(&InstanceSettings::default()).unwrap();
        assert_eq!(raw.join_world_on_launch.as_deref(), Some("World"));
        assert_eq!(raw.join_server_on_launch_address, None);
    }

    #[test]
    fn convert_writes_manual_or_automatic_java_selection() {
        let mut form = empty_form();
        form.overrides[1] = true;
        form.values[2] = "/opt/java/bin/java".into();
        let raw = form.convert(&InstanceSettings::default()).unwrap();
        assert_eq!(raw.java_path.as_deref(), Some("/opt/java/bin/java"));
        assert_eq!(raw.automatic_java, Some(false));

        form.values[2].clear();
        let raw = form.convert(&InstanceSettings::default()).unwrap();
        assert_eq!(raw.java_path, None);
        assert_eq!(raw.automatic_java, Some(true));
    }
}
