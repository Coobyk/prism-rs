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
use crate::icons;
use crate::main_window::MainWin;
use crate::state::{self, TaskSlot};
use crate::ui::{self, Palette};
use prism_core::loaders::Loader;
use rune::tok::type_;
use rune::{
    col, el, row, text, text_input, El, FileDialogOptions, ScrollSpec, TextEdit, TextStyle,
};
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

    fn icon(self) -> &'static rune::Icon {
        match self {
            Page::Custom => &icons::WAND,
            Page::Import => &icons::DOWNLOAD,
            Page::Ftb => &icons::PACKAGE,
            Page::Technic => &icons::ROCKET,
            Page::AtLauncher => &icons::FLAME,
            Page::Horizon => &icons::COMPASS,
            Page::Sunrise => &icons::SUN,
        }
    }

    fn tint(self, p: &Palette) -> rune::Color {
        match self {
            Page::Custom => p.accent,
            Page::Import => p.accent_secondary,
            Page::Ftb => ui::accent_for_tag("forge", p),
            Page::Technic => ui::accent_for_tag("neoforge", p),
            Page::AtLauncher => ui::accent_for_tag("fabric", p),
            Page::Horizon => p.badge_horizon,
            Page::Sunrise => p.badge_sunrise,
        }
    }

    fn cta_label(self) -> &'static str {
        match self {
            Page::Custom => "Create Instance",
            Page::Import => "Import Instance",
            Page::Ftb | Page::Technic | Page::AtLauncher => "Install Pack",
            Page::Horizon => "Link Horizon",
            Page::Sunrise => "Link Sunrise",
        }
    }

    fn cta_icon(self) -> &'static rune::Icon {
        match self {
            Page::Custom | Page::Horizon | Page::Sunrise => &icons::SPARKLES,
            Page::Import => &icons::DOWNLOAD,
            Page::Ftb | Page::Technic | Page::AtLauncher => &icons::ROCKET,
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
            LoaderKind::NeoForge => Some(Loader::NeoForge {
                version: version.to_string(),
            }),
            LoaderKind::Forge => Some(Loader::Forge {
                version: version.to_string(),
            }),
            LoaderKind::Fabric => Some(Loader::Fabric {
                version: version.to_string(),
            }),
            LoaderKind::Quilt => Some(Loader::Quilt {
                version: version.to_string(),
            }),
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
        .w(150.0)
        .h_full()
        .padding(7.0)
        .gap(5.0)
        .radius(15.0)
        .fill(p.surface_glass)
        .border(1.0, p.border.alpha(0.68))
        .shadow(
            4.0,
            16.0,
            p.shadow_color.alpha(if p.dark { 0.2 } else { 0.08 }),
        );
    pages = pages.child(
        row()
            .key("wizard-pages-title")
            .w_full()
            .px(7.0)
            .pb(4.0)
            .gap(6.0)
            .center_y()
            .child(rune::icon(&icons::SPARKLES, 13.0).color(p.accent))
            .child(text("Create").font(type_::SECTION).color(p.secondary_text)),
    );
    for page in Page::ALL {
        let selected = d.page == page;
        let tint = page.tint(p);
        let item = ui::nav_pill(
            format!("wizard-page-{}", page.key()),
            page.icon(),
            page.label(),
            selected,
            p,
            move |s: &mut MainWin| {
                if let Some(d) = create_mut(s) {
                    if d.page != page {
                        d.page = page;
                        d.error = None;
                    }
                }
                browser::start_for_page(s, page);
            },
        )
        .w_full()
        .h(33.0);
        pages = pages.child(if selected {
            item.shadow(3.0, 14.0, tint.alpha(if p.dark { 0.28 } else { 0.16 }))
        } else {
            item
        });
    }

    let middle = row()
        .key("wizard-middle")
        .w_full()
        .h(440.0)
        .gap(14.0)
        .child(pages)
        .child(
            col()
                .key("wizard-page-content")
                .grow(1.0)
                .min_w(0.0)
                .h_full()
                .min_h(0.0)
                .gap(9.0)
                .child(
                    row()
                        .key("wizard-page-heading")
                        .w_full()
                        .gap(8.0)
                        .center_y()
                        .child(
                            el().key("wizard-page-heading-icon")
                                .size(29.0, 29.0)
                                .center()
                                .radius(10.0)
                                .fill(d.page.tint(p).alpha(if p.dark { 0.2 } else { 0.12 }))
                                .border(1.0, d.page.tint(p).alpha(0.38))
                                .child(rune::icon(d.page.icon(), 15.0).color(d.page.tint(p))),
                        )
                        .child(text(d.page.label()).font(PAGE_TITLE).color(p.text)),
                )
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
            .child(ui::button(
                "wizard-help",
                "Help",
                p,
                true,
                |_s: &mut MainWin| {
                    let _ = std::process::Command::new("xdg-open")
                        .arg("https://prismlauncher.org/wiki/getting-started/create-instance/")
                        .spawn();
                },
            ))
            .child(el().grow(1.0).min_w(0.0))
            .child(ui::button(
                "wizard-cancel",
                "Cancel",
                p,
                true,
                dialogs::close_dialog,
            ))
            .child(ui::spectral_button(
                "wizard-ok",
                Some(d.page.cta_icon()),
                d.page.cta_label(),
                p,
                can_ok,
                confirm_create,
            )),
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
    let display_name = if d.name.text.trim().is_empty() {
        "New Instance"
    } else {
        d.name.text.trim()
    };
    let icon = if d.icon_key == "default" {
        ui::procedural_instance_art(display_name, "instance", false, 74.0, p)
    } else {
        icon_visual(icon_path.as_deref(), initial_for(&d.name.text), s, 74.0, p)
    };
    let icon_button = row()
        .key("wizard-icon")
        .role("button")
        .label("Choose instance icon")
        .size(88.0, 88.0)
        .center()
        .radius(21.0)
        .fill(p.surface_glass)
        .border(1.0, p.strong_border.alpha(0.72))
        .hover_border(p.accent.alpha(0.78))
        .press_scale(0.96)
        .shadow(4.0, 18.0, p.accent.alpha(if p.dark { 0.2 } else { 0.1 }))
        .on_press(|s: &mut MainWin| {
            let dir = state::lock(&s.shared).paths.icons_dir();
            if let Some(d) = create_mut(s) {
                let initial = initial_for(&d.name.text);
                let selected = d.icon_key.clone();
                d.icon_picker = Some(IconPicker::new_instance(initial, selected, &dir));
            }
        })
        .child(icon);
    let change = row()
        .key("wizard-change-icon-caption")
        .h(19.0)
        .px(8.0)
        .center()
        .gap(4.0)
        .radius(999.0)
        .fill(p.accent.alpha(if p.dark { 0.16 } else { 0.1 }))
        .border(1.0, p.accent.alpha(0.3))
        .child(rune::icon(&icons::WAND, 10.0).color(p.accent))
        .child(text("Change").font(type_::MONO_CAPTION).color(p.accent));
    let icon_column = col()
        .key("wizard-icon-column")
        .w(92.0)
        .center()
        .gap(6.0)
        .child(icon_button)
        .child(change);
    let group = dialogs::field(
        &d.group,
        "wizard-group",
        "No group",
        p,
        rune::edit_access(|s: &mut MainWin| match s.dialog.as_mut() {
            Some(Dialog::CreateInstance(d)) => &mut d.group,
            _ => unreachable!(),
        }),
    )
    .h(38.0)
    .px(11.0)
    .radius(11.0)
    .fill(p.surface_glass)
    .border(1.0, p.border)
    .hover_border(p.accent.alpha(0.44));
    let fields = col()
        .key("wizard-name-group")
        .grow(1.0)
        .min_w(0.0)
        .gap(9.0)
        .child(
            col()
                .key("wizard-title-copy")
                .gap(2.0)
                .child(
                    text("Spectra Creation Studio")
                        .font(type_::SECTION)
                        .color(p.text),
                )
                .child(
                    text("Name your world, choose a home for it, then pick how it begins.")
                        .font(type_::LABEL)
                        .color(p.secondary_text)
                        .wrap(),
                ),
        )
        .child(
            row()
                .key("wizard-name-group-fields")
                .w_full()
                .gap(10.0)
                .child(
                    col()
                        .key("wizard-name-field-block")
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(4.0)
                        .child(text("Name").font(type_::MONO_CAPTION).color(p.muted_text))
                        .child(name_field(d, p).grow(1.0).min_w(0.0)),
                )
                .child(
                    col()
                        .key("wizard-group-field-block")
                        .w(218.0)
                        .gap(4.0)
                        .child(text("Group").font(type_::MONO_CAPTION).color(p.muted_text))
                        .child(group),
                ),
        );
    ui::elevated_card("wizard-studio-header", p)
        .w_full()
        .padding(13.0)
        .radius(18.0)
        .child(
            row()
                .key("wizard-header-row")
                .w_full()
                .gap(14.0)
                .center_y()
                .child(icon_column)
                .child(fields),
        )
}

/// The name field marks automatic suggestions as finished as soon as the user
/// types. Programmatic `replace_text` calls do not fire this callback.
fn name_field(d: &CreateInstance, p: &Palette) -> El {
    text_input(&d.name, type_::BODY)
        .key("wizard-name")
        .single_line()
        .w_full()
        .h(38.0)
        .px(11.0)
        .border(1.0, p.border)
        .hover_border(p.accent.alpha(0.44))
        .fill(p.surface_glass)
        .radius(11.0)
        .placeholder("Instance name", p.muted_text)
        .on_edit(rune::edit_access(|s: &mut MainWin| {
            match s.dialog.as_mut() {
                Some(Dialog::CreateInstance(d)) => &mut d.name,
                _ => unreachable!(),
            }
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
                .h(34.0)
                .px(9.0)
                .gap(8.0)
                .center_y()
                .radius(10.0)
                .fill(if selected {
                    p.accent.alpha(if p.dark { 0.24 } else { 0.13 })
                } else {
                    rune::Color::TRANSPARENT
                })
                .border(
                    1.0,
                    if selected {
                        p.accent.alpha(0.74)
                    } else {
                        rune::Color::TRANSPARENT
                    },
                )
                .hover_fill(p.hover)
                .hover_border(p.accent.alpha(0.36))
                .press_scale(0.985)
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
                .child(if selected {
                    ui::icon_pill_badge(&icons::CHECK, "Selected", p.accent, p)
                } else {
                    ui::pill_badge(
                        version_type_label(version_type),
                        ui::accent_for_tag(version_type_label(version_type).as_str(), p),
                        p,
                    )
                }),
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
                .padding(5.0)
                .fill(p.surface_elevated)
                .border(1.0, p.border.alpha(0.72))
                .radius(13.0)
                .shadow(
                    4.0,
                    16.0,
                    p.shadow_color.alpha(if p.dark { 0.18 } else { 0.07 }),
                ),
        )
        .child(
            dialogs::field(
                &d.version_filter,
                "wizard-version-filter",
                "Search versions…",
                p,
                rune::edit_access(|s: &mut MainWin| match s.dialog.as_mut() {
                    Some(Dialog::CreateInstance(d)) => &mut d.version_filter,
                    _ => unreachable!(),
                }),
            )
            .h(34.0)
            .px(10.0)
            .py(2.0)
            .radius(10.0)
            .fill(p.base)
            .border(1.0, p.border.alpha(0.86))
            .hover_border(p.accent.alpha(0.44)),
        );

    let right = col()
        .key("wizard-custom-right")
        .w(244.0)
        .h_full()
        .min_h(0.0)
        .padding(11.0)
        .gap(9.0)
        .fill(p.surface_glass)
        .border(1.0, p.border.alpha(0.72))
        .radius(14.0)
        .shadow(
            4.0,
            16.0,
            p.shadow_color.alpha(if p.dark { 0.18 } else { 0.07 }),
        )
        .scroll(ScrollSpec::default())
        .child(widgets::section("Version channels", p))
        .child(
            row()
                .key("wizard-filter-chips")
                .w_full()
                .gap(6.0)
                .flex_wrap()
                .child(widgets::tinted_chip(
                    "wizard-filter-releases",
                    "Releases",
                    d.show_releases,
                    p.success,
                    p,
                    |s: &mut MainWin| {
                        if let Some(d) = create_mut(s) {
                            d.show_releases = !d.show_releases;
                        }
                    },
                ))
                .child(widgets::tinted_chip(
                    "wizard-filter-snapshots",
                    "Snapshots",
                    d.show_snapshots,
                    p.accent_secondary,
                    p,
                    |s: &mut MainWin| {
                        if let Some(d) = create_mut(s) {
                            d.show_snapshots = !d.show_snapshots;
                        }
                    },
                ))
                .child(widgets::tinted_chip(
                    "wizard-filter-betas",
                    "Betas",
                    d.show_betas,
                    p.warning,
                    p,
                    |s: &mut MainWin| {
                        if let Some(d) = create_mut(s) {
                            d.show_betas = !d.show_betas;
                        }
                    },
                ))
                .child(widgets::tinted_chip(
                    "wizard-filter-alphas",
                    "Alphas",
                    d.show_alphas,
                    p.accent_tertiary,
                    p,
                    |s: &mut MainWin| {
                        if let Some(d) = create_mut(s) {
                            d.show_alphas = !d.show_alphas;
                        }
                    },
                )),
        )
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
    let mut cards = row()
        .key("wizard-loader-cards")
        .w_full()
        .gap(5.0)
        .flex_wrap();
    for kind in LoaderKind::WIZARD_ORDER {
        let active = d.loader_kind == kind;
        let tag = if kind == LoaderKind::Vanilla {
            "java"
        } else {
            kind.label()
        };
        let tint = ui::accent_for_tag(tag, p);
        let icon = match kind {
            LoaderKind::Vanilla => &icons::GAMEPAD,
            LoaderKind::NeoForge => &icons::ROCKET,
            LoaderKind::Forge => &icons::FLAME,
            LoaderKind::Fabric => &icons::PACKAGE,
            LoaderKind::Quilt => &icons::STAR,
        };
        cards = cards.child(
            col()
                .key(format!("wizard-loader-{}", kind.label().to_lowercase()))
                .role("radio")
                .label(kind.label())
                .checked(active)
                .w(104.0)
                .h(44.0)
                .px(6.0)
                .center()
                .gap(2.0)
                .radius(12.0)
                .fill(if active {
                    tint.alpha(if p.dark { 0.27 } else { 0.16 })
                } else {
                    p.surface_glass
                })
                .border(
                    1.0,
                    if active {
                        tint.alpha(0.84)
                    } else {
                        p.border.alpha(0.74)
                    },
                )
                .hover_fill(tint.alpha(if p.dark { 0.18 } else { 0.1 }))
                .hover_border(tint.alpha(0.58))
                .press_scale(0.96)
                .shadow(
                    2.0,
                    if active { 10.0 } else { 4.0 },
                    if active {
                        tint.alpha(if p.dark { 0.25 } else { 0.14 })
                    } else {
                        p.shadow_color.alpha(0.08)
                    },
                )
                .on_press(move |s: &mut MainWin| select_loader(s, kind))
                .child(rune::icon(icon, 14.0).color(if active { tint } else { p.secondary_text }))
                .child(
                    text(if kind == LoaderKind::Vanilla {
                        "Vanilla"
                    } else {
                        kind.label()
                    })
                    .font(type_::MONO_CAPTION)
                    .color(if active { p.text } else { p.secondary_text }),
                ),
        );
    }
    section = section.child(cards);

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
                            .h(28.0)
                            .px(9.0)
                            .center_y()
                            .radius(999.0)
                            .fill(if selected {
                                p.accent.alpha(if p.dark { 0.24 } else { 0.14 })
                            } else {
                                rune::Color::TRANSPARENT
                            })
                            .border(
                                1.0,
                                if selected {
                                    p.accent.alpha(0.7)
                                } else {
                                    rune::Color::TRANSPARENT
                                },
                            )
                            .hover_fill(p.hover)
                            .press_scale(0.98)
                            .on_press(move |s: &mut MainWin| {
                                if let Some(d) = create_mut(s) {
                                    d.loader_selected = Some(version_click.clone());
                                    d.error = None;
                                }
                            })
                            .child(
                                text(version.clone())
                                    .font(type_::LABEL)
                                    .color(p.text)
                                    .grow(1.0)
                                    .min_w(0.0)
                                    .truncate(),
                            )
                            .child(if selected {
                                ui::pill_badge("Default", p.accent, p)
                            } else {
                                el().size(1.0, 1.0)
                            }),
                    );
                }
                section = section.child(
                    list.scroll(ScrollSpec::default())
                        .h(104.0)
                        .w_full()
                        .padding(4.0)
                        .fill(p.surface_glass)
                        .border(1.0, p.border.alpha(0.72))
                        .radius(11.0),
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
    let source = row()
        .key("wizard-import-input-row")
        .w_full()
        .gap(8.0)
        .center_y()
        .child(
            dialogs::field(
                &d.import_field,
                "wizard-import-path",
                "Path or direct download URL…",
                p,
                rune::edit_access(|s: &mut MainWin| match s.dialog.as_mut() {
                    Some(Dialog::CreateInstance(d)) => &mut d.import_field,
                    _ => unreachable!(),
                }),
            )
            .h(38.0)
            .px(11.0)
            .radius(11.0)
            .fill(p.surface_glass)
            .grow(1.0)
            .min_w(0.0),
        )
        .child(import_browse_button(p));
    let formats = row()
        .key("wizard-import-format-pills")
        .gap(7.0)
        .center_y()
        .flex_wrap()
        .child(ui::icon_pill_badge(
            &icons::PACKAGE,
            ".zip",
            p.accent_secondary,
            p,
        ))
        .child(ui::icon_pill_badge(&icons::PACKAGE, ".mrpack", p.accent, p))
        .child(ui::icon_pill_badge(
            &icons::DOWNLOAD,
            "URL",
            p.accent_tertiary,
            p,
        ));
    let dropzone = ui::elevated_card("wizard-import-dropzone", p)
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .padding(18.0)
        .center()
        .gap(10.0)
        .child(
            el().key("wizard-import-hero")
                .size(68.0, 68.0)
                .center()
                .radius(21.0)
                .fill(p.accent_secondary.alpha(if p.dark { 0.18 } else { 0.11 }))
                .border(1.0, p.accent_secondary.alpha(0.36))
                .shadow(4.0, 18.0, p.accent_secondary.alpha(if p.dark { 0.22 } else { 0.12 }))
                .child(rune::icon(&icons::DOWNLOAD, 30.0).color(p.accent_secondary)),
        )
        .child(text("Bring a pack from anywhere").font(type_::TITLE).color(p.text))
        .child(
            text("Choose a local archive or paste a direct link. Spectra will inspect the format, import the instance, and keep its metadata tidy.")
                .font(type_::BODY)
                .color(p.secondary_text)
                .wrap(),
        )
        .child(formats)
        .child(
            text("CurseForge, Modrinth, Prism Launcher / MultiMC and Technic archives are supported.")
                .font(type_::MONO_CAPTION)
                .color(p.muted_text)
                .wrap(),
        );
    col()
        .key("wizard-import-page")
        .w_full()
        .h_full()
        .min_h(0.0)
        .gap(11.0)
        .child(source)
        .child(dropzone)
}

/// Browse needs `Tx::open_file`, so it cannot use `ui::button`.
fn import_browse_button(p: &Palette) -> El {
    ui::spectral_button_tx(
        "wizard-import-browse",
        Some(&icons::FOLDER),
        "Browse…",
        p,
        true,
        |_s: &mut MainWin, tx: &mut rune::Tx| {
            let options = FileDialogOptions {
                title: "Import Instance".into(),
                ..Default::default()
            }
            .filter("Modpacks and instances", &["zip", "mrpack"]);
            tx.open_file(options, |s: &mut MainWin, result, _tx| {
                let Some(d) = create_mut(s) else { return };
                match result {
                    Ok(Some(path)) => {
                        d.import_field
                            .replace_text(path.to_string_lossy().into_owned());
                        d.error = None;
                    }
                    Ok(None) => {}
                    Err(error) => d.error = Some(error.to_string()),
                }
            });
        },
    )
}

// -- icon helpers ----------------------------------------------------------------

/// Icon pixels when the file loads, otherwise the letter fallback tile.
fn icon_visual(path: Option<&Path>, initial: String, s: &MainWin, size: f32, p: &Palette) -> El {
    if let (Some(cache), Some(path)) = (&s.cache, path) {
        if let Ok(bytes) = std::fs::read(path) {
            let image = cache.load_scaled(bytes, size, 2.0);
            return el()
                .size(size, size)
                .radius(18.0)
                .clip_rounded(18.0)
                .pixels(image.pixels());
        }
    }
    letter_tile(initial, size, p)
}

fn letter_tile(initial: String, size: f32, p: &Palette) -> El {
    el().size(size, size)
        .radius((size * 0.24).clamp(8.0, 18.0))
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
    let (product, url, description, icon, tint) = match page {
        Page::Horizon => (
            "Horizon",
            prism_core::horizon::DOWNLOAD_URL,
            "Horizon owns installation, preparation, accounts and game updates. Spectra creates an official external profile and links it beside your instances without copying or modifying the Horizon install.",
            &icons::COMPASS,
            p.badge_horizon,
        ),
        Page::Sunrise => (
            "Sunrise",
            prism_core::sunrise::DOWNLOAD_URL,
            "Sunrise owns installation, preparation, accounts and game updates. Spectra creates an official external profile and links it beside your instances without copying or modifying the Sunrise install.",
            &icons::SUN,
            p.badge_sunrise,
        ),
        _ => unreachable!(),
    };
    let card = ui::elevated_card(format!("wizard-{}-feature", page.key()), p)
        .w_full()
        .padding(18.0)
        .gap(12.0)
        .border(1.0, tint.alpha(0.42))
        .shadow(7.0, 24.0, tint.alpha(if p.dark { 0.2 } else { 0.1 }))
        .child(
            row()
                .key(format!("wizard-{}-hero", page.key()))
                .w_full()
                .gap(13.0)
                .center_y()
                .child(
                    el().key(format!("wizard-{}-hero-icon", page.key()))
                        .size(64.0, 64.0)
                        .center()
                        .radius(19.0)
                        .fill(tint.alpha(if p.dark { 0.22 } else { 0.13 }))
                        .border(1.0, tint.alpha(0.46))
                        .shadow(3.0, 16.0, tint.alpha(if p.dark { 0.3 } else { 0.16 }))
                        .child(rune::icon(icon, 30.0).color(tint)),
                )
                .child(
                    col()
                        .key(format!("wizard-{}-hero-copy", page.key()))
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(4.0)
                        .child(text(format!("Link a {product} profile")).font(type_::TITLE).color(p.text))
                        .child(
                            text(format!("A joyful bridge into the {product} ecosystem — no copying, no invasive install."))
                                .font(type_::BODY)
                                .color(p.secondary_text)
                                .wrap(),
                        ),
                ),
        )
        .child(
            row()
                .key(format!("wizard-{}-badges", page.key()))
                .gap(7.0)
                .flex_wrap()
                .child(ui::icon_pill_badge(&icons::SPARKLES, "External Profile", tint, p))
                .child(ui::icon_pill_badge(&icons::CHECK, "Non-destructive Link", p.success, p)),
        )
        .child(text(description).font(type_::BODY).color(p.text).wrap())
        .child(
            col()
                .key(format!("wizard-{}-download-card", page.key()))
                .w_full()
                .padding(10.0)
                .gap(5.0)
                .radius(11.0)
                .fill(tint.alpha(if p.dark { 0.12 } else { 0.07 }))
                .border(1.0, tint.alpha(0.28))
                .child(text("Official launcher").font(type_::SECTION).color(p.secondary_text))
                .child(text(url).font(type_::LABEL).color(tint).wrap())
                .child(
                    text("The executable is discovered on PATH, or can be configured in Settings.")
                        .font(type_::MONO_CAPTION)
                        .color(p.muted_text)
                        .wrap(),
                ),
        );
    col()
        .key(format!("wizard-{}-external", page.key()))
        .w_full()
        .h_full()
        .min_h(0.0)
        .center()
        .padding(10.0)
        .child(card)
}

fn confirm_external(s: &mut MainWin, page: Page) {
    let (paths, config) = {
        let shared = state::lock(&s.shared);
        (shared.paths.clone(), shared.paths.global_config())
    };
    let (name, group, icon_key) = {
        let Some(d) = create_mut(s) else { return };
        (
            d.name.text.trim().to_owned(),
            d.group.text.trim().to_owned(),
            d.icon_key.clone(),
        )
    };
    let settings = prism_core::settings::Settings::load(&config);
    let result = match page {
        Page::Horizon => prism_core::horizon::HorizonLauncher::from_settings(&settings)
            .create(&name)
            .map_err(|error| error.to_string())
            .and_then(|external| {
                prism_core::InstanceList::link_horizon(&paths, external)
                    .map_err(|error| error.to_string())
            }),
        Page::Sunrise => prism_core::sunrise::SunriseLauncher::from_settings(&settings)
            .create(&name)
            .map_err(|error| error.to_string())
            .and_then(|external| {
                prism_core::InstanceList::link_sunrise(&paths, external)
                    .map_err(|error| error.to_string())
            }),
        _ => unreachable!(),
    };
    match result {
        Ok(mut inst) => {
            inst.icon_key = icon_key;
            let _ = inst.save();
            let mut shared = state::lock(&s.shared);
            if !group.is_empty() {
                shared
                    .instances
                    .groups
                    .set_group(&inst.id, Some(group.as_str()));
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
