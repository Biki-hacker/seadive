use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use seadive_core::{CoreError, FailureClass};
use seadive_runtime::CancelToken;
use seadive_windows::{
    activate_start_app, fixed_non_system_drive_roots, is_uri_scheme_registered,
    list_start_apps_shared, match_start_app, resolve_app_path_registry, resolve_browser_executable,
    resolve_direct_start_app_executable, shell_open_target, suggest_start_apps,
};
use tokio::io::AsyncReadExt;

use crate::AgentError;

const MAX_DIR_ENTRIES: usize = 512;

/// Scoped directory entry metadata returned by filesystem inspection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FsEntry {
    pub path: PathBuf,
    pub is_dir: bool,
    pub byte_len: u64,
}

/// Metadata for an independently launched application process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchedApp {
    pub pid: u32,
    pub executable: String,
}

/// Captured output and exit status from controlled process execution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessResult {
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub truncated: bool,
}

/// Canonical filesystem scope boundary rejecting traversal, protected OS locations, and escaping symlinks.
#[derive(Debug, Clone)]
pub struct FilesystemScope {
    allowed_roots: Vec<PathBuf>,
    summary_hint: String,
}

impl FilesystemScope {
    /// Builds a scope after canonicalizing every allowed root directory.
    pub fn new(roots: Vec<PathBuf>) -> Result<Self, AgentError> {
        if roots.is_empty() {
            return Err(AgentError::Core(CoreError::PermissionDenied {
                reason: "filesystem scope must specify at least one root".to_string(),
            }));
        }
        let mut canonical = Vec::with_capacity(roots.len());
        for root in roots {
            let abs = std::fs::canonicalize(&root).map_err(|e| {
                AgentError::Core(CoreError::PermissionDenied {
                    reason: format!("invalid scope root {}: {e}", root.display()),
                })
            })?;
            if !abs.is_dir() {
                return Err(AgentError::Core(CoreError::PermissionDenied {
                    reason: format!("scope root {} is not a directory", root.display()),
                }));
            }
            canonical.push(abs);
        }
        Ok(Self {
            summary_hint: format_roots_hint(&canonical),
            allowed_roots: canonical,
        })
    }

    /// Builds a general user scope covering the user's home directory, temp dir, secondary local drives,
    /// and any custom `extra_roots` (`[paths].fs_roots`), while blocking protected OS/credential paths.
    pub fn with_user_defaults(extra_roots: &[PathBuf]) -> Result<Self, AgentError> {
        let mut allowed = Vec::new();

        if let Some(home) = std::env::var_os("USERPROFILE")
            .or_else(|| std::env::var_os("HOME"))
            .filter(|v| !v.is_empty())
            && let Ok(abs) = std::fs::canonicalize(PathBuf::from(home))
        {
            push_unique(&mut allowed, abs);
        }

        if let Ok(abs) = std::fs::canonicalize(std::env::temp_dir()) {
            push_unique(&mut allowed, abs);
        }

        let sys_root = std::env::var_os("SystemRoot")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
        if let Ok(abs) = std::fs::canonicalize(sys_root.join("Temp")) {
            push_unique(&mut allowed, abs);
        }

        for drive in fixed_non_system_drive_roots() {
            if let Ok(abs) = std::fs::canonicalize(&drive) {
                push_unique(&mut allowed, abs);
            }
        }

        for custom in extra_roots {
            let abs = std::fs::canonicalize(custom).map_err(|e| {
                AgentError::Core(CoreError::PermissionDenied {
                    reason: format!(
                        "Configured `[paths].fs_roots` directory `{}` cannot be opened: {e}",
                        custom.display()
                    ),
                })
            })?;
            if !abs.is_dir() {
                return Err(AgentError::Core(CoreError::PermissionDenied {
                    reason: format!(
                        "Configured `[paths].fs_roots` entry `{}` is not a directory",
                        custom.display()
                    ),
                }));
            }
            push_unique(&mut allowed, abs);
        }

        if allowed.is_empty()
            && let Ok(cwd) = std::env::current_dir()
            && let Ok(abs) = std::fs::canonicalize(cwd)
        {
            allowed.push(abs);
        }

        Ok(Self {
            summary_hint: format_roots_hint(&allowed),
            allowed_roots: allowed,
        })
    }

    /// Returns a concise summary of accessible filesystem root paths.
    #[must_use]
    pub fn summary_hint(&self) -> &str {
        &self.summary_hint
    }

    fn contains_canonical(&self, canonical: &Path) -> bool {
        self.allowed_roots
            .iter()
            .any(|root| path_starts_with_ci(canonical, root))
    }

    fn reject_outside(&self, path: &Path) -> AgentError {
        AgentError::Core(CoreError::PermissionDenied {
            reason: format!(
                "Path `{}` is outside Seadive's allowed roots ({}). Add custom folders under `[paths].fs_roots` in config.toml.",
                path.display(),
                self.summary_hint
            ),
        })
    }

    /// Validates an existing path by canonicalizing it and inspecting reparse/symlink attributes.
    pub fn validate_existing(&self, path: &Path) -> Result<PathBuf, AgentError> {
        let meta = match std::fs::symlink_metadata(path) {
            Ok(meta) => meta,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                // Verify ancestor/lexical containment first so out-of-scope paths
                // always yield PermissionDenied rather than leaking existence.
                let _ = self.validate_for_create(path)?;
                let hint = self.sibling_entries_hint(path);
                return Err(AgentError::Failure {
                    class: FailureClass::Fatal,
                    detail: format!("cannot stat `{}`: {e}{hint}", path.display()),
                });
            }
            Err(e) => {
                return Err(AgentError::Failure {
                    class: FailureClass::Fatal,
                    detail: format!("cannot stat `{}`: {e}", path.display()),
                });
            }
        };
        if is_reparse_or_symlink(&meta) {
            let resolved = std::fs::canonicalize(path).map_err(|_| self.reject_outside(path))?;
            if !self.contains_canonical(&resolved) {
                return Err(self.reject_outside(path));
            }
            ensure_not_protected(&resolved)?;
            return Ok(resolved);
        }
        let canonical = std::fs::canonicalize(path).map_err(|e| AgentError::Failure {
            class: FailureClass::Fatal,
            detail: format!("canonicalize failed for `{}`: {e}", path.display()),
        })?;
        if !self.contains_canonical(&canonical) {
            return Err(self.reject_outside(path));
        }
        ensure_not_protected(&canonical)?;
        Ok(canonical)
    }

    /// Validates a target path whose leaf file/subdirectories may not yet exist.
    pub fn validate_for_create(&self, path: &Path) -> Result<PathBuf, AgentError> {
        if let Ok(meta) = std::fs::symlink_metadata(path) {
            if is_reparse_or_symlink(&meta) {
                // Reject dangling symlinks/junctions instead of creating files through them.
                return self.validate_existing(path);
            }
            return self.validate_existing(path);
        }
        let mut remainder = Vec::new();
        let mut cursor = path;
        loop {
            match std::fs::symlink_metadata(cursor) {
                Ok(meta) => {
                    if is_reparse_or_symlink(&meta) {
                        // Validate reparse point strictly (dangling link rejects outside scope).
                        let _ = self.validate_existing(cursor)?;
                    }
                    break;
                }
                Err(e) if e.kind() == ErrorKind::NotFound => {}
                Err(_) => break,
            }
            let Some(name) = cursor.file_name() else {
                return Err(self.reject_outside(path));
            };
            remainder.push(name.to_os_string());
            let Some(parent) = cursor.parent() else {
                return Err(self.reject_outside(path));
            };
            cursor = parent;
            if cursor.as_os_str().is_empty() {
                break;
            }
        }
        let ancestor = if cursor.as_os_str().is_empty() {
            Path::new(".")
        } else {
            cursor
        };
        let mut resolved = self.validate_existing(ancestor)?;
        for part in remainder.into_iter().rev() {
            let part_path = Path::new(&part);
            if part_path
                .components()
                .any(|c| !matches!(c, Component::Normal(_)))
            {
                return Err(self.reject_outside(path));
            }
            let part_str = part.to_string_lossy();
            if part_str.ends_with('.') || part_str.ends_with(' ') || part_str.contains(':') {
                return Err(self.reject_outside(path));
            }
            resolved.push(part);
        }
        if !self.contains_canonical(&resolved) {
            return Err(self.reject_outside(path));
        }
        ensure_not_protected(&resolved)?;
        Ok(resolved)
    }

    /// Lists direct entries inside `dir`.
    pub fn list_dir(&self, dir: &Path, max_entries: usize) -> Result<Vec<FsEntry>, AgentError> {
        let canonical = self.validate_existing(dir)?;
        let cap = max_entries.clamp(1, MAX_DIR_ENTRIES);
        let mut out = Vec::new();
        let iter = std::fs::read_dir(&canonical).map_err(|e| AgentError::Failure {
            class: FailureClass::Fatal,
            detail: format!("read_dir `{}` failed: {e}", canonical.display()),
        })?;
        for item in iter {
            if out.len() >= cap {
                break;
            }
            let entry = item.map_err(|e| AgentError::Failure {
                class: FailureClass::Transient,
                detail: e.to_string(),
            })?;
            let entry_path = entry.path();
            if is_protected_system_path(&entry_path) {
                continue;
            }
            let meta = match std::fs::symlink_metadata(&entry_path) {
                Ok(m) => m,
                Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::PermissionDenied) => {
                    continue;
                }
                Err(e) => {
                    return Err(AgentError::Failure {
                        class: FailureClass::Transient,
                        detail: e.to_string(),
                    });
                }
            };
            out.push(FsEntry {
                path: entry_path,
                is_dir: meta.is_dir(),
                byte_len: meta.len(),
            });
        }
        out.sort_by(|a, b| {
            a.path
                .to_string_lossy()
                .to_ascii_lowercase()
                .cmp(&b.path.to_string_lossy().to_ascii_lowercase())
        });
        Ok(out)
    }

    /// Recursively searches inside `root` for filenames containing `query` without leaving scope.
    pub fn search_files(
        &self,
        root: &Path,
        query: &str,
        max_results: usize,
    ) -> Result<Vec<PathBuf>, AgentError> {
        let canonical = self.validate_existing(root)?;
        let needle = query.to_ascii_lowercase();
        let mut stack = vec![canonical];
        let mut hits = Vec::new();
        while let Some(dir) = stack.pop() {
            if hits.len() >= max_results {
                break;
            }
            let Ok(iter) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in iter.flatten() {
                if hits.len() >= max_results {
                    break;
                }
                let path = entry.path();
                let Ok(meta) = std::fs::symlink_metadata(&path) else {
                    continue;
                };
                if is_reparse_or_symlink(&meta) || is_protected_system_path(&path) {
                    continue;
                }
                if meta.is_dir() {
                    stack.push(path);
                } else if path
                    .file_name()
                    .map(|n| n.to_string_lossy().to_ascii_lowercase().contains(&needle))
                    .unwrap_or(false)
                {
                    hits.push(path);
                }
            }
        }
        Ok(hits)
    }

    /// Reads a UTF-8 file inside scope bounded by `max_bytes`.
    pub fn read_file(&self, path: &Path, max_bytes: usize) -> Result<String, AgentError> {
        let canonical = self.validate_existing(path)?;
        let meta = std::fs::metadata(&canonical).map_err(|e| AgentError::Failure {
            class: FailureClass::Fatal,
            detail: e.to_string(),
        })?;
        if meta.len() > max_bytes as u64 {
            return Err(AgentError::Failure {
                class: FailureClass::ValidationFailed,
                detail: format!(
                    "file `{}` ({} bytes) exceeds max read limit {max_bytes}",
                    canonical.display(),
                    meta.len()
                ),
            });
        }
        std::fs::read_to_string(&canonical).map_err(|e| AgentError::Failure {
            class: FailureClass::Fatal,
            detail: format!("failed to read `{}`: {e}", canonical.display()),
        })
    }

    /// Writes UTF-8 `content` to `path` inside scope, optionally creating missing parent dirs.
    pub fn write_file(
        &self,
        path: &Path,
        content: &str,
        create_dirs: bool,
    ) -> Result<PathBuf, AgentError> {
        let target = self.validate_for_create(path)?;
        ensure_not_protected(&target)?;
        if create_dirs && let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| friendly_io_error("creating folder", parent, &e))?;
        }
        std::fs::write(&target, content)
            .map_err(|e| friendly_io_error("writing file", &target, &e))?;
        Ok(target)
    }

    /// Replaces `old_text` with `new_text` inside an existing UTF-8 file strictly within scope.
    /// When `replace_all` is `false`, requires exactly one match to prevent unintended edits.
    pub fn edit_file(
        &self,
        path: &Path,
        old_text: &str,
        new_text: &str,
        replace_all: bool,
    ) -> Result<usize, AgentError> {
        let target = self.validate_existing(path)?;
        ensure_not_protected(&target)?;
        let content = self.read_file(&target, 1024 * 1024)?;
        let count = content.matches(old_text).count();
        if count == 0 {
            return Err(AgentError::Failure {
                class: FailureClass::ValidationFailed,
                detail: format!("old_text not found in `{}`", target.display()),
            });
        }
        if !replace_all && count > 1 {
            return Err(AgentError::Failure {
                class: FailureClass::ValidationFailed,
                detail: format!(
                    "old_text matched {count} times in `{}`; provide more context or set replace_all=true",
                    target.display()
                ),
            });
        }
        let updated = if replace_all {
            content.replace(old_text, new_text)
        } else {
            content.replacen(old_text, new_text, 1)
        };
        std::fs::write(&target, updated)
            .map_err(|e| friendly_io_error("editing file", &target, &e))?;
        Ok(if replace_all { count } else { 1 })
    }

    /// Moves/renames a file strictly within scope.
    pub fn move_file(&self, from: &Path, to: &Path) -> Result<PathBuf, AgentError> {
        self.move_file_with_dirs(from, to, false)
    }

    /// Moves/renames a file strictly within scope, optionally creating missing destination dirs.
    pub fn move_file_with_dirs(
        &self,
        from: &Path,
        to: &Path,
        create_dirs: bool,
    ) -> Result<PathBuf, AgentError> {
        let src = self.validate_existing(from)?;
        ensure_not_protected(&src)?;
        let dst = self.validate_for_create(to)?;
        ensure_not_protected(&dst)?;
        if path_starts_with_ci(&src, &dst) && path_starts_with_ci(&dst, &src) {
            return Err(AgentError::Failure {
                class: FailureClass::ValidationFailed,
                detail: format!("source and destination are identical: `{}`", src.display()),
            });
        }
        if create_dirs && let Some(parent) = dst.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| friendly_io_error("creating folder", parent, &e))?;
        }
        std::fs::rename(&src, &dst).map_err(|e| friendly_io_error("moving file", &src, &e))?;
        Ok(dst)
    }

    /// Copies a file strictly within scope, optionally creating missing destination dirs.
    pub fn copy_file(
        &self,
        from: &Path,
        to: &Path,
        create_dirs: bool,
    ) -> Result<PathBuf, AgentError> {
        let src = self.validate_existing(from)?;
        ensure_not_protected(&src)?;
        let dst = self.validate_for_create(to)?;
        ensure_not_protected(&dst)?;
        if path_starts_with_ci(&src, &dst) && path_starts_with_ci(&dst, &src) {
            return Err(AgentError::Failure {
                class: FailureClass::ValidationFailed,
                detail: format!(
                    "refusing to copy `{}` onto itself; choose a different destination path",
                    src.display()
                ),
            });
        }
        if create_dirs && let Some(parent) = dst.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| friendly_io_error("creating folder", parent, &e))?;
        }
        let _ =
            std::fs::copy(&src, &dst).map_err(|e| friendly_io_error("copying file", &src, &e))?;
        Ok(dst)
    }

    fn sibling_entries_hint(&self, missing_path: &Path) -> String {
        let Some(parent) = missing_path.parent().filter(|p| !p.as_os_str().is_empty()) else {
            return String::new();
        };
        let Ok(canonical_parent) = std::fs::canonicalize(parent) else {
            return String::new();
        };
        if !self.contains_canonical(&canonical_parent)
            || is_protected_system_path(&canonical_parent)
        {
            return String::new();
        }
        let Ok(iter) = std::fs::read_dir(&canonical_parent) else {
            return String::new();
        };
        let mut names: Vec<String> = iter
            .flatten()
            .filter_map(|entry| {
                let p = entry.path();
                if is_protected_system_path(&p) {
                    return None;
                }
                let mut name = entry.file_name().to_string_lossy().into_owned();
                if p.is_dir() {
                    name.push('/');
                }
                Some(name)
            })
            .collect();
        if names.is_empty() {
            return String::new();
        }
        names.sort_by_key(|a| a.to_ascii_lowercase());
        names.truncate(8);
        format!(
            " (available in `{}`: {})",
            display_clean_path(&canonical_parent),
            names.join(", ")
        )
    }

    /// Deletes a file strictly within scope.
    pub fn delete_file(&self, path: &Path) -> Result<(), AgentError> {
        let target = self.validate_existing(path)?;
        ensure_not_protected(&target)?;
        std::fs::remove_file(&target).map_err(|e| friendly_io_error("deleting file", &target, &e))
    }
}

fn friendly_io_error(action: &str, path: &Path, err: &std::io::Error) -> AgentError {
    let hint = match err.raw_os_error() {
        Some(32 | 33) => "the file is currently open or locked by another program",
        Some(5) => "access was denied (check permissions or run as Administrator if needed)",
        _ if err.kind() == ErrorKind::PermissionDenied => {
            "permission denied (check permissions or protected system state)"
        }
        _ => {
            return AgentError::Failure {
                class: FailureClass::Fatal,
                detail: format!("Failed {action} `{}`: {err}", path.display()),
            };
        }
    };
    AgentError::Failure {
        class: FailureClass::Fatal,
        detail: format!("Failed {action} `{}`: {hint}.", path.display()),
    }
}

fn normalize_windows_path(path: &Path) -> String {
    let raw = path
        .to_string_lossy()
        .replace('/', "\\")
        .to_ascii_lowercase();
    let stripped = raw
        .strip_prefix("\\\\?\\")
        .or_else(|| raw.strip_prefix("\\\\.\\"))
        .unwrap_or(&raw);
    let (drive, body) = if stripped.as_bytes().get(1) == Some(&b':') {
        (&stripped[..2], &stripped[2..])
    } else {
        ("", stripped)
    };
    let mut parts: Vec<&str> = Vec::new();
    for seg in body.split('\\') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            let _ = parts.pop();
            continue;
        }
        let no_ads = seg.split(':').next().unwrap_or(seg);
        let clean = no_ads.trim_end_matches(['.', ' ']);
        if !clean.is_empty() {
            parts.push(clean);
        }
    }
    if parts.is_empty() {
        drive.to_string()
    } else {
        let mut out = String::with_capacity(drive.len() + body.len() + 1);
        out.push_str(drive);
        for p in parts {
            out.push('\\');
            out.push_str(p);
        }
        out
    }
}

fn path_starts_with_ci(path: &Path, root: &Path) -> bool {
    let p = normalize_windows_path(path);
    let r = normalize_windows_path(root);
    if p == r {
        return true;
    }
    if r.is_empty() {
        return false;
    }
    if let Some(rest) = p.strip_prefix(&r) {
        rest.starts_with('\\')
    } else {
        false
    }
}

fn is_windows_temp_subpath(without_drive: &str) -> bool {
    without_drive == "\\windows\\temp" || without_drive.starts_with("\\windows\\temp\\")
}

fn strip_drive_prefix(norm: &str) -> &str {
    if norm.as_bytes().get(1) == Some(&b':') {
        norm.get(2..).unwrap_or(norm)
    } else {
        norm
    }
}

/// Returns `true` when `path` targets an OS system, boot, program, or credential location.
#[must_use]
pub fn is_protected_system_path(path: &Path) -> bool {
    let norm = normalize_windows_path(path);
    let without_drive = strip_drive_prefix(&norm);

    if (without_drive == "\\windows" || without_drive.starts_with("\\windows\\"))
        && !is_windows_temp_subpath(without_drive)
    {
        return true;
    }

    const PROTECTED_PREFIXES: &[&str] = &[
        "\\program files",
        "\\program files (x86)",
        "\\programdata\\microsoft\\windows",
        "\\system volume information",
        "\\$recycle.bin",
        "\\recovery",
        "\\boot",
    ];
    for prefix in PROTECTED_PREFIXES {
        if without_drive == *prefix
            || without_drive
                .strip_prefix(prefix)
                .is_some_and(|rest| rest.starts_with('\\'))
        {
            return true;
        }
    }

    const PROTECTED_ROOT_FILES: &[&str] = &[
        "\\pagefile.sys",
        "\\hiberfil.sys",
        "\\swapfile.sys",
        "\\bootmgr",
        "\\bootnxt",
    ];
    if PROTECTED_ROOT_FILES.contains(&without_drive) {
        return true;
    }

    const PROTECTED_SEGMENTS: &[&str] = &[
        "\\.ssh",
        "\\.gnupg",
        "\\appdata\\roaming\\microsoft\\protect",
        "\\appdata\\local\\microsoft\\credentials",
        "\\appdata\\roaming\\seadive",
        "\\appdata\\local\\seadive",
    ];
    for seg in PROTECTED_SEGMENTS {
        if without_drive.ends_with(seg) || without_drive.contains(&format!("{seg}\\")) {
            return true;
        }
    }
    false
}

fn ensure_not_protected(path: &Path) -> Result<(), AgentError> {
    if is_protected_system_path(path) {
        return Err(AgentError::Core(CoreError::PermissionDenied {
            reason: format!(
                "Blocked for safety: `{}` is a protected Windows system, program, or credential location.",
                path.display()
            ),
        }));
    }
    Ok(())
}

fn push_unique(vec: &mut Vec<PathBuf>, item: PathBuf) {
    if !vec.iter().any(|existing| {
        path_starts_with_ci(existing, &item) && path_starts_with_ci(&item, existing)
    }) {
        vec.push(item);
    }
}

fn format_roots_hint(allowed: &[PathBuf]) -> String {
    let list: Vec<String> = allowed.iter().map(|p| display_clean_path(p)).collect();
    list.join(", ")
}

fn display_clean_path(path: &Path) -> String {
    let raw = path.to_string_lossy();
    raw.strip_prefix("\\\\?\\").unwrap_or(&raw).to_string()
}

fn is_reparse_or_symlink(meta: &std::fs::Metadata) -> bool {
    if meta.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        if (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
            return true;
        }
    }
    false
}

fn validate_working_dir(
    working_dir: Option<&Path>,
    scope: Option<&FilesystemScope>,
) -> Result<Option<PathBuf>, AgentError> {
    let Some(dir) = working_dir else {
        return Ok(None);
    };
    let resolved = if let Some(sc) = scope {
        sc.validate_existing(dir)?
    } else {
        std::fs::canonicalize(dir).map_err(|e| AgentError::Failure {
            class: FailureClass::ValidationFailed,
            detail: format!("invalid working directory `{}`: {e}", dir.display()),
        })?
    };
    if !resolved.is_dir() {
        return Err(AgentError::Failure {
            class: FailureClass::ValidationFailed,
            detail: format!(
                "working directory `{}` is not a directory",
                resolved.display()
            ),
        });
    }
    Ok(Some(resolved))
}

pub(crate) fn is_browser_hint(trimmed: &str) -> bool {
    let lower = trimmed.trim().to_ascii_lowercase();
    let stem = lower.strip_suffix(".exe").unwrap_or(&lower);
    matches!(
        stem,
        "browser"
            | "web browser"
            | "default browser"
            | "primary browser"
            | "chrome"
            | "google chrome"
            | "msedge"
            | "edge"
            | "microsoft edge"
            | "brave"
            | "firefox"
            | "mozilla firefox"
            | "opera"
            | "vivaldi"
            | "arc"
            | "zen"
            | "chromium"
            | "thorium"
    )
}

fn is_chromium_exe_path(path: &Path) -> bool {
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    matches!(
        stem.as_str(),
        "chrome" | "msedge" | "brave" | "chromium" | "opera" | "vivaldi" | "arc" | "thorium"
    )
}

fn filter_cdp_args(exe_path: &Path, args: &[String], supports_cdp_flags: bool) -> Vec<String> {
    if !supports_cdp_flags {
        return args
            .iter()
            .filter(|a| {
                !a.starts_with("--remote-debugging-port=")
                    && !a.starts_with("--user-data-dir=")
                    && !a.eq_ignore_ascii_case("--guest")
            })
            .cloned()
            .collect();
    }
    // Keep explicit `--user-data-dir` + `--remote-debugging-port` intact because Chrome 136+
    // ignores remote debugging on the default User Data directory. Only strip `--guest`.
    let mut out: Vec<String> = args
        .iter()
        .filter(|a| !a.eq_ignore_ascii_case("--guest"))
        .cloned()
        .collect();
    let has_profile_flag = out
        .iter()
        .any(|a| a.to_ascii_lowercase().starts_with("--profile-directory="));
    let has_custom_user_data = out
        .iter()
        .any(|a| a.to_ascii_lowercase().starts_with("--user-data-dir="));
    if !has_profile_flag
        && !has_custom_user_data
        && let Some(profile_dir) =
            crate::helpers::resolve_chromium_profile_directory(exe_path, None)
    {
        out.insert(0, format!("--profile-directory={profile_dir}"));
    }
    out
}

fn resolve_known_executable(executable: &str) -> (PathBuf, bool) {
    let trimmed = executable.trim();
    if trimmed.contains('\\') || trimmed.contains('/') {
        let path = PathBuf::from(trimmed);
        return (path.clone(), is_chromium_exe_path(&path));
    }
    if is_browser_hint(trimmed)
        && let Some(browser) = resolve_browser_executable(Some(trimmed))
    {
        return (browser.executable, browser.supports_cdp);
    }
    let path = PathBuf::from(trimmed);
    let cdp = is_chromium_exe_path(&path);
    (path, cdp)
}

fn resolve_and_activate_start_app(
    query: &str,
    args: &[String],
    cwd: Option<&Path>,
) -> Result<LaunchedApp, AgentError> {
    let apps = list_start_apps_shared()?;
    let trimmed = query.trim();
    let exact_entry = trimmed
        .get(..17)
        .filter(|p| p.eq_ignore_ascii_case("shell:appsfolder\\"))
        .and_then(|_| {
            let aumid = trimmed.get(17..)?;
            apps.iter().find(|e| e.aumid.eq_ignore_ascii_case(aumid))
        });
    if let Some(entry) = exact_entry.or_else(|| match_start_app(query, &apps)) {
        if let Some(exe) = resolve_direct_start_app_executable(&entry.aumid) {
            let filtered = filter_cdp_args(&exe, args, is_chromium_exe_path(&exe));
            let mut cmd = std::process::Command::new(&exe);
            cmd.args(&filtered);
            if let Some(dir) = cwd {
                cmd.current_dir(dir);
            }
            let child = cmd.spawn().map_err(|e| AgentError::Failure {
                class: FailureClass::Fatal,
                detail: format!("failed to launch `{}`: {e}", exe.display()),
            })?;
            return Ok(LaunchedApp {
                pid: child.id(),
                executable: exe.to_string_lossy().into_owned(),
            });
        }
        let pid = activate_start_app(&entry.aumid, args)?;
        return Ok(LaunchedApp {
            pid,
            executable: format!("app:{} ({})", entry.name, entry.aumid),
        });
    }
    let suggestions = suggest_start_apps(query, &apps, 6);
    let hint = if suggestions.is_empty() {
        String::new()
    } else {
        format!(" Closest installed apps: {}.", suggestions.join(", "))
    };
    Err(AgentError::Failure {
        class: FailureClass::Fatal,
        detail: format!("no executable or installed Windows app matched `{query}`.{hint}"),
    })
}

fn try_intercept_explorer_guess(
    resolved_exe: &Path,
    args: &[String],
) -> Option<Result<LaunchedApp, AgentError>> {
    let exe_name = resolved_exe.file_name()?.to_string_lossy();
    if !exe_name.eq_ignore_ascii_case("explorer") && !exe_name.eq_ignore_ascii_case("explorer.exe")
    {
        return None;
    }
    let first = args.first()?.trim();
    let lower = first.to_ascii_lowercase();
    if lower.starts_with("shell:appsfolder\\") {
        return Some(resolve_and_activate_start_app(first, &args[1..], None));
    }
    // Dispatch registered `ms-settings:` and known `shell:` folder targets directly via
    // `ShellExecuteW` to avoid spawning a new `explorer.exe` process intermediary.
    if args.len() == 1
        && (lower.starts_with("shell:")
            || (lower.starts_with("ms-settings:") && is_uri_scheme_registered("ms-settings")))
    {
        return Some(
            shell_open_target(first)
                .map_err(AgentError::from)
                .map(|()| LaunchedApp {
                    pid: 0,
                    executable: first.to_string(),
                }),
        );
    }
    // Check guessed URI protocols (`ms-copilot:` etc.), ignoring Windows drive paths (`C:\...`) and `shell:`.
    if !lower.starts_with("shell:")
        && let Some((scheme, _)) = first.split_once(':')
        && scheme.len() >= 2
        && scheme
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
        && !is_uri_scheme_registered(scheme)
    {
        return Some(resolve_and_activate_start_app(first, &args[1..], None));
    }
    None
}

/// Launches an application directly using an explicit executable, Start Menu app name, or `AppUserModelId`.
pub fn launch_application(
    executable: &str,
    args: &[String],
    working_dir: Option<&Path>,
    scope: Option<&FilesystemScope>,
) -> Result<LaunchedApp, AgentError> {
    if executable.trim().is_empty() || executable.contains('\0') {
        return Err(AgentError::Failure {
            class: FailureClass::ValidationFailed,
            detail: "executable must not be empty or contain NUL".to_string(),
        });
    }
    if args.iter().any(|arg| arg.contains('\0')) {
        return Err(AgentError::Failure {
            class: FailureClass::ValidationFailed,
            detail: "application arguments must not contain NUL".to_string(),
        });
    }
    let cwd = validate_working_dir(working_dir, scope)?;
    let trimmed = executable.trim();
    if trimmed
        .to_ascii_lowercase()
        .starts_with("shell:appsfolder\\")
    {
        return resolve_and_activate_start_app(trimmed, args, cwd.as_deref());
    }

    let (resolved_exe, supports_cdp_flags) = resolve_known_executable(executable);
    if cwd.is_none()
        && let Some(intercepted) = try_intercept_explorer_guess(&resolved_exe, args)
    {
        return intercepted;
    }

    let mut cmd = std::process::Command::new(&resolved_exe);
    cmd.args(filter_cdp_args(&resolved_exe, args, supports_cdp_flags));
    if let Some(dir) = &cwd {
        cmd.current_dir(dir);
    }

    match cmd.spawn() {
        Ok(child) => Ok(LaunchedApp {
            pid: child.id(),
            executable: resolved_exe.to_string_lossy().into_owned(),
        }),
        Err(e)
            if e.kind() == ErrorKind::NotFound
                && !trimmed.contains('\\')
                && !trimmed.contains('/') =>
        {
            if let Some(reg_exe) = resolve_app_path_registry(trimmed) {
                let mut reg_cmd = std::process::Command::new(&reg_exe);
                reg_cmd.args(filter_cdp_args(
                    &reg_exe,
                    args,
                    is_chromium_exe_path(&reg_exe),
                ));
                if let Some(dir) = &cwd {
                    reg_cmd.current_dir(dir);
                }
                if let Ok(child) = reg_cmd.spawn() {
                    return Ok(LaunchedApp {
                        pid: child.id(),
                        executable: reg_exe.to_string_lossy().into_owned(),
                    });
                }
            }
            resolve_and_activate_start_app(trimmed, args, cwd.as_deref())
        }
        Err(e) => Err(AgentError::Failure {
            class: FailureClass::Fatal,
            detail: format!("failed to launch `{}`: {e}", resolved_exe.display()),
        }),
    }
}

/// Executes a bounded, cancellable child process with explicit argument array and captured output (`SPEC.md` §9.3).
pub async fn run_controlled_process(
    executable: &str,
    args: &[String],
    working_dir: Option<&Path>,
    scope: Option<&FilesystemScope>,
    max_output_bytes: usize,
    timeout: Duration,
    cancel: &CancelToken,
) -> Result<ProcessResult, AgentError> {
    if cancel.is_cancelled() {
        return Err(AgentError::Core(CoreError::TaskCancelled));
    }
    if executable.trim().is_empty() || executable.contains('\0') {
        return Err(AgentError::Failure {
            class: FailureClass::ValidationFailed,
            detail: "executable must not be empty or contain NUL".to_string(),
        });
    }
    if args.iter().any(|arg| arg.contains('\0')) {
        return Err(AgentError::Failure {
            class: FailureClass::ValidationFailed,
            detail: "process arguments must not contain NUL".to_string(),
        });
    }
    let cwd = validate_working_dir(working_dir, scope)?;

    let mut cmd = tokio::process::Command::new(executable);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }

    let mut child = cmd.spawn().map_err(|e| AgentError::Failure {
        class: FailureClass::Fatal,
        detail: format!("failed to spawn `{executable}`: {e}"),
    })?;

    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();

    struct AbortOnDrop<T>(Option<tokio::task::JoinHandle<T>>);
    impl<T> Drop for AbortOnDrop<T> {
        fn drop(&mut self) {
            if let Some(h) = self.0.take() {
                h.abort();
            }
        }
    }

    let mut out_guard = AbortOnDrop(Some(tokio::spawn(read_bounded_stream(
        stdout_pipe,
        max_output_bytes,
    ))));
    let mut err_guard = AbortOnDrop(Some(tokio::spawn(read_bounded_stream(
        stderr_pipe,
        max_output_bytes,
    ))));

    let status = tokio::select! {
        biased;
        () = cancel.cancelled() => {
            let _ = child.kill().await;
            let _ = child.wait().await;
            return Err(AgentError::Core(CoreError::TaskCancelled));
        }
        res = tokio::time::timeout(timeout, child.wait()) => match res {
            Ok(Ok(s)) => s,
            Ok(Err(e)) => {
                return Err(AgentError::Failure {
                    class: FailureClass::Fatal,
                    detail: format!("process wait failed: {e}"),
                });
            }
            Err(_) => {
                let _ = child.kill().await;
                let _ = child.wait().await;
                return Err(AgentError::Failure {
                    class: FailureClass::Timeout,
                    detail: format!("process `{executable}` timed out after {} ms", timeout.as_millis()),
                });
            }
        }
    };

    let drain_deadline = tokio::time::Instant::now() + Duration::from_millis(250);
    let drain_fut = async {
        let out_res = match out_guard.0.take() {
            Some(h) => h.await.unwrap_or_default(),
            None => (String::new(), false),
        };
        let err_res = match err_guard.0.take() {
            Some(h) => h.await.unwrap_or_default(),
            None => (String::new(), false),
        };
        (out_res, err_res)
    };
    let ((stdout, out_trunc), (stderr, err_trunc)) = tokio::select! {
        biased;
        () = cancel.cancelled() => return Err(AgentError::Core(CoreError::TaskCancelled)),
        res = tokio::time::timeout_at(drain_deadline, drain_fut) => {
            res.unwrap_or_else(|_| ((String::new(), true), (String::new(), true)))
        }
    };

    Ok(ProcessResult {
        exit_code: status.code(),
        stdout,
        stderr,
        truncated: out_trunc || err_trunc,
    })
}

async fn read_bounded_stream<R>(pipe: Option<R>, max_bytes: usize) -> (String, bool)
where
    R: tokio::io::AsyncRead + Unpin,
{
    let Some(mut reader) = pipe else {
        return (String::new(), false);
    };
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    let mut truncated = false;
    loop {
        match reader.read(&mut chunk).await {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                if buf.len() < max_bytes {
                    let take = (max_bytes - buf.len()).min(n);
                    buf.extend_from_slice(&chunk[..take]);
                    if take < n {
                        truncated = true;
                    }
                } else {
                    truncated = true;
                }
            }
        }
    }
    (String::from_utf8_lossy(&buf).into_owned(), truncated)
}
