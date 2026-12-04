//! Update check: compares the running crate version against the latest
//! GitHub release of prism-rs. Mirrors the "check for updates on startup"
//! behaviour of upstream PrismLauncher.

use crate::net::Downloader;

pub const RELEASES_API_URL: &str = "https://api.github.com/repos/Coobyk/prism-rs/releases/latest";

/// Parse a release tag like "v1.2.3" or "1.2.3" into a semver version.
pub fn parse_version(tag: &str) -> Option<semver::Version> {
    let trimmed = tag.trim();
    let cleaned = trimmed.strip_prefix('v').unwrap_or(trimmed);
    semver::Version::parse(cleaned).ok()
}

/// True if the `latest` tag is strictly newer than `current`.
pub fn is_newer(latest: &str, current: &str) -> bool {
    match (parse_version(latest), parse_version(current)) {
        (Some(latest), Some(current)) => latest > current,
        _ => false,
    }
}

/// Fetch the tag name of the latest GitHub release. Offline-safe: returns
/// `None` on any failure.
pub async fn latest_release_tag(downloader: &Downloader) -> Option<String> {
    let json = downloader.get_json(RELEASES_API_URL).await.ok()?;
    json.get("tag_name")?.as_str().map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_version_tags() {
        assert_eq!(parse_version("v1.2.3").unwrap().to_string(), "1.2.3");
        assert_eq!(parse_version("0.1.0").unwrap().to_string(), "0.1.0");
        assert_eq!(
            parse_version("  v2.0.0-rc.1 ").unwrap().to_string(),
            "2.0.0-rc.1"
        );
        assert!(parse_version("not-a-version").is_none());
    }

    #[test]
    fn detects_newer_versions() {
        assert!(is_newer("v0.2.0", "0.1.0"));
        assert!(is_newer("1.10.0", "1.9.9"));
        assert!(is_newer("v2.0.0", "v1.9.9"));
    }

    #[test]
    fn rejects_older_or_equal_versions() {
        assert!(!is_newer("v0.1.0", "0.1.0"));
        assert!(!is_newer("v0.0.9", "0.1.0"));
        assert!(!is_newer("0.1.0", "0.1.0"));
    }

    #[test]
    fn rejects_unparseable_tags() {
        assert!(!is_newer("nightly", "0.1.0"));
        assert!(!is_newer("v1.2.3", "not-a-version"));
    }

    #[test]
    fn prerelease_does_not_beat_release() {
        assert!(!is_newer("v1.2.3-rc.1", "1.2.3"));
        assert!(is_newer("v1.2.4-rc.1", "1.2.3"));
    }
}
