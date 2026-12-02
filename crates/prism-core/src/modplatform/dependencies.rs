//! Required-dependency resolution for mod installs.
//!
//! Mirrors the dependency part of PrismLauncher's `GetModDependenciesTask`:
//! required dependencies are resolved recursively for the instance's exact
//! Minecraft version and mod loader; optional, embedded, incompatible and
//! tool/include relations are not installed. Resolution keeps provider
//! project/version sets so dependency cycles terminate, and skips dependencies
//! whose project or file is already present in the instance.

use super::flame::{curseforge_loader, FlameApi, FlameDependency, FlameFile};
use super::modrinth::{modrinth_loader, ModVersion, ModrinthApi, ModrinthDependency, SearchResult};
use super::{updates, PlatformError, ResourceType};
use crate::loaders::Loader;
use crate::net::Downloader;
use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};

const CURSEFORGE_OPTIONAL: u8 = 2;
const CURSEFORGE_REQUIRED: u8 = 3;

/// User-visible outcome of dependency resolution. Individual dependency
/// failures are warnings: like upstream, the selected mod remains installed
/// and the warning tells the user what could not be resolved.
#[derive(Debug, Clone, Default)]
pub struct DependencyReport {
    pub installed: Vec<String>,
    pub already_installed: Vec<String>,
    pub skipped_optional: Vec<String>,
    pub warnings: Vec<String>,
}

impl DependencyReport {
    pub fn quiet(&self) -> bool {
        self.installed.is_empty()
            && self.already_installed.is_empty()
            && self.skipped_optional.is_empty()
            && self.warnings.is_empty()
    }

    /// Compact suffix for browser/update status lines.
    pub fn summary(&self) -> String {
        let mut parts = Vec::new();
        if !self.installed.is_empty() {
            parts.push(format!(
                "{} required dependenc{} installed",
                self.installed.len(),
                if self.installed.len() == 1 {
                    "y"
                } else {
                    "ies"
                }
            ));
        }
        if !self.already_installed.is_empty() {
            parts.push(format!(
                "{} already installed",
                self.already_installed.len()
            ));
        }
        if !self.skipped_optional.is_empty() {
            parts.push(format!("{} optional skipped", self.skipped_optional.len()));
        }
        if !self.warnings.is_empty() {
            parts.push(format!("{} dependency warnings", self.warnings.len()));
        }
        parts.join("; ")
    }
}

pub struct InstallOutcome {
    pub path: PathBuf,
    pub dependencies: DependencyReport,
}

/// Install a Modrinth project version and, for mods, its required dependency
/// closure. `version == None` picks the newest compatible version, matching
/// `ModrinthApi::install_compatible`.
pub async fn install_modrinth_with_dependencies(
    api: &ModrinthApi,
    downloader: &Downloader,
    game_root: &Path,
    project: &SearchResult,
    version: Option<ModVersion>,
    resource_type: ResourceType,
    mc_version: &str,
    loader: &Loader,
) -> Result<InstallOutcome, PlatformError> {
    if resource_type == ResourceType::DataPack {
        return Err(PlatformError::Request("data packs require a world".into()));
    }
    if project.project_type != resource_type.modrinth_project_type() {
        return Err(PlatformError::Request("wrong project type".into()));
    }
    let version = match version {
        Some(version) => version,
        None => {
            let loaders: Vec<_> = modrinth_loader(resource_type, loader).into_iter().collect();
            let versions = api
                .versions(&project.project_id, &loaders, &[mc_version])
                .await?;
            versions.first().cloned().ok_or_else(|| {
                PlatformError::Request(format!("no compatible version for Minecraft {mc_version}"))
            })?
        }
    };
    let file = api
        .primary_file(&version)
        .ok_or_else(|| PlatformError::Request("version has no downloadable file".into()))?
        .clone();
    let path = api
        .install_file(downloader, game_root, &file, resource_type)
        .await?;
    if resource_type == ResourceType::Mod {
        updates::record_modrinth(game_root, &project.title, &version, &file);
    }
    let dependencies = if resource_type == ResourceType::Mod {
        resolve_modrinth_dependencies(
            api,
            downloader,
            game_root,
            mc_version,
            loader,
            &project.project_id,
            &version,
        )
        .await
    } else {
        DependencyReport::default()
    };
    Ok(InstallOutcome { path, dependencies })
}

/// Resolve and install the required dependencies of one already-selected
/// Modrinth version. The root project/version are considered already handled
/// and therefore act as cycle sentinels.
pub async fn resolve_modrinth_dependencies(
    api: &ModrinthApi,
    downloader: &Downloader,
    game_root: &Path,
    mc_version: &str,
    loader: &Loader,
    root_project_id: &str,
    root_version: &ModVersion,
) -> DependencyReport {
    let mut report = DependencyReport::default();
    let mut queue = VecDeque::new();
    let mut optional_seen = HashSet::new();
    push_modrinth_dependencies(
        &root_version.dependencies,
        &mut queue,
        &mut report,
        &mut optional_seen,
    );
    if queue.is_empty() {
        return report;
    }
    let Some(loader_name) = modrinth_loader(ResourceType::Mod, loader) else {
        report
            .warnings
            .push("Install a mod loader before mod dependencies can be resolved.".into());
        return report;
    };

    let installed_files = installed_file_names(game_root);
    let (indexed_modrinth, _) = updates::indexed_projects(game_root);
    let mut seen_projects = HashSet::from([root_project_id.to_owned()]);
    let mut seen_versions = HashSet::from([root_version.id.clone()]);

    while let Some(dependency) = queue.pop_front() {
        let version = match resolve_modrinth_dependency(
            api,
            &dependency,
            mc_version,
            loader_name,
            &indexed_modrinth,
            &seen_projects,
            &seen_versions,
            &mut report,
        )
        .await
        {
            Ok(Some(version)) => version,
            Ok(None) => continue,
            Err(error) => {
                report.warnings.push(format!(
                    "Could not resolve dependency {}: {error}",
                    dependency_label(&dependency)
                ));
                continue;
            }
        };

        if seen_projects.contains(&version.project_id) || seen_versions.contains(&version.id) {
            continue;
        }
        if indexed_modrinth.contains(&version.project_id) {
            report.already_installed.push(version.name.clone());
            continue;
        }
        if !modrinth_version_matches(&version, mc_version, loader_name) {
            report.warnings.push(format!(
                "{} is not compatible with Minecraft {mc_version} and the instance loader; skipping it.",
                version.name
            ));
            continue;
        }
        seen_projects.insert(version.project_id.clone());
        seen_versions.insert(version.id.clone());

        let Some(file) = api.primary_file(&version).cloned() else {
            report.warnings.push(format!(
                "{} has no downloadable file; skipping it.",
                version.name
            ));
            continue;
        };
        if locally_installed(&installed_files, &file.filename) {
            report.already_installed.push(version.name.clone());
            continue;
        }
        match api
            .install_file(downloader, game_root, &file, ResourceType::Mod)
            .await
        {
            Ok(_) => {
                updates::record_modrinth(game_root, &version.name, &version, &file);
                report.installed.push(version.name.clone());
                push_modrinth_dependencies(
                    &version.dependencies,
                    &mut queue,
                    &mut report,
                    &mut optional_seen,
                );
            }
            Err(error) => report.warnings.push(format!(
                "Could not install dependency {}: {error}",
                version.name
            )),
        }
    }
    report
}

#[allow(clippy::too_many_arguments)]
async fn resolve_modrinth_dependency(
    api: &ModrinthApi,
    dependency: &ModrinthDependency,
    mc_version: &str,
    loader_name: &str,
    indexed_projects: &HashSet<String>,
    seen_projects: &HashSet<String>,
    seen_versions: &HashSet<String>,
    report: &mut DependencyReport,
) -> Result<Option<ModVersion>, PlatformError> {
    if let Some(version_id) = dependency.version_id.as_deref().filter(|id| !id.is_empty()) {
        if seen_versions.contains(version_id) {
            return Ok(None);
        }
        return api.version(version_id).await.map(Some);
    }
    let Some(project_id) = dependency.project_id.as_deref().filter(|id| !id.is_empty()) else {
        report
            .warnings
            .push("A dependency had neither a project nor a version id; skipping it.".into());
        return Ok(None);
    };
    if indexed_projects.contains(project_id) || seen_projects.contains(project_id) {
        if indexed_projects.contains(project_id) {
            report.already_installed.push(project_id.to_owned());
        }
        return Ok(None);
    }
    let versions = api
        .versions(project_id, &[loader_name], &[mc_version])
        .await?;
    match versions.first() {
        Some(version) => Ok(Some(version.clone())),
        None => {
            report.warnings.push(format!(
                "No version of dependency {project_id} matches Minecraft {mc_version} and the instance loader."
            ));
            Ok(None)
        }
    }
}

fn push_modrinth_dependencies(
    dependencies: &[ModrinthDependency],
    queue: &mut VecDeque<ModrinthDependency>,
    report: &mut DependencyReport,
    optional_seen: &mut HashSet<String>,
) {
    for dependency in dependencies {
        match dependency.dependency_type.as_str() {
            "required" => queue.push_back(dependency.clone()),
            "optional" => {
                if optional_seen.insert(dependency_label(dependency)) {
                    report.skipped_optional.push(dependency_label(dependency));
                }
            }
            _ => {}
        }
    }
}

fn dependency_label(dependency: &ModrinthDependency) -> String {
    dependency
        .project_id
        .as_deref()
        .filter(|id| !id.is_empty())
        .or(dependency.version_id.as_deref())
        .unwrap_or("unknown")
        .to_owned()
}

fn modrinth_version_matches(version: &ModVersion, mc_version: &str, loader: &str) -> bool {
    version.game_versions.iter().any(|game| game == mc_version)
        && version.loaders.iter().any(|kind| kind == loader)
}

/// Install a CurseForge mod file (or the newest compatible file when
/// `file == None`) and its required dependency closure.
pub async fn install_curseforge_with_dependencies(
    api: &FlameApi,
    downloader: &Downloader,
    game_root: &Path,
    project_id: i64,
    file: Option<FlameFile>,
    mc_version: &str,
    loader: &Loader,
) -> Result<InstallOutcome, PlatformError> {
    let loader_id = curseforge_loader(loader).ok_or_else(|| {
        PlatformError::Request("Install a mod loader before browsing CurseForge mods.".into())
    })?;
    let user_picked = file.is_some();
    let root_file = match file {
        Some(file) => file,
        None => {
            api.compatible_mod_file(project_id, mc_version, loader_id)
                .await?
        }
    };
    let path = if user_picked {
        // Preserve the version picker's historical direct-file behavior.
        api.install_file(downloader, game_root, &root_file, ResourceType::Mod)
            .await?
    } else {
        // The compatible-file path preserves upstream's no-clobber behavior.
        api.install_mod_file(downloader, game_root, project_id, &root_file)
            .await?
    };
    if user_picked {
        updates::record_curseforge(game_root, project_id, &root_file);
    }
    let dependencies = resolve_curseforge_dependencies(
        api, downloader, game_root, mc_version, loader, project_id, &root_file,
    )
    .await;
    Ok(InstallOutcome { path, dependencies })
}

/// Resolve and install the required dependencies of one already-selected
/// CurseForge file.
pub async fn resolve_curseforge_dependencies(
    api: &FlameApi,
    downloader: &Downloader,
    game_root: &Path,
    mc_version: &str,
    loader: &Loader,
    root_project_id: i64,
    root_file: &FlameFile,
) -> DependencyReport {
    let mut report = DependencyReport::default();
    let mut queue = VecDeque::new();
    let mut optional_seen = HashSet::new();
    push_curseforge_dependencies(
        &root_file.dependencies,
        &mut queue,
        &mut report,
        &mut optional_seen,
    );
    if queue.is_empty() {
        return report;
    }
    let Some(loader_id) = curseforge_loader(loader) else {
        report
            .warnings
            .push("Install a mod loader before mod dependencies can be resolved.".into());
        return report;
    };

    let installed_files = installed_file_names(game_root);
    let (_, indexed_curseforge) = updates::indexed_projects(game_root);
    let mut seen_projects = HashSet::from([root_project_id]);

    while let Some(dependency) = queue.pop_front() {
        if dependency.mod_id <= 0 || seen_projects.contains(&dependency.mod_id) {
            continue;
        }
        seen_projects.insert(dependency.mod_id);
        if indexed_curseforge.contains(&dependency.mod_id) {
            report.already_installed.push(dependency.mod_id.to_string());
            continue;
        }
        let file = match api
            .compatible_mod_file(dependency.mod_id, mc_version, loader_id)
            .await
        {
            Ok(file) => file,
            Err(error) => {
                report.warnings.push(format!(
                    "Could not resolve dependency {} for Minecraft {mc_version} and the instance loader: {error}",
                    dependency.mod_id
                ));
                continue;
            }
        };
        if locally_installed(&installed_files, &file.fileName) {
            report.already_installed.push(flame_file_title(&file));
            continue;
        }
        match api
            .install_mod_file(downloader, game_root, dependency.mod_id, &file)
            .await
        {
            Ok(_) => {
                report.installed.push(flame_file_title(&file));
                push_curseforge_dependencies(
                    &file.dependencies,
                    &mut queue,
                    &mut report,
                    &mut optional_seen,
                );
            }
            Err(error) => report.warnings.push(format!(
                "Could not install dependency {}: {error}",
                flame_file_title(&file)
            )),
        }
    }
    report
}

fn push_curseforge_dependencies(
    dependencies: &[FlameDependency],
    queue: &mut VecDeque<FlameDependency>,
    report: &mut DependencyReport,
    optional_seen: &mut HashSet<i64>,
) {
    for dependency in dependencies {
        match dependency.relation_type {
            CURSEFORGE_REQUIRED => queue.push_back(dependency.clone()),
            CURSEFORGE_OPTIONAL => {
                if optional_seen.insert(dependency.mod_id) {
                    report.skipped_optional.push(dependency.mod_id.to_string());
                }
            }
            _ => {}
        }
    }
}

fn flame_file_title(file: &FlameFile) -> String {
    if file.displayName.is_empty() {
        file.fileName.clone()
    } else {
        file.displayName.clone()
    }
}

fn installed_file_names(game_root: &Path) -> HashSet<String> {
    std::fs::read_dir(game_root.join(ResourceType::Mod.folder()))
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect()
}

fn locally_installed(installed: &HashSet<String>, candidate: &str) -> bool {
    !candidate.is_empty()
        && installed
            .iter()
            .any(|name| lax_compare(name, candidate, false))
}

/// Prism's forgiving filename comparison: case-insensitive and treating
/// separators as whitespace. With `exclude_digits`, digits are separators too
/// (used by upstream only for its "maybe installed" review hint).
fn lax_compare(filesystem_name: &str, metadata_name: &str, exclude_digits: bool) -> bool {
    fn normalize(value: &str, exclude_digits: bool) -> String {
        value
            .to_lowercase()
            .chars()
            .map(|ch| {
                if matches!(ch, '-' | '+' | '.' | '_') || (exclude_digits && ch.is_ascii_digit()) {
                    ' '
                } else {
                    ch
                }
            })
            .collect::<String>()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    }
    normalize(filesystem_name, exclude_digits) == normalize(metadata_name, exclude_digits)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha1::{Digest, Sha1};
    use std::io::{BufRead, Write};
    use std::net::TcpListener;

    fn serve(
        listener: TcpListener,
        responses: Vec<(Vec<&'static str>, Vec<u8>)>,
    ) -> std::thread::JoinHandle<()> {
        std::thread::spawn(move || {
            for (parts, body) in responses {
                let (mut stream, _) = listener.accept().unwrap();
                let mut reader = std::io::BufReader::new(&mut stream);
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                assert!(
                    parts.iter().all(|part| line.contains(part)),
                    "request {line} did not contain {parts:?}"
                );
                loop {
                    line.clear();
                    if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                        break;
                    }
                }
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                )
                .unwrap();
                stream.write_all(&body).unwrap();
            }
        })
    }

    fn sha1_text(bytes: &[u8]) -> String {
        hex::encode(Sha1::digest(bytes))
    }

    fn modrinth_version(
        id: &str,
        project: &str,
        name: &str,
        filename: &str,
        url: &str,
        hash: &str,
        game_versions: &[&str],
        loaders: &[&str],
        dependencies: serde_json::Value,
    ) -> serde_json::Value {
        serde_json::json!({
            "id": id,
            "project_id": project,
            "name": name,
            "version_number": "1.0",
            "version_type": "release",
            "loaders": loaders,
            "game_versions": game_versions,
            "date_published": "2026-01-01T00:00:00Z",
            "files": [{
                "url": url,
                "filename": filename,
                "primary": true,
                "size": 4,
                "hashes": {"sha1": hash}
            }],
            "dependencies": dependencies,
        })
    }

    fn search_result(project_id: &str) -> SearchResult {
        serde_json::from_value(serde_json::json!({
            "slug": project_id,
            "title": "Root Mod",
            "description": "",
            "project_id": project_id,
            "project_type": "mod",
            "downloads": 1,
            "versions": ["1.20.1"]
        }))
        .unwrap()
    }

    #[tokio::test]
    async fn modrinth_required_dependencies_are_recursive_cycle_safe_and_skip_optional() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let root = b"root";
        let dep_a = b"dep-a";
        let dep_b = b"dep-b";
        let version = |id, project, name, filename, bytes: &[u8], deps| {
            modrinth_version(
                id,
                project,
                name,
                filename,
                &format!("{base}/{filename}"),
                &sha1_text(bytes),
                &["1.20.1"],
                &["fabric"],
                deps,
            )
        };
        let root_version = version(
            "root-version",
            "root-project",
            "Root Mod",
            "root.jar",
            root,
            serde_json::json!([
                {"project_id": "dep-a", "version_id": null, "dependency_type": "required"},
                {"project_id": "optional-project", "version_id": null, "dependency_type": "optional"},
                {"project_id": "embedded-project", "version_id": null, "dependency_type": "embedded"}
            ]),
        );
        let a_version = version(
            "a-version",
            "dep-a",
            "Dependency A",
            "dep-a.jar",
            dep_a,
            serde_json::json!([
                {"project_id": "dep-b", "version_id": null, "dependency_type": "required"}
            ]),
        );
        let b_version = version(
            "b-version",
            "dep-b",
            "Dependency B",
            "dep-b.jar",
            dep_b,
            serde_json::json!([
                {"project_id": "dep-a", "version_id": null, "dependency_type": "required"},
                {"project_id": "root-project", "version_id": null, "dependency_type": "required"}
            ]),
        );
        let done = serve(
            listener,
            vec![
                (
                    vec!["GET /project/root-project/version"],
                    serde_json::json!([root_version]).to_string().into_bytes(),
                ),
                (vec!["GET /root.jar"], root.to_vec()),
                (
                    vec!["GET /project/dep-a/version"],
                    serde_json::json!([a_version]).to_string().into_bytes(),
                ),
                (vec!["GET /dep-a.jar"], dep_a.to_vec()),
                (
                    vec!["GET /project/dep-b/version"],
                    serde_json::json!([b_version]).to_string().into_bytes(),
                ),
                (vec!["GET /dep-b.jar"], dep_b.to_vec()),
            ],
        );

        let temp = tempfile::tempdir().unwrap();
        let api = ModrinthApi::with_test_endpoint(base);
        let outcome = install_modrinth_with_dependencies(
            &api,
            &Downloader::new(),
            temp.path(),
            &search_result("root-project"),
            None,
            ResourceType::Mod,
            "1.20.1",
            &Loader::Fabric {
                version: "0.16.14".into(),
            },
        )
        .await
        .unwrap();
        done.join().unwrap();

        assert_eq!(outcome.path, temp.path().join("mods/root.jar"));
        assert_eq!(outcome.dependencies.installed.len(), 2);
        assert!(outcome
            .dependencies
            .installed
            .iter()
            .any(|name| name == "Dependency A"));
        assert!(outcome
            .dependencies
            .installed
            .iter()
            .any(|name| name == "Dependency B"));
        assert_eq!(
            outcome.dependencies.skipped_optional,
            vec!["optional-project"]
        );
        assert!(outcome.dependencies.warnings.is_empty());
        assert_eq!(
            std::fs::read(temp.path().join("mods/dep-a.jar")).unwrap(),
            dep_a
        );
        assert_eq!(
            std::fs::read(temp.path().join("mods/dep-b.jar")).unwrap(),
            dep_b
        );
    }

    #[tokio::test]
    async fn modrinth_exact_dependency_versions_must_match_game_version_and_loader() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let root = b"root";
        let bad = b"bad";
        let root_version = modrinth_version(
            "root-version",
            "root-project",
            "Root Mod",
            "root.jar",
            &format!("{base}/root.jar"),
            &sha1_text(root),
            &["1.20.1"],
            &["fabric"],
            serde_json::json!([
                {"project_id": null, "version_id": "bad-version", "dependency_type": "required"}
            ]),
        );
        let bad_version = modrinth_version(
            "bad-version",
            "bad-project",
            "Bad Dependency",
            "bad.jar",
            &format!("{base}/bad.jar"),
            &sha1_text(bad),
            &["1.21"],
            &["fabric"],
            serde_json::json!([]),
        );
        let done = serve(
            listener,
            vec![
                (
                    vec!["GET /project/root-project/version"],
                    serde_json::json!([root_version]).to_string().into_bytes(),
                ),
                (vec!["GET /root.jar"], root.to_vec()),
                (
                    vec!["GET /version/bad-version"],
                    bad_version.to_string().into_bytes(),
                ),
            ],
        );

        let temp = tempfile::tempdir().unwrap();
        let api = ModrinthApi::with_test_endpoint(base);
        let outcome = install_modrinth_with_dependencies(
            &api,
            &Downloader::new(),
            temp.path(),
            &search_result("root-project"),
            None,
            ResourceType::Mod,
            "1.20.1",
            &Loader::Fabric {
                version: "0.16.14".into(),
            },
        )
        .await
        .unwrap();
        done.join().unwrap();

        assert!(outcome.dependencies.installed.is_empty());
        assert_eq!(outcome.dependencies.warnings.len(), 1);
        assert!(outcome.dependencies.warnings[0].contains("not compatible"));
        assert!(!temp.path().join("mods/bad.jar").exists());
    }

    fn flame_file(
        id: i64,
        project: i64,
        filename: &str,
        bytes: &[u8],
        base: &str,
        dependencies: serde_json::Value,
    ) -> serde_json::Value {
        serde_json::json!({
            "id": id,
            "modId": project,
            "displayName": filename.trim_end_matches(".jar"),
            "fileName": filename,
            "downloadUrl": format!("{base}/{filename}"),
            "fileLength": bytes.len(),
            "gameVersions": ["1.20.1"],
            "fileDate": "2026-01-01T00:00:00Z",
            "releaseType": 1,
            "hashes": [{"algo": 1, "value": sha1_text(bytes)}],
            "dependencies": dependencies,
        })
    }

    fn flame_page(file: serde_json::Value) -> Vec<u8> {
        serde_json::json!({
            "data": [file],
            "pagination": {"index": 0, "totalCount": 1}
        })
        .to_string()
        .into_bytes()
    }

    #[tokio::test]
    async fn curseforge_required_dependencies_are_recursive_cycle_safe_and_skip_optional() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let root = b"cf-root";
        let dep = b"cf-dep";
        let root_file = flame_file(
            11,
            100,
            "cf-root.jar",
            root,
            &base,
            serde_json::json!([
                {"modId": 200, "relationType": 3},
                {"modId": 300, "relationType": 2},
                {"modId": 400, "relationType": 1}
            ]),
        );
        let dep_file = flame_file(
            22,
            200,
            "cf-dep.jar",
            dep,
            &base,
            serde_json::json!([{"modId": 100, "relationType": 3}]),
        );
        let done = serve(
            listener,
            vec![
                (vec!["GET /mods/100/files?"], flame_page(root_file)),
                (vec!["GET /cf-root.jar"], root.to_vec()),
                (vec!["GET /mods/200/files?"], flame_page(dep_file)),
                (vec!["GET /cf-dep.jar"], dep.to_vec()),
            ],
        );

        let temp = tempfile::tempdir().unwrap();
        let api = FlameApi::with_test_endpoint(base);
        let outcome = install_curseforge_with_dependencies(
            &api,
            &Downloader::new(),
            temp.path(),
            100,
            None,
            "1.20.1",
            &Loader::Fabric {
                version: "0.16.14".into(),
            },
        )
        .await
        .unwrap();
        done.join().unwrap();

        assert_eq!(outcome.path, temp.path().join("mods/cf-root.jar"));
        assert_eq!(outcome.dependencies.installed.len(), 1);
        assert_eq!(outcome.dependencies.skipped_optional, vec!["300"]);
        assert!(outcome.dependencies.warnings.is_empty());
        assert_eq!(
            std::fs::read(temp.path().join("mods/cf-dep.jar")).unwrap(),
            dep
        );
    }

    #[test]
    fn lax_file_comparison_matches_upstream_separator_rules() {
        assert!(lax_compare(
            "Sodium-Extra 1.0.jar",
            "sodium_extra-1.0.jar",
            false
        ));
        assert!(!lax_compare("sodium-1.0.jar", "sodium-2.0.jar", false));
        assert!(lax_compare("sodium-1.0.jar", "sodium-2.0.jar", true));
    }
}
