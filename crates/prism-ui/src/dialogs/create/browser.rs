//! State and completion helpers for the modpack browsers embedded in the
//! new-instance wizard.

use crate::dialogs::import;
use crate::state::{self, SharedHandle, TaskSlot};
use prism_core::modplatform::{atlauncher, ftb, technic};
use rune::TextEdit;
use std::sync::Arc;
use std::time::Instant;

use super::{CreateInstance, Page};

pub(super) type FtbCatalogResult = Result<Arc<Vec<ftb::Pack>>, String>;
pub(super) type TechnicSearchResult = Result<Arc<Vec<technic::Listing>>, String>;
pub(super) type TechnicDetails = (u64, String, Result<Arc<technic::Modpack>, String>);
pub(super) type AtlListResult = Result<Arc<Vec<atlauncher::IndexedPack>>, String>;
pub(super) type AtlManifest = (
    u64,
    String,
    String,
    Result<Arc<atlauncher::Manifest>, String>,
);

/// Browser state for the three network-backed wizard pages. Results stay in
/// their task slots instead of being drained into mirrored state: `state::wake`
/// redraws the main window when a task lands, and the view reads the latest
/// slot value directly. That keeps these embedded browsers independent of
/// `MainWin::poll`.
pub(super) struct PlatformState {
    pub(super) ftb_search: TextEdit,
    pub(super) ftb_started: bool,
    pub(super) ftb_catalog: TaskSlot<FtbCatalogResult>,
    pub(super) ftb_selected: Option<u64>,
    pub(super) ftb_version: Option<u64>,

    pub(super) technic_search: TextEdit,
    pub(super) technic_started: bool,
    pub(super) technic_results: TaskSlot<TechnicSearchResult>,
    pub(super) technic_selected: Option<String>,
    pub(super) technic_details_gen: u64,
    pub(super) technic_details: TaskSlot<TechnicDetails>,
    pub(super) technic_build: Option<usize>,

    pub(super) atl_query: TextEdit,
    pub(super) atl_started: bool,
    pub(super) atl_list: TaskSlot<AtlListResult>,
    pub(super) atl_selected: Option<String>,
    pub(super) atl_version: Option<String>,
    pub(super) atl_manifest_gen: u64,
    pub(super) atl_manifest: TaskSlot<AtlManifest>,
    /// Explicit optional-mod selection for the current ATLauncher manifest.
    /// `None` means the manifest defaults are still in effect.
    pub(super) atl_selection: Option<atlauncher::Selection>,
}

impl PlatformState {
    pub(super) fn new() -> PlatformState {
        PlatformState {
            ftb_search: TextEdit::new(""),
            ftb_started: false,
            ftb_catalog: state::task_slot(),
            ftb_selected: None,
            ftb_version: None,
            technic_search: TextEdit::new(""),
            technic_started: false,
            technic_results: state::task_slot(),
            technic_selected: None,
            technic_details_gen: 0,
            technic_details: state::task_slot(),
            technic_build: None,
            atl_query: TextEdit::new(""),
            atl_started: false,
            atl_list: state::task_slot(),
            atl_selected: None,
            atl_version: None,
            atl_manifest_gen: 0,
            atl_manifest: state::task_slot(),
            atl_selection: None,
        }
    }
}

/// Start the network fetch a page needs the first time it is opened.
pub(super) fn start_for_page(s: &mut crate::main_window::MainWin, page: Page) {
    match page {
        Page::Ftb => super::ftb::start_catalog(s, false),
        Page::Technic => super::technic::start_initial_search(s),
        Page::AtLauncher => super::atlauncher::start_list(s),
        Page::Custom | Page::Import | Page::Horizon | Page::Sunrise => {}
    }
}

pub(super) fn selection_valid(d: &CreateInstance, page: Page) -> bool {
    match page {
        Page::Ftb => super::ftb::valid(d),
        Page::Technic => super::technic::valid(d),
        Page::AtLauncher => super::atlauncher::valid(d),
        Page::Custom | Page::Import | Page::Horizon | Page::Sunrise => false,
    }
}

/// Start the asynchronous install for a modpack page. Returns true when the
/// wizard should close immediately; completion is reported through the shared
/// toast by the background task.
pub(super) fn confirm(s: &mut crate::main_window::MainWin, page: Page) -> bool {
    match page {
        Page::Ftb => super::ftb::confirm(s),
        Page::Technic => super::technic::confirm(s),
        Page::AtLauncher => super::atlauncher::confirm(s),
        Page::Custom | Page::Import | Page::Horizon | Page::Sunrise => false,
    }
}

pub(super) fn icon_override(d: &CreateInstance) -> Option<String> {
    d.icon_customized.then(|| d.icon_key.clone())
}

pub(super) fn installing_toast(handle: &SharedHandle, name: &str) {
    let mut shared = state::lock(handle);
    shared.toast = Some((format!("Installing {name}…"), Instant::now()));
    shared.touch();
}

/// Shared post-install completion for platforms whose core API returns a
/// plain instance (Technic and ATLauncher).
pub(super) fn complete_instance_install(
    handle: &SharedHandle,
    result: Result<prism_core::Instance, String>,
    requested_name: String,
    group: String,
    icon_key: Option<String>,
) {
    let mut shared = state::lock(handle);
    let message = match result {
        Ok(mut instance) => {
            let metadata = import::apply_instance_metadata(
                &mut shared,
                &mut instance,
                Some(&requested_name),
                &group,
                icon_key.as_deref(),
            );
            match metadata {
                Ok(()) => format!("Installed: {}", instance.name),
                Err(error) => format!(
                    "Installed {}, but the instance metadata could not be updated: {error}",
                    instance.name
                ),
            }
        }
        Err(error) => format!("Install failed: {error}"),
    };
    shared.toast = Some((message, Instant::now()));
    shared.touch();
    shared.wake_all();
}

/// FTB's install outcome can additionally contain CurseForge manual-download
/// information, so its completion message mirrors the import dialog's.
pub(super) fn complete_ftb_install(
    handle: &SharedHandle,
    result: Result<prism_core::import::ImportOutcome, String>,
    requested_name: String,
    group: String,
    icon_key: Option<String>,
) {
    let mut shared = state::lock(handle);
    let message = match result {
        Ok(mut outcome) => {
            let metadata = import::apply_instance_metadata(
                &mut shared,
                &mut outcome.instance,
                Some(&requested_name),
                &group,
                icon_key.as_deref(),
            );
            let mut message = match metadata {
                Ok(()) => format!("Installed: {}", outcome.instance.name),
                Err(error) => format!(
                    "Installed {}, but the instance metadata could not be updated: {error}",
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
        Err(error) => format!("Install failed: {error}"),
    };
    shared.toast = Some((message, Instant::now()));
    shared.touch();
    shared.wake_all();
}
