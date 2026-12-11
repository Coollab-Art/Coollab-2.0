// See `66-Video Playback Node.md`

use super::frames::{BufferedFrame, DecodePlan, FrameBuffer};
use super::timeline::{VideoTime, video_time};
use super::{OpVideoPlayer, VideoEnding};
use crate::counters::{Counter, RuntimeCounters};
use crate::files::Files;
use crate::jobs::{Job, JobHandle, JobLane, JobPriority, JobWork};
use crate::prelude::*;
use slots::prelude::ColorValue;
use std::path::Path;
use std::sync::{Mutex, Weak};
use utils::lock;

/// The job decoding the frame `op` shows now, from the call's stream, which
/// a read-ahead job then decodes ahead of.
pub(super) fn job(op: &OpVideoPlayer, ctx: &mut GpuContext) -> Result<Job> {
    let path = ctx.resolve(&op.path)?;
    let time_in_seconds = ctx.resolve(&op.current_time)?.in_seconds_f64();
    let ending: VideoEnding = ctx.resolve_enum(&op.ending)?;
    let label = ctx.op_label()?.to_owned();
    let resolved = ctx.shared.files.resolve(path.raw());
    let file = VideoFile {
        identity: match op.content_hash {
            Some(hash) => FileIdentity::Hashed(hash),
            None => FileIdentity::Version(ctx.shared.files.version(&resolved)),
        },
        path: resolved,
    };
    // A file nobody hashed is followed by its version, so what reads it
    // learns it was read (`Runtime::files_read`).
    let follows = op
        .content_hash
        .is_none()
        .then(|| ctx.shared.files.clone());
    let counters = ctx.shared.store.counters().clone();
    let stream = ctx.with_op_memory(|playback: &mut Playback, ctx| {
        let reading_ahead = (playback.read_ahead.as_ref()).is_some_and(JobHandle::is_running);
        if !reading_ahead {
            playback.read_ahead = ctx.shared.jobs.spawn_ahead(
                OperationKind::VideoPlayer,
                read_ahead_job(&label, &playback.stream, counters.clone()),
            );
        }
        Ok(playback.stream.clone())
    })?;
    Ok(Job {
        name: label,
        lane: JobLane::Cpu,
        priority: JobPriority::Awaited,
        work: JobWork::Compute(Box::new(move || {
            // No file picked yet: nothing to show.
            if path.raw().as_os_str().is_empty() {
                return Ok(vec![Data::Image(transparent(ImageSize::ONE_PIXEL))]);
            }
            let frame = lock(&stream).frame_at(
                &file,
                follows.as_ref(),
                time_in_seconds,
                ending,
                &counters,
            )?;
            Ok(vec![Data::Image(frame)])
        })),
    })
}

/// The job decoding frames ahead of the one shown, until its stream holds
/// enough or is dropped - with its simulation, or by a recompile. One frame
/// per lock, so the frame job waits at most one decode for it. A failure
/// stops it: the frame job meets it too, and reports it.
fn read_ahead_job(label: &str, stream: &Arc<Mutex<VideoStream>>, counters: Arc<RuntimeCounters>) -> Job {
    let stream = Arc::downgrade(stream);
    Job {
        name: format!("{label}, decoding ahead"),
        lane: JobLane::Cpu,
        priority: JobPriority::Ahead,
        work: JobWork::Compute(Box::new(move || {
            while let Some(stream) = Weak::upgrade(&stream) {
                if !matches!(lock(&stream).read_ahead_one(&counters), Ok(true)) {
                    break;
                }
            }
            Ok(Vec::new())
        })),
    }
}

/// What a video player keeps between frames, per call: the stream its jobs
/// decode from, and the read-ahead job under way.
#[derive(Default)]
struct Playback {
    stream: Arc<Mutex<VideoStream>>,
    read_ahead: Option<JobHandle>,
}

/// The file a stream decodes, as its op keys it: a new version of it is
/// another file, which the stream reopens.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct VideoFile {
    path: PathBuf,
    identity: FileIdentity,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum FileIdentity {
    Hashed(u64),
    Version(u64),
}

/// A call's decoder, opened by its first frame job.
#[derive(Default)]
struct VideoStream {
    opened: Option<OpenedVideo>,
}

struct OpenedVideo {
    file: VideoFile,
    decoder: VideoDecoder,
    buffer: FrameBuffer<Frame>,
}

/// A decoded frame, converted to RGBA once it is shown or decoded ahead: a
/// frame decoded on the way to another is dropped unconverted.
enum Frame {
    Decoded(ffmpeg::frame::Video),
    Converted(ImageData),
}

// FFmpeg types wrap raw C pointers (*mut AVFormatContext, *mut AVFrame, etc.)
// and are not auto-Send. FFmpeg's C API permits moving them across threads as
// long as no two threads use the same instance concurrently. See
// `70-Video Decoder unsafe Send impl.md`.
#[expect(
    unsafe_code,
    reason = "FFmpeg's decoder and frames are C objects behind raw pointers, which Rust can't see are safe to move"
)]
// SAFETY: exclusive because the stream holding it is only reached through its
// mutex, by one job at a time.
unsafe impl Send for OpenedVideo {}

impl VideoStream {
    /// The frame of `file` showing at `time_in_seconds`, its `ending`
    /// applied.
    fn frame_at(
        &mut self,
        file: &VideoFile,
        follows: Option<&Files>,
        time_in_seconds: f64,
        ending: VideoEnding,
        counters: &RuntimeCounters,
    ) -> Result<ImageData> {
        let video = self.open(file, follows)?;
        let seconds = match video_time(time_in_seconds, video.decoder.duration_in_seconds, ending) {
            VideoTime::At(seconds) => seconds,
            VideoTime::Outside => return Ok(transparent(video.decoder.size)),
        };
        let target = video.decoder.pts_at(seconds);
        let mut sought = false;
        loop {
            match video.buffer.plan(target, video.decoder.one_second_in_pts()) {
                DecodePlan::Use(index) => return video.convert_shown(index),
                DecodePlan::DecodeForward => video.decode_next(counters)?,
                // A seek decodes from the keyframe before the target up to
                // it: a second one finds nothing new.
                DecodePlan::Seek if sought => {
                    return Err(user_error!(
                        "no frame of the video '{}' could be decoded at {seconds:.3} s",
                        file.path.display()
                    )
                    .fix("the file may be damaged: re-encode it, or pick another video"));
                }
                DecodePlan::Seek => {
                    video.decoder.seek(target)?;
                    video.buffer.restart_at(target);
                    sought = true;
                }
            }
        }
    }

    /// Decodes and converts one more frame ahead of the one shown, if it is
    /// worth it: whether it did.
    fn read_ahead_one(&mut self, counters: &RuntimeCounters) -> Result<bool> {
        let Some(video) = &mut self.opened else {
            return Ok(false);
        };
        if !video.buffer.wants_read_ahead() {
            return Ok(false);
        }
        video.decode_next(counters)?;
        if let Some(last) = video.buffer.frames_mut().last() {
            convert(&mut video.decoder, &video.file, last)?;
        }
        Ok(true)
    }

    /// The decoder of `file`, opened when it is not yet, or of another file.
    fn open(&mut self, file: &VideoFile, follows: Option<&Files>) -> Result<&mut OpenedVideo> {
        if self.opened.as_ref().is_some_and(|opened| opened.file != *file) {
            self.opened = None;
        }
        if self.opened.is_none() {
            tracing::debug!("Video player: opening '{}'", file.path.display());
            // Before opening: a save during the read is newer than what was read.
            let started = std::time::SystemTime::now();
            let decoder = VideoDecoder::open(&file.path)?;
            if let Some(files) = follows {
                files.note_read(file.path.clone(), started);
            }
            self.opened = Some(OpenedVideo {
                file: file.clone(),
                buffer: FrameBuffer::new(decoder.start_pts),
                decoder,
            });
        }
        self.opened
            .as_mut()
            .internal_context("the video decoder was opened just above")
    }
}

impl OpenedVideo {
    /// Decodes the next frame into the buffer, or marks its end.
    fn decode_next(&mut self, counters: &RuntimeCounters) -> Result<()> {
        match self.decoder.next_frame()? {
            Some((pts, duration, frame)) => {
                counters.increment_for_op(
                    Counter::VideoFramesDecoded,
                    Some(OperationKind::VideoPlayer),
                );
                self.buffer.push(BufferedFrame {
                    pts,
                    duration,
                    frame: Frame::Decoded(frame),
                });
            }
            None if self.buffer.is_empty() => {
                return Err(user_error!(
                    "the video '{}' holds no frame past where it was sought to",
                    self.file.path.display()
                )
                .fix("the file may be damaged: re-encode it, or pick another video"));
            }
            None => self.buffer.mark_end(),
        }
        Ok(())
    }

    /// The buffered frame at `index`, shown, converted.
    fn convert_shown(&mut self, index: usize) -> Result<ImageData> {
        let shown = (self.buffer.show(index))
            .internal_context("a video frame planned to be shown is not buffered")?;
        convert(&mut self.decoder, &self.file, shown)
    }
}

/// `buffered`'s image, converted in place the first time.
fn convert(
    decoder: &mut VideoDecoder,
    file: &VideoFile,
    buffered: &mut BufferedFrame<Frame>,
) -> Result<ImageData> {
    if let Frame::Decoded(decoded) = &buffered.frame {
        let image = decoder.convert(decoded)?;
        buffered.frame = Frame::Converted(ImageData::from_cpu(
            // One key per frame, whichever pull shows it: uploaded once.
            Key::of(&("video frame", file, buffered.pts)),
            CpuImage(Arc::new(image::DynamicImage::ImageRgba8(image))),
            Stored::SRGB_U8_STRAIGHT,
            ImageSpan::default(),
        ));
    }
    match &buffered.frame {
        Frame::Converted(image) => Ok(image.clone()),
        Frame::Decoded(_) => Err(internal_error!("a video frame was not converted")),
    }
}

/// What a video shows outside its duration, as large as its frames.
fn transparent(size: ImageSize) -> ImageData {
    ImageData::flat_color(
        Key::of(&("video outside its duration", size)),
        ColorValue::TRANSPARENT,
        size,
        ImageSpan::default(),
    )
}

// --- FFmpeg decoder wrapper ---

/// How many threads FFmpeg decodes a video with, besides the job's: the
/// pool's workers are the parallelism, which FFmpeg's own threads would
/// double.
// TODO(Video) measure, on a 4K HEVC file: frame threading delays each frame
// by `count - 1`, which a seek pays for.
const DECODER_THREADS: usize = 2;

struct VideoDecoder {
    input: ffmpeg::format::context::Input,
    decoder: ffmpeg::codec::decoder::Video,
    stream_index: usize,
    time_base: ffmpeg::Rational,
    /// The pts of its first frame.
    start_pts: i64,
    duration_in_seconds: Option<f64>,
    /// Its frames' size, as the stream declares it.
    size: ImageSize,
    /// The end of the last frame given, which a frame without a timestamp
    /// starts at.
    next_pts: i64,
    sent_end_of_stream: bool,
    /// What converts its frames to RGBA, made for the format, size and
    /// colours of the last one.
    scaler: Option<(ScalerFor, ffmpeg::software::scaling::Context)>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct ScalerFor {
    format: ffmpeg::format::Pixel,
    width: u32,
    height: u32,
    space: ffmpeg::color::Space,
    range: ffmpeg::color::Range,
}

static FFMPEG_INIT: std::sync::Once = std::sync::Once::new();
static FFMPEG_INIT_ERROR: Mutex<Option<Error>> = Mutex::new(None);

fn ensure_ffmpeg_initialized() -> Result<()> {
    FFMPEG_INIT.call_once(|| {
        if let Err(error) = ffmpeg::init() {
            *lock(&FFMPEG_INIT_ERROR) = Some(
                Error::from(error)
                    .context("Failed to initialize FFmpeg")
                    .fix("reinstall the application: its FFmpeg libraries may be damaged"),
            );
        }
    });
    match lock(&FFMPEG_INIT_ERROR).as_ref() {
        Some(error) => Err(error.clone()),
        None => Ok(()),
    }
}

impl VideoDecoder {
    fn open(path: &Path) -> Result<Self> {
        utils::debug_assert_off_ui_thread("opening a video");
        ensure_ffmpeg_initialized()?;

        let input = ffmpeg::format::input(path)
            .with_context(|| format!("Failed to open the video '{}'", path.display()))
            .fix("check the path, and that the file is a video")?;
        let stream = input
            .streams()
            .best(ffmpeg::media::Type::Video)
            .with_context(|| format!("No video stream found in '{}'", path.display()))?;
        let stream_index = stream.index();
        let time_base = stream.time_base();
        if time_base.numerator() <= 0 || time_base.denominator() <= 0 {
            return Err(user_error!(
                "the video '{}' has no time base",
                path.display()
            )
            .fix("re-encode it"));
        }
        let start_pts = Some(stream.start_time())
            .filter(|start| *start != ffmpeg::ffi::AV_NOPTS_VALUE)
            .unwrap_or(0);
        let duration_in_seconds = if stream.duration() > 0 {
            Some(stream.duration() as f64 * f64::from(time_base))
        } else if input.duration() > 0 {
            Some(input.duration() as f64 / f64::from(ffmpeg::ffi::AV_TIME_BASE))
        } else {
            None
        };

        let mut context = ffmpeg::codec::Context::from_parameters(stream.parameters())
            .context("Failed to create the video's codec context")?;
        context.set_threading(ffmpeg::codec::threading::Config {
            kind: ffmpeg::codec::threading::Type::Frame,
            ..ffmpeg::codec::threading::Config::count(DECODER_THREADS)
        });
        let decoder = context
            .decoder()
            .video()
            .with_context(|| format!("Failed to open a decoder for the video '{}'", path.display()))
            .fix("its codec may not be supported: re-encode it as H.264 or VP9")?;
        let size = ImageSize::new_clamped(decoder.width(), decoder.height());

        Ok(Self {
            input,
            decoder,
            stream_index,
            time_base,
            start_pts,
            duration_in_seconds,
            size,
            next_pts: start_pts,
            sent_end_of_stream: false,
            scaler: None,
        })
    }

    /// The pts showing `seconds` after its start, rounded down.
    fn pts_at(&self, seconds: f64) -> i64 {
        // A hair past, so a time a frame starts at is not rounded below it.
        self.start_pts + (seconds / f64::from(self.time_base) + 1e-6).floor() as i64
    }

    fn one_second_in_pts(&self) -> i64 {
        (1. / f64::from(self.time_base)).round() as i64
    }

    /// Puts the decoder at the keyframe at or before `target_pts`.
    fn seek(&mut self, target_pts: i64) -> Result<()> {
        use ffmpeg::Rescale;
        let timestamp = target_pts.rescale(self.time_base, ffmpeg::rescale::TIME_BASE);
        self.input
            .seek(timestamp, ..=timestamp)
            .context("Failed to seek in the video")?;
        self.decoder.flush();
        self.sent_end_of_stream = false;
        Ok(())
    }

    /// The next frame, with its pts and its duration when known: `None` at
    /// the end of the stream.
    fn next_frame(&mut self) -> Result<Option<(i64, Option<i64>, ffmpeg::frame::Video)>> {
        let mut frame = ffmpeg::frame::Video::empty();
        loop {
            match self.decoder.receive_frame(&mut frame) {
                Ok(()) => {
                    let pts = (frame.timestamp().or(frame.pts())).unwrap_or(self.next_pts);
                    let duration = frame_duration(&frame);
                    self.next_pts = pts + duration.unwrap_or(1);
                    return Ok(Some((pts, duration, frame)));
                }
                // It needs more packets.
                Err(ffmpeg::Error::Other { errno }) if errno == EAGAIN_ERRNO => {}
                Err(ffmpeg::Error::Eof) => return Ok(None),
                Err(error) => {
                    return Err(Error::from(error).context("Failed to decode a video frame"));
                }
            }
            if self.sent_end_of_stream {
                return Ok(None);
            }
            self.send_next_packet()?;
        }
    }

    /// Sends the decoder the stream's next packet, or the end of the stream.
    fn send_next_packet(&mut self) -> Result<()> {
        for packet in self.input.packets() {
            let (stream, packet) = packet.context("Failed to read a packet of the video")?;
            if stream.index() == self.stream_index {
                return self
                    .decoder
                    .send_packet(&packet)
                    .context("Failed to decode a packet of the video");
            }
        }
        self.sent_end_of_stream = true;
        self.decoder
            .send_eof()
            .context("Failed to end the video's decoding")
    }

    /// `frame` in 8-bit sRGB with straight alpha.
    // TODO(Video) convert on the GPU from the YUV planes: a planar ImageData
    // would upload half the bytes of 4:2:0, and cost no CPU.
    // TODO(Video) HDR (PQ, HLG) and VP9's alpha.
    fn convert(&mut self, frame: &ffmpeg::frame::Video) -> Result<image::RgbaImage> {
        let wanted = ScalerFor {
            format: frame.format(),
            width: frame.width(),
            height: frame.height(),
            space: frame.color_space(),
            range: frame.color_range(),
        };
        if self.scaler.as_ref().is_none_or(|(made_for, _)| *made_for != wanted) {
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
        let (_, scaler) = (self.scaler.as_mut())
            .internal_context("the video's converter was made just above")?;
        let mut rgba = ffmpeg::frame::Video::empty();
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
fn set_colorspace(scaler: &mut ffmpeg::software::scaling::Context, made_for: ScalerFor) {
    use ffmpeg::color::{Range, Space};
    let space = match made_for.space {
        // What players assume of a file that does not say.
        Space::Unspecified if made_for.height >= 720 => Space::BT709,
        Space::Unspecified => Space::BT470BG,
        space => space,
    };
    let full_range = i32::from(made_for.range == Range::JPEG);
    // SAFETY: `scaler` owns a valid `SwsContext`; `sws_getCoefficients`
    // returns a static table for any colourspace.
    unsafe {
        let source = ffmpeg::ffi::sws_getCoefficients(ffmpeg::ffi::AVColorSpace::from(space).0);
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

/// EAGAIN errno value - decoder needs more input data before it can produce a frame.
/// Error::Other { errno } stores the *positive* POSIX code (AVUNERROR unwraps the sign),
/// so we match against the raw EAGAIN, not AVERROR(EAGAIN).
const EAGAIN_ERRNO: i32 = libc::EAGAIN;

fn copy_frame_to_rgba_image(frame: &ffmpeg::frame::Video) -> Result<image::RgbaImage> {
    let (width, height) = (frame.width() as usize, frame.height() as usize);
    let data = frame.data(0);
    let stride = frame.stride(0);
    let row_bytes = width * 4;
    let pixels = if stride == row_bytes {
        (data.get(..row_bytes * height))
            .internal_context("a video frame holds fewer bytes than its size")?
            .to_vec()
    } else {
        // Row by row, skipping each row's padding.
        let mut pixels = Vec::with_capacity(row_bytes * height);
        for y in 0..height {
            let row_start = y * stride;
            let row = (data.get(row_start..row_start + row_bytes))
                .internal_context("a video frame's row runs past its data")?;
            pixels.extend_from_slice(row);
        }
        pixels
    };
    image::RgbaImage::from_raw(frame.width(), frame.height(), pixels)
        .internal_context("a converted video frame holds fewer bytes than its size")
}
