//! New-instance wizard, following PrismLauncher's `NewInstanceDialog` layout:
//! a fixed icon/name/group header, a left page list (Custom, Import and the
//! modpack platforms), a page area on the right, and Help/Cancel/OK buttons.
//!
//! Custom instances are still created synchronously. Import and modpack
//! installation are asynchronous: OK closes the wizard immediately and the
//! completion is reported through the shared toast.

mod atlauncher;
mod browser;
mod ftb;
mod technic;
mod widgets;

use crate::dialogs::{self, Dialog};
use crate::main_window::MainWin;
use crate::state::{self, TaskSlot};
use crate::ui::{self, Palette};
use prism_core::loaders::Loader;
use rune::tok::type_;
use rune::{col, el, row, text, text_input, El, FileDialogOptions, ScrollSpec, TextEdit, TextStyle};
use std::path::Path;

use super::icon_picker::IconPicker;
use browser::PlatformState;

const PAGE_TITLE: TextStyle = TextStyle::new(16.0, 700.0);

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Custom,
    Import,
    Ftb,
    Technic,
    AtLauncher,
    Horizon,
    Sunrise,
}

impl Page {
    const ALL: [Page; 7] = [
        Page::Custom,
        Page::Import,
        Page::Horizon,
        Page::Sunrise,
        Page::Ftb,
        Page::Technic,
        Page::AtLauncher,
    ];

    fn label(self) -> &'static str {
        match self {
            Page::Custom => "Custom",
            Page::Import => "Import",
            Page::Ftb => "FTB",
            Page::Technic => "Technic",
            Page::AtLauncher => "ATLauncher",
            Page::Horizon => "Horizon",
            Page::Sunrise => "Sunrise",
        }
    }

    fn key(self) -> &'static str {
        match self {
            Page::Custom => "custom",
            Page::Import => "import",
            Page::Ftb => "ftb",
            Page::Technic => "technic",
            Page::AtLauncher => "atlauncher",
            Page::Horizon => "horizon",
            Page::Sunrise => "sunrise",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LoaderKind {
    Vanilla,
    NeoForge,
    Forge,
    Fabric,
    Quilt,
}

impl LoaderKind {
    const WIZARD_ORDER: [LoaderKind; 5] = [
        LoaderKind::Vanilla,
        LoaderKind::NeoForge,
        LoaderKind::Forge,
        LoaderKind::Fabric,
        LoaderKind::Quilt,
    ];

    fn label(self) -> &'static str {
        match self {
            LoaderKind::Vanilla => "None",
            LoaderKind::NeoForge => "NeoForge",
            LoaderKind::Forge => "Forge",
            LoaderKind::Fabric => "Fabric",
            LoaderKind::Quilt => "Quilt",
        }
    }

    fn loader(self, version: &str) -> Option<Loader> {
        match self {
            LoaderKind::Vanilla => None,
            LoaderKind::NeoForge => Some(Loader::NeoForge { version: version.to_string() }),
            LoaderKind::Forge => Some(Loader::Forge { version: version.to_string() }),
            LoaderKind::Fabric => Some(Loader::Fabric { version: version.to_string() }),
            LoaderKind::Quilt => Some(Loader::Quilt { version: version.to_string() }),
        }
    }
}

/// `(generation, result)` written by loader-version fetches; the generation
/// lets the view ignore stale responses.
type LoaderVersions = (u64, Result<Vec<String>, String>);

pub struct CreateInstance {
    page: Page,
    name: TextEdit,
    group: TextEdit,
    /// Once the user types in the name field, automatic version/pack name
    /// suggestions stop replacing it.
    name_edited: bool,
    error: Option<String>,
    icon_key: String,
    /// Whether the user explicitly chose an icon. Modpack installers keep
    /// their own artwork unless this is set.
    icon_customized: bool,
    icon_picker: Option<IconPicker>,

    version_filter: TextEdit,
    selected_version: Option<String>,
    show_releases: bool,
    show_snapshots: bool,
    show_betas: bool,
    show_alphas: bool,
    loader_kind: LoaderKind,
    /// Latest loader-version request `(gen, kind, Minecraft version)`.
    loader_request: Option<(u64, LoaderKind, String)>,
    loader_selected: Option<String>,
    loader_slot: TaskSlot<LoaderVersions>,
    loader_gen: u64,

    import_field: TextEdit,
    platforms: PlatformState,
}

impl CreateInstance {
    pub fn new() -> CreateInstance {
        CreateInstance {
            page: Page::Custom,
            name: TextEdit::new(""),
            group: TextEdit::new(""),
            name_edited: false,
            error: None,
            icon_key: "default".to_string(),
            icon_customized: false,
            icon_picker: None,
            version_filter: TextEdit::new(""),
            selected_version: None,
            show_releases: true,
            show_snapshots: false,
            show_betas: false,
            show_alphas: false,
            loader_kind: LoaderKind::Vanilla,
            loader_request: None,
            loader_selected: None,
            loader_slot: state::task_slot(),
            loader_gen: 0,
            import_field: TextEdit::new(""),
            platforms: PlatformState::new(),
        }
    }
}

fn create_mut(s: &mut MainWin) -> Option<&mut CreateInstance> {
    match s.dialog.as_mut() {
        Some(Dialog::CreateInstance(d)) => Some(d),
        _ => None,
    }
}

/// Replace the name with an automatic suggestion until the user edits it.
fn suggest_name(d: &mut CreateInstance, suggestion: &str) {
    if !d.name_edited && !suggestion.trim().is_empty() {
        d.name.replace_text(suggestion.trim().to_owned());
    }
}

fn suggest_custom_name(d: &mut CreateInstance) {
    let Some(version) = d.selected_version.clone() else {
        return;
    };
    let suggestion = if d.loader_kind == LoaderKind::Vanilla {
        version
    } else {
        format!("{version} {}", d.loader_kind.label())
    };
    suggest_name(d, &suggestion);
}

/// `Some((content, width))` to render. The wizard no longer closes itself
/// asynchronously, so this is always `Some`; the `Option` keeps the dialog
/// dispatch shape used by the rest of the window.
pub fn view(d: &CreateInstance, s: &MainWin, p: &Palette) -> Option<(El, f32)> {
    let header = header_view(d, s, p);
    let page_content = match d.page {
        Page::Custom => custom_view(d, s, p),
        Page::Import => import_view(d, p),
        Page::Ftb => ftb::view(d, s, p),
        Page::Technic => technic::view(d, s, p),
        Page::AtLauncher => atlauncher::view(d, s, p),
        Page::Horizon | Page::Sunrise => external_view(d.page, p),
    };

    let mut pages = col()
        .key("wizard-pages")
        .w(138.0)
        .h_full()
        .py(2.0)
        .gap(2.0);
    for page in Page::ALL {
        let selected = d.page == page;
        pages = pages.child(
            row()
                .key(format!("wizard-page-{}", page.key()))
                .role("button")
                .label(page.label())
                .w_full()
                .h(32.0)
                .px(10.0)
                .center_y()
                .radius(0.0)
                .fill(if selected { p.selection } else { rune::Color::TRANSPARENT })
                .hover_fill(p.hover)
                .press_fill(p.press)
                .on_press(move |s: &mut MainWin| {
                    if let Some(d) = create_mut(s) {
                        if d.page != page {
                            d.page = page;
                            d.error = None;
                        }
                    }
                    browser::start_for_page(s, page);
                })
                .child(
                    text(page.label())
                        .font(type_::BODY)
                        .color(p.text),
                ),
        );
    }

    let middle = row()
        .key("wizard-middle")
        .w_full()
        .h(440.0)
        .gap(12.0)
        .child(pages)
        .child(ui::v_separator(p))
        .child(
            col()
                .key("wizard-page-content")
                .grow(1.0)
                .min_w(0.0)
                .h_full()
                .min_h(0.0)
                .gap(8.0)
                .child(text(d.page.label()).font(PAGE_TITLE).color(p.text))
                .child(page_content.grow(1.0).min_h(0.0)),
        );

    let mut content = col()
        .key("new-instance-wizard")
        .w_full()
        .gap(10.0)
        .child(header)
        .child(ui::h_separator(p))
        .child(middle);

    if let Some(error) = &d.error {
        content = content.child(text(error.clone()).font(type_::LABEL).color(p.danger));
    }

    let can_ok = !d.name.text.trim().is_empty() && page_valid(d);
    content = content.child(
        row()
            .key("wizard-buttons")
            .w_full()
            .h(32.0)
            .gap(8.0)
            .center_y()
            .child(ui::button("wizard-help", "Help", p, true, |_s: &mut MainWin| {
                let _ = std::process::Command::new("xdg-open")
                    .arg("https://prismlauncher.org/wiki/getting-started/create-instance/")
                    .spawn();
            }))
            .child(el().grow(1.0).min_w(0.0))
            .child(ui::button("wizard-cancel", "Cancel", p, true, dialogs::close_dialog))
            .child(ui::button("wizard-ok", "OK", p, can_ok, confirm_create)),
    );
    Some((content, 900.0))
}

fn page_valid(d: &CreateInstance) -> bool {
    match d.page {
        Page::Custom => {
            d.selected_version.is_some()
                && (d.loader_kind == LoaderKind::Vanilla || effective_loader_version(d).is_some())
        }
        Page::Import => !d.import_field.text.trim().is_empty(),
        Page::Ftb | Page::Technic | Page::AtLauncher => browser::selection_valid(d, d.page),
        Page::Horizon | Page::Sunrise => true,
    }
}

// -- fixed icon/name/group header --------------------------------------------

fn header_view(d: &CreateInstance, s: &MainWin, p: &Palette) -> El {
    let icons_dir = state::lock(&s.shared).paths.icons_dir();
    let icon_path = if d.icon_key == "default" {
        None
    } else {
        super::icon_picker::icon_file(&icons_dir, &d.icon_key)
    };
    let icon = icon_visual(
        icon_path.as_deref(),
        initial_for(&d.name.text),
        s,
        64.0,
        p,
    );
    row()
        .key("wizard-header")
        .w_full()
        .h(84.0)
        .gap(12.0)
        .center_y()
        .child(
            row()
                .key("wizard-icon")
                .role("button")
                .label("Choose instance icon")
                .size(80.0, 80.0)
                .center()
                .radius(0.0)
                .fill(p.base)
                .border(1.0, p.border)
                .hover_fill(p.hover)
                .press_fill(p.press)
                .on_press(|s: &mut MainWin| {
                    let dir = state::lock(&s.shared).paths.icons_dir();
                    if let Some(d) = create_mut(s) {
                        let initial = initial_for(&d.name.text);
                        let selected = d.icon_key.clone();
                        d.icon_picker = Some(IconPicker::new_instance(initial, selected, &dir));
                    }
                })
                .child(icon),
        )
        .child(
            col()
                .key("wizard-name-group")
                .grow(1.0)
                .min_w(0.0)
                .gap(7.0)
                .child(
                    row()
                        .key("wizard-name-row")
                        .w_full()
                        .gap(8.0)
                        .center_y()
                        .child(text("Name:").font(type_::LABEL).color(p.secondary_text).w(48.0))
                        .child(name_field(d, p).grow(1.0).min_w(0.0)),
                )
                .child(
                    row()
                        .key("wizard-group-row")
                        .w_full()
                        .gap(8.0)
                        .center_y()
                        .child(text("Group:").font(type_::LABEL).color(p.secondary_text).w(48.0))
                        .child(
                            dialogs::field(
                                &d.group,
                                "wizard-group",
                                "No group",
                                p,
                                rune::edit_access(|s: &mut MainWin| match s.dialog.as_mut() {
                                    Some(Dialog::CreateInstance(d)) => &mut d.group,
                                    _ => unreachable!(),
                                }),
                            )
                            .grow(1.0)
                            .min_w(0.0),
                        ),
                ),
        )
}

/// The name field marks automatic suggestions as finished as soon as the user
/// types. Programmatic `replace_text` calls do not fire this callback.
fn name_field(d: &CreateInstance, p: &Palette) -> El {
    text_input(&d.name, type_::BODY)
        .key("wizard-name")
        .single_line()
        .w_full()
        .h(30.0)
        .px(6.0)
        .border(1.0, p.border)
        .radius(0.0)
        .placeholder("Instance name", p.muted_text)
        .on_edit(rune::edit_access(|s: &mut MainWin| match s.dialog.as_mut() {
            Some(Dialog::CreateInstance(d)) => &mut d.name,
            _ => unreachable!(),
        }))
        .on_input_change(|s: &mut MainWin, _tx| {
            if let Some(d) = create_mut(s) {
                d.name_edited = true;
            }
        })
}

// -- Custom page --------------------------------------------------------------

fn custom_view(d: &CreateInstance, s: &MainWin, p: &Palette) -> El {
    let shared = state::lock(&s.shared);
    let manifest_loading = shared.manifest_loading;
    let versions: Vec<(String, String)> = shared
        .manifest
        .as_ref()
        .map(|manifest| {
            manifest
                .versions
                .iter()
                .map(|version| (version.id.clone(), version.version_type.clone()))
                .collect()
        })
        .unwrap_or_default();
    drop(shared);

    let query = d.version_filter.text.trim().to_lowercase();
    let version_rows: Vec<(String, String)> = versions
        .into_iter()
        .filter(|(id, version_type)| {
            (query.is_empty() || id.to_lowercase().contains(&query))
                && version_type_allowed(d, version_type)
        })
        .collect();

    let mut list = col().key("wizard-version-list-rows").gap(2.0);
    for (id, version_type) in &version_rows {
        let selected = d.selected_version.as_deref() == Some(id.as_str());
        let id_click = id.clone();
        list = list.child(
            row()
                .key(format!("wizard-version-{id}"))
                .role("button")
                .label(id.clone())
                .w_full()
                .h(25.0)
                .px(8.0)
                .gap(8.0)
                .center_y()
                .radius(0.0)
                .fill(if selected { p.selection } else { rune::Color::TRANSPARENT })
                .hover_fill(p.hover)
                .on_press(move |s: &mut MainWin| {
                    if let Some(d) = create_mut(s) {
                        d.selected_version = Some(id_click.clone());
                        d.error = None;
                        suggest_custom_name(d);
                    }
                    refresh_loader(s);
                })
                .child(
                    text(id.clone())
                        .font(type_::BODY)
                        .color(p.text)
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate(),
                )
                .child(
                    text(version_type_label(version_type))
                        .font(type_::MONO_CAPTION)
                        .color(p.muted_text),
                ),
        );
    }
    if version_rows.is_empty() {
        list = list.child(
            text(if manifest_loading {
                "Loading versions…"
            } else {
                "No versions match the selected filters."
            })
            .key("wizard-version-empty")
            .font(type_::BODY)
            .color(p.secondary_text)
            .padding(8.0),
        );
    }

    let left = col()
        .key("wizard-custom-left")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .gap(6.0)
        .child(
            list.scroll(ScrollSpec::default())
                .grow(1.0)
                .min_h(0.0)
                .w_full()
                .border(1.0, p.border)
                .radius(0.0),
        )
        .child(dialogs::field(
            &d.version_filter,
            "wizard-version-filter",
            "Search versions…",
            p,
            rune::edit_access(|s: &mut MainWin| match s.dialog.as_mut() {
                Some(Dialog::CreateInstance(d)) => &mut d.version_filter,
                _ => unreachable!(),
            }),
        ));

    let right = col()
        .key("wizard-custom-right")
        .w(230.0)
        .h_full()
        .min_h(0.0)
        .gap(6.0)
        .scroll(ScrollSpec::default())
        .child(widgets::section("Filter", p))
        .child(widgets::check_row(
            "wizard-filter-releases",
            "Releases",
            d.show_releases,
            p,
            |s: &mut MainWin| {
                if let Some(d) = create_mut(s) {
                    d.show_releases = !d.show_releases;
                }
            },
        ))
        .child(widgets::check_row(
            "wizard-filter-snapshots",
            "Snapshots",
            d.show_snapshots,
            p,
            |s: &mut MainWin| {
                if let Some(d) = create_mut(s) {
                    d.show_snapshots = !d.show_snapshots;
                }
            },
        ))
        .child(widgets::check_row(
            "wizard-filter-betas",
            "Betas",
            d.show_betas,
            p,
            |s: &mut MainWin| {
                if let Some(d) = create_mut(s) {
                    d.show_betas = !d.show_betas;
                }
            },
        ))
        .child(widgets::check_row(
            "wizard-filter-alphas",
            "Alphas",
            d.show_alphas,
            p,
            |s: &mut MainWin| {
                if let Some(d) = create_mut(s) {
                    d.show_alphas = !d.show_alphas;
                }
            },
        ))
        .child(ui::h_separator(p).my(4.0))
        .child(loader_section(d, p));

    row()
        .key("wizard-custom-page")
        .w_full()
        .h_full()
        .min_h(0.0)
        .gap(12.0)
        .child(left)
        .child(right)
}

fn version_type_allowed(d: &CreateInstance, version_type: &str) -> bool {
    match version_type {
        "release" => d.show_releases,
        "snapshot" => d.show_snapshots,
        "old_beta" | "beta" => d.show_betas,
        "old_alpha" | "alpha" => d.show_alphas,
        _ => false,
    }
}

fn version_type_label(version_type: &str) -> String {
    match version_type {
        "release" => "release",
        "snapshot" => "snapshot",
        "old_beta" | "beta" => "beta",
        "old_alpha" | "alpha" => "alpha",
        other => other,
    }
    .to_string()
}

// -- loader selection ---------------------------------------------------------

/// Re-fetch loader versions whenever the kind or Minecraft version changes.
fn refresh_loader(s: &mut MainWin) {
    let (runtime, client, handle) = {
        let shared = state::lock(&s.shared);
        (
            shared.runtime.clone(),
            shared.runtime.downloader.client(),
            s.shared.clone(),
        )
    };
    let Some(d) = create_mut(s) else {
        return;
    };
    let request = if d.loader_kind == LoaderKind::Vanilla {
        None
    } else {
        d.selected_version.clone().map(|minecraft| {
            d.loader_gen += 1;
            (d.loader_gen, d.loader_kind, minecraft)
        })
    };
    let Some((gen, kind, minecraft)) = request else {
        d.loader_request = None;
        d.loader_selected = None;
        *state::slot_lock(&d.loader_slot) = None;
        return;
    };
    d.loader_request = Some((gen, kind, minecraft.clone()));
    let slot = d.loader_slot.clone();
    runtime.spawn(async move {
        let result = match kind {
            LoaderKind::Fabric | LoaderKind::Quilt => {
                let probe = kind.loader("").expect("fabric/quilt loader");
                prism_core::loaders::loader_versions(&client, &probe, &minecraft).await
            }
            LoaderKind::Forge => prism_core::loaders::forge_versions(&client, &minecraft).await,
            LoaderKind::NeoForge => {
                prism_core::loaders::neoforge_versions(&client, &minecraft).await
            }
            LoaderKind::Vanilla => Ok(Vec::new()),
        };
        // Only the newest request may write its result.
        let mut guard = state::slot_lock(&slot);
        if guard.as_ref().map(|(existing, _)| *existing).unwrap_or(0) < gen {
            *guard = Some((gen, result));
        }
        drop(guard);
        state::wake(&handle);
    });
}

fn select_loader(s: &mut MainWin, kind: LoaderKind) {
    if let Some(d) = create_mut(s) {
        if d.loader_kind != kind {
            d.loader_kind = kind;
            d.loader_selected = None;
            d.error = None;
            suggest_custom_name(d);
        }
    }
    refresh_loader(s);
}

fn current_loader_versions(d: &CreateInstance) -> Option<Result<Vec<String>, String>> {
    let request_gen = d.loader_request.as_ref().map(|(gen, _, _)| *gen)?;
    match state::slot_lock(&d.loader_slot).clone() {
        Some((gen, result)) if gen == request_gen => Some(result),
        _ => None,
    }
}

/// The explicit loader choice, or the newest loaded version when the user has
/// not picked one. Mirroring upstream, the first entry is the default.
fn effective_loader_version(d: &CreateInstance) -> Option<String> {
    let versions = current_loader_versions(d)?.ok()?;
    if let Some(selected) = &d.loader_selected {
        if versions.iter().any(|version| version == selected) {
            return Some(selected.clone());
        }
    }
    versions.first().cloned()
}

fn loader_section(d: &CreateInstance, p: &Palette) -> El {
    let mut section = col()
        .key("wizard-loader-section")
        .gap(5.0)
        .child(widgets::section("Mod loader", p));
    for kind in LoaderKind::WIZARD_ORDER {
        section = section.child(widgets::radio_row(
            format!("wizard-loader-{}", kind.label().to_lowercase()),
            kind.label(),
            d.loader_kind == kind,
            p,
            move |s: &mut MainWin| select_loader(s, kind),
        ));
    }

    if d.loader_kind != LoaderKind::Vanilla {
        match current_loader_versions(d) {
            Some(Ok(versions)) if !versions.is_empty() => {
                let effective = effective_loader_version(d);
                let mut list = col().key("wizard-loader-versions").gap(2.0);
                for version in versions.iter().take(100) {
                    let selected = effective.as_deref() == Some(version.as_str());
                    let version_click = version.clone();
                    list = list.child(
                        row()
                            .key(format!("wizard-loader-version-{version}"))
                            .role("button")
                            .label(version.clone())
                            .w_full()
                            .h(23.0)
                            .px(8.0)
                            .center_y()
                            .radius(0.0)
                            .fill(if selected { p.selection } else { rune::Color::TRANSPARENT })
                            .hover_fill(p.hover)
                            .on_press(move |s: &mut MainWin| {
                                if let Some(d) = create_mut(s) {
                                    d.loader_selected = Some(version_click.clone());
                                    d.error = None;
                                }
                            })
                            .child(text(version.clone()).font(type_::BODY).color(p.text)),
                    );
                }
                section = section.child(
                    list.scroll(ScrollSpec::default())
                        .h(92.0)
                        .w_full()
                        .border(1.0, p.border)
                        .radius(0.0),
                );
            }
            Some(Ok(_)) => {
                section = section.child(
                    text("No loader versions found for this Minecraft version.")
                        .font(type_::LABEL)
                        .color(p.muted_text)
                        .wrap(),
                );
            }
            Some(Err(error)) => {
                section = section.child(text(error).font(type_::LABEL).color(p.danger).wrap());
            }
            None => {
                section = section.child(
                    text(if d.selected_version.is_some() {
                        "Loading loaders…"
                    } else {
                        "Select a Minecraft version first."
                    })
                    .font(type_::LABEL)
                    .color(p.secondary_text),
                );
            }
        }
    }
    section
}

// -- Import page ---------------------------------------------------------------

fn import_view(d: &CreateInstance, p: &Palette) -> El {
    col()
        .key("wizard-import-page")
        .w_full()
        .h_full()
        .min_h(0.0)
        .gap(10.0)
        .child(
            text("Local file or link to a direct download:")
                .font(type_::BODY)
                .color(p.text),
        )
        .child(
            row()
                .key("wizard-import-input-row")
                .w_full()
                .gap(8.0)
                .center_y()
                .child(
                    dialogs::field(
                        &d.import_field,
                        "wizard-import-path",
                        "Path or URL",
                        p,
                        rune::edit_access(|s: &mut MainWin| match s.dialog.as_mut() {
                            Some(Dialog::CreateInstance(d)) => &mut d.import_field,
                            _ => unreachable!(),
                        }),
                    )
                    .grow(1.0)
                    .min_w(0.0),
                )
                .child(import_browse_button(p)),
        )
        .child(
            col()
                .key("wizard-import-explanation")
                .grow(1.0)
                .min_h(0.0)
                .center()
                .gap(8.0)
                .child(
                    text("Supported file types")
                        .font(type_::SECTION)
                        .color(p.secondary_text),
                )
                .child(
                    col()
                        .gap(4.0)
                        .items_center()
                        .child(text("CurseForge zip").font(type_::BODY).color(p.text))
                        .child(text("Modrinth mrpack or zip").font(type_::BODY).color(p.text))
                        .child(text("Prism Launcher / MultiMC zip").font(type_::BODY).color(p.text))
                        .child(text("Technic zip").font(type_::BODY).color(p.text)),
                ),
        )
}

/// Browse needs `Tx::open_file`, so it cannot use `ui::button`.
fn import_browse_button(p: &Palette) -> El {
    row()
        .key("wizard-import-browse")
        .role("button")
        .label("Browse…")
        .h(30.0)
        .px(10.0)
        .center()
        .radius(0.0)
        .fill(p.panel)
        .border(1.0, p.border)
        .hover_fill(p.hover)
        .press_fill(p.press)
        .child(text("Browse…").font(type_::LABEL).color(p.text))
        .on_press_tx(|_s: &mut MainWin, tx: &mut rune::Tx| {
            let options = FileDialogOptions {
                title: "Import Instance".into(),
                ..Default::default()
            }
            .filter("Modpacks and instances", &["zip", "mrpack"]);
            tx.open_file(options, |s: &mut MainWin, result, _tx| {
                let Some(d) = create_mut(s) else {
                    return;
                };
                match result {
                    Ok(Some(path)) => {
                        d.import_field.replace_text(path.to_string_lossy().into_owned());
                        d.error = None;
                    }
                    Ok(None) => {}
                    Err(error) => d.error = Some(error.to_string()),
                }
            });
        })
}

// -- icon helpers ----------------------------------------------------------------

/// Icon pixels when the file loads, otherwise the letter fallback tile.
fn icon_visual(
    path: Option<&Path>,
    initial: String,
    s: &MainWin,
    size: f32,
    p: &Palette,
) -> El {
    if let (Some(cache), Some(path)) = (&s.cache, path) {
        if let Ok(bytes) = std::fs::read(path) {
            let image = cache.load_scaled(bytes, size, 2.0);
            return el()
                .size(size, size)
                .radius(0.0)
                .clip_soft(0.0)
                .pixels(image.pixels());
        }
    }
    letter_tile(initial, size, p)
}

fn letter_tile(initial: String, size: f32, p: &Palette) -> El {
    el()
        .size(size, size)
        .radius(0.0)
        .fill(p.success_bg)
        .center()
        .child(text(initial).font(type_::TITLE).color(p.success))
}

fn initial_for(name: &str) -> String {
    name.chars()
        .next()
        .map(|c| c.to_uppercase().to_string())
        .unwrap_or_else(|| "?".to_string())
}

// -- nested icon picker glue ------------------------------------------------------

pub(crate) fn nested_icon_picker(d: &CreateInstance) -> Option<&IconPicker> {
    d.icon_picker.as_ref()
}

pub(crate) fn icon_picker_mut(d: &mut CreateInstance) -> Option<&mut IconPicker> {
    d.icon_picker.as_mut()
}

pub(crate) fn close_icon_picker(d: &mut CreateInstance) {
    d.icon_picker = None;
}

pub(crate) fn confirm_icon_picker(d: &mut CreateInstance, key: String) {
    d.icon_key = key;
    d.icon_customized = true;
    d.icon_picker = None;
}

// -- confirm ----------------------------------------------------------------------

fn external_view(page: Page, p: &Palette) -> El {
    let (product, url, description) = match page {
        Page::Horizon => (
            "Horizon",
            prism_core::horizon::DOWNLOAD_URL,
            "Create a Horizon profile through the official Horizon launcher and link it into Spectra. Horizon owns installation, preparation, accounts and game updates.",
        ),
        Page::Sunrise => (
            "Sunrise",
            prism_core::sunrise::DOWNLOAD_URL,
            "Create a Sunrise profile through the official Sunrise launcher and link it into Spectra. Sunrise owns installation, preparation, accounts and game updates.",
        ),
        _ => unreachable!(),
    };
    col()
        .key(format!("wizard-{}-external", page.key()))
        .w_full()
        .gap(12.0)
        .padding(12.0)
        .child(text(format!("{product} instances are managed by the official {product} launcher.")).font(type_::BODY).color(p.text))
        .child(text(description).font(type_::LABEL).color(p.secondary_text))
        .child(text(format!("Download: {url}")).font(type_::LABEL).color(p.secondary_text))
        .child(text("The launcher executable is found on PATH, or can be configured in Settings.").font(type_::LABEL).color(p.muted_text))
}

fn confirm_external(s: &mut MainWin, page: Page) {
    let (paths, config) = {
        let shared = state::lock(&s.shared);
        (shared.paths.clone(), shared.paths.global_config())
    };
    let (name, group, icon_key) = {
        let Some(d) = create_mut(s) else { return };
        (d.name.text.trim().to_owned(), d.group.text.trim().to_owned(), d.icon_key.clone())
    };
    let settings = prism_core::settings::Settings::load(&config);
    let result = match page {
        Page::Horizon => prism_core::horizon::HorizonLauncher::from_settings(&settings)
            .create(&name)
            .map_err(|error| error.to_string())
            .and_then(|external| prism_core::InstanceList::link_horizon(&paths, external).map_err(|error| error.to_string())),
        Page::Sunrise => prism_core::sunrise::SunriseLauncher::from_settings(&settings)
            .create(&name)
            .map_err(|error| error.to_string())
            .and_then(|external| prism_core::InstanceList::link_sunrise(&paths, external).map_err(|error| error.to_string())),
        _ => unreachable!(),
    };
    match result {
        Ok(mut inst) => {
            inst.icon_key = icon_key;
            let _ = inst.save();
            let mut shared = state::lock(&s.shared);
            if !group.is_empty() {
                shared.instances.groups.set_group(&inst.id, Some(group.as_str()));
                let _ = shared.instances.groups.save(&shared.paths.instances_dir());
            }
            shared.reload_instances();
            shared.selected = Some(inst.id.clone());
            shared.touch();
            drop(shared);
            s.dialog = None;
        }
        Err(error) => {
            if let Some(d) = create_mut(s) {
                d.error = Some(format!("Failed to create linked instance: {error}"));
            }
        }
    }
}


fn confirm_create(s: &mut MainWin) {
    let page = {
        let Some(d) = create_mut(s) else {
            return;
        };
        if d.name.text.trim().is_empty() {
            d.error = Some("Please enter a name.".to_string());
            return;
        }
        d.page
    };
    match page {
        Page::Custom => confirm_custom(s),
        Page::Import => confirm_import(s),
        Page::Ftb | Page::Technic | Page::AtLauncher => {
            if browser::confirm(s, page) {
                s.dialog = None;
            }
        }
        Page::Horizon | Page::Sunrise => confirm_external(s, page),
    }
}

fn confirm_custom(s: &mut MainWin) {
    let paths = state::lock(&s.shared).paths.clone();
    let (name, group, version, loader, icon_key) = {
        let Some(d) = create_mut(s) else {
            return;
        };
        let name = d.name.text.trim().to_owned();
        let group = d.group.text.trim().to_owned();
        let Some(version) = d.selected_version.clone() else {
            d.error = Some("Please select a Minecraft version.".to_string());
            return;
        };
        let loader = if d.loader_kind == LoaderKind::Vanilla {
            None
        } else {
            let Some(loader_version) = effective_loader_version(d) else {
                d.error = Some("Please select a loader version.".to_string());
                return;
            };
            d.loader_kind.loader(&loader_version)
        };
        (name, group, version, loader, d.icon_key.clone())
    };

    match prism_core::InstanceList::create(&paths, &name, &icon_key, &version) {
        Ok(inst) => {
            if let Some(loader) = loader {
                if let Err(error) = prism_core::instance::set_loader(&inst, &loader) {
                    let mut shared = state::lock(&s.shared);
                    shared.toast = Some((
                        format!("Created, but could not set the loader: {error}"),
                        std::time::Instant::now(),
                    ));
                    shared.touch();
                }
            }
            let mut shared = state::lock(&s.shared);
            if !group.is_empty() {
                shared
                    .instances
                    .groups
                    .set_group(&inst.id, Some(group.as_str()));
                let _ = shared
                    .instances
                    .groups
                    .save(&shared.paths.instances_dir());
            }
            shared.reload_instances();
            shared.selected = Some(inst.id.clone());
            shared.touch();
            drop(shared);
            s.dialog = None;
        }
        Err(error) => {
            if let Some(d) = create_mut(s) {
                d.error = Some(format!("Failed to create instance: {error}"));
            }
        }
    }
}

fn confirm_import(s: &mut MainWin) {
    let handle = s.shared.clone();
    let (value, name, group, icon) = {
        let Some(d) = create_mut(s) else {
            return;
        };
        let value = d.import_field.text.trim().to_owned();
        if value.is_empty() {
            d.error = Some("Enter a local file path or direct download link.".to_string());
            return;
        }
        (
            value,
            d.name.text.trim().to_owned(),
            d.group.text.trim().to_owned(),
            browser::icon_override(d),
        )
    };
    s.dialog = None;
    super::import::start_import(&handle, value, Some(name), group, icon);
}
