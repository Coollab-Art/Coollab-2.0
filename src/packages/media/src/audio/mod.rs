//! The FFmpeg decoder of an audio file - or of a video's audio - decoding its samples at one rate,
//! laid on the audio role's channels (`slots::AUDIO_CHANNELS`).

mod resampler;
#[cfg(test)]
mod tests;

use crate::stream_reader::{StreamKind, StreamReader};
use resampler::{Resampler, ResamplerInput, ResamplingPeriod, WARM_UP_IN_INPUT_SAMPLES};
use slots::{
    AUDIO_CHANNELS, SILENT_SAMPLE_RATE_IN_HERTZ, audio_sample_count, laid_on_audio_channels,
};
use std::path::Path;
use std::time::Duration;
use utils::{Error, Result, ResultExt};

/// The one rate every file is decoded at, whatever its own: the rate audio devices commonly run
/// at, so a file and a device rarely differ.
pub const DECODED_SAMPLE_RATE_IN_HERTZ: u32 = SILENT_SAMPLE_RATE_IN_HERTZ;

/// The extensions of the audio files [`AudioDecoder`] reads, lowercase and without the dot: those
/// whose demuxer our FFmpeg build enables (`.github/scripts/build-ffmpeg.sh`).
pub const AUDIO_FILE_EXTENSIONS: &[&str] = &[
    "wav", "mp3", "flac", "aac", "aif", "aiff", "ogg", "oga", "opus", "m4a",
];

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
    reader: StreamReader<ffmpeg::codec::decoder::Audio>,
    /// What converts its frames to planar f32 at [`DECODED_SAMPLE_RATE_IN_HERTZ`], made for the
    /// format, rate and channels of the last one. Dropped at a seek: what it keeps to filter
    /// with is from before.
    resampler: Option<Resampler>,
    /// The index of the next sample decoded: `None` after a seek, until a frame's timestamp says.
    next_sample: Option<i64>,
    /// The sample a seek asked for, the ones before it dropped.
    first_sample_wanted: i64,
    /// The file's own sample a seek put the input at, which starts a [`ResamplingPeriod`]: where
    /// a frame that does not say where it is starts.
    landing_sample: i64,
}

impl AudioDecoder {
    pub fn open(path: &Path) -> Result<Self> {
        utils::debug_assert_off_ui_thread("opening an audio file");
        let reader = StreamReader::open(path, StreamKind::Audio, |context| {
            context
                .decoder()
                .audio()
                .map_err(Error::from)
                .fix("its codec may not be supported: re-encode it as FLAC, MP3, AAC or WAV")
        })?;
        Ok(Self {
            reader,
            resampler: None,
            next_sample: None,
            first_sample_wanted: 0,
            landing_sample: 0,
        })
    }

    /// How long the file plays, when it says.
    pub fn duration(&self) -> Option<Duration> {
        self.reader.duration
    }

    /// Puts the decoder at `time` from the file's start: the next chunk starts at its sample, and
    /// holds the samples a decode from the start does there. Its resampler restarts a little
    /// before, on the start of a [`ResamplingPeriod`], so it resamples in the same phase.
    pub fn seek(&mut self, time: Duration) -> Result<()> {
        use ffmpeg::Rescale;
        let sample = sample_index(time);
        let period =
            ResamplingPeriod::between(self.reader.decoder.rate(), DECODED_SAMPLE_RATE_IN_HERTZ);
        let input_sample = (sample * period.input).div_euclid(period.output);
        let landing_sample =
            (period.start_at_or_before(input_sample - WARM_UP_IN_INPUT_SAMPLES)).max(0);
        let timestamp = (period.output_of(landing_sample))
            .rescale(decoded_time_base(), ffmpeg::rescale::TIME_BASE)
            + (self.reader.start_pts).rescale(self.reader.time_base, ffmpeg::rescale::TIME_BASE);
        self.reader.seek(timestamp)?;
        self.resampler = None;
        self.next_sample = None;
        self.first_sample_wanted = sample;
        self.landing_sample = landing_sample;
        Ok(())
    }

    /// The next samples, in order: `None` at the end of the stream.
    pub fn next_chunk(&mut self) -> Result<Option<AudioChunk>> {
        let mut frame = ffmpeg::frame::Audio::empty();
        loop {
            if !self.reader.receive(&mut frame)? {
                return self.flushed();
            }
            if let Some(chunk) = self.resample_next(&frame)? {
                return Ok(Some(chunk));
            }
        }
    }

    /// `frame`'s samples, resampled, as a chunk: `None` when it holds none past the sample a
    /// seek asked for.
    fn resample_next(&mut self, frame: &ffmpeg::frame::Audio) -> Result<Option<AudioChunk>> {
        let input = ResamplerInput::of(frame);
        if (self.resampler.as_ref()).is_some_and(|resampler| resampler.input() != input) {
            // A stream changing format midway loses what the previous resampler kept, a few
            // samples.
            self.resampler = None;
        }
        let skipped = match self.next_sample {
            Some(_) => 0,
            None => {
                // The first frame since the seek: resampled from the first start of a period in
                // it, its samples before dropped.
                let period = ResamplingPeriod::between(frame.rate(), DECODED_SAMPLE_RATE_IN_HERTZ);
                let first = self.input_sample_of(frame);
                let start = period.start_at_or_after(first);
                let skipped = usize::try_from(start - first).unwrap_or(0);
                if skipped >= frame.samples() {
                    return Ok(None);
                }
                self.next_sample = Some(period.output_of(start));
                skipped
            }
        };
        let resampler = match &mut self.resampler {
            Some(resampler) => resampler,
            none => none.insert(Resampler::new(frame, DECODED_SAMPLE_RATE_IN_HERTZ)?),
        };
        let channels = resampler.convert(frame, skipped)?;
        Ok(self.take_chunk(channels))
    }

    /// The file's own sample `frame` starts at: where the seek put the input - the file's start
    /// at first - when the frame does not say.
    fn input_sample_of(&self, frame: &ffmpeg::frame::Audio) -> i64 {
        use ffmpeg::Rescale;
        let rate = i32::try_from(frame.rate()).unwrap_or(i32::MAX).max(1);
        (frame.timestamp().or(frame.pts())).map_or(self.landing_sample, |pts| {
            (pts - self.reader.start_pts)
                .rescale(self.reader.time_base, ffmpeg::Rational::new(1, rate))
        })
    }

    /// What the resampler kept, once the decoder gave everything: `None` when it kept nothing.
    fn flushed(&mut self) -> Result<Option<AudioChunk>> {
        let channels = match self.resampler.take() {
            Some(mut resampler) => resampler.flush()?,
            None => return Ok(None),
        };
        Ok(self.take_chunk(channels))
    }

    /// `channels` as the chunk of the next samples, without those before the sample a seek asked
    /// for: `None` when that leaves none.
    fn take_chunk(&mut self, channels: Vec<Vec<f32>>) -> Option<AudioChunk> {
        let mut channels = laid_on_audio_channels(channels);
        let first_sample = self.next_sample.unwrap_or(self.first_sample_wanted);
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
        // Each chunk follows the last, none before the file's start (`AudioDecoder::take_chunk`).
        while let Some(chunk) = decoder.next_chunk()? {
            for (decoded, samples) in channels.iter_mut().zip(chunk.channels) {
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
        let end = decoded_sample_at(end_in_nanoseconds);
        let start = end - sample_count as i64;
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

/// The index of the sample at [`DECODED_SAMPLE_RATE_IN_HERTZ`] that `time_in_nanoseconds` from
/// the file's start falls on, rounded to the nearest: what every reader of decoded audio rounds a
/// time by, so they all hear the same window at the same time.
pub fn decoded_sample_at(time_in_nanoseconds: i64) -> i64 {
    ((i128::from(time_in_nanoseconds) * i128::from(DECODED_SAMPLE_RATE_IN_HERTZ) + 500_000_000)
        .div_euclid(1_000_000_000)) as i64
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
