use std::mem::size_of;

use seadive_core::DesktopError;
use windows::Win32::Foundation::FILETIME;
use windows::Win32::System::ProcessStatus::{
    GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
};
use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};

/// Native Windows process working-set, private commit, and CPU time snapshot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProcessResourceSnapshot {
    pub working_set_bytes: u64,
    pub private_bytes: u64,
    pub cpu_time_us: u64,
}

fn filetime_to_100ns(ft: FILETIME) -> u64 {
    (u64::from(ft.dwHighDateTime) << 32) | u64::from(ft.dwLowDateTime)
}

/// Queries the current process working set, private commit size, and total kernel+user CPU time.
pub fn current_process_resources() -> Result<ProcessResourceSnapshot, DesktopError> {
    // SAFETY: `GetCurrentProcess` returns a pseudo-handle requiring no cleanup.
    let process = unsafe { GetCurrentProcess() };
    let mut pmc = PROCESS_MEMORY_COUNTERS_EX {
        cb: size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
        ..Default::default()
    };
    // SAFETY: `pmc` has `cb` initialized to `size_of::<PROCESS_MEMORY_COUNTERS_EX>()`.
    unsafe {
        GetProcessMemoryInfo(
            process,
            (&raw mut pmc).cast::<PROCESS_MEMORY_COUNTERS>(),
            pmc.cb,
        )
    }
    .map_err(|e| DesktopError::PlatformError {
        operation: "GetProcessMemoryInfo",
        detail: e.to_string(),
    })?;

    let (mut created, mut exited, mut kernel, mut user) = (
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
    );
    // SAFETY: All four `FILETIME` pointers refer to valid initialized stack variables.
    unsafe { GetProcessTimes(process, &mut created, &mut exited, &mut kernel, &mut user) }
        .map_err(|e| DesktopError::PlatformError {
            operation: "GetProcessTimes",
            detail: e.to_string(),
        })?;

    let cpu_ticks_100ns = filetime_to_100ns(kernel).saturating_add(filetime_to_100ns(user));
    Ok(ProcessResourceSnapshot {
        working_set_bytes: pmc.WorkingSetSize as u64,
        private_bytes: pmc.PrivateUsage as u64,
        cpu_time_us: cpu_ticks_100ns / 10,
    })
}
