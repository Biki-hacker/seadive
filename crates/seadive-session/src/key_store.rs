use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use seadive_core::default_config_path;
use seadive_windows::{protect_bytes, unprotect_bytes};
use serde::{Deserialize, Serialize};

const KEY_STORE_FILENAME: &str = "keys.dpapi";
const KEY_STORE_VERSION: u32 = 1;

static KEY_STORE_LOCK: Mutex<()> = Mutex::new(());

/// Typed errors returned by the encrypted multi-key store.
#[derive(Debug)]
pub enum KeyStoreError {
    LastEnabledKey,
    EmptyKey,
    EmptyName,
    NotFound(u64),
    MissingPath,
    Io(String),
}

impl fmt::Display for KeyStoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::LastEnabledKey => {
                f.write_str("at least one API key must remain enabled for this provider")
            }
            Self::EmptyKey => f.write_str("API key must not be empty"),
            Self::EmptyName => f.write_str("API key name must not be empty"),
            Self::NotFound(id) => write!(f, "API key #{id} not found for this provider"),
            Self::MissingPath => f.write_str("encrypted key store path could not be determined"),
            Self::Io(msg) => write!(f, "key store error: {msg}"),
        }
    }
}

impl std::error::Error for KeyStoreError {}

/// Redacted metadata for a saved provider API key (safe for UI, CLI, and JSON output).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderKeyMeta {
    pub id: u64,
    pub name: String,
    pub enabled: bool,
    pub masked: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct StoredKeyEntry {
    id: u64,
    name: String,
    key: String,
    enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct KeyStoreFile {
    version: u32,
    next_id: u64,
    #[serde(default)]
    providers: BTreeMap<String, Vec<StoredKeyEntry>>,
}

impl Default for KeyStoreFile {
    fn default() -> Self {
        Self {
            version: KEY_STORE_VERSION,
            next_id: 1,
            providers: BTreeMap::new(),
        }
    }
}

/// Derives the shared `keys.dpapi` path sitting beside `config.toml`.
#[must_use]
pub fn resolve_keys_path(config_path: Option<&Path>) -> Option<PathBuf> {
    let cfg_buf;
    let cfg = match config_path {
        Some(p) => p,
        None => {
            cfg_buf = default_config_path()?;
            cfg_buf.as_path()
        }
    };
    let dir = match cfg.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    Some(dir.join(KEY_STORE_FILENAME))
}

pub(crate) fn bucket_key(credential_target: &str) -> String {
    credential_target.trim().to_ascii_lowercase()
}

/// Masks an API key so only a short prefix/suffix hint is ever shown in UI or CLI.
#[must_use]
pub fn mask_api_key(secret: &str) -> String {
    let trimmed = secret.trim();
    let chars: Vec<char> = trimmed.chars().collect();
    if chars.len() <= 8 {
        return "••••".to_string();
    }
    let prefix: String = chars.iter().take(4).collect();
    let suffix: String = chars.iter().rev().take(4).rev().collect();
    format!("{prefix}…{suffix}")
}

fn load_store(path: &Path) -> Result<KeyStoreFile, KeyStoreError> {
    if !path.exists() {
        return Ok(KeyStoreFile::default());
    }
    let encrypted = fs::read(path).map_err(|e| KeyStoreError::Io(format!("read failed: {e}")))?;
    if encrypted.is_empty() {
        return Ok(KeyStoreFile::default());
    }
    let plaintext = unprotect_bytes(&encrypted)
        .map_err(|e| KeyStoreError::Io(format!("DPAPI decrypt failed: {e}")))?;
    serde_json::from_slice(&plaintext)
        .map_err(|e| KeyStoreError::Io(format!("invalid key store payload: {e}")))
}

fn save_store(path: &Path, store: &KeyStoreFile) -> Result<(), KeyStoreError> {
    let parent = path.parent().ok_or(KeyStoreError::MissingPath)?;
    fs::create_dir_all(parent)
        .map_err(|e| KeyStoreError::Io(format!("create directory failed: {e}")))?;
    let json = serde_json::to_vec(store)
        .map_err(|e| KeyStoreError::Io(format!("serialize failed: {e}")))?;
    let encrypted = protect_bytes(&json)
        .map_err(|e| KeyStoreError::Io(format!("DPAPI encrypt failed: {e}")))?;
    let tmp_path = path.with_extension(format!("dpapi.tmp.{}", std::process::id()));
    fs::write(&tmp_path, &encrypted)
        .map_err(|e| KeyStoreError::Io(format!("write temp file failed: {e}")))?;
    if let Err(err) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(KeyStoreError::Io(format!("atomic replace failed: {err}")));
    }
    Ok(())
}

/// Lists saved keys (redacted metadata, in execution priority order) for all providers in one decrypt.
pub fn list_all_provider_keys(
    keys_path: &Path,
) -> Result<BTreeMap<String, Vec<ProviderKeyMeta>>, KeyStoreError> {
    let _guard = KEY_STORE_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let store = load_store(keys_path)?;
    Ok(store
        .providers
        .into_iter()
        .map(|(bucket, entries)| {
            let metas = entries
                .into_iter()
                .map(|entry| ProviderKeyMeta {
                    id: entry.id,
                    name: entry.name,
                    enabled: entry.enabled,
                    masked: mask_api_key(&entry.key),
                })
                .collect();
            (bucket, metas)
        })
        .collect())
}

/// Lists saved keys (redacted metadata, in execution priority order) for `credential_target`.
pub fn list_provider_keys(
    keys_path: &Path,
    credential_target: &str,
) -> Result<Vec<ProviderKeyMeta>, KeyStoreError> {
    let _guard = KEY_STORE_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let store = load_store(keys_path)?;
    let bucket = bucket_key(credential_target);
    Ok(store
        .providers
        .get(&bucket)
        .into_iter()
        .flatten()
        .map(|entry| ProviderKeyMeta {
            id: entry.id,
            name: entry.name.clone(),
            enabled: entry.enabled,
            masked: mask_api_key(&entry.key),
        })
        .collect())
}

/// Returns enabled plaintext API keys in priority order for `credential_target`.
pub fn list_enabled_api_keys(
    keys_path: &Path,
    credential_target: &str,
) -> Result<Vec<String>, KeyStoreError> {
    let _guard = KEY_STORE_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let store = load_store(keys_path)?;
    let bucket = bucket_key(credential_target);
    Ok(store
        .providers
        .get(&bucket)
        .into_iter()
        .flatten()
        .filter(|entry| entry.enabled && !entry.key.trim().is_empty())
        .map(|entry| entry.key.clone())
        .collect())
}

/// Adds a new named API key for `credential_target` (enabled by default, appended to order).
pub fn add_provider_key(
    keys_path: &Path,
    credential_target: &str,
    name: Option<&str>,
    secret: &str,
) -> Result<ProviderKeyMeta, KeyStoreError> {
    let trimmed_secret = secret.trim();
    if trimmed_secret.is_empty() {
        return Err(KeyStoreError::EmptyKey);
    }
    let _guard = KEY_STORE_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut store = load_store(keys_path)?;
    let bucket = bucket_key(credential_target);
    let id = store.next_id;
    store.next_id = store.next_id.saturating_add(1).max(1);
    let list = store.providers.entry(bucket).or_default();
    let label = name
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("Key {}", list.len() + 1));
    let entry = StoredKeyEntry {
        id,
        name: label.clone(),
        key: trimmed_secret.to_string(),
        enabled: true,
    };
    list.push(entry);
    save_store(keys_path, &store)?;
    Ok(ProviderKeyMeta {
        id,
        name: label,
        enabled: true,
        masked: mask_api_key(trimmed_secret),
    })
}

/// Renames an existing key entry without exposing or mutating the secret.
pub fn rename_provider_key(
    keys_path: &Path,
    credential_target: &str,
    key_id: u64,
    new_name: &str,
) -> Result<(), KeyStoreError> {
    let trimmed = new_name.trim();
    if trimmed.is_empty() {
        return Err(KeyStoreError::EmptyName);
    }
    let _guard = KEY_STORE_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut store = load_store(keys_path)?;
    let bucket = bucket_key(credential_target);
    let entry = store
        .providers
        .get_mut(&bucket)
        .and_then(|list| list.iter_mut().find(|e| e.id == key_id))
        .ok_or(KeyStoreError::NotFound(key_id))?;
    entry.name = trimmed.to_string();
    save_store(keys_path, &store)
}

/// Toggles a saved key on or off. Refuses to disable the last remaining enabled key.
pub fn set_provider_key_enabled(
    keys_path: &Path,
    credential_target: &str,
    key_id: u64,
    enabled: bool,
) -> Result<(), KeyStoreError> {
    let _guard = KEY_STORE_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut store = load_store(keys_path)?;
    let bucket = bucket_key(credential_target);
    let list = store
        .providers
        .get_mut(&bucket)
        .ok_or(KeyStoreError::NotFound(key_id))?;
    let enabled_count = list.iter().filter(|e| e.enabled).count();
    let entry = list
        .iter_mut()
        .find(|e| e.id == key_id)
        .ok_or(KeyStoreError::NotFound(key_id))?;
    if !enabled && entry.enabled && enabled_count <= 1 {
        return Err(KeyStoreError::LastEnabledKey);
    }
    entry.enabled = enabled;
    save_store(keys_path, &store)
}

/// Moves a saved key up (`delta < 0`) or down (`delta > 0`) in priority order.
pub fn move_provider_key(
    keys_path: &Path,
    credential_target: &str,
    key_id: u64,
    delta: isize,
) -> Result<(), KeyStoreError> {
    let _guard = KEY_STORE_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut store = load_store(keys_path)?;
    let bucket = bucket_key(credential_target);
    let list = store
        .providers
        .get_mut(&bucket)
        .ok_or(KeyStoreError::NotFound(key_id))?;
    let idx = list
        .iter()
        .position(|e| e.id == key_id)
        .ok_or(KeyStoreError::NotFound(key_id))?;
    let target_idx = if delta < 0 {
        idx.saturating_sub(delta.unsigned_abs())
    } else {
        idx.saturating_add(delta as usize)
            .min(list.len().saturating_sub(1))
    };
    if target_idx == idx {
        return Ok(());
    }
    let item = list.remove(idx);
    list.insert(target_idx, item);
    save_store(keys_path, &store)
}

/// Deletes a single saved key entry for `credential_target`.
pub fn delete_provider_key(
    keys_path: &Path,
    credential_target: &str,
    key_id: u64,
) -> Result<(), KeyStoreError> {
    let _guard = KEY_STORE_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut store = load_store(keys_path)?;
    let bucket = bucket_key(credential_target);
    let Some(list) = store.providers.get_mut(&bucket) else {
        return Err(KeyStoreError::NotFound(key_id));
    };
    let Some(pos) = list.iter().position(|e| e.id == key_id) else {
        return Err(KeyStoreError::NotFound(key_id));
    };
    list.remove(pos);
    if list.is_empty() {
        store.providers.remove(&bucket);
    }
    save_store(keys_path, &store)
}

/// Deletes all saved keys for `credential_target` (no error if absent).
pub fn clear_provider_keys(keys_path: &Path, credential_target: &str) -> Result<(), KeyStoreError> {
    let _guard = KEY_STORE_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut store = load_store(keys_path)?;
    let bucket = bucket_key(credential_target);
    if store.providers.remove(&bucket).is_some() {
        save_store(keys_path, &store)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_store_path(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("seadive-keystore-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::create_dir_all(&dir);
        dir.join(KEY_STORE_FILENAME)
    }

    #[test]
    fn dpapi_keystore_crud_order_and_last_enabled_guard() {
        let path = temp_store_path("crud");
        let target = "Seadive/OpenAI/api_key";

        // Starts completely blank.
        assert!(list_provider_keys(&path, target).is_ok_and(|v| v.is_empty()));
        assert!(list_enabled_api_keys(&path, target).is_ok_and(|v| v.is_empty()));

        let k1 = add_provider_key(&path, target, Some("Primary"), "sk-first-1111").ok();
        let k2 = add_provider_key(&path, target, None, "sk-second-2222").ok();
        let (Some(k1), Some(k2)) = (k1, k2) else {
            panic!("failed adding keys");
        };
        assert_eq!(k1.name, "Primary");
        assert_eq!(k2.name, "Key 2");

        // File on disk must NOT contain plaintext API keys.
        let disk_bytes = fs::read(&path).unwrap_or_default();
        let disk_str = String::from_utf8_lossy(&disk_bytes);
        assert!(!disk_str.contains("sk-first-1111"));
        assert!(!disk_str.contains("sk-second-2222"));

        // Reorder k2 above k1.
        assert!(move_provider_key(&path, target, k2.id, -1).is_ok());
        assert_eq!(
            list_enabled_api_keys(&path, target).unwrap_or_default(),
            vec!["sk-second-2222".to_string(), "sk-first-1111".to_string()]
        );

        // Rename k2.
        assert!(rename_provider_key(&path, target, k2.id, "Backup").is_ok());
        let listed = list_provider_keys(&path, target).unwrap_or_default();
        assert_eq!(listed[0].name, "Backup");

        // Disable k2 succeeds; disabling k1 (last enabled) returns LastEnabledKey.
        assert!(set_provider_key_enabled(&path, target, k2.id, false).is_ok());
        assert!(matches!(
            set_provider_key_enabled(&path, target, k1.id, false),
            Err(KeyStoreError::LastEnabledKey)
        ));
        assert_eq!(
            list_enabled_api_keys(&path, target).unwrap_or_default(),
            vec!["sk-first-1111".to_string()]
        );

        // Delete works cleanly.
        assert!(delete_provider_key(&path, target, k2.id).is_ok());
        assert_eq!(
            list_provider_keys(&path, target).unwrap_or_default().len(),
            1
        );
        assert!(clear_provider_keys(&path, target).is_ok());
        assert!(
            list_provider_keys(&path, target)
                .unwrap_or_default()
                .is_empty()
        );

        if let Some(parent) = path.parent() {
            let _ = fs::remove_dir_all(parent);
        }
    }
}
