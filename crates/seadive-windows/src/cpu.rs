//! Bare-metal Windows LLC-domain CPU topology discovery (Intel Hybrid, AMD Zen/Dual-CCD/X3D,
//! ARM64 Oryon clusters), 1-based ORT thread affinity pinning, MMCSS audio elevation, physical
//! memory/ISA queries, and sub-millisecond waitable timers.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;
use std::time::Duration;

use windows::Win32::Foundation::{CloseHandle, ERROR_SUCCESS, HANDLE};
use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
use windows::Win32::System::SystemInformation::{
    CpuSetInformation, GetSystemCpuSetInformation, GlobalMemoryStatusEx, MEMORYSTATUSEX,
    SYSTEM_CPU_SET_INFORMATION,
};
use windows::Win32::System::Threading::{
    AvRevertMmThreadCharacteristics, AvSetMmThreadCharacteristicsW,
    CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, CreateWaitableTimerExW, GetCurrentProcess,
    GetCurrentThread, GetThreadPriority, INFINITE, SetThreadPriority, SetThreadSelectedCpuSets,
    SetWaitableTimer, THREAD_PRIORITY, THREAD_PRIORITY_ABOVE_NORMAL, THREAD_PRIORITY_HIGHEST,
    TIMER_ALL_ACCESS, WaitForSingleObject,
};
use windows::core::w;

/// Raw logical processor descriptor captured from `SYSTEM_CPU_SET_INFORMATION`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct RawCpuSetEntry {
    id: u32,
    group: u16,
    logical_index: u8,
    core_index: u8,
    llc_index: u8,
    numa_node: u8,
    efficiency_class: u8,
    scheduling_class: u8,
}

/// Snapshot of host CPU topology grouped by `(NumaNodeIndex, LastLevelCacheIndex)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CpuTopology {
    /// Total logical processors visible across all processor groups.
    pub total_logical_cpus: usize,
    /// Number of distinct LLC domains observed across the system.
    pub llc_domain_count: usize,
    /// Number of physical cores inside the chosen high-performance LLC domain.
    pub p_core_physical_count: usize,
    /// All logical processor indices (within Group 0 unless multi-group) in the chosen domain.
    pub p_core_logical_ids: Vec<u32>,
    /// One primary logical processor index per physical core in the chosen domain.
    pub p_core_primary_logical_ids: Vec<u32>,
    /// 1-based ONNX Runtime processor affinity IDs (`group * 64 + logical_index + 1`) for the
    /// recommended encoder inference pool (index 0 = calling STT worker thread).
    pub ort_pool_affinity_ids: Vec<u32>,
    /// Windows CPU Set IDs (`SYSTEM_CPU_SET_INFORMATION.CpuSet.Id`) for the chosen LLC domain.
    pub p_core_cpu_set_ids: Vec<u32>,
    /// Single CPU Set ID reserved exclusively for worker #0 (the STT thread itself).
    pub primary_worker_cpu_set_id: Option<u32>,
    /// Recommended compute-bound thread count for `encoder.ort` / `frontend.model.ort`.
    pub encoder_threads: usize,
    /// Recommended memory-bandwidth-bound thread count for `decoder_kv.ort`.
    pub decoder_threads: usize,
    /// Highest `EfficiencyClass` observed (`0` on homogeneous CPUs).
    pub max_efficiency_class: u8,
    /// True when heterogeneous efficiency classes exist (e.g. Intel P+E, AMD Zen 4/5 + 4c/5c).
    pub is_hybrid: bool,
    /// True when thread pinning inside a single LLC/P-core domain should be enforced.
    pub should_pin_llc: bool,
}

/// Structured ONNX Runtime thread pool configuration derived from LLC-domain discovery.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrtThreadConfig {
    pub encoder_threads: usize,
    pub decoder_threads: usize,
    pub encoder_affinities: Option<String>,
    pub decoder_affinities: Option<String>,
    pub primary_cpu_set_id: Option<u32>,
    pub p_core_cpu_set_ids: Vec<u32>,
}

static TOPOLOGY: OnceLock<CpuTopology> = OnceLock::new();

/// Computes the 1-based ONNX Runtime logical processor affinity ID required on Windows:
/// Group 0 uses `1..=64`, Group 1 uses `65..=128`, etc.
#[must_use]
pub const fn ort_affinity_id(group: u16, logical_index: u8) -> u32 {
    (group as u32) * 64 + (logical_index as u32) + 1
}

/// Queries and caches Windows LLC-domain CPU topology (`GetSystemCpuSetInformation`).
#[must_use]
pub fn cpu_topology() -> &'static CpuTopology {
    TOPOLOGY.get_or_init(detect_cpu_topology)
}

fn select_best_llc_topology(entries: &[RawCpuSetEntry]) -> Option<CpuTopology> {
    if entries.is_empty() {
        return None;
    }

    let max_global_eff = entries
        .iter()
        .map(|e| e.efficiency_class)
        .max()
        .unwrap_or(0);
    let min_global_eff = entries
        .iter()
        .map(|e| e.efficiency_class)
        .min()
        .unwrap_or(0);
    let is_hybrid = max_global_eff > min_global_eff;

    // Group all entries into LLC domains keyed by (NumaNodeIndex, LastLevelCacheIndex).
    let mut domains: BTreeMap<(u8, u8), Vec<RawCpuSetEntry>> = BTreeMap::new();
    for &entry in entries {
        domains
            .entry((entry.numa_node, entry.llc_index))
            .or_default()
            .push(entry);
    }
    let llc_domain_count = domains.len();

    // Score each LLC domain:
    // 1. Highest max(EfficiencyClass) (picks P-cores on Intel Hybrid / Zen 4/5 over 4c/5c)
    // 2. Highest max(SchedulingClass) (picks fast / 3D V-Cache CCD on Ryzen X3D)
    // 3. Largest physical core count inside the domain
    // 4. Deterministic tie-break on lowest (numa, llc)
    let mut best_key: Option<(u8, u8)> = None;
    let mut best_score = (0u8, 0u8, 0usize);
    for (&key, dom_entries) in &domains {
        let dom_max_eff = dom_entries
            .iter()
            .map(|e| e.efficiency_class)
            .max()
            .unwrap_or(0);
        // Restrict scoring to the highest-efficiency cores inside this domain.
        let mut phys_cores = BTreeSet::new();
        let mut dom_max_sched = 0u8;
        for e in dom_entries {
            if e.efficiency_class == dom_max_eff {
                phys_cores.insert((e.group, e.core_index));
                dom_max_sched = dom_max_sched.max(e.scheduling_class);
            }
        }
        let score = (dom_max_eff, dom_max_sched, phys_cores.len());
        if best_key.is_none() || score > best_score {
            best_score = score;
            best_key = Some(key);
        }
    }

    let chosen_key = best_key?;
    let mut chosen: Vec<RawCpuSetEntry> = domains
        .get(&chosen_key)?
        .iter()
        .copied()
        .filter(|e| e.efficiency_class == best_score.0)
        .collect();
    // Deterministic ordering: group, core, highest scheduling class first, logical index.
    chosen.sort_by_key(|e| {
        (
            e.group,
            e.core_index,
            std::cmp::Reverse(e.scheduling_class),
            e.logical_index,
        )
    });

    if chosen.is_empty() {
        return None;
    }

    let mut seen_cores = BTreeSet::new();
    let mut primary_entries = Vec::new();
    let mut all_logical_ids = Vec::with_capacity(chosen.len());
    let mut cpu_set_ids = Vec::with_capacity(chosen.len());

    for &e in &chosen {
        all_logical_ids.push(u32::from(e.logical_index));
        cpu_set_ids.push(e.id);
        if seen_cores.insert((e.group, e.core_index)) {
            primary_entries.push(e);
        }
    }

    let primary_logical_ids: Vec<u32> = primary_entries
        .iter()
        .map(|e| u32::from(e.logical_index))
        .collect();
    let phys_count = primary_entries.len().max(1);

    // Build ORT pool:
    // - On 2P-core ultrabooks with SMT (e.g. i5-1235U/1335U -> 2 phys, 4 logical), use up to 4
    //   logical threads so compute-bound encoder GEMMs aren't starved at 2 threads.
    // - Otherwise prefer 1 thread per physical core inside the selected LLC domain, clamped [1, 8].
    let use_smt_pool = phys_count <= 2 && chosen.len() > phys_count;
    let pool_entries: Vec<RawCpuSetEntry> = if use_smt_pool {
        // Order primary threads first (so worker 0..phys_count hit distinct physical cores),
        // then append SMT siblings cleanly.
        let mut ordered = primary_entries.clone();
        let primary_ids: BTreeSet<u32> = primary_entries.iter().map(|e| e.id).collect();
        for &e in &chosen {
            if !primary_ids.contains(&e.id) {
                ordered.push(e);
            }
        }
        ordered.truncate(4);
        ordered
    } else {
        primary_entries.into_iter().take(8).collect()
    };

    let encoder_threads = pool_entries.len().clamp(1, 8);
    let decoder_threads = encoder_threads.min(4);
    let ort_pool_affinity_ids: Vec<u32> = pool_entries
        .iter()
        .map(|e| ort_affinity_id(e.group, e.logical_index))
        .collect();
    let primary_worker_cpu_set_id = pool_entries.first().map(|e| e.id);

    // Pin whenever the CPU is hybrid, multi-LLC (dual-CCD / ARM L2 clusters), or we selected
    // a strict subset of logical CPUs (e.g. skipping SMT siblings).
    let should_pin_llc = encoder_threads >= 2
        && (is_hybrid || llc_domain_count > 1 || entries.len() > encoder_threads);

    Some(CpuTopology {
        total_logical_cpus: entries.len(),
        llc_domain_count,
        p_core_physical_count: phys_count,
        p_core_logical_ids: all_logical_ids,
        p_core_primary_logical_ids: primary_logical_ids,
        ort_pool_affinity_ids,
        p_core_cpu_set_ids: cpu_set_ids,
        primary_worker_cpu_set_id,
        encoder_threads,
        decoder_threads,
        max_efficiency_class: max_global_eff,
        is_hybrid,
        should_pin_llc,
    })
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
            // SAFETY: `SchedulingClass` shares the union slot with `Reserved` per Win32 docs.
            let scheduling_class = unsafe { cs.Anonymous2.SchedulingClass };
            entries.push(RawCpuSetEntry {
                id: cs.Id,
                group: cs.Group,
                logical_index: cs.LogicalProcessorIndex,
                core_index: cs.CoreIndex,
                llc_index: cs.LastLevelCacheIndex,
                numa_node: cs.NumaNodeIndex,
                efficiency_class: cs.EfficiencyClass,
                scheduling_class,
            });
        }
        offset += entry_size;
    }

    select_best_llc_topology(&entries).unwrap_or_else(fallback_topology)
}

fn fallback_topology() -> CpuTopology {
    let total = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);
    let ids: Vec<u32> = (0..total as u32).collect();
    let ort_ids: Vec<u32> = (1..=(total.min(8) as u32)).collect();
    let encoder_threads = total.clamp(1, 8);
    CpuTopology {
        total_logical_cpus: total,
        llc_domain_count: 1,
        p_core_physical_count: total,
        p_core_logical_ids: ids.clone(),
        p_core_primary_logical_ids: ids,
        ort_pool_affinity_ids: ort_ids,
        p_core_cpu_set_ids: Vec::new(),
        primary_worker_cpu_set_id: None,
        encoder_threads,
        decoder_threads: encoder_threads.min(4),
        max_efficiency_class: 0,
        is_hybrid: false,
        should_pin_llc: false,
    }
}

/// Hints the Windows scheduler to run the calling thread on the selected high-performance LLC
/// domain (used by non-audio burst workers such as capture/UIA/OCR).
pub fn pin_current_thread_to_p_cores(above_normal_priority: bool) {
    let topo = cpu_topology();
    if topo.should_pin_llc && !topo.p_core_cpu_set_ids.is_empty() {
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

/// Pins the calling thread exclusively to a single Windows CPU Set ID (worker #0 of the ORT pool)
/// so ORT intra-op workers `1..n` never collide with the calling thread while spinning.
pub fn pin_current_thread_to_single_cpu_set(cpu_set_id: Option<u32>, above_normal_priority: bool) {
    if let Some(id) = cpu_set_id {
        let single = [id];
        // SAFETY: Valid current thread pseudo-handle and single-element stack slice.
        unsafe {
            let _ = SetThreadSelectedCpuSets(GetCurrentThread(), &single);
        }
    }
    if above_normal_priority {
        // SAFETY: Valid current thread pseudo-handle.
        unsafe {
            let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL);
        }
    }
}

/// Pins the calling STT worker thread exclusively to `pool[0]`'s single CPU Set ID.
pub fn pin_current_thread_to_primary_p_core(above_normal_priority: bool) {
    let topo = cpu_topology();
    if topo.should_pin_llc {
        pin_current_thread_to_single_cpu_set(topo.primary_worker_cpu_set_id, above_normal_priority);
    } else if above_normal_priority {
        // SAFETY: Valid current thread pseudo-handle.
        unsafe {
            let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL);
        }
    }
}

fn format_affinities(ids: &[u32], count: usize) -> Option<String> {
    if count <= 1 || ids.len() < count {
        return None;
    }
    // Worker #0 is the calling thread (pinned exclusively to pool[0]); workers 1..count take 1..count.
    let s = ids[1..count]
        .iter()
        .map(u32::to_string)
        .collect::<Vec<_>>()
        .join(";");
    (!s.is_empty()).then_some(s)
}

/// Computes LLC-local ONNX Runtime encoder and decoder thread configs with **1-based** Windows
/// processor IDs (`group * 64 + logical_index + 1`).
#[must_use]
pub fn ort_llc_thread_config() -> OrtThreadConfig {
    let topo = cpu_topology();
    let enc_aff = if topo.should_pin_llc {
        format_affinities(&topo.ort_pool_affinity_ids, topo.encoder_threads)
    } else {
        None
    };
    let dec_aff = if topo.should_pin_llc {
        format_affinities(&topo.ort_pool_affinity_ids, topo.decoder_threads)
    } else {
        None
    };
    OrtThreadConfig {
        encoder_threads: topo.encoder_threads,
        decoder_threads: topo.decoder_threads,
        encoder_affinities: enc_aff,
        decoder_affinities: dec_aff,
        primary_cpu_set_id: topo
            .should_pin_llc
            .then_some(topo.primary_worker_cpu_set_id)
            .flatten(),
        p_core_cpu_set_ids: topo.p_core_cpu_set_ids.clone(),
    }
}

/// Backward-compatible wrapper returning `(encoder_threads, 1-based intra_op_thread_affinities)`.
#[must_use]
pub fn ort_p_core_thread_config() -> (usize, Option<String>) {
    let cfg = ort_llc_thread_config();
    (cfg.encoder_threads, cfg.encoder_affinities)
}

/// Queries total and currently available physical RAM in bytes via `GlobalMemoryStatusEx`.
#[must_use]
pub fn physical_memory_bytes() -> Option<(u64, u64)> {
    let mut status = MEMORYSTATUSEX {
        dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // SAFETY: `status.dwLength` is initialized to the exact struct size.
    unsafe { GlobalMemoryStatusEx(&mut status) }.ok()?;
    Some((status.ullTotalPhys, status.ullAvailPhys))
}

/// Reads the host CPU marketing brand string from the Windows registry.
#[must_use]
pub fn cpu_brand_string() -> String {
    let mut size: u32 = 0;
    // SAFETY: Querying required byte size for `ProcessorNameString`.
    let rc = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!("HARDWARE\\DESCRIPTION\\System\\CentralProcessor\\0"),
            w!("ProcessorNameString"),
            RRF_RT_REG_SZ,
            None,
            None,
            Some(&mut size),
        )
    };
    if rc != ERROR_SUCCESS || size == 0 {
        return std::env::consts::ARCH.to_string();
    }
    let u16_len = (size as usize).div_ceil(2);
    let mut buf = vec![0u16; u16_len];
    let mut actual_size = size;
    // SAFETY: `buf` holds at least `actual_size` bytes.
    let rc = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!("HARDWARE\\DESCRIPTION\\System\\CentralProcessor\\0"),
            w!("ProcessorNameString"),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut actual_size),
        )
    };
    if rc != ERROR_SUCCESS {
        return std::env::consts::ARCH.to_string();
    }
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    let name = String::from_utf16_lossy(&buf[..end]).trim().to_string();
    if name.is_empty() {
        std::env::consts::ARCH.to_string()
    } else {
        name
    }
}

/// Detects runtime SIMD/quantization ISA capabilities relevant to ONNX Runtime MLAS kernels.
#[must_use]
pub fn detect_cpu_isa_features() -> Vec<&'static str> {
    #[allow(unused_mut)]
    let mut feats = Vec::new();
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if std::arch::is_x86_feature_detected!("avx512vnni") {
            feats.push("avx512vnni");
        }
        if std::arch::is_x86_feature_detected!("avx512f") {
            feats.push("avx512f");
        }
        if std::arch::is_x86_feature_detected!("avx2") {
            feats.push("avx2");
        }
        if std::arch::is_x86_feature_detected!("fma") {
            feats.push("fma");
        }
    }
    #[cfg(target_arch = "aarch64")]
    {
        if std::arch::is_aarch64_feature_detected!("dotprod") {
            feats.push("dotprod");
        }
        if std::arch::is_aarch64_feature_detected!("i8mm") {
            feats.push("i8mm");
        }
        if std::arch::is_aarch64_feature_detected!("neon") {
            feats.push("neon");
        }
    }
    feats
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

    #[allow(clippy::too_many_arguments)]
    fn mk(
        id: u32,
        group: u16,
        lp: u8,
        core: u8,
        llc: u8,
        numa: u8,
        eff: u8,
        sched: u8,
    ) -> RawCpuSetEntry {
        RawCpuSetEntry {
            id,
            group,
            logical_index: lp,
            core_index: core,
            llc_index: llc,
            numa_node: numa,
            efficiency_class: eff,
            scheduling_class: sched,
        }
    }

    #[test]
    fn ort_affinity_id_is_one_based_across_groups() {
        assert_eq!(ort_affinity_id(0, 0), 1);
        assert_eq!(ort_affinity_id(0, 1), 2);
        assert_eq!(ort_affinity_id(0, 10), 11);
        assert_eq!(ort_affinity_id(0, 13), 14);
        assert_eq!(ort_affinity_id(0, 63), 64);
        assert_eq!(ort_affinity_id(1, 0), 65);
    }

    #[test]
    fn intel_hybrid_255h_selects_one_based_p_cores_and_splits_decoder_threads() {
        // Core Ultra 7 255H: P-cores at [0, 1, 10, 11, 12, 13] eff=1; E-cores eff=0
        let entries = vec![
            mk(256, 0, 0, 0, 0, 0, 1, 2),
            mk(257, 0, 1, 1, 0, 0, 1, 2),
            mk(258, 0, 2, 2, 0, 0, 0, 1),
            mk(265, 0, 9, 9, 0, 0, 0, 1),
            mk(266, 0, 10, 10, 0, 0, 1, 2),
            mk(267, 0, 11, 11, 0, 0, 1, 2),
            mk(268, 0, 12, 12, 0, 0, 1, 2),
            mk(269, 0, 13, 13, 0, 0, 1, 2),
        ];
        let Some(topo) = select_best_llc_topology(&entries) else {
            panic!("expected Intel hybrid topology");
        };
        assert!(topo.is_hybrid);
        assert!(topo.should_pin_llc);
        assert_eq!(topo.encoder_threads, 6);
        assert_eq!(topo.decoder_threads, 4);
        assert_eq!(topo.ort_pool_affinity_ids, vec![1, 2, 11, 12, 13, 14]);
        assert_eq!(
            format_affinities(&topo.ort_pool_affinity_ids, 6).as_deref(),
            Some("2;11;12;13;14")
        );
        assert_eq!(
            format_affinities(&topo.ort_pool_affinity_ids, 4).as_deref(),
            Some("2;11;12")
        );
        assert_eq!(topo.primary_worker_cpu_set_id, Some(256));
    }

    #[test]
    fn dual_ccd_x3d_pins_to_single_highest_sched_llc_domain() {
        let mut entries = Vec::new();
        // CCD 0 (standard, llc=0, sched=1)
        for i in 0..8u8 {
            entries.push(mk(100 + u32::from(i), 0, i, i, 0, 0, 0, 1));
        }
        // CCD 1 (V-Cache / faster sched=2, llc=1)
        for i in 8..16u8 {
            entries.push(mk(100 + u32::from(i), 0, i, i, 1, 0, 0, 2));
        }
        let Some(topo) = select_best_llc_topology(&entries) else {
            panic!("expected dual-CCD topology");
        };
        assert!(!topo.is_hybrid);
        assert_eq!(topo.llc_domain_count, 2);
        assert!(topo.should_pin_llc);
        assert_eq!(
            topo.ort_pool_affinity_ids,
            vec![9, 10, 11, 12, 13, 14, 15, 16]
        );
        assert_eq!(topo.decoder_threads, 4);
    }

    #[test]
    fn two_p_core_smt_ultrabook_uses_four_logical_threads() {
        let entries = vec![
            mk(1, 0, 0, 0, 0, 0, 1, 2),
            mk(2, 0, 1, 0, 0, 0, 1, 2),
            mk(3, 0, 2, 1, 0, 0, 1, 2),
            mk(4, 0, 3, 1, 0, 0, 1, 2),
            mk(5, 0, 4, 2, 0, 0, 0, 1),
            mk(6, 0, 5, 3, 0, 0, 0, 1),
        ];
        let Some(topo) = select_best_llc_topology(&entries) else {
            panic!("expected 2P+SMT topology");
        };
        assert_eq!(topo.p_core_physical_count, 2);
        assert_eq!(topo.encoder_threads, 4);
        assert_eq!(topo.decoder_threads, 4);
        // Primary cores first (0, 2), then SMT siblings (1, 3), 1-based!
        assert_eq!(topo.ort_pool_affinity_ids, vec![1, 3, 2, 4]);
    }

    #[test]
    fn cpu_topology_and_high_res_timer_work() {
        let topo = cpu_topology();
        eprintln!("CPU_TOPOLOGY: {topo:?}");
        eprintln!("ORT_LLC_CFG: {:?}", ort_llc_thread_config());
        eprintln!("CPU_BRAND: {}", cpu_brand_string());
        eprintln!("ISA: {:?}", detect_cpu_isa_features());
        eprintln!("RAM: {:?}", physical_memory_bytes());
        assert!(topo.total_logical_cpus >= 1);
        assert!(topo.p_core_physical_count >= 1);
        assert!(!topo.p_core_logical_ids.is_empty());
        assert!(physical_memory_bytes().is_some_and(|(t, _)| t > 0));

        let timer = HighResTimer::new();
        let t0 = std::time::Instant::now();
        timer.sleep(Duration::from_millis(2));
        let elapsed = t0.elapsed();
        eprintln!("HIGH_RES_TIMER_2MS: {}us", elapsed.as_micros());
        assert!(elapsed < Duration::from_millis(12), "elapsed={elapsed:?}");
    }
}
