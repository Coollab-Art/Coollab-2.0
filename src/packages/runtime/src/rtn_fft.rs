use crate::prelude::*;
use derivative::Derivative;
use realfft::RealFftPlanner;

/// Computes FFT on a single-channel Buffer.
/// Accepts Buffer, returns Buffer. Use PerChannel to apply to multi-channel data.
#[derive(Derivative)]
#[derivative(Debug)]
pub struct RtnFFT {
    label: String,
    input_node_idx: RuntimeNodeIndex,
    output_sample_count: u32,
    #[derivative(Debug = "ignore")]
    planner: RealFftPlanner<f32>,
}

impl RtnFFT {
    pub fn new(desc: &RtnFFTDesc) -> Self {
        Self {
            label: desc.label.clone().unwrap_or_else(|| "FFT".into()),
            input_node_idx: desc.input_node,
            output_sample_count: desc.output_sample_count,
            planner: RealFftPlanner::new(),
        }
    }
}

impl RuntimeNode for RtnFFT {
    fn label(&self) -> &str {
        &self.label
    }

    fn execute(&mut self, ctx: &mut ExecutionContext) -> Result<RuntimeData> {
        let input = ctx.node_outputs[self.input_node_idx.0]
            .as_ref()
            .ok_or("FFT node: input node has no output")?;

        let samples = match &input.data {
            RuntimeData::Buffer(samples) => samples,
            other => {
                return Err(
                    format!("FFT node expects Buffer input, got {other:?}").into(),
                )
            }
        };

        if samples.is_empty() {
            return Ok(RuntimeData::Buffer(vec![
                0.0;
                self.output_sample_count as usize
            ]));
        }

        let fft = self.planner.plan_fft_forward(samples.len());
        let magnitudes = compute_fft_magnitude(samples, &fft);
        let result = max_downsample(&magnitudes, self.output_sample_count as usize);

        Ok(RuntimeData::Buffer(result))
    }

    fn kind(&self) -> NodeKind {
        NodeKind::Cpu
    }

    fn version(&self, ctx: &VersionContext) -> Result<NodeVersion> {
        Ok(NodeVersion::DependsOn(
            ctx.node_version(&self.input_node_idx),
        ))
    }
}

/// Compute FFT magnitude spectrum for a single channel.
/// Applies a Hann window before the FFT to reduce spectral leakage.
fn compute_fft_magnitude(
    samples: &[f32],
    fft: &std::sync::Arc<dyn realfft::RealToComplex<f32>>,
) -> Vec<f32> {
    let n = samples.len();

    // Apply Hann window
    let mut windowed: Vec<f32> = samples
        .iter()
        .enumerate()
        .map(|(i, &s)| {
            let window =
                0.5 * (1.0 - (2.0 * std::f32::consts::PI * i as f32 / (n - 1) as f32).cos());
            s * window
        })
        .collect();

    // Compute forward FFT
    let mut spectrum = fft.make_output_vec();
    if fft.process(&mut windowed, &mut spectrum).is_err() {
        // TODO return the error
        return vec![0.0; n];
    }

    // A real FFT of N samples produces N/2+1 frequency bins (DC to Nyquist).
    // No 1/N normalization: ISF hosts pass raw magnitudes and let the shader's gain control
    // handle scaling.
    spectrum.iter().map(|c| c.norm()).collect()
}

/// Downsample by taking the max value of each group.
/// Preserves frequency peaks, matching the VVISFKit reference implementation for audioFFT.
fn max_downsample(samples: &[f32], output_sample_count: usize) -> Vec<f32> {
    if samples.is_empty() || output_sample_count == 0 {
        return vec![0.0; output_sample_count];
    }
    if samples.len() <= output_sample_count {
        let mut result = samples.to_vec();
        result.resize(output_sample_count, 0.0);
        return result;
    }
    let source_count = samples.len();
    let mut result = Vec::with_capacity(output_sample_count);
    for i in 0..output_sample_count {
        let start = i * source_count / output_sample_count;
        let end = (i + 1) * source_count / output_sample_count;
        let max_val = samples[start..end].iter().cloned().fold(0.0f32, f32::max);
        result.push(max_val);
    }
    result
}
