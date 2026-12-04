//! Global settings window (memory, Java, window size, proxy, API keys,
//! appearance, external tools, language). Ported from `legacy/settings_window.rs`
//! and `legacy/external_tools_page.rs`.

use crate::i18n::Locale;
use crate::spectra_theme::SpectraPreset;
use crate::state::{self, SharedHandle};
use crate::ui::{self, Palette};
use prism_core::horizon::LAUNCHER_PATH_SETTING;
use prism_core::net::ProxyMode;
use prism_core::settings::{ApiKey, Settings};
use prism_core::sunrise::LAUNCHER_PATH_SETTING as SUNRISE_LAUNCHER_PATH_SETTING;
use prism_core::tools::Tool;
use rune::tok::type_;
use rune::{col, el, row, text, text_input, AppSpec, Cx, El, ScrollSpec, TextEdit, Tx, Waker};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Page {
    General,
    Proxy,
    ApiKeys,
    Appearance,
    Tools,
    Language,
}

const PAGES: &[(Page, &str)] = &[
    (Page::General, "General & Java"),
    (Page::Proxy, "Proxy"),
    (Page::ApiKeys, "API Keys"),
    (Page::Appearance, "Appearance"),
    (Page::Tools, "External Tools"),
    (Page::Language, "Language"),
];

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SelectKey {
    Theme,
    IconTheme,
    Language,
}

/// One option of a select: the displayed title and the value it maps to.
#[derive(Clone)]
pub struct Choice<V> {
    title: String,
    value: V,
}

pub struct SettingsWin {
    pub shared: SharedHandle,
    pub last_revision: u64,
    pub page: Page,
    pub status: String,
    pub open_select: Option<SelectKey>,
    // General
    pub min_mem: TextEdit,
    pub max_mem: TextEdit,
    pub java_path: TextEdit,
    pub jvm_args: TextEdit,
    pub horizon_path: TextEdit,
    pub sunrise_path: TextEdit,
    pub win_width: TextEdit,
    pub win_height: TextEdit,
    // Proxy
    pub proxy_mode: ProxyMode,
    pub proxy_address: TextEdit,
    pub proxy_port: TextEdit,
    pub proxy_user: TextEdit,
    pub proxy_password: TextEdit,
    // API keys
    pub curseforge_key: TextEdit,
    pub imgur_id: TextEdit,
    // External tools (one field per `Tool::ALL` entry)
    pub tools: Vec<TextEdit>,
    pub tool_results: Vec<String>,
    pub detected_java: String,
    // Select option lists and the persisted theme ids, refreshed by `reload_choices`.
    pub theme_choices: Vec<Choice<String>>,
    pub icon_choices: Vec<Choice<String>>,
    pub language_choices: Vec<Choice<Option<Locale>>>,
    pub theme_id: String,
    pub icon_id: String,
    pub theme_warnings: Vec<String>,
}

fn field(value: String) -> TextEdit {
    TextEdit::new(value)
}

fn secure_field(value: String) -> TextEdit {
    TextEdit::new(value).secure()
}

impl SettingsWin {
    pub fn new(shared: SharedHandle) -> SettingsWin {
        let cfg = {
            let shared = state::lock(&shared);
            Settings::load(&shared.paths.global_config())
        };
        let get = |key: &str, default: &str| cfg.get_or(key, default);
        let mut win = SettingsWin {
            shared,
            last_revision: 0,
            page: Page::General,
            status: String::new(),
            open_select: None,
            min_mem: field(get("MinMemAlloc", "512")),
            max_mem: field(get("MaxMemAlloc", "4096")),
            java_path: field(get("JavaPath", "")),
            jvm_args: field(get("JvmArgs", "")),
            horizon_path: field(get(LAUNCHER_PATH_SETTING, "")),
            sunrise_path: field(get(SUNRISE_LAUNCHER_PATH_SETTING, "")),
            win_width: field(get("MinecraftWinWidth", "854")),
            win_height: field(get("MinecraftWinHeight", "480")),
            proxy_mode: ProxyMode::from_settings(&cfg),
            proxy_address: field(
                cfg.get("ProxyAddr")
                    .or_else(|| cfg.get("ProxyHostName"))
                    .unwrap_or("127.0.0.1")
                    .to_owned(),
            ),
            proxy_port: field(get("ProxyPort", "8080")),
            proxy_user: secure_field(get("ProxyUser", "")),
            proxy_password: secure_field(get("ProxyPass", "")),
            curseforge_key: secure_field(get(ApiKey::CurseForge.setting(), "")),
            imgur_id: secure_field(get(ApiKey::Imgur.setting(), "")),
            tools: Tool::ALL
                .iter()
                .map(|tool| field(tool.path(&cfg).to_string_lossy().into_owned()))
                .collect(),
            tool_results: vec![String::new(); Tool::ALL.len()],
            detected_java: prism_core::java::find_java()
                .map(|p| p.display().to_string())
                .unwrap_or_default(),
            theme_choices: Vec::new(),
            icon_choices: Vec::new(),
            language_choices: Vec::new(),
            theme_id: String::new(),
            icon_id: String::new(),
            theme_warnings: Vec::new(),
        };
        win.reload_choices();
        win
    }

    fn setup(s: &mut SettingsWin, waker: Waker) {
        state::lock(&s.shared).register_waker(waker);
    }

    fn poll(s: &mut SettingsWin, _clock: f64, _tx: &mut Tx) -> bool {
        let revision = state::lock(&s.shared).revision;
        let changed = revision != s.last_revision;
        s.last_revision = revision;
        changed
    }

    /// Rebuild the select option lists and persisted theme ids (theme catalog,
    /// icon themes, saved settings, locales).
    fn reload_choices(&mut self) {
        let (paths, locale) = {
            let shared = state::lock(&self.shared);
            (shared.paths.clone(), shared.locale)
        };
        let catalog = prism_core::themes::ThemeCatalog::load(&paths);
        self.theme_warnings = catalog.warnings.clone();
        let cfg = Settings::load(&paths.global_config());
        self.theme_id = cfg.get("ApplicationTheme").unwrap_or("system").to_owned();
        self.icon_id = cfg.get("IconTheme").unwrap_or("default").to_owned();
        self.theme_choices = catalog
            .applications
            .iter()
            .map(|t| Choice {
                title: t.name.clone(),
                value: t.id.clone(),
            })
            .collect();
        self.icon_choices = std::iter::once(Choice {
            title: "Default".to_owned(),
            value: "default".to_owned(),
        })
        .chain(catalog.icons.iter().map(|t| Choice {
            title: t.name.clone(),
            value: t.id.clone(),
        }))
        .collect();
        let system = Locale::resolve(None);
        self.language_choices = std::iter::once(Choice {
            title: locale
                .format("System default ({0})", &[system.native_name()])
                .to_owned(),
            value: None,
        })
        .chain(Locale::ALL.into_iter().map(|l| Choice {
            title: l.native_name().to_owned(),
            value: Some(l),
        }))
        .collect();
    }

    fn value(edit: &TextEdit) -> String {
        edit.text.trim().to_owned()
    }

    fn apply(&mut self) {
        self.status = match self.save() {
            Ok(()) => {
                let locale = state::lock(&self.shared).locale;
                locale.text("Settings saved.").to_owned()
            }
            Err(error) => error,
        };
    }

    fn save(&self) -> Result<(), String> {
        let (paths, locale, runtime) = {
            let shared = state::lock(&self.shared);
            (shared.paths.clone(), shared.locale, shared.runtime.clone())
        };
        let config_path = paths.global_config();
        let mut cfg = Settings::load(&config_path);
        match self.page {
            Page::Appearance | Page::Language => return Ok(()),
            Page::Tools => {
                for (tool, field) in Tool::ALL.iter().zip(&self.tools) {
                    cfg.set(tool.key(), Self::value(field));
                }
            }
            Page::General => {
                let args = Self::value(&self.jvm_args);
                prism_core::launch::split_args(&args)
                    .map_err(|err| locale.format("Invalid JVM arguments: {0}", &[&err]))?;
                for (key, field) in [
                    ("MinMemAlloc", &self.min_mem),
                    ("MaxMemAlloc", &self.max_mem),
                    ("JavaPath", &self.java_path),
                    ("MinecraftWinWidth", &self.win_width),
                    ("MinecraftWinHeight", &self.win_height),
                    (LAUNCHER_PATH_SETTING, &self.horizon_path),
                    (SUNRISE_LAUNCHER_PATH_SETTING, &self.sunrise_path),
                ] {
                    cfg.set(key, Self::value(field));
                }
                cfg.set("JvmArgs", args);
            }
            Page::Proxy => {
                cfg.set("ProxyType", self.proxy_mode.config_value());
                for (key, field) in [
                    ("ProxyAddr", &self.proxy_address),
                    ("ProxyPort", &self.proxy_port),
                    ("ProxyUser", &self.proxy_user),
                ] {
                    cfg.set(key, Self::value(field));
                }
                let password = self.proxy_password.text.clone();
                if password.is_empty() {
                    cfg.ini.remove("ProxyPass");
                } else {
                    cfg.set("ProxyPass", password);
                }
                let result = runtime.downloader.update_proxy(&cfg, &config_path);
                if result.is_ok() {
                    state::wake(&self.shared);
                }
                return result;
            }
            Page::ApiKeys => {
                for (key, label, field) in [
                    (
                        ApiKey::CurseForge,
                        "CurseForge API key",
                        &self.curseforge_key,
                    ),
                    (ApiKey::Imgur, "Imgur client ID", &self.imgur_id),
                ] {
                    let secret = Self::value(field);
                    if secret.is_empty() {
                        cfg.ini.remove(key.setting());
                    } else if key.is_valid(&secret) {
                        cfg.set(key.setting(), secret);
                    } else {
                        return Err(locale.format("Enter a valid {0}.", &[locale.text(label)]));
                    }
                }
            }
        }
        cfg.save(&config_path)
            .map_err(|error| locale.format("Save failed: {0}", &[&error.to_string()]))?;
        if self.page == Page::ApiKeys {
            let configured = ApiKey::CurseForge.configured(&cfg).is_some();
            let mut shared = state::lock(&self.shared);
            shared.curseforge_configured = configured;
            shared.touch();
        }
        state::wake(&self.shared);
        Ok(())
    }

    fn select_language(&mut self, selection: Option<Locale>) {
        let path = state::lock(&self.shared).paths.global_config();
        self.status = match Locale::save_selection(selection, &path) {
            Ok(()) => {
                let mut shared = state::lock(&self.shared);
                shared.locale = selection.unwrap_or_else(|| Locale::resolve(None));
                shared.language_override = selection;
                shared.touch();
                shared.wake_all();
                String::new()
            }
            Err(error) => {
                let shared = state::lock(&self.shared);
                shared
                    .locale
                    .format("Save failed: {0}", &[&error.to_string()])
            }
        };
        self.reload_choices();
    }

    fn select_theme(&mut self, key: SelectKey, id: String) {
        let ini_key = if key == SelectKey::IconTheme {
            "IconTheme"
        } else {
            "ApplicationTheme"
        };
        let (paths, locale) = {
            let shared = state::lock(&self.shared);
            (shared.paths.clone(), shared.locale)
        };
        let config_path = paths.global_config();
        let mut cfg = Settings::load(&config_path);
        cfg.set(ini_key, id);
        self.status = match cfg.save(&config_path) {
            Ok(()) => {
                if key == SelectKey::IconTheme {
                    self.icon_id = cfg.get("IconTheme").unwrap_or("default").to_owned();
                } else {
                    self.theme_id = cfg.get("ApplicationTheme").unwrap_or("system").to_owned();
                }
                state::lock(&self.shared).touch();
                state::wake(&self.shared);
                locale.text("Appearance saved.").to_owned()
            }
            Err(error) => locale.format("Save failed: {0}", &[&error.to_string()]),
        };
    }

    fn select_spectra_preset(&mut self, preset: SpectraPreset) {
        let paths = state::lock(&self.shared).paths.clone();
        self.status = match preset.save(&paths) {
            Ok(()) => {
                let config_path = paths.global_config();
                let mut cfg = Settings::load(&config_path);
                let custom_legacy = cfg.get("ApplicationTheme").is_some_and(|name| {
                    !matches!(name, "" | "system" | "dark" | "bright" | "light")
                });
                let reset_legacy = if custom_legacy {
                    cfg.set("ApplicationTheme", "system");
                    cfg.save(&config_path)
                } else {
                    Ok(())
                };
                match reset_legacy {
                    Ok(()) => {
                        if custom_legacy {
                            self.theme_id = "system".to_owned();
                        }
                        let locale = {
                            let mut shared = state::lock(&self.shared);
                            shared.touch();
                            shared.wake_all();
                            shared.locale
                        };
                        locale.format("{0} preset applied.", &[preset.label()])
                    }
                    Err(error) => {
                        let locale = state::lock(&self.shared).locale;
                        locale.format("Save failed: {0}", &[&error.to_string()])
                    }
                }
            }
            Err(error) => {
                let locale = state::lock(&self.shared).locale;
                locale.format("Save failed: {0}", &[error.as_str()])
            }
        };
    }

    fn select_appearance_mode(&mut self, mode: &'static str) {
        self.select_theme(SelectKey::Theme, mode.to_owned());
    }

    fn open_theme_folder(&mut self, icons: bool) {
        let (path, locale) = {
            let shared = state::lock(&self.shared);
            let path = if icons {
                shared.paths.icon_themes_dir()
            } else {
                shared.paths.themes_dir()
            };
            (path, shared.locale)
        };
        self.status = match std::fs::create_dir_all(&path).and_then(|_| open_folder(&path)) {
            Ok(()) => String::new(),
            Err(e) => locale.format("Could not open folder: {0}", &[&e.to_string()]),
        };
    }
}

/// Open `path` in the system file manager (mirrors legacy `datapacks_page::open_folder`).
fn open_folder(path: &std::path::Path) -> std::io::Result<()> {
    #[cfg(target_os = "windows")]
    let command = "explorer";
    #[cfg(target_os = "macos")]
    let command = "open";
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let command = "xdg-open";
    let mut child = std::process::Command::new(command).arg(path).spawn()?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

pub fn open(shared: &SharedHandle) {
    let shared2 = shared.clone();
    let spec = AppSpec {
        setup: Some(SettingsWin::setup),
        poll: Some(SettingsWin::poll),
        ..AppSpec::new("Settings", (760.0, 560.0), || unreachable!(), view)
    };
    let app = rune::App::new(spec).init(move || SettingsWin::new(shared2));
    rune::open_window(rune::WindowSpec::from_app("settings", app));
}

/// A labelled single-line text field row: 220pt label + 280pt input.
fn text_row(
    key: &str,
    label: &str,
    placeholder: &str,
    edit: &TextEdit,
    on_edit: impl for<'a> Fn(&'a mut SettingsWin) -> &'a mut TextEdit + 'static,
    p: &Palette,
) -> El {
    row()
        .key(format!("row-{key}"))
        .w_full()
        .gap(10.0)
        .center_y()
        .child(
            text(label.to_owned())
                .w(150.0)
                .shrink()
                .font(type_::LABEL)
                .color(p.secondary_text)
                .truncate(),
        )
        .child(
            el().grow(1.0).min_w(0.0).child(
                text_input(edit, type_::BODY)
                    .key(format!("input-{key}"))
                    .single_line()
                    .w_full()
                    .h(30.0)
                    .px(7.0)
                    .fill(p.base)
                    .border(1.0, p.border)
                    .radius(8.0)
                    .color(p.text)
                    .placeholder(placeholder.to_owned(), p.muted_text)
                    .on_edit(on_edit),
            ),
        )
}

/// A read-only labelled line (e.g. "Detected Java: ...").
fn info_row(key: &str, label: &str, value: String, p: &Palette) -> El {
    row()
        .key(format!("info-{key}"))
        .w_full()
        .gap(12.0)
        .center_y()
        .child(
            text(label.to_owned())
                .w(150.0)
                .shrink()
                .font(type_::LABEL)
                .color(p.secondary_text),
        )
        .child(text(value).font(type_::BODY).color(p.text).truncate())
}

fn hint(text_value: String, p: &Palette) -> El {
    text(text_value).font(type_::LABEL).color(p.secondary_text)
}

fn section_card(
    key: impl Into<String>,
    title: String,
    subtitle: String,
    badges: Vec<El>,
    body: El,
    p: &Palette,
) -> El {
    let key = key.into();
    let mut header = row()
        .key(format!("{key}-header"))
        .w_full()
        .gap(8.0)
        .center_y()
        .child(
            col()
                .key(format!("{key}-heading"))
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(text(title).font(type_::SECTION).color(p.text).truncate())
                .child(text(subtitle).font(type_::LABEL).color(p.secondary_text)),
        );
    for badge in badges {
        header = header.child(badge);
    }
    ui::elevated_card(key, p)
        .w_full()
        .padding(14.0)
        .gap(10.0)
        .child(header)
        .child(body)
}

fn appearance_mode_active(theme_id: &str, mode: &str) -> bool {
    match mode {
        "bright" => matches!(theme_id, "bright" | "light"),
        "dark" => theme_id == "dark",
        "system" => matches!(theme_id, "" | "system"),
        _ => false,
    }
}

/// A rune-kit select bound to one of the window's option lists.
fn select_row<V: Clone + 'static>(
    s: &SettingsWin,
    kit: &rune_kit::Kit,
    layer: &mut Vec<El>,
    sel: SelectKey,
    label: &str,
    choices: &[Choice<V>],
    current: Option<&str>,
    on_choose: impl Fn(&mut SettingsWin, &Choice<V>, &mut Tx) + Clone + 'static,
    p: &Palette,
) -> El {
    let options: Vec<String> = choices.iter().map(|c| c.title.clone()).collect();
    let values = choices.to_vec();
    let open = s.open_select == Some(sel);
    let select = rune_kit::Select::new(format!("select-{label}"), &options)
        .appearance(rune_kit::SelectAppearance::Field)
        .fill()
        .menu_width(280.0)
        .label(label.to_owned())
        .current(current)
        .open(open)
        .on_toggle(move |s: &mut SettingsWin| {
            s.open_select = if s.open_select == Some(sel) {
                None
            } else {
                Some(sel)
            };
        })
        .on_close(move |s: &mut SettingsWin| {
            if s.open_select == Some(sel) {
                s.open_select = None;
            }
        })
        .on_choose(move |s: &mut SettingsWin, picked: &str, tx: &mut Tx| {
            if let Some(index) = values.iter().position(|c| c.title == picked) {
                on_choose(s, &values[index], tx);
            }
            s.open_select = None;
        });
    row()
        .key(format!("select-row-{label}"))
        .w_full()
        .gap(12.0)
        .center_y()
        .child(
            text(label.to_owned())
                .w(150.0)
                .shrink()
                .font(type_::LABEL)
                .color(p.secondary_text),
        )
        .child(el().grow(1.0).min_w(0.0).child(select.build(kit, layer)))
}

fn page_button(page: Page, label: &str, selected: bool, p: &Palette) -> El {
    let icon = match page {
        Page::General => &crate::icons::SLIDERS,
        Page::Proxy => &crate::icons::GLOBE,
        Page::ApiKeys => &crate::icons::STAR,
        Page::Appearance => &crate::icons::PALETTE,
        Page::Tools => &crate::icons::WAND,
        Page::Language => &crate::icons::COMPASS,
    };
    row()
        .key(format!("page-slot-{label}"))
        .w_full()
        .child(ui::nav_pill(
            format!("page-{label}"),
            icon,
            label.to_owned(),
            selected,
            p,
            move |s: &mut SettingsWin| {
                s.page = page;
                s.status.clear();
            },
        ))
}

/// A small action button that needs the event `Tx` (file dialogs, clipboard).
fn tx_button(
    key: &'static str,
    label: String,
    p: &Palette,
    enabled: bool,
    on_press: impl Fn(&mut SettingsWin, &mut Tx) + 'static,
) -> El {
    let mut b = row()
        .key(key)
        .role("button")
        .label(label.clone())
        .h(28.0)
        .px(10.0)
        .center()
        .radius(6.0)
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
            .on_press_tx(on_press);
    } else {
        b = b.fill(p.panel.alpha(0.5)).border(1.0, p.border.alpha(0.5));
    }
    b
}

fn proxy_mode_button(mode: ProxyMode, label: &str, selected: bool, p: &Palette) -> El {
    let icon = match mode {
        ProxyMode::System => &crate::icons::SETTINGS,
        ProxyMode::Direct => &crate::icons::X,
        ProxyMode::Http => &crate::icons::GLOBE,
        ProxyMode::Socks5 => &crate::icons::SERVER,
    };
    ui::nav_pill(
        format!("proxy-{label}"),
        icon,
        label.to_owned(),
        selected,
        p,
        move |s: &mut SettingsWin| {
            s.proxy_mode = mode;
            s.status.clear();
        },
    )
}

fn general_page(s: &SettingsWin, locale: Locale, p: &Palette) -> El {
    let minecraft = col()
        .key("general-minecraft-fields")
        .w_full()
        .gap(8.0)
        .child(text_row(
            "min-mem",
            locale.text("Minimum memory (MB)"),
            locale.text("512"),
            &s.min_mem,
            |s: &mut SettingsWin| &mut s.min_mem,
            p,
        ))
        .child(text_row(
            "max-mem",
            locale.text("Maximum memory (MB)"),
            locale.text("4096"),
            &s.max_mem,
            |s: &mut SettingsWin| &mut s.max_mem,
            p,
        ))
        .child(text_row(
            "win-width",
            locale.text("Window width"),
            locale.text("854"),
            &s.win_width,
            |s: &mut SettingsWin| &mut s.win_width,
            p,
        ))
        .child(text_row(
            "win-height",
            locale.text("Window height"),
            locale.text("480"),
            &s.win_height,
            |s: &mut SettingsWin| &mut s.win_height,
            p,
        ));

    let java_badge = if s.detected_java.is_empty() {
        ui::icon_pill_badge(
            &crate::icons::WARNING,
            locale.text("Java not found"),
            p.warning,
            p,
        )
    } else {
        ui::icon_pill_badge(
            &crate::icons::CHECK,
            locale.text("Java detected"),
            p.success,
            p,
        )
    };
    let detected = if s.detected_java.is_empty() {
        locale.text("not found").to_owned()
    } else {
        s.detected_java.clone()
    };
    let java = col()
        .key("general-java-fields")
        .w_full()
        .gap(8.0)
        .child(text_row(
            "java-path",
            locale.text("Java path"),
            locale.text("(auto-detect)"),
            &s.java_path,
            |s: &mut SettingsWin| &mut s.java_path,
            p,
        ))
        .child(info_row(
            "detected-java",
            locale.text("Detected Java"),
            detected,
            p,
        ))
        .child(text_row(
            "jvm-args",
            locale.text("Global JVM arguments"),
            locale.text("e.g. -Dexample=value"),
            &s.jvm_args,
            |s: &mut SettingsWin| &mut s.jvm_args,
            p,
        ))
        .child(hint(
            locale
                .text("Used unless an instance overrides Java arguments.")
                .to_owned(),
            p,
        ));

    let companions = col()
        .key("general-companion-fields")
        .w_full()
        .gap(8.0)
        .child(text_row(
            "horizon-path",
            locale.text("Horizon launcher path"),
            locale.text("(find on PATH)"),
            &s.horizon_path,
            |s: &mut SettingsWin| &mut s.horizon_path,
            p,
        ))
        .child(text_row(
            "sunrise-path",
            locale.text("Sunrise launcher path"),
            locale.text("(find on PATH)"),
            &s.sunrise_path,
            |s: &mut SettingsWin| &mut s.sunrise_path,
            p,
        ));

    col()
        .key("page-general")
        .w_full()
        .gap(12.0)
        .child(section_card(
            "general-minecraft",
            locale.text("Minecraft").to_owned(),
            locale
                .text("Memory and window defaults for newly launched instances.")
                .to_owned(),
            vec![ui::pill_badge(
                locale.text("Launch defaults"),
                p.accent_secondary,
                p,
            )],
            minecraft,
            p,
        ))
        .child(section_card(
            "general-java",
            locale.text("Java").to_owned(),
            locale
                .text("Runtime discovery and global JVM arguments.")
                .to_owned(),
            vec![java_badge],
            java,
            p,
        ))
        .child(section_card(
            "general-companion-launchers",
            locale.text("Companion launchers").to_owned(),
            locale
                .text("Optional Horizon and Sunrise executables used by external instances.")
                .to_owned(),
            vec![ui::pill_badge(
                locale.text("Optional integrations"),
                p.accent_tertiary,
                p,
            )],
            companions,
            p,
        ))
}

fn proxy_page(s: &SettingsWin, locale: Locale, p: &Palette) -> El {
    let manual = matches!(s.proxy_mode, ProxyMode::Http | ProxyMode::Socks5);
    let mut modes = row().key("proxy-modes").w_full().flex_wrap().gap(8.0);
    for (mode, name) in [
        (ProxyMode::System, "System"),
        (ProxyMode::Direct, "No proxy"),
        (ProxyMode::Http, "HTTP"),
        (ProxyMode::Socks5, "SOCKS5"),
    ] {
        modes = modes.child(proxy_mode_button(
            mode,
            locale.text(name),
            s.proxy_mode == mode,
            p,
        ));
    }
    let connection = col()
        .key("proxy-connection-body")
        .w_full()
        .gap(8.0)
        .child(modes)
        .child(hint(
            locale
                .text("Applies to new launcher requests. Minecraft uses its own network settings.")
                .to_owned(),
            p,
        ));

    let mut body = col()
        .key("page-proxy")
        .w_full()
        .gap(12.0)
        .child(section_card(
            "proxy-connection",
            locale.text("Launcher HTTP proxy").to_owned(),
            locale
                .text("Routing for launcher downloads and metadata requests.")
                .to_owned(),
            vec![ui::icon_pill_badge(
                &crate::icons::GLOBE,
                s.proxy_mode.config_value(),
                p.accent_secondary,
                p,
            )],
            connection,
            p,
        ));
    if manual {
        let endpoint = col()
            .key("proxy-endpoint-fields")
            .w_full()
            .gap(8.0)
            .child(text_row(
                "proxy-addr",
                locale.text("Proxy address"),
                "127.0.0.1",
                &s.proxy_address,
                |s: &mut SettingsWin| &mut s.proxy_address,
                p,
            ))
            .child(text_row(
                "proxy-port",
                locale.text("Port"),
                "8080",
                &s.proxy_port,
                |s: &mut SettingsWin| &mut s.proxy_port,
                p,
            ))
            .child(text_row(
                "proxy-user",
                locale.text("Username (optional)"),
                locale.text("(optional)"),
                &s.proxy_user,
                |s: &mut SettingsWin| &mut s.proxy_user,
                p,
            ))
            .child(text_row(
                "proxy-pass",
                locale.text("Password (optional)"),
                locale.text("(optional)"),
                &s.proxy_password,
                |s: &mut SettingsWin| &mut s.proxy_password,
                p,
            ));
        body = body.child(section_card(
            "proxy-endpoint",
            locale.text("Proxy endpoint").to_owned(),
            locale
                .text("Host, port and optional credentials for the manual proxy.")
                .to_owned(),
            vec![ui::pill_badge(
                locale.text("Manual configuration"),
                p.accent,
                p,
            )],
            endpoint,
            p,
        ));
    }
    body
}

fn api_keys_page(s: &SettingsWin, locale: Locale, p: &Palette) -> El {
    let hint_for = |key: ApiKey| {
        let mode = if key.has_environment_override() {
            "Overrides the saved value"
        } else {
            "Optional environment override"
        };
        format!("{}: {}", locale.text(mode), key.environment())
    };
    let status_for = |key: ApiKey, edit: &TextEdit| {
        let secret = edit.text.trim();
        if key.is_valid(secret) {
            ui::icon_pill_badge(
                &crate::icons::CHECK,
                locale.text("Configured"),
                p.success,
                p,
            )
        } else if secret.is_empty() {
            ui::pill_badge(locale.text("Not configured"), p.muted_text, p)
        } else {
            ui::icon_pill_badge(
                &crate::icons::WARNING,
                locale.text("Check key"),
                p.warning,
                p,
            )
        }
    };
    let curseforge = col()
        .key("curseforge-fields")
        .w_full()
        .gap(8.0)
        .child(text_row(
            "curseforge-key",
            locale.text("API key"),
            locale.text("(optional)"),
            &s.curseforge_key,
            |s: &mut SettingsWin| &mut s.curseforge_key,
            p,
        ))
        .child(hint(hint_for(ApiKey::CurseForge), p));
    let imgur = col()
        .key("imgur-fields")
        .w_full()
        .gap(8.0)
        .child(text_row(
            "imgur-id",
            locale.text("Client ID"),
            locale.text("(optional)"),
            &s.imgur_id,
            |s: &mut SettingsWin| &mut s.imgur_id,
            p,
        ))
        .child(hint(hint_for(ApiKey::Imgur), p))
        .child(hint(
            locale
                .text("Clear a field and save to remove its saved value.")
                .to_owned(),
            p,
        ));

    col()
        .key("page-api-keys")
        .w_full()
        .gap(12.0)
        .child(section_card(
            "api-curseforge",
            locale.text("CurseForge").to_owned(),
            locale
                .text("Unlocks modpack and mod metadata from the CurseForge API.")
                .to_owned(),
            vec![status_for(ApiKey::CurseForge, &s.curseforge_key)],
            curseforge,
            p,
        ))
        .child(section_card(
            "api-imgur",
            locale.text("Imgur").to_owned(),
            locale
                .text("Used for image metadata in community content.")
                .to_owned(),
            vec![status_for(ApiKey::Imgur, &s.imgur_id)],
            imgur,
            p,
        ))
}

fn tools_page(s: &SettingsWin, locale: Locale, p: &Palette) -> El {
    let mut body = col().key("page-tools").w_full().gap(12.0).child(hint(
        locale
            .text("External Tools · Apply to save paths. Profilers attach after Minecraft starts.")
            .to_owned(),
        p,
    ));
    for (index, tool) in Tool::ALL.iter().enumerate() {
        let tool = *tool;
        let name = tool.name();
        let browse_index = index;
        let check_index = index;
        let is_file_picker = tool == Tool::JVisualVM;
        let browse = tx_button(
            match tool {
                Tool::JProfiler => "browse-jprofiler",
                Tool::JVisualVM => "browse-visualvm",
                Tool::MCEdit => "browse-mcedit",
            },
            locale.text("Browse…").to_owned(),
            p,
            true,
            move |_s: &mut SettingsWin, tx: &mut Tx| {
                let title = locale.format("Select {0}", &[tool.name()]);
                let options = rune::FileDialogOptions {
                    title,
                    ..Default::default()
                };
                let answer =
                    move |s: &mut SettingsWin, result: rune::FileDialogResult, _tx: &mut Tx| {
                        if let Ok(Some(path)) = result {
                            s.tools[browse_index].replace_text(path.to_string_lossy().into_owned());
                            s.tool_results[browse_index].clear();
                        }
                    };
                if is_file_picker {
                    tx.open_file(options, answer);
                } else {
                    tx.open_folder(options, answer);
                }
            },
        );
        let check = ui::button(
            match tool {
                Tool::JProfiler => "check-jprofiler",
                Tool::JVisualVM => "check-visualvm",
                Tool::MCEdit => "check-mcedit",
            },
            locale.text("Check").to_owned(),
            p,
            true,
            move |s: &mut SettingsWin| {
                let path = s.tools[check_index].text.trim().to_owned();
                s.tool_results[check_index] = match tool.check(std::path::Path::new(&path)) {
                    Ok(()) => {
                        let locale = state::lock(&s.shared).locale;
                        locale.format("{0} is ready to use.", &[tool.name()])
                    }
                    Err(error) => error.to_owned(),
                };
            },
        );
        let result = s.tool_results.get(index).cloned().unwrap_or_default();
        body = body.child(
            ui::elevated_card(format!("tool-card-{name}"), p)
                .padding(12.0)
                .w_full()
                .gap(8.0)
                .child(
                    row()
                        .key(format!("tool-head-{name}"))
                        .w_full()
                        .gap(8.0)
                        .center_y()
                        .child(text(name.to_owned()).font(type_::SECTION).color(p.text))
                        .child(ui::pill_badge(
                            if s.tools[index].text.trim().is_empty() {
                                locale.text("Not configured")
                            } else {
                                locale.text("Path set")
                            },
                            if s.tools[index].text.trim().is_empty() {
                                p.muted_text
                            } else {
                                p.success
                            },
                            p,
                        )),
                )
                .child(text_row(
                    name,
                    locale.text("Path"),
                    locale.text("Not configured"),
                    &s.tools[index],
                    move |s: &mut SettingsWin| &mut s.tools[check_index],
                    p,
                ))
                .child(
                    row()
                        .key(format!("tool-buttons-{name}"))
                        .w_full()
                        .gap(8.0)
                        .child(browse)
                        .child(check)
                        .child(text(result).font(type_::LABEL).color(p.secondary_text)),
                ),
        );
    }
    body
}

fn appearance_page(
    s: &SettingsWin,
    kit: &rune_kit::Kit,
    layer: &mut Vec<El>,
    locale: Locale,
    p: &Palette,
) -> El {
    let active_preset = p.preset;
    let mut gallery = row()
        .key("spectra-preset-gallery")
        .w_full()
        .flex_wrap()
        .gap(10.0);
    for preset in SpectraPreset::ALL {
        gallery = gallery.child(ui::preset_swatch_card(
            preset,
            preset == active_preset,
            p,
            move |s: &mut SettingsWin| {
                s.select_spectra_preset(preset);
            },
        ));
    }
    let gallery_body = col().key("spectra-gallery-body").w_full().gap(8.0).child(gallery).child(hint(
        locale.text("Presets save instantly; open windows spring to the new colors in smooth OKLab.").to_owned(),
        p,
    ));
    let gallery_card = section_card(
        "appearance-spectra-gallery",
        locale.text("Spectra Theme Presets").to_owned(),
        locale
            .text("Choose the launcher's chromatic personality.")
            .to_owned(),
        vec![ui::icon_pill_badge(
            &crate::icons::SPARKLES,
            active_preset.label(),
            p.accent,
            p,
        )],
        gallery_body,
        p,
    );

    let mut modes = row()
        .key("appearance-mode-buttons")
        .w_full()
        .flex_wrap()
        .gap(8.0);
    for (mode, label, icon) in [
        ("bright", "Light", &crate::icons::SUN),
        ("dark", "Dark", &crate::icons::MOON),
        ("system", "System", &crate::icons::SETTINGS),
    ] {
        modes = modes.child(ui::nav_pill(
            format!("appearance-mode-{mode}"),
            icon,
            locale.text(label).to_owned(),
            appearance_mode_active(&s.theme_id, mode),
            p,
            move |s: &mut SettingsWin| {
                s.select_appearance_mode(mode);
            },
        ));
    }
    let mode_body = col()
        .key("appearance-mode-body")
        .w_full()
        .gap(8.0)
        .child(modes)
        .child(hint(
            locale
                .text("Brightness saves immediately and follows the preset you selected above.")
                .to_owned(),
            p,
        ));
    let mode_card = section_card(
        "appearance-brightness",
        locale.text("Brightness").to_owned(),
        locale
            .text("Light, dark or system-following launcher chrome.")
            .to_owned(),
        vec![],
        mode_body,
        p,
    );

    let current_theme = s
        .theme_choices
        .iter()
        .find(|c| c.value == s.theme_id)
        .map(|c| c.title.clone());
    let current_icon = s
        .icon_choices
        .iter()
        .find(|c| c.value == s.icon_id)
        .map(|c| c.title.clone());
    let themes_dir = state::lock(&s.shared)
        .paths
        .themes_dir()
        .display()
        .to_string();
    let mut folders = row().key("theme-folders").w_full().flex_wrap().gap(8.0);
    folders = folders.child(ui::button(
        "themes-folder",
        locale.text("Open Themes Folder").to_owned(),
        p,
        true,
        |s: &mut SettingsWin| s.open_theme_folder(false),
    ));
    folders = folders.child(ui::button(
        "icon-themes-folder",
        locale.text("Open Icon Themes Folder").to_owned(),
        p,
        true,
        |s: &mut SettingsWin| s.open_theme_folder(true),
    ));
    folders = folders.child(ui::button(
        "reload-themes",
        locale.text("Reload").to_owned(),
        p,
        true,
        |s: &mut SettingsWin| {
            s.status.clear();
            s.reload_choices();
            state::lock(&s.shared).touch();
            state::wake(&s.shared);
        },
    ));
    let mut legacy = col()
        .key("legacy-theme-body")
        .w_full()
        .gap(8.0)
        .child(select_row(s, kit, layer, SelectKey::Theme, locale.text("Application theme"), &s.theme_choices, current_theme.as_deref(), |s: &mut SettingsWin, choice: &Choice<String>, _tx: &mut Tx| {
            s.select_theme(SelectKey::Theme, choice.value.clone());
        }, p))
        .child(select_row(s, kit, layer, SelectKey::IconTheme, locale.text("Icon theme"), &s.icon_choices, current_icon.as_deref(), |s: &mut SettingsWin, choice: &Choice<String>, _tx: &mut Tx| {
            s.select_theme(SelectKey::IconTheme, choice.value.clone());
        }, p))
        .child(folders)
        .child(hint(locale.format("Custom themes: {0}/<name>/theme.json (PrismLauncher format).", &[&themes_dir]), p))
        .child(hint(locale.text("Legacy changes apply and save immediately. Qt stylesheets (QSS) are not supported.").to_owned(), p));
    for warning in &s.theme_warnings {
        legacy = legacy.child(text(warning.clone()).font(type_::LABEL).color(p.warning));
    }
    let legacy_card = section_card(
        "appearance-legacy-themes",
        locale.text("Advanced / Prism Legacy Themes").to_owned(),
        locale
            .text("PrismLauncher application and icon theme compatibility.")
            .to_owned(),
        vec![ui::icon_pill_badge(
            &crate::icons::PALETTE,
            locale.text("Compatibility"),
            p.accent_tertiary,
            p,
        )],
        legacy,
        p,
    );

    col()
        .key("page-appearance")
        .w_full()
        .gap(12.0)
        .child(gallery_card)
        .child(mode_card)
        .child(legacy_card)
}

fn language_page(
    s: &SettingsWin,
    kit: &rune_kit::Kit,
    layer: &mut Vec<El>,
    locale: Locale,
    p: &Palette,
) -> El {
    let override_ = state::lock(&s.shared).language_override;
    let current = s
        .language_choices
        .iter()
        .find(|c| c.value == override_)
        .map(|c| c.title.clone());
    let badge = current
        .clone()
        .unwrap_or_else(|| locale.text("System default").to_owned());
    let inner = col()
        .key("language-fields")
        .w_full()
        .gap(8.0)
        .child(select_row(
            s,
            kit,
            layer,
            SelectKey::Language,
            locale.text("Launcher language"),
            &s.language_choices,
            current.as_deref(),
            |s: &mut SettingsWin, choice: &Choice<Option<Locale>>, _tx: &mut Tx| {
                s.select_language(choice.value);
            },
            p,
        ))
        .child(hint(
            locale
                .text("Language changes apply and save immediately.")
                .to_owned(),
            p,
        ));
    col()
        .key("page-language")
        .w_full()
        .gap(12.0)
        .child(section_card(
            "language-card",
            locale.text("Launcher language").to_owned(),
            locale
                .text("Translations apply across every open launcher window.")
                .to_owned(),
            vec![ui::icon_pill_badge(
                &crate::icons::COMPASS,
                badge,
                p.accent_secondary,
                p,
            )],
            inner,
            p,
        ))
}

pub fn view(s: &SettingsWin, cx: &mut Cx<SettingsWin>) -> El {
    let (paths, locale) = {
        let shared = state::lock(&s.shared);
        (shared.paths.clone(), shared.locale)
    };
    let dark = ui::system_dark(&paths, cx.system_dark());
    let p = ui::palette(dark, &paths);
    let kit = rune_kit::Kit::neutral(dark);
    let mut layer = Vec::new();
    let body = match s.page {
        Page::General => general_page(s, locale, &p),
        Page::Proxy => proxy_page(s, locale, &p),
        Page::ApiKeys => api_keys_page(s, locale, &p),
        Page::Appearance => appearance_page(s, &kit, &mut layer, locale, &p),
        Page::Tools => tools_page(s, locale, &p),
        Page::Language => language_page(s, &kit, &mut layer, locale, &p),
    };

    let mut nav = ui::elevated_card("settings-sidebar", &p)
        .w(178.0)
        .h_full()
        .padding(10.0)
        .gap(6.0)
        .child(
            text(locale.text("Sections").to_owned())
                .font(type_::LABEL)
                .color(p.muted_text)
                .px(4.0)
                .pb(4.0),
        );
    for (page, name) in PAGES {
        nav = nav.child(page_button(*page, locale.text(name), s.page == *page, &p));
    }
    nav = nav.child(el().grow(1.0)).child(ui::icon_pill_badge(
        &crate::icons::SPARKLES,
        locale.text("Spectra Studio"),
        p.accent,
        &p,
    ));

    let (page_title, page_subtitle) = match s.page {
        Page::General => (
            locale.text("General & Java"),
            locale.text("Tune memory, windows, Java and companion launchers."),
        ),
        Page::Proxy => (
            locale.text("Proxy"),
            locale.text("Network routing for launcher downloads and metadata."),
        ),
        Page::ApiKeys => (
            locale.text("API Keys"),
            locale.text("Credentials that unlock richer mod platform metadata."),
        ),
        Page::Appearance => (
            locale.text("Appearance"),
            locale.text("Presets, brightness and PrismLauncher legacy themes."),
        ),
        Page::Tools => (
            locale.text("External Tools"),
            locale.text("Profilers and world-editing companions."),
        ),
        Page::Language => (
            locale.text("Language"),
            locale.text("Choose the launcher's display language."),
        ),
    };
    let apply_enabled = !matches!(s.page, Page::Appearance | Page::Language);
    let footer_note = if apply_enabled {
        locale.text("Save applies this page's settings.")
    } else {
        locale.text("Changes on this page save immediately.")
    };
    let panel = col()
        .key("settings-content")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .gap(10.0)
        .child(
            col()
                .key("settings-page-heading")
                .w_full()
                .gap(2.0)
                .child(text(page_title.to_owned()).font(type_::TITLE).color(p.text))
                .child(
                    text(page_subtitle.to_owned())
                        .font(type_::LABEL)
                        .color(p.secondary_text),
                ),
        )
        .child(
            body.scroll(ScrollSpec::default())
                .grow(1.0)
                .min_h(0.0)
                .w_full(),
        )
        .child(
            row()
                .key("settings-footer")
                .w_full()
                .gap(10.0)
                .center_y()
                .child(ui::spectral_button(
                    "save-settings",
                    Some(&crate::icons::CHECK),
                    locale.text("Save").to_owned(),
                    &p,
                    apply_enabled,
                    |s: &mut SettingsWin| s.apply(),
                ))
                .child(
                    text(footer_note.to_owned())
                        .font(type_::LABEL)
                        .color(p.muted_text)
                        .truncate(),
                )
                .child(el().grow(1.0).min_w(0.0))
                .child(
                    text(s.status.clone())
                        .font(type_::LABEL)
                        .color(p.accent)
                        .truncate(),
                ),
        );

    let content = col()
        .key("settings-window")
        .w_full()
        .h_full()
        .padding(16.0)
        .gap(14.0)
        .child(
            row()
                .key("settings-studio-header")
                .w_full()
                .gap(10.0)
                .center_y()
                .child(
                    el().size(34.0, 34.0)
                        .radius(11.0)
                        .fill(p.accent)
                        .linear_gradient(
                            std::f32::consts::FRAC_PI_2,
                            [
                                (0.0, p.accent_secondary),
                                (0.55, p.accent),
                                (1.0, p.accent_tertiary),
                            ],
                        )
                        .center()
                        .child(rune::icon(&crate::icons::SETTINGS, 17.0).color(p.on_accent)),
                )
                .child(
                    col()
                        .key("settings-studio-title")
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(1.0)
                        .child(
                            text(locale.text("Settings").to_owned())
                                .font(type_::TITLE)
                                .color(p.text),
                        )
                        .child(
                            text(locale.text("Spectra Preferences Studio").to_owned())
                                .font(type_::LABEL)
                                .color(p.secondary_text),
                        ),
                )
                .child(ui::icon_pill_badge(
                    &crate::icons::SPARKLES,
                    p.preset.label(),
                    p.accent,
                    &p,
                )),
        )
        .child(
            row()
                .key("settings-main")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .gap(14.0)
                .child(nav)
                .child(panel),
        );

    let shell = col()
        .key("settings-shell")
        .w_full()
        .h_full()
        .fill(p.window)
        .child(ui::ambient_prism_backdrop("settings-ambient", &p, None))
        .child(content);
    rune_kit::root(shell, layer)
}
