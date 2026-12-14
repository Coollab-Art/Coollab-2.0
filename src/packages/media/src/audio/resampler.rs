//! swresample, converting decoded frames to planar f32 at one rate, keeping their channels.

use ffmpeg::ChannelLayout;
use ffmpeg::format::Sample;
use ffmpeg::format::sample::Type;
use utils::{Error, Result, ResultExt, unsupported_error};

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

    /// `frame`'s samples, per channel: at first fewer than `frame` holds, the resampler keeping
    /// the last ones to filter the next frame's with.
    #[expect(
        unsafe_code,
        reason = "a frame's planes have no safe accessor of any format"
    )]
    pub(super) fn convert(&mut self, frame: &ffmpeg::frame::Audio) -> Result<Vec<Vec<f32>>> {
        let input_count = i32::try_from(frame.samples()).unwrap_or(i32::MAX);
        // SAFETY: `frame` owns a valid `AVFrame` of `input_count` samples, in the format, rate
        // and channels the resampler was made for (`ResamplerInput`), read and not kept.
        let input_planes = unsafe { (*frame.as_ptr()).extended_data as *const *const u8 };
        self.run(input_planes, input_count)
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
