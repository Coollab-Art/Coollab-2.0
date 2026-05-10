/// Raw FFI types and function signatures matching the NDI SDK C headers.
/// All unsafe code for NDI interop is confined to this module.
/// See `63-NDI Output.md`.
use std::ffi::{c_char, c_int, c_void};
use std::os::raw::c_float;

/// Opaque handle to an NDI send instance.
pub type NDIlib_send_instance_t = *mut c_void;

/// FourCC pixel format codes.
#[repr(u32)]
#[allow(clippy::upper_case_acronyms)]
pub enum NDIlib_FourCC_video_type_e {
    RGBA = u32::from_le_bytes(*b"RGBA"),
    BGRA = u32::from_le_bytes(*b"BGRA"),
}

pub const NDILIB_SEND_TIMECODE_SYNTHESIZE: i64 = i64::MAX;

/// Frame format type.
#[repr(u32)]
pub enum NDIlib_frame_format_type_e {
    Progressive = 1,
}

/// Settings for creating an NDI send instance.
#[repr(C)]
pub struct NDIlib_send_create_t {
    pub p_ndi_name: *const c_char,
    pub p_groups: *const c_char,
    pub clock_video: bool,
    pub clock_audio: bool,
}

/// A video frame to send via NDI.
#[repr(C)]
pub struct NDIlib_video_frame_v2_t {
    pub xres: c_int,
    pub yres: c_int,
    pub four_cc: NDIlib_FourCC_video_type_e,
    pub frame_rate_n: c_int,
    pub frame_rate_d: c_int,
    pub picture_aspect_ratio: c_float,
    pub frame_format_type: NDIlib_frame_format_type_e,
    pub timecode: i64,
    pub p_data: *const u8,
    pub line_stride_in_bytes: c_int,
    pub p_metadata: *const c_char,
    pub timestamp: i64,
}

/// Function signatures loaded from the NDI runtime DLL.
pub struct NdiFunctions {
    pub initialize: unsafe extern "C" fn() -> bool,
    pub destroy: unsafe extern "C" fn(),
    pub send_create: unsafe extern "C" fn(*const NDIlib_send_create_t) -> NDIlib_send_instance_t,
    pub send_destroy: unsafe extern "C" fn(NDIlib_send_instance_t),
    pub send_send_video_v2:
        unsafe extern "C" fn(NDIlib_send_instance_t, *const NDIlib_video_frame_v2_t),
}

impl NdiFunctions {
    /// Load all required NDI functions from the given library.
    ///
    /// # Safety
    /// The library must be the NDI runtime library with the expected ABI.
    pub unsafe fn load(lib: &libloading::Library) -> crate::prelude::Result<Self> {
        unsafe {
            Ok(Self {
                initialize: *lib.get(b"NDIlib_initialize\0")?,
                destroy: *lib.get(b"NDIlib_destroy\0")?,
                send_create: *lib.get(b"NDIlib_send_create\0")?,
                send_destroy: *lib.get(b"NDIlib_send_destroy\0")?,
                send_send_video_v2: *lib.get(b"NDIlib_send_send_video_v2\0")?,
            })
        }
    }
}
