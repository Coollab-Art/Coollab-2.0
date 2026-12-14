//! The playback through cpal: an output stream on the system's default output device, whose
//! real-time callback only reads the ring the read-ahead fills.

use super::render::Renderer;
use super::shared::PlaybackShared;
use super::{OutputStream, Outputs};
use crate::devices::audio::capture::name_of;
use crate::devices::audio::stream::{Direction, DropoutTally, StreamEvents};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::sync::Arc;
use utils::{
    Error, OptionExt, Result, ResultExt, debug_assert_off_ui_thread, unsupported_error, user_error,
};
use web_time::Instant;

/// The system's default output device, through cpal.
pub(super) struct SystemOutputs;

impl Outputs for SystemOutputs {
    fn open(&self, shared: Arc<PlaybackShared>) -> Result<Box<dyn OutputStream>> {
        Ok(Box::new(AudioOutput::open(shared)?))
    }

    fn advance(&self, _device_frames: usize) {}

    fn set_plugged(&self, _plugged: bool) {}
}

/// The default output device, playing for as long as it lives.
struct AudioOutput {
    _stream: cpal::Stream,
    events: Arc<StreamEvents>,
    device_name: String,
    dropouts: DropoutTally,
}

impl AudioOutput {
    /// Slow - it opens a device (50-500 ms): never on the UI thread.
    fn open(shared: Arc<PlaybackShared>) -> Result<Self> {
        debug_assert_off_ui_thread("opening an audio output device");
        let device = cpal::default_host()
            .default_output_device()
            .context("no audio output device")
            .fix("connect speakers or headphones: the song plays once one is")?;
        let device_name = name_of(&device).unwrap_or_else(|| "the default audio output".to_owned());
        let events = Arc::new(StreamEvents::new(Direction::Output));
        let stream = build_stream(&device, shared, events.clone())
            .with_context(|| format!("could not open the audio output '{device_name}'"))
            .fix("make another device the system's default audio output")?;
        Ok(Self {
            _stream: stream,
            events,
            device_name,
            dropouts: DropoutTally::default(),
        })
    }
}

impl OutputStream for AudioOutput {
    fn device_name(&self) -> &str {
        &self.device_name
    }

    fn problem(&self) -> Option<Error> {
        self.events.problem()
    }

    fn log_events(&mut self) {
        self.events.log(&mut self.dropouts);
    }
}

fn build_stream(
    device: &cpal::Device,
    shared: Arc<PlaybackShared>,
    events: Arc<StreamEvents>,
) -> Result<cpal::Stream> {
    let config = device.default_output_config()?;
    if config.channels() == 0 {
        return Err(user_error!("the audio output has no channel"));
    }
    let mut renderer = Renderer::new(shared, config.sample_rate(), config.channels().into());
    let on_error = move |error: cpal::Error| events.record(error);
    let stream = match config.sample_format() {
        cpal::SampleFormat::F32 => device.build_output_stream(
            config.config(),
            move |data: &mut [f32], info: &cpal::OutputCallbackInfo| {
                renderer.render(data, Some(Instant::now()), latency(info), |sample| sample);
            },
            on_error,
            None,
        )?,
        cpal::SampleFormat::I16 => device.build_output_stream(
            config.config(),
            move |data: &mut [i16], info: &cpal::OutputCallbackInfo| {
                renderer.render(data, Some(Instant::now()), latency(info), |sample| {
                    (sample.clamp(-1.0, 1.0) * f32::from(i16::MAX)) as i16
                });
            },
            on_error,
            None,
        )?,
        format => {
            return Err(unsupported_error!(
                "the audio output's sample format {format:?} (only 32-bit float and 16-bit integer are supported)"
            ));
        }
    };
    stream.play()?;
    Ok(stream)
}

/// How long what a callback gives the device takes to be heard, as the stream reports it.
fn latency(info: &cpal::OutputCallbackInfo) -> std::time::Duration {
    let timestamp = info.timestamp();
    (timestamp.playback)
        .checked_duration_since(timestamp.callback)
        .unwrap_or_default()
}
