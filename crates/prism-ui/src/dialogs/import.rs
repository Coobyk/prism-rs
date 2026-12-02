//! Import-instance dialog: a single path-or-URL field. Accepts everything
//! `prism_core::import::import_source` handles (.mrpack, CurseForge zips,
//! MultiMC/Prism exports, FTB ids) plus Modrinth modpack URLs, which go
//! through `managed_pack::install_modrinth` like the legacy prompt did.

use crate::dialogs::{self, Dialog};
use crate::main_window::MainWin;
use crate::state;
use crate::ui::Palette;
use rune::tok::type_;
use rune::{col, text, El, TextEdit};

pub struct ImportPath {
    field: TextEdit,
    error: Option<String>,
}

impl ImportPath {
    pub fn new() -> ImportPath {
        ImportPath {
            field: TextEdit::new(""),
            error: None,
        }
    }
}

pub fn view(d: &ImportPath, _s: &MainWin, p: &Palette) -> El {
    let mut content = col()
        .key("import-dialog")
        .gap(8.0)
        .child(dialogs::dialog_title("Import Instance", p))
        .child(
            text("Local archive path or Modrinth modpack URL")
                .font(type_::LABEL)
                .color(p.secondary_text),
        )
        .child(dialogs::field(
            &d.field,
            "import-path",
            "Path or URL (.mrpack, CurseForge zip, MultiMC instance, ftb:<id>)",
            p,
            rune::edit_access(|s: &mut MainWin| match s.dialog.as_mut() {
                Some(Dialog::ImportPath(d)) => &mut d.field,
                _ => unreachable!(),
            }),
        ));
    if let Some(err) = &d.error {
        content = content.child(text(err.clone()).font(type_::LABEL).color(p.danger));
    }
    let valid = !d.field.text.trim().is_empty();
    content.child(dialogs::buttons("Import", valid, confirm_import, p))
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
    let (paths, runtime, handle) = {
        let shared = state::lock(&s.shared);
        (
            shared.paths.clone(),
            shared.runtime.clone(),
            s.shared.clone(),
        )
    };
    {
        let mut shared = state::lock(&handle);
        shared.toast = Some(("Importing instance…".into(), std::time::Instant::now()));
        shared.touch();
    }
    s.dialog = None;
    runtime.spawn(async move {
        let downloader = state::lock(&handle).runtime.downloader.clone();
        let result = if let Some((project, version)) =
            prism_core::managed_pack::import_source(&value)
        {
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
            Ok(outcome) => {
                shared.reload_instances();
                shared.selected = Some(outcome.instance.id.clone());
                let mut message = format!("Imported: {}", outcome.instance.name);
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
