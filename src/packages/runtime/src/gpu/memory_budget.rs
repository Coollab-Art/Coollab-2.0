//! How much the cache store may hold: a share of what the OS gives this
//! process on the GPU, minus what the process uses outside the store, and
//! half of the RAM it could still take. Measured, never a setting: a user
//! would pick too little (thrashing) or too much (a lost device). See
//! `220-Memory Budget.md`.

use crate::gpu::cache_store::MemoryBytes;
use derivative::Derivative;
use std::time::Duration;
use tracing::{debug, trace};
use web_time::Instant;

/// The share of the OS's GPU budget the store may fill, the process's other
/// allocations (the editor's own textures, the surfaces) counted against it.
const SHARE_OF_THE_BUDGET_IN_PERCENT: u64 = 80;

/// The cap when the backend gives no number (GL, a browser), or the OS no
/// RAM figure.
const FALLBACK_CAP_IN_BYTES: u64 = 1 << 30;

/// The budget moves with the other apps; reading it is a syscall.
const REMEASURE_INTERVAL: Duration = Duration::from_secs(1);

/// How far a cap moves before the move is worth a line in a verbose log.
const LOGGED_CHANGE_IN_PERCENT: u64 = 10;

/// The caps, re-measured at most every `REMEASURE_INTERVAL`.
#[derive(Default, Derivative)]
#[derivative(Debug)]
pub(crate) struct MemoryBudget {
    measured: Option<(Instant, Measurement)>,
    /// The caps last logged at `debug`.
    logged_caps: Option<MemoryBytes>,
    /// Both caps, overriding the measurement.
    pub override_in_bytes: Option<u64>,
    #[cfg(not(target_arch = "wasm32"))]
    #[derivative(Debug = "ignore")]
    system: Option<sysinfo::System>,
}

#[derive(Debug, Clone, Copy)]
struct Measurement {
    vram: Option<VramReport>,
    available_ram: Option<u64>,
}

/// The OS's GPU budget for this process, and what the process uses of it.
#[derive(Debug, Clone, Copy)]
struct VramReport {
    budget_in_bytes: u64,
    usage_in_bytes: u64,
}

impl MemoryBudget {
    /// What the store may hold, given what it holds now (`in_use`).
    #[tracing::instrument(skip_all)]
    pub fn caps(&mut self, adapter: &wgpu::Adapter, in_use: MemoryBytes) -> MemoryBytes {
        if let Some(bytes) = self.override_in_bytes {
            return MemoryBytes {
                vram: bytes,
                ram: bytes,
            };
        }
        let (measurement, is_new) = match self.measured {
            Some((at, measurement)) if at.elapsed() < REMEASURE_INTERVAL => (measurement, false),
            _ => {
                let measurement = Measurement {
                    vram: query_vram(adapter),
                    available_ram: self.available_ram(),
                };
                self.measured = Some((Instant::now(), measurement));
                (measurement, true)
            }
        };
        let caps = MemoryBytes {
            vram: measurement.vram.map_or(FALLBACK_CAP_IN_BYTES, |report| {
                let share = report.budget_in_bytes / 100 * SHARE_OF_THE_BUDGET_IN_PERCENT;
                let outside_the_store = report.usage_in_bytes.saturating_sub(in_use.vram);
                share.saturating_sub(outside_the_store)
            }),
            ram: measurement
                .available_ram
                .map_or(FALLBACK_CAP_IN_BYTES, |available| {
                    (available + in_use.ram) / 2
                }),
        };
        if is_new {
            // Only formatted when the level is on.
            let message = || {
                format!(
                    "Memory budget: measured {measurement:?}, the store holds {in_use:?}, caps {caps:?}"
                )
            };
            if self
                .logged_caps
                .is_none_or(|logged| caps_moved_noticeably(logged, caps))
            {
                self.logged_caps = Some(caps);
                debug!("{}", message());
            } else {
                trace!("{}", message());
            }
        }
        caps
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn available_ram(&mut self) -> Option<u64> {
        let system = match &mut self.system {
            Some(system) => system,
            None => match sysinfo::System::new() {
                Ok(system) => self.system.insert(system),
                Err(error) => {
                    trace!("No RAM figure from the OS: {error}");
                    return None;
                }
            },
        };
        system.refresh_memory();
        Some(system.available_memory()).filter(|&bytes| bytes > 0)
    }

    #[cfg(target_arch = "wasm32")]
    fn available_ram(&mut self) -> Option<u64> {
        None
    }
}

/// Whether a cap moved by more than `LOGGED_CHANGE_IN_PERCENT` of its old
/// value.
fn caps_moved_noticeably(old: MemoryBytes, new: MemoryBytes) -> bool {
    let moved = |old: u64, new: u64| old.abs_diff(new) > old / 100 * LOGGED_CHANGE_IN_PERCENT;
    moved(old.vram, new.vram) || moved(old.ram, new.ram)
}

/// Through the backend's own API: wgpu exposes no budget number.
fn query_vram(adapter: &wgpu::Adapter) -> Option<VramReport> {
    match adapter.get_info().backend {
        wgpu::Backend::Dx12 => query_dx12_vram(adapter),
        wgpu::Backend::Vulkan => query_vulkan_vram(adapter),
        wgpu::Backend::Metal => query_metal_vram(adapter),
        wgpu::Backend::Noop | wgpu::Backend::Gl | wgpu::Backend::BrowserWebGpu => None,
    }
}

/// DXGI's budget for the local segment, the GPU's own memory.
#[cfg(windows)]
#[expect(
    unsafe_code,
    reason = "wgpu exposes the OS's VRAM budget only through the raw backend adapter"
)]
fn query_dx12_vram(adapter: &wgpu::Adapter) -> Option<VramReport> {
    // SAFETY: the raw adapter is only queried, and not kept past the call.
    let hal = unsafe { adapter.as_hal::<wgpu::hal::api::Dx12>() }?;
    let info = hal
        .raw_adapter()
        .query_video_memory_info(windows::Win32::Graphics::Dxgi::DXGI_MEMORY_SEGMENT_GROUP_LOCAL)
        .ok()?;
    Some(VramReport {
        budget_in_bytes: info.Budget,
        usage_in_bytes: info.CurrentUsage,
    })
}

#[cfg(not(windows))]
fn query_dx12_vram(_adapter: &wgpu::Adapter) -> Option<VramReport> {
    None
}

/// `VK_EXT_memory_budget`, summed over the device-local heaps.
#[cfg(any(
    windows,
    all(unix, not(target_vendor = "apple"), not(target_arch = "wasm32"))
))]
#[expect(
    unsafe_code,
    reason = "wgpu exposes the OS's VRAM budget only through the raw backend adapter"
)]
fn query_vulkan_vram(adapter: &wgpu::Adapter) -> Option<VramReport> {
    use ash::vk;
    // SAFETY: the raw adapter is only queried, and not kept past the call.
    let hal = unsafe { adapter.as_hal::<wgpu::hal::api::Vulkan>() }?;
    let instance = hal.shared_instance();
    // `vkGetPhysicalDeviceMemoryProperties2` is core from 1.1 on.
    if instance.instance_api_version() < vk::API_VERSION_1_1 {
        return None;
    }
    let raw = instance.raw_instance();
    let physical_device = hal.raw_physical_device();
    // SAFETY: a physical device of this instance, which outlives the call.
    let extensions = unsafe { raw.enumerate_device_extension_properties(physical_device) }.ok()?;
    if !extensions
        .iter()
        .any(|extension| extension.extension_name_as_c_str() == Ok(ash::ext::memory_budget::NAME))
    {
        return None;
    }
    let mut budget = vk::PhysicalDeviceMemoryBudgetPropertiesEXT::default();
    let heaps = {
        let mut properties = vk::PhysicalDeviceMemoryProperties2::default().push_next(&mut budget);
        // SAFETY: as above; the chained struct is the extension's, checked
        // just before.
        unsafe { raw.get_physical_device_memory_properties2(physical_device, &mut properties) };
        properties.memory_properties
    };
    let mut report = VramReport {
        budget_in_bytes: 0,
        usage_in_bytes: 0,
    };
    let heaps_with_budget = heaps
        .memory_heaps_as_slice()
        .iter()
        .zip(budget.heap_budget)
        .zip(budget.heap_usage);
    for ((heap, heap_budget), heap_usage) in heaps_with_budget {
        if heap.flags.contains(vk::MemoryHeapFlags::DEVICE_LOCAL) {
            report.budget_in_bytes += heap_budget;
            report.usage_in_bytes += heap_usage;
        }
    }
    Some(report).filter(|report| report.budget_in_bytes > 0)
}

#[cfg(not(any(
    windows,
    all(unix, not(target_vendor = "apple"), not(target_arch = "wasm32"))
)))]
fn query_vulkan_vram(_adapter: &wgpu::Adapter) -> Option<VramReport> {
    None
}

/// The working set Metal recommends, and what the device has allocated.
#[cfg(target_vendor = "apple")]
#[expect(
    unsafe_code,
    reason = "wgpu exposes the OS's VRAM budget only through the raw backend adapter"
)]
fn query_metal_vram(adapter: &wgpu::Adapter) -> Option<VramReport> {
    use objc2_metal::MTLDevice;
    // SAFETY: the raw adapter is only queried, and not kept past the call.
    let hal = unsafe { adapter.as_hal::<wgpu::hal::api::Metal>() }?;
    let device = hal.raw_device();
    Some(VramReport {
        budget_in_bytes: device.recommendedMaxWorkingSetSize(),
        usage_in_bytes: device.currentAllocatedSize() as u64,
    })
}

#[cfg(not(target_vendor = "apple"))]
fn query_metal_vram(_adapter: &wgpu::Adapter) -> Option<VramReport> {
    None
}
