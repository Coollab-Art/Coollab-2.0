use crate::prelude::*;
use slots::AUDIO_CHANNELS;
use slots::prelude::{FrequencyValue, Value};

/// The audio role's argument of a driver that hears nothing: no sample at all, which every
/// reader pads with silence to its window.
pub fn silent_audio_argument() -> Vec<Data> {
    /// The rate a silence claims: the rate audio devices commonly run at.
    const SAMPLE_RATE_IN_HERTZ: f64 = 48_000.0;
    audio_argument([Vec::new(), Vec::new()], SAMPLE_RATE_IN_HERTZ)
}

/// What a driver gives for the audio role (`InheritedRole::Audio`): the samples of each of its
/// channels (`slots::AUDIO_CHANNELS`, left then right), as long as each other, each column keyed
/// by its samples, then their sample rate.
pub fn audio_argument(
    channels: [Vec<f32>; AUDIO_CHANNELS.len()],
    sample_rate_in_hertz: f64,
) -> Vec<Data> {
    channels
        .into_iter()
        .map(|samples| Data::Buffer(BufferData::from_cpu_keyed_by_content(samples)))
        .chain([Data::Value(Value::Frequency(FrequencyValue(
            sample_rate_in_hertz,
        )))])
        .collect()
}
