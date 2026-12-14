//! The playback through cpal: an output stream on the system's default output device, whose
//! real-time callback only reads the ring the read-ahead fills.

use super::Outputs;
use super::render::Renderer;
use super::shared::PlaybackShared;
use crate::devices::audio::DeviceStream;
use crate::devices::audio::capture::name_of;
use crate::devices::audio::stream::{Direction, OpenStream, StreamEvents};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SizedSample};
use std::sync::Arc;
use std::time::Duration;
use utils::{
    OptionExt, Result, ResultExt, debug_assert_off_ui_thread, unsupported_error, user_error,
};
use web_time::Instant;

/// The system's default output device, through cpal.
pub(super) struct SystemOutputs;

impl Outputs for SystemOutputs {
    /// Slow - it opens a device (50-500 ms): never on the UI thread.
    fn open(&self, shared: Arc<PlaybackShared>) -> Result<Box<dyn DeviceStream>> {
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
        Ok(Box::new(OpenStream::new(stream, events, device_name)))
    }

    fn advance(&self, _device_frames: usize) {}

    fn set_plugged(&self, _plugged: bool) {}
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
    let renderer = Renderer::new(shared, config.sample_rate(), config.channels().into());
    let stream = match config.sample_format() {
        cpal::SampleFormat::F32 => build::<f32>(device, &config, renderer, events)?,
        cpal::SampleFormat::I16 => build::<i16>(device, &config, renderer, events)?,
        format => {
            return Err(unsupported_error!(
                "the audio output's sample format {format:?} (only 32-bit float and 16-bit integer are supported)"
            ));
        }
    };
    stream.play()?;
    Ok(stream)
}

/// The output stream of samples `T`, `renderer` filling them.
fn build<T: SizedSample + FromSample<f32>>(
    device: &cpal::Device,
    config: &cpal::SupportedStreamConfig,
    mut renderer: Renderer,
    events: Arc<StreamEvents>,
) -> Result<cpal::Stream> {
    Ok(device.build_output_stream(
        config.config(),
        move |data: &mut [T], info: &cpal::OutputCallbackInfo| {
            renderer.render(data, Some(Instant::now()), latency(info));
        },
        move |error: cpal::Error| events.record(error),
        None,
    )?)
}

/// How long what a callback gives the device takes to be heard, as the stream reports it.
fn latency(info: &cpal::OutputCallbackInfo) -> Duration {
    let timestamp = info.timestamp();
    (timestamp.playback)
        .checked_duration_since(timestamp.callback)
        .unwrap_or_default()
}
