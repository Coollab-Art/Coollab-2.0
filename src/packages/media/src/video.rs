//! The FFmpeg decoder of a video file, which the runtime's video player keeps open between
//! frames. See `66-Video Playback Node.md`.

use crate::stream_reader::{StreamKind, StreamReader};
use std::path::Path;
use std::time::Duration;
use utils::{Error, ImageSize, OptionExt, Result, ResultExt};

/// A frame FFmpeg decoded, in its own pixel format.
pub type DecodedFrame = ffmpeg::frame::Video;

/// How many threads FFmpeg decodes a video with, besides the job's: the
/// pool's workers are the parallelism, which FFmpeg's own threads would
/// double.
// TODO(Video) measure, on a 4K HEVC file: frame threading delays each frame
// by `count - 1`, which a seek pays for.
const DECODER_THREADS: usize = 2;

/// An open video file, decoding its frames in order from its last seek.
pub struct VideoDecoder {
    reader: StreamReader<ffmpeg::codec::decoder::Video>,
    /// The pts of its first frame.
    pub start_pts: i64,
    /// How long it plays, when the file says.
    pub duration: Option<Duration>,
    /// Its frames' size, as the stream declares it.
    pub size: ImageSize,
    /// The end of the last frame given, which a frame without a timestamp
    /// starts at.
    next_pts: i64,
    /// What converts its frames to RGBA, made for the format, size and
    /// colours of the last one.
    scaler: Option<(ScalerInput, ffmpeg::software::scaling::Context)>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct ScalerInput {
    format: ffmpeg::format::Pixel,
    width: u32,
    height: u32,
    space: ffmpeg::color::Space,
    range: ffmpeg::color::Range,
}

impl VideoDecoder {
    pub fn open(path: &Path) -> Result<Self> {
        utils::debug_assert_off_ui_thread("opening a video");
        let reader = StreamReader::open(path, StreamKind::Video, |mut context| {
            context.set_threading(ffmpeg::codec::threading::Config {
                kind: ffmpeg::codec::threading::Type::Frame,
                ..ffmpeg::codec::threading::Config::count(DECODER_THREADS)
            });
            context
                .decoder()
                .video()
                .map_err(Error::from)
                .fix("its codec may not be supported: re-encode it as H.264 or VP9")
        })?;
        let size = ImageSize::new_clamped(reader.decoder.width(), reader.decoder.height());
        Ok(Self {
            start_pts: reader.start_pts,
            duration: reader.duration,
            size,
            next_pts: reader.start_pts,
            scaler: None,
            reader,
        })
    }

    /// The pts showing `seconds` after its start, rounded down.
    pub fn pts_at(&self, seconds: f64) -> i64 {
        // A hair past, so a time a frame starts at is not rounded below it.
        self.start_pts + (seconds / f64::from(self.reader.time_base) + 1e-6).floor() as i64
    }

    pub fn one_second_in_pts(&self) -> i64 {
        (1. / f64::from(self.reader.time_base)).round() as i64
    }

    /// Puts the decoder at the keyframe at or before `target_pts`.
    pub fn seek(&mut self, target_pts: i64) -> Result<()> {
        use ffmpeg::Rescale;
        self.reader
            .seek(target_pts.rescale(self.reader.time_base, ffmpeg::rescale::TIME_BASE))
    }

    /// The next frame, with its pts and its duration when known: `None` at
    /// the end of the stream.
    pub fn next_frame(&mut self) -> Result<Option<(i64, Option<i64>, DecodedFrame)>> {
        let mut frame = ffmpeg::frame::Video::empty();
        if !self.reader.receive(&mut frame)? {
            return Ok(None);
        }
        let pts = (frame.timestamp().or(frame.pts())).unwrap_or(self.next_pts);
        let duration = frame_duration(&frame);
        self.next_pts = pts + duration.unwrap_or(1);
        Ok(Some((pts, duration, frame)))
    }

    /// `frame` in 8-bit sRGB with straight alpha.
    // TODO(Video) convert on the GPU from the YUV planes: a planar ImageData
    // would upload half the bytes of 4:2:0, and cost no CPU.
    // TODO(Video) HDR (PQ, HLG) and VP9's alpha.
    pub fn rgba(&mut self, frame: &DecodedFrame) -> Result<image::RgbaImage> {
        let wanted = ScalerInput {
            format: frame.format(),
            width: frame.width(),
            height: frame.height(),
            space: frame.color_space(),
            range: frame.color_range(),
        };
        if self
            .scaler
            .as_ref()
            .is_none_or(|(input, _)| *input != wanted)
        {
            let mut scaler = ffmpeg::software::scaling::Context::get(
                wanted.format,
                wanted.width,
                wanted.height,
                ffmpeg::format::Pixel::RGBA,
                wanted.width,
                wanted.height,
                ffmpeg::software::scaling::Flags::BILINEAR,
            )
            .context("Failed to create the video's pixel format converter")?;
            set_colorspace(&mut scaler, wanted);
            self.scaler = Some((wanted, scaler));
        }
        let (_, scaler) =
            (self.scaler.as_mut()).internal_context("the video's converter was made just above")?;
        // TODO(Video) `sws_scale` straight into the image's pixels: a frame
        // allocated, then copied, for each conversion.
        let mut rgba = DecodedFrame::empty();
        scaler
            .run(frame, &mut rgba)
            .context("Failed to convert a video frame to RGBA")?;
        copy_frame_to_rgba_image(&rgba)
    }
}

/// How long `frame` shows, in its stream's time base, when its file says.
#[expect(unsafe_code, reason = "the frame's duration has no safe accessor")]
fn frame_duration(frame: &ffmpeg::frame::Video) -> Option<i64> {
    // SAFETY: `frame` owns a valid `AVFrame`, read and not kept.
    let duration = unsafe { (*frame.as_ptr()).duration };
    (duration > 0).then_some(duration)
}

/// Converts `scaler`'s YUV with the matrix and range its frames are of,
/// into full-range RGB. BT.709's transfer is read as sRGB's.
#[expect(unsafe_code, reason = "swscale's colourspace has no safe setter")]
fn set_colorspace(scaler: &mut ffmpeg::software::scaling::Context, input: ScalerInput) {
    use ffmpeg::color::{Range, Space};
    let space = match input.space {
        // What players assume of a file that does not say.
        Space::Unspecified if input.height >= 720 => Space::BT709,
        Space::Unspecified => Space::BT470BG,
        space => space,
    };
    let full_range = i32::from(input.range == Range::JPEG);
    // SAFETY: `scaler` owns a valid `SwsContext`; `sws_getCoefficients`
    // returns a static table for any colourspace.
    unsafe {
        // Bindgen makes an enum a `c_uint` on Linux and macOS, a `c_int`
        // with MSVC; a colourspace fits either.
        let source = ffmpeg::ffi::sws_getCoefficients(
            ffmpeg::ffi::AVColorSpace::from(space).0 as std::ffi::c_int,
        );
        let destination = ffmpeg::ffi::sws_getCoefficients(ffmpeg::ffi::SWS_CS_DEFAULT);
        // -1 for a source that is not YUV, which has no matrix to set.
        ffmpeg::ffi::sws_setColorspaceDetails(
            scaler.as_mut_ptr(),
            source,
            full_range,
            destination,
            1,
            0,
            1 << 16,
            1 << 16,
        );
    }
}

/// The pixels of `frame`, an RGBA one, without the padding of its rows.
fn copy_frame_to_rgba_image(frame: &DecodedFrame) -> Result<image::RgbaImage> {
    let (width, height) = (frame.width() as usize, frame.height() as usize);
    let data = frame.data(0);
    let stride = frame.stride(0);
    let row_bytes = width * 4;
    let mut pixels = Vec::with_capacity(row_bytes * height);
    for y in 0..height {
        let row_start = y * stride;
        let row = (data.get(row_start..row_start + row_bytes))
            .internal_context("a video frame's row runs past its data")?;
        pixels.extend_from_slice(row);
    }
    image::RgbaImage::from_raw(frame.width(), frame.height(), pixels)
        .internal_context("a converted video frame holds fewer bytes than its size")
}
