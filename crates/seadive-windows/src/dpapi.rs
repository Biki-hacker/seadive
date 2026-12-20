use std::ptr;

use seadive_core::DesktopError;
use windows::Win32::Foundation::{HLOCAL, LocalFree};
use windows::Win32::Security::Cryptography::{
    CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
};
use windows::core::w;

struct LocalAllocGuard(*mut u8);

impl Drop for LocalAllocGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: `self.0` was allocated by `CryptProtectData` / `CryptUnprotectData`
            // and must be released once with `LocalFree`.
            unsafe {
                let _ = LocalFree(Some(HLOCAL(self.0.cast())));
            }
        }
    }
}

/// Encrypts `plaintext` for the current Windows user via DPAPI (`CryptProtectData`).
pub fn protect_bytes(plaintext: &[u8]) -> Result<Vec<u8>, DesktopError> {
    if plaintext.len() > u32::MAX as usize {
        return Err(DesktopError::PlatformError {
            operation: "CryptProtectData",
            detail: "plaintext exceeds Win32 DATA_BLOB size limit".to_string(),
        });
    }
    let data_in = CRYPT_INTEGER_BLOB {
        cbData: plaintext.len() as u32,
        pbData: plaintext.as_ptr().cast_mut(),
    };
    let mut data_out = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: ptr::null_mut(),
    };

    // SAFETY: `data_in` borrows `plaintext` for the synchronous call; `data_out.pbData` is freed
    // via `LocalAllocGuard` once copied into a `Vec<u8>`.
    unsafe {
        CryptProtectData(
            &data_in,
            w!("SeadiveApiKeys"),
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut data_out,
        )
    }
    .map_err(|e| DesktopError::PlatformError {
        operation: "CryptProtectData",
        detail: e.to_string(),
    })?;

    let _guard = LocalAllocGuard(data_out.pbData);
    if data_out.pbData.is_null() || data_out.cbData == 0 {
        return Ok(Vec::new());
    }
    // SAFETY: `data_out.pbData` points to `data_out.cbData` readable bytes owned by `_guard`.
    let slice = unsafe { std::slice::from_raw_parts(data_out.pbData, data_out.cbData as usize) };
    Ok(slice.to_vec())
}

/// Decrypts bytes previously protected for the current Windows user via DPAPI (`CryptUnprotectData`).
pub fn unprotect_bytes(ciphertext: &[u8]) -> Result<Vec<u8>, DesktopError> {
    if ciphertext.is_empty() {
        return Ok(Vec::new());
    }
    if ciphertext.len() > u32::MAX as usize {
        return Err(DesktopError::PlatformError {
            operation: "CryptUnprotectData",
            detail: "ciphertext exceeds Win32 DATA_BLOB size limit".to_string(),
        });
    }
    let data_in = CRYPT_INTEGER_BLOB {
        cbData: ciphertext.len() as u32,
        pbData: ciphertext.as_ptr().cast_mut(),
    };
    let mut data_out = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: ptr::null_mut(),
    };

    // SAFETY: `data_in` borrows `ciphertext` for the synchronous call; `data_out.pbData` is freed
    // via `LocalAllocGuard` once copied into a `Vec<u8>`.
    unsafe {
        CryptUnprotectData(
            &data_in,
            None,
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut data_out,
        )
    }
    .map_err(|e| DesktopError::PlatformError {
        operation: "CryptUnprotectData",
        detail: e.to_string(),
    })?;

    let _guard = LocalAllocGuard(data_out.pbData);
    if data_out.pbData.is_null() || data_out.cbData == 0 {
        return Ok(Vec::new());
    }
    // SAFETY: `data_out.pbData` points to `data_out.cbData` readable bytes owned by `_guard`.
    let slice = unsafe { std::slice::from_raw_parts(data_out.pbData, data_out.cbData as usize) };
    Ok(slice.to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dpapi_round_trip_encrypts_and_recovers_exact_bytes() {
        let secret = b"sk-test-dpapi-round-trip-123456";
        let encrypted = match protect_bytes(secret) {
            Ok(b) => b,
            Err(e) => panic!("protect_bytes failed: {e}"),
        };
        assert_ne!(encrypted.as_slice(), secret);
        assert!(!encrypted.is_empty());
        let decrypted = match unprotect_bytes(&encrypted) {
            Ok(b) => b,
            Err(e) => panic!("unprotect_bytes failed: {e}"),
        };
        assert_eq!(decrypted.as_slice(), secret);
    }
}
