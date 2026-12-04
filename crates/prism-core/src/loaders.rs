//! Loader components: Fabric / Quilt (meta APIs) and the profile overlay
//! they produce. Mirrors PrismLauncher's Component/PackProfile system in a
//! simplified form: the loader profile JSON is applied on top of the Mojang
//! one.

use crate::meta::VersionData;
use crate::version_components::version_id;
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum Loader {
    None,
    Fabric { version: String },
    Quilt { version: String },
    // Forge/NeoForge use installers rather than self-contained profiles.
    Forge { version: String },
    NeoForge { version: String },
}

impl Loader {
    pub fn uid(&self) -> &'static str {
        match self {
            Loader::None => "net.minecraft",
            Loader::Fabric { .. } => "net.fabricmc.fabric-loader",
            Loader::Quilt { .. } => "org.quiltmc.quilt-loader",
            Loader::Forge { .. } => "net.minecraftforge",
            Loader::NeoForge { .. } => "net.neoforged",
        }
    }

    pub fn version(&self) -> Option<&str> {
        match self {
            Loader::None => None,
            Loader::Fabric { version }
            | Loader::Quilt { version }
            | Loader::Forge { version }
            | Loader::NeoForge { version } => Some(version),
        }
    }
}

/// Loader entries as returned by the Fabric/Quilt meta APIs.
#[derive(Debug, Clone, Deserialize)]
pub struct MetaLoaderEntry {
    pub loader: MetaLoaderVersion,
}

#[derive(Debug, Clone, Deserialize)]
pub struct MetaLoaderVersion {
    pub version: String,
    #[serde(default)]
    pub stable: bool,
}

pub const FABRIC_META: &str = "https://meta.fabricmc.net/v2";
pub const QUILT_META: &str = "https://meta.quiltmc.org/v3";

/// List available loader versions for a Minecraft version.
pub async fn loader_versions(
    client: &reqwest::Client,
    loader: &Loader,
    mc_version: &str,
) -> Result<Vec<String>, String> {
    let url = match loader {
        Loader::Fabric { .. } => format!("{FABRIC_META}/versions/loader/{mc_version}"),
        Loader::Quilt { .. } => format!("{QUILT_META}/versions/loader/{mc_version}"),
        _ => return Ok(Vec::new()),
    };
    let resp = client.get(&url).send().await.map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err(format!("loader meta: {}", resp.status()));
    }
    let entries: Vec<MetaLoaderEntry> = resp.json().await.map_err(|e| e.to_string())?;
    Ok(entries.into_iter().map(|e| e.loader.version).collect())
}

/// Fetch the loader's self-contained profile JSON (Fabric/Quilt style) for
/// one Minecraft + loader version.
pub async fn fetch_loader_profile(
    client: &reqwest::Client,
    loader: &Loader,
    mc_version: &str,
) -> Result<VersionData, String> {
    let url = match loader {
        Loader::Fabric { version } => {
            format!("{FABRIC_META}/versions/loader/{mc_version}/{version}/profile/json")
        }
        Loader::Quilt { version } => {
            format!("{QUILT_META}/versions/loader/{mc_version}/{version}/profile/json")
        }
        _ => return Err("unsupported loader".to_string()),
    };
    let resp = client.get(&url).send().await.map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err(format!("loader profile: {}", resp.status()));
    }
    let json: serde_json::Value = resp.json().await.map_err(|e| e.to_string())?;
    VersionData::from_json(&json).map_err(|e| e.to_string())
}

// ---------------------------------------------------------------------------
// Forge / NeoForge (installer-based)
// ---------------------------------------------------------------------------

pub const FORGE_MAVEN: &str = "https://maven.minecraftforge.net/net/minecraftforge/forge";
pub const NEOFORGE_MAVEN: &str = "https://maven.neoforged.net/releases/net/neoforged/neoforge";
const LEGACY_NEOFORGE_MAVEN: &str = "https://maven.neoforged.net/releases/net/neoforged/forge";

/// List Forge versions for one Minecraft version, from the maven metadata.
pub async fn forge_versions(
    client: &reqwest::Client,
    mc_version: &str,
) -> Result<Vec<String>, String> {
    let url = format!("{FORGE_MAVEN}/maven-metadata.xml");
    let text = client
        .get(&url)
        .send()
        .await
        .map_err(|e| e.to_string())?
        .text()
        .await
        .map_err(|e| e.to_string())?;
    let prefix = format!("{mc_version}-forge-");
    let mut out = Vec::new();
    for capture in text.split(&format!("<version>{prefix}")).skip(1) {
        if let Some(end) = capture.find("</version>") {
            out.push(format!("{prefix}{}", &capture[..end]));
        }
    }
    Ok(out.into_iter().rev().take(15).collect())
}

/// List NeoForge versions for one Minecraft version (e.g. 1.20.4 -> 20.4.x).
pub async fn neoforge_versions(
    client: &reqwest::Client,
    mc_version: &str,
) -> Result<Vec<String>, String> {
    let mc_num: String = mc_version
        .split('.')
        .filter(|p| p.chars().all(|c| c.is_ascii_digit()))
        .collect::<Vec<_>>()
        .join(".");
    let url = format!("{NEOFORGE_MAVEN}/maven-metadata.xml");
    let text = client
        .get(&url)
        .send()
        .await
        .map_err(|e| e.to_string())?
        .text()
        .await
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for capture in text.split("<version>").skip(1) {
        if let Some(end) = capture.find("</version>") {
            let v = &capture[..end];
            if v.starts_with(&format!("{mc_num}.")) {
                out.push(v.to_string());
            }
        }
    }
    Ok(out.into_iter().rev().take(15).collect())
}

fn forge_loader_version<'a>(version: &'a str, mc_version: &str) -> &'a str {
    version
        .strip_prefix(&format!("{mc_version}-"))
        .unwrap_or(version)
}

fn forge_profile_id(mc_version: &str, version: &str) -> String {
    format!(
        "{mc_version}-forge-{}",
        forge_loader_version(version, mc_version)
    )
}

fn installer_url(loader: &Loader, mc_version: &str) -> Option<(String, String)> {
    match loader {
        Loader::Forge { version } => {
            let version = format!("{mc_version}-{}", forge_loader_version(version, mc_version));
            Some((
                format!("{FORGE_MAVEN}/{version}/forge-{version}-installer.jar"),
                version,
            ))
        }
        Loader::NeoForge { version } if mc_version == "1.20.1" => {
            let version = format!("{mc_version}-{}", forge_loader_version(version, mc_version));
            Some((
                format!("{LEGACY_NEOFORGE_MAVEN}/{version}/forge-{version}-installer.jar"),
                version,
            ))
        }
        Loader::NeoForge { version } => Some((
            format!("{NEOFORGE_MAVEN}/{version}/neoforge-{version}-installer.jar"),
            version.clone(),
        )),
        _ => None,
    }
}

/// Install Forge/NeoForge into `mc_dir` by running the official installer
/// headlessly, then parse the generated version JSON. `java_path` is used to
/// run the installer.
pub async fn ensure_forge_installed(
    java_path: &std::path::Path,
    loader: &Loader,
    mc_version: &str,
    mc_dir: &std::path::Path,
    downloader: &crate::net::Downloader,
) -> Result<VersionData, String> {
    // Already installed?
    if let Ok(vd) = read_forge_version_json(loader, mc_dir, mc_version) {
        return Ok(vd);
    }

    let Some((url, full_version)) = installer_url(loader, mc_version) else {
        return Err("not a forge loader".to_string());
    };
    let installer_path = forge_installer_path(mc_dir, &full_version);
    downloader
        .download(&crate::net::DownloadRequest::new(url, &installer_path))
        .await
        .map_err(|e| format!("installer download: {e}"))?;

    // The installer wants a vanilla install layout: versions/<mc>/<mc>.jar.
    let versions_dir = mc_dir.join("versions").join(mc_version);
    tokio::fs::create_dir_all(&versions_dir)
        .await
        .map_err(|e| e.to_string())?;
    // The vanilla jar location is resolved by the caller (Launcher places it
    // in the cache); link it in if absent.
    let client_jar = versions_dir.join(format!("{mc_version}.jar"));
    if !client_jar.exists() {
        return Err(format!(
            "vanilla client jar not found at {}; run a vanilla launch once first",
            client_jar.display()
        ));
    }

    let output = tokio::process::Command::new(java_path)
        .arg("-jar")
        .arg(&installer_path)
        .arg("--installClient")
        .arg(mc_dir)
        .output()
        .await
        .map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Err(format!(
            "forge installer failed: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }

    read_forge_version_json(loader, mc_dir, mc_version)
}

/// Parse the version JSON the installer wrote into versions/<id>/.
pub fn read_forge_version_json(
    loader: &Loader,
    mc_dir: &std::path::Path,
    mc_version: &str,
) -> Result<VersionData, String> {
    let (_, installer_version) =
        installer_url(loader, mc_version).ok_or_else(|| "not a forge loader".to_string())?;
    let dir_name = declared_profile_id(&forge_installer_path(mc_dir, &installer_version))
        .or_else(|| installer_profile_id(loader, mc_version))
        .ok_or_else(|| "not a forge loader".to_string())?;
    let dir_name = version_id(&dir_name).map_err(|e| e.to_string())?;
    let json_path = mc_dir
        .join("versions")
        .join(dir_name)
        .join(format!("{dir_name}.json"));
    if !json_path.exists() {
        return Err(format!(
            "installer output not found: {}",
            json_path.display()
        ));
    }
    let text = std::fs::read_to_string(&json_path).map_err(|e| e.to_string())?;
    let json: serde_json::Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    VersionData::from_json(&json).map_err(|e| e.to_string())
}

fn forge_installer_path(mc_dir: &Path, installer_version: &str) -> std::path::PathBuf {
    mc_dir.join(format!("{installer_version}-installer.jar"))
}

fn declared_profile_id(installer: &Path) -> Option<String> {
    let mut archive = zip::ZipArchive::new(std::fs::File::open(installer).ok()?).ok()?;
    let mut read = |name| {
        let file = archive.by_name(name).ok()?;
        serde_json::from_reader::<_, serde_json::Value>(file).ok()
    };
    let read_id = |value: &serde_json::Value| {
        let id = value.as_str()?;
        version_id(id).ok().map(str::to_owned)
    };
    read("version.json")
        .and_then(|json| read_id(&json["id"]))
        .or_else(|| {
            let json = read("install_profile.json")?;
            read_id(&json["versionInfo"]["id"]).or_else(|| read_id(&json["install"]["target"]))
        })
}

fn installer_profile_id(loader: &Loader, mc_version: &str) -> Option<String> {
    match loader {
        Loader::Forge { version } => Some(forge_profile_id(mc_version, version)),
        Loader::NeoForge { version } if mc_version == "1.20.1" => {
            Some(forge_profile_id(mc_version, version))
        }
        Loader::NeoForge { version } => Some(version.clone()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn reads_profile_ids_declared_by_legacy_and_modern_installers() {
        let game = tempfile::tempdir().unwrap();
        for (loader, mc, id, entry, metadata) in [
            (
                Loader::Forge {
                    version: "9.11.1.965".into(),
                },
                "1.6.4",
                "1.6.4-Forge9.11.1.965",
                "install_profile.json",
                serde_json::json!({"versionInfo": {"id": "1.6.4-Forge9.11.1.965"}}),
            ),
            (
                Loader::NeoForge {
                    version: "26.1.2.109".into(),
                },
                "26.1.2",
                "neoforge-26.1.2.109",
                "version.json",
                serde_json::json!({"id": "neoforge-26.1.2.109"}),
            ),
        ] {
            let (_, version) = installer_url(&loader, mc).unwrap();
            let file = std::fs::File::create(forge_installer_path(game.path(), &version)).unwrap();
            let mut archive = zip::ZipWriter::new(file);
            archive
                .start_file(entry, zip::write::SimpleFileOptions::default())
                .unwrap();
            archive.write_all(metadata.to_string().as_bytes()).unwrap();
            archive.finish().unwrap();
            let output = game.path().join("versions").join(id);
            std::fs::create_dir_all(&output).unwrap();
            std::fs::write(
                output.join(format!("{id}.json")),
                serde_json::json!({"id": id, "mainClass": "fixture.Loader"}).to_string(),
            )
            .unwrap();
            assert_eq!(
                read_forge_version_json(&loader, game.path(), mc)
                    .unwrap()
                    .id,
                id
            );
        }
    }

    #[test]
    fn forge_installer_accepts_prism_and_maven_versions() {
        for version in ["47.2.0", "1.20.1-47.2.0"] {
            let loader = Loader::Forge {
                version: version.into(),
            };
            let (url, artifact_version) = installer_url(&loader, "1.20.1").unwrap();
            assert_eq!(
                url,
                format!("{FORGE_MAVEN}/1.20.1-47.2.0/forge-1.20.1-47.2.0-installer.jar")
            );
            assert_eq!(artifact_version, "1.20.1-47.2.0");
            assert_eq!(forge_profile_id("1.20.1", version), "1.20.1-forge-47.2.0");
        }
    }

    #[test]
    fn legacy_neoforge_uses_forge_artifact_and_profile_without_changing_component() {
        let loader = Loader::NeoForge {
            version: "47.1.106".into(),
        };
        let (url, artifact_version) = installer_url(&loader, "1.20.1").unwrap();
        assert_eq!(
            url,
            format!("{LEGACY_NEOFORGE_MAVEN}/1.20.1-47.1.106/forge-1.20.1-47.1.106-installer.jar")
        );
        assert_eq!(artifact_version, "1.20.1-47.1.106");
        assert_eq!(
            installer_profile_id(&loader, "1.20.1").as_deref(),
            Some("1.20.1-forge-47.1.106")
        );
        assert_eq!(loader.uid(), "net.neoforged");
        assert_eq!(loader.version(), Some("47.1.106"));
        let modern = Loader::NeoForge {
            version: "20.4.237".into(),
        };
        assert_eq!(
            installer_url(&modern, "1.20.4").unwrap().0,
            format!("{NEOFORGE_MAVEN}/20.4.237/neoforge-20.4.237-installer.jar")
        );
    }
}
