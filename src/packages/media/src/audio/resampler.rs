//! swresample, converting decoded frames to planar f32 at one rate, keeping their channels.

use ffmpeg::ChannelLayout;
use ffmpeg::format::Sample;
use ffmpeg::format::sample::Type;
use utils::{Error, Result, ResultExt, greatest_common_divisor, unsupported_error};

/// What a resampler is made for: its input frames' format, rate and channel count.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct ResamplerInput {
    format: Sample,
    rate: u32,
    channel_count: u32,
}

impl ResamplerInput {
    pub(super) fn of(frame: &ffmpeg::frame::Audio) -> Self {
        Self {
            format: frame.format(),
            rate: frame.rate(),
            channel_count: frame.ch_layout().channels(),
        }
    }
}

/// The shortest run of input samples resampled to a whole number of output samples: `input` of
/// them make `output`. A resampler started on a multiple of `input`, counted from the file's
/// start, is in the phase of one started at the start: its outputs fall on the same instants and,
/// once it has read [`WARM_UP_IN_INPUT_SAMPLES`], are the same samples.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ResamplingPeriod {
    pub(super) input: i64,
    pub(super) output: i64,
}

impl ResamplingPeriod {
    pub(super) fn between(input_rate_in_hertz: u32, output_rate_in_hertz: u32) -> Self {
        let divisor = greatest_common_divisor(input_rate_in_hertz, output_rate_in_hertz).max(1);
        Self {
            input: i64::from(input_rate_in_hertz / divisor).max(1),
            output: i64::from(output_rate_in_hertz / divisor).max(1),
        }
    }

    /// The first input sample at or after `sample` that starts a period.
    pub(super) fn start_at_or_after(self, sample: i64) -> i64 {
        -(-sample).div_euclid(self.input) * self.input
    }

    /// The last input sample at or before `sample` that starts a period.
    pub(super) fn start_at_or_before(self, sample: i64) -> i64 {
        sample.div_euclid(self.input) * self.input
    }

    /// The output sample of the input sample `sample`, which starts a period.
    pub(super) fn output_of(self, sample: i64) -> i64 {
        sample.div_euclid(self.input) * self.output
    }
}

/// How many input samples a resampler reads before its outputs are those of one that read the
/// whole file: more than half its filter, swresample's default of 32 taps.
pub(super) const WARM_UP_IN_INPUT_SAMPLES: i64 = 64;

pub(super) struct Resampler {
    context: ffmpeg::software::resampling::Context,
    input: ResamplerInput,
}

impl Resampler {
    /// For frames like `frame`, to planar f32 at `output_rate_in_hertz`, of the same channels:
    /// laying them on the audio role's is left to its caller, the same for a file as a device.
    pub(super) fn new(frame: &ffmpeg::frame::Audio, output_rate_in_hertz: u32) -> Result<Self> {
        let input = ResamplerInput::of(frame);
        if input.channel_count == 0 || input.rate == 0 {
            return Err(unsupported_error!(
                "audio of {} channels at {} Hz",
                input.channel_count,
                input.rate
            ));
        }
        // The same layout in and out, so it mixes nothing: only its channel count matters. The
        // resampler wants one of known channels, which a file's own may not be.
        let layout = Some(frame.ch_layout())
            .filter(|layout| layout.mask().is_some())
            .unwrap_or_else(|| ChannelLayout::default_for_channels(input.channel_count));
        if layout.mask().is_none() {
            return Err(unsupported_error!(
                "audio of {} channels in no standard layout",
                input.channel_count
            ));
        }
        let context = ffmpeg::software::resampling::Context::get2(
            input.format,
            layout.clone(),
            input.rate,
            Sample::F32(Type::Planar),
            layout,
            output_rate_in_hertz,
        )
        .context("Failed to create the audio's resampler")?;
        Ok(Self { context, input })
    }

    pub(super) fn input(&self) -> ResamplerInput {
        self.input
    }

    /// `frame`'s samples past its first `skipped`, per channel: at first fewer than that, the
    /// resampler keeping the last ones to filter the next frame's with.
    #[expect(
        unsafe_code,
        reason = "a frame's planes have no safe accessor of any format"
    )]
    pub(super) fn convert(
        &mut self,
        frame: &ffmpeg::frame::Audio,
        skipped: usize,
    ) -> Result<Vec<Vec<f32>>> {
        let skipped = skipped.min(frame.samples());
        let input_count = i32::try_from(frame.samples() - skipped).unwrap_or(i32::MAX);
        let format = self.input.format;
        let channel_count = self.input.channel_count as usize;
        let (plane_count, samples_per_frame_in_a_plane) = if format.is_planar() {
            (channel_count, 1)
        } else {
            (1, channel_count)
        };
        let skipped_bytes = skipped * samples_per_frame_in_a_plane * format.bytes();
        let input_planes: Vec<*const u8> = (0..plane_count)
            .map(|plane| {
                // SAFETY: `frame` owns a valid `AVFrame` of `frame.samples()` samples, in the
                // format and channels the resampler was made for (`ResamplerInput`): a plane per
                // channel when planar, else one, its first `skipped` samples `skipped_bytes` of
                // it, at most all of them. Read and not kept.
                unsafe {
                    (*(*frame.as_ptr()).extended_data.add(plane))
                        .add(skipped_bytes)
                        .cast_const()
                }
            })
            .collect();
        self.run(input_planes.as_ptr(), input_count)
    }

    /// What it kept, once there is no more input.
    pub(super) fn flush(&mut self) -> Result<Vec<Vec<f32>>> {
        self.run(std::ptr::null(), 0)
    }

    #[expect(
        unsafe_code,
        reason = "the crate's `run` sizes its output for no rate change: swresample is called directly"
    )]
    fn run(&mut self, input_planes: *const *const u8, input_count: i32) -> Result<Vec<Vec<f32>>> {
        // SAFETY: the context is valid while `self` lives.
        let context = unsafe { self.context.as_mut_ptr() };
        // SAFETY: `context` is an initialized resampler.
        let capacity = unsafe { ffmpeg::ffi::swr_get_out_samples(context, input_count) };
        let Ok(capacity) = usize::try_from(capacity) else {
            return Err(Error::from(ffmpeg::Error::from(capacity))
                .context("Failed to size the resampled audio"));
        };
        let channel_count = self.input.channel_count as usize;
        let mut planes = vec![vec![0.0f32; capacity]; channel_count];
        let output_planes: Vec<*mut u8> = planes
            .iter_mut()
            .map(|plane| plane.as_mut_ptr().cast::<u8>())
            .collect();
        // SAFETY: `output_planes` holds one plane of `capacity` f32 per channel, the planar f32
        // the resampler outputs; `input_planes` is null to flush, or holds `input_count` samples
        // of the format and channels it was made for.
        let written = unsafe {
            ffmpeg::ffi::swr_convert(
                context,
                output_planes.as_ptr(),
                i32::try_from(capacity).unwrap_or(i32::MAX),
                input_planes,
                input_count,
            )
        };
        let Ok(written) = usize::try_from(written) else {
            return Err(
                Error::from(ffmpeg::Error::from(written)).context("Failed to resample the audio")
            );
        };
        for plane in &mut planes {
            plane.truncate(written);
        }
        Ok(planes)
    }
}
