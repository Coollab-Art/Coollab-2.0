//! The capture of an audio input device, which nothing calls since a driver fills the audio
//! role: it moves into the `control` package, beside MIDI, whose devices then feed the
//! editor's driver.
#![expect(
    dead_code,
    unused_imports,
    reason = "moving into `control`, whose audio input feeds the editor's driver"
)]

mod capture;

pub use capture::{AudioCapture, AudioDeviceInfo};
