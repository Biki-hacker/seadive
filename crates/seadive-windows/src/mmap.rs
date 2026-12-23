//! Read-only Windows memory-mapped file wrapper (`CreateFileMappingW` + `MapViewOfFile`)
//! enabling zero-copy `.ort` model loading without exposing `unsafe` to higher crates.

use std::fs::File;
use std::ops::Deref;
use std::os::windows::io::AsRawHandle;
use std::path::Path;

use seadive_core::DesktopError;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Memory::{
    CreateFileMappingW, FILE_MAP_READ, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile, PAGE_READONLY,
    UnmapViewOfFile,
};

/// Immutable OS-backed memory mapping of a file on disk.
///
/// The mapped byte slice remains valid and immutable for the entire lifetime of this handle.
pub struct MappedFile {
    ptr: *const u8,
    len: usize,
    _file: File,
}

// SAFETY: Mapping is created read-only (`PAGE_READONLY` / `FILE_MAP_READ`); concurrent reads
// from multiple threads are safe and `_file` prevents Windows from deleting/truncating it.
unsafe impl Send for MappedFile {}
// SAFETY: Same invariant — immutable read-only OS view.
unsafe impl Sync for MappedFile {}

impl MappedFile {
    /// Opens `path` read-only and maps its entire contents into the process address space.
    pub fn open(path: &Path) -> Result<Self, DesktopError> {
        let file = File::open(path).map_err(|e| DesktopError::PlatformError {
            operation: "MappedFile::open",
            detail: format!("failed opening `{}`: {e}", path.display()),
        })?;
        let meta = file.metadata().map_err(|e| DesktopError::PlatformError {
            operation: "MappedFile::metadata",
            detail: format!("failed inspecting `{}`: {e}", path.display()),
        })?;
        let len_u64 = meta.len();
        if len_u64 == 0 {
            return Err(DesktopError::PlatformError {
                operation: "MappedFile::open",
                detail: format!("cannot map empty file `{}`", path.display()),
            });
        }
        let len = usize::try_from(len_u64).map_err(|_| DesktopError::PlatformError {
            operation: "MappedFile::open",
            detail: format!("file too large to map ({len_u64} bytes)"),
        })?;

        let raw_file = HANDLE(file.as_raw_handle());
        // SAFETY: `raw_file` is an open read-only file handle valid for this call.
        let mapping = unsafe { CreateFileMappingW(raw_file, None, PAGE_READONLY, 0, 0, None) }
            .map_err(|e| DesktopError::PlatformError {
                operation: "CreateFileMappingW",
                detail: format!("failed creating mapping for `{}`: {e}", path.display()),
            })?;

        // SAFETY: `mapping` is a valid read-only section handle; mapping `len` bytes from offset 0.
        let view = unsafe { MapViewOfFile(mapping, FILE_MAP_READ, 0, 0, len) };
        // SAFETY: Closing the section handle immediately is documented as safe on Windows;
        // the OS holds an internal reference until `UnmapViewOfFile` runs in `Drop`.
        unsafe {
            let _ = CloseHandle(mapping);
        }

        if view.Value.is_null() {
            return Err(DesktopError::PlatformError {
                operation: "MapViewOfFile",
                detail: format!(
                    "failed mapping `{}` ({len} bytes): {}",
                    path.display(),
                    std::io::Error::last_os_error()
                ),
            });
        }

        Ok(Self {
            ptr: view.Value.cast::<u8>(),
            len,
            _file: file,
        })
    }

    /// Returns the mapped contents as a byte slice.
    #[must_use]
    pub fn as_bytes(&self) -> &[u8] {
        // SAFETY: `ptr` is non-null, page-aligned, readable for `len` bytes until `Drop`.
        unsafe { std::slice::from_raw_parts(self.ptr, self.len) }
    }
}

impl Deref for MappedFile {
    type Target = [u8];

    fn deref(&self) -> &Self::Target {
        self.as_bytes()
    }
}

impl AsRef<[u8]> for MappedFile {
    fn as_ref(&self) -> &[u8] {
        self.as_bytes()
    }
}

impl Drop for MappedFile {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            // SAFETY: `self.ptr` was returned by `MapViewOfFile` and has not been unmapped yet.
            unsafe {
                let _ = UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS {
                    Value: self.ptr.cast_mut().cast(),
                });
            }
            self.ptr = std::ptr::null();
            self.len = 0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mapped_file_reads_exact_bytes_and_rejects_empty() -> Result<(), Box<dyn std::error::Error>> {
        let dir = std::env::temp_dir().join(format!("seadive-mmap-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let data_path = dir.join("sample.bin");
        let empty_path = dir.join("empty.bin");
        let payload = b"seadive-zero-copy-ort-test-payload-1234567890";
        std::fs::write(&data_path, payload)?;
        std::fs::write(&empty_path, b"")?;

        let mapped = MappedFile::open(&data_path)?;
        assert_eq!(mapped.as_bytes(), payload);
        assert_eq!(&*mapped, payload);
        drop(mapped);

        assert!(MappedFile::open(&empty_path).is_err());
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }
}
