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
    /// Channels of unequal lengths are our bug.
    pub fn new(channels: Vec<Arc<Vec<f32>>>) -> Result<Self> {
        let mut lengths = channels.iter().map(|channel| channel.len());
        let first = lengths.next();
        if lengths.any(|length| Some(length) != first) {
            let lengths: Vec<usize> = channels.iter().map(|channel| channel.len()).collect();
            return Err(internal_error!(
                "a multi-channel buffer's channels are of unequal lengths: {lengths:?}"
            ));
        }
        Ok(Self { channels })
    }

    pub fn num_samples(&self) -> u32 {
        self.channels
            .first()
            .map_or(0, |channel| channel.len() as u32)
    }

    pub fn num_channels(&self) -> u32 {
        self.channels.len() as u32
    }

    pub fn into_channels(self) -> Vec<Arc<Vec<f32>>> {
        self.channels
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn channels_of_unequal_lengths_are_refused() {
        let channels = vec![Arc::new(vec![0.0; 4]), Arc::new(vec![0.0; 5])];
        assert!(MultiChannelBufferData::new(channels).is_err());
    }
}
