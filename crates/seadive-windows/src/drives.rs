use std::path::PathBuf;

use windows::Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives};
use windows::core::PCWSTR;

const DRIVE_FIXED: u32 = 3;

/// Returns fixed non-OS local drive roots (e.g. `D:\`) without probing optical or network mounts.
#[must_use]
pub fn fixed_non_system_drive_roots() -> Vec<PathBuf> {
    let sys_letter = std::env::var("SystemDrive")
        .ok()
        .and_then(|s| s.trim().chars().next())
        .map(|c| c.to_ascii_uppercase())
        .unwrap_or('C');

    // SAFETY: `GetLogicalDrives` takes no pointers and returns a bitmask of valid drive letters.
    let mask = unsafe { GetLogicalDrives() };
    let mut roots = Vec::new();
    for bit in 0u32..26u32 {
        if (mask & (1u32 << bit)) == 0 {
            continue;
        }
        let letter = (b'A' + bit as u8) as char;
        if letter.eq_ignore_ascii_case(&sys_letter) {
            continue;
        }
        let wide = [
            u16::from(letter as u8),
            u16::from(b':'),
            u16::from(b'\\'),
            0,
        ];
        // SAFETY: `wide` is a valid NUL-terminated UTF-16 drive root string.
        let kind = unsafe { GetDriveTypeW(PCWSTR::from_raw(wide.as_ptr())) };
        if kind == DRIVE_FIXED {
            roots.push(PathBuf::from(format!("{letter}:\\")));
        }
    }
    roots
}
