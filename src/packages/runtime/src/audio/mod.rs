//! The capture of an audio input device, which nothing calls since a driver fills the audio
//! role: the audio plan's step 3 moves it into the `control` package, beside MIDI.
#![expect(
    dead_code,
    unused_imports,
    reason = "the audio plan's step 3 moves the capture into `control`, which calls it"
)]

mod capture;

pub use capture::{AudioCapture, AudioDeviceInfo};
