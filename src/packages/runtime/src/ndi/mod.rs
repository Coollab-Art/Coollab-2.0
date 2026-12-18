//! NDI output support via dynamic loading.
//! See `63-NDI Output.md`. No caller until the output windows (the vault's `Render Output.md`)
//! wire NDI into the editor - only the deprecated `editor-dioxus` used it:
//! kept as the start of that work.
#![expect(
    unsafe_code,
    reason = "the NDI runtime is a C library loaded at run time, reachable only through FFI"
)]

#[expect(
    non_camel_case_types,
    dead_code,
    reason = "the bindings keep the NDI SDK's C names, and mirror more of its headers than we call"
)]
mod ffi;

use crate::prelude::*;
use ffi::{
    NDILIB_SEND_TIMECODE_SYNTHESIZE, NDIlib_FourCC_video_type_e, NDIlib_frame_format_type_e,
    NDIlib_send_create_t, NDIlib_video_frame_v2_t, NdiFunctions,
};
use std::ffi::{CString, c_int};
use std::path::Path;
use std::path::PathBuf;
use std::ptr;

/// Loaded NDI runtime library. Created once, used to spawn senders.
/// Cheap to clone (wraps an Arc).
#[derive(Clone)]
pub struct NdiLibrary {
    inner: Arc<NdiLibraryInner>,
}

struct NdiLibraryInner {
    functions: NdiFunctions,
    _lib: libloading::Library, // Must be dropped AFTER functions (declared after so Rust drops it last)
}

impl Drop for NdiLibraryInner {
    fn drop(&mut self) {
        // Called when the last Arc holder (NdiLibrary or NdiSender) is dropped.
        // SAFETY: All senders have been destroyed at this point (their Drop runs before
        // the Arc refcount reaches zero), so it's safe to tear down NDI.
        unsafe { (self.functions.destroy)() };
    }
}

// SAFETY: The NDI library functions are thread-safe according to the NDI SDK documentation.
unsafe impl Send for NdiLibraryInner {}
// SAFETY: as for `Send`: the functions may be called from several threads at once.
unsafe impl Sync for NdiLibraryInner {}

impl NdiLibrary {
    /// Load the NDI runtime, searching known install locations.
    /// Returns an error if the NDI Runtime is not installed.
    pub fn load() -> Result<Self> {
        let dll_path = find_ndi_runtime()?;
        Self::load_from_dll_path(&dll_path)
    }

    /// Load the NDI runtime from a user-provided directory (searches recursively for the DLL)
    /// or a direct path to the DLL file.
    pub fn load_from_user_path(path: &Path) -> Result<Self> {
        if path.is_dir() {
            for entry in walkdir::WalkDir::new(path)
                .max_depth(4)
                .into_iter()
                .flatten()
            {
                if entry.file_name() == NDI_DLL_NAME {
                    return Self::load_from_dll_path(&entry.into_path());
                }
            }
            return Err(
                user_error!("{NDI_DLL_NAME} not found in {}", path.display()).fix(format!(
                    "pick the folder the NDI Runtime is installed in, or {NDI_DLL_NAME} itself"
                )),
            );
        }
        Self::load_from_dll_path(path)
    }

    fn load_from_dll_path(path: &Path) -> Result<Self> {
        // SAFETY: Loading a dynamic library. The NDI runtime DLL is trusted software.
        let lib = unsafe { libloading::Library::new(path) }
            .with_context(|| format!("Failed to load NDI runtime from {}", path.display()))?;
        // SAFETY: We just loaded the NDI runtime library and are loading its symbols.
        let functions = unsafe { NdiFunctions::load(&lib) }
            .with_context(|| format!("{} is not a compatible NDI runtime", path.display()))
            .fix("install the NDI Runtime from ndi.video")?;
        // SAFETY: the symbols were just loaded from the NDI runtime, which stays loaded
        // while `functions` lives.
        let initialized = unsafe { (functions.initialize)() };
        if !initialized {
            return Err(user_error!("NDI initialization failed"));
        }
        tracing::info!("NDI runtime loaded from {}", path.display());
        Ok(Self {
            inner: Arc::new(NdiLibraryInner {
                functions,
                _lib: lib,
            }),
        })
    }

    /// If `clock_video` is true, NDI paces `send_video` calls to the declared frame rate.
    pub fn create_sender(&self, name: &str, clock_video: bool) -> Result<NdiSender> {
        let c_name = CString::new(name)?;
        let create_settings = NDIlib_send_create_t {
            p_ndi_name: c_name.as_ptr(),
            p_groups: ptr::null(),
            clock_video,
            clock_audio: false,
        };
        // SAFETY: NDI is initialized and the create settings are valid.
        let instance = unsafe { (self.inner.functions.send_create)(&create_settings) };
        if instance.is_null() {
            return Err(user_error!("Failed to create NDI sender"));
        }
        Ok(NdiSender {
            instance,
            library: Arc::clone(&self.inner),
        })
    }
}

pub struct NdiSender {
    instance: ffi::NDIlib_send_instance_t,
    library: Arc<NdiLibraryInner>,
}

// SAFETY: NDI send instances are thread-safe according to the NDI SDK documentation.
unsafe impl Send for NdiSender {}

impl NdiSender {
    /// Send a video frame. The data must be RGBA8 pixels (4 bytes per pixel).
    /// When `clock_video` is false, NDI copies the data synchronously - the buffer
    /// can be reused immediately after this call returns.
    /// When `clock_video` is true, the call blocks until it's time for the next frame,
    /// then copies the data. The buffer can still be reused after the call returns.
    pub fn send_video_frame(
        &self,
        data: &[u8],
        size: ImageSize,
        frame_rate_numerator: u32,
        frame_rate_denominator: u32,
    ) -> Result<()> {
        let expected_size = size.pixels_count() * 4;
        if data.len() as u64 != expected_size {
            return Err(internal_error!(
                "NDI frame data size mismatch: expected {expected_size} bytes for {}x{} RGBA, got {}",
                size.width(),
                size.height(),
                data.len()
            ));
        }

        let stride = size.width() as c_int * 4;
        let ndi_frame = NDIlib_video_frame_v2_t {
            xres: size.width() as c_int,
            yres: size.height() as c_int,
            four_cc: NDIlib_FourCC_video_type_e::RGBA,
            frame_rate_n: frame_rate_numerator as c_int,
            frame_rate_d: frame_rate_denominator as c_int,
            picture_aspect_ratio: size.aspect_ratio_f32(),
            frame_format_type: NDIlib_frame_format_type_e::Progressive,
            timecode: NDILIB_SEND_TIMECODE_SYNTHESIZE,
            p_data: data.as_ptr(),
            line_stride_in_bytes: stride,
            p_metadata: ptr::null(),
            timestamp: 0,
        };

        // SAFETY: The sender instance is valid. We use `send_video_v2` (not `send_video_async_v2`),
        // which copies the frame data synchronously before returning (even with clock_video = true,
        // it blocks then copies). The buffer can be reused immediately after this call.
        // TODO(NDI) could use `send_video_async_v2` to avoid one memcpy per frame (~8MB at 1080p),
        // but it requires keeping the previous frame's buffer alive until the next send call.
        unsafe { (self.library.functions.send_send_video_v2)(self.instance, &ndi_frame) };
        Ok(())
    }
}

impl Drop for NdiSender {
    fn drop(&mut self) {
        // SAFETY: The sender instance is valid and will not be used after this.
        unsafe { (self.library.functions.send_destroy)(self.instance) };
    }
}

// --- NDI runtime DLL discovery ---

#[cfg(target_os = "windows")]
const NDI_DLL_NAME: &str = "Processing.NDI.Lib.x64.dll";
#[cfg(target_os = "macos")]
const NDI_DLL_NAME: &str = "libndi.dylib";
#[cfg(target_os = "linux")]
const NDI_DLL_NAME: &str = "libndi.so";

fn find_ndi_runtime() -> Result<PathBuf> {
    // 1. NDILIB_REDIST_FOLDER env var (set by some NDI installers)
    if let Ok(path) = std::env::var("NDILIB_REDIST_FOLDER") {
        let dll_path = Path::new(&path).join(NDI_DLL_NAME);
        if dll_path.exists() {
            return Ok(dll_path);
        }
    }

    // 2. Platform-specific search
    if let Some(path) = find_ndi_runtime_platform() {
        return Ok(path);
    }

    Err(user_error!("NDI Runtime not found ({NDI_DLL_NAME})")
        .fix("install the NDI Runtime from ndi.video, or set NDILIB_REDIST_FOLDER to the folder holding it"))
}

#[cfg(target_os = "windows")]
fn find_ndi_runtime_platform() -> Option<PathBuf> {
    // Search inside C:\Program Files\NDI\ - the DLL can be in various subdirectories
    // depending on the NDI version and installer:
    //   "NDI 6 Tools/Runtime/"
    //   "NDI 6 SDK/Bin/x64/"
    //   "NDI 5 Runtime/"
    //   etc.
    let ndi_dir = Path::new(r"C:\Program Files\NDI");
    if !ndi_dir.is_dir() {
        return None;
    }
    for entry in walkdir::WalkDir::new(ndi_dir)
        .max_depth(4)
        .into_iter()
        .flatten()
    {
        if entry.file_name() == NDI_DLL_NAME {
            return Some(entry.into_path());
        }
    }
    None
}

#[cfg(target_os = "macos")]
fn find_ndi_runtime_platform() -> Option<PathBuf> {
    let path = Path::new("/usr/local/lib/libndi.dylib");
    if path.exists() {
        return Some(path.to_path_buf());
    }
    // Also check NDI Tools install location
    let ndi_dir = Path::new("/Library/NDI");
    if ndi_dir.is_dir() {
        for entry in walkdir::WalkDir::new(ndi_dir)
            .max_depth(4)
            .into_iter()
            .flatten()
        {
            if entry.file_name() == NDI_DLL_NAME {
                return Some(entry.into_path());
            }
        }
    }
    None
}

#[cfg(target_os = "linux")]
fn find_ndi_runtime_platform() -> Option<PathBuf> {
    // On Linux, the NDI runtime is typically in the system library path.
    // Try loading by name - libloading delegates to dlopen which searches
    // LD_LIBRARY_PATH, /usr/lib, /usr/local/lib, etc.
    // We test each name to find which version is installed.
    for name in ["libndi.so.6", "libndi.so.5", "libndi.so"] {
        // SAFETY: We're just probing whether the library can be loaded; we drop it immediately.
        if unsafe { libloading::Library::new(name) }.is_ok() {
            return Some(PathBuf::from(name));
        }
    }
    None
}
