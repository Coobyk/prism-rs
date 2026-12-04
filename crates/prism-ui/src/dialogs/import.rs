//! Import-instance dialog: a single path-or-URL field. Accepts everything
//! `prism_core::import::import_source` handles (.mrpack, CurseForge zips,
//! MultiMC/Prism exports, FTB ids) plus Modrinth modpack URLs, which go
//! through `managed_pack::install_modrinth` like the legacy prompt did.
//!
//! `start_import` is shared with the new-instance wizard's Import page.

use crate::dialogs::{self, Dialog};
use crate::icons;
use crate::main_window::MainWin;
use crate::state::{self, Shared, SharedHandle};
use crate::ui::{self, Palette};
use rune::tok::type_;
use rune::{col, row, text, El, TextEdit};

pub struct ImportPath {
    field: TextEdit,
    error: Option<String>,
}

impl ImportPath {
    pub fn new() -> ImportPath {
        Self::with_path("")
    }

    pub fn with_path(path: impl Into<String>) -> ImportPath {
        ImportPath {
            field: TextEdit::new(path.into()),
            error: None,
        }
    }
}

pub fn view(d: &ImportPath, _s: &MainWin, p: &Palette) -> El {
    let mut content = col()
        .key("import-dialog")
        .gap(10.0)
        .child(
            row()
                .w_full()
                .gap(10.0)
                .center_y()
                .child(dialogs::icon_chip(&icons::DOWNLOAD, p.accent, p))
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .child(dialogs::dialog_title("Import Instance", p))
                        .child(
                            text("Local archive path or Modrinth modpack URL")
                                .font(type_::LABEL)
                                .color(p.secondary_text),
                        ),
                ),
        )
        .child(
            ui::elevated_card("import-card", p)
                .padding(10.0)
                .child(dialogs::field(
                    &d.field,
                    "import-path",
                    "Path or URL (.mrpack, CurseForge zip, MultiMC instance, ftb:<id>)",
                    p,
                    rune::edit_access(|s: &mut MainWin| match s.dialog.as_mut() {
                        Some(Dialog::ImportPath(d)) => &mut d.field,
                        _ => unreachable!(),
                    }),
                )),
        );
    if let Some(err) = &d.error {
        content = content.child(text(err.clone()).font(type_::LABEL).color(p.danger));
    }
    let valid = !d.field.text.trim().is_empty();
    content.child(dialogs::spectral_buttons(
        "Import",
        Some(&icons::DOWNLOAD),
        valid,
        confirm_import,
        p,
    ))
}

/// Apply wizard-provided display metadata to a newly installed instance and
/// make it the selected instance in shared state. Renaming only changes the
/// display name in `instance.cfg`; the already-created directory/id stays as
/// the installer created it, matching PrismLauncher's rename semantics.
pub(crate) fn apply_instance_metadata(
    shared: &mut Shared,
    instance: &mut prism_core::Instance,
    requested_name: Option<&str>,
    group: &str,
    icon_key: Option<&str>,
) -> Result<(), String> {
    let mut problem = None;
    if let Some(name) = requested_name
        .map(str::trim)
        .filter(|name| !name.is_empty())
    {
        if name != instance.name {
            if let Err(error) = instance.rename(name.to_string()) {
                problem = Some(format!("could not rename the instance: {error}"));
            }
        }
    }
    if let Some(key) = icon_key.filter(|key| !key.trim().is_empty()) {
        if instance.icon_key != key {
            instance.icon_key = key.to_string();
            if let Err(error) = instance.save() {
                problem = Some(format!("could not set the instance icon: {error}"));
            }
        }
    }
    let group = group.trim();
    if !group.is_empty() {
        shared.instances.groups.set_group(&instance.id, Some(group));
        if let Err(error) = shared.instances.groups.save(&shared.paths.instances_dir()) {
            problem = Some(format!("could not save the instance group: {error}"));
        }
    }
    shared.reload_instances();
    shared.selected = Some(instance.id.clone());
    shared.touch();
    match problem {
        Some(problem) => Err(problem),
        None => Ok(()),
    }
}

/// Start an asynchronous import. The caller closes its dialog immediately;
/// completion is reported through `shared.toast`.
pub(crate) fn start_import(
    handle: &SharedHandle,
    value: String,
    requested_name: Option<String>,
    group: String,
    icon_key: Option<String>,
) {
    if value.trim().is_empty() {
        return;
    }
    let (paths, runtime) = {
        let shared = state::lock(handle);
        (shared.paths.clone(), shared.runtime.clone())
    };
    {
        let mut shared = state::lock(handle);
        shared.toast = Some(("Importing instance…".into(), std::time::Instant::now()));
        shared.touch();
    }
    let handle = handle.clone();
    runtime.spawn(async move {
        let downloader = state::lock(&handle).runtime.downloader.clone();
        let result =
            if let Some((project, version)) = prism_core::managed_pack::import_source(&value) {
                prism_core::managed_pack::install_modrinth(
                    &paths,
                    &downloader,
                    &project,
                    version.as_deref(),
                )
                .await
                .map(|instance| prism_core::import::ImportOutcome {
                    instance,
                    missing_files: Vec::new(),
                    curseforge_key_issue: None,
                })
            } else {
                prism_core::import::import_source(&paths, &value, &downloader).await
            };
        let mut shared = state::lock(&handle);
        let message = match result {
            Ok(mut outcome) => {
                let metadata = apply_instance_metadata(
                    &mut shared,
                    &mut outcome.instance,
                    requested_name.as_deref(),
                    &group,
                    icon_key.as_deref(),
                );
                let mut message = match metadata {
                    Ok(()) => format!("Imported: {}", outcome.instance.name),
                    Err(error) => format!(
                        "Imported {}, but the instance metadata could not be updated: {error}",
                        outcome.instance.name
                    ),
                };
                if !outcome.missing_files.is_empty() {
                    message.push_str(" — ");
                    if let Some(issue) = outcome.curseforge_key_issue {
                        message.push_str(issue.message());
                        message.push_str(". ");
                    }
                    message.push_str(&format!(
                        "{} file(s) need manual download. See {} in the instance folder.",
                        outcome.missing_files.len(),
                        prism_core::import::CURSEFORGE_MISSING_FILES_REPORT,
                    ));
                }
                message
            }
            Err(error) => format!("Import failed: {error}"),
        };
        shared.toast = Some((message, std::time::Instant::now()));
        shared.touch();
        shared.wake_all();
    });
}

fn confirm_import(s: &mut MainWin) {
    let value = {
        let Some(Dialog::ImportPath(d)) = s.dialog.as_ref() else {
            return;
        };
        d.field.text.trim().to_owned()
    };
    if value.is_empty() {
        return;
    }
    let handle = s.shared.clone();
    s.dialog = None;
    start_import(&handle, value, None, String::new(), None);
}
