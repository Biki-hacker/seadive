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
#[must_use]
pub fn sha256_hex(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut padded = Vec::with_capacity((data.len() + 9).div_ceil(64) * 64);
    padded.extend_from_slice(data);
    padded.push(0x80);
    while (padded.len() + 8) % 64 != 0 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    let mut w = [0u32; 64];
    for chunk in padded.chunks_exact(64) {
        for (i, slot) in w.iter_mut().take(16).enumerate() {
            let b = i * 4;
            *slot = u32::from_be_bytes([chunk[b], chunk[b + 1], chunk[b + 2], chunk[b + 3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }

    let mut hex = String::with_capacity(64);
    for word in h {
        for byte in word.to_be_bytes() {
            const HEX: &[u8; 16] = b"0123456789abcdef";
            hex.push(HEX[(byte >> 4) as usize] as char);
            hex.push(HEX[(byte & 0x0f) as usize] as char);
        }
    }
    hex
}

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
