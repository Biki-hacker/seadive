//! Native Win32 Start Menu / Microsoft Store / MSIX app enumeration & activation (`FOLDERID_AppsFolder`).

use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use seadive_core::DesktopError;
use windows::Win32::Foundation::{ERROR_SUCCESS, PROPERTYKEY, RPC_E_CHANGED_MODE};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
    CoUninitialize,
};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CLASSES_ROOT, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_QUERY_VALUE, KEY_READ,
    KEY_SET_VALUE, REG_DWORD, REG_SZ, RRF_RT_ANY, RRF_RT_REG_DWORD, RRF_RT_REG_EXPAND_SZ,
    RRF_RT_REG_SZ, RegCloseKey, RegEnumKeyExW, RegGetValueW, RegOpenKeyExW, RegSetValueExW,
};
use windows::Win32::UI::Shell::{
    AO_NONE, ApplicationActivationManager, BHID_EnumItems, FOLDERID_AppsFolder,
    IApplicationActivationManager, IEnumShellItems, IShellItem, IShellItem2, KF_FLAG_DEFAULT,
    SHGetKnownFolderItem, SHGetKnownFolderPath, SIGDN_DESKTOPABSOLUTEPARSING, SIGDN_NORMALDISPLAY,
    ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{GUID, Interface, PCWSTR, PWSTR, w};

// System.AppUserModel.ID = {9F4C2855-9F79-4B39-A8D0-E1D42DE1D5F3}, pid 5
const PKEY_APPUSERMODEL_ID: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3),
    pid: 5,
};

/// Installed Windows application entry resolved from `FOLDERID_AppsFolder`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartAppEntry {
    pub name: String,
    pub aumid: String,
}

/// Discovered Windows web browser installation and CDP capability metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrowserInstallation {
    pub name: String,
    pub executable: PathBuf,
    pub prog_id: Option<String>,
    pub supports_cdp: bool,
    pub is_default: bool,
}

struct ComInitGuard(bool);

impl ComInitGuard {
    fn enter() -> Result<Self, DesktopError> {
        // SAFETY: Initializes apartment COM on the calling worker thread; tolerates already-initialized MTA/STA.
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        if hr.is_ok() {
            Ok(Self(true))
        } else if hr == RPC_E_CHANGED_MODE {
            Ok(Self(false))
        } else {
            Err(DesktopError::PlatformError {
                operation: "CoInitializeEx",
                detail: hr.message(),
            })
        }
    }
}

impl Drop for ComInitGuard {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: Paired with `CoInitializeEx` when this guard owns initialization.
            unsafe {
                CoUninitialize();
            }
        }
    }
}

unsafe fn take_pwstr(pw: PWSTR) -> String {
    if pw.0.is_null() {
        return String::new();
    }
    // SAFETY: Caller guarantees `pw` is a null-terminated COM-allocated UTF-16 string.
    let s = unsafe { pw.to_string() }.unwrap_or_default();
    // SAFETY: `pw` was allocated by COM Shell APIs (`CoTaskMemAlloc`).
    unsafe {
        CoTaskMemFree(Some(pw.0.cast::<c_void>()));
    }
    s
}

static START_APPS_CACHE: Mutex<Option<(Instant, Arc<[StartAppEntry]>)>> = Mutex::new(None);
static BROWSERS_CACHE: Mutex<Option<(Instant, Arc<[BrowserInstallation]>)>> = Mutex::new(None);
const START_APPS_CACHE_TTL: Duration = Duration::from_secs(60);

/// Returns a zero-copy cached slice of all installed apps in `shell:AppsFolder` (60s TTL).
pub fn list_start_apps_shared() -> Result<Arc<[StartAppEntry]>, DesktopError> {
    if let Ok(guard) = START_APPS_CACHE.lock()
        && let Some((ts, cached)) = guard.as_ref()
        && ts.elapsed() < START_APPS_CACHE_TTL
    {
        return Ok(Arc::clone(cached));
    }
    let fresh: Arc<[StartAppEntry]> = Arc::from(list_start_apps_fresh()?);
    if let Ok(mut guard) = START_APPS_CACHE.lock() {
        *guard = Some((Instant::now(), Arc::clone(&fresh)));
    }
    Ok(fresh)
}

/// Enumerates all installed desktop, MSIX, Store, and PWA apps visible in `shell:AppsFolder`,
/// serving cached entries within a 60s TTL to avoid repeated slow Shell COM enumeration.
pub fn list_start_apps() -> Result<Vec<StartAppEntry>, DesktopError> {
    Ok(list_start_apps_shared()?.to_vec())
}

/// Matches `query` directly against the zero-copy cached `shell:AppsFolder` index.
pub fn match_installed_start_app(query: &str) -> Result<Option<StartAppEntry>, DesktopError> {
    let apps = list_start_apps_shared()?;
    Ok(match_start_app(query, &apps).cloned())
}

/// Pre-warms Start Menu app and installed browser caches in RAM so the first prompt runs without COM/Registry delay.
pub fn warm_shell_caches() {
    let _ = list_start_apps_shared();
    let _ = list_installed_browsers_shared();
}

fn list_start_apps_fresh() -> Result<Vec<StartAppEntry>, DesktopError> {
    let _com = ComInitGuard::enter()?;
    // SAFETY: Standard Win32 Shell COM enumeration of `FOLDERID_AppsFolder`.
    unsafe {
        let root: IShellItem = SHGetKnownFolderItem(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None)
            .map_err(|e| DesktopError::PlatformError {
                operation: "SHGetKnownFolderItem(AppsFolder)",
                detail: e.to_string(),
            })?;
        let enum_items: IEnumShellItems =
            root.BindToHandler(None, &BHID_EnumItems)
                .map_err(|e| DesktopError::PlatformError {
                    operation: "BindToHandler(BHID_EnumItems)",
                    detail: e.to_string(),
                })?;

        let mut apps = Vec::new();
        for _ in 0..2048 {
            let mut slot = [None];
            let mut fetched = 0u32;
            if enum_items.Next(&mut slot, Some(&mut fetched)).is_err() || fetched == 0 {
                break;
            }
            let Some(item) = slot[0].take() else {
                continue;
            };
            let Ok(item2) = item.cast::<IShellItem2>() else {
                continue;
            };
            let name = item
                .GetDisplayName(SIGDN_NORMALDISPLAY)
                .map(|pw| take_pwstr(pw))
                .unwrap_or_default();
            let aumid = item2
                .GetString(&PKEY_APPUSERMODEL_ID)
                .map(|pw| take_pwstr(pw))
                .or_else(|_| {
                    item.GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING)
                        .map(|pw| take_pwstr(pw))
                })
                .unwrap_or_default();
            let name_trim = name.trim();
            let aumid_trim = aumid.trim();
            if !name_trim.is_empty() && !aumid_trim.is_empty() {
                apps.push(StartAppEntry {
                    name: name_trim.to_string(),
                    aumid: aumid_trim.to_string(),
                });
            }
        }
        Ok(apps)
    }
}

fn quote_windows_arg(arg: &str) -> String {
    if arg.is_empty() {
        return "\"\"".to_string();
    }
    if !arg.chars().any(|c| c.is_whitespace() || c == '"') {
        return arg.to_string();
    }
    let mut out = String::with_capacity(arg.len() + 2);
    out.push('"');
    let mut backslashes = 0usize;
    for ch in arg.chars() {
        if ch == '\\' {
            backslashes += 1;
        } else if ch == '"' {
            for _ in 0..(backslashes * 2 + 1) {
                out.push('\\');
            }
            out.push('"');
            backslashes = 0;
        } else {
            for _ in 0..backslashes {
                out.push('\\');
            }
            backslashes = 0;
            out.push(ch);
        }
    }
    for _ in 0..(backslashes * 2) {
        out.push('\\');
    }
    out.push('"');
    out
}

fn parse_braced_guid(s: &str) -> Option<GUID> {
    let b = s.as_bytes();
    if b.len() != 38 || b[0] != b'{' || b[37] != b'}' {
        return None;
    }
    if b[9] != b'-' || b[14] != b'-' || b[19] != b'-' || b[24] != b'-' {
        return None;
    }
    let hex_byte = |hi: u8, lo: u8| -> Option<u8> {
        let digit = |c: u8| match c {
            b'0'..=b'9' => Some(c - b'0'),
            b'a'..=b'f' => Some(c - b'a' + 10),
            b'A'..=b'F' => Some(c - b'A' + 10),
            _ => None,
        };
        Some((digit(hi)? << 4) | digit(lo)?)
    };
    let mut u16_pairs = [0u8; 16];
    let hex_indices: [usize; 32] = [
        1, 2, 3, 4, 5, 6, 7, 8, 10, 11, 12, 13, 15, 16, 17, 18, 20, 21, 22, 23, 25, 26, 27, 28, 29,
        30, 31, 32, 33, 34, 35, 36,
    ];
    for (i, slot) in u16_pairs.iter_mut().enumerate() {
        *slot = hex_byte(b[hex_indices[i * 2]], b[hex_indices[i * 2 + 1]])?;
    }
    Some(GUID::from_values(
        u32::from_be_bytes([u16_pairs[0], u16_pairs[1], u16_pairs[2], u16_pairs[3]]),
        u16::from_be_bytes([u16_pairs[4], u16_pairs[5]]),
        u16::from_be_bytes([u16_pairs[6], u16_pairs[7]]),
        [
            u16_pairs[8],
            u16_pairs[9],
            u16_pairs[10],
            u16_pairs[11],
            u16_pairs[12],
            u16_pairs[13],
            u16_pairs[14],
            u16_pairs[15],
        ],
    ))
}

/// Resolves a Win32 KnownFolder-GUID `shell:AppsFolder` entry (e.g.
/// `{7C5A40EF-A0FB-4BFC-874A-C0F2E0B9FA8E}\Steam\Steam.exe`) into an existing executable path.
/// Returns `None` for UWP/MSIX `PFN!AppId` entries, URLs, or traversal paths.
#[must_use]
pub fn resolve_known_folder_executable(aumid: &str) -> Option<PathBuf> {
    let trimmed = aumid.trim();
    if trimmed.contains('\0') || trimmed.len() <= 39 {
        return None;
    }
    let guid_str = trimmed.get(..38)?;
    let sep = trimmed.as_bytes().get(38).copied()?;
    if sep != b'\\' && sep != b'/' {
        return None;
    }
    let rest = trimmed.get(39..)?;
    if rest.is_empty() || rest.contains(':') {
        return None;
    }
    let rel_path = Path::new(rest);
    if rel_path
        .components()
        .any(|c| !matches!(c, std::path::Component::Normal(_)))
    {
        return None;
    }
    let guid = parse_braced_guid(guid_str)?;
    // SAFETY: Standard Win32 Known Folder lookup; returned PWSTR freed via `take_pwstr`.
    let base_str = unsafe {
        SHGetKnownFolderPath(&guid, KF_FLAG_DEFAULT, None)
            .ok()
            .map(|pw| take_pwstr(pw))
    }?;
    if base_str.is_empty() {
        return None;
    }
    let full = PathBuf::from(base_str).join(rel_path);
    full.is_file().then_some(full)
}

/// Opens a validated Windows shell target (`ms-settings:...` or `shell:<Folder>`) via `ShellExecuteW`
/// directly against the running shell instead of spawning a new `explorer.exe` process.
pub fn shell_open_target(target: &str) -> Result<(), DesktopError> {
    let trimmed = target.trim();
    if trimmed.is_empty() || trimmed.contains('\0') {
        return Err(DesktopError::PlatformError {
            operation: "ShellExecuteW",
            detail: "shell target must not be empty or contain NUL".to_string(),
        });
    }
    let lower = trimmed.to_ascii_lowercase();
    if !lower.starts_with("ms-settings:") && !lower.starts_with("shell:") {
        return Err(DesktopError::PlatformError {
            operation: "ShellExecuteW",
            detail: format!("refusing unsupported shell target `{trimmed}`"),
        });
    }
    let target_w: Vec<u16> = trimmed.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: Standard Win32 `ShellExecuteW` invoking a validated `ms-settings:` or `shell:` target.
    let res = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            PCWSTR(target_w.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    if (res.0 as isize) > 32 {
        Ok(())
    } else {
        Err(DesktopError::PlatformError {
            operation: "ShellExecuteW",
            detail: format!("failed opening `{trimmed}` (code {})", res.0 as isize),
        })
    }
}

/// Resolves a Start Menu `AppUserModelId` that maps directly to a Win32 executable on disk
/// (KnownFolder-GUID entry, direct absolute `.exe` path, or `App Paths` registry entry).
/// Returns `None` for packaged UWP/MSIX `PFN!AppId` entries, URLs, or non-path IDs.
#[must_use]
pub fn resolve_direct_start_app_executable(aumid: &str) -> Option<PathBuf> {
    let trimmed = aumid.trim();
    if trimmed.is_empty() || trimmed.contains('\0') {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") || trimmed.contains('!') {
        return None;
    }
    if let Some(exe) = resolve_known_folder_executable(trimmed) {
        return Some(exe);
    }
    let as_path = Path::new(trimmed);
    if as_path.is_absolute() && as_path.is_file() {
        return Some(as_path.to_path_buf());
    }
    resolve_app_path_registry(trimmed)
}

/// Activates an installed Windows app by its `AppUserModelId` (or direct Win32 path / registry alias)
/// and returns its live process ID (`0` when launched via `ShellExecuteW` fallback).
pub fn activate_start_app(aumid: &str, args: &[String]) -> Result<u32, DesktopError> {
    let trimmed = aumid.trim();
    if trimmed.is_empty() || trimmed.contains('\0') {
        return Err(DesktopError::PlatformError {
            operation: "ActivateApplication",
            detail: "AppUserModelId must not be empty or contain NUL".to_string(),
        });
    }
    if args.iter().any(|a| a.contains('\0')) {
        return Err(DesktopError::PlatformError {
            operation: "ActivateApplication",
            detail: "application arguments must not contain NUL".to_string(),
        });
    }
    // Win32 KnownFolder-GUID entries, direct paths (`D:\Blender\blender-launcher.exe`), and
    // bare App Paths IDs (`Chrome`, `MSEdge`) fail `IApplicationActivationManager::ActivateApplication`
    // with `E_INVALIDARG (0x80070057)`.
    if let Some(exe) = resolve_direct_start_app_executable(trimmed) {
        let child = std::process::Command::new(&exe)
            .args(args)
            .spawn()
            .map_err(|e| DesktopError::PlatformError {
                operation: "Command::spawn(DirectStartApp)",
                detail: format!("failed launching `{}`: {e}", exe.display()),
            })?;
        return Ok(child.id());
    }
    // Desktop shortcut AUMIDs without `!` (e.g. `electron.app.Antigravity`) are not packaged
    // UWP/MSIX `PFN!AppId` targets; open them directly through `shell:AppsFolder\<AUMID>`.
    if !trimmed.contains('!') && args.is_empty() {
        return shell_open_target(&format!("shell:AppsFolder\\{trimmed}")).map(|()| 0);
    }
    let _com = ComInitGuard::enter()?;
    let aumid_w: Vec<u16> = trimmed.encode_utf16().chain(std::iter::once(0)).collect();
    let arg_joined = args
        .iter()
        .map(|arg| quote_windows_arg(arg))
        .collect::<Vec<_>>()
        .join(" ");
    let args_w: Vec<u16> = arg_joined
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let args_pcwstr = if arg_joined.is_empty() {
        w!("")
    } else {
        PCWSTR(args_w.as_ptr())
    };

    // SAFETY: Standard Win32 COM activation of an installed `AppUserModelId`.
    let act_res = unsafe {
        let mgr: IApplicationActivationManager =
            CoCreateInstance(&ApplicationActivationManager, None, CLSCTX_ALL).map_err(|e| {
                DesktopError::PlatformError {
                    operation: "CoCreateInstance(ApplicationActivationManager)",
                    detail: e.to_string(),
                }
            })?;
        mgr.ActivateApplication(PCWSTR(aumid_w.as_ptr()), args_pcwstr, AO_NONE)
    };
    match act_res {
        Ok(pid) => Ok(pid),
        Err(e) if e.code().0 == 0x8007_0057_u32 as i32 && args.is_empty() => {
            shell_open_target(&format!("shell:AppsFolder\\{trimmed}")).map(|()| 0)
        }
        Err(e) => Err(DesktopError::PlatformError {
            operation: "IApplicationActivationManager::ActivateApplication",
            detail: format!("failed activating `{trimmed}`: {e}"),
        }),
    }
}

/// Checks whether a Windows URI protocol scheme (such as `http` or `ms-settings`) is registered.
#[must_use]
pub fn is_uri_scheme_registered(scheme: &str) -> bool {
    let clean = scheme.trim().trim_end_matches(':');
    if clean.is_empty()
        || !clean
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
    {
        return false;
    }
    let wide: Vec<u16> = clean.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: Read-only registry lookup against `HKEY_CLASSES_ROOT\<scheme>` checking `URL Protocol`.
    // SAFETY: Read-only registry lookup against `HKEY_CLASSES_ROOT\<scheme>` checking `URL Protocol`.
    let err = unsafe {
        RegGetValueW(
            HKEY_CLASSES_ROOT,
            PCWSTR(wide.as_ptr()),
            w!("URL Protocol"),
            RRF_RT_ANY,
            None,
            None,
            None,
        )
    };
    err == ERROR_SUCCESS
}

/// Resolves an application executable from Windows `App Paths` registry keys (`HKCU` then `HKLM`).
#[must_use]
pub fn resolve_app_path_registry(query: &str) -> Option<PathBuf> {
    let trimmed = query.trim().trim_matches('"');
    if trimmed.is_empty()
        || trimmed.contains('\0')
        || trimmed.contains('\\')
        || trimmed.contains('/')
        || trimmed.contains(':')
    {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    let exe_name = if lower.ends_with(".exe") {
        trimmed.to_string()
    } else {
        format!("{trimmed}.exe")
    };
    let subkey = format!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\{exe_name}");
    for root in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
        if let Some(raw) = read_reg_sz(root, &subkey, None) {
            let candidate = PathBuf::from(raw.trim().trim_matches('"'));
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

fn compact_alnum(s: &str) -> String {
    s.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

fn expand_app_alias(cleaned: &str) -> Option<&'static str> {
    match cleaned {
        "vscode" | "vs code" | "code" => Some("visual studio code"),
        "wt" | "windows terminal" => Some("terminal"),
        "calc" => Some("calculator"),
        "explorer" | "windows explorer" => Some("file explorer"),
        "mspaint" | "ms paint" => Some("paint"),
        "edge" => Some("microsoft edge"),
        "chrome" => Some("google chrome"),
        "brave" => Some("brave"),
        "firefox" => Some("firefox"),
        _ => None,
    }
}

fn word_tokens(s: &str) -> Vec<&str> {
    s.split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| !t.is_empty())
        .collect()
}

fn initials_string(tokens: &[&str]) -> String {
    tokens
        .iter()
        .filter_map(|t| t.chars().next())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

fn jaro_winkler_core(
    a: &[char],
    b: &[char],
    a_matched: &mut [bool],
    b_matched: &mut [bool],
) -> f64 {
    let len_a = a.len();
    let len_b = b.len();
    let match_dist = (len_a.max(len_b) / 2).saturating_sub(1);
    let mut matches = 0usize;

    for (i, &ac) in a.iter().enumerate() {
        let start = i.saturating_sub(match_dist);
        let end = (i + match_dist + 1).min(len_b);
        for j in start..end {
            if !b_matched[j] && ac == b[j] {
                a_matched[i] = true;
                b_matched[j] = true;
                matches += 1;
                break;
            }
        }
    }
    if matches == 0 {
        return 0.0;
    }

    let mut transpositions = 0usize;
    let mut k = 0usize;
    for i in 0..len_a {
        if !a_matched[i] {
            continue;
        }
        while !b_matched[k] {
            k += 1;
        }
        if a[i] != b[k] {
            transpositions += 1;
        }
        k += 1;
    }

    let m = matches as f64;
    let jaro =
        (m / len_a as f64 + m / len_b as f64 + (m - (transpositions as f64) * 0.5) / m) / 3.0;
    let prefix_len = a
        .iter()
        .zip(b.iter())
        .take(4)
        .take_while(|(ca, cb)| ca == cb)
        .count();
    jaro + (prefix_len as f64) * 0.1 * (1.0 - jaro)
}

/// Pure-Rust Jaro-Winkler similarity (`0.0..=1.0`) for typo-tolerant local app matching.
#[must_use]
pub fn jaro_winkler(a: &str, b: &str) -> f64 {
    const STACK_CAP: usize = 64;
    let mut a_stack = ['\0'; STACK_CAP];
    let mut b_stack = ['\0'; STACK_CAP];
    let mut len_a = 0usize;
    for ch in a.chars() {
        if len_a == STACK_CAP {
            len_a = usize::MAX;
            break;
        }
        a_stack[len_a] = ch;
        len_a += 1;
    }
    let mut len_b = 0usize;
    for ch in b.chars() {
        if len_b == STACK_CAP {
            len_b = usize::MAX;
            break;
        }
        b_stack[len_b] = ch;
        len_b += 1;
    }
    if len_a == 0 && len_b == 0 {
        return 1.0;
    }
    if len_a == 0 || len_b == 0 {
        return 0.0;
    }
    if len_a <= STACK_CAP && len_b <= STACK_CAP {
        let mut a_matched = [false; STACK_CAP];
        let mut b_matched = [false; STACK_CAP];
        return jaro_winkler_core(
            &a_stack[..len_a],
            &b_stack[..len_b],
            &mut a_matched[..len_a],
            &mut b_matched[..len_b],
        );
    }

    let a_chars: Vec<char> = a.chars().collect();
    let b_chars: Vec<char> = b.chars().collect();
    let mut a_matched = vec![false; a_chars.len()];
    let mut b_matched = vec![false; b_chars.len()];
    jaro_winkler_core(&a_chars, &b_chars, &mut a_matched, &mut b_matched)
}

fn clean_app_query(raw: &str) -> String {
    let mut s = raw.trim().to_ascii_lowercase();
    if let Some(rest) = s.strip_prefix("shell:appsfolder\\") {
        s = rest.to_string();
        if let Some((before_bang, _)) = s.split_once('!') {
            s = before_bang.to_string();
        }
        if let Some((before_hash, suffix)) = s.rsplit_once('_')
            && suffix.len() == 13
            && suffix.chars().all(|c| c.is_ascii_alphanumeric())
        {
            s = before_hash.to_string();
        }
    }
    s = s.trim_end_matches(':').to_string();
    if let Some(stem) = s.strip_suffix(".exe") {
        s = stem.to_string();
    }
    if let Some(after_ms) = s.strip_prefix("ms-") {
        s = after_ms.to_string();
    }
    s.replace('.', " ").trim().to_string()
}

struct PreparedAppQuery<'a> {
    raw_trim: &'a str,
    cleaned: &'a str,
    without_vendor: &'a str,
    q_alnum: String,
    q_tokens: Vec<&'a str>,
}

impl<'a> PreparedAppQuery<'a> {
    fn new(raw_query: &'a str, cleaned_query: &'a str) -> Self {
        let raw_trimmed = raw_query.trim();
        let raw_trim = if raw_trimmed
            .get(..17)
            .is_some_and(|p| p.eq_ignore_ascii_case("shell:AppsFolder\\"))
        {
            &raw_trimmed[17..]
        } else {
            raw_trimmed
        };
        let without_vendor = cleaned_query
            .strip_prefix("microsoft ")
            .unwrap_or(cleaned_query)
            .trim();
        Self {
            raw_trim,
            cleaned: cleaned_query,
            without_vendor,
            q_alnum: compact_alnum(without_vendor),
            q_tokens: word_tokens(without_vendor),
        }
    }
}

fn score_entry_with_query(q: &PreparedAppQuery<'_>, entry: &StartAppEntry) -> Option<u32> {
    if q.raw_trim.eq_ignore_ascii_case(&entry.aumid) {
        return Some(100);
    }
    let name_lower = entry.name.to_ascii_lowercase();
    let stripped_ms_name = name_lower
        .strip_prefix("microsoft ")
        .unwrap_or(name_lower.as_str());

    if name_lower == q.cleaned
        || name_lower == q.without_vendor
        || stripped_ms_name == q.without_vendor
    {
        return Some(90);
    }

    let full_alnum = compact_alnum(&entry.name);
    let n_alnum = if name_lower.starts_with("microsoft ") {
        compact_alnum(stripped_ms_name)
    } else {
        full_alnum.clone()
    };
    if q.q_alnum.len() >= 2 && (q.q_alnum == full_alnum || q.q_alnum == n_alnum) {
        return Some(80);
    }

    let n_tokens = word_tokens(&name_lower);
    let stripped_tokens = if name_lower.starts_with("microsoft ") {
        word_tokens(stripped_ms_name)
    } else {
        n_tokens.clone()
    };
    if !q.q_tokens.is_empty() && q.q_tokens.iter().all(|qt| n_tokens.contains(qt)) {
        return Some(65);
    }
    if !q.q_tokens.is_empty()
        && q.q_tokens
            .iter()
            .all(|qt| qt.len() >= 3 && n_tokens.iter().any(|nt| nt.starts_with(qt)))
    {
        return Some(55);
    }

    if q.q_alnum.len() >= 3
        && (initials_string(&n_tokens) == q.q_alnum
            || initials_string(&stripped_tokens) == q.q_alnum)
    {
        return Some(48);
    }

    if q.q_alnum.len() >= 3 && n_alnum.contains(&q.q_alnum) {
        return Some(40);
    }

    if q.q_alnum.len() >= 4 {
        let mut best_sim = jaro_winkler(&q.q_alnum, &n_alnum);
        for tok in &stripped_tokens {
            if tok.len() >= 4 {
                best_sim = best_sim.max(jaro_winkler(&q.q_alnum, tok));
            }
        }
        if best_sim >= 0.84 {
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let bonus = ((best_sim - 0.84) * 80.0).round() as u32;
            return Some(25 + bonus.min(13));
        }
    }
    None
}

fn score_entry(
    direct_q: &PreparedAppQuery<'_>,
    alias_q: Option<&PreparedAppQuery<'_>>,
    entry: &StartAppEntry,
) -> Option<u32> {
    let raw = match (
        score_entry_with_query(direct_q, entry),
        alias_q.and_then(|aq| score_entry_with_query(aq, entry).map(|s| s.saturating_sub(2))),
    ) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (None, None) => None,
    }?;
    // Prefer real installed executables/UWP packages over web URL shortcuts in `AppsFolder`.
    let aumid_l = entry.aumid.to_ascii_lowercase();
    if aumid_l.starts_with("http://") || aumid_l.starts_with("https://") {
        Some(raw.saturating_sub(25))
    } else {
        Some(raw)
    }
}

/// Finds the best matching installed Start Menu / Store app by display name or `AppUserModelId`.
#[must_use]
pub fn match_start_app<'a>(query: &str, apps: &'a [StartAppEntry]) -> Option<&'a StartAppEntry> {
    let cleaned = clean_app_query(query);
    if cleaned.is_empty() {
        return None;
    }
    let direct_q = PreparedAppQuery::new(query, &cleaned);
    let alias_q = expand_app_alias(&cleaned).map(|a| PreparedAppQuery::new(a, a));
    apps.iter()
        .filter_map(|entry| {
            score_entry(&direct_q, alias_q.as_ref(), entry)
                .map(|score| (score, entry.name.len(), entry))
        })
        .max_by(|(sa, la, _), (sb, lb, _)| sa.cmp(sb).then_with(|| lb.cmp(la)))
        .map(|(_, _, entry)| entry)
}

/// Suggests up to `limit` close installed Start Menu application names for error reporting.
#[must_use]
pub fn suggest_start_apps(query: &str, apps: &[StartAppEntry], limit: usize) -> Vec<String> {
    let cleaned = clean_app_query(query);
    let direct_q = PreparedAppQuery::new(query, &cleaned);
    let alias_q = expand_app_alias(&cleaned).map(|a| PreparedAppQuery::new(a, a));
    let prefix: String = direct_q.q_alnum.chars().take(4).collect();
    let has_prefix = direct_q.q_alnum.chars().take(3).count() >= 3;
    let mut ranked: Vec<(u32, usize, &str)> = apps
        .iter()
        .filter_map(|entry| {
            let score = score_entry(&direct_q, alias_q.as_ref(), entry).or_else(|| {
                if has_prefix {
                    compact_alnum(&entry.name).contains(&prefix).then_some(20)
                } else {
                    None
                }
            })?;
            Some((score, entry.name.len(), entry.name.as_str()))
        })
        .collect();
    ranked.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    let mut out = Vec::new();
    for (_, _, name) in ranked {
        if !out.iter().any(|x: &String| x.eq_ignore_ascii_case(name)) {
            out.push(name.to_string());
            if out.len() >= limit {
                break;
            }
        }
    }
    out
}

/// Extracts an executable path from a Windows shell `open\command` registry string.
#[must_use]
pub fn extract_executable_from_command(command: &str) -> Option<String> {
    let trimmed = command.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(rest) = trimmed.strip_prefix('"') {
        let end = rest.find('"')?;
        let exe = rest[..end].trim();
        return (!exe.is_empty()).then(|| exe.to_string());
    }
    let lower = trimmed.to_ascii_lowercase();
    let mut search_from = 0usize;
    while let Some(rel_pos) = lower[search_from..].find(".exe") {
        let end = search_from + rel_pos + 4;
        if end == trimmed.len()
            || trimmed[end..]
                .chars()
                .next()
                .is_some_and(char::is_whitespace)
        {
            let exe = trimmed[..end].trim();
            return (!exe.is_empty()).then(|| exe.to_string());
        }
        search_from = end;
    }
    let first = trimmed.split_whitespace().next()?.trim();
    (!first.is_empty()).then(|| first.to_string())
}

struct RegKeyGuard(HKEY);

impl Drop for RegKeyGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            // SAFETY: `self.0` was opened via `RegOpenKeyExW`.
            unsafe {
                let _ = RegCloseKey(self.0);
            }
        }
    }
}

fn encode_wide_nul(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

fn normalize_windows_dir(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let stripped = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
    stripped
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_lowercase()
}

fn set_reg_sz(key: HKEY, name: &str, value: &str) -> Result<(), String> {
    let name_w = encode_wide_nul(name);
    let bytes: Vec<u8> = encode_wide_nul(value)
        .into_iter()
        .flat_map(u16::to_le_bytes)
        .collect();
    // SAFETY: `key` is an open handle with `KEY_SET_VALUE`, and `bytes` is NUL-terminated UTF-16LE.
    let err = unsafe { RegSetValueExW(key, PCWSTR(name_w.as_ptr()), None, REG_SZ, Some(&bytes)) };
    if err != ERROR_SUCCESS {
        return Err(format!(
            "failed setting registry string `{name}`: Win32 error {}",
            err.0
        ));
    }
    Ok(())
}

fn set_reg_dword(key: HKEY, name: &str, value: u32) -> Result<(), String> {
    let name_w = encode_wide_nul(name);
    let bytes = value.to_le_bytes();
    // SAFETY: `key` is an open handle with `KEY_SET_VALUE`, and `bytes` is a 4-byte little-endian DWORD.
    let err =
        unsafe { RegSetValueExW(key, PCWSTR(name_w.as_ptr()), None, REG_DWORD, Some(&bytes)) };
    if err != ERROR_SUCCESS {
        return Err(format!(
            "failed setting registry DWORD `{name}`: Win32 error {}",
            err.0
        ));
    }
    Ok(())
}

fn read_reg_dword(root: HKEY, subkey: &str, value_name: &str) -> Option<u32> {
    let subkey_w = encode_wide_nul(subkey);
    let name_w = encode_wide_nul(value_name);
    let mut val: u32 = 0;
    let mut byte_len = std::mem::size_of::<u32>() as u32;
    // SAFETY: Read-only DWORD query into stack `val`.
    let err = unsafe {
        RegGetValueW(
            root,
            PCWSTR(subkey_w.as_ptr()),
            PCWSTR(name_w.as_ptr()),
            RRF_RT_REG_DWORD,
            None,
            Some((&mut val as *mut u32).cast::<c_void>()),
            Some(&mut byte_len),
        )
    };
    (err == ERROR_SUCCESS).then_some(val)
}

fn sync_uninstall_key_version(
    root: HKEY,
    subkey: &str,
    app_name: &str,
    install_dir: &Path,
    version: &str,
    major: u32,
    minor: u32,
) -> Result<bool, String> {
    let target = normalize_windows_dir(install_dir);
    if target.is_empty() {
        return Ok(false);
    }
    let matches_install = ["InstallLocation", "Inno Setup: App Path"]
        .into_iter()
        .filter_map(|value| read_reg_sz(root, subkey, Some(value)))
        .any(|recorded| normalize_windows_dir(Path::new(&recorded)) == target);
    if !matches_install {
        return Ok(false);
    }

    let clean_version = version.trim().trim_start_matches(['v', 'V']);
    let expected_name = format!("{app_name} {clean_version}");
    let already_synced = read_reg_sz(root, subkey, Some("DisplayName")).as_deref()
        == Some(expected_name.as_str())
        && read_reg_sz(root, subkey, Some("DisplayVersion")).as_deref() == Some(clean_version)
        && read_reg_dword(root, subkey, "MajorVersion") == Some(major)
        && read_reg_dword(root, subkey, "MinorVersion") == Some(minor)
        && read_reg_dword(root, subkey, "VersionMajor") == Some(major)
        && read_reg_dword(root, subkey, "VersionMinor") == Some(minor);
    if already_synced {
        return Ok(false);
    }

    let subkey_w = encode_wide_nul(subkey);
    let mut key = HKEY::default();
    // SAFETY: Opening existing uninstall key for query/set; wrapped immediately in `RegKeyGuard`.
    let open_err = unsafe {
        RegOpenKeyExW(
            root,
            PCWSTR(subkey_w.as_ptr()),
            None,
            KEY_QUERY_VALUE | KEY_SET_VALUE,
            &mut key,
        )
    };
    if open_err != ERROR_SUCCESS || key.is_invalid() {
        return Err(format!(
            "failed opening `{subkey}` for write: Win32 error {}",
            open_err.0
        ));
    }
    let _guard = RegKeyGuard(key);

    set_reg_sz(key, "DisplayName", &expected_name)?;
    set_reg_sz(key, "DisplayVersion", clean_version)?;
    set_reg_dword(key, "MajorVersion", major)?;
    set_reg_dword(key, "MinorVersion", minor)?;
    set_reg_dword(key, "VersionMajor", major)?;
    set_reg_dword(key, "VersionMinor", minor)?;
    Ok(true)
}

/// Updates the Inno Setup Uninstall registry entry (`HKCU`, then `HKLM`) when its recorded
/// install directory matches `install_dir`, so Control Panel and Settings reflect in-app updates.
///
/// Returns `Ok(true)` if a matching entry was updated, `Ok(false)` if no matching entry exists
/// (for example, a portable copy).
pub fn sync_installed_app_version(
    app_id: &str,
    app_name: &str,
    install_dir: &Path,
    version: &str,
    major: u32,
    minor: u32,
) -> Result<bool, String> {
    let subkey = format!(r"Software\Microsoft\Windows\CurrentVersion\Uninstall\{app_id}_is1");
    for root in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
        if sync_uninstall_key_version(root, &subkey, app_name, install_dir, version, major, minor)?
        {
            return Ok(true);
        }
    }
    Ok(false)
}

fn read_reg_sz(root: HKEY, subkey: &str, value_name: Option<&str>) -> Option<String> {
    let subkey_w: Vec<u16> = subkey.encode_utf16().chain(std::iter::once(0)).collect();
    let val_w: Option<Vec<u16>> =
        value_name.map(|v| v.encode_utf16().chain(std::iter::once(0)).collect());
    let val_ptr = val_w
        .as_ref()
        .map_or_else(PCWSTR::null, |v| PCWSTR(v.as_ptr()));
    let flags = RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ;
    let mut byte_len: u32 = 0;
    // SAFETY: Read-only registry size query into stack `byte_len`.
    let status = unsafe {
        RegGetValueW(
            root,
            PCWSTR(subkey_w.as_ptr()),
            val_ptr,
            flags,
            None,
            None,
            Some(&mut byte_len),
        )
    };
    if status != ERROR_SUCCESS || !(2..=32_768).contains(&byte_len) {
        return None;
    }
    let u16_len = (byte_len as usize).div_ceil(2);
    let mut buf = vec![0u16; u16_len];
    let mut actual_bytes = (buf.len() * 2) as u32;
    // SAFETY: `buf` is sized to `actual_bytes` bytes for UTF-16 registry string read.
    let status2 = unsafe {
        RegGetValueW(
            root,
            PCWSTR(subkey_w.as_ptr()),
            val_ptr,
            flags,
            None,
            Some(buf.as_mut_ptr().cast::<c_void>()),
            Some(&mut actual_bytes),
        )
    };
    if status2 != ERROR_SUCCESS {
        return None;
    }
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    let s = String::from_utf16_lossy(&buf[..end]).trim().to_string();
    (!s.is_empty()).then_some(s)
}

fn enum_reg_subkeys(root: HKEY, subkey: &str) -> Vec<String> {
    let subkey_w: Vec<u16> = subkey.encode_utf16().chain(std::iter::once(0)).collect();
    let mut key = HKEY::default();
    // SAFETY: Read-only `RegOpenKeyExW` into `key` wrapped immediately in `RegKeyGuard`.
    let open_err =
        unsafe { RegOpenKeyExW(root, PCWSTR(subkey_w.as_ptr()), None, KEY_READ, &mut key) };
    if open_err != ERROR_SUCCESS || key.is_invalid() {
        return Vec::new();
    }
    let _guard = RegKeyGuard(key);
    let mut names = Vec::new();
    let mut name_buf = [0u16; 256];
    for idx in 0..128u32 {
        let mut cch = name_buf.len() as u32;
        // SAFETY: `name_buf` is valid writable storage of `cch` UTF-16 code units.
        let err = unsafe {
            RegEnumKeyExW(
                key,
                idx,
                Some(PWSTR(name_buf.as_mut_ptr())),
                &mut cch,
                None,
                None,
                None,
                None,
            )
        };
        if err == windows::Win32::Foundation::ERROR_MORE_DATA {
            continue;
        }
        if err != ERROR_SUCCESS {
            break;
        }
        let len = (cch as usize).min(name_buf.len());
        let name = String::from_utf16_lossy(&name_buf[..len])
            .trim()
            .to_string();
        if !name.is_empty() {
            names.push(name);
        }
    }
    names
}

fn is_chromium_cdp_executable(exe: &Path) -> bool {
    let stem = exe
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    matches!(
        stem.as_str(),
        "chrome" | "msedge" | "brave" | "chromium" | "opera" | "vivaldi" | "arc" | "thorium"
    )
}

fn friendly_browser_name_from_exe(exe: &Path) -> String {
    let stem = exe
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Browser")
        .to_ascii_lowercase();
    match stem.as_str() {
        "chrome" => "Google Chrome".to_string(),
        "msedge" => "Microsoft Edge".to_string(),
        "brave" => "Brave".to_string(),
        "firefox" => "Mozilla Firefox".to_string(),
        "opera" => "Opera".to_string(),
        "vivaldi" => "Vivaldi".to_string(),
        "arc" => "Arc".to_string(),
        "zen" => "Zen Browser".to_string(),
        other => other.to_string(),
    }
}

fn browser_from_command(
    name_hint: Option<String>,
    prog_id: Option<String>,
    command: &str,
    is_default: bool,
) -> Option<BrowserInstallation> {
    let exe_str = extract_executable_from_command(command)?;
    let exe = PathBuf::from(exe_str);
    if !exe.is_file() {
        return None;
    }
    let name = name_hint
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| friendly_browser_name_from_exe(&exe));
    let supports_cdp = is_chromium_cdp_executable(&exe);
    Some(BrowserInstallation {
        name,
        executable: exe,
        prog_id,
        supports_cdp,
        is_default,
    })
}

/// Detects the user's primary (default) Windows HTTPS/HTTP browser from the Registry.
#[must_use]
pub fn detect_default_browser() -> Option<BrowserInstallation> {
    let prog_id = read_reg_sz(
        HKEY_CURRENT_USER,
        r"Software\Microsoft\Windows\Shell\Associations\UrlAssociations\https\UserChoice",
        Some("ProgId"),
    )
    .or_else(|| {
        read_reg_sz(
            HKEY_CURRENT_USER,
            r"Software\Microsoft\Windows\Shell\Associations\UrlAssociations\http\UserChoice",
            Some("ProgId"),
        )
    })?;

    let cmd = read_reg_sz(
        HKEY_CLASSES_ROOT,
        &format!(r"{prog_id}\shell\open\command"),
        None,
    )?;
    let friendly = read_reg_sz(HKEY_CLASSES_ROOT, &prog_id, Some("ApplicationName"))
        .or_else(|| {
            read_reg_sz(
                HKEY_CLASSES_ROOT,
                &format!(r"{prog_id}\Application"),
                Some("ApplicationName"),
            )
        })
        .or_else(|| read_reg_sz(HKEY_CLASSES_ROOT, &prog_id, None));
    browser_from_command(friendly, Some(prog_id), &cmd, true)
}

/// Returns a zero-copy cached slice of installed browsers (60s TTL).
#[must_use]
pub fn list_installed_browsers_shared() -> Arc<[BrowserInstallation]> {
    if let Ok(guard) = BROWSERS_CACHE.lock()
        && let Some((ts, cached)) = guard.as_ref()
        && ts.elapsed() < START_APPS_CACHE_TTL
    {
        return Arc::clone(cached);
    }
    let out: Arc<[BrowserInstallation]> = Arc::from(enumerate_installed_browsers_uncached());
    if let Ok(mut guard) = BROWSERS_CACHE.lock() {
        *guard = Some((Instant::now(), Arc::clone(&out)));
    }
    out
}

/// Enumerates installed Windows web browsers from Registry `StartMenuInternet` and known locations,
/// serving cached entries within a 60s TTL to avoid repeating Registry & filesystem scans per turn.
#[must_use]
pub fn list_installed_browsers() -> Vec<BrowserInstallation> {
    list_installed_browsers_shared().to_vec()
}

fn enumerate_installed_browsers_uncached() -> Vec<BrowserInstallation> {
    let mut out: Vec<BrowserInstallation> = Vec::new();
    let push_unique = |list: &mut Vec<BrowserInstallation>, entry: BrowserInstallation| {
        let key = entry.executable.to_string_lossy().to_ascii_lowercase();
        if let Some(existing) = list
            .iter_mut()
            .find(|b| b.executable.to_string_lossy().to_ascii_lowercase() == key)
        {
            if entry.is_default {
                existing.is_default = true;
            }
            if existing.prog_id.is_none() {
                existing.prog_id = entry.prog_id;
            }
            return;
        }
        list.push(entry);
    };

    if let Some(primary) = detect_default_browser() {
        push_unique(&mut out, primary);
    }

    for root in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
        let base = r"SOFTWARE\Clients\StartMenuInternet";
        for subkey in enum_reg_subkeys(root, base) {
            let cmd = read_reg_sz(root, &format!(r"{base}\{subkey}\shell\open\command"), None);
            let Some(cmd) = cmd else {
                continue;
            };
            let display = read_reg_sz(root, &format!(r"{base}\{subkey}"), None).or_else(|| {
                read_reg_sz(
                    root,
                    &format!(r"{base}\{subkey}\Capabilities"),
                    Some("ApplicationName"),
                )
            });
            if let Some(entry) = browser_from_command(display, Some(subkey), &cmd, false) {
                push_unique(&mut out, entry);
            }
        }
    }

    let local_app = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    let mut fallbacks: Vec<(&str, PathBuf)> = vec![
        (
            "Google Chrome",
            PathBuf::from(r"C:\Program Files\Google\Chrome\Application\chrome.exe"),
        ),
        (
            "Google Chrome",
            PathBuf::from(r"C:\Program Files (x86)\Google\Chrome\Application\chrome.exe"),
        ),
        (
            "Microsoft Edge",
            PathBuf::from(r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe"),
        ),
        (
            "Microsoft Edge",
            PathBuf::from(r"C:\Program Files\Microsoft\Edge\Application\msedge.exe"),
        ),
        (
            "Brave",
            PathBuf::from(r"C:\Program Files\BraveSoftware\Brave-Browser\Application\brave.exe"),
        ),
        (
            "Mozilla Firefox",
            PathBuf::from(r"C:\Program Files\Mozilla Firefox\firefox.exe"),
        ),
        (
            "Vivaldi",
            PathBuf::from(r"C:\Program Files\Vivaldi\Application\vivaldi.exe"),
        ),
    ];
    if let Some(la) = local_app {
        fallbacks.push((
            "Google Chrome",
            la.join(r"Google\Chrome\Application\chrome.exe"),
        ));
        fallbacks.push((
            "Brave",
            la.join(r"BraveSoftware\Brave-Browser\Application\brave.exe"),
        ));
        fallbacks.push(("Vivaldi", la.join(r"Vivaldi\Application\vivaldi.exe")));
        fallbacks.push(("Opera", la.join(r"Programs\Opera\opera.exe")));
    }
    for (name, path) in fallbacks {
        if path.is_file() {
            let supports_cdp = is_chromium_cdp_executable(&path);
            push_unique(
                &mut out,
                BrowserInstallation {
                    name: name.to_string(),
                    executable: path,
                    prog_id: None,
                    supports_cdp,
                    is_default: false,
                },
            );
        }
    }

    out
}

/// Resolves either a specific named browser (`hint`) or the user's primary Windows browser.
#[must_use]
pub fn resolve_browser_executable(hint: Option<&str>) -> Option<BrowserInstallation> {
    let browsers = list_installed_browsers_shared();
    if browsers.is_empty() {
        return None;
    }
    let clean = hint.map(str::trim).unwrap_or("");
    let lower = clean.to_ascii_lowercase();
    let generic = lower.is_empty()
        || matches!(
            lower.as_str(),
            "browser" | "web browser" | "default browser" | "primary browser"
        );
    if generic {
        return browsers
            .iter()
            .find(|b| b.is_default)
            .cloned()
            .or_else(|| browsers.first().cloned());
    }

    let cleaned_q = clean_app_query(clean);
    let q_alnum = compact_alnum(&cleaned_q);
    browsers
        .iter()
        .filter_map(|b| {
            let stem = b
                .executable
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            let name_l = b.name.to_ascii_lowercase();
            let score = if stem == cleaned_q || name_l == cleaned_q {
                Some(100u32)
            } else if (stem == "msedge" && (cleaned_q == "edge" || cleaned_q == "microsoft edge"))
                || (stem == "chrome" && (cleaned_q == "chrome" || cleaned_q == "google chrome"))
            {
                Some(95)
            } else if !q_alnum.is_empty()
                && (compact_alnum(&name_l).contains(&q_alnum) || stem.contains(&q_alnum))
            {
                Some(80)
            } else if q_alnum.len() >= 4 && jaro_winkler(&q_alnum, &compact_alnum(&name_l)) >= 0.85
            {
                Some(60)
            } else {
                None
            };
            score.map(|s| (s, b.is_default, b))
        })
        .max_by(|(sa, da, _), (sb, db, _)| sa.cmp(sb).then_with(|| da.cmp(db)))
        .map(|(_, _, b)| b.clone())
}

#[cfg(test)]
mod tests {
    use super::{parse_braced_guid, quote_windows_arg, resolve_known_folder_executable};

    #[test]
    fn parses_known_folder_guids_and_rejects_traversal() {
        let Some(guid) = parse_braced_guid("{7C5A40EF-A0FB-4BFC-874A-C0F2E0B9FA8E}") else {
            panic!("valid FOLDERID_ProgramFilesX86 GUID failed to parse");
        };
        assert_eq!(guid.data1, 0x7C5A40EF);
        assert_eq!(guid.data2, 0xA0FB);
        assert_eq!(guid.data3, 0x4BFC);
        assert!(parse_braced_guid("not-a-guid").is_none());
        assert!(resolve_known_folder_executable("Microsoft.Paint_8wekyb3d8bbwe!App").is_none());
        assert!(
            resolve_known_folder_executable(
                r"{7C5A40EF-A0FB-4BFC-874A-C0F2E0B9FA8E}\..\Windows\System32\cmd.exe"
            )
            .is_none()
        );
        // FOLDERID_SystemX86 or FOLDERID_System always contains cmd.exe on Windows.
        let sys_cmd =
            resolve_known_folder_executable(r"{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\cmd.exe");
        assert!(sys_cmd.is_some_and(|p| p.is_file()));
    }

    #[test]
    fn resolves_direct_exe_and_rejects_uwp_and_invalid_aumids() {
        if let Ok(exe) = std::env::current_exe() {
            let resolved = super::resolve_direct_start_app_executable(&exe.to_string_lossy());
            assert_eq!(resolved.as_deref(), Some(exe.as_path()));
        }
        assert!(
            super::resolve_direct_start_app_executable("Microsoft.Paint_8wekyb3d8bbwe!App")
                .is_none()
        );
        assert!(super::resolve_direct_start_app_executable("electron.app.Antigravity").is_none());
        assert!(
            super::resolve_direct_start_app_executable("https://support.steampowered.com/")
                .is_none()
        );
        assert!(
            super::resolve_direct_start_app_executable(r"C:\nonexistent\missing.exe").is_none()
        );
    }

    #[test]
    fn resolves_app_paths_safely_and_rejects_paths_or_missing_names() {
        assert!(super::resolve_app_path_registry("").is_none());
        assert!(super::resolve_app_path_registry(r"C:\Windows\notepad.exe").is_none());
        assert!(super::resolve_app_path_registry("zzz_missing_seadive_app_xyz").is_none());
    }

    #[test]
    fn quotes_activation_arguments_with_spaces_quotes_and_trailing_slashes() {
        assert_eq!(quote_windows_arg("plain"), "plain");
        assert_eq!(quote_windows_arg(""), "\"\"");
        assert_eq!(
            quote_windows_arg(r"C:\Users\John Doe\Seadive\chrome-profile"),
            r#""C:\Users\John Doe\Seadive\chrome-profile""#
        );
        assert_eq!(quote_windows_arg("say \"hi\""), r#""say \"hi\"""#);
        assert_eq!(
            quote_windows_arg(r"C:\trailing dir\"),
            r#""C:\trailing dir\\""#
        );
    }

    #[test]
    fn normalizes_windows_dirs_for_uninstall_matching() {
        use std::path::Path;
        assert_eq!(
            super::normalize_windows_dir(Path::new(r"\\?\C:/Users/Test/Seadive\")),
            r"c:\users\test\seadive"
        );
        assert_eq!(
            super::normalize_windows_dir(Path::new(r"C:\Users\Test\Seadive")),
            r"c:\users\test\seadive"
        );
    }

    #[test]
    fn syncs_uninstall_registry_version_only_when_install_dir_matches() {
        use super::{
            RegKeyGuard, encode_wide_nul, read_reg_dword, read_reg_sz, set_reg_dword, set_reg_sz,
            sync_uninstall_key_version,
        };
        use std::path::Path;
        use windows::Win32::Foundation::ERROR_SUCCESS;
        use windows::Win32::System::Registry::{
            HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_OPEN_CREATE_OPTIONS,
            RegCreateKeyExW, RegDeleteKeyW,
        };
        use windows::core::PCWSTR;

        struct TempKeyGuard(String);
        impl Drop for TempKeyGuard {
            fn drop(&mut self) {
                let subkey_w = encode_wide_nul(&self.0);
                // SAFETY: Deletes the test-only subkey created below under `HKCU\Software`.
                unsafe {
                    let _ = RegDeleteKeyW(HKEY_CURRENT_USER, PCWSTR(subkey_w.as_ptr()));
                }
            }
        }

        let subkey = format!(r"Software\SeadiveTestUninstallSync_{}", std::process::id());
        let _cleanup = TempKeyGuard(subkey.clone());

        let subkey_w = encode_wide_nul(&subkey);
        let mut key = HKEY::default();
        // SAFETY: Creates a disposable test subkey under `HKCU\Software`.
        let err = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(subkey_w.as_ptr()),
                None,
                PCWSTR::null(),
                REG_OPEN_CREATE_OPTIONS(0),
                KEY_QUERY_VALUE | KEY_SET_VALUE,
                None,
                &mut key,
                None,
            )
        };
        assert_eq!(err, ERROR_SUCCESS);
        {
            let _guard = RegKeyGuard(key);
            assert!(
                set_reg_sz(
                    key,
                    "InstallLocation",
                    r"C:\Users\Test\AppData\Local\Programs\Seadive\"
                )
                .is_ok()
            );
            assert!(set_reg_sz(key, "DisplayName", "Seadive 0.1.3").is_ok());
            assert!(set_reg_sz(key, "DisplayVersion", "0.1.3").is_ok());
            assert!(set_reg_dword(key, "MajorVersion", 0).is_ok());
            assert!(set_reg_dword(key, "MinorVersion", 1).is_ok());
            assert!(set_reg_dword(key, "VersionMajor", 0).is_ok());
            assert!(set_reg_dword(key, "VersionMinor", 1).is_ok());
        }

        // Portable copy from another folder must not touch the installed entry.
        let skipped = sync_uninstall_key_version(
            HKEY_CURRENT_USER,
            &subkey,
            "Seadive",
            Path::new(r"D:\Portable\Seadive"),
            "0.2.0",
            0,
            2,
        );
        assert_eq!(skipped, Ok(false));
        assert_eq!(
            read_reg_sz(HKEY_CURRENT_USER, &subkey, Some("DisplayVersion")).as_deref(),
            Some("0.1.3")
        );

        // Matching folder (with verbatim prefix & different case) updates all version fields.
        let updated = sync_uninstall_key_version(
            HKEY_CURRENT_USER,
            &subkey,
            "Seadive",
            Path::new(r"\\?\c:\users\test\appdata\local\programs\seadive"),
            "v0.2.5",
            0,
            2,
        );
        assert_eq!(updated, Ok(true));
        assert_eq!(
            read_reg_sz(HKEY_CURRENT_USER, &subkey, Some("DisplayName")).as_deref(),
            Some("Seadive 0.2.5")
        );
        assert_eq!(
            read_reg_sz(HKEY_CURRENT_USER, &subkey, Some("DisplayVersion")).as_deref(),
            Some("0.2.5")
        );
        for dword_name in ["MajorVersion", "VersionMajor"] {
            assert_eq!(
                read_reg_dword(HKEY_CURRENT_USER, &subkey, dword_name),
                Some(0)
            );
        }
        for dword_name in ["MinorVersion", "VersionMinor"] {
            assert_eq!(
                read_reg_dword(HKEY_CURRENT_USER, &subkey, dword_name),
                Some(2)
            );
        }

        // Calling sync again once all fields match is a read-only no-op.
        assert_eq!(
            sync_uninstall_key_version(
                HKEY_CURRENT_USER,
                &subkey,
                "Seadive",
                Path::new(r"C:\Users\Test\AppData\Local\Programs\Seadive"),
                "0.2.5",
                0,
                2,
            ),
            Ok(false)
        );
    }
}
