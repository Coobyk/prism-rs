//! Instance-local display metadata overrides for downloaded resources.
//!
//! Storage format: a small JSON sidecar named `.index-overrides.json` in the
//! resource folder (for mods, `<instance>/mods/.index-overrides.json`). Keys
//! are file names with a trailing `.disabled` removed, so toggling a mod does
//! not lose its overrides. This is deliberately separate from the packwiz
//! `.index/*.pw.toml` update metadata: those files carry provider ids, hashes
//! and update locks, while this sidecar only carries user display overrides.

use super::LocalResource;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

pub const OVERRIDES_FILE: &str = ".index-overrides.json";

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct MetadataOverride {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub website: Option<String>,
}

impl MetadataOverride {
    fn empty(&self) -> bool {
        self.name.is_none() && self.version.is_none() && self.website.is_none()
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct OverridesFile {
    #[serde(default)]
    files: BTreeMap<String, MetadataOverride>,
}

pub fn overrides_path(folder: &Path) -> PathBuf {
    folder.join(OVERRIDES_FILE)
}

/// The stable override key for a resource file. Enabled and disabled spellings
/// of the same file share one entry.
pub fn key_for_file(file_name: &str) -> &str {
    file_name.strip_suffix(".disabled").unwrap_or(file_name)
}

pub fn load(folder: &Path) -> io::Result<BTreeMap<String, MetadataOverride>> {
    let path = overrides_path(folder);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
        Err(error) => return Err(error),
    };
    let parsed: OverridesFile = serde_json::from_str(&text)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    Ok(parsed.files)
}

pub fn load_or_default(folder: &Path) -> BTreeMap<String, MetadataOverride> {
    load(folder).unwrap_or_default()
}

/// Apply overrides in-place. Overridden fields replace jar-derived metadata;
/// absent fields leave the scanned metadata untouched.
pub fn apply(resources: &mut [LocalResource], folder: &Path) {
    let overrides = load_or_default(folder);
    for resource in resources {
        let Some(override_) = overrides.get(key_for_file(&resource.file_name)) else {
            continue;
        };
        if let Some(name) = &override_.name {
            resource.title = Some(name.clone());
        }
        if let Some(version) = &override_.version {
            resource.version = Some(version.clone());
        }
        if let Some(website) = &override_.website {
            resource.homepage = Some(website.clone());
        }
    }
}

fn cleaned(value: &str) -> Option<String> {
    let value = value.trim();
    (!value.is_empty()).then(|| value.to_owned())
}

/// Persist one file's overrides. Blank fields mean "no override for this
/// field"; when all three are blank the file's entry is removed.
pub fn save(
    folder: &Path,
    file_name: &str,
    name: &str,
    version: &str,
    website: &str,
) -> io::Result<()> {
    let key = key_for_file(file_name);
    if key.is_empty() || key.contains(['/', '\\']) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid resource file name",
        ));
    }
    let mut files = load(folder).unwrap_or_default();
    let override_ = MetadataOverride {
        name: cleaned(name),
        version: cleaned(version),
        website: cleaned(website),
    };
    if override_.empty() {
        files.remove(key);
    } else {
        files.insert(key.to_owned(), override_);
    }
    write(folder, &files)
}

pub fn clear(folder: &Path, file_name: &str) -> io::Result<()> {
    save(folder, file_name, "", "", "")
}

fn write(folder: &Path, files: &BTreeMap<String, MetadataOverride>) -> io::Result<()> {
    std::fs::create_dir_all(folder)?;
    let payload = OverridesFile {
        files: files.clone(),
    };
    let text = serde_json::to_string_pretty(&payload)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    let mut temp = tempfile::NamedTempFile::new_in(folder)?;
    use std::io::Write;
    temp.write_all(text.as_bytes())?;
    temp.write_all(b"\n")?;
    temp.persist(overrides_path(folder))
        .map_err(|error| error.error)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overrides_apply_to_enabled_and_disabled_spellings() {
        let temp = tempfile::tempdir().unwrap();
        save(
            temp.path(),
            "sodium.jar",
            "Sodium Custom",
            "1.0-custom",
            "https://example.test",
        )
        .unwrap();
        let mut resources = vec![
            LocalResource {
                file_name: "sodium.jar.disabled".into(),
                path: temp.path().join("sodium.jar.disabled"),
                title: Some("Sodium".into()),
                version: Some("1.0".into()),
                loader: None,
                description: None,
                mod_id: None,
                authors: Vec::new(),
                homepage: None,
            },
            LocalResource {
                file_name: "other.jar".into(),
                path: temp.path().join("other.jar"),
                title: Some("Other".into()),
                version: Some("2.0".into()),
                loader: None,
                description: None,
                mod_id: None,
                authors: Vec::new(),
                homepage: None,
            },
        ];
        apply(&mut resources, temp.path());
        assert_eq!(resources[0].title.as_deref(), Some("Sodium Custom"));
        assert_eq!(resources[0].version.as_deref(), Some("1.0-custom"));
        assert_eq!(
            resources[0].homepage.as_deref(),
            Some("https://example.test")
        );
        assert_eq!(resources[1].title.as_deref(), Some("Other"));
    }

    #[test]
    fn blank_values_remove_the_entry_and_persist_atomically() {
        let temp = tempfile::tempdir().unwrap();
        save(temp.path(), "mod.jar", "Name", "", "").unwrap();
        assert!(load(temp.path()).unwrap().contains_key("mod.jar"));
        save(temp.path(), "mod.jar", "", "", "").unwrap();
        assert!(!load(temp.path()).unwrap().contains_key("mod.jar"));
        let text = std::fs::read_to_string(overrides_path(temp.path())).unwrap();
        assert!(text.contains("\"files\""));
    }
}
