//! Java detection, validation and managed runtime installation.
//!
//! Runtime downloads follow PrismLauncher's `net.minecraft.java` metadata
//! (which itself points at Mojang manifests on mainstream platforms and at
//! Adoptium archives where Mojang publishes no runtime). The metadata route
//! is used instead of calling Adoptium's API directly because one document
//! provides the runtime component name, platform, checksum and archive kind.

use crate::net::{DownloadRequest, Downloader, NetError};
use sha1::Digest;
use std::ffi::OsString;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::mpsc::UnboundedSender;

/// Find a usable `java` executable: JAVA_HOME, PATH, and common install
/// locations.
pub fn find_java() -> Option<PathBuf> {
    java_candidates().into_iter().next()
}

/// Every `java` executable found in JAVA_HOME, PATH and the common install
/// locations, in that order. Launcher-managed runtime directories are not
/// system Java candidates; callers that want them pass their parent directory
/// to `detect_installs` explicitly.
fn system_java_candidates() -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    if let Ok(home) = std::env::var("JAVA_HOME") {
        let candidate = Path::new(&home).join("bin").join(java_binary_name());
        if candidate.exists() {
            candidates.push(candidate);
        }
    }
    if let Ok(path) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path) {
            let candidate = dir.join(java_binary_name());
            if candidate.is_file() {
                candidates.push(candidate);
            }
        }
    }
    candidates.extend(common_java_dirs().iter().flat_map(|dir| runtimes_in(dir)));
    candidates
}

fn java_candidates() -> Vec<PathBuf> {
    system_java_candidates()
}

/// `java` executables of the runtimes directly under `dir`.
fn runtimes_in(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut runtimes: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().map_or(true, |ext| ext != "partial"))
        .filter_map(|path| runtime_java_binary(&path))
        .collect();
    runtimes.sort();
    runtimes
}

/// The `java` executable of a runtime directory (a JDK/JRE home, or a macOS
/// `jre.bundle` as shipped by Mojang).
pub fn runtime_java_binary(runtime_dir: &Path) -> Option<PathBuf> {
    [
        runtime_dir.join("bin"),
        runtime_dir.join("jre.bundle/Contents/Home/bin"),
    ]
    .into_iter()
    .map(|bin| bin.join(java_binary_name()))
    .find(|java| java.is_file())
}

/// An installed Java and the result of its pre-launch probe.
#[derive(Debug, Clone, PartialEq)]
pub struct JavaInstall {
    pub path: PathBuf,
    pub version: JavaVersion,
    pub architecture: Option<String>,
    pub vendor: Option<String>,
    pub bitness: Bitness,
}

fn dedup_candidates(candidates: impl IntoIterator<Item = PathBuf>) -> Vec<PathBuf> {
    let mut seen = std::collections::HashSet::new();
    candidates
        .into_iter()
        .filter(|path| seen.insert(std::fs::canonicalize(path).unwrap_or_else(|_| path.clone())))
        .collect()
}

fn detect_in(candidates: Vec<PathBuf>) -> Vec<JavaInstall> {
    dedup_candidates(candidates)
        .into_iter()
        .filter_map(|path| validate_java(&path).ok())
        .collect()
}

/// Java installations visible to the operating system (JAVA_HOME, PATH and
/// platform JDK directories), excluding launcher-managed runtimes.
pub fn detect_system_installs() -> Vec<JavaInstall> {
    detect_in(system_java_candidates())
}

/// Every Java found under `extra_dirs` (each holding runtime directories)
/// and in the system locations `find_java` searches, with its version.
/// Mirrors `JavaInstallList`.
pub fn detect_installs(extra_dirs: &[PathBuf]) -> Vec<JavaInstall> {
    detect_in(
        extra_dirs
            .iter()
            .flat_map(|dir| runtimes_in(dir))
            .chain(java_candidates())
            .collect(),
    )
}

/// The first install whose major version is one of `majors`, preferring
/// earlier majors. Installs known to have the wrong pointer width for this
/// host are skipped; unknown bitness is left to the final validation warning.
pub fn compatible_install<'a>(
    installs: &'a [JavaInstall],
    majors: &[u32],
) -> Option<&'a JavaInstall> {
    majors.iter().find_map(|major| {
        installs
            .iter()
            .find(|java| java.version.major == *major && bitness_matches_host(java.bitness))
    })
}

fn java_binary_name() -> &'static str {
    if cfg!(windows) {
        "java.exe"
    } else {
        "java"
    }
}

fn common_java_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Ok(home) = std::env::var("HOME") {
        let home = PathBuf::from(home);
        dirs.push(home.join(".jdks"));
        #[cfg(target_os = "macos")]
        dirs.push(home.join("Library/Java/JavaVirtualMachines"));
    }
    #[cfg(target_os = "linux")]
    dirs.push(PathBuf::from("/usr/lib/jvm"));
    dirs
}

/// Parsed `java -version` output.
#[derive(Debug, Clone, PartialEq)]
pub struct JavaVersion {
    pub major: u32,
    pub raw: String,
}

/// The pointer width reported by a Java runtime.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bitness {
    ThirtyTwo,
    SixtyFour,
    Unknown,
}

impl Bitness {
    pub fn label(self) -> &'static str {
        match self {
            Self::ThirtyTwo => "32-bit",
            Self::SixtyFour => "64-bit",
            Self::Unknown => "unknown bitness",
        }
    }
}

pub fn host_bitness() -> Bitness {
    if cfg!(target_pointer_width = "64") {
        Bitness::SixtyFour
    } else {
        Bitness::ThirtyTwo
    }
}

pub fn bitness_matches_host(bitness: Bitness) -> bool {
    bitness == Bitness::Unknown || bitness == host_bitness()
}

/// Parse the major version out of `openjdk version "17.0.2"` style output.
pub fn parse_java_version(text: &str) -> Option<JavaVersion> {
    for line in text.lines() {
        let Some(quote_start) = line.find('"') else {
            continue;
        };
        let Some(rest) = line.get(quote_start + 1..) else {
            continue;
        };
        let Some(quote_end) = rest.find('"') else {
            continue;
        };
        let version = &rest[..quote_end];
        let major: u32 = if let Some(rest) = version.strip_prefix("1.") {
            let Some(part) = rest.split('.').next() else {
                continue;
            };
            let Ok(major) = part.parse() else { continue };
            major
        } else {
            let Some(part) = version.split('.').next() else {
                continue;
            };
            let Ok(major) = part.parse() else { continue };
            major
        };
        return Some(JavaVersion {
            major,
            raw: version.to_string(),
        });
    }
    None
}

fn property_value<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    text.lines().find_map(|line| {
        let line = line.trim();
        let rest = line.strip_prefix(key)?.trim_start();
        let value = rest.strip_prefix('=')?.trim();
        (!value.is_empty()).then_some(value)
    })
}

/// Infer pointer width from JVM output and/or an `os.arch` value.
pub fn infer_bitness(text: &str, architecture: Option<&str>) -> Bitness {
    let lower = text.to_ascii_lowercase();
    if lower.contains("64-bit") {
        return Bitness::SixtyFour;
    }
    if lower.contains("32-bit") {
        return Bitness::ThirtyTwo;
    }
    match architecture
        .unwrap_or_default()
        .to_ascii_lowercase()
        .as_str()
    {
        "x86_64" | "amd64" | "aarch64" | "arm64" | "riscv64" | "ppc64" | "ppc64le" | "s390x"
        | "loongarch64" => Bitness::SixtyFour,
        "x86" | "i386" | "i486" | "i586" | "i686" | "arm" | "arm32" | "ppc" => Bitness::ThirtyTwo,
        _ => Bitness::Unknown,
    }
}

#[derive(Debug)]
struct Probe {
    output: Output,
    timed_out: bool,
}

fn read_pipe(
    pipe: impl Read + Send + 'static,
) -> std::thread::JoinHandle<std::io::Result<Vec<u8>>> {
    std::thread::spawn(move || {
        let mut pipe = pipe;
        let mut bytes = Vec::new();
        pipe.read_to_end(&mut bytes).map(|_| bytes)
    })
}

fn run_with_timeout(java_path: &Path, args: &[&str], timeout: Duration) -> std::io::Result<Probe> {
    let mut command = Command::new(java_path);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn()?;
    let stdout = child.stdout.take().map(read_pipe);
    let stderr = child.stderr.take().map(read_pipe);
    let deadline = Instant::now() + timeout;
    let (status, timed_out) = loop {
        match child.try_wait()? {
            Some(status) => break (status, false),
            None if Instant::now() >= deadline => {
                let _ = child.kill();
                break (child.wait()?, true);
            }
            None => std::thread::sleep(Duration::from_millis(10)),
        }
    };
    let collect = |pipe: Option<std::thread::JoinHandle<std::io::Result<Vec<u8>>>>| {
        pipe.and_then(|pipe| pipe.join().ok().and_then(Result::ok))
            .unwrap_or_default()
    };
    Ok(Probe {
        output: Output {
            status,
            stdout: collect(stdout),
            stderr: collect(stderr),
        },
        timed_out,
    })
}

fn probe_output(output: &Output) -> String {
    let mut text = String::from_utf8_lossy(&output.stderr).into_owned();
    if text.is_empty() {
        text = String::from_utf8_lossy(&output.stdout).into_owned();
    } else {
        let stdout = String::from_utf8_lossy(&output.stdout);
        if !stdout.is_empty() {
            text.push('\n');
            text.push_str(&stdout);
        }
    }
    const CAP: usize = 4000;
    if text.len() > CAP {
        text.truncate(CAP);
        text.push_str("…");
    }
    text
}

#[derive(Debug, thiserror::Error)]
pub enum JavaCheckError {
    #[error("Java at {path} could not be started: {error}")]
    Spawn { path: String, error: String },
    #[error("Java at {path} did not finish within 10 seconds")]
    Timeout { path: String },
    #[error("Java at {path} failed while reporting its version ({status}){output}")]
    Failed {
        path: String,
        status: String,
        output: String,
    },
    #[error("Java at {path} did not report a usable version{output}")]
    InvalidData { path: String, output: String },
}

impl JavaCheckError {
    fn spawn(path: &Path, error: std::io::Error) -> Self {
        Self::Spawn {
            path: path.display().to_string(),
            error: error.to_string(),
        }
    }
}

const JAVA_CHECK_TIMEOUT: Duration = Duration::from_secs(10);

/// Verify that a Java executable starts and reports its version. Modern
/// OpenJDK-like runtimes are additionally asked for `os.arch`; plain
/// `-version` remains the compatibility fallback for other JVMs.
pub fn validate_java(java_path: &Path) -> Result<JavaInstall, JavaCheckError> {
    let detailed = run_with_timeout(
        java_path,
        &["-XshowSettings:properties", "-version"],
        JAVA_CHECK_TIMEOUT,
    )
    .map_err(|error| JavaCheckError::spawn(java_path, error))?;
    if detailed.timed_out {
        return Err(JavaCheckError::Timeout {
            path: java_path.display().to_string(),
        });
    }
    let detailed_text = probe_output(&detailed.output);
    if detailed.output.status.success() {
        if let Some(version) = parse_java_version(&detailed_text) {
            let architecture = property_value(&detailed_text, "os.arch").map(str::to_owned);
            let vendor = property_value(&detailed_text, "java.vendor").map(str::to_owned);
            return Ok(JavaInstall {
                path: java_path.to_path_buf(),
                bitness: infer_bitness(&detailed_text, architecture.as_deref()),
                version,
                architecture,
                vendor,
            });
        }
    }

    let plain = run_with_timeout(java_path, &["-version"], JAVA_CHECK_TIMEOUT)
        .map_err(|error| JavaCheckError::spawn(java_path, error))?;
    if plain.timed_out {
        return Err(JavaCheckError::Timeout {
            path: java_path.display().to_string(),
        });
    }
    let text = probe_output(&plain.output);
    if !plain.output.status.success() {
        let output = (!text.trim().is_empty())
            .then(|| format!(":\n{text}"))
            .unwrap_or_default();
        return Err(JavaCheckError::Failed {
            path: java_path.display().to_string(),
            status: plain.output.status.to_string(),
            output,
        });
    }
    let Some(version) = parse_java_version(&text) else {
        let output = (!text.trim().is_empty())
            .then(|| format!(":\n{text}"))
            .unwrap_or_default();
        return Err(JavaCheckError::InvalidData {
            path: java_path.display().to_string(),
            output,
        });
    };
    Ok(JavaInstall {
        path: java_path.to_path_buf(),
        bitness: infer_bitness(&text, None),
        version,
        architecture: None,
        vendor: None,
    })
}

/// Run `java -version` and parse the major version (e.g. 8, 17, 21).
pub fn check_java(java_path: &Path) -> Option<JavaVersion> {
    validate_java(java_path).ok().map(|java| java.version)
}

/// Java majors a Minecraft version needs when its metadata does not carry
/// Mojang's `javaVersion` object. This mirrors the well-known requirement
/// boundaries: before 1.17 = 8, 1.17 = 16/17, 1.18 through 1.20.4 = 17,
/// 1.20.5 and later = 21. Snapshot labels use their first requirement-change
/// week where one can be identified.
pub fn compatible_java_majors_for_minecraft(mc_version: &str) -> Vec<u32> {
    if let Some((minor, patch)) = release_numbers(mc_version) {
        return match minor {
            0..=16 => vec![8],
            17 => vec![16, 17],
            18..=19 => vec![17],
            20 if patch >= 5 => vec![21],
            20 => vec![17],
            _ => vec![21],
        };
    }
    snapshot_numbers(mc_version)
        .map(|(year, week)| {
            if year > 24 || (year == 24 && week >= 14) {
                vec![21]
            } else if year > 21 || (year == 21 && week >= 37) {
                vec![17]
            } else if year == 21 && week >= 19 {
                vec![16, 17]
            } else {
                vec![8]
            }
        })
        .unwrap_or_default()
}

fn release_numbers(version: &str) -> Option<(u32, u32)> {
    let mut parts = version.split('.');
    if parts.next()?.parse::<u32>().ok()? != 1 {
        return None;
    }
    let minor = parts.next()?.parse::<u32>().ok()?;
    let patch = parts
        .next()
        .and_then(|part| {
            let digits: String = part.chars().take_while(char::is_ascii_digit).collect();
            (!digits.is_empty()).then(|| digits.parse().ok()).flatten()
        })
        .unwrap_or(0);
    Some((minor, patch))
}

fn snapshot_numbers(version: &str) -> Option<(u32, u32)> {
    let bytes = version.as_bytes();
    if bytes.len() < 6 || bytes[2] != b'w' {
        return None;
    }
    let year = version.get(..2)?.parse().ok()?;
    let week = version.get(3..5)?.parse().ok()?;
    Some((year, week))
}

/// Mojang's runtime component name for a major, used when old/custom
/// Minecraft metadata does not name one.
pub fn runtime_component_for_major(major: u32) -> Option<&'static str> {
    match major {
        8 => Some("jre-legacy"),
        16 => Some("java-runtime-alpha"),
        17 => Some("java-runtime-gamma"),
        21 => Some("java-runtime-delta"),
        25 => Some("java-runtime-epsilon"),
        _ => None,
    }
}

pub fn runtime_metadata_url(major: u32) -> String {
    format!("https://meta.prismlauncher.org/v1/net.minecraft.java/java{major}.json")
}

fn lock_runtime_installs(java_dir: &Path) -> std::io::Result<std::fs::File> {
    std::fs::create_dir_all(java_dir)?;
    let file = std::fs::File::options()
        .write(true)
        .create(true)
        .truncate(false)
        .open(java_dir.join(".install.lock"))?;
    fs2::FileExt::lock_exclusive(&file)?;
    Ok(file)
}

#[derive(Debug, thiserror::Error)]
pub enum JavaDownloadError {
    #[error(transparent)]
    Net(#[from] NetError),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error("Mojang/Prism publish no Java runtimes for {os}-{arch}", os = std::env::consts::OS, arch = std::env::consts::ARCH)]
    UnsupportedPlatform,
    #[error("no {component} Java runtime is published for {os}")]
    Unavailable { component: String, os: String },
    #[error("malformed Java runtime metadata: {0}")]
    BadManifest(String),
    #[error("checksum mismatch for {target}: expected {expected}, got {actual}")]
    Checksum {
        target: String,
        expected: String,
        actual: String,
    },
    #[error("unsupported checksum type {0}")]
    UnsupportedChecksum(String),
    #[error("unsupported Java archive: {0}")]
    UnsupportedArchive(String),
    #[error("no downloadable compatible Java runtime: {0}")]
    NoRuntime(String),
}

/// Prism metadata's name for this platform.
pub fn prism_runtime_os() -> Option<&'static str> {
    Some(match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => "linux-x64",
        ("linux", "x86") => "linux-x86",
        ("linux", "aarch64") => "linux-arm64",
        ("linux", "arm") => "linux-arm",
        ("linux", "riscv64") => "linux-riscv64",
        ("macos", "x86_64") => "mac-os-x64",
        ("macos", "x86") => "mac-os-x86",
        ("macos", "aarch64") => "mac-os-arm64",
        ("windows", "x86_64") => "windows-x64",
        ("windows", "x86") => "windows-x86",
        ("windows", "aarch64") => "windows-arm64",
        _ => return None,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuntimeDownloadType {
    Manifest,
    Archive,
}

/// One downloadable runtime entry from `net.minecraft.java`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JavaRuntimeDownload {
    pub name: String,
    pub vendor: String,
    pub url: String,
    pub download_type: RuntimeDownloadType,
    pub runtime_os: String,
    pub checksum_type: Option<String>,
    pub checksum_hash: Option<String>,
    pub major: u32,
}

fn parse_runtime_download(entry: &serde_json::Value) -> Option<JavaRuntimeDownload> {
    let download_type = match entry["downloadType"].as_str()? {
        "manifest" => RuntimeDownloadType::Manifest,
        "archive" => RuntimeDownloadType::Archive,
        _ => return None,
    };
    Some(JavaRuntimeDownload {
        name: entry["name"].as_str()?.to_owned(),
        vendor: entry["vendor"].as_str().unwrap_or("unknown").to_owned(),
        url: entry["url"].as_str()?.to_owned(),
        download_type,
        runtime_os: entry["runtimeOS"].as_str()?.to_owned(),
        checksum_type: entry["checksum"]["type"].as_str().map(str::to_owned),
        checksum_hash: entry["checksum"]["hash"].as_str().map(str::to_owned),
        major: u32::try_from(entry["version"]["major"].as_u64()?).ok()?,
    })
}

/// Pick the runtime for `os` from a parsed `java<N>.json` document. The
/// Minecraft component name is preferred; if old metadata named a nonexistent
/// or incompatible component, the first runtime for the requested major is a
/// deliberate compatibility fallback (Prism metadata orders newest first).
pub fn select_runtime_download(
    document: &serde_json::Value,
    component: Option<&str>,
    os: &str,
) -> Result<JavaRuntimeDownload, JavaDownloadError> {
    let runtimes: Vec<JavaRuntimeDownload> = document["runtimes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(parse_runtime_download)
        .filter(|runtime| runtime.runtime_os == os)
        .collect();
    if let Some(component) = component {
        if let Some(runtime) = runtimes.iter().find(|runtime| runtime.name == component) {
            return Ok(runtime.clone());
        }
    }
    if component.is_none() {
        if let Some(runtime) = runtimes.first() {
            return Ok(runtime.clone());
        }
    } else if let Some(runtime) = runtimes.first() {
        return Ok(runtime.clone());
    }
    Err(JavaDownloadError::Unavailable {
        component: component.unwrap_or("compatible").to_owned(),
        os: os.to_owned(),
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JavaInstallProgress {
    FetchingMetadata { major: u32 },
    DownloadingRuntime { name: String },
    FileFinished { finished: usize, total: usize },
    ExtractingRuntime { name: String },
    Installed { name: String, cached: bool },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledJavaRuntime {
    pub java: PathBuf,
    pub component: String,
    pub major: u32,
    pub vendor: String,
    pub cached: bool,
}

/// Ensure a compatible managed runtime exists, downloading one through
/// PrismLauncher's runtime metadata when necessary. Majors are tried in
/// preference order, mirroring `AutoInstallJava::tryNextMajorJava`.
pub async fn install_java_runtime(
    downloader: &Arc<Downloader>,
    java_dir: &Path,
    component_hint: Option<&str>,
    majors: &[u32],
    progress: UnboundedSender<JavaInstallProgress>,
) -> Result<InstalledJavaRuntime, JavaDownloadError> {
    let os = prism_runtime_os().ok_or(JavaDownloadError::UnsupportedPlatform)?;
    if majors.is_empty() {
        return Err(JavaDownloadError::BadManifest(
            "no Java major versions requested".into(),
        ));
    }
    let lock_dir = java_dir.to_path_buf();
    let _guard = tokio::task::spawn_blocking(move || lock_runtime_installs(&lock_dir))
        .await
        .map_err(std::io::Error::other)??;

    // A cached runtime is reusable even when the metadata service is offline.
    // Check it inside the installer lock so a concurrent installer that has
    // just published the runtime is observed before any network use.
    for &major in majors {
        let component = component_hint.or_else(|| runtime_component_for_major(major));
        if let Some(component) = component {
            if let Some(java) = runtime_java_binary(&java_dir.join(component)) {
                let _ = progress.send(JavaInstallProgress::Installed {
                    name: component.to_owned(),
                    cached: true,
                });
                return Ok(InstalledJavaRuntime {
                    java,
                    component: component.to_owned(),
                    major,
                    vendor: "cached".into(),
                    cached: true,
                });
            }
        }
    }

    let mut errors = Vec::new();
    for &major in majors {
        let _ = progress.send(JavaInstallProgress::FetchingMetadata { major });
        let url = runtime_metadata_url(major);
        let document = match downloader.get_json(&url).await {
            Ok(document) => document,
            Err(error) => {
                errors.push(format!("Java {major}: {error}"));
                continue;
            }
        };
        let hint = component_hint.or_else(|| runtime_component_for_major(major));
        let runtime = match select_runtime_download(&document, hint, os) {
            Ok(runtime) => runtime,
            Err(error) => {
                errors.push(format!("Java {major}: {error}"));
                continue;
            }
        };
        if let Some(java) = runtime_java_binary(&java_dir.join(&runtime.name)) {
            let _ = progress.send(JavaInstallProgress::Installed {
                name: runtime.name.clone(),
                cached: true,
            });
            return Ok(InstalledJavaRuntime {
                java,
                component: runtime.name,
                major,
                vendor: runtime.vendor,
                cached: true,
            });
        }
        match install_selected_runtime(downloader, java_dir, &runtime, progress.clone()).await {
            Ok(java) => {
                let _ = progress.send(JavaInstallProgress::Installed {
                    name: runtime.name.clone(),
                    cached: false,
                });
                return Ok(InstalledJavaRuntime {
                    java,
                    component: runtime.name,
                    major,
                    vendor: runtime.vendor,
                    cached: false,
                });
            }
            Err(error) => errors.push(format!("Java {major}: {error}")),
        }
    }
    Err(JavaDownloadError::NoRuntime(format!(
        "tried Java {}; {}",
        majors
            .iter()
            .map(u32::to_string)
            .collect::<Vec<_>>()
            .join(", "),
        errors.join("; ")
    )))
}

async fn install_selected_runtime(
    downloader: &Arc<Downloader>,
    java_dir: &Path,
    runtime: &JavaRuntimeDownload,
    progress: UnboundedSender<JavaInstallProgress>,
) -> Result<PathBuf, JavaDownloadError> {
    let runtime_dir = java_dir.join(&runtime.name);
    let staging = java_dir.join(format!("{}.partial", runtime.name));
    let _ = tokio::fs::remove_dir_all(&staging).await;
    let result = match runtime.download_type {
        RuntimeDownloadType::Manifest => {
            let _ = progress.send(JavaInstallProgress::DownloadingRuntime {
                name: runtime.name.clone(),
            });
            let bytes = fetch_checked_bytes(&downloader.client(), runtime).await?;
            let manifest: serde_json::Value = serde_json::from_slice(&bytes).map_err(|error| {
                JavaDownloadError::BadManifest(format!("invalid manifest JSON: {error}"))
            })?;
            populate_runtime(downloader, &staging, &manifest, progress.clone()).await
        }
        RuntimeDownloadType::Archive => {
            let _ = progress.send(JavaInstallProgress::DownloadingRuntime {
                name: runtime.name.clone(),
            });
            install_archive_runtime(downloader, &staging, java_dir, runtime, progress.clone()).await
        }
    };
    if let Err(error) = result {
        let _ = tokio::fs::remove_dir_all(&staging).await;
        return Err(error);
    }
    let _ = tokio::fs::remove_dir_all(&runtime_dir).await;
    if let Err(error) = tokio::fs::rename(&staging, &runtime_dir).await {
        let _ = tokio::fs::remove_dir_all(&staging).await;
        return Err(error.into());
    }
    runtime_java_binary(&runtime_dir).ok_or_else(|| {
        JavaDownloadError::BadManifest(format!("{} has no {}", runtime.name, java_binary_name()))
    })
}

async fn install_archive_runtime(
    downloader: &Arc<Downloader>,
    staging: &Path,
    java_dir: &Path,
    runtime: &JavaRuntimeDownload,
    progress: UnboundedSender<JavaInstallProgress>,
) -> Result<(), JavaDownloadError> {
    let archive = java_dir.join(format!(".{}.download", runtime.name));
    let _ = tokio::fs::remove_file(&archive).await;
    downloader
        .download(&DownloadRequest::new(runtime.url.clone(), &archive))
        .await?;
    verify_checksum_file(
        &archive,
        runtime.checksum_type.as_deref(),
        runtime.checksum_hash.as_deref(),
        &runtime.url,
    )?;
    let _ = progress.send(JavaInstallProgress::ExtractingRuntime {
        name: runtime.name.clone(),
    });
    let staging = staging.to_path_buf();
    let extract = {
        let archive = archive.clone();
        tokio::task::spawn_blocking(move || extract_archive(&archive, &staging))
    };
    let result = extract.await.map_err(std::io::Error::other)?;
    let _ = tokio::fs::remove_file(&archive).await;
    result
}

async fn fetch_checked_bytes(
    client: &reqwest::Client,
    runtime: &JavaRuntimeDownload,
) -> Result<Vec<u8>, JavaDownloadError> {
    let response = client
        .get(&runtime.url)
        .send()
        .await
        .map_err(NetError::from)?;
    if !response.status().is_success() {
        return Err(NetError::Status {
            status: response.status().as_u16(),
            url: runtime.url.clone(),
        }
        .into());
    }
    if response
        .content_length()
        .is_some_and(|length| length > 64 * 1024 * 1024)
    {
        return Err(JavaDownloadError::BadManifest(
            "runtime manifest is unreasonably large".into(),
        ));
    }
    let bytes = response.bytes().await.map_err(NetError::from)?.to_vec();
    verify_checksum_bytes(
        &bytes,
        runtime.checksum_type.as_deref(),
        runtime.checksum_hash.as_deref(),
        &runtime.url,
    )?;
    Ok(bytes)
}

fn digest_bytes(kind: &str, bytes: &[u8]) -> Result<String, JavaDownloadError> {
    match kind.to_ascii_lowercase().as_str() {
        "sha1" => {
            let mut hasher = sha1::Sha1::new();
            hasher.update(bytes);
            Ok(hex::encode(hasher.finalize()))
        }
        "sha256" => {
            let mut hasher = sha2::Sha256::new();
            hasher.update(bytes);
            Ok(hex::encode(hasher.finalize()))
        }
        other => Err(JavaDownloadError::UnsupportedChecksum(other.to_owned())),
    }
}

fn verify_checksum_bytes(
    bytes: &[u8],
    kind: Option<&str>,
    expected: Option<&str>,
    target: &str,
) -> Result<(), JavaDownloadError> {
    let (Some(kind), Some(expected)) = (kind, expected) else {
        return Ok(());
    };
    let actual = digest_bytes(kind, bytes)?;
    if actual != expected.to_ascii_lowercase() {
        return Err(JavaDownloadError::Checksum {
            target: target.to_owned(),
            expected: expected.to_ascii_lowercase(),
            actual,
        });
    }
    Ok(())
}

fn verify_checksum_file(
    path: &Path,
    kind: Option<&str>,
    expected: Option<&str>,
    target: &str,
) -> Result<(), JavaDownloadError> {
    if kind.is_none() || expected.is_none() {
        return Ok(());
    }
    let bytes = std::fs::read(path)?;
    verify_checksum_bytes(&bytes, kind, expected, target)
}

async fn populate_runtime(
    downloader: &Arc<Downloader>,
    dir: &Path,
    manifest: &serde_json::Value,
    progress: UnboundedSender<JavaInstallProgress>,
) -> Result<(), JavaDownloadError> {
    let bad = |what: &str| JavaDownloadError::BadManifest(what.to_string());
    let files = manifest["files"]
        .as_object()
        .ok_or_else(|| bad("no files"))?;
    let mut downloads = Vec::new();
    let mut executables = Vec::new();
    let mut links = Vec::new();
    for (name, entry) in files {
        let relative = Path::new(name);
        if !relative
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
        {
            return Err(bad(&format!("unsafe path {name:?}")));
        }
        let path = dir.join(relative);
        match entry["type"].as_str() {
            Some("directory") => tokio::fs::create_dir_all(&path).await?,
            Some("file") => {
                let raw = &entry["downloads"]["raw"];
                let url = raw["url"]
                    .as_str()
                    .ok_or_else(|| bad(&format!("no url for {name}")))?;
                let mut request = DownloadRequest::new(url, &path);
                if let Some(sha1) = raw["sha1"].as_str() {
                    request = request.with_sha1(sha1);
                }
                downloads.push(request);
                if entry["executable"].as_bool() == Some(true) {
                    executables.push(path);
                }
            }
            Some("link") => {
                let target = entry["target"]
                    .as_str()
                    .ok_or_else(|| bad(&format!("no target for {name}")))?;
                validate_link_target(dir, &path, Path::new(target))?;
                links.push((path, PathBuf::from(target)));
            }
            _ => {}
        }
    }
    downloader
        .download_all(downloads, 16, move |download| {
            let _ = progress.send(JavaInstallProgress::FileFinished {
                finished: download.finished,
                total: download.total,
            });
        })
        .await?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for path in executables {
            tokio::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).await?;
        }
        for (path, target) in links {
            if let Some(parent) = path.parent() {
                tokio::fs::create_dir_all(parent).await?;
            }
            let _ = tokio::fs::remove_file(&path).await;
            tokio::fs::symlink(&target, &path).await?;
        }
    }
    #[cfg(not(unix))]
    let _ = (executables, links);
    Ok(())
}

fn validate_link_target(root: &Path, link: &Path, target: &Path) -> Result<(), JavaDownloadError> {
    if target.is_absolute() {
        return Err(JavaDownloadError::BadManifest(format!(
            "absolute symlink target for {}",
            link.display()
        )));
    }
    let parent = link.parent().unwrap_or(root);
    let relative_parent = parent.strip_prefix(root).unwrap_or(Path::new(""));
    let mut depth = relative_parent.components().count();
    for component in target.components() {
        match component {
            Component::CurDir => {}
            Component::Normal(_) => depth += 1,
            Component::ParentDir => {
                if depth == 0 {
                    return Err(JavaDownloadError::BadManifest(format!(
                        "symlink target escapes the runtime: {}",
                        target.display()
                    )));
                }
                depth -= 1;
            }
            Component::RootDir | Component::Prefix(_) => {
                return Err(JavaDownloadError::BadManifest(format!(
                    "unsafe symlink target {}",
                    target.display()
                )));
            }
        }
    }
    Ok(())
}

fn normalized_archive_path(path: &Path) -> Result<Vec<OsString>, JavaDownloadError> {
    let mut parts = Vec::new();
    for component in path.components() {
        match component {
            Component::Normal(part) => parts.push(part.to_owned()),
            Component::CurDir => {}
            _ => {
                return Err(JavaDownloadError::BadManifest(format!(
                    "unsafe archive path {}",
                    path.display()
                )));
            }
        }
    }
    Ok(parts)
}

fn strip_archive_root(parts: &[OsString], root: &mut Option<OsString>) -> Option<Vec<OsString>> {
    let first = parts.first()?;
    let root = root.get_or_insert_with(|| first.clone());
    let stripped = if first.as_os_str() == root.as_os_str() {
        &parts[1..]
    } else {
        parts
    };
    (!stripped.is_empty()).then(|| stripped.to_vec())
}

fn archive_path(base: &Path, parts: &[OsString]) -> PathBuf {
    parts
        .iter()
        .fold(base.to_path_buf(), |path, part| path.join(part))
}

fn extract_archive(archive: &Path, destination: &Path) -> Result<(), JavaDownloadError> {
    let name = archive
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if name.ends_with(".zip") {
        extract_zip_archive(archive, destination)
    } else if name.ends_with(".tar.gz") || name.ends_with(".tgz") {
        extract_tar_archive(archive, destination)
    } else {
        Err(JavaDownloadError::UnsupportedArchive(
            archive.display().to_string(),
        ))
    }
}

fn extract_zip_archive(archive: &Path, destination: &Path) -> Result<(), JavaDownloadError> {
    let file = std::fs::File::open(archive)?;
    let mut zip = zip::ZipArchive::new(file)
        .map_err(|error| JavaDownloadError::BadManifest(format!("invalid runtime zip: {error}")))?;
    std::fs::create_dir_all(destination)?;
    let mut root = None;
    for index in 0..zip.len() {
        let mut entry = zip.by_index(index).map_err(|error| {
            JavaDownloadError::BadManifest(format!("invalid runtime zip entry: {error}"))
        })?;
        let name = entry.name().to_owned();
        let parts = normalized_archive_path(Path::new(&name))?;
        let Some(parts) = strip_archive_root(&parts, &mut root) else {
            continue;
        };
        let path = archive_path(destination, &parts);
        if entry.is_dir() {
            std::fs::create_dir_all(&path)?;
            continue;
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut output = std::fs::File::create(&path)?;
        std::io::copy(&mut entry, &mut output)?;
        #[cfg(unix)]
        if let Some(mode) = entry.unix_mode() {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode));
        }
    }
    Ok(())
}

fn extract_tar_archive(archive: &Path, destination: &Path) -> Result<(), JavaDownloadError> {
    let file = std::fs::File::open(archive)?;
    let decoder = flate2::read::GzDecoder::new(file);
    let mut tar = tar::Archive::new(decoder);
    std::fs::create_dir_all(destination)?;
    let mut root = None;
    let entries = tar.entries().map_err(|error| {
        JavaDownloadError::BadManifest(format!("invalid runtime archive: {error}"))
    })?;
    for entry in entries {
        let mut entry = entry?;
        let entry_path = entry
            .path()
            .map_err(|error| {
                JavaDownloadError::BadManifest(format!("invalid archive path: {error}"))
            })?
            .into_owned();
        let parts = normalized_archive_path(&entry_path)?;
        let Some(parts) = strip_archive_root(&parts, &mut root) else {
            continue;
        };
        let path = archive_path(destination, &parts);
        let kind = entry.header().entry_type();
        if kind == tar::EntryType::Directory {
            std::fs::create_dir_all(&path)?;
            continue;
        }
        if kind == tar::EntryType::Symlink {
            let target = entry
                .link_name()
                .map_err(|error| {
                    JavaDownloadError::BadManifest(format!("invalid symlink target: {error}"))
                })?
                .ok_or_else(|| JavaDownloadError::BadManifest("symlink without a target".into()))?;
            validate_link_target(destination, &path, &target)?;
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let _ = std::fs::remove_file(&path);
            #[cfg(unix)]
            std::os::unix::fs::symlink(&target, &path)?;
            continue;
        }
        if kind != tar::EntryType::Regular {
            return Err(JavaDownloadError::UnsupportedArchive(format!(
                "unsupported tar entry type {kind:?} in {}",
                archive.display()
            )));
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut output = std::fs::File::create(&path)?;
        std::io::copy(&mut entry, &mut output)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = entry.header().mode().unwrap_or(0o644) & 0o777;
            let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    fn executable(path: &Path, script: &str) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, script).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn waits_for_another_installer_to_publish_the_runtime() {
        let dir = tempfile::tempdir().unwrap();
        let java_dir = dir.path();
        let lock = lock_runtime_installs(java_dir).unwrap();
        let component = "java-runtime-gamma";
        let downloader = Arc::new(Downloader::new());
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let mut install = Box::pin(install_java_runtime(
            &downloader,
            java_dir,
            Some(component),
            &[17],
            tx,
        ));
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(50), &mut install)
                .await
                .is_err()
        );
        let binary = java_dir
            .join(component)
            .join("bin")
            .join(java_binary_name());
        std::fs::create_dir_all(binary.parent().unwrap()).unwrap();
        std::fs::write(&binary, []).unwrap();
        drop(lock);
        let installed = install.await.unwrap();
        assert_eq!(installed.java, binary);
        assert!(installed.cached);
    }

    #[test]
    fn parses_versions() {
        let text = "openjdk version \"21.0.3\" 2024-04-16\nOpenJDK Runtime Environment";
        let v = parse_java_version(text).unwrap();
        assert_eq!(v.major, 21);
        let text8 = "java version \"1.8.0_392\"\nJava(TM) SE Runtime Environment";
        let v8 = parse_java_version(text8).unwrap();
        assert_eq!(v8.major, 8);
    }

    #[cfg(unix)]
    #[test]
    fn validation_runs_java_and_reads_architecture() {
        let dir = tempfile::tempdir().unwrap();
        let java = dir.path().join("bin/java");
        executable(&java, "#!/bin/sh\nif [ \"$1\" = \"-XshowSettings:properties\" ]; then\n echo '    os.arch = amd64' >&2\n echo '    java.vendor = TestOpenJDK' >&2\nfi\necho 'openjdk version \"17.0.9\" 2023-10-17' >&2\necho 'OpenJDK Runtime Environment' >&2\n");
        let install = validate_java(&java).unwrap();
        assert_eq!(install.version.major, 17);
        assert_eq!(install.architecture.as_deref(), Some("amd64"));
        assert_eq!(install.vendor.as_deref(), Some("TestOpenJDK"));
        assert_eq!(install.bitness, Bitness::SixtyFour);
    }

    #[cfg(unix)]
    #[test]
    fn validation_rejects_a_binary_that_does_not_run() {
        let dir = tempfile::tempdir().unwrap();
        let java = dir.path().join("bin/java");
        executable(&java, "#!/bin/sh\necho broken >&2\nexit 3\n");
        let error = validate_java(&java).unwrap_err().to_string();
        assert!(error.contains("failed"), "{error}");
        assert!(error.contains("broken"), "{error}");
    }

    #[test]
    fn bitness_comes_from_vm_text_or_os_arch() {
        assert_eq!(
            infer_bitness("OpenJDK 64-Bit Server VM", None),
            Bitness::SixtyFour
        );
        assert_eq!(
            infer_bitness("OpenJDK Server VM", Some("x86")),
            Bitness::ThirtyTwo
        );
        assert_eq!(
            infer_bitness("OpenJDK Server VM", Some("aarch64")),
            Bitness::SixtyFour
        );
        assert_eq!(infer_bitness("OpenJDK Server VM", None), Bitness::Unknown);
    }

    #[test]
    fn minecraft_fallback_java_requirements() {
        assert_eq!(compatible_java_majors_for_minecraft("1.12.2"), [8]);
        assert_eq!(compatible_java_majors_for_minecraft("1.17.1"), [16, 17]);
        assert_eq!(compatible_java_majors_for_minecraft("1.20.4"), [17]);
        assert_eq!(compatible_java_majors_for_minecraft("1.20.5"), [21]);
        assert_eq!(compatible_java_majors_for_minecraft("1.21.1"), [21]);
        assert_eq!(compatible_java_majors_for_minecraft("24w14a"), [21]);
        assert_eq!(compatible_java_majors_for_minecraft("23w51a"), [17]);
    }

    #[test]
    fn compatible_install_prefers_earlier_majors_and_matching_bitness() {
        let java = |major: u32, bitness| JavaInstall {
            path: PathBuf::from(format!("/jdk{major}-{bitness:?}/bin/java")),
            version: JavaVersion {
                major,
                raw: major.to_string(),
            },
            architecture: None,
            vendor: None,
            bitness,
        };
        let wrong = if host_bitness() == Bitness::SixtyFour {
            Bitness::ThirtyTwo
        } else {
            Bitness::SixtyFour
        };
        let installs = [
            java(21, host_bitness()),
            java(17, wrong),
            java(16, host_bitness()),
        ];
        assert_eq!(compatible_install(&installs, &[16, 17]), Some(&installs[2]));
        assert_eq!(compatible_install(&installs, &[17]), None);
        assert_eq!(compatible_install(&installs, &[8]), None);
    }

    #[test]
    fn runtime_urls_and_selection_follow_prism_metadata() {
        assert_eq!(
            runtime_metadata_url(21),
            "https://meta.prismlauncher.org/v1/net.minecraft.java/java21.json"
        );
        let document = serde_json::json!({
            "runtimes": [
                {"name":"java-runtime-delta","vendor":"mojang","url":"https://example.invalid/manifest.json",
                 "downloadType":"manifest","runtimeOS":"linux-x64","version":{"major":21},
                 "checksum":{"type":"sha1","hash":"0123456789012345678901234567890123456789"}},
                {"name":"other-runtime","vendor":"eclipse","url":"https://example.invalid/runtime.tar.gz",
                 "downloadType":"archive","runtimeOS":"linux-x64","version":{"major":21},
                 "checksum":{"type":"sha256","hash":"abc"}}
            ]
        });
        let selected =
            select_runtime_download(&document, Some("java-runtime-delta"), "linux-x64").unwrap();
        assert_eq!(selected.url, "https://example.invalid/manifest.json");
        assert_eq!(selected.download_type, RuntimeDownloadType::Manifest);
        let fallback =
            select_runtime_download(&document, Some("java-runtime-gamma"), "linux-x64").unwrap();
        assert_eq!(fallback.name, "java-runtime-delta");
        assert!(select_runtime_download(&document, None, "windows-x64").is_err());
    }

    #[test]
    fn sha256_checksums_are_verified() {
        let digest = digest_bytes("sha256", b"runtime").unwrap();
        verify_checksum_bytes(b"runtime", Some("sha256"), Some(&digest), "test").unwrap();
        assert!(matches!(
            verify_checksum_bytes(b"changed", Some("sha256"), Some(&digest), "test"),
            Err(JavaDownloadError::Checksum { .. })
        ));
    }

    #[cfg(unix)]
    #[test]
    fn symlink_targets_must_stay_inside_the_runtime() {
        let root = Path::new("/runtime");
        validate_link_target(
            root,
            Path::new("/runtime/bin/java"),
            Path::new("../lib/server/libjvm.so"),
        )
        .unwrap();
        assert!(validate_link_target(
            root,
            Path::new("/runtime/bin/java"),
            Path::new("../../etc/passwd")
        )
        .is_err());
        assert!(validate_link_target(
            root,
            Path::new("/runtime/bin/java"),
            Path::new("/etc/passwd")
        )
        .is_err());
    }
}
