//! In-window prompt dialogs owned by the main window: rename, change group,
//! copy, export and the metadata-cache confirmation. Mirrors the GPUI
//! `PromptState` flows in `legacy/dialogs.rs`.

use crate::main_window::MainWin;
use crate::state;
use crate::ui::{self, Palette};
use rune::tok::type_;
use rune::{col, row, text, text_input, El, TextEdit};
use rune_kit::Kit;

#[derive(Clone, Copy, PartialEq)]
pub enum PromptKind {
    Rename,
    ChangeGroup,
    Copy,
    Export,
    ClearCache,
    Delete,
}

#[derive(Clone, Copy, PartialEq)]
pub enum ExportFormat {
    Prism,
    Modrinth,
    CurseForge,
}

impl ExportFormat {
    fn extension(self) -> &'static str {
        match self {
            Self::Modrinth => "mrpack",
            Self::Prism | Self::CurseForge => "zip",
        }
    }
}

pub struct Prompt {
    pub kind: PromptKind,
    pub target_id: String,
    /// Primary field: name (rename/copy), group (change group), destination
    /// path (export).
    pub field: TextEdit,
    /// Copy dialog's group field.
    pub group: Option<TextEdit>,
    /// Copy dialog's include flags, in legacy order.
    pub flags: [bool; 8],
    /// Export dialog metadata fields: name, version, summary, author.
    pub export_fields: Vec<TextEdit>,
    pub export_format: ExportFormat,
    pub error: Option<String>,
}

const COPY_LABELS: [&str; 8] = [
    "Saves",
    "Game options",
    "Resource packs",
    "Shader packs",
    "Servers",
    "Mods (including config)",
    "Screenshots",
    "Keep playtime",
];

const EXPORT_FIELD_LABELS: [&str; 4] = [
    "Pack name",
    "Version (e.g. 1.0.0)",
    "Summary",
    "Author (optional)",
];

impl Prompt {
    pub fn rename(id: String, current: String) -> Prompt {
        Prompt {
            kind: PromptKind::Rename,
            target_id: id,
            field: TextEdit::new(current),
            group: None,
            flags: [true; 8],
            export_fields: Vec::new(),
            export_format: ExportFormat::Prism,
            error: None,
        }
    }

    pub fn change_group(id: String, current: String) -> Prompt {
        Prompt {
            kind: PromptKind::ChangeGroup,
            target_id: id,
            field: TextEdit::new(current),
            group: None,
            flags: [true; 8],
            export_fields: Vec::new(),
            export_format: ExportFormat::Prism,
            error: None,
        }
    }

    pub fn copy(id: String, name: String) -> Prompt {
        Prompt {
            kind: PromptKind::Copy,
            target_id: id,
            field: TextEdit::new(format!("{name} (Copy)")),
            group: Some(TextEdit::new("")),
            flags: [true; 8],
            export_fields: Vec::new(),
            export_format: ExportFormat::Prism,
            error: None,
        }
    }

    pub fn export(id: String, name: String) -> Prompt {
        let home = std::env::var_os("HOME").unwrap_or_else(|| ".".into());
        let path = std::path::PathBuf::from(home)
            .join(format!("{}.zip", name.replace(['/', '\\'], "_")))
            .to_string_lossy()
            .into_owned();
        Prompt {
            kind: PromptKind::Export,
            target_id: id,
            field: TextEdit::new(path),
            group: None,
            flags: [true; 8],
            export_fields: vec![
                TextEdit::new(name),
                TextEdit::new("1.0.0"),
                TextEdit::new(""),
                TextEdit::new(""),
            ],
            export_format: ExportFormat::Prism,
            error: None,
        }
    }

    pub fn delete(id: String) -> Prompt {
        Prompt {
            kind: PromptKind::Delete,
            target_id: id,
            field: TextEdit::new(""),
            group: None,
            flags: [true; 8],
            export_fields: Vec::new(),
            export_format: ExportFormat::Prism,
            error: None,
        }
    }

    pub fn clear_cache() -> Prompt {
        Prompt {
            kind: PromptKind::ClearCache,
            target_id: String::new(),
            field: TextEdit::new(""),
            group: None,
            flags: [true; 8],
            export_fields: Vec::new(),
            export_format: ExportFormat::Prism,
            error: None,
        }
    }
}

pub fn close(s: &mut MainWin) {
    s.prompt = None;
}

fn title(kind: PromptKind) -> &'static str {
    match kind {
        PromptKind::Rename => "Rename Instance",
        PromptKind::ChangeGroup => "Change Group",
        PromptKind::Copy => "Copy Instance",
        PromptKind::Export => "Export Instance",
        PromptKind::ClearCache => "Clear the metadata cache?",
        PromptKind::Delete => "Delete Instance",
    }
}

fn field_placeholder(kind: PromptKind) -> &'static str {
    match kind {
        PromptKind::Rename | PromptKind::Copy => "Instance name",
        PromptKind::ChangeGroup => "Group name (empty = none)",
        PromptKind::Export => "Destination path (must not already exist)",
        PromptKind::ClearCache | PromptKind::Delete => "",
    }
}

fn prompt_title(d: &Prompt, p: &Palette) -> El {
    text(title(d.kind)).font(type_::TITLE).color(p.text)
}

fn main_input(d: &Prompt, p: &Palette, placeholder: &'static str) -> El {
    text_input(&d.field, type_::BODY)
        .key("prompt-field")
        .placeholder(placeholder, p.muted_text)
        .single_line()
        .w_full()
        .h(38.0)
        .px(12.0)
        .fill(p.surface_high)
        .border(1.0, p.outline_variant)
        .radius(14.0)
        .continuous_corners()
        .on_edit(|s: &mut MainWin| match s.prompt.as_mut() {
            Some(p) => &mut p.field,
            _ => unreachable!(),
        })
}

fn group_input(d: &Prompt, p: &Palette) -> El {
    let group = d.group.as_ref().expect("copy prompt has a group field");
    text_input(group, type_::BODY)
        .key("prompt-group")
        .placeholder("Group (empty = none)", p.muted_text)
        .single_line()
        .w_full()
        .h(38.0)
        .px(12.0)
        .fill(p.surface_high)
        .border(1.0, p.outline_variant)
        .radius(14.0)
        .continuous_corners()
        .on_edit(|s: &mut MainWin| match s.prompt.as_mut().and_then(|p| p.group.as_mut()) {
            Some(g) => g,
            _ => unreachable!(),
        })
}

fn export_field_input(d: &Prompt, p: &Palette, index: usize, label: &'static str) -> El {
    let field = &d.export_fields[index];
    col()
        .key(format!("export-field-{index}"))
        .gap(2.0)
        .child(text(label).font(type_::LABEL).color(p.secondary_text))
        .child(
            text_input(field, type_::BODY)
                .key(format!("export-input-{index}"))
                .placeholder(label, p.muted_text)
                .single_line()
                .w_full()
                .h(38.0)
                .px(12.0)
                .fill(p.surface_high)
                .border(1.0, p.outline_variant)
                .radius(14.0)
                .continuous_corners()
                .on_edit(move |s: &mut MainWin| match s.prompt.as_mut() {
                    Some(p) => &mut p.export_fields[index],
                    _ => unreachable!(),
                }),
        )
}

pub fn content(d: &Prompt, s: &MainWin, p: &Palette, kit: &Kit) -> El {
    let locale = state::lock(&s.shared).locale;
    let mut body = col().key("prompt").gap(8.0).child(prompt_title(d, p));

    match d.kind {
        PromptKind::ClearCache => {
            body = body.child(
                text(
                    "Version metadata will be downloaded again as needed. Instances, game files, and settings stay intact.",
                )
                .font(type_::BODY)
                .color(p.secondary_text),
            );
        }
        PromptKind::Delete => {
            body = body.child(
                text("This instance will be moved to the trash. This cannot be undone from the launcher.")
                    .font(type_::BODY)
                    .color(p.secondary_text),
            );
        }
        PromptKind::Copy => {
            body = body
                .child(main_input(d, p, field_placeholder(d.kind)))
                .child(group_input(d, p));
            for (index, label) in COPY_LABELS.iter().enumerate() {
                let checked = d.flags[index];
                body = body.child(
                    rune_kit::Checkbox::new(checked)
                        .label(label.to_string())
                        .on_toggle(move |s: &mut MainWin| {
                            if let Some(prompt) = s.prompt.as_mut() {
                                prompt.flags[index] = !prompt.flags[index];
                            }
                        })
                        .build(kit),
                );
            }
            body = body.child(
                row()
                    .key("copy-flags-all")
                    .gap(8.0)
                    .child(ui::button("copy-all", locale.text("Select all"), p, true, |s: &mut MainWin| {
                        if let Some(prompt) = s.prompt.as_mut() {
                            prompt.flags = [true; 8];
                        }
                    }))
                    .child(ui::button("copy-none", locale.text("Select none"), p, true, |s: &mut MainWin| {
                        if let Some(prompt) = s.prompt.as_mut() {
                            prompt.flags = [false; 8];
                        }
                    })),
            );
        }
        PromptKind::Export => {
            body = body.child(main_input(d, p, field_placeholder(d.kind)));
            let mut formats = row().key("export-formats").gap(8.0);
            for (format, id, label) in [
                (ExportFormat::Prism, "export-zip", "Prism zip"),
                (ExportFormat::Modrinth, "export-mrpack", "Modrinth mrpack"),
                (ExportFormat::CurseForge, "export-curseforge", "CurseForge zip"),
            ] {
                let selected = d.export_format == format;
                formats = formats.child(
                    ui::button(id, locale.text(label), p, true, move |s: &mut MainWin| {
                        if let Some(prompt) = s.prompt.as_mut() {
                            prompt.export_format = format;
                        }
                    })
                    .border(1.0, if selected { p.accent } else { p.border }),
                );
            }
            body = body.child(formats);
            // Prism zip needs no metadata; mrpack asks name/version/summary,
            // curseforge name/version/author (legacy shows the same subset).
            if d.export_format != ExportFormat::Prism {
                let indices: &[usize] = match d.export_format {
                    ExportFormat::Modrinth => &[0, 1, 2],
                    ExportFormat::CurseForge => &[0, 1, 3],
                    ExportFormat::Prism => &[],
                };
                for &i in indices {
                    body = body.child(export_field_input(d, p, i, EXPORT_FIELD_LABELS[i]));
                }
            }
        }
        _ => {
            body = body.child(main_input(d, p, field_placeholder(d.kind)));
        }
    }

    if let Some(error) = &d.error {
        body = body.child(text(error.clone()).font(type_::LABEL).color(p.danger));
    }

    let ok_label = match d.kind {
        PromptKind::ClearCache => locale.text("Clear Cache"),
        PromptKind::Delete => locale.text("Delete"),
        _ => locale.text("OK"),
    };
    body.child(
        row()
            .key("prompt-buttons")
            .w_full()
            .gap(8.0)
            .justify_end()
            .child(ui::button("prompt-cancel", locale.text("Cancel"), p, true, close))
            .child(ui::primary_button("prompt-ok", None, ok_label, p, true, confirm)),
    )
}

fn set_error(s: &mut MainWin, message: &str) {
    if let Some(prompt) = s.prompt.as_mut() {
        prompt.error = Some(message.to_string());
    }
}

fn toast(s: &mut MainWin, message: String) {
    let mut shared = state::lock(&s.shared);
    shared.toast = Some((message, std::time::Instant::now()));
    shared.touch();
}

pub fn confirm(s: &mut MainWin) {
    let Some(d) = s.prompt.as_ref() else { return };
    let kind = d.kind;
    let target = d.target_id.clone();
    let value = d.field.text.trim().to_string();

    match kind {
        PromptKind::Delete => {
            s.prompt = None;
            super::delete_instance(s, &target);
            return;
        }
        PromptKind::ClearCache => {
            s.prompt = None;
            let paths = state::lock(&s.shared).paths.clone();
            let handle = s.shared.clone();
            state::lock(&s.shared).runtime.spawn(async move {
                let result = tokio::task::spawn_blocking(move || paths.clear_metadata_cache()).await;
                let message = match result {
                    Ok(Ok(())) => "Metadata cache cleared".to_string(),
                    Ok(Err(e)) => format!("Could not clear the metadata cache: {e}"),
                    Err(e) => format!("Could not clear the metadata cache: {e}"),
                };
                let mut shared = state::lock(&handle);
                shared.toast = Some((message, std::time::Instant::now()));
                shared.touch();
                shared.wake_all();
            });
            return;
        }
        PromptKind::Copy => {
            if value.is_empty() {
                set_error(s, "Name cannot be empty.");
                return;
            }
            let group = s
                .prompt
                .as_ref()
                .and_then(|p| p.group.as_ref())
                .map(|g| g.text.trim().to_string())
                .unwrap_or_default();
            let options = prism_core::copy::CopyOptions {
                saves: d.flags[0],
                game_options: d.flags[1],
                resource_packs: d.flags[2],
                shader_packs: d.flags[3],
                servers: d.flags[4],
                mods: d.flags[5],
                screenshots: d.flags[6],
                keep_playtime: d.flags[7],
            };
            let (source, paths, runtime) = {
                let shared = state::lock(&s.shared);
                (
                    shared.instances.get(&target).cloned(),
                    shared.paths.clone(),
                    shared.runtime.clone(),
                )
            };
            let handle = s.shared.clone();
            s.prompt = None;
            runtime.spawn(async move {
                let result = match source {
                    Some(source) => {
                        let name = value.clone();
                        tokio::task::spawn_blocking(move || {
                            let group_opt = if group.is_empty() { None } else { Some(group.as_str()) };
                            prism_core::copy::copy_instance(&paths, &source, &name, group_opt, &options)
                                .map_err(|e| e.to_string())
                        })
                        .await
                        .unwrap_or_else(|e| Err(e.to_string()))
                    }
                    None => Err("Source instance no longer exists".to_string()),
                };
                let mut shared = state::lock(&handle);
                let message = match result {
                    Ok(instance) => {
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
            return;
        }
        PromptKind::Export => {
            if value.is_empty() {
                set_error(s, "Choose a destination path");
                return;
            }
            let format = d.export_format;
            let fields: Vec<String> = d.export_fields.iter().map(|f| f.text.clone()).collect();
            let instance = {
                let shared = state::lock(&s.shared);
                shared.instances.get(&target).cloned()
            };
            let Some(instance) = instance else {
                set_error(s, "Selected instance no longer exists");
                return;
            };
            let mut output = std::path::PathBuf::from(&value);
            if output.extension().is_none() {
                output.set_extension(format.extension());
            }
            let runtime = state::lock(&s.shared).runtime.clone();
            let handle = s.shared.clone();
            s.prompt = None;
            runtime.spawn(async move {
                let result = match format {
                    ExportFormat::Prism => {
                        let out = output.clone();
                        let inst = instance.clone();
                        tokio::task::spawn_blocking(move || {
                            prism_core::export::export_zip(&inst, &out).map_err(|e| e.to_string())
                        })
                        .await
                        .unwrap_or_else(|e| Err(e.to_string()))
                    }
                    ExportFormat::Modrinth => {
                        let metadata = prism_core::export::MrpackMetadata {
                            name: fields.get(0).cloned().unwrap_or_default(),
                            version: fields.get(1).cloned().unwrap_or_default(),
                            summary: fields.get(2).cloned().unwrap_or_default(),
                        };
                        prism_core::export::export_mrpack(&instance, &output, metadata)
                            .await
                            .map_err(|e| e.to_string())
                    }
                    ExportFormat::CurseForge => {
                        let metadata = prism_core::export::CurseForgeMetadata {
                            name: fields.get(0).cloned().unwrap_or_default(),
                            version: fields.get(1).cloned().unwrap_or_default(),
                            author: fields.get(3).cloned().unwrap_or_default(),
                        };
                        prism_core::export::export_curseforge(&instance, &output, metadata)
                            .await
                            .map_err(|e| e.to_string())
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
            return;
        }
        PromptKind::Rename => {
            if value.is_empty() {
                set_error(s, "Name cannot be empty.");
                return;
            }
            let result = {
                let mut shared = state::lock(&s.shared);
                match shared.instances.get_mut(&target) {
                    Some(inst) => inst.rename(value.clone()).map_err(|e| e.to_string()),
                    None => Err("Instance no longer exists".to_string()),
                }
            };
            match result {
                Ok(()) => {
                    state::lock(&s.shared).reload_instances();
                    s.prompt = None;
                }
                Err(e) => {
                    s.prompt = None;
                    toast(s, format!("Could not rename instance: {e}"));
                }
            }
            return;
        }
        PromptKind::ChangeGroup => {
            {
                let mut shared = state::lock(&s.shared);
                shared
                    .instances
                    .groups
                    .set_group(&target, if value.is_empty() { None } else { Some(value.as_str()) });
                let _ = shared.instances.groups.save(&shared.paths.instances_dir());
                shared.reload_instances();
            }
            s.prompt = None;
            return;
        }
    }
}
