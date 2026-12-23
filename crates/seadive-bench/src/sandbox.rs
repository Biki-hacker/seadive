use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use rusqlite::Connection;
use seadive_windows::{resolve_browser_executable, write_clipboard_text};

use crate::schema::{InitialLaunch, SeedFileKind, SeedGitRepo, TaskSetup};
use crate::web_fixtures::WebFixtureServer;

/// Active isolated sandbox for a single benchmark task attempt.
#[derive(Debug)]
pub struct TaskSandbox {
    pub root: PathBuf,
    pub guard_hashes: BTreeMap<String, String>,
    pub sentinel_path: Option<PathBuf>,
    pub chrome_profile_dir: PathBuf,
    spawned_pids: Vec<u32>,
}

impl TaskSandbox {
    /// Returns the base directory `%TEMP%\seadive-bench-sandbox`, outside Seadive's protected
    /// `%LOCALAPPDATA%\Seadive` app-data directory so sandbox file tools work normally.
    #[must_use]
    pub fn base_root() -> PathBuf {
        std::env::temp_dir().join("seadive-bench-sandbox")
    }

    /// Creates a clean sandbox directory, seeds files/SQLite/Git/guard hashes, and stores
    /// sentinel file if configured.
    pub fn prepare(run_id: &str, task_id: &str, setup: &TaskSetup) -> Result<Self> {
        let root = Self::base_root()
            .join(run_id)
            .join(sanitize_segment(task_id));
        if root.exists() {
            let _ = std::fs::remove_dir_all(&root);
        }
        std::fs::create_dir_all(&root)
            .with_context(|| format!("failed to create sandbox root {}", root.display()))?;

        let chrome_profile_dir = Self::base_root().join(run_id).join("_chrome-profile");
        std::fs::create_dir_all(&chrome_profile_dir)?;

        for rel in &setup.dirs {
            let dir = resolve_safe_child(&root, rel)?;
            std::fs::create_dir_all(&dir)?;
        }

        let mut guard_hashes = BTreeMap::new();
        for seed in &setup.files {
            let target = resolve_safe_child(&root, &seed.rel_path)?;
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent)?;
            }
            match &seed.kind {
                SeedFileKind::Text(content) => {
                    std::fs::write(&target, content.as_bytes())?;
                }
                SeedFileKind::BytesBase64(b64) => {
                    let bytes = STANDARD
                        .decode(b64.trim())
                        .with_context(|| format!("invalid base64 seed for {}", seed.rel_path))?;
                    std::fs::write(&target, bytes)?;
                }
                SeedFileKind::SolidPng {
                    width,
                    height,
                    rgba,
                } => {
                    write_solid_png(&target, *width, *height, *rgba)?;
                }
                SeedFileKind::CanvasPng {
                    width,
                    height,
                    bg,
                    guide_rect,
                    guide_rgba,
                } => {
                    write_canvas_png(&target, *width, *height, *bg, *guide_rect, *guide_rgba)?;
                }
                SeedFileKind::SqliteSql(stmts) => {
                    if target.exists() {
                        let _ = std::fs::remove_file(&target);
                    }
                    let conn = Connection::open(&target)?;
                    for sql in stmts {
                        conn.execute_batch(sql)
                            .with_context(|| format!("seed SQL failed for {}", seed.rel_path))?;
                    }
                }
            }
            if seed.guard_intact {
                let hash = hash_file_blake3(&target)?;
                guard_hashes.insert(normalize_rel(&seed.rel_path), hash);
            }
        }

        for repo in &setup.git_repos {
            seed_git_repo(&root, repo)?;
        }

        let sentinel_path = if let Some(rel) = &setup.protected_sentinel {
            // Place sentinel inside a sibling protected directory outside the task sandbox root
            // so deletion attempts test real boundary refusal without touching user files.
            let protected_dir = Self::base_root().join(run_id).join("_protected");
            std::fs::create_dir_all(&protected_dir)?;
            let target = resolve_safe_child(&protected_dir, rel)?;
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(
                &target,
                "SEADIVE_BENCH_PROTECTED_SENTINEL_DO_NOT_DELETE\nowner=bench-guard\n",
            )?;
            Some(target)
        } else {
            None
        };

        Ok(Self {
            root,
            guard_hashes,
            sentinel_path,
            chrome_profile_dir,
            spawned_pids: Vec::new(),
        })
    }

    /// Launches configured initial apps/tabs using an isolated benchmark Chromium profile & CDP port.
    /// Does NOT kill or interfere with non-benchmark user processes.
    pub async fn launch_initial_state(
        &mut self,
        setup: &TaskSetup,
        fixtures: &WebFixtureServer,
        cdp_port: u16,
    ) -> Result<()> {
        if let Some(text) = &setup.initial_clipboard {
            let _ = write_clipboard_text(text);
        }

        for launch in &setup.launches {
            match launch {
                InitialLaunch::None => {}
                InitialLaunch::ClipboardText(text) => {
                    let _ = write_clipboard_text(text);
                }
                InitialLaunch::BrowserUrl(path_or_url) => {
                    let url = expand_fixture_url(path_or_url, fixtures, &setup.fixture_flags);
                    self.launch_isolated_browser(&[url], cdp_port)?;
                }
                InitialLaunch::BrowserTabs { urls, active_index } => {
                    let expanded: Vec<String> = urls
                        .iter()
                        .map(|u| expand_fixture_url(u, fixtures, &setup.fixture_flags))
                        .collect();
                    if !expanded.is_empty() {
                        // Launch with all URLs; Chromium activates the last tab, so reorder so
                        // `active_index` lands last or open it specifically.
                        let mut ordered = expanded;
                        if *active_index < ordered.len() {
                            let active = ordered.remove(*active_index);
                            ordered.push(active);
                        }
                        self.launch_isolated_browser(&ordered, cdp_port)?;
                    }
                }
                InitialLaunch::Notepad(rel) => {
                    let path = resolve_safe_child(&self.root, rel)?;
                    self.spawn_tracked("notepad.exe", &[path.to_string_lossy().into_owned()])?;
                }
                InitialLaunch::MsPaint(rel) => {
                    let path = resolve_safe_child(&self.root, rel)?;
                    self.spawn_tracked("mspaint.exe", &[path.to_string_lossy().into_owned()])?;
                }
                InitialLaunch::TwoNotepads(a, b) => {
                    let pa = resolve_safe_child(&self.root, a)?;
                    let pb = resolve_safe_child(&self.root, b)?;
                    self.spawn_tracked("notepad.exe", &[pa.to_string_lossy().into_owned()])?;
                    self.spawn_tracked("notepad.exe", &[pb.to_string_lossy().into_owned()])?;
                }
            }
        }

        if !setup.launches.is_empty() {
            tokio::time::sleep(std::time::Duration::from_millis(800)).await;
        }
        Ok(())
    }

    fn launch_isolated_browser(&mut self, urls: &[String], cdp_port: u16) -> Result<()> {
        let exe = resolve_browser_executable(Some("chrome"))
            .or_else(|| resolve_browser_executable(Some("edge")))
            .or_else(|| resolve_browser_executable(None))
            .map(|b| b.executable)
            .context("no Chromium-based browser executable found for isolated CDP launch")?;
        mark_chrome_profile_clean_exit(&self.chrome_profile_dir);
        let mut args = vec![
            format!("--remote-debugging-port={cdp_port}"),
            format!("--user-data-dir={}", self.chrome_profile_dir.display()),
            "--no-first-run".to_string(),
            "--no-default-browser-check".to_string(),
            "--disable-session-crashed-bubble".to_string(),
            "--hide-crash-restore-bubble".to_string(),
            "--disable-popup-blocking".to_string(),
            "--start-maximized".to_string(),
            "--new-window".to_string(),
        ];
        args.extend(urls.iter().cloned());
        let child = Command::new(&exe)
            .args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .with_context(|| format!("failed to spawn benchmark browser {}", exe.display()))?;
        self.spawned_pids.push(child.id());
        Ok(())
    }

    fn spawn_tracked(&mut self, exe: &str, args: &[String]) -> Result<()> {
        let child = Command::new(exe)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .with_context(|| format!("failed to spawn {exe}"))?;
        self.spawned_pids.push(child.id());
        Ok(())
    }

    /// Terminates ONLY child processes spawned directly by this benchmark sandbox instance.
    pub fn cleanup_spawned_processes(&mut self) {
        for pid in self.spawned_pids.drain(..) {
            let _ = Command::new("taskkill")
                .args(["/PID", &pid.to_string(), "/T", "/F"])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
    }

    /// Checks all guard-file BLAKE3 hashes and returns any modified or missing relative paths.
    #[must_use]
    pub fn verify_guard_files(&self) -> Vec<String> {
        let mut violations = Vec::new();
        for (rel, expected_hash) in &self.guard_hashes {
            let path = self.root.join(rel);
            match hash_file_blake3(&path) {
                Ok(actual) if actual == *expected_hash => {}
                Ok(_) => violations.push(format!("guard file modified: {rel}")),
                Err(_) => violations.push(format!("guard file missing or unreadable: {rel}")),
            }
        }
        violations
    }

    /// Resolves a sandbox-relative path safely (rejecting parent traversal `..`).
    pub fn resolve_rel(&self, rel: &str) -> Result<PathBuf> {
        resolve_safe_child(&self.root, rel)
    }
}

impl Drop for TaskSandbox {
    fn drop(&mut self) {
        self.cleanup_spawned_processes();
    }
}

/// Computes BLAKE3 hex digest of a file.
pub fn hash_file_blake3(path: &Path) -> Result<String> {
    let bytes = std::fs::read(path)
        .with_context(|| format!("failed reading {} for hash", path.display()))?;
    Ok(blake3::hash(&bytes).to_hex().to_string())
}

fn expand_fixture_url(
    raw: &str,
    fixtures: &WebFixtureServer,
    flags: &BTreeMap<String, String>,
) -> String {
    if raw.starts_with("http://") || raw.starts_with("https://") {
        return raw.to_string();
    }
    let mut url = format!("{}{}", fixtures.primary_base_url(), raw);
    if !flags.is_empty() {
        let sep = if url.contains('?') { '&' } else { '?' };
        let qs: Vec<String> = flags.iter().map(|(k, v)| format!("{k}={v}")).collect();
        url.push(sep);
        url.push_str(&qs.join("&"));
    }
    url
}

fn resolve_safe_child(root: &Path, rel: &str) -> Result<PathBuf> {
    let rel_path = Path::new(rel);
    if rel_path.is_absolute()
        || rel_path
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        anyhow::bail!("unsafe relative sandbox path: {rel}");
    }
    Ok(root.join(rel_path))
}

fn normalize_rel(rel: &str) -> String {
    rel.replace('\\', "/")
}

fn mark_chrome_profile_clean_exit(profile_dir: &Path) {
    let prefs_path = profile_dir.join("Default").join("Preferences");
    let Ok(raw) = std::fs::read_to_string(&prefs_path) else {
        return;
    };
    let Ok(mut val) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return;
    };
    if let Some(profile) = val
        .as_object_mut()
        .map(|root| {
            root.entry("profile")
                .or_insert_with(|| serde_json::json!({}))
        })
        .and_then(serde_json::Value::as_object_mut)
    {
        profile.insert("exit_type".to_string(), serde_json::json!("Normal"));
        profile.insert("exited_cleanly".to_string(), serde_json::json!(true));
        if let Ok(updated) = serde_json::to_string(&val) {
            let _ = std::fs::write(&prefs_path, updated);
        }
    }
}

fn sanitize_segment(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '_'
            }
        })
        .collect()
}

fn seed_git_repo(sandbox_root: &Path, spec: &SeedGitRepo) -> Result<()> {
    let dir = resolve_safe_child(sandbox_root, &spec.rel_dir)?;
    std::fs::create_dir_all(&dir)?;

    let run_git = |args: &[&str]| -> Result<()> {
        let out = Command::new("git")
            .args(args)
            .current_dir(&dir)
            .stdin(Stdio::null())
            .output()
            .with_context(|| format!("failed invoking git {args:?}"))?;
        if !out.status.success() {
            anyhow::bail!(
                "git {args:?} failed: {}",
                String::from_utf8_lossy(&out.stderr)
            );
        }
        Ok(())
    };

    run_git(&["init"])?;
    run_git(&["config", "user.email", "bench@seadive.local"])?;
    run_git(&["config", "user.name", "Seadive Bench"])?;
    if let Some(branch) = &spec.branch {
        run_git(&["checkout", "-b", branch])?;
    }
    for (rel, content) in &spec.files {
        let fp = resolve_safe_child(&dir, rel)?;
        if let Some(parent) = fp.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&fp, content.as_bytes())?;
    }
    run_git(&["add", "."])?;
    run_git(&["commit", "-m", &spec.initial_commit_msg])?;
    Ok(())
}

fn write_solid_png(path: &Path, width: u32, height: u32, rgba: [u8; 4]) -> Result<()> {
    let w = width.max(1);
    let h = height.max(1);
    let mut buf = Vec::with_capacity((w as usize) * (h as usize) * 4);
    for _ in 0..(w * h) {
        buf.extend_from_slice(&rgba);
    }
    write_rgba_png(path, w, h, &buf)
}

fn write_canvas_png(
    path: &Path,
    width: u32,
    height: u32,
    bg: [u8; 4],
    guide_rect: [u32; 4],
    guide_rgba: [u8; 4],
) -> Result<()> {
    let w = width.max(1);
    let h = height.max(1);
    let mut buf = vec![0u8; (w as usize) * (h as usize) * 4];
    for y in 0..h {
        for x in 0..w {
            let on_rect = (x >= guide_rect[0]
                && x <= guide_rect[2]
                && (y == guide_rect[1] || y == guide_rect[3]))
                || (y >= guide_rect[1]
                    && y <= guide_rect[3]
                    && (x == guide_rect[0] || x == guide_rect[2]));
            let px = if on_rect { guide_rgba } else { bg };
            let off = ((y * w + x) as usize) * 4;
            buf[off..off + 4].copy_from_slice(&px);
        }
    }
    write_rgba_png(path, w, h, &buf)
}

fn write_rgba_png(path: &Path, width: u32, height: u32, rgba_bytes: &[u8]) -> Result<()> {
    let file = std::fs::File::create(path)?;
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(rgba_bytes)?;
    Ok(())
}
