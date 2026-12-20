//! Bare-metal Windows CPU topology detection (P-core vs E-core), thread pinning,
//! MMCSS audio priority elevation, and sub-millisecond high-resolution waitable timers.

use std::collections::BTreeSet;
use std::sync::OnceLock;
use std::time::Duration;

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::SystemInformation::{
    CpuSetInformation, GetSystemCpuSetInformation, SYSTEM_CPU_SET_INFORMATION,
};
use windows::Win32::System::Threading::{
    AvRevertMmThreadCharacteristics, AvSetMmThreadCharacteristicsW,
    CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, CreateWaitableTimerExW, GetCurrentProcess,
    GetCurrentThread, GetThreadPriority, INFINITE, SetThreadPriority, SetThreadSelectedCpuSets,
    SetWaitableTimer, THREAD_PRIORITY, THREAD_PRIORITY_ABOVE_NORMAL, THREAD_PRIORITY_HIGHEST,
    TIMER_ALL_ACCESS, WaitForSingleObject,
};
use windows::core::w;

/// Snapshot of hybrid CPU topology discovered via `GetSystemCpuSetInformation`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CpuTopology {
    /// Total logical processors visible in group 0 / all groups.
    pub total_logical_cpus: usize,
    /// Number of physical Performance cores (distinct `CoreIndex` at highest efficiency class).
    pub p_core_physical_count: usize,
    /// All logical processor indices (`0..N`) belonging to P-cores.
    pub p_core_logical_ids: Vec<u32>,
    /// Non-SMT (one logical CPU per physical P-core) indices (`0..N`).
    pub p_core_primary_logical_ids: Vec<u32>,
    /// Windows CPU Set IDs (`SYSTEM_CPU_SET_INFORMATION.CpuSet.Id`) for P-cores.
    pub p_core_cpu_set_ids: Vec<u32>,
    /// Highest `EfficiencyClass` observed (`0` on homogeneous CPUs).
    pub max_efficiency_class: u8,
    /// True when heterogeneous efficiency classes exist (e.g., Intel P+E hybrid).
    pub is_hybrid: bool,
}

static TOPOLOGY: OnceLock<CpuTopology> = OnceLock::new();

/// Queries and caches Windows hybrid CPU topology (`GetSystemCpuSetInformation`).
#[must_use]
pub fn cpu_topology() -> &'static CpuTopology {
    TOPOLOGY.get_or_init(detect_cpu_topology)
}

fn detect_cpu_topology() -> CpuTopology {
    let mut required_bytes: u32 = 0;
    // SAFETY: Querying buffer size with null buffer and zero length is the documented Win32 pattern.
    let _ = unsafe {
        GetSystemCpuSetInformation(
            None,
            0,
            &mut required_bytes,
            Some(GetCurrentProcess()),
            None,
        )
    };

    if required_bytes == 0 {
        return fallback_topology();
    }

    let struct_size = std::mem::size_of::<SYSTEM_CPU_SET_INFORMATION>();
    let count = (required_bytes as usize).div_ceil(struct_size).max(1);
    let mut buffer = vec![SYSTEM_CPU_SET_INFORMATION::default(); count];
    let mut actual_bytes: u32 = 0;

    // SAFETY: `buffer` is aligned and sized for at least `required_bytes` bytes.
    let ok = unsafe {
        GetSystemCpuSetInformation(
            Some(buffer.as_mut_ptr()),
            (buffer.len() * struct_size) as u32,
            &mut actual_bytes,
            Some(GetCurrentProcess()),
            None,
        )
    }
    .as_bool();

    if !ok || actual_bytes == 0 {
        return fallback_topology();
    }

    let mut entries = Vec::new();
    let byte_slice: &[u8] = unsafe {
        // SAFETY: `buffer` is initialized for `buffer.len() * struct_size` bytes >= `actual_bytes`.
        std::slice::from_raw_parts(buffer.as_ptr().cast::<u8>(), actual_bytes as usize)
    };

    let mut offset = 0usize;
    while offset + 8 <= byte_slice.len() {
        let mut info = SYSTEM_CPU_SET_INFORMATION::default();
        let entry_size = u32::from_ne_bytes([
            byte_slice[offset],
            byte_slice[offset + 1],
            byte_slice[offset + 2],
            byte_slice[offset + 3],
        ]) as usize;
        let Some(end) = offset.checked_add(entry_size) else {
            break;
        };
        if entry_size < 8 || end > byte_slice.len() {
            break;
        }
        let copy_len = entry_size.min(struct_size);
        // SAFETY: Copying `copy_len <= size_of::<SYSTEM_CPU_SET_INFORMATION>()` bytes into aligned struct.
        unsafe {
            std::ptr::copy_nonoverlapping(
                byte_slice[offset..].as_ptr(),
                (&raw mut info).cast::<u8>(),
                copy_len,
            );
        }
        if info.Type == CpuSetInformation {
            // SAFETY: `info.Type == CpuSetInformation` guarantees the `CpuSet` union variant is active.
            let cs = unsafe { info.Anonymous.CpuSet };
            entries.push((
                cs.Id,
                u32::from(cs.Group),
                u32::from(cs.LogicalProcessorIndex),
                u32::from(cs.CoreIndex),
                cs.EfficiencyClass,
            ));
        }
        offset += entry_size;
    }

    if entries.is_empty() {
        return fallback_topology();
    }

    let max_eff = entries.iter().map(|e| e.4).max().unwrap_or(0);
    let min_eff = entries.iter().map(|e| e.4).min().unwrap_or(0);
    let mut p_logical = Vec::new();
    let mut p_primary = Vec::new();
    let mut p_set_ids = Vec::new();
    let mut seen_cores = BTreeSet::new();

    for &(id, group, lp, core, eff) in &entries {
        if eff == max_eff {
            // Keep Group 0 IDs < 64 for ORT intra-op affinity strings; CpuSet IDs already span groups.
            if group == 0 && lp < 64 {
                p_logical.push(lp);
                if seen_cores.insert((group, core)) {
                    p_primary.push(lp);
                }
            } else {
                let _ = seen_cores.insert((group, core));
            }
            p_set_ids.push(id);
        }
    }

    if p_logical.is_empty() {
        return fallback_topology();
    }

    CpuTopology {
        total_logical_cpus: entries.len(),
        p_core_physical_count: seen_cores.len().max(1),
        p_core_logical_ids: p_logical,
        p_core_primary_logical_ids: p_primary,
        p_core_cpu_set_ids: p_set_ids,
        max_efficiency_class: max_eff,
        is_hybrid: max_eff > min_eff,
    }
}

fn fallback_topology() -> CpuTopology {
    let total = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);
    let ids: Vec<u32> = (0..total as u32).collect();
    CpuTopology {
        total_logical_cpus: total,
        p_core_physical_count: total,
        p_core_logical_ids: ids.clone(),
        p_core_primary_logical_ids: ids,
        p_core_cpu_set_ids: Vec::new(),
        max_efficiency_class: 0,
        is_hybrid: false,
    }
}

/// Hints the Windows scheduler to run the calling thread exclusively on Performance cores
/// (using `SetThreadSelectedCpuSets`) and optionally elevates thread priority slightly.
pub fn pin_current_thread_to_p_cores(above_normal_priority: bool) {
    let topo = cpu_topology();
    // Only restrict CPU sets on true hybrid CPUs (Intel P+E, AMD Zen4+4c, ARM big.LITTLE);
    // homogeneous CPUs retain full OS core scheduler mobility.
    if topo.is_hybrid && !topo.p_core_cpu_set_ids.is_empty() {
        // SAFETY: `GetCurrentThread()` returns a valid pseudo-handle; slice points to cached u32 IDs.
        unsafe {
            let _ = SetThreadSelectedCpuSets(GetCurrentThread(), &topo.p_core_cpu_set_ids);
        }
    }
    if above_normal_priority {
        // SAFETY: `GetCurrentThread()` is valid; setting priority is benign if OS clamps it.
        unsafe {
            let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL);
        }
    }
}

/// Computes recommended ONNX Runtime intra-op thread count and semicolon-separated
/// `session.intra_op_thread_affinities` string targeting physical P-cores only.
///
/// ONNX Runtime expects `intra_op_num_threads - 1` semicolon-delimited zero-based processor IDs
/// because the calling thread runs as worker #0 (which [`pin_current_thread_to_p_cores`] keeps
/// on P-cores).
#[must_use]
pub fn ort_p_core_thread_config() -> (usize, Option<String>) {
    let topo = cpu_topology();
    let pool = if topo.p_core_primary_logical_ids.len() >= 2 {
        &topo.p_core_primary_logical_ids
    } else {
        &topo.p_core_logical_ids
    };
    let n = pool.len().clamp(1, 8);
    if n <= 1 || !topo.is_hybrid {
        return (n, None);
    }
    // Pin worker threads 1..n-1 onto primary P-core logical IDs (leaving index 0 for caller).
    let affinities = pool[1..n]
        .iter()
        .map(u32::to_string)
        .collect::<Vec<_>>()
        .join(";");
    (n, Some(affinities))
}

/// RAII handle guarding a Multimedia Class Scheduler Service (`Pro Audio`) registration.
pub struct MmcssAudioGuard {
    handle: Option<HANDLE>,
    prev_priority: Option<i32>,
}

impl MmcssAudioGuard {
    /// Registers the calling thread with MMCSS `Pro Audio` and raises thread priority for
    /// glitch-free event-driven WASAPI capture.
    #[must_use]
    pub fn enter() -> Self {
        let mut task_index = 0u32;
        // SAFETY: `w!("Pro Audio")` is a static null-terminated UTF-16 literal; `task_index` is valid.
        let handle =
            unsafe { AvSetMmThreadCharacteristicsW(w!("Pro Audio"), &mut task_index) }.ok();
        // SAFETY: Valid current thread pseudo-handle.
        let prev = unsafe { GetThreadPriority(GetCurrentThread()) };
        let prev_priority = (prev != i32::MAX).then_some(prev);
        unsafe {
            let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
        }
        Self {
            handle,
            prev_priority,
        }
    }
}

impl Drop for MmcssAudioGuard {
    fn drop(&mut self) {
        if let Some(prev) = self.prev_priority.take() {
            // SAFETY: Restoring thread priority saved by `MmcssAudioGuard::enter`.
            unsafe {
                let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY(prev));
            }
        }
        if let Some(h) = self.handle.take() {
            // SAFETY: `h` was returned by `AvSetMmThreadCharacteristicsW` and not yet reverted.
            unsafe {
                let _ = AvRevertMmThreadCharacteristics(h);
            }
        }
    }
}

/// Reusable high-resolution waitable timer (~0.5ms wake granularity on Windows 10/11
/// instead of the 15.6ms `std::thread::sleep` system timer tick).
pub struct HighResTimer {
    handle: Option<HANDLE>,
}

impl HighResTimer {
    /// Allocates a `CREATE_WAITABLE_TIMER_HIGH_RESOLUTION` timer, falling back gracefully
    /// to standard sleep if unsupported by the host OS.
    #[must_use]
    pub fn new() -> Self {
        // SAFETY: No shared buffers; flags request non-intrusive per-timer high resolution.
        let handle = unsafe {
            CreateWaitableTimerExW(
                None,
                None,
                CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                TIMER_ALL_ACCESS.0,
            )
        }
        .ok();
        Self { handle }
    }

    /// Sleeps for `duration` with sub-millisecond timer precision when supported.
    pub fn sleep(&self, duration: Duration) {
        if duration.is_zero() {
            return;
        }
        let Some(handle) = self.handle else {
            std::thread::sleep(duration);
            return;
        };
        // Relative time in negative 100-nanosecond intervals (minimum 1 tick = 100ns).
        let ticks = -((duration.as_nanos() / 100).max(1).min(i64::MAX as u128) as i64);
        // SAFETY: `handle` is valid and `ticks` is a local stack variable.
        let ok = unsafe { SetWaitableTimer(handle, &ticks, 0, None, None, false) }.is_ok();
        if ok {
            // SAFETY: `handle` was just armed by `SetWaitableTimer`.
            unsafe {
                let _ = WaitForSingleObject(handle, INFINITE);
            }
        } else {
            std::thread::sleep(duration);
        }
    }
}

impl Default for HighResTimer {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for HighResTimer {
    fn drop(&mut self) {
        if let Some(h) = self.handle.take() {
            // SAFETY: `h` is an owned timer handle created by `CreateWaitableTimerExW`.
            unsafe {
                let _ = CloseHandle(h);
            }
        }
    }
}

/// Sleeps precisely for `duration` using a one-shot high-resolution timer when available.
pub fn sleep_precise(duration: Duration) {
    HighResTimer::new().sleep(duration);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_topology_and_high_res_timer_work() {
        let topo = cpu_topology();
        eprintln!("CPU_TOPOLOGY: {topo:?}");
        eprintln!("ORT_P_CORE_CFG: {:?}", ort_p_core_thread_config());
        assert!(topo.total_logical_cpus >= 1);
        assert!(topo.p_core_physical_count >= 1);
        assert!(!topo.p_core_logical_ids.is_empty());

        pin_current_thread_to_p_cores(false);

        let timer = HighResTimer::new();
        let t0 = std::time::Instant::now();
        timer.sleep(Duration::from_millis(2));
        let elapsed = t0.elapsed();
        eprintln!("HIGH_RES_TIMER_2MS: {}us", elapsed.as_micros());
        // Should finish well under a 15.6ms default OS timer tick on Windows 10/11.
        assert!(elapsed < Duration::from_millis(12), "elapsed={elapsed:?}");
    }
}
