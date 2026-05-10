// See `66-Video Playback Node.md`

use crate::prelude::*;
use std::sync::Mutex;
use variables::prelude::{VariableDataRef, VariableId};

/// Runtime materialization of `RtnVideoPlayerDesc`. Owns an ffmpeg
/// `VideoDecoder` and outputs one `ImageData` per execute call, keyed off the
/// configured Time variable. CPU-only — the render loop must call
/// `as_gpu_texture()` before blitting (see the "CPU-only nodes" gotcha).
pub struct RtnVideoPlayer {
    label: String,
    path: PathBuf,
    time_variable_id: VariableId,
    /// Mutex serializes access to the non-thread-safe ffmpeg types in `VideoDecoder`,
    /// and gives us `Sync` for free (since `VideoDecoder: Send`).
    /// Option for lazy init on first execute().
    decoder: Mutex<Option<VideoDecoder>>,
    cached_frame: Mutex<Option<CachedFrame>>,
}

struct CachedFrame {
    frame_index: u64,
    image_data: ImageData,
}

impl RtnVideoPlayer {
    pub fn new(desc: &RtnVideoPlayerDesc) -> Self {
        let default = format!("VideoPlayer ({})", utils::display_filename(&desc.path));
        Self {
            label: match &desc.label {
                Some(desc_label) => format!("{default} {desc_label}"),
                None => default,
            },
            path: desc.path.clone(),
            time_variable_id: desc.time_variable_id.clone(),
            decoder: Mutex::new(None),
            cached_frame: Mutex::new(None),
        }
    }
}

impl std::fmt::Debug for RtnVideoPlayer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RtnVideoPlayer")
            .field("label", &self.label)
            .field("path", &self.path)
            .finish()
    }
}

impl RuntimeNode for RtnVideoPlayer {
    fn label(&self) -> &str {
        &self.label
    }

    fn execute(&mut self, ctx: &mut ExecutionContext) -> Result<RuntimeData> {
        // Read current time from the blackboard
        let time_seconds = {
            let named_variable = ctx.variables.get(&self.time_variable_id).ok_or_else(|| {
                format!(
                    "Video player: time variable '{}' not found on blackboard",
                    self.time_variable_id
                )
            })?;
            match named_variable.variable.data() {
                VariableDataRef::Time(time_data) => time_data.time_in_seconds_f64(),
                _ => {
                    return Err("Video player: expected Time variable, got a different type".into());
                }
            }
        };

        // Lazy-init decoder on first execute
        let mut decoder_guard = self
            .decoder
            .lock()
            .map_err(|error| format!("Video decoder mutex poisoned: {error}"))?;
        if decoder_guard.is_none() {
            tracing::info!("Video player: opening '{}'", self.path.display());
            *decoder_guard = Some(VideoDecoder::open(&self.path)?);
            tracing::info!("Video player: opened successfully");
        }
        let decoder = decoder_guard
            .as_mut()
            .ok_or("Video decoder should be initialized")?;

        // Compute target frame from time
        let video_time = if decoder.duration_seconds > 0.0 {
            time_seconds.rem_euclid(decoder.duration_seconds)
        } else {
            time_seconds
        };
        let target_frame = (video_time * decoder.frame_rate).floor() as u64;

        // Check cache
        {
            let cache = self
                .cached_frame
                .lock()
                .map_err(|error| format!("Cache mutex poisoned: {error}"))?;
            if let Some(cached) = cache.as_ref()
                && cached.frame_index == target_frame
            {
                return Ok(RuntimeData::Image(cached.image_data.clone()));
            }
        }

        // If target is behind current position, loop back to start
        if target_frame < decoder.current_frame_index {
            decoder.seek_to_start()?;
        }

        // Decode frames until we reach the target
        let mut rgba_image = None;
        let mut loop_attempts = 0;
        while decoder.current_frame_index <= target_frame {
            match decoder.decode_next_frame() {
                Ok(frame) => rgba_image = Some(frame),
                Err(DecodeError::Eof) => {
                    loop_attempts += 1;
                    if loop_attempts > 1 {
                        return Err("Video: failed to decode any frames after looping".into());
                    }
                    tracing::debug!("Video EOF, looping to start");
                    decoder.seek_to_start()?;
                }
                Err(DecodeError::Other(error)) => return Err(error),
            }
        }

        let image = match rgba_image {
            Some(img) => img,
            None => {
                return Err("No video frame decoded".into());
            }
        };
        let image_data = ImageData::from_cpu(
            CpuImage(Arc::new(image::DynamicImage::ImageRgba8(image))),
            ColorSpace::Srgb,
            DataOwnership::MightChange,
        );

        // Update cache
        {
            let mut cache = self
                .cached_frame
                .lock()
                .map_err(|error| format!("Cache mutex poisoned: {error}"))?;
            *cache = Some(CachedFrame {
                frame_index: target_frame,
                image_data: image_data.clone(),
            });
        }

        Ok(RuntimeData::Image(image_data))
    }

    fn kind(&self) -> NodeKind {
        NodeKind::Cpu
    }

    fn version(&self, ctx: &VersionContext) -> Result<NodeVersion> {
        Ok(NodeVersion::DependsOn(
            ctx.variable_hash(&self.time_variable_id),
        ))
    }
}

enum DecodeError {
    Eof,
    Other(utils::Error),
}

// --- FFmpeg decoder wrapper ---

struct VideoDecoder {
    input_context: ffmpeg::format::context::Input,
    decoder: ffmpeg::codec::decoder::Video,
    video_stream_index: usize,
    scaler: ffmpeg::software::scaling::Context,
    frame_rate: f64,
    duration_seconds: f64,
    current_frame_index: u64,
    size: ImageSize,
}

// FFmpeg types wrap raw C pointers (*mut AVFormatContext, *mut SwsContext, etc.) and
// are not auto-Send. ffmpeg's C API permits moving them across threads as long as no
// two threads use the same instance concurrently, which the wrapping `Mutex` in
// `RtnVideoPlayer` guarantees. See `70-Video Decoder unsafe Send impl.md`.
// SAFETY: VideoDecoder is only ever accessed through `Mutex<Option<VideoDecoder>>`.
unsafe impl Send for VideoDecoder {}

static FFMPEG_INIT: std::sync::Once = std::sync::Once::new();
static FFMPEG_INIT_ERROR: Mutex<Option<String>> = Mutex::new(None);

fn ensure_ffmpeg_initialized() -> Result<()> {
    FFMPEG_INIT.call_once(|| {
        if let Err(error) = ffmpeg::init()
            && let Ok(mut guard) = FFMPEG_INIT_ERROR.lock()
        {
            *guard = Some(format!("Failed to initialize FFmpeg: {error}"));
        }
    });
    let guard = FFMPEG_INIT_ERROR
        .lock()
        .map_err(|error| format!("FFmpeg init error mutex poisoned: {error}"))?;
    if let Some(error) = guard.as_ref() {
        return Err(error.clone().into());
    }
    Ok(())
}

impl VideoDecoder {
    fn open(path: &Path) -> Result<Self> {
        ensure_ffmpeg_initialized()?;

        let input_context = ffmpeg::format::input(path)
            .map_err(|error| format!("Failed to open video '{}': {error}", path.display()))?;

        let video_stream = input_context
            .streams()
            .best(ffmpeg::media::Type::Video)
            .ok_or_else(|| format!("No video stream found in '{}'", path.display()))?;

        let video_stream_index = video_stream.index();

        // Extract metadata before creating decoder (stream borrows input_context)
        let frame_rate = {
            let rate = video_stream.avg_frame_rate();
            if rate.numerator() != 0 {
                rate.numerator() as f64 / rate.denominator() as f64
            } else {
                let rate = video_stream.rate();
                if rate.numerator() != 0 {
                    rate.numerator() as f64 / rate.denominator() as f64
                } else {
                    30.0 // fallback // TODO(VideoPlayer) log an error
                }
            }
        };

        let duration_seconds = {
            let time_base = video_stream.time_base();
            let duration = video_stream.duration();
            if duration > 0 {
                duration as f64 * time_base.numerator() as f64 / time_base.denominator() as f64
            } else {
                // Fallback to container duration
                input_context.duration() as f64 / f64::from(ffmpeg::ffi::AV_TIME_BASE)
            }
        };

        let codec_parameters = video_stream.parameters();
        let decoder_context = ffmpeg::codec::Context::from_parameters(codec_parameters)
            .map_err(|error| format!("Failed to create codec context: {error}"))?;
        let decoder = decoder_context
            .decoder()
            .video()
            .map_err(|error| format!("Failed to open video decoder: {error}"))?;

        let width = decoder.width();
        let height = decoder.height();

        let scaler = ffmpeg::software::scaling::Context::get(
            decoder.format(),
            width,
            height,
            ffmpeg::format::Pixel::RGBA,
            width,
            height,
            ffmpeg::software::scaling::Flags::BILINEAR,
        )
        .map_err(|error| format!("Failed to create pixel format scaler: {error}"))?;

        Ok(Self {
            input_context,
            decoder,
            video_stream_index,
            scaler,
            frame_rate,
            duration_seconds,
            current_frame_index: 0,
            size: ImageSize { width, height },
        })
    }

    /// Decodes the next video frame. Returns `Ok(image)` on success,
    /// `Err` with `is_eof = true` on end-of-stream, or a real error otherwise.
    fn decode_next_frame(&mut self) -> std::result::Result<image::RgbaImage, DecodeError> {
        let mut decoded_frame = ffmpeg::frame::Video::empty();

        loop {
            // Try to receive a frame from the decoder first (may have buffered frames)
            match self.decoder.receive_frame(&mut decoded_frame) {
                Ok(()) => {
                    return self
                        .scale_and_convert(&decoded_frame)
                        .map_err(DecodeError::Other);
                }
                Err(ffmpeg::Error::Other { errno }) if errno == EAGAIN_ERRNO => {
                    // Decoder needs more data, read next packet below
                }
                Err(ffmpeg::Error::Eof) => return Err(DecodeError::Eof),
                Err(error) => {
                    return Err(DecodeError::Other(
                        format!("Failed to receive decoded frame: {error}").into(),
                    ));
                }
            }

            // Read packets until we find one for our video stream
            if !self.send_next_video_packet().map_err(DecodeError::Other)? {
                // EOF: send EOF to decoder and drain remaining frames
                let _ = self.decoder.send_eof();
                match self.decoder.receive_frame(&mut decoded_frame) {
                    Ok(()) => {
                        return self
                            .scale_and_convert(&decoded_frame)
                            .map_err(DecodeError::Other);
                    }
                    Err(_) => return Err(DecodeError::Eof),
                }
            }
        }
    }

    fn scale_and_convert(
        &mut self,
        decoded_frame: &ffmpeg::frame::Video,
    ) -> Result<image::RgbaImage> {
        let mut rgba_frame = ffmpeg::frame::Video::empty();
        self.scaler
            .run(decoded_frame, &mut rgba_frame)
            .map_err(|error| format!("Pixel format conversion failed: {error}"))?;
        let image = copy_frame_to_rgba_image(&rgba_frame, self.size)?;
        self.current_frame_index += 1;
        Ok(image)
    }

    /// Reads packets from the input until finding one for the video stream and sending it to the decoder.
    /// Returns false on EOF (no more packets).
    fn send_next_video_packet(&mut self) -> Result<bool> {
        for packet_result in self.input_context.packets() {
            let (stream, packet) =
                packet_result.map_err(|error| format!("Failed to read packet: {error}"))?;
            if stream.index() == self.video_stream_index {
                self.decoder
                    .send_packet(&packet)
                    .map_err(|error| format!("Failed to send packet to decoder: {error}"))?;
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn seek_to_start(&mut self) -> Result<()> {
        self.input_context
            .seek(0, 0..i64::MAX)
            .map_err(|error| format!("Failed to seek to start: {error}"))?;
        self.decoder.flush();
        self.current_frame_index = 0;
        Ok(())
    }
}

/// EAGAIN errno value - decoder needs more input data before it can produce a frame.
/// Error::Other { errno } stores the *positive* POSIX code (AVUNERROR unwraps the sign),
/// so we match against the raw EAGAIN, not AVERROR(EAGAIN).
const EAGAIN_ERRNO: i32 = libc::EAGAIN;

fn copy_frame_to_rgba_image(
    frame: &ffmpeg::frame::Video,
    size: ImageSize,
) -> Result<image::RgbaImage> {
    let data = frame.data(0);
    let stride = frame.stride(0);

    // If stride matches width*4, data is contiguous
    let expected_stride = size.width as usize * 4;
    let pixels = if stride == expected_stride {
        data[..expected_stride * size.height as usize].to_vec()
    } else {
        // Copy row by row, skipping stride padding
        let mut pixels = Vec::with_capacity(expected_stride * size.height as usize);
        for y in 0..size.height as usize {
            let row_start = y * stride;
            pixels.extend_from_slice(&data[row_start..row_start + expected_stride]);
        }
        pixels
    };

    image::RgbaImage::from_raw(size.width, size.height, pixels)
        .ok_or_else(|| "Failed to create RgbaImage from decoded video frame".into())
}
