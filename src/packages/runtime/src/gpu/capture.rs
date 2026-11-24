//! A graphics debugger's capture of the GPU work between its start and its
//! end (`236-GPU Captures.md`).
#![expect(
    unsafe_code,
    reason = "wgpu's graphics debugger capture is unsafe: this module upholds its contract"
)]

use super::wgpu_context::{DeviceGeneration, GpuDevice};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(not(target_arch = "wasm32"))]
use utils::ResultExt;
use utils::{Result, internal_error, user_error};

/// A debugger that can take a capture of this process's GPU work.
#[derive(Debug, Clone, Copy, PartialEq, Eq, strum::Display)]
pub enum GraphicsDebugger {
    RenderDoc,
    Xcode,
}

/// Whether a capture runs, process-wide: wgpu forbids a second.
static CAPTURING: AtomicBool = AtomicBool::new(false);

/// A capture under way: wgpu's contract - a stop after each start, never two
/// at once - held by its shape. End it with [`GpuCapture::end`]; dropping it
/// ends it too, a failed wait unreported.
#[must_use = "the capture ends when this is dropped"]
pub struct GpuCapture {
    device: GpuDevice,
    generation: DeviceGeneration,
    ended: bool,
}

impl GpuDevice {
    /// Starts capturing what the GPU is asked to do. Errs without a debugger
    /// able to capture, and while another capture runs.
    pub fn start_capture(&self) -> Result<GpuCapture> {
        let debugger = verify_graphics_debugger()?;
        if CAPTURING.swap(true, Ordering::AcqRel) {
            return Err(
                user_error!("a {debugger} capture is already under way").fix("wait for it to end")
            );
        }
        #[expect(
            clippy::disallowed_methods,
            reason = "the one start, paired with the guard's stop"
        )]
        // SAFETY: `CAPTURING` was false, so no other capture is active; the
        // returned guard stops this one exactly once.
        unsafe {
            self.device.start_graphics_debugger_capture();
        }
        Ok(GpuCapture {
            device: self.clone(),
            generation: self.generation,
            ended: false,
        })
    }
}

impl GpuCapture {
    /// Waits for the GPU to finish the captured work, which the debugger
    /// wants, then ends the capture. Errs when `device`, the one the work
    /// went to, was recreated since: the capture holds the lost one's work.
    /// Blocks, which only a debugging session asks for.
    pub fn end(mut self, device: &GpuDevice) -> Result<()> {
        let waited = self.wait_for_the_gpu();
        self.stop();
        if device.generation != self.generation {
            return Err(internal_error!(
                "the GPU device was recreated during the capture, which holds the lost one's work"
            ));
        }
        waited
    }

    fn wait_for_the_gpu(&self) -> Result<()> {
        #[cfg(not(target_arch = "wasm32"))]
        self.device
            .wait_until_idle()
            .context("finishing the captured work")?;
        Ok(())
    }

    fn stop(&mut self) {
        if std::mem::replace(&mut self.ended, true) {
            return;
        }
        #[expect(
            clippy::disallowed_methods,
            reason = "the one stop, paired with `start_capture`"
        )]
        // SAFETY: this guard's capture is the active one, started once by
        // `start_capture`, and `ended` stops it only once.
        unsafe {
            self.device.device.stop_graphics_debugger_capture();
        }
        CAPTURING.store(false, Ordering::Release);
    }
}

impl Drop for GpuCapture {
    fn drop(&mut self) {
        if self.ended {
            return;
        }
        // Nobody to report a failed wait to: the capture ends all the same.
        let _ = self.wait_for_the_gpu();
        self.stop();
    }
}

/// The debugger that would take a capture, if one is attached. Asked once:
/// it is attached at launch, when wgpu looks for it too.
pub fn graphics_debugger() -> Option<GraphicsDebugger> {
    static ATTACHED: OnceLock<Option<GraphicsDebugger>> = OnceLock::new();
    *ATTACHED.get_or_init(attached_debugger)
}

/// The attached debugger, or why there is none and how to get one.
pub fn verify_graphics_debugger() -> Result<GraphicsDebugger> {
    graphics_debugger().ok_or_else(no_debugger)
}

fn no_debugger() -> utils::Error {
    if cfg!(target_arch = "wasm32") {
        return utils::desktop_only!("GPU captures");
    }
    if cfg!(not(debug_assertions)) && cfg!(not(target_vendor = "apple")) {
        return user_error!("GPU captures need a debug build").fix(
            "build in debug: wgpu loads RenderDoc only with `debug_assertions` (wgpu-hal's `auxil/renderdoc.rs`)",
        );
    }
    user_error!("no graphics debugger is attached to capture with")
        .fix("launch the app from RenderDoc (on macOS, from Xcode with Metal capture enabled)")
}

/// RenderDoc injects its library into the process it launches, which is what
/// wgpu looks for - in a debug build only.
#[cfg(windows)]
fn attached_debugger() -> Option<GraphicsDebugger> {
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::core::w;
    if !cfg!(debug_assertions) {
        return None;
    }
    // SAFETY: a null-terminated module name; the handle is only tested.
    let renderdoc = unsafe { GetModuleHandleW(w!("renderdoc.dll")) };
    renderdoc.is_ok().then_some(GraphicsDebugger::RenderDoc)
}

#[cfg(all(unix, not(target_vendor = "apple"), not(target_arch = "wasm32")))]
fn attached_debugger() -> Option<GraphicsDebugger> {
    if !cfg!(debug_assertions) {
        return None;
    }
    let maps = std::fs::read_to_string("/proc/self/maps").ok()?;
    maps.contains("librenderdoc")
        .then_some(GraphicsDebugger::RenderDoc)
}

// TODO(Profiling) Unverified on macOS: whether Xcode sets `MTL_CAPTURE_ENABLED` when it launches an app with GPU Frame Capture on.
/// Metal's programmatic capture is enabled by this variable.
#[cfg(target_vendor = "apple")]
fn attached_debugger() -> Option<GraphicsDebugger> {
    (std::env::var_os("MTL_CAPTURE_ENABLED").is_some_and(|value| value == "1"))
        .then_some(GraphicsDebugger::Xcode)
}

#[cfg(target_arch = "wasm32")]
fn attached_debugger() -> Option<GraphicsDebugger> {
    None
}
