//! Shared GitHub Releases self-updater for `seadive-gui.exe` and `seadive.exe`
//! with SHA-256 verification against `SHA256SUMS.txt` and safe running-binary swap on Windows.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use seadive_runtime::CancelToken;
use serde::{Deserialize, Serialize};

/// Canonical GitHub repository publishing Seadive releases.
pub const GITHUB_REPO: &str = "Biki-hacker/seadive";

/// GitHub REST endpoint returning the latest published release.
pub const LATEST_RELEASE_URL: &str =
    "https://api.github.com/repos/Biki-hacker/seadive/releases/latest";

/// Inno Setup `AppId` (matches `scripts/installer/seadive.iss`).
pub const INSTALLER_APP_ID: &str = "{6D2B4C18-7F9A-4E33-9C4D-9B7A2C8E4F11}";

const USER_AGENT: &str = concat!("seadive/", env!("CARGO_PKG_VERSION"));
const MAX_ASSET_BYTES: usize = 256 * 1024 * 1024;

/// Single downloadable GitHub release asset.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseAssetInfo {
    pub name: String,
    pub download_url: String,
}

/// Result of checking GitHub Releases against the currently running version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseCheckResult {
    pub current_version: String,
    pub latest_version: String,
    pub update_available: bool,
    pub release_url: String,
    pub notes: String,
    pub assets: Vec<ReleaseAssetInfo>,
}

/// Outcome of downloading, verifying, and swapping installed executables.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateInstallReport {
    pub version: String,
    pub primary_path: PathBuf,
    pub cli_updated: bool,
    pub cli_note: Option<String>,
    pub registry_note: Option<String>,
}

#[derive(Deserialize)]
struct GhRelease {
    tag_name: String,
    html_url: String,
    #[serde(default)]
    body: String,
    #[serde(default)]
    assets: Vec<GhAsset>,
}

#[derive(Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
}

/// Parses `v1.2.3` or `1.2.3` (ignoring any `-prerelease` suffix) into `(major, minor, patch)`.
#[must_use]
pub fn parse_semver(raw: &str) -> Option<(u64, u64, u64)> {
    let trimmed = raw.trim().trim_start_matches(['v', 'V']);
    let core = trimmed.split(['-', '+']).next()?;
    let mut parts = core.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next()?.parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

/// Returns `true` when `latest` represents a strictly newer semver release than `current`.
#[must_use]
pub fn is_newer_version(current: &str, latest: &str) -> bool {
    match (parse_semver(current), parse_semver(latest)) {
        (Some(cur), Some(lat)) => lat > cur,
        _ => false,
    }
}

/// Parses `<sha256>  <filename>` entries from `SHA256SUMS.txt`.
#[must_use]
pub fn parse_sha256sums(raw: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for line in raw.lines() {
        let trimmed = line.trim().trim_start_matches('\u{feff}');
        if trimmed.is_empty() {
            continue;
        }
        let mut iter = trimmed.split_whitespace();
        let (Some(hash), Some(name)) = (iter.next(), iter.next()) else {
            continue;
        };
        let clean_name = name.trim_start_matches('*');
        if hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            map.insert(clean_name.to_ascii_lowercase(), hash.to_ascii_lowercase());
        }
    }
    map
}

/// Zero-dependency FIPS 180-4 SHA-256 hex digest (works identically on Intel/AMD/ARM64).
pub use seadive_core::sha256_hex;

fn updater_client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .timeout(Duration::from_secs(120))
        .build()
        .map_err(|e| format!("failed creating updater HTTP client: {e}"))
}

/// Checks GitHub Releases for a newer Seadive release.
pub async fn check_latest_release(
    current_version: &str,
    cancel: &CancelToken,
) -> Result<ReleaseCheckResult, String> {
    if cancel.is_cancelled() {
        return Err("update check cancelled".to_string());
    }
    let client = updater_client()?;
    let resp = tokio::select! {
        biased;
        () = cancel.cancelled() => return Err("update check cancelled".to_string()),
        res = client
            .get(LATEST_RELEASE_URL)
            .header("Accept", "application/vnd.github+json")
            .timeout(Duration::from_secs(15))
            .send() => res.map_err(|e| format!("failed reaching GitHub Releases: {e}"))?
    };
    if !resp.status().is_success() {
        return Err(format!("GitHub Releases returned HTTP {}", resp.status()));
    }
    let gh: GhRelease = resp
        .json()
        .await
        .map_err(|e| format!("invalid GitHub release metadata: {e}"))?;
    let latest_version = gh
        .tag_name
        .trim()
        .trim_start_matches(['v', 'V'])
        .to_string();
    let update_available = is_newer_version(current_version, &latest_version);
    Ok(ReleaseCheckResult {
        current_version: current_version
            .trim()
            .trim_start_matches(['v', 'V'])
            .to_string(),
        latest_version,
        update_available,
        release_url: gh.html_url,
        notes: gh.body.lines().take(12).collect::<Vec<_>>().join("\n"),
        assets: gh
            .assets
            .into_iter()
            .map(|a| ReleaseAssetInfo {
                name: a.name,
                download_url: a.browser_download_url,
            })
            .collect(),
    })
}

async fn download_bytes(
    client: &reqwest::Client,
    url: &str,
    cancel: &CancelToken,
) -> Result<Vec<u8>, String> {
    let mut resp = tokio::select! {
        biased;
        () = cancel.cancelled() => return Err("download cancelled".to_string()),
        res = client.get(url).send() => res.map_err(|e| format!("download failed: {e}"))?
    };
    if !resp.status().is_success() {
        return Err(format!("download returned HTTP {}", resp.status()));
    }
    let mut out = Vec::new();
    loop {
        let chunk = tokio::select! {
            biased;
            () = cancel.cancelled() => return Err("download cancelled".to_string()),
            res = resp.chunk() => res.map_err(|e| format!("stream error: {e}"))?
        };
        let Some(bytes) = chunk else {
            break;
        };
        if out.len().saturating_add(bytes.len()) > MAX_ASSET_BYTES {
            return Err("release asset exceeded 256 MiB safety limit".to_string());
        }
        out.extend_from_slice(&bytes);
    }
    Ok(out)
}

fn find_companion_exe(current_exe: &Path, companion_name: &str) -> Option<PathBuf> {
    if let Some(parent) = current_exe.parent() {
        let beside = parent.join(companion_name);
        if beside.is_file() {
            return Some(beside);
        }
    }
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(companion_name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// Atomically replaces a (possibly running on Windows) executable using same-directory `.new`/`.old` rename.
fn replace_executable_atomically(target: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = target
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| format!("cannot determine directory for `{}`", target.display()))?;
    let name = target
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| format!("invalid executable name `{}`", target.display()))?;
    let new_path = parent.join(format!("{name}.new"));
    let old_path = parent.join(format!("{name}.old"));

    fs::write(&new_path, bytes).map_err(|e| {
        format!(
            "failed writing update `{}` (folder may require admin permissions): {e}",
            new_path.display()
        )
    })?;
    let _ = fs::remove_file(&old_path);
    if target.exists()
        && let Err(e) = fs::rename(target, &old_path)
    {
        let _ = fs::remove_file(&new_path);
        return Err(format!("failed moving current binary aside: {e}"));
    }
    if let Err(e) = fs::rename(&new_path, target) {
        let _ = fs::rename(&old_path, target);
        let _ = fs::remove_file(&new_path);
        return Err(format!("failed installing updated binary: {e}"));
    }
    Ok(())
}

/// Downloads, verifies SHA-256 against `SHA256SUMS.txt`, and installs the release.
/// When `is_gui` is `true`, also updates `seadive.exe` if installed alongside or on `PATH`.
pub async fn install_release_update(
    release: &ReleaseCheckResult,
    is_gui: bool,
    cancel: &CancelToken,
) -> Result<UpdateInstallReport, String> {
    let client = updater_client()?;
    let sums_asset = release
        .assets
        .iter()
        .find(|a| a.name.eq_ignore_ascii_case("SHA256SUMS.txt"))
        .ok_or_else(|| "release is missing SHA256SUMS.txt verification file".to_string())?;
    let sums_bytes = download_bytes(&client, &sums_asset.download_url, cancel).await?;
    let sums_text = String::from_utf8_lossy(&sums_bytes);
    let checksums = parse_sha256sums(&sums_text);

    let primary_name = if is_gui {
        "seadive-gui.exe"
    } else {
        "seadive.exe"
    };
    let primary_asset = release
        .assets
        .iter()
        .find(|a| a.name.eq_ignore_ascii_case(primary_name))
        .ok_or_else(|| format!("release is missing `{primary_name}` asset"))?;
    let expected_hash = checksums
        .get(&primary_name.to_ascii_lowercase())
        .ok_or_else(|| format!("SHA256SUMS.txt missing checksum for `{primary_name}`"))?;
    let primary_bytes = download_bytes(&client, &primary_asset.download_url, cancel).await?;
    let actual_hash = sha256_hex(&primary_bytes);
    if !actual_hash.eq_ignore_ascii_case(expected_hash) {
        return Err(format!(
            "SHA-256 mismatch for {primary_name} (expected {expected_hash}, got {actual_hash})"
        ));
    }

    let current_exe =
        std::env::current_exe().map_err(|e| format!("failed resolving current executable: {e}"))?;
    replace_executable_atomically(&current_exe, &primary_bytes)?;

    let mut cli_updated = false;
    let mut cli_note = None;
    if is_gui && let Some(cli_path) = find_companion_exe(&current_exe, "seadive.exe") {
        let cli_res = async {
            let cli_asset = release
                .assets
                .iter()
                .find(|a| a.name.eq_ignore_ascii_case("seadive.exe"))
                .ok_or_else(|| "release missing seadive.exe asset".to_string())?;
            let cli_expected = checksums
                .get("seadive.exe")
                .ok_or_else(|| "SHA256SUMS.txt missing checksum for seadive.exe".to_string())?;
            let cli_bytes = download_bytes(&client, &cli_asset.download_url, cancel).await?;
            let cli_actual = sha256_hex(&cli_bytes);
            if !cli_actual.eq_ignore_ascii_case(cli_expected) {
                return Err("SHA-256 mismatch for seadive.exe".to_string());
            }
            replace_executable_atomically(&cli_path, &cli_bytes)?;
            Ok::<PathBuf, String>(cli_path)
        }
        .await;
        match cli_res {
            Ok(p) => {
                cli_updated = true;
                cli_note = Some(format!("Also updated CLI at {}", p.display()));
            }
            Err(err) => {
                cli_note = Some(format!("GUI updated, but CLI update skipped: {err}"));
            }
        }
    }

    let mut registry_note = None;
    if let Some(install_dir) = current_exe.parent()
        && let Some((major, minor, _patch)) = parse_semver(&release.latest_version)
        && let (Ok(major_u32), Ok(minor_u32)) = (u32::try_from(major), u32::try_from(minor))
    {
        let clean_version = release.latest_version.trim().trim_start_matches(['v', 'V']);
        if let Err(err) = seadive_windows::sync_installed_app_version(
            INSTALLER_APP_ID,
            "Seadive",
            install_dir,
            clean_version,
            major_u32,
            minor_u32,
        ) {
            tracing::warn!(%err, "failed updating Windows Uninstall version metadata");
            registry_note = Some(format!("Control Panel version could not be updated: {err}"));
        }
    }

    Ok(UpdateInstallReport {
        version: release.latest_version.clone(),
        primary_path: current_exe,
        cli_updated,
        cli_note,
        registry_note,
    })
}

/// Repairs stale Windows Uninstall registry metadata (Control Panel / Settings) when the
/// running binary lives in an Inno Setup install directory whose recorded version lags behind.
pub fn sync_current_install_version() {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let Some(install_dir) = exe.parent() else {
        return;
    };
    let current = env!("CARGO_PKG_VERSION");
    let Some((major, minor, _patch)) = parse_semver(current) else {
        return;
    };
    let (Ok(major_u32), Ok(minor_u32)) = (u32::try_from(major), u32::try_from(minor)) else {
        return;
    };
    if let Err(err) = seadive_windows::sync_installed_app_version(
        INSTALLER_APP_ID,
        "Seadive",
        install_dir,
        current,
        major_u32,
        minor_u32,
    ) {
        tracing::warn!(%err, "failed syncing Windows Uninstall version metadata on startup");
    }
}

/// Removes stale `*.exe.old` files left behind after a Windows self-update swap.
pub fn cleanup_old_update_artifacts() {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let Some(dir) = exe.parent() else {
        return;
    };
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            if name.ends_with(".exe.old") || name.ends_with(".exe.new") {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
}

/// Spawns a fresh instance of the currently installed executable (used by Restart App button).
pub fn spawn_restarted_app(extra_args: &[&str]) -> Result<(), String> {
    let exe =
        std::env::current_exe().map_err(|e| format!("failed resolving current executable: {e}"))?;
    std::process::Command::new(&exe)
        .args(extra_args)
        .spawn()
        .map_err(|e| format!("failed restarting `{}`: {e}", exe.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_sha256_and_checksum_parsing_work() {
        assert_eq!(parse_semver("v0.1.2"), Some((0, 1, 2)));
        assert_eq!(parse_semver("1.4.0-rc.1"), Some((1, 4, 0)));
        assert_eq!(parse_semver("invalid"), None);
        assert!(is_newer_version("0.1.1", "v0.1.2"));
        assert!(!is_newer_version("0.1.1", "v0.1.1"));
        assert!(!is_newer_version("0.2.0", "v0.1.9"));

        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let sums = parse_sha256sums(
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad  seadive-gui.exe\n",
        );
        assert_eq!(
            sums.get("seadive-gui.exe").map(String::as_str),
            Some("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
        );
    }
}
