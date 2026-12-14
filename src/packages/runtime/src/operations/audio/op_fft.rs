use crate::prelude::*;
use realfft::{RealFftPlanner, RealToComplex};

/// The magnitudes of a buffer's FFT, `output_bin_count` of them, in F32.
/// One column at a time: a Table's columns each get their own
/// (`HirForEachColumn`).
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpFft {
    pub audio: InputPin<DtyBuffer<DtyNumber>>,
    pub output_bin_count: u32,
}

/// A forward FFT of one length: planning it is the expensive part, so every
/// FFT of that length shares one, through the store.
struct FftPlan(Arc<dyn RealToComplex<f32>>);

impl Execute for OpFft {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let buffer = ctx.resolve(&self.audio)?;
        let samples = buffer.elements::<f32>()?;

        if samples.is_empty() {
            return Ok(ExecuteOutcome::Ready(vec![Data::Buffer(
                BufferData::from_cpu(
                    ctx.output_key(0),
                    vec![0.0f32; self.output_bin_count as usize],
                ),
            )]));
        }

        let magnitudes = fft_magnitudes(ctx, samples)?;
        let result = max_downsample(&magnitudes, self.output_bin_count as usize);

        Ok(ExecuteOutcome::Ready(vec![Data::Buffer(
            BufferData::from_cpu(ctx.output_key(0), result),
        )]))
    }
}

impl OpTraits for OpFft {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: false,
        makes_device_objects: false,
        warmable: true,
        reads_files: false,
        placeholder_while_pending: |_| None,
        keying: Keying::Kind(|_| KeyKind::Pure),
        unsupported: || None,
    };
}

/// The Hann window's weights over one length, computed once and shared like its [`FftPlan`].
struct HannWindow(Vec<f32>);

/// The magnitudes of the FFT of `samples` under a Hann window, from DC to Nyquist: `len / 2 + 1`
/// of them, unnormalized.
pub(super) fn fft_magnitudes(ctx: &mut GpuContext, samples: &[f32]) -> Result<Vec<f32>> {
    let length = samples.len();
    if length == 0 {
        return Err(internal_error!("an FFT of no sample, which has no plan"));
    }
    let plan = ctx.shared.store.memo(Key::of(&length), || {
        Ok(FftPlan(RealFftPlanner::new().plan_fft_forward(length)))
    })?;
    let window = (ctx.shared.store).memo(Key::of(&length), || {
        Ok(HannWindow(hann_window(length).collect()))
    })?;
    compute_fft_magnitude(samples, &window.0, &plan.0)
}

/// The magnitudes of the FFT of `samples` weighted by `window`, of the same length: a Hann
/// window reduces spectral leakage.
pub(super) fn compute_fft_magnitude(
    samples: &[f32],
    window: &[f32],
    fft: &Arc<dyn RealToComplex<f32>>,
) -> Result<Vec<f32>> {
    let mut windowed: Vec<f32> = (samples.iter().zip(window))
        .map(|(sample, weight)| sample * weight)
        .collect();

    let mut spectrum = fft.make_output_vec();
    // Fails only on buffers of the wrong length: ours to size.
    fft.process(&mut windowed, &mut spectrum)
        .internal_context("the FFT was given buffers of the wrong length")?;

    // A real FFT of N samples produces N/2+1 frequency bins (DC to Nyquist).
    // No 1/N normalization: ISF hosts pass raw magnitudes and let the shader's gain control
    // handle scaling.
    Ok(spectrum.iter().map(|bin| bin.norm()).collect())
}

/// The Hann window's weights over `sample_count` samples. One sample has
/// nothing to taper: its weight is 1, where the formula would divide 0 by 0.
pub(super) fn hann_window(sample_count: usize) -> impl Iterator<Item = f32> {
    (0..sample_count).map(move |index| {
        if sample_count == 1 {
            return 1.0;
        }
        let phase = 2.0 * std::f32::consts::PI * index as f32 / (sample_count - 1) as f32;
        0.5 * (1.0 - phase.cos())
    })
}

/// Taking the max of each group preserves frequency peaks, matching the VVISFKit reference implementation for audioFFT.
fn max_downsample(magnitudes: &[f32], output_bin_count: usize) -> Vec<f32> {
    if magnitudes.is_empty() || output_bin_count == 0 {
        return vec![0.0; output_bin_count];
    }
    if magnitudes.len() <= output_bin_count {
        let mut result = magnitudes.to_vec();
        result.resize(output_bin_count, 0.0);
        return result;
    }
    let source_count = magnitudes.len();
    (0..output_bin_count)
        .map(|bin| {
            let start = bin * source_count / output_bin_count;
            let end = (bin + 1) * source_count / output_bin_count;
            magnitudes
                .iter()
                .take(end)
                .skip(start)
                .copied()
                .fold(0.0f32, f32::max)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_sample_gives_a_finite_spectrum() {
        let fft = RealFftPlanner::new().plan_fft_forward(1);
        let magnitudes = compute_fft_magnitude(&[0.5], &[1.0], &fft).unwrap();
        assert!(magnitudes.iter().all(|magnitude| magnitude.is_finite()));
    }
}
