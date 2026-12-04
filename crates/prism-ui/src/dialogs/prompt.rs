//! One-field prompt dialogs sharing the legacy `PromptState`: rename,
//! change group, export and copy/duplicate. Export adds a format picker and
//! pack metadata fields; copy adds a group field and content checkboxes.

use crate::dialogs::{self, Dialog};
use crate::icons;
use crate::main_window::MainWin;
use crate::state;
use crate::ui::{self, Palette};
use prism_core::copy::CopyOptions;
use rune::tok::type_;
use rune::{col, row, text, El, TextEdit};

#[derive(Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)] // ChangeGroup is opened by the instance-window port.
pub enum PromptKind {
    Rename,
    ChangeGroup,
    Export,
    Copy,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ExportFormat {
    Prism,
    Modrinth,
    CurseForge,
}

impl ExportFormat {
    fn extension(self) -> &'static str {
        match self {
            ExportFormat::Modrinth => "mrpack",
            ExportFormat::Prism | ExportFormat::CurseForge => "zip",
        }
    }

    fn label(self) -> &'static str {
        match self {
            ExportFormat::Prism => "Prism zip",
            ExportFormat::Modrinth => "Modrinth mrpack",
            ExportFormat::CurseForge => "CurseForge zip",
        }
    }
}

const EXPORT_FIELD_LABELS: [&str; 4] = [
    "Pack name",
    "Version (e.g. 1.0.0)",
    "Summary",
    "Author (optional)",
];

const COPY_FLAGS: [&str; 8] = [
    "Saves",
    "Game options",
    "Resource packs",
    "Shader packs",
    "Servers",
    "Mods (including config)",
    "Screenshots",
    "Keep playtime",
];

pub struct Prompt {
    kind: PromptKind,
    target_id: String,
    field: TextEdit,
    error: Option<String>,
    export_format: ExportFormat,
    export_fields: [TextEdit; 4],
    export_default_path: Option<String>,
    copy_group: TextEdit,
    copy_flags: [bool; 8],
}

#[allow(dead_code)] // Constructors are called via Dialog::* from window code.
impl Prompt {
    fn new(kind: PromptKind, target_id: String, initial: String) -> Prompt {
        Prompt {
            kind,
            target_id,
            field: TextEdit::new(initial),
            error: None,
            export_format: ExportFormat::Prism,
            export_fields: std::array::from_fn(|_| TextEdit::new("")),
            export_default_path: None,
            copy_group: TextEdit::new(""),
            copy_flags: [true; 8],
        }
    }

    pub fn rename(instance_id: String, name: String) -> Prompt {
        Prompt::new(PromptKind::Rename, instance_id, name)
    }

    pub fn change_group(instance_id: String, group: String) -> Prompt {
        Prompt::new(PromptKind::ChangeGroup, instance_id, group)
    }

    pub fn export(inst: &prism_core::Instance) -> Prompt {
        let mut prompt = Prompt::new(PromptKind::Export, inst.id.clone(), String::new());
        let path = std::path::PathBuf::from(std::env::var_os("HOME").unwrap_or_else(|| ".".into()))
            .join(format!("{}.zip", inst.name.replace(['/', '\\'], "_")))
            .to_string_lossy()
            .into_owned();
        prompt.field = TextEdit::new(path.clone());
        prompt.export_default_path = Some(path);
        for (field, value) in prompt.export_fields.iter_mut().zip([
            inst.name.clone(),
            "1.0.0".to_string(),
            String::new(),
            String::new(),
        ]) {
            *field = TextEdit::new(value);
        }
        prompt
    }

    pub fn copy(inst: &prism_core::Instance) -> Prompt {
        let mut prompt = Prompt::new(
            PromptKind::Copy,
            inst.id.clone(),
            format!("{} (Copy)", inst.name),
        );
        prompt.copy_group = TextEdit::new(inst.group.clone().unwrap_or_default());
        prompt
    }

    fn placeholder(&self) -> &'static str {
        match self.kind {
            PromptKind::Rename => "Instance name",
            PromptKind::ChangeGroup => "Group name (empty = none)",
            PromptKind::Export => "Destination path (must not already exist)",
            PromptKind::Copy => "Instance name",
        }
    }

    fn title(&self) -> &'static str {
        match self.kind {
            PromptKind::Rename => "Rename Instance",
            PromptKind::ChangeGroup => "Change Group",
            PromptKind::Export => "Export Instance",
            PromptKind::Copy => "Copy Instance",
        }
    }

    fn icon(&self) -> &'static rune::Icon {
        match self.kind {
            PromptKind::Rename => &icons::PENCIL,
            PromptKind::ChangeGroup => &icons::LAYERS,
            PromptKind::Export => &icons::UPLOAD,
            PromptKind::Copy => &icons::COPY,
        }
    }

    fn tint(&self, p: &Palette) -> rune::Color {
        match self.kind {
            PromptKind::Rename => p.accent,
            PromptKind::ChangeGroup => p.accent_secondary,
            PromptKind::Export => p.accent_tertiary,
            PromptKind::Copy => p.success,
        }
    }
}

pub fn width(d: &Prompt) -> f32 {
    if d.kind == PromptKind::Export {
        440.0
    } else {
        380.0
    }
}

pub fn view(d: &Prompt, _s: &MainWin, p: &Palette) -> El {
    let tint = d.tint(p);
    let mut content = col()
        .key("prompt-dialog")
        .gap(10.0)
        .child(
            row()
                .w_full()
                .gap(10.0)
                .center_y()
                .child(dialogs::icon_chip(d.icon(), tint, p))
                .child(dialogs::dialog_title(d.title(), p)),
        )
        .child(dialogs::field(
            &d.field,
            "prompt-field",
            d.placeholder(),
            p,
            rune::edit_access(|s: &mut MainWin| match s.dialog.as_mut() {
                Some(Dialog::Prompt(d)) => &mut d.field,
                _ => unreachable!(),
            }),
        ));

    if d.kind == PromptKind::Copy {
        content = content
            .child(dialogs::field(
                &d.copy_group,
                "prompt-copy-group",
                "Group (empty = none)",
                p,
                rune::edit_access(|s: &mut MainWin| match s.dialog.as_mut() {
                    Some(Dialog::Prompt(d)) => &mut d.copy_group,
                    _ => unreachable!(),
                }),
            ))
            .child(
                ui::elevated_card("prompt-copy-card", p)
                    .padding(10.0)
                    .gap(8.0)
                    .child(copy_options(d, p)),
            );
    }

    if d.kind == PromptKind::Export {
        content = content.child(
            ui::elevated_card("prompt-export-card", p)
                .padding(10.0)
                .gap(8.0)
                .child(export_options(d, p)),
        );
    }

    if let Some(err) = &d.error {
        content = content.child(text(err.clone()).font(type_::LABEL).color(p.danger));
    }
    content.child(dialogs::spectral_buttons(
        "OK",
        Some(d.icon()),
        true,
        confirm_prompt,
        p,
    ))
}

fn copy_options(d: &Prompt, p: &Palette) -> El {
    let kit = rune_kit::Kit::neutral(p.window.luminance() < 0.5);
    let mut list = col().key("prompt-copy-options").gap(2.0);
    for (index, label) in COPY_FLAGS.iter().enumerate() {
        let checked = d.copy_flags[index];
        list = list.child(
            rune_kit::Checkbox::new(checked)
                .label(*label)
                .on_toggle(move |s: &mut MainWin| {
                    if let Some(Dialog::Prompt(d)) = s.dialog.as_mut() {
                        d.copy_flags[index] = !d.copy_flags[index];
                    }
                })
                .build(&kit),
        );
    }
    col().gap(6.0).child(list).child(
        row()
            .key("prompt-copy-flags")
            .gap(8.0)
            .child(ui::button(
                "prompt-copy-all",
                "Select all",
                p,
                true,
                |s: &mut MainWin| {
                    if let Some(Dialog::Prompt(d)) = s.dialog.as_mut() {
                        d.copy_flags.fill(true);
                    }
                },
            ))
            .child(ui::button(
                "prompt-copy-none",
                "Select none",
                p,
                true,
                |s: &mut MainWin| {
                    if let Some(Dialog::Prompt(d)) = s.dialog.as_mut() {
                        d.copy_flags.fill(false);
                    }
                },
            )),
    )
}

fn export_options(d: &Prompt, p: &Palette) -> El {
    let mut formats = row().key("prompt-formats").gap(8.0).flex_wrap();
    for format in [
        ExportFormat::Prism,
        ExportFormat::Modrinth,
        ExportFormat::CurseForge,
    ] {
        let selected = d.export_format == format;
        formats = formats.child(chip(
            match format {
                ExportFormat::Prism => "export-zip",
                ExportFormat::Modrinth => "export-mrpack",
                ExportFormat::CurseForge => "export-curseforge",
            },
            format.label(),
            selected,
            move |s: &mut MainWin| {
                if let Some(Dialog::Prompt(d)) = s.dialog.as_mut() {
                    set_export_format(d, format);
                }
            },
            p,
        ));
    }
    let mut section = col().gap(6.0).child(formats);
    if d.export_format != ExportFormat::Prism {
        // Pack name + version always; summary for mrpack, author for CF zip.
        let detail = if d.export_format == ExportFormat::Modrinth {
            2
        } else {
            3
        };
        for index in [0usize, 1, detail] {
            let label = EXPORT_FIELD_LABELS[index];
            section = section.child(dialogs::field(
                &d.export_fields[index],
                match index {
                    0 => "export-field-name",
                    1 => "export-field-version",
                    2 => "export-field-summary",
                    _ => "export-field-author",
                },
                label,
                p,
                rune::edit_access(move |s: &mut MainWin| match s.dialog.as_mut() {
                    Some(Dialog::Prompt(d)) => &mut d.export_fields[index],
                    _ => unreachable!(),
                }),
            ));
        }
    }
    section
}

/// Port of `PromptState::set_export_format`: keep the default path in sync
/// with the chosen extension.
fn set_export_format(d: &mut Prompt, format: ExportFormat) {
    if d.export_default_path.as_deref() == Some(d.field.text.as_str()) {
        if let Some(default) = &d.export_default_path {
            let mut path = std::path::PathBuf::from(default);
            path.set_extension(format.extension());
            let value = path.to_string_lossy().into_owned();
            d.field = TextEdit::new(value.clone());
            d.export_default_path = Some(value);
        }
    }
    d.export_format = format;
}

fn chip(
    key: &'static str,
    label: &str,
    selected: bool,
    on_press: impl Fn(&mut MainWin) + 'static,
    p: &Palette,
) -> El {
    row()
        .key(key)
        .role("button")
        .label(label.to_owned())
        .h(26.0)
        .px(10.0)
        .center()
        .radius(8.0)
        .fill(if selected { p.selection } else { p.panel })
        .border(1.0, if selected { p.accent } else { p.border })
        .hover_fill(p.hover)
        .press_fill(p.press)
        .on_press(on_press)
        .child(text(label.to_owned()).font(type_::LABEL).color(p.text))
}

// -- confirm ------------------------------------------------------------------

fn confirm_prompt(s: &mut MainWin) {
    let Some(Dialog::Prompt(prompt)) = s.dialog.as_ref() else {
        return;
    };
    let value = prompt.field.text.trim().to_owned();
    let kind = prompt.kind;
    let target = prompt.target_id.clone();
    match kind {
        PromptKind::Rename | PromptKind::ChangeGroup => {
            if kind == PromptKind::Rename && value.is_empty() {
                if let Some(Dialog::Prompt(d)) = s.dialog.as_mut() {
                    d.error = Some("Name cannot be empty.".to_string());
                }
                return;
            }
            let mut shared = state::lock(&s.shared);
            match kind {
                PromptKind::Rename => {
                    if let Some(inst) = shared.instances.get_mut(&target) {
                        if let Err(error) = inst.rename(value.clone()) {
                            shared.toast = Some((
                                format!("Could not rename instance: {error}"),
                                std::time::Instant::now(),
                            ));
                        }
                    }
                }
                PromptKind::ChangeGroup => {
                    shared.instances.groups.set_group(
                        &target,
                        if value.is_empty() {
                            None
                        } else {
                            Some(value.as_str())
                        },
                    );
                    let _ = shared.instances.groups.save(&shared.paths.instances_dir());
                }
                _ => unreachable!(),
            }
            shared.reload_instances();
            shared.touch();
            shared.wake_all();
            drop(shared);
            s.dialog = None;
        }
        PromptKind::Copy => confirm_copy(s, value),
        PromptKind::Export => confirm_export(s, value),
    }
}

fn confirm_copy(s: &mut MainWin, value: String) {
    if value.is_empty() {
        if let Some(Dialog::Prompt(d)) = s.dialog.as_mut() {
            d.error = Some("Name cannot be empty.".into());
        }
        return;
    }
    let (target, group, options) = {
        let Some(Dialog::Prompt(d)) = s.dialog.as_ref() else {
            return;
        };
        let group = d.copy_group.text.trim().to_owned();
        let [saves, game_options, resource_packs, shader_packs, servers, mods, screenshots, keep_playtime] =
            d.copy_flags;
        (
            d.target_id.clone(),
            group,
            CopyOptions {
                saves,
                game_options,
                resource_packs,
                shader_packs,
                servers,
                mods,
                screenshots,
                keep_playtime,
            },
        )
    };
    let (paths, runtime, handle, source) = {
        let shared = state::lock(&s.shared);
        (
            shared.paths.clone(),
            shared.runtime.clone(),
            s.shared.clone(),
            shared.instances.get(&target).cloned(),
        )
    };
    s.dialog = None;
    runtime.handle().spawn_blocking(move || {
        let result = source
            .ok_or_else(|| "Source instance no longer exists".to_string())
            .and_then(|source| {
                prism_core::copy::copy_instance_files(&paths, &source, &value, &options)
                    .map_err(|e| e.to_string())
            });
        let mut shared = state::lock(&handle);
        let message = match result {
            Ok(instance) => {
                shared.instances.groups.set_group(
                    &instance.id,
                    if group.is_empty() {
                        None
                    } else {
                        Some(group.as_str())
                    },
                );
                if let Err(error) = shared.instances.groups.save(&shared.paths.instances_dir()) {
                    shared.toast = Some((
                        format!(
                            "Copied {}, but could not save group: {error}",
                            instance.name
                        ),
                        std::time::Instant::now(),
                    ));
                    shared.reload_instances();
                    shared.selected = Some(instance.id);
                    shared.touch();
                    shared.wake_all();
                    return;
                }
                shared.reload_instances();
                shared.selected = Some(instance.id.clone());
                format!("Copied: {}", instance.name)
            }
            Err(e) => format!("Copy failed: {e}"),
        };
        shared.toast = Some((message, std::time::Instant::now()));
        shared.touch();
        shared.wake_all();
    });
}

fn confirm_export(s: &mut MainWin, value: String) {
    if value.is_empty() {
        if let Some(Dialog::Prompt(d)) = s.dialog.as_mut() {
            d.error = Some("Choose a destination path".into());
        }
        return;
    }
    let (format, metadata, author, instance) = {
        let Some(Dialog::Prompt(d)) = s.dialog.as_ref() else {
            return;
        };
        let fields = &d.export_fields;
        (
            d.export_format,
            prism_core::export::MrpackMetadata {
                name: fields[0].text.clone(),
                version: fields[1].text.clone(),
                summary: fields[2].text.clone(),
            },
            fields[3].text.clone(),
            state::lock(&s.shared).instances.get(&d.target_id).cloned(),
        )
    };
    let Some(instance) = instance else {
        if let Some(Dialog::Prompt(d)) = s.dialog.as_mut() {
            d.error = Some("Selected instance no longer exists".into());
        }
        return;
    };
    let mut output = std::path::PathBuf::from(&value);
    if output.extension().is_none() {
        output.set_extension(format.extension());
    }
    let (runtime, handle) = {
        let shared = state::lock(&s.shared);
        (shared.runtime.clone(), s.shared.clone())
    };
    s.dialog = None;
    runtime.spawn(async move {
        let result = match format {
            ExportFormat::Prism => prism_core::export::export_zip(&instance, &output),
            ExportFormat::Modrinth => {
                prism_core::export::export_mrpack(&instance, &output, metadata).await
            }
            ExportFormat::CurseForge => {
                prism_core::export::export_curseforge(
                    &instance,
                    &output,
                    prism_core::export::CurseForgeMetadata {
                        name: metadata.name,
                        version: metadata.version,
                        author,
                    },
                )
                .await
            }
        };
        let message = match result {
            Ok(()) => format!("Exported: {}", output.display()),
            Err(e) => format!("Export failed: {e}"),
        };
        let mut shared = state::lock(&handle);
        shared.toast = Some((message, std::time::Instant::now()));
        shared.touch();
        shared.wake_all();
    });
}
