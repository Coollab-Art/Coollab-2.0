//! What a video player keeps between frames, per call: the decoder of its
//! file, kept open, which seeks to the keyframe before a frame far from the
//! last one, and decodes a few frames ahead of the one shown in a job of its
//! own. See `66-Video Playback Node.md`.

use super::frames::{BufferedFrame, DecodePlan, FrameBuffer};
use super::timeline::{VideoTime, video_time};
use super::{OpVideoPlayer, VideoEnding};
use crate::counters::{Counter, RuntimeCounters};
use crate::files::{FileIdentity, FileToRead};
use crate::jobs::{Job, JobHandle, JobLane, JobWork};
use crate::prelude::*;
use media::{DecodedFrame, VideoDecoder};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, Weak};
use utils::lock;

/// The job decoding the frame `op` shows now, from the call's decoding.
pub(super) fn frame_job(op: &OpVideoPlayer, ctx: &mut GpuContext) -> Result<Job> {
    let path = ctx.resolve(&op.path)?;
    let time_in_seconds = ctx.resolve(&op.current_time)?.in_seconds_f64();
    let ending: VideoEnding = ctx.resolve_enum(&op.ending)?;
    let label = ctx.op_label()?.to_owned();
    let file = ctx.shared.files.to_read(path.raw(), op.content_hash);
    let counters = ctx.shared.store.counters().clone();
    let decoding = keep_reading_ahead(ctx, &label, &counters)?;
    Ok(Job {
        name: label,
        lane: JobLane::Cpu,
        work: JobWork::Compute(Box::new(move || {
            if path.is_unpicked() {
                let nothing = ImageData::transparent(Key::of(&"no video"), ImageSize::ONE_PIXEL);
                return Ok(vec![Data::Image(nothing)]);
            }
            let frame =
                decoding
                    .lock_for_frame()
                    .frame_at(&file, time_in_seconds, ending, &counters)?;
            Ok(vec![Data::Image(frame)])
        })),
    })
}

/// The call's decoding, a read-ahead job started on it when its buffer wants
/// frames and none runs. A decoding locked is being decoded from: a later
/// pull starts the read-ahead.
fn keep_reading_ahead(
    ctx: &mut GpuContext,
    label: &str,
    counters: &Arc<RuntimeCounters>,
) -> Result<Arc<SharedDecoding>> {
    ctx.with_op_memory(|playback: &mut Playback, ctx| {
        let running = (playback.read_ahead.as_ref()).is_some_and(JobHandle::is_running);
        let wanted = !running
            && (playback.decoding.decoding.try_lock())
                .is_ok_and(|decoding| decoding.wants_read_ahead());
        if wanted {
            playback.read_ahead = ctx.shared.jobs.spawn_ahead(
                OperationKind::VideoPlayer,
                read_ahead_job(label, &playback.decoding, counters.clone()),
            );
        }
        Ok(playback.decoding.clone())
    })
}

/// The job decoding frames ahead of the one shown, until its buffer holds
/// enough, a frame job waits for it, or its decoding is dropped (with its
/// simulation, or by a recompile): one frame per lock, so a frame job waits
/// at most one frame's decode for it.
fn read_ahead_job(
    label: &str,
    decoding: &Arc<SharedDecoding>,
    counters: Arc<RuntimeCounters>,
) -> Job {
    let decoding = Arc::downgrade(decoding);
    Job {
        name: format!("{label}, decoding ahead"),
        lane: JobLane::Cpu,
        work: JobWork::Compute(Box::new(move || {
            while let Some(shared) = Weak::upgrade(&decoding) {
                if shared.frame_waiting.load(Ordering::Relaxed) {
                    break;
                }
                match lock(&shared.decoding).read_ahead_one(&counters)? {
                    ReadAhead::Decoded => {}
                    ReadAhead::Enough => break,
                }
            }
            Ok(Vec::new())
        })),
    }
}

/// What a video player keeps between frames, per call: the decoding its jobs
/// decode from, and the read-ahead job under way.
#[derive(Default)]
struct Playback {
    decoding: Arc<SharedDecoding>,
    read_ahead: Option<JobHandle>,
}

/// A call's decoding, shared by its frame and read-ahead jobs.
#[derive(Default)]
struct SharedDecoding {
    decoding: Mutex<Decoding>,
    /// A frame job waits for the decoding: the read-ahead lets it go first.
    frame_waiting: AtomicBool,
}

impl SharedDecoding {
    /// The decoding, for a frame job, ahead of the read-ahead.
    fn lock_for_frame(&self) -> MutexGuard<'_, Decoding> {
        self.frame_waiting.store(true, Ordering::Relaxed);
        let decoding = lock(&self.decoding);
        self.frame_waiting.store(false, Ordering::Relaxed);
        decoding
    }
}

/// What a read-ahead did.
enum ReadAhead {
    /// It decoded a frame more.
    Decoded,
    /// The buffer holds what is worth decoding ahead.
    Enough,
}

/// A call's decoder, opened by its first frame job.
#[derive(Default)]
struct Decoding {
    opened: Option<OpenedVideo>,
}

struct OpenedVideo {
    file: VideoFile,
    decoder: VideoDecoder,
    buffer: FrameBuffer<Frame>,
    /// What it shows outside its duration, made the first time: filling a
    /// frame-sized image every frame took longer than the frame.
    outside: Option<ImageData>,
}

/// The file a decoder decodes: a new version of it is another file, which
/// the decoder reopens.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct VideoFile {
    path: PathBuf,
    identity: FileIdentity,
}

/// A decoded frame, converted to RGBA once it is shown or decoded ahead: a
/// frame decoded on the way to another is dropped unconverted.
enum Frame {
    Decoded(DecodedFrame),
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
// SAFETY: exclusive because the decoding holding it is only reached through
// its mutex, by one job at a time.
unsafe impl Send for OpenedVideo {}

impl Decoding {
    /// The frame of `file` showing at `time_in_seconds`, its `ending`
    /// applied.
    fn frame_at(
        &mut self,
        file: &FileToRead,
        time_in_seconds: f64,
        ending: VideoEnding,
        counters: &RuntimeCounters,
    ) -> Result<ImageData> {
        let video = self.open(file)?;
        let duration_in_seconds = (video.decoder.duration).map(|duration| duration.as_secs_f64());
        let seconds = match video_time(time_in_seconds, duration_in_seconds, ending) {
            VideoTime::At(seconds) => seconds,
            VideoTime::Outside => {
                let size = video.decoder.size;
                let outside = video.outside.get_or_insert_with(|| {
                    ImageData::transparent(Key::of(&("video outside its duration", size)), size)
                });
                return Ok(outside.clone());
            }
        };
        let target = video.decoder.pts_at(seconds);
        let mut sought = false;
        loop {
            match video.buffer.plan(target, video.decoder.one_second_in_pts()) {
                DecodePlan::Use(index) => return video.shown_image(index),
                DecodePlan::DecodeForward => {
                    decode_next(&mut video.decoder, &mut video.buffer, &video.file, counters)?;
                }
                // A seek decodes from the keyframe before the target up to
                // it: a second one finds nothing new.
                DecodePlan::Seek if sought => {
                    return Err(user_error!(
                        "no frame of the video '{}' could be decoded at {seconds:.3} s",
                        file.resolved.display()
                    )
                    .fix("the file may be damaged: re-encode it, or pick another video"));
                }
                DecodePlan::Seek => {
                    video.decoder.seek(target)?;
                    video.buffer = FrameBuffer::new(target);
                    sought = true;
                }
            }
        }
    }

    /// Whether a frame decoded ahead of the one shown is worth it.
    fn wants_read_ahead(&self) -> bool {
        (self.opened.as_ref()).is_some_and(|video| video.buffer.wants_read_ahead())
    }

    /// Decodes and converts one more frame ahead of the one shown, if it is
    /// worth it.
    // TODO(Video) convert outside the lock, with a scaler of the read-ahead's
    // own: a frame job waits for the conversion too.
    // TODO(Video) a step longer than a frame (a slow preview, a time played
    // faster) drops frames converted ahead: convert only the one predicted
    // next, from the step between the last two shown.
    fn read_ahead_one(&mut self, counters: &RuntimeCounters) -> Result<ReadAhead> {
        let Some(video) = &mut self.opened else {
            return Ok(ReadAhead::Enough);
        };
        if !video.buffer.wants_read_ahead() {
            return Ok(ReadAhead::Enough);
        }
        let Some(decoded) =
            decode_next(&mut video.decoder, &mut video.buffer, &video.file, counters)?
        else {
            return Ok(ReadAhead::Enough);
        };
        converted_image(&mut video.decoder, &video.file, decoded)?;
        Ok(ReadAhead::Decoded)
    }

    /// The decoder of `file`, opened when it is not yet, or of another file.
    fn open(&mut self, file: &FileToRead) -> Result<&mut OpenedVideo> {
        let wanted = VideoFile {
            path: file.resolved.clone(),
            identity: file.identity,
        };
        if self
            .opened
            .as_ref()
            .is_some_and(|opened| opened.file != wanted)
        {
            self.opened = None;
        }
        if self.opened.is_none() {
            tracing::debug!("Video player: opening '{}'", wanted.path.display());
            let decoder = file.read_with(VideoDecoder::open)?;
            self.opened = Some(OpenedVideo {
                file: wanted,
                buffer: FrameBuffer::new(decoder.start_pts),
                decoder,
                outside: None,
            });
        }
        self.opened
            .as_mut()
            .internal_context("the video decoder was opened just above")
    }
}

impl OpenedVideo {
    /// The buffered frame at `index`, shown, converted.
    fn shown_image(&mut self, index: usize) -> Result<ImageData> {
        let shown = (self.buffer.show(index))
            .internal_context("a video frame planned to be shown is not buffered")?;
        converted_image(&mut self.decoder, &self.file, shown)
    }
}

/// Decodes the next frame into `buffer`: the frame, or `None` at the end of
/// the video.
fn decode_next<'buffer>(
    decoder: &mut VideoDecoder,
    buffer: &'buffer mut FrameBuffer<Frame>,
    file: &VideoFile,
    counters: &RuntimeCounters,
) -> Result<Option<&'buffer mut BufferedFrame<Frame>>> {
    match decoder.next_frame()? {
        Some((pts, duration, frame)) => {
            counters.increment_for_op(
                Counter::VideoFramesDecoded,
                Some(OperationKind::VideoPlayer),
            );
            buffer.push(BufferedFrame {
                pts,
                duration,
                frame: Frame::Decoded(frame),
            });
            Ok(buffer.newest_mut())
        }
        None if buffer.is_empty() => Err(user_error!(
            "the video '{}' holds no frame past where it was sought to",
            file.path.display()
        )
        .fix("the file may be damaged: re-encode it, or pick another video")),
        None => {
            buffer.mark_end();
            Ok(None)
        }
    }
}

/// `buffered`'s image, converted in place the first time.
fn converted_image(
    decoder: &mut VideoDecoder,
    file: &VideoFile,
    buffered: &mut BufferedFrame<Frame>,
) -> Result<ImageData> {
    let image = match &buffered.frame {
        Frame::Converted(image) => return Ok(image.clone()),
        Frame::Decoded(decoded) => ImageData::from_cpu(
            // One key per frame, whichever pull shows it: uploaded once.
            Key::of(&("video frame", file, buffered.pts)),
            CpuImage(Arc::new(image::DynamicImage::ImageRgba8(
                decoder.rgba(decoded)?,
            ))),
            Stored::SRGB_U8_STRAIGHT,
            ImageSpan::default(),
        ),
    };
    buffered.frame = Frame::Converted(image.clone());
    Ok(image)
}
