//! System resource monitoring for termide.
//!
//! Provides CPU, memory, and network usage information.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;
use sysinfo::{
    CpuRefreshKind, MemoryRefreshKind, Networks, ProcessRefreshKind, RefreshKind, System,
    UpdateKind,
};

mod collected;
mod disk;
mod format;
mod net_processes;

use collected::Collected;
pub use disk::{browsable_mount_points, get_all_disk_space_info, get_disk_space_info};
pub use format::{format_bytes, format_net_speed, DiskSpaceInfoExt};

#[cfg(unix)]
use std::path::Path;

/// System resource statistics.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemStats {
    /// CPU usage percentage (0-100).
    pub cpu_usage: f32,
    /// Memory usage in bytes.
    pub memory_used: u64,
    /// Total memory in bytes.
    pub memory_total: u64,
}

impl SystemStats {
    /// Get memory usage as percentage.
    pub fn memory_percent(&self) -> f32 {
        if self.memory_total == 0 {
            0.0
        } else {
            (self.memory_used as f32 / self.memory_total as f32) * 100.0
        }
    }
}

/// RAM unit for formatting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RamUnit {
    Gigabytes,
    Megabytes,
}

/// Format used/total RAM bytes as "used/total" in whole units.
///
/// Gigabytes from 2 GiB of total RAM up; below that whole gigabytes are too
/// coarse (a 1 GB board would read "0/1"), so megabytes.
pub fn format_ram_bytes(used: u64, total: u64) -> (String, RamUnit) {
    let (divisor, unit) = if total as f64 >= 2.0 * BYTES_PER_GB {
        (BYTES_PER_GB, RamUnit::Gigabytes)
    } else {
        (BYTES_PER_MB, RamUnit::Megabytes)
    };
    let used = (used as f64 / divisor).round() as u64;
    let total = (total as f64 / divisor).round() as u64;
    (format!("{used}/{total}"), unit)
}

/// What the menu bar shows of the system's resources, in the units it shows
/// them in: two equal readouts draw the same indicators, so a new sample
/// needs a redraw only when its readout differs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Readout {
    cpu_percent: u8,
    /// Picks the RAM indicator's colour.
    ram_percent: u8,
    ram: (String, RamUnit),
    net_down: String,
    net_up: String,
    battery: Option<BatteryInfo>,
}

impl Readout {
    /// The readout of one sample: CPU load in percent, RAM used and total
    /// in bytes, network rates in bytes per second.
    pub fn of(
        cpu_usage: f32,
        memory_used: u64,
        memory_total: u64,
        net_down_rate: u64,
        net_up_rate: u64,
        battery: Option<BatteryInfo>,
    ) -> Self {
        let ram_percent = if memory_total > 0 {
            ((memory_used as f64 / memory_total as f64) * 100.0).round() as u8
        } else {
            0
        };
        Self {
            cpu_percent: cpu_usage.round() as u8,
            ram_percent,
            ram: format_ram_bytes(memory_used, memory_total),
            net_down: format_net_speed(net_down_rate),
            net_up: format_net_speed(net_up_rate),
            battery,
        }
    }
}

/// Battery information.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BatteryInfo {
    /// State of charge, percentage in 0..=100.
    pub percent: u8,
    /// Whether AC power is connected (charging or full).
    pub charging: bool,
}

/// Read battery information from the first available battery.
/// Returns `None` if no battery is present or the platform backend fails.
pub fn get_battery_info() -> Option<BatteryInfo> {
    use starship_battery::{Manager, State};
    let manager = Manager::new().ok()?;
    let mut batteries = manager.batteries().ok()?;
    let battery = batteries.next()?.ok()?;
    let percent = (battery.state_of_charge().value * 100.0)
        .round()
        .clamp(0.0, 100.0) as u8;
    let charging = !matches!(battery.state(), State::Discharging);
    Some(BatteryInfo { percent, charging })
}

/// Network throughput state.
struct NetworkState {
    networks: Networks,
    download_rate: u64,
    upload_rate: u64,
    last_refresh: Instant,
}

#[cfg(unix)]
struct MountCacheEntry {
    canonical_path: std::path::PathBuf,
    device: Option<String>,
    fs_type: Option<String>,
}

#[derive(Clone)]
struct ProcessCacheEntry {
    cpu_top: Vec<ProcessInfo>,
    mem_top: Vec<ProcessInfo>,
}

/// System monitor for tracking resource usage.
pub struct SystemMonitor {
    system: Arc<Mutex<System>>,
    net_state: Mutex<NetworkState>,
    /// The battery, `None` inside when there is none, read on a worker: the
    /// platform's power service answers in its own time.
    battery: Collected<Option<BatteryInfo>>,
    /// The readout as of the last [`Self::update`].
    shown: Option<Readout>,
    /// Network process list, collected on a worker at most every
    /// `NET_PROCESS_CACHE_TTL`.
    net_processes: Collected<Vec<NetworkProcessInfo>>,
    /// Cached mount-device resolution. The mount table rarely changes.
    #[cfg(unix)]
    mount_cache: Mutex<(Option<MountCacheEntry>, Instant)>,
    /// Process lists for the CPU/RAM windows, collected on a worker.
    processes: Collected<ProcessCacheEntry>,
    /// The worker's own `System`: a process scan holds it for a while, and
    /// the menu bar reads `system` on every frame.
    process_system: Arc<Mutex<System>>,
    /// All disks for the Disk window, collected on a worker: `statvfs` of a
    /// dead network mount does not return.
    all_disks: Collected<Vec<DiskSpaceInfo>>,
    /// How many readings have landed, for [`Self::collections`].
    landed: Arc<AtomicU64>,
}

/// How often the cached battery reading is refreshed.
const BATTERY_REFRESH: std::time::Duration = std::time::Duration::from_secs(5);

/// How often the mount table cache is refreshed.
#[cfg(unix)]
const MOUNT_CACHE_TTL: std::time::Duration = std::time::Duration::from_secs(30);

/// How often the cached process lists are refreshed.
const PROCESS_CACHE_TTL: std::time::Duration = std::time::Duration::from_secs(2);

/// How often the cached network process list is refreshed.
const NET_PROCESS_CACHE_TTL: std::time::Duration = std::time::Duration::from_secs(3);

/// How often the cached all-disk list is refreshed.
const ALL_DISK_CACHE_TTL: std::time::Duration = std::time::Duration::from_secs(5);

// Manual Debug impl because Networks doesn't implement Debug
impl std::fmt::Debug for SystemMonitor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SystemMonitor")
            .field("system", &self.system)
            .finish_non_exhaustive()
    }
}

impl Default for SystemMonitor {
    fn default() -> Self {
        Self::new()
    }
}

/// Bytes per gigabyte.
pub(crate) const BYTES_PER_GB: f64 = 1_073_741_824.0;
/// Bytes per megabyte.
const BYTES_PER_MB: f64 = 1_048_576.0;

impl SystemMonitor {
    /// Create a new system monitor.
    pub fn new() -> Self {
        let refresh_kind = Self::refresh_kind();

        let mut system = System::new_with_specifics(refresh_kind);
        system.refresh_specifics(refresh_kind);

        let networks = Networks::new_with_refreshed_list();
        let landed = Arc::new(AtomicU64::new(0));

        Self {
            system: Arc::new(Mutex::new(system)),
            net_state: Mutex::new(NetworkState {
                networks,
                download_rate: 0,
                upload_rate: 0,
                last_refresh: Instant::now(),
            }),
            // Counted apart: a battery reading is no news to the windows
            // that watch `landed`.
            battery: Collected::new(BATTERY_REFRESH, Arc::new(AtomicU64::new(0))),
            shown: None,
            #[cfg(unix)]
            mount_cache: Mutex::new((
                None,
                Instant::now()
                    .checked_sub(MOUNT_CACHE_TTL)
                    .unwrap_or_else(Instant::now),
            )),
            net_processes: Collected::new(NET_PROCESS_CACHE_TTL, Arc::clone(&landed)),
            processes: Collected::new(PROCESS_CACHE_TTL, Arc::clone(&landed)),
            // The CPU list is what process usage is normalised by.
            process_system: Arc::new(Mutex::new(System::new_with_specifics(
                RefreshKind::new().with_cpu(CpuRefreshKind::new()),
            ))),
            all_disks: Collected::new(ALL_DISK_CACHE_TTL, Arc::clone(&landed)),
            landed,
        }
    }

    /// The battery as last read, `None` until the first reading lands. Older
    /// than `BATTERY_REFRESH`, a worker reads it again.
    ///
    /// Intended for the hot path (status bar / menu render). Use
    /// [`get_battery_info`] directly for a forced read.
    pub fn battery_cached(&self) -> Option<BatteryInfo> {
        self.battery.get(get_battery_info).flatten()
    }

    /// Get refresh kind configuration.
    fn refresh_kind() -> RefreshKind {
        RefreshKind::new()
            .with_cpu(CpuRefreshKind::new().with_cpu_usage())
            .with_memory(MemoryRefreshKind::new().with_ram())
    }

    /// Execute a function with locked system, returning default on lock failure.
    fn with_system<T: Default>(&self, f: impl FnOnce(&System) -> T) -> T {
        self.system.lock().map(|sys| f(&sys)).unwrap_or_default()
    }

    /// Refresh system information.
    pub fn refresh(&self) {
        if let Ok(mut sys) = self.system.lock() {
            sys.refresh_specifics(Self::refresh_kind());
        }
        self.refresh_networks();
    }

    /// Refresh network statistics and compute throughput rates.
    fn refresh_networks(&self) {
        if let Ok(mut state) = self.net_state.lock() {
            let elapsed = state.last_refresh.elapsed();
            let elapsed_secs = elapsed.as_secs_f64();

            state.networks.refresh();

            let mut total_rx: u64 = 0;
            let mut total_tx: u64 = 0;
            for (_name, data) in &state.networks {
                total_rx += data.received();
                total_tx += data.transmitted();
            }

            if elapsed_secs > 0.0 {
                state.download_rate = (total_rx as f64 / elapsed_secs) as u64;
                state.upload_rate = (total_tx as f64 / elapsed_secs) as u64;
            }

            state.last_refresh = Instant::now();
        }
    }

    /// Take a new sample; whether the menu bar shows something else for it
    /// than for the last one.
    pub fn update(&mut self) -> bool {
        self.refresh();
        self.readout_moved()
    }

    /// Whether the readout differs from the last one looked at here, rather
    /// than from one taken just before the sample: the battery lands between
    /// samples, and would be in both.
    fn readout_moved(&mut self) -> bool {
        let readout = Some(self.readout());
        let moved = readout != self.shown;
        self.shown = readout;
        moved
    }

    /// Get current system stats.
    pub fn stats(&self) -> SystemStats {
        self.with_system(|sys| SystemStats {
            cpu_usage: sys.global_cpu_usage(),
            memory_used: sys.used_memory(),
            memory_total: sys.total_memory(),
        })
    }

    /// What the menu bar shows of the current sample.
    pub fn readout(&self) -> Readout {
        let stats = self.stats();
        Readout::of(
            stats.cpu_usage,
            stats.memory_used,
            stats.memory_total,
            self.net_download_rate(),
            self.net_upload_rate(),
            self.battery_cached(),
        )
    }

    /// Get CPU usage as integer percentage (0-100).
    pub fn cpu_usage(&self) -> u8 {
        self.with_system(|sys| sys.global_cpu_usage().round() as u8)
    }

    /// Get memory usage percentage.
    pub fn memory_percent(&self) -> f32 {
        self.stats().memory_percent()
    }

    /// Get RAM usage as integer percentage (0-100).
    pub fn ram_usage_percent(&self) -> u8 {
        self.with_system(|sys| {
            let used = sys.used_memory();
            let total = sys.total_memory();
            if total > 0 {
                ((used as f64 / total as f64) * 100.0).round() as u8
            } else {
                0
            }
        })
    }

    /// Format RAM info with automatic unit selection.
    pub fn format_ram(&self) -> (String, RamUnit) {
        let (used, total) = self.with_system(|sys| (sys.used_memory(), sys.total_memory()));
        format_ram_bytes(used, total)
    }

    /// Get network download rate in bytes per second.
    pub fn net_download_rate(&self) -> u64 {
        self.net_state.lock().map(|s| s.download_rate).unwrap_or(0)
    }

    /// Get network upload rate in bytes per second.
    pub fn net_upload_rate(&self) -> u64 {
        self.net_state.lock().map(|s| s.upload_rate).unwrap_or(0)
    }

    /// Get top N processes by CPU usage, grouped by binary name.
    ///
    /// Performs an on-demand process refresh (not part of periodic refresh).
    pub fn top_cpu_processes(&self, n: usize) -> Vec<ProcessInfo> {
        collect_processes(&self.process_system, n).cpu_top
    }

    /// Get top N processes by memory usage, grouped by binary name.
    ///
    /// Performs an on-demand process refresh (not part of periodic refresh).
    pub fn top_memory_processes(&self, n: usize) -> Vec<ProcessInfo> {
        collect_processes(&self.process_system, n).mem_top
    }

    /// Top N processes by CPU and by memory, as last collected; `None`
    /// until the first collection lands. Older than `PROCESS_CACHE_TTL`, a
    /// worker collects them again: this never waits for the scan.
    pub fn top_processes_cached(&self, n: usize) -> Option<(Vec<ProcessInfo>, Vec<ProcessInfo>)> {
        let system = Arc::clone(&self.process_system);
        self.processes
            .get(move || collect_processes(&system, n))
            .map(|entry| (entry.cpu_top, entry.mem_top))
    }

    /// Top N processes by network activity, as last collected; `None` until
    /// the first collection lands. Older than `NET_PROCESS_CACHE_TTL`, a
    /// worker collects them again: this never waits for `lsof`.
    pub fn top_network_processes_cached(&self, n: usize) -> Option<Vec<NetworkProcessInfo>> {
        self.net_processes.get(move || {
            let mut result = net_processes::collect();
            result.sort_by_key(|p| std::cmp::Reverse(p.connections));
            result.truncate(n);
            result
        })
    }

    /// How many collections have landed: a window showing them draws again
    /// when it changes.
    pub fn collections(&self) -> u64 {
        self.landed.load(Ordering::Relaxed)
    }

    /// Get disk space info with cached mount-device resolution.
    ///
    /// Same as `get_disk_space_info()` but avoids re-reading the mount table
    /// and calling `canonicalize()` on every mount entry when the path hasn't
    /// changed and the cache is fresh.
    #[cfg(unix)]
    pub fn get_disk_space_info_cached(&self, path: &Path) -> Option<DiskSpaceInfo> {
        let canonical = dunce::canonicalize(path).ok()?;

        let (device, fs_type) = {
            let mut guard = match self.mount_cache.lock() {
                Ok(g) => g,
                Err(poisoned) => poisoned.into_inner(),
            };
            let needs_refresh = guard.1.elapsed() >= MOUNT_CACHE_TTL
                || guard
                    .0
                    .as_ref()
                    .is_none_or(|e| e.canonical_path != canonical);
            if needs_refresh {
                let mount = disk::resolve_mount_for_path(path);
                let device = mount.as_ref().map(|m| m.device.clone());
                let fs_type = mount.and_then(|m| m.fs_type);
                *guard = (
                    Some(MountCacheEntry {
                        canonical_path: canonical,
                        device: device.clone(),
                        fs_type: fs_type.clone(),
                    }),
                    Instant::now(),
                );
                (device, fs_type)
            } else {
                let entry = guard
                    .0
                    .as_ref()
                    .expect("a cache that needs no refresh has an entry");
                (entry.device.clone(), entry.fs_type.clone())
            }
        };

        let (available, total) = disk::statvfs_bytes(path)?;

        Some(DiskSpaceInfo {
            device,
            fs_type,
            available,
            total,
        })
    }

    /// Windows fallback: no mount table to cache, so just call the
    /// underlying `get_disk_space_info()` directly. Mirrors the cfg-gating
    /// of the free function below.
    #[cfg(windows)]
    pub fn get_disk_space_info_cached(&self, path: &std::path::Path) -> Option<DiskSpaceInfo> {
        get_disk_space_info(path)
    }

    /// All disks as last collected; `None` until the first collection
    /// lands. Older than `ALL_DISK_CACHE_TTL`, a worker collects them again.
    pub fn get_all_disk_space_info_cached(&self) -> Option<Vec<DiskSpaceInfo>> {
        self.all_disks.get(get_all_disk_space_info)
    }
}

/// Refresh the processes of `system` and group them by name: the top N by
/// CPU and by memory.
fn collect_processes(system: &Mutex<System>, n: usize) -> ProcessCacheEntry {
    let Ok(mut sys) = system.lock() else {
        return ProcessCacheEntry {
            cpu_top: Vec::new(),
            mem_top: Vec::new(),
        };
    };

    // One-shot process refresh with CPU, memory, and exe path (to filter kernel threads)
    let process_refresh = ProcessRefreshKind::new()
        .with_cpu()
        .with_memory()
        .with_exe(UpdateKind::OnlyIfNotSet);
    sys.refresh_processes_specifics(sysinfo::ProcessesToUpdate::All, process_refresh);

    // Normalize CPU usage to total system capacity (0-100%)
    let num_cpus = sys.cpus().len().max(1) as f32;
    let processes: Vec<(String, f32, u64)> = sys
        .processes()
        .values()
        // Skip threads (they share memory with the main process) and
        // kernel threads (no executable on disk)
        .filter(|p| p.thread_kind().is_none())
        .filter(|p| p.exe().is_some_and(|e| !e.as_os_str().is_empty()))
        .map(|p| {
            (
                p.name().to_string_lossy().into_owned(),
                p.cpu_usage() / num_cpus,
                p.memory(),
            )
        })
        .filter(|(name, _, _)| !name.is_empty())
        .collect();
    drop(sys);
    ProcessCacheEntry {
        cpu_top: group_processes(&processes, n, |p| p.cpu_percent, true),
        mem_top: group_processes(&processes, n, |p| p.memory_bytes as f32, false),
    }
}

/// Group `(name, cpu, memory)` samples by name and keep the top N by
/// `sort_key`. CPU sums across a group when `is_cpu`, else is its maximum.
fn group_processes(
    processes: &[(String, f32, u64)],
    n: usize,
    sort_key: impl Fn(&ProcessInfo) -> f32,
    is_cpu: bool,
) -> Vec<ProcessInfo> {
    let mut grouped: HashMap<&str, ProcessInfo> = HashMap::new();
    for (name, cpu, mem) in processes {
        let entry = grouped.entry(name).or_insert_with(|| ProcessInfo {
            name: name.clone(),
            cpu_percent: 0.0,
            memory_bytes: 0,
            count: 0,
        });
        if is_cpu {
            entry.cpu_percent += cpu;
        } else {
            entry.cpu_percent = entry.cpu_percent.max(*cpu);
        }
        entry.memory_bytes += mem;
        entry.count += 1;
    }

    let mut processes: Vec<ProcessInfo> = grouped.into_values().collect();
    processes.sort_by(|a, b| {
        sort_key(b)
            .partial_cmp(&sort_key(a))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    processes.truncate(n);
    processes
}

/// Network activity information for a process or group of processes with the same name.
#[derive(Debug, Clone)]
pub struct NetworkProcessInfo {
    /// Process binary name.
    pub name: String,
    /// Sorted listening TCP ports.
    pub listening_ports: Vec<u16>,
    /// Number of established TCP connections.
    pub connections: usize,
}

/// Information about a process (or group of processes with the same name).
#[derive(Debug, Clone)]
pub struct ProcessInfo {
    /// Process binary name.
    pub name: String,
    /// CPU usage percentage (summed across all processes with this name).
    pub cpu_percent: f32,
    /// Memory usage in bytes (summed across all processes with this name).
    pub memory_bytes: u64,
    /// Number of processes with this name.
    pub count: usize,
}

/// Disk space information.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct DiskSpaceInfo {
    /// Device name (e.g., "NVME0N1", "SDA1").
    pub device: Option<String>,
    /// Filesystem type as reported by the mount table (e.g., "apfs", "ext4").
    /// `None` when the platform mount table does not expose it.
    pub fs_type: Option<String>,
    /// Available space in bytes.
    pub available: u64,
    /// Total space in bytes.
    pub total: u64,
}

impl DiskSpaceInfo {
    /// Filesystem type formatted for display (e.g., "APFS", "HFS+", "exFAT").
    ///
    /// Canonical spellings for the types that actually show up in the disk
    /// listing; anything else is uppercased.
    pub fn fs_type_label(&self) -> Option<String> {
        let raw = self.fs_type.as_deref()?;
        let label = match raw {
            "apfs" => "APFS",
            "hfs" | "hfsplus" | "hfs+" => "HFS+",
            "exfat" => "exFAT",
            "msdosfs" => "MS-DOS",
            other => return (!other.is_empty()).then(|| other.to_uppercase()),
        };
        Some(label.to_string())
    }

    /// Get disk usage percentage (0-100).
    pub fn usage_percent(&self) -> u8 {
        let used = self.total.saturating_sub(self.available);
        (used * 100)
            .checked_div(self.total)
            .map(|v| v.min(100) as u8)
            .unwrap_or(0)
    }

    /// Get used space in bytes.
    pub fn used(&self) -> u64 {
        self.total.saturating_sub(self.available)
    }

    /// Get used space in GB.
    pub fn used_gb(&self) -> u64 {
        (self.used() as f64 / BYTES_PER_GB).round() as u64
    }

    /// Get total space in GB.
    pub fn total_gb(&self) -> u64 {
        (self.total as f64 / BYTES_PER_GB).round() as u64
    }

    /// Get device name (extracted from path).
    pub fn device_name(&self) -> Option<String> {
        self.device
            .as_ref()
            .map(|d| d.strip_prefix("/dev/").unwrap_or(d).to_uppercase())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // =========================================================================
    // format_ram_bytes()
    // =========================================================================

    const MIB: u64 = 1024 * 1024;
    const GIB: u64 = 1024 * MIB;

    #[test]
    fn test_format_ram_one_gig_board_uses_megabytes() {
        // Raspberry Pi 3: ~0.9 GiB visible, ~300 MiB used (issue #64).
        assert_eq!(
            format_ram_bytes(300 * MIB, 922 * MIB),
            ("300/922".to_string(), RamUnit::Megabytes)
        );
    }

    #[test]
    fn test_format_ram_just_under_two_gig_uses_megabytes() {
        assert_eq!(format_ram_bytes(GIB, 2 * GIB - MIB).1, RamUnit::Megabytes);
    }

    #[test]
    fn test_format_ram_two_gig_and_up_uses_gigabytes() {
        assert_eq!(
            format_ram_bytes(5 * GIB, 16 * GIB),
            ("5/16".to_string(), RamUnit::Gigabytes)
        );
        assert_eq!(format_ram_bytes(GIB, 2 * GIB).1, RamUnit::Gigabytes);
    }

    #[test]
    fn a_readout_changes_only_with_what_the_bar_shows() {
        let base = Readout::of(12.2, 5 * GIB, 16 * GIB, 1500, 300, None);
        // Megabytes of RAM and bytes of traffic below the shown units.
        assert_eq!(
            base,
            Readout::of(11.8, 5 * GIB + 40 * MIB, 16 * GIB, 1900, 900, None)
        );
        assert_ne!(base, Readout::of(13.0, 5 * GIB, 16 * GIB, 1500, 300, None));
        assert_ne!(base, Readout::of(12.2, 6 * GIB, 16 * GIB, 1500, 300, None));
        assert_ne!(base, Readout::of(12.2, 5 * GIB, 16 * GIB, 2100, 300, None));
        let battery = Some(BatteryInfo {
            percent: 80,
            charging: false,
        });
        assert_ne!(
            base,
            Readout::of(12.2, 5 * GIB, 16 * GIB, 1500, 300, battery)
        );
    }

    /// A battery reading that lands between two samples is drawn at the
    /// next one, and once.
    #[test]
    fn a_battery_landing_between_samples_moves_the_readout() {
        let mut monitor = SystemMonitor::new();
        let battery = BatteryInfo {
            percent: 80,
            charging: false,
        };
        monitor.battery.get(move || Some(battery));
        termide_test_support::wait_until(
            std::time::Duration::from_secs(5),
            "the battery reading lands",
            || monitor.battery_cached().is_some(),
        );
        assert_eq!(monitor.battery_cached(), Some(battery));

        monitor.shown = Some(Readout {
            battery: None,
            ..monitor.readout()
        });
        assert!(monitor.readout_moved());
        assert!(!monitor.readout_moved());
    }

    // =========================================================================
    // SystemStats::memory_percent()
    // =========================================================================

    #[test]
    fn test_memory_percent_normal() {
        let stats = SystemStats {
            cpu_usage: 50.0,
            memory_used: 4_000_000_000,
            memory_total: 16_000_000_000,
        };
        let percent = stats.memory_percent();
        assert!((percent - 25.0).abs() < 0.01);
    }

    #[test]
    fn test_memory_percent_zero_total() {
        let stats = SystemStats {
            cpu_usage: 0.0,
            memory_used: 0,
            memory_total: 0,
        };
        assert_eq!(stats.memory_percent(), 0.0);
    }

    #[test]
    fn test_memory_percent_full() {
        let stats = SystemStats {
            cpu_usage: 0.0,
            memory_used: 16_000_000_000,
            memory_total: 16_000_000_000,
        };
        assert!((stats.memory_percent() - 100.0).abs() < 0.01);
    }

    // =========================================================================
    // DiskSpaceInfo
    // =========================================================================

    #[test]
    fn test_disk_usage_percent() {
        let info = DiskSpaceInfo {
            device: Some("/dev/sda1".to_string()),
            fs_type: None,
            available: 200_000_000_000,
            total: 1_000_000_000_000,
        };
        // used = 800GB, total = 1TB, percent = 80%
        assert_eq!(info.usage_percent(), 80);
    }

    #[test]
    fn test_disk_usage_percent_zero_total() {
        let info = DiskSpaceInfo {
            device: None,
            fs_type: None,
            available: 0,
            total: 0,
        };
        assert_eq!(info.usage_percent(), 0);
    }

    #[test]
    fn test_disk_used_bytes() {
        let info = DiskSpaceInfo {
            device: None,
            fs_type: None,
            available: 300,
            total: 1000,
        };
        assert_eq!(info.used(), 700);
    }

    #[test]
    fn test_disk_device_name() {
        let info = DiskSpaceInfo {
            device: Some("/dev/nvme0n1p2".to_string()),
            fs_type: None,
            available: 0,
            total: 0,
        };
        assert_eq!(info.device_name(), Some("NVME0N1P2".to_string()));
    }

    #[test]
    fn test_disk_device_name_no_prefix() {
        let info = DiskSpaceInfo {
            device: Some("sda1".to_string()),
            fs_type: None,
            available: 0,
            total: 0,
        };
        assert_eq!(info.device_name(), Some("SDA1".to_string()));
    }

    #[test]
    fn test_disk_device_name_none() {
        let info = DiskSpaceInfo {
            device: None,
            fs_type: None,
            available: 0,
            total: 0,
        };
        assert_eq!(info.device_name(), None);
    }

    // =========================================================================
    // Process info
    // =========================================================================

    #[test]
    fn test_top_cpu_processes_sorted() {
        let monitor = SystemMonitor::new();
        let procs = monitor.top_cpu_processes(10);
        // Verify descending CPU order
        for window in procs.windows(2) {
            assert!(window[0].cpu_percent >= window[1].cpu_percent);
        }
    }

    #[test]
    fn test_top_memory_processes_sorted() {
        let monitor = SystemMonitor::new();
        let procs = monitor.top_memory_processes(10);
        // Verify descending memory order
        for window in procs.windows(2) {
            assert!(window[0].memory_bytes >= window[1].memory_bytes);
        }
    }

    #[test]
    fn test_processes_grouped_by_name() {
        let monitor = SystemMonitor::new();
        let procs = monitor.top_cpu_processes(100);
        // All names should be unique (grouped)
        let mut names: Vec<&str> = procs.iter().map(|p| p.name.as_str()).collect();
        let len_before = names.len();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), len_before);
    }

    // =========================================================================
    // DiskSpaceInfo GB calculations
    // =========================================================================

    #[test]
    fn test_disk_used_gb() {
        let info = DiskSpaceInfo {
            device: None,
            fs_type: None,
            available: 500 * 1_073_741_824, // 500 GB available
            total: 1000 * 1_073_741_824,    // 1 TB total
        };
        assert_eq!(info.used_gb(), 500);
        assert_eq!(info.total_gb(), 1000);
    }
}
