//! The capture of an audio input device through cpal: its stream runs on cpal's real-time thread,
//! which only writes into a [`Ring`]. See `56-ISF Audio.md`.

use super::stream::{Direction, DropoutTally, StreamEvents};
use super::{AudioDevice, AudioInputChoice, Capture, Ring};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::sync::Arc;
use std::time::Duration;
use utils::{
    Error, OptionExt, Result, ResultExt, debug_assert_off_ui_thread, unsupported_error, user_error,
};

/// An input device captured for as long as it lives.
pub(super) struct AudioCapture {
    _stream: cpal::Stream,
    ring: Ring,
    events: Arc<StreamEvents>,
    device_name: String,
    dropouts: DropoutTally,
}

/// The system's input devices.
pub(super) fn input_devices() -> Result<Vec<AudioDevice>> {
    debug_assert_off_ui_thread("listing the audio input devices");
    Ok(listed_input_devices(&cpal::default_host())?
        .map(|(device, _)| device)
        .collect())
}

/// `host`'s input devices, each with what a user picks it by.
fn listed_input_devices(
    host: &cpal::Host,
) -> Result<impl Iterator<Item = (AudioDevice, cpal::Device)>> {
    let devices = host
        .input_devices()
        .context("could not list the audio input devices")?;
    // A device whose name can't be read has nothing to show it by.
    Ok(devices.filter_map(|device| {
        let described = AudioDevice {
            id: device.id().ok().map(|id| id.to_string()),
            name: name_of(&device)?,
        };
        Some((described, device))
    }))
}

impl AudioCapture {
    /// Slow - it enumerates the devices, then opens one (50-500 ms): never on the UI thread. Its
    /// ring keeps `history` per channel at first.
    pub(super) fn open(choice: &AudioInputChoice, history: Duration) -> Result<Self> {
        debug_assert_off_ui_thread("opening an audio input device");
        let host = cpal::default_host();
        let device = match choice {
            AudioInputChoice::Default => host
                .default_input_device()
                .context("no default audio input device")
                .fix("connect a microphone or another audio input")?,
            AudioInputChoice::Device(wanted) => wanted.find_among(listed_input_devices(&host)?)?,
        };
        let device_name = name_of(&device).unwrap_or_else(|| "the default audio input".to_owned());
        let (stream, ring, events) = open_stream(&device, history)
            .with_context(|| format!("could not open the audio input '{device_name}'"))
            .fix("pick another audio input")?;
        Ok(Self {
            _stream: stream,
            ring,
            events,
            device_name,
            dropouts: DropoutTally::default(),
        })
    }
}

impl Capture for AudioCapture {
    fn ring(&self) -> Ring {
        self.ring.clone()
    }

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

/// The capture of `device`, its ring holding `history` at first.
fn open_stream(
    device: &cpal::Device,
    history: Duration,
) -> Result<(cpal::Stream, Ring, Arc<StreamEvents>)> {
    let config = device.default_input_config()?;
    if config.channels() == 0 {
        return Err(user_error!("the audio input has no channel"));
    }
    let ring = Ring::new(config.channels().into(), config.sample_rate(), history);
    let events = Arc::new(StreamEvents::new(Direction::Input));
    let stream = build_stream(device, &config, ring.clone(), events.clone())?;
    Ok((stream, ring, events))
}

fn build_stream(
    device: &cpal::Device,
    config: &cpal::SupportedStreamConfig,
    ring: Ring,
    events: Arc<StreamEvents>,
) -> Result<cpal::Stream> {
    let stream = match config.sample_format() {
        cpal::SampleFormat::F32 => device.build_input_stream(
            config.config(),
            move |data: &[f32], _: &cpal::InputCallbackInfo| ring.write_interleaved(data),
            move |error: cpal::Error| events.record(error),
            None,
        )?,
        format => {
            return Err(unsupported_error!(
                "the audio input's sample format {format:?} (only 32-bit float is supported)"
            )
            .fix("pick another audio input device"));
        }
    };
    stream.play()?;
    Ok(stream)
}

/// `device`'s name, `None` when it can't be read.
pub(super) fn name_of(device: &cpal::Device) -> Option<String> {
    device
        .description()
        .ok()
        .map(|description| description.to_string())
}
