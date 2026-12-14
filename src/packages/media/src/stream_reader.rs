//! What the audio and the video decoder share: a file's best stream of one kind, opened, and read
//! packet by packet into its decoder.

use crate::{EAGAIN_ERRNO, ensure_ffmpeg_initialized};
use ffmpeg::codec::decoder::Opened;
use std::ops::DerefMut;
use std::path::Path;
use std::time::Duration;
use utils::{Error, Result, ResultExt, user_error};

/// Which stream a [`StreamReader`] reads, and what its errors call the file.
#[derive(Clone, Copy)]
pub(crate) enum StreamKind {
    Audio,
    Video,
}

impl StreamKind {
    fn media_type(self) -> ffmpeg::media::Type {
        match self {
            StreamKind::Audio => ffmpeg::media::Type::Audio,
            StreamKind::Video => ffmpeg::media::Type::Video,
        }
    }

    fn file_name(self) -> &'static str {
        match self {
            StreamKind::Audio => "audio file",
            StreamKind::Video => "video",
        }
    }

    fn content_name(self) -> &'static str {
        match self {
            StreamKind::Audio => "audio",
            StreamKind::Video => "video stream",
        }
    }
}

/// An open file's stream, decoded by `decoder` in order from its last seek.
pub(crate) struct StreamReader<D> {
    kind: StreamKind,
    input: ffmpeg::format::context::Input,
    pub(crate) decoder: D,
    stream_index: usize,
    pub(crate) time_base: ffmpeg::Rational,
    /// The pts of its first frame.
    pub(crate) start_pts: i64,
    /// How long it plays, when the file says.
    pub(crate) duration: Option<Duration>,
    sent_end_of_stream: bool,
}

impl<D: DerefMut<Target = Opened>> StreamReader<D> {
    /// The best stream of `kind` in the file at `path`, decoded by what `open_decoder` makes of
    /// its codec's context.
    pub(crate) fn open(
        path: &Path,
        kind: StreamKind,
        open_decoder: impl FnOnce(ffmpeg::codec::Context) -> Result<D>,
    ) -> Result<Self> {
        ensure_ffmpeg_initialized()?;
        let file_name = kind.file_name();
        let input = ffmpeg::format::input(path)
            .with_context(|| format!("Failed to open the {file_name} '{}'", path.display()))
            .fix(format!(
                "check the path, and that the file is a {file_name}"
            ))?;
        let stream = input.streams().best(kind.media_type()).ok_or_else(|| {
            user_error!(
                "the file '{}' holds no {}",
                path.display(),
                kind.content_name()
            )
        })?;
        let stream_index = stream.index();
        let time_base = stream.time_base();
        if time_base.numerator() <= 0 || time_base.denominator() <= 0 {
            return Err(
                user_error!("the {file_name} '{}' has no time base", path.display())
                    .fix("re-encode it"),
            );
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
        let duration =
            duration_in_seconds.and_then(|seconds| Duration::try_from_secs_f64(seconds).ok());
        let context = ffmpeg::codec::Context::from_parameters(stream.parameters())
            .with_context(|| format!("Failed to create the {file_name}'s codec context"))?;
        let decoder = open_decoder(context).with_context(|| {
            format!(
                "Failed to open a decoder for the {file_name} '{}'",
                path.display()
            )
        })?;
        Ok(Self {
            kind,
            input,
            decoder,
            stream_index,
            time_base,
            start_pts,
            duration,
            sent_end_of_stream: false,
        })
    }

    /// Puts the input at the keyframe at or before `timestamp`, in `ffmpeg::rescale::TIME_BASE`,
    /// the decoder emptied.
    pub(crate) fn seek(&mut self, timestamp: i64) -> Result<()> {
        self.input
            .seek(timestamp, ..=timestamp)
            .with_context(|| format!("Failed to seek in the {}", self.kind.file_name()))?;
        self.decoder.flush();
        self.sent_end_of_stream = false;
        Ok(())
    }

    /// Decodes the next frame into `frame`: `false` at the end of the stream.
    pub(crate) fn receive(&mut self, frame: &mut ffmpeg::Frame) -> Result<bool> {
        loop {
            match self.decoder.receive_frame(frame) {
                Ok(()) => return Ok(true),
                // It needs more packets.
                Err(ffmpeg::Error::Other { errno }) if errno == EAGAIN_ERRNO => {}
                Err(ffmpeg::Error::Eof) => return Ok(false),
                Err(error) => {
                    return Err(Error::from(error)
                        .context(format!("Failed to decode the {}", self.kind.file_name())));
                }
            }
            if self.sent_end_of_stream {
                return Ok(false);
            }
            self.send_next_packet()?;
        }
    }

    /// Sends the decoder the stream's next packet, or the end of the stream.
    fn send_next_packet(&mut self) -> Result<()> {
        let file_name = self.kind.file_name();
        for packet in self.input.packets() {
            let (stream, packet) =
                packet.with_context(|| format!("Failed to read a packet of the {file_name}"))?;
            if stream.index() == self.stream_index {
                return self
                    .decoder
                    .send_packet(&packet)
                    .with_context(|| format!("Failed to decode a packet of the {file_name}"));
            }
        }
        self.sent_end_of_stream = true;
        self.decoder
            .send_eof()
            .with_context(|| format!("Failed to end the {file_name}'s decoding"))
    }
}
