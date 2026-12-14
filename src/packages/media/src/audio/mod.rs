//! The FFmpeg decoder of an audio file - or of a video's audio - decoding its samples at one rate,
//! laid on the audio role's channels (`slots::AUDIO_CHANNELS`).

mod resampler;
#[cfg(test)]
mod tests;

use crate::{EAGAIN_ERRNO, ensure_ffmpeg_initialized};
use resampler::{Resampler, ResamplerInput};
use slots::{
    AUDIO_CHANNELS, SILENT_SAMPLE_RATE_IN_HERTZ, audio_sample_count, laid_on_audio_channels,
};
use std::path::Path;
use std::time::Duration;
use utils::{Error, Result, ResultExt, user_error};

/// The one rate every file is decoded at, whatever its own: the rate audio devices commonly run
/// at, so a file and a device rarely differ.
pub const DECODED_SAMPLE_RATE_IN_HERTZ: u32 = SILENT_SAMPLE_RATE_IN_HERTZ;

/// Samples decoded in a row, at [`DECODED_SAMPLE_RATE_IN_HERTZ`].
#[derive(Clone, Debug, PartialEq)]
pub struct AudioChunk {
    /// The index of its first sample, counted from the file's start.
    pub first_sample: i64,
    /// As long as each other.
    pub channels: [Vec<f32>; AUDIO_CHANNELS.len()],
}

/// An open audio file, decoding its samples in order from its last seek.
pub struct AudioDecoder {
    input: ffmpeg::format::context::Input,
    decoder: ffmpeg::codec::decoder::Audio,
    stream_index: usize,
    time_base: ffmpeg::Rational,
    /// The pts of its first sample.
    start_pts: i64,
    duration: Option<Duration>,
    /// What converts its frames to planar f32 at [`DECODED_SAMPLE_RATE_IN_HERTZ`], made for the
    /// format, rate and channels of the last one. Dropped at a seek: what it keeps to filter
    /// with is from before.
    resampler: Option<Resampler>,
    /// The index of the next sample decoded: `None` after a seek, until a frame's timestamp says.
    next_sample: Option<i64>,
    /// The sample a seek asked for, the ones before it dropped.
    first_sample_wanted: i64,
    sent_end_of_stream: bool,
}

impl AudioDecoder {
    pub fn open(path: &Path) -> Result<Self> {
        utils::debug_assert_off_ui_thread("opening an audio file");
        ensure_ffmpeg_initialized()?;

        let input = ffmpeg::format::input(path)
            .with_context(|| format!("Failed to open the audio file '{}'", path.display()))
            .fix("check the path, and that the file is an audio file")?;
        let stream = input
            .streams()
            .best(ffmpeg::media::Type::Audio)
            .ok_or_else(|| user_error!("the file '{}' holds no audio", path.display()))?;
        let stream_index = stream.index();
        let time_base = stream.time_base();
        if time_base.numerator() <= 0 || time_base.denominator() <= 0 {
            return Err(
                user_error!("the audio file '{}' has no time base", path.display())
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
            .context("Failed to create the audio's codec context")?;
        let decoder = context
            .decoder()
            .audio()
            .with_context(|| {
                format!(
                    "Failed to open a decoder for the audio file '{}'",
                    path.display()
                )
            })
            .fix("its codec may not be supported: re-encode it as FLAC, MP3, AAC or WAV")?;

        Ok(Self {
            input,
            decoder,
            stream_index,
            time_base,
            start_pts,
            duration,
            resampler: None,
            next_sample: None,
            first_sample_wanted: 0,
            sent_end_of_stream: false,
        })
    }

    /// How long the file plays, when it says.
    pub fn duration(&self) -> Option<Duration> {
        self.duration
    }

    /// Puts the decoder at `time` from the file's start: the next chunk starts at its sample.
    pub fn seek(&mut self, time: Duration) -> Result<()> {
        use ffmpeg::Rescale;
        let sample = sample_index(time);
        let timestamp = sample.rescale(decoded_time_base(), ffmpeg::rescale::TIME_BASE)
            + self
                .start_pts
                .rescale(self.time_base, ffmpeg::rescale::TIME_BASE);
        self.input
            .seek(timestamp, ..=timestamp)
            .context("Failed to seek in the audio file")?;
        self.decoder.flush();
        self.resampler = None;
        self.next_sample = None;
        self.first_sample_wanted = sample;
        self.sent_end_of_stream = false;
        Ok(())
    }

    /// The next samples, in order: `None` at the end of the stream.
    pub fn next_chunk(&mut self) -> Result<Option<AudioChunk>> {
        let mut frame = ffmpeg::frame::Audio::empty();
        loop {
            match self.decoder.receive_frame(&mut frame) {
                Ok(()) => {
                    if let Some(chunk) = self.resampled(&frame)? {
                        return Ok(Some(chunk));
                    }
                    continue;
                }
                // It needs more packets.
                Err(ffmpeg::Error::Other { errno }) if errno == EAGAIN_ERRNO => {}
                Err(ffmpeg::Error::Eof) => return self.flushed(),
                Err(error) => {
                    return Err(Error::from(error).context("Failed to decode the audio"));
                }
            }
            if self.sent_end_of_stream {
                return self.flushed();
            }
            self.send_next_packet()?;
        }
    }

    /// `frame`'s samples, resampled, as a chunk: `None` when it holds none past the sample a
    /// seek asked for.
    fn resampled(&mut self, frame: &ffmpeg::frame::Audio) -> Result<Option<AudioChunk>> {
        let input = ResamplerInput::of(frame);
        if self
            .resampler
            .as_ref()
            .is_none_or(|resampler| resampler.input() != input)
        {
            // A stream changing format midway loses what the previous resampler kept, a few
            // samples.
            self.resampler = Some(Resampler::new(frame, DECODED_SAMPLE_RATE_IN_HERTZ)?);
        }
        if self.next_sample.is_none() {
            use ffmpeg::Rescale;
            let pts = frame.timestamp().or(frame.pts()).unwrap_or(self.start_pts);
            self.next_sample =
                Some((pts - self.start_pts).rescale(self.time_base, decoded_time_base()));
        }
        let channels = match self.resampler.as_mut() {
            Some(resampler) => resampler.convert(frame)?,
            None => Vec::new(),
        };
        Ok(self.chunk_of(channels))
    }

    /// What the resampler kept, once the decoder gave everything: `None` when it kept nothing.
    fn flushed(&mut self) -> Result<Option<AudioChunk>> {
        let channels = match self.resampler.take() {
            Some(mut resampler) => resampler.flush()?,
            None => return Ok(None),
        };
        Ok(self.chunk_of(channels))
    }

    /// `channels` as the chunk of the next samples, without those before the sample a seek asked
    /// for: `None` when that leaves none.
    fn chunk_of(&mut self, channels: Vec<Vec<f32>>) -> Option<AudioChunk> {
        let mut channels = laid_on_audio_channels(channels);
        let first_sample = self.next_sample.unwrap_or(0);
        let length = channels.first().map_or(0, Vec::len);
        self.next_sample = Some(first_sample + length as i64);
        let skipped = usize::try_from(self.first_sample_wanted - first_sample)
            .unwrap_or(0)
            .min(length);
        if skipped == length {
            return None;
        }
        for channel in &mut channels {
            channel.drain(..skipped);
        }
        Some(AudioChunk {
            first_sample: first_sample + skipped as i64,
            channels,
        })
    }

    /// Sends the decoder the stream's next packet, or the end of the stream.
    fn send_next_packet(&mut self) -> Result<()> {
        for packet in self.input.packets() {
            let (stream, packet) = packet.context("Failed to read a packet of the audio file")?;
            if stream.index() == self.stream_index {
                return self
                    .decoder
                    .send_packet(&packet)
                    .context("Failed to decode a packet of the audio file");
            }
        }
        self.sent_end_of_stream = true;
        self.decoder
            .send_eof()
            .context("Failed to end the audio's decoding")
    }
}

/// A whole audio file decoded, from its start.
#[derive(Clone, Debug, PartialEq)]
pub struct DecodedAudio {
    /// At [`DECODED_SAMPLE_RATE_IN_HERTZ`], as long as each other.
    pub channels: [Vec<f32>; AUDIO_CHANNELS.len()],
}

impl DecodedAudio {
    /// Decodes all of the file at `path`: for a short one, as the whole of it stays in memory.
    pub fn decode(path: &Path) -> Result<Self> {
        let mut decoder = AudioDecoder::open(path)?;
        let mut channels: [Vec<f32>; AUDIO_CHANNELS.len()] = Default::default();
        while let Some(chunk) = decoder.next_chunk()? {
            let Ok(first_sample) = usize::try_from(chunk.first_sample) else {
                continue;
            };
            for (decoded, samples) in channels.iter_mut().zip(chunk.channels) {
                // A gap in the file's timestamps is silence, an overlap overwritten.
                decoded.resize(first_sample, 0.0);
                decoded.extend(samples);
            }
        }
        Ok(Self { channels })
    }

    /// The `length` of audio ending at `end_in_nanoseconds` from the file's start, of
    /// `slots::audio_sample_count(length)` samples: silence where it reaches before the file's
    /// start or past its end.
    pub fn window_ending_at(
        &self,
        end_in_nanoseconds: i64,
        length: Duration,
    ) -> [Vec<f32>; AUDIO_CHANNELS.len()] {
        let sample_count = audio_sample_count(length, f64::from(DECODED_SAMPLE_RATE_IN_HERTZ));
        let end = (i128::from(end_in_nanoseconds) * i128::from(DECODED_SAMPLE_RATE_IN_HERTZ)
            + 500_000_000)
            .div_euclid(1_000_000_000);
        let start = end - sample_count as i128;
        self.channels.each_ref().map(|samples| {
            (start..end)
                .map(|index| {
                    usize::try_from(index)
                        .ok()
                        .and_then(|index| samples.get(index))
                        .copied()
                        .unwrap_or(0.0)
                })
                .collect()
        })
    }
}

/// The index of the sample `time` from the file's start falls on.
fn sample_index(time: Duration) -> i64 {
    i64::try_from(audio_sample_count(
        time,
        f64::from(DECODED_SAMPLE_RATE_IN_HERTZ),
    ))
    .unwrap_or(i64::MAX)
}

/// One decoded sample's duration.
fn decoded_time_base() -> ffmpeg::Rational {
    ffmpeg::Rational::new(1, DECODED_SAMPLE_RATE_IN_HERTZ as i32)
}
