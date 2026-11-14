//! A graphics debugger's capture of the GPU work between its start and its
//! end: RenderDoc when it launched the process, Xcode's when Metal capture is
//! enabled. wgpu's capture API is `unsafe` because a second capture must not
//! begin while one runs, and a stop must follow each start: `GpuCapture` is
//! the one way to make one, and its shape guarantees both.
#![expect(
    unsafe_code,
    reason = "wgpu's graphics debugger capture is unsafe: this module upholds its contract"
)]

use super::wgpu_context::GpuDevice;
use std::sync::atomic::{AtomicBool, Ordering};
use utils::{Result, user_error};

/// Whether a capture runs, process-wide: wgpu forbids a second.
static CAPTURING: AtomicBool = AtomicBool::new(false);

/// A capture under way, ended - the GPU's work waited for first, so the
/// capture holds all of it - when dropped.
#[must_use = "the capture ends when this is dropped"]
pub struct GpuCapture {
    device: wgpu::Device,
}

impl GpuDevice {
    /// The graphics debugger that would take a capture, if one is attached.
    pub fn graphics_debugger(&self) -> Option<&'static str> {
        graphics_debugger()
    }

    /// Starts capturing what the GPU is asked to do. Errs without a debugger
    /// attached, and while another capture runs.
    pub fn start_capture(&self) -> Result<GpuCapture> {
        let Some(debugger) = graphics_debugger() else {
            return Err(user_error!("no graphics debugger is attached to capture with").fix(
                "launch Coollab from RenderDoc (on macOS, from Xcode with Metal capture enabled)",
            ));
        };
        if CAPTURING.swap(true, Ordering::AcqRel) {
            return Err(
                user_error!("a {debugger} capture is already under way").fix("wait for it to end")
            );
        }
        // SAFETY: `CAPTURING` was false, so no other capture is active; the
        // returned guard stops this one exactly once.
        unsafe { self.device.start_graphics_debugger_capture() };
        Ok(GpuCapture {
            device: self.device.clone(),
        })
    }
}

impl Drop for GpuCapture {
    fn drop(&mut self) {
        // The debugger wants the GPU done with the work it captures. A
        // browser has no debugger to capture with, nor a wait.
        #[cfg(not(target_arch = "wasm32"))]
        let _ = self.device.poll(wgpu::PollType::wait_indefinitely());
        // SAFETY: this guard's capture is the active one, started once by
        // `start_capture` and stopped only here.
        unsafe { self.device.stop_graphics_debugger_capture() };
        CAPTURING.store(false, Ordering::Release);
    }
}

/// RenderDoc injects its library into the process it launches, which is what
/// wgpu looks for.
#[cfg(windows)]
fn graphics_debugger() -> Option<&'static str> {
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::core::w;
    // SAFETY: a null-terminated module name; the handle is only tested.
    let renderdoc = unsafe { GetModuleHandleW(w!("renderdoc.dll")) };
    renderdoc.is_ok().then_some("RenderDoc")
}

#[cfg(all(unix, not(target_vendor = "apple"), not(target_arch = "wasm32")))]
fn graphics_debugger() -> Option<&'static str> {
    let maps = std::fs::read_to_string("/proc/self/maps").ok()?;
    maps.contains("librenderdoc").then_some("RenderDoc")
}

/// Xcode enables Metal's capture for the processes it launches with it on.
#[cfg(target_vendor = "apple")]
fn graphics_debugger() -> Option<&'static str> {
    (std::env::var_os("MTL_CAPTURE_ENABLED").is_some_and(|value| value == "1")).then_some("Xcode")
}

#[cfg(target_arch = "wasm32")]
fn graphics_debugger() -> Option<&'static str> {
    None
}
