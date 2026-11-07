//! How much the cache store may hold: a share of what the OS gives this
//! process on the GPU, minus what the process uses outside the store, and
//! half of the RAM it could still take. Measured, never a setting: a user
//! would pick too little (thrashing) or too much (a lost device). See
//! `219-Cache Store.md`.

use crate::gpu::cache_store::MemoryCaps;
use derivative::Derivative;
use std::time::Duration;
use web_time::Instant;

/// The share of the OS's GPU budget the store may fill, the process's other
/// allocations (the editor's own textures, the surfaces) counted against it.
const SHARE_OF_THE_BUDGET_IN_PERCENT: u64 = 80;

/// When the backend gives no number (GL, a browser), or the OS no RAM
/// figure.
const WITHOUT_A_NUMBER: u64 = 1 << 30;

/// The budget moves with the other apps; reading it is a syscall.
const MEASURED_EVERY: Duration = Duration::from_secs(1);

/// The caps, re-measured at most every `MEASURED_EVERY`.
#[derive(Default, Derivative)]
#[derivative(Debug)]
pub(crate) struct MemoryBudget {
    measured: Option<(Instant, Measure)>,
    /// What the debug option forcing a tiny budget sets: both caps.
    pub override_in_bytes: Option<u64>,
    #[cfg(not(target_arch = "wasm32"))]
    #[derivative(Debug = "ignore")]
    system: Option<sysinfo::System>,
}

#[derive(Debug, Clone, Copy)]
struct Measure {
    vram: Option<VramReport>,
    available_ram: Option<u64>,
}

/// The OS's GPU budget for this process, and what the process uses of it.
#[derive(Debug, Clone, Copy)]
struct VramReport {
    budget: u64,
    usage: u64,
}

impl MemoryBudget {
    /// What the store may hold, given what it holds now (`in_use`).
    pub fn caps(&mut self, adapter: &wgpu::Adapter, in_use: MemoryCaps) -> MemoryCaps {
        if let Some(bytes) = self.override_in_bytes {
            return MemoryCaps {
                vram: bytes,
                ram: bytes,
            };
        }
        let measure = match self.measured {
            Some((at, measure)) if at.elapsed() < MEASURED_EVERY => measure,
            _ => {
                let measure = Measure {
                    vram: query_vram(adapter),
                    available_ram: self.available_ram(),
                };
                self.measured = Some((Instant::now(), measure));
                measure
            }
        };
        MemoryCaps {
            vram: measure.vram.map_or(WITHOUT_A_NUMBER, |report| {
                let share = report.budget / 100 * SHARE_OF_THE_BUDGET_IN_PERCENT;
                let outside_the_store = report.usage.saturating_sub(in_use.vram);
                share.saturating_sub(outside_the_store)
            }),
            ram: measure
                .available_ram
                .map_or(WITHOUT_A_NUMBER, |available| (available + in_use.ram) / 2),
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn available_ram(&mut self) -> Option<u64> {
        let system = self.system.get_or_insert_with(sysinfo::System::new);
        system.refresh_memory();
        Some(system.available_memory()).filter(|&bytes| bytes > 0)
    }

    #[cfg(target_arch = "wasm32")]
    fn available_ram(&mut self) -> Option<u64> {
        None
    }
}

/// Through the backend's own API: wgpu exposes no budget number.
fn query_vram(adapter: &wgpu::Adapter) -> Option<VramReport> {
    match adapter.get_info().backend {
        wgpu::Backend::Dx12 => dx12(adapter),
        wgpu::Backend::Vulkan => vulkan(adapter),
        wgpu::Backend::Metal => metal(adapter),
        wgpu::Backend::Noop | wgpu::Backend::Gl | wgpu::Backend::BrowserWebGpu => None,
    }
}

/// DXGI's budget for the local segment, the GPU's own memory.
#[cfg(windows)]
fn dx12(adapter: &wgpu::Adapter) -> Option<VramReport> {
    // SAFETY: the raw adapter is only queried, and not kept past the call.
    let hal = unsafe { adapter.as_hal::<wgpu::hal::api::Dx12>() }?;
    let info = hal
        .raw_adapter()
        .query_video_memory_info(windows::Win32::Graphics::Dxgi::DXGI_MEMORY_SEGMENT_GROUP_LOCAL)
        .ok()?;
    Some(VramReport {
        budget: info.Budget,
        usage: info.CurrentUsage,
    })
}

#[cfg(not(windows))]
fn dx12(_adapter: &wgpu::Adapter) -> Option<VramReport> {
    None
}

/// `VK_EXT_memory_budget`, summed over the device-local heaps.
#[cfg(any(windows, all(unix, not(target_vendor = "apple"), not(target_arch = "wasm32"))))]
fn vulkan(adapter: &wgpu::Adapter) -> Option<VramReport> {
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
        budget: 0,
        usage: 0,
    };
    for (index, heap) in heaps.memory_heaps_as_slice().iter().enumerate() {
        if heap.flags.contains(vk::MemoryHeapFlags::DEVICE_LOCAL) {
            report.budget += budget.heap_budget[index];
            report.usage += budget.heap_usage[index];
        }
    }
    Some(report).filter(|report| report.budget > 0)
}

#[cfg(not(any(windows, all(unix, not(target_vendor = "apple"), not(target_arch = "wasm32")))))]
fn vulkan(_adapter: &wgpu::Adapter) -> Option<VramReport> {
    None
}

/// The working set Metal recommends, and what the device has allocated.
#[cfg(target_vendor = "apple")]
fn metal(adapter: &wgpu::Adapter) -> Option<VramReport> {
    use objc2_metal::MTLDevice;
    // SAFETY: the raw adapter is only queried, and not kept past the call.
    let hal = unsafe { adapter.as_hal::<wgpu::hal::api::Metal>() }?;
    let device = hal.raw_device();
    Some(VramReport {
        budget: device.recommendedMaxWorkingSetSize(),
        usage: device.currentAllocatedSize() as u64,
    })
}

#[cfg(not(target_vendor = "apple"))]
fn metal(_adapter: &wgpu::Adapter) -> Option<VramReport> {
    None
}
