//! Safe Win32 clipboard helpers (`CF_UNICODETEXT`) with history/cloud exclusion and RAII swap.

use std::time::{Duration, Instant};

use seadive_core::DesktopError;
use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, RegisterClipboardFormatW,
    SetClipboardData,
};
use windows::Win32::System::Memory::{
    GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
};
use windows::core::w;

const CF_UNICODETEXT_FMT: u32 = 13;
const CF_DWORD_SIZE: usize = std::mem::size_of::<u32>();

struct ClipboardGuard;

impl ClipboardGuard {
    fn open_with_retry(max_wait: Duration) -> Result<Self, DesktopError> {
        let deadline = Instant::now() + max_wait;
        loop {
            // SAFETY: Opens process-agnostic clipboard lock; paired with `CloseClipboard` in `Drop`.
            if unsafe { OpenClipboard(None) }.is_ok() {
                return Ok(Self);
            }
            if Instant::now() >= deadline {
                return Err(DesktopError::PlatformError {
                    operation: "OpenClipboard",
                    detail: "clipboard is locked by another application".to_string(),
                });
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }
}

impl Drop for ClipboardGuard {
    fn drop(&mut self) {
        // SAFETY: Always paired with a preceding successful `OpenClipboard`.
        unsafe {
            let _ = CloseClipboard();
        }
    }
}

fn read_unicode_locked() -> Option<String> {
    // SAFETY: Caller holds open clipboard lock (`ClipboardGuard`).
    let handle = unsafe { GetClipboardData(CF_UNICODETEXT_FMT) }.ok()?;
    let hglobal = HGLOBAL(handle.0);
    let size = unsafe { GlobalSize(hglobal) };
    if size < 2 {
        return None;
    }
    let ptr = unsafe { GlobalLock(hglobal) };
    if ptr.is_null() {
        return None;
    }
    let max_units = size / 2;
    let units = unsafe { std::slice::from_raw_parts(ptr.cast::<u16>(), max_units) };
    let len = units.iter().position(|&c| c == 0).unwrap_or(max_units);
    let text = String::from_utf16_lossy(&units[..len]);
    unsafe {
        let _ = GlobalUnlock(hglobal);
    }
    Some(text)
}

fn write_hglobal_bytes(bytes: &[u8]) -> Result<HGLOBAL, DesktopError> {
    // SAFETY: Allocates movable zero-initialized global memory for `SetClipboardData`.
    let hmem = unsafe { GlobalAlloc(GMEM_MOVEABLE, bytes.len()) }.map_err(|err| {
        DesktopError::PlatformError {
            operation: "GlobalAlloc",
            detail: err.to_string(),
        }
    })?;
    let ptr = unsafe { GlobalLock(hmem) };
    if ptr.is_null() {
        unsafe {
            let _ = GlobalFree(Some(hmem));
        }
        return Err(DesktopError::PlatformError {
            operation: "GlobalLock",
            detail: "GlobalLock returned null".to_string(),
        });
    }
    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr.cast::<u8>(), bytes.len());
        let _ = GlobalUnlock(hmem);
    }
    Ok(hmem)
}

fn set_format_bytes(fmt: u32, bytes: &[u8]) -> Result<(), DesktopError> {
    let hmem = write_hglobal_bytes(bytes)?;
    // SAFETY: On success, Windows takes ownership of `hmem`; on failure, we free it.
    if unsafe { SetClipboardData(fmt, Some(HANDLE(hmem.0))) }.is_err() {
        unsafe {
            let _ = GlobalFree(Some(hmem));
        }
        return Err(DesktopError::PlatformError {
            operation: "SetClipboardData",
            detail: format!("failed to set clipboard format {fmt}"),
        });
    }
    Ok(())
}

fn write_unicode_locked(text: &str, exclude_from_history: bool) -> Result<(), DesktopError> {
    // SAFETY: Caller holds open clipboard lock (`ClipboardGuard`).
    unsafe { EmptyClipboard() }.map_err(|err| DesktopError::PlatformError {
        operation: "EmptyClipboard",
        detail: err.to_string(),
    })?;
    let mut utf16: Vec<u16> = text.encode_utf16().collect();
    utf16.push(0);
    let byte_slice =
        unsafe { std::slice::from_raw_parts(utf16.as_ptr().cast::<u8>(), utf16.len() * 2) };
    set_format_bytes(CF_UNICODETEXT_FMT, byte_slice)?;

    if exclude_from_history {
        // Prevent transient paste buffers from leaking into Windows Clipboard History / Cloud sync.
        let zero = 0u32.to_le_bytes();
        for name in [
            w!("ExcludeClipboardContentFromMonitorProcessing"),
            w!("CanIncludeInClipboardHistory"),
            w!("CanUploadToCloudClipboard"),
        ] {
            let fmt = unsafe { RegisterClipboardFormatW(name) };
            if fmt != 0 {
                let _ = set_format_bytes(fmt, &zero[..CF_DWORD_SIZE]);
            }
        }
    }
    Ok(())
}

/// Reads plain Unicode text currently stored in the Windows clipboard.
pub fn read_clipboard_text() -> Result<Option<String>, DesktopError> {
    let _guard = ClipboardGuard::open_with_retry(Duration::from_millis(40))?;
    Ok(read_unicode_locked())
}

/// Writes plain Unicode text to the Windows clipboard.
pub fn write_clipboard_text(text: &str) -> Result<(), DesktopError> {
    let _guard = ClipboardGuard::open_with_retry(Duration::from_millis(40))?;
    write_unicode_locked(text, false)
}

/// Saved previous clipboard text for RAII restoration after a transient `Ctrl+V` swap.
pub struct ClipboardSwapGuard {
    previous: Option<String>,
    armed: bool,
}

impl ClipboardSwapGuard {
    /// Saves the current clipboard Unicode text, writes `text` with history/cloud exclusion flags,
    /// and restores the previous text when dropped.
    pub fn swap_temporary(text: &str) -> Result<Self, DesktopError> {
        let _guard = ClipboardGuard::open_with_retry(Duration::from_millis(25))?;
        let previous = read_unicode_locked();
        write_unicode_locked(text, true)?;
        Ok(Self {
            previous,
            armed: true,
        })
    }

    /// Explicitly restores the saved clipboard text immediately (safe to call once).
    pub fn restore(mut self) {
        self.restore_inner();
    }

    fn restore_inner(&mut self) {
        if !self.armed {
            return;
        }
        self.armed = false;
        if let Ok(_guard) = ClipboardGuard::open_with_retry(Duration::from_millis(40)) {
            if let Some(prev) = &self.previous {
                let _ = write_unicode_locked(prev, false);
            } else {
                // SAFETY: Caller holds open clipboard lock.
                unsafe {
                    let _ = EmptyClipboard();
                }
            }
        }
    }
}

impl Drop for ClipboardSwapGuard {
    fn drop(&mut self) {
        self.restore_inner();
    }
}
