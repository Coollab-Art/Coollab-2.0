//! A graphics debugger's capture of the GPU work between its start and its
//! end (`236-GPU Captures.md`).
#![expect(
    unsafe_code,
    reason = "wgpu's graphics debugger capture is unsafe: this module upholds its contract"
)]

use super::wgpu_context::{DeviceGeneration, GpuDevice};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use utils::{Result, ResultExt, user_error};

/// A debugger that can take a capture of this process's GPU work.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GraphicsDebugger {
    RenderDoc,
    Xcode,
}

impl std::fmt::Display for GraphicsDebugger {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::RenderDoc => "RenderDoc",
            Self::Xcode => "Xcode",
        })
    }
}

/// Whether a capture runs, process-wide: wgpu forbids a second.
static CAPTURING: AtomicBool = AtomicBool::new(false);

/// A capture under way: wgpu's contract - a stop after each start, never two
/// at once - held by its shape. End it with [`GpuCapture::end`]; dropping it
/// ends it too, a failed wait unreported.
#[must_use = "the capture ends when this is dropped"]
pub struct GpuCapture {
    device: wgpu::Device,
    generation: DeviceGeneration,
    debugger: GraphicsDebugger,
    ended: bool,
}

impl GpuDevice {
    /// Starts capturing what the GPU is asked to do. Errs without a debugger
    /// able to capture, and while another capture runs.
    pub fn start_capture(&self) -> Result<GpuCapture> {
        let debugger = graphics_debugger().ok_or_else(no_debugger)?;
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
            device: self.device.clone(),
            generation: self.generation,
            debugger,
            ended: false,
        })
    }
}

impl GpuCapture {
    pub fn debugger(&self) -> GraphicsDebugger {
        self.debugger
    }

    /// The device it captures: after a device loss, the new device's work is
    /// not in it.
    pub fn generation(&self) -> DeviceGeneration {
        self.generation
    }

    /// Waits for the GPU to finish the captured work, which the debugger
    /// wants, then ends the capture. Blocks: a debugging tool, never in a
    /// user's frame.
    pub fn end(mut self) -> Result<()> {
        let waited = self.wait_for_the_gpu();
        self.stop();
        waited
    }

    fn wait_for_the_gpu(&self) -> Result<()> {
        #[cfg(not(target_arch = "wasm32"))]
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .context("waiting for the GPU to finish the captured work")?;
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
            self.device.stop_graphics_debugger_capture();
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
