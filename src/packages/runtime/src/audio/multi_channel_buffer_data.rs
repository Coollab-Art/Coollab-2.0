use crate::prelude::*;

/// Multi-channel CPU-side buffer - each channel is a row of float samples (e.g.
/// audio waveforms). Pure CPU data; `OpMultiChannelBufferToImage` owns the
/// buffer-to-texture upload and layout. See `56-ISF Audio.md`.
#[derive(Clone, Debug)]
pub struct MultiChannelBufferData {
    /// One channel per `Arc<Vec<f32>>`. All channels have the same length.
    /// `Arc` so cloning the struct (via `Data::clone`) doesn't deep-copy sample data.
    channels: Vec<Arc<Vec<f32>>>,
}

impl MultiChannelBufferData {
    /// All channels must have the same length.
    pub fn new(channels: Vec<Arc<Vec<f32>>>) -> Self {
        debug_assert!(
            channels.windows(2).all(|w| w[0].len() == w[1].len()),
            "All channels must have the same length"
        );
        Self { channels }
    }

    pub fn num_samples(&self) -> u32 {
        self.channels.first().map_or(0, |c| c.len() as u32)
    }

    pub fn num_channels(&self) -> u32 {
        self.channels.len() as u32
    }

    pub fn into_channels(self) -> Vec<Arc<Vec<f32>>> {
        self.channels
    }
}
