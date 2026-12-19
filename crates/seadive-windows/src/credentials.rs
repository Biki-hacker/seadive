use seadive_core::DesktopError;
use windows::Win32::Foundation::ERROR_NOT_FOUND;
use windows::Win32::Security::Credentials::{
    CRED_FLAGS, CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW, CredFree,
    CredReadW, CredWriteW,
};
use windows::core::{PCWSTR, PWSTR};

const MAX_CREDENTIAL_BYTES: usize = 2560;

struct OwnedCredential(*mut CREDENTIALW);

impl Drop for OwnedCredential {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: `self.0` was allocated by `CredReadW` and must be freed via `CredFree`.
            unsafe { CredFree(self.0.cast()) };
        }
    }
}

fn to_wide_z(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Stores or updates a generic secret in Windows Credential Manager.
pub fn store_secret(target: &str, username: &str, secret: &str) -> Result<(), DesktopError> {
    if target.trim().is_empty()
        || secret.is_empty()
        || target.contains('\0')
        || username.contains('\0')
    {
        return Err(DesktopError::PlatformError {
            operation: "CredWriteW",
            detail: "credential target/username must not be empty or contain NUL, and secret must not be empty"
                .to_string(),
        });
    }
    let blob = secret.as_bytes();
    if blob.len() > MAX_CREDENTIAL_BYTES {
        return Err(DesktopError::PlatformError {
            operation: "CredWriteW",
            detail: format!("credential exceeds max {MAX_CREDENTIAL_BYTES} bytes"),
        });
    }

    let mut target_w = to_wide_z(target);
    let mut user_w = to_wide_z(username);
    let mut blob_buf = blob.to_vec();

    let cred = CREDENTIALW {
        Flags: CRED_FLAGS(0),
        Type: CRED_TYPE_GENERIC,
        TargetName: PWSTR(target_w.as_mut_ptr()),
        Comment: PWSTR::null(),
        LastWritten: Default::default(),
        CredentialBlobSize: blob_buf.len() as u32,
        CredentialBlob: blob_buf.as_mut_ptr(),
        Persist: CRED_PERSIST_LOCAL_MACHINE,
        AttributeCount: 0,
        Attributes: std::ptr::null_mut(),
        TargetAlias: PWSTR::null(),
        UserName: PWSTR(user_w.as_mut_ptr()),
    };

    // SAFETY: `target_w`, `user_w`, and `blob_buf` remain alive for the synchronous `CredWriteW` call.
    unsafe { CredWriteW(&cred, 0) }.map_err(|e| DesktopError::PlatformError {
        operation: "CredWriteW",
        detail: e.to_string(),
    })
}

/// Reads a generic secret from Windows Credential Manager, returning `Ok(None)` when absent.
pub fn read_secret(target: &str) -> Result<Option<String>, DesktopError> {
    if target.trim().is_empty() {
        return Ok(None);
    }
    if target.contains('\0') {
        return Err(DesktopError::PlatformError {
            operation: "CredReadW",
            detail: "credential target must not contain NUL".to_string(),
        });
    }
    let target_w = to_wide_z(target);
    let mut raw: *mut CREDENTIALW = std::ptr::null_mut();

    // SAFETY: `target_w` is null-terminated UTF-16 and `raw` receives an owned pointer freed by `OwnedCredential`.
    let res = unsafe { CredReadW(PCWSTR(target_w.as_ptr()), CRED_TYPE_GENERIC, None, &mut raw) };
    if let Err(err) = res {
        if err.code() == ERROR_NOT_FOUND.to_hresult() {
            return Ok(None);
        }
        return Err(DesktopError::PlatformError {
            operation: "CredReadW",
            detail: err.to_string(),
        });
    }

    let owned = OwnedCredential(raw);
    if owned.0.is_null() {
        return Ok(None);
    }

    // SAFETY: `owned.0` is a valid non-null `CREDENTIALW` allocated by `CredReadW`.
    let cred = unsafe { &*owned.0 };
    if cred.CredentialBlob.is_null() || cred.CredentialBlobSize == 0 {
        return Ok(Some(String::new()));
    }

    // SAFETY: `CredentialBlob` points to `CredentialBlobSize` bytes owned by `owned`.
    let bytes = unsafe {
        std::slice::from_raw_parts(cred.CredentialBlob, cred.CredentialBlobSize as usize)
    };
    let secret = String::from_utf8(bytes.to_vec()).map_err(|_| DesktopError::PlatformError {
        operation: "CredReadW",
        detail: "stored credential is not valid UTF-8".to_string(),
    })?;
    Ok(Some(secret))
}

/// Deletes a generic secret from Windows Credential Manager (`Ok(())` if already absent).
pub fn delete_secret(target: &str) -> Result<(), DesktopError> {
    if target.trim().is_empty() {
        return Ok(());
    }
    if target.contains('\0') {
        return Err(DesktopError::PlatformError {
            operation: "CredDeleteW",
            detail: "credential target must not contain NUL".to_string(),
        });
    }
    let target_w = to_wide_z(target);
    // SAFETY: `target_w` is null-terminated UTF-16.
    match unsafe { CredDeleteW(PCWSTR(target_w.as_ptr()), CRED_TYPE_GENERIC, None) } {
        Ok(()) => Ok(()),
        Err(err) if err.code() == ERROR_NOT_FOUND.to_hresult() => Ok(()),
        Err(err) => Err(DesktopError::PlatformError {
            operation: "CredDeleteW",
            detail: err.to_string(),
        }),
    }
}
