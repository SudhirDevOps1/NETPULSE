//! Production-safe, user-gated Windows self-updater.
//!
//! Privacy & safety contract:
//! * The only network endpoint is the public GitHub Releases API for
//!   `SudhirDevOps1/NETPULSE` (read-only, no auth, no telemetry, 12s timeout).
//! * An update is **never** downloaded or installed automatically. The UI must
//!   call [`fetch_latest_update`] for an explicit check, then
//!   [`download_update`] only after a second explicit user click, then
//!   [`launch_installer_detached`] only after the final "Install" click.
//! * Installer URLs are strictly pinned to the official release download
//!   prefix and must end with `.exe`.
//! * Downloaded bytes are buffered to a `.part` file, validated
//!   (`> 1 MiB` + `MZ` PE header), atomically renamed, and re-validated
//!   before launch.
//! * The installer is started detached (via `cmd /c start`) with the silent
//!   upgrade flags so its own `taskkill /T` cleanup cannot kill the installer
//!   through our process tree.

use crate::error::{NetPulseError, Result};
use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Public, read-only latest-release endpoint.
pub const LATEST_RELEASE_URL: &str =
    "https://api.github.com/repos/SudhirDevOps1/NETPULSE/releases/latest";

/// Only release assets served from this exact HTTPS prefix are accepted.
pub const TRUSTED_DOWNLOAD_PREFIX: &str =
    "https://github.com/SudhirDevOps1/NETPULSE/releases/download/";

/// Every accepted installer asset must end with this suffix.
pub const TRUSTED_DOWNLOAD_SUFFIX: &str = ".exe";

/// Inno Setup silent-upgrade flags required by the release runbook.
pub const INSTALLER_FLAGS: [&str; 3] = ["/SILENT", "/CLOSEAPPLICATIONS", "/RESTARTAPPLICATIONS"];

/// A truncated/error page masquerading as an installer is always smaller than
/// this. The real NetPulse setup binary is several MiB.
pub const MIN_INSTALLER_BYTES: u64 = 1024 * 1024; // 1 MiB; requirement is strictly greater.

/// Hard cap so a misbehaving endpoint can never fill the disk (256 MiB).
pub const MAX_INSTALLER_BYTES: u64 = 256 * 1024 * 1024;

const USER_AGENT: &str = concat!(
    "NetPulse/",
    env!("CARGO_PKG_VERSION"),
    " (+https://github.com/SudhirDevOps1/NETPULSE)"
);

/// Semantic version `major.minor.patch` (optional leading `v`, optional
/// pre-release/build suffix ignored for comparison).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SemVer {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
}

impl SemVer {
    /// Parses `v1.2.3`, `1.2.3`, and tolerates `-beta.1` / `+build.5` suffixes.
    /// Returns `None` for anything that is not exactly three numeric components.
    pub fn parse(input: &str) -> Option<Self> {
        let trimmed = input.trim();
        let trimmed = trimmed
            .strip_prefix('v')
            .or_else(|| trimmed.strip_prefix('V'))
            .unwrap_or(trimmed);
        // Drop pre-release (`-rc.1`) and build metadata (`+sha`) before parsing.
        let core = match trimmed.find(|c| c == '-' || c == '+') {
            Some(idx) => &trimmed[..idx],
            None => trimmed,
        };
        let mut parts = core.split('.');
        let major = parts.next()?.parse().ok()?;
        let minor = parts.next()?.parse().ok()?;
        let patch = parts.next()?.parse().ok()?;
        if parts.next().is_some() {
            return None;
        }
        Some(Self {
            major,
            minor,
            patch,
        })
    }

    /// True when `self` is strictly newer than `current`.
    pub fn is_newer_than(self, current: SemVer) -> bool {
        (self.major, self.minor, self.patch) > (current.major, current.minor, current.patch)
    }
}

impl std::fmt::Display for SemVer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

/// One validated update candidate selected from a GitHub release payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateInfo {
    /// Canonical display tag, always `vX.Y.Z`.
    pub version: String,
    pub semver: SemVer,
    pub asset_name: String,
    pub download_url: String,
    /// Asset size reported by GitHub (may be 0 for older releases).
    pub expected_size: u64,
    pub release_notes_url: String,
}

#[derive(Debug, Clone, Deserialize)]
struct GitHubRelease {
    tag_name: String,
    #[serde(default)]
    html_url: String,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    assets: Vec<GitHubAsset>,
}

#[derive(Debug, Clone, Deserialize)]
struct GitHubAsset {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    size: u64,
}

/// Returns the staging path used while downloading (`%TEMP%\...exe.part`).
pub fn part_path() -> PathBuf {
    std::env::temp_dir().join("NetPulse-Setup-Update.exe.part")
}

/// Returns the final validated installer path (`%TEMP%\...Update.exe`).
pub fn installer_path() -> PathBuf {
    std::env::temp_dir().join("NetPulse-Setup-Update.exe")
}

/// Strict trust check for installer download URLs.
///
/// The URL must:
/// * use the exact official release-download prefix (which already pins
///   `https` + host + owner + repo),
/// * end with `.exe`,
/// * contain a non-empty `tag/asset` tail with no path traversal, backslashes,
///   quotes, whitespace or control characters.
pub fn is_trusted_download_url(url: &str) -> bool {
    let url = url.trim();
    if !url.starts_with(TRUSTED_DOWNLOAD_PREFIX) || !url.ends_with(TRUSTED_DOWNLOAD_SUFFIX) {
        return false;
    }
    let tail = &url[TRUSTED_DOWNLOAD_PREFIX.len()..];
    if tail.is_empty()
        || tail.contains("..")
        || tail.contains('\\')
        || tail.contains('"')
        || tail.contains('\'')
        || tail.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return false;
    }
    // Expected shape: `<tag>/<asset-name>.exe` (GitHub adds no extra segments),
    // with neither segment empty.
    let segments: Vec<&str> = tail.split('/').collect();
    segments.len() == 2 && segments.iter().all(|s| !s.is_empty())
}

/// Selects the preferred `*Setup*.exe` asset from a release.
/// Prefers an `x64` asset when multiple setup executables are present.
fn select_setup_asset(release: &GitHubRelease) -> Option<&GitHubAsset> {
    let mut candidates: Vec<&GitHubAsset> = release
        .assets
        .iter()
        .filter(|a| {
            let name = a.name.to_ascii_lowercase();
            name.ends_with(".exe")
                && name.contains("setup")
                && is_trusted_download_url(&a.browser_download_url)
        })
        .collect();

    if candidates.is_empty() {
        return None;
    }
    candidates.sort_by_key(|a| {
        let n = a.name.to_ascii_lowercase();
        // Lower score wins: x64 first, then larger assets, then name.
        let arch_penalty = if n.contains("x64") || n.contains("x86_64") {
            0
        } else {
            1
        };
        (arch_penalty, std::cmp::Reverse(a.size), a.name.clone())
    });
    candidates.into_iter().next()
}

/// Pure selection logic over a decoded GitHub release payload.
/// Returns `None` when the release is a draft/prerelease, has no newer SemVer
/// tag, or carries no trusted setup asset.
pub fn select_update_from_json(json: &str, current_version: &str) -> Result<Option<UpdateInfo>> {
    let release: GitHubRelease = serde_json::from_str(json).map_err(|e| {
        NetPulseError::Updater(format!("Could not parse GitHub release response: {e}"))
    })?;
    Ok(select_update(&release, current_version))
}

fn select_update(release: &GitHubRelease, current_version: &str) -> Option<UpdateInfo> {
    if release.draft || release.prerelease {
        return None;
    }
    let remote = SemVer::parse(&release.tag_name)?;
    let current = SemVer::parse(current_version)?;
    if !remote.is_newer_than(current) {
        return None;
    }
    let asset = select_setup_asset(release)?;
    Some(UpdateInfo {
        version: format!("v{remote}"),
        semver: remote,
        asset_name: asset.name.clone(),
        download_url: asset.browser_download_url.clone(),
        expected_size: asset.size,
        release_notes_url: if release.html_url.is_empty() {
            LATEST_RELEASE_URL.to_string()
        } else {
            release.html_url.clone()
        },
    })
}

/// Builds the read-only GitHub API client with the mandated 12s total timeout.
fn api_client() -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .timeout(Duration::from_secs(12))
        .connect_timeout(Duration::from_secs(8))
        .build()
        .map_err(NetPulseError::from)
}

/// Checks the official latest release. Network/API errors are returned to the
/// UI so it can show an honest "offline / check failed" message; "no update"
/// is `Ok(None)`.
pub async fn fetch_latest_update(current_version: &str) -> Result<Option<UpdateInfo>> {
    let client = api_client()?;
    let response = client
        .get(LATEST_RELEASE_URL)
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .send()
        .await?;

    let status = response.status();
    if !status.is_success() {
        return Err(NetPulseError::Updater(format!(
            "GitHub update service returned HTTP {status}"
        )));
    }
    let body = response.text().await?;
    select_update_from_json(&body, current_version)
}

/// Validates a downloaded installer file: regular file, strictly larger than
/// 1 MiB, and starts with the DOS `MZ` header. Returns its size on success.
pub fn validate_installer_file(path: &Path) -> Result<u64> {
    let metadata = std::fs::metadata(path).map_err(|e| {
        NetPulseError::Updater(format!(
            "Installer not found or unreadable at {}: {e}",
            path.display()
        ))
    })?;
    if !metadata.is_file() {
        return Err(NetPulseError::Updater(
            "Installer path is not a file".to_string(),
        ));
    }
    let len = metadata.len();
    if len <= MIN_INSTALLER_BYTES {
        return Err(NetPulseError::Updater(format!(
            "Installer is only {len} bytes; expected more than {MIN_INSTALLER_BYTES} bytes"
        )));
    }
    if len > MAX_INSTALLER_BYTES {
        return Err(NetPulseError::Updater(format!(
            "Installer is {len} bytes, larger than the {MAX_INSTALLER_BYTES} byte safety cap"
        )));
    }
    let mut header = [0u8; 2];
    use std::io::Read;
    let mut file = std::fs::File::open(path)?;
    file.read_exact(&mut header)?;
    if &header != b"MZ" {
        return Err(NetPulseError::Updater(
            "Installer is missing the Windows PE (MZ) header".to_string(),
        ));
    }
    Ok(len)
}

/// Atomically moves the validated `.part` download to its final `.exe` path.
/// The destination is replaced if a previous completed update is still present.
pub fn finalize_part_download(part: &Path, final_path: &Path) -> Result<u64> {
    let len = validate_installer_file(part)?;
    if final_path.exists() {
        std::fs::remove_file(final_path).map_err(|e| {
            NetPulseError::Updater(format!(
                "Could not replace old installer {}: {e}",
                final_path.display()
            ))
        })?;
    }
    std::fs::rename(part, final_path).map_err(|e| {
        NetPulseError::Updater(format!(
            "Could not finalize installer {} -> {}: {e}",
            part.display(),
            final_path.display()
        ))
    })?;
    Ok(len)
}

/// Streams the trusted installer URL to [`part_path`], reporting progress as a
/// `0.0..=1.0` fraction. The file is validated and atomically renamed only
/// after the full stream succeeds. The progress callback is invoked at most
/// once per ~1% change plus a final `1.0`.
pub async fn download_update<F>(info: &UpdateInfo, mut on_progress: F) -> Result<PathBuf>
where
    F: FnMut(f32) + Send,
{
    if !is_trusted_download_url(&info.download_url) {
        return Err(NetPulseError::Updater(
            "Refusing to download from an untrusted URL".to_string(),
        ));
    }

    // Dedicated client: connect timeout only, large installers may take a while.
    let client = reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .connect_timeout(Duration::from_secs(15))
        .redirect(reqwest::redirect::Policy::limited(5))
        .build()?;

    let response = client.get(&info.download_url).send().await?;
    let status = response.status();
    if !status.is_success() {
        return Err(NetPulseError::Updater(format!(
            "Installer download failed with HTTP {status}"
        )));
    }

    let total = response
        .content_length()
        .filter(|n| *n > 0)
        .or(if info.expected_size > 0 {
            Some(info.expected_size)
        } else {
            None
        });

    let part = part_path();
    if let Some(parent) = part.parent() {
        std::fs::create_dir_all(parent)?;
    }
    // Remove a stale partial from a crashed earlier attempt.
    let _ = std::fs::remove_file(&part);

    let mut file = tokio::fs::File::create(&part).await?;
    use tokio::io::AsyncWriteExt;
    let mut stream = response.bytes_stream();
    use futures_util::StreamExt;

    let mut downloaded: u64 = 0;
    let mut last_reported_pct: i32 = -1;

    let download_result: Result<()> = async {
        while let Some(chunk) = stream.next().await {
            let chunk = chunk?;
            if downloaded + chunk.len() as u64 > MAX_INSTALLER_BYTES {
                return Err(NetPulseError::Updater(
                    "Download exceeded the installer size safety cap".to_string(),
                ));
            }
            file.write_all(&chunk).await?;
            downloaded += chunk.len() as u64;

            if let Some(total_bytes) = total {
                let fraction = (downloaded as f64 / total_bytes as f64).clamp(0.0, 1.0);
                let pct = (fraction * 100.0) as i32;
                if pct != last_reported_pct {
                    last_reported_pct = pct;
                    on_progress(fraction as f32);
                }
            }
        }
        file.flush().await?;
        file.sync_all().await?;
        drop(file);
        Ok(())
    }
    .await;

    if let Err(e) = download_result {
        let _ = std::fs::remove_file(&part);
        return Err(e);
    }

    on_progress(1.0);
    let final_path = installer_path();
    finalize_part_download(&part, &final_path)?;
    Ok(final_path)
}

/// Launches the verified installer with the required silent-upgrade flags.
///
/// The installer is started through `cmd /c start` so it is reparented to a
/// short-lived `cmd.exe` that exits immediately. This keeps the installer out
/// of NetPulse's process tree, where the installer's own
/// `taskkill /F /T /IM netpulse.exe` hook could otherwise terminate it.
///
/// This function does not wait for the installer and never returns an error
/// after the installer process has been accepted.
#[cfg(windows)]
pub fn launch_installer_detached(path: &Path) -> Result<()> {
    validate_installer_file(path)?;

    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let path_str = path
        .to_str()
        .ok_or_else(|| NetPulseError::Updater("Installer path is not valid Unicode".into()))?;

    let mut command = std::process::Command::new("cmd.exe");
    command
        .creation_flags(CREATE_NO_WINDOW)
        .arg("/C")
        .arg("start")
        .arg("NetPulse Update") // explicit start-title (avoids quote parsing ambiguity)
        .arg(path_str)
        .args(INSTALLER_FLAGS);

    let status = command
        .status()
        .map_err(|e| NetPulseError::Updater(format!("Failed to launch the installer: {e}")))?;
    if !status.success() {
        return Err(NetPulseError::Updater(format!(
            "Installer launcher exited with {status}"
        )));
    }
    Ok(())
}

/// Non-Windows builds cannot run the Windows installer; kept for test/compile
/// completeness on other targets.
#[cfg(not(windows))]
pub fn launch_installer_detached(path: &Path) -> Result<()> {
    let _ = path;
    Err(NetPulseError::Updater(
        "The Windows installer can only be launched on Windows".to_string(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_parses_and_compares() {
        assert_eq!(
            SemVer::parse("v1.2.3"),
            Some(SemVer {
                major: 1,
                minor: 2,
                patch: 3
            })
        );
        assert_eq!(
            SemVer::parse("1.10.2"),
            Some(SemVer {
                major: 1,
                minor: 10,
                patch: 2
            })
        );
        assert_eq!(
            SemVer::parse("v2.0.0-rc.1+build.7"),
            Some(SemVer {
                major: 2,
                minor: 0,
                patch: 0
            })
        );
        assert_eq!(SemVer::parse("1.2"), None);
        assert_eq!(SemVer::parse("v1.2.x"), None);
        assert_eq!(SemVer::parse(""), None);

        let cur = SemVer::parse("1.0.0").unwrap();
        assert!(SemVer::parse("1.1.0").unwrap().is_newer_than(cur));
        assert!(SemVer::parse("2.0.0").unwrap().is_newer_than(cur));
        assert!(!SemVer::parse("1.0.0").unwrap().is_newer_than(cur));
        assert!(!SemVer::parse("0.9.9").unwrap().is_newer_than(cur));
    }

    #[test]
    fn trusted_url_validation_is_strict() {
        let good = format!(
            "{}v1.1.0/NetPulse-Setup-1.1.0-x64.exe",
            TRUSTED_DOWNLOAD_PREFIX
        );
        assert!(is_trusted_download_url(&good));

        // Wrong host / scheme.
        assert!(!is_trusted_download_url(
            "https://evil.example.com/NetPulse-Setup-1.1.0-x64.exe"
        ));
        assert!(!is_trusted_download_url(
            "http://github.com/SudhirDevOps1/NETPULSE/releases/download/v1.1.0/NetPulse-Setup-1.1.0-x64.exe"
        ));
        // Prefix but traversal / extra segments / bad suffix.
        assert!(!is_trusted_download_url(&format!(
            "{TRUSTED_DOWNLOAD_PREFIX}../NetPulse-Setup-1.1.0-x64.exe"
        )));
        assert!(!is_trusted_download_url(&format!(
            "{TRUSTED_DOWNLOAD_PREFIX}v1.1.0/sub/NetPulse-Setup-1.1.0-x64.exe"
        )));
        assert!(!is_trusted_download_url(&format!(
            "{TRUSTED_DOWNLOAD_PREFIX}v1.1.0/NetPulse-Setup-1.1.0-x64.msi"
        )));
        assert!(!is_trusted_download_url(""));
    }

    fn release_json(tag: &str, prerelease: bool, assets: &str) -> String {
        format!(
            r#"{{"tag_name":"{tag}","html_url":"https://github.com/SudhirDevOps1/NETPULSE/releases/tag/{tag}","prerelease":{prerelease},"draft":false,"assets":[{assets}]}}"#
        )
    }

    fn setup_asset(name: &str, url: &str, size: u64) -> String {
        format!(r#"{{"name":"{name}","browser_download_url":"{url}","size":{size}}}"#)
    }

    #[test]
    fn selects_newer_setup_asset_only() {
        let url = format!("{TRUSTED_DOWNLOAD_PREFIX}v1.1.0/NetPulse-Setup-1.1.0-x64.exe");
        let json = release_json(
            "v1.1.0",
            false,
            &setup_asset("NetPulse-Setup-1.1.0-x64.exe", &url, 9_000_000),
        );
        let update = select_update_from_json(&json, "1.0.0")
            .expect("json parses")
            .expect("update available");
        assert_eq!(update.version, "v1.1.0");
        assert_eq!(update.asset_name, "NetPulse-Setup-1.1.0-x64.exe");
        assert_eq!(update.download_url, url);
        assert_eq!(update.expected_size, 9_000_000);

        // Same version -> no update.
        assert!(select_update_from_json(&json, "1.1.0").unwrap().is_none());
        // Older remote -> no update.
        let old = release_json(
            "v0.9.0",
            false,
            &setup_asset("NetPulse-Setup-0.9.0-x64.exe", &url, 9_000_000),
        );
        assert!(select_update_from_json(&old, "1.0.0").unwrap().is_none());
        // Prerelease -> ignored.
        let pre = release_json(
            "v1.2.0-beta.1",
            true,
            &setup_asset("NetPulse-Setup-1.2.0-beta.1-x64.exe", &url, 9_000_000),
        );
        assert!(select_update_from_json(&pre, "1.0.0").unwrap().is_none());
    }

    #[test]
    fn rejects_release_with_only_untrusted_asset() {
        let evil = "https://evil.example.com/NetPulse-Setup-1.1.0-x64.exe";
        let json = release_json(
            "v1.1.0",
            false,
            &setup_asset("NetPulse-Setup-1.1.0-x64.exe", evil, 9_000_000),
        );
        assert!(select_update_from_json(&json, "1.0.0").unwrap().is_none());
    }

    #[test]
    fn validates_pe_size_and_header() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("setup.exe");

        // Too small + bad header.
        std::fs::write(&path, b"MZ").unwrap();
        assert!(validate_installer_file(&path).is_err());

        // Large enough but wrong header.
        let mut bytes = vec![0u8; (MIN_INSTALLER_BYTES + 1) as usize];
        bytes[0] = b'X';
        std::fs::write(&path, &bytes).unwrap();
        assert!(validate_installer_file(&path).is_err());

        // Valid MZ + >1 MiB.
        bytes[0] = b'M';
        bytes[1] = b'Z';
        std::fs::write(&path, &bytes).unwrap();
        let size = validate_installer_file(&path).unwrap();
        assert!(size > MIN_INSTALLER_BYTES);

        // Missing file.
        assert!(validate_installer_file(&dir.path().join("missing.exe")).is_err());
    }

    #[test]
    fn finalize_replaces_destination_atomically() {
        let dir = tempfile::tempdir().unwrap();
        let part = dir.path().join("update.exe.part");
        let final_path = dir.path().join("update.exe");
        let mut bytes = vec![0u8; (MIN_INSTALLER_BYTES + 10) as usize];
        bytes[0] = b'M';
        bytes[1] = b'Z';
        std::fs::write(&part, &bytes).unwrap();
        std::fs::write(&final_path, b"old").unwrap();

        let len = finalize_part_download(&part, &final_path).unwrap();
        assert!(len > MIN_INSTALLER_BYTES);
        assert!(!part.exists());
        assert!(final_path.exists());
        assert!(validate_installer_file(&final_path).is_ok());
    }
}
