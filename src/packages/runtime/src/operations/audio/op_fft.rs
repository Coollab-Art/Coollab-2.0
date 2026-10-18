use crate::prelude::*;
use derivative::Derivative;
use realfft::RealFftPlanner;

#[derive(Debug, Clone)]
pub struct OpFftDesc {
    pub label: Option<String>,
    pub audio: InputPin<DtyBuffer>,
    /// How many frequency bins to output.
    pub output_sample_count: u32,
}

impl OpFftDesc {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        vec![self.audio.from]
    }
}

/// FFT of a single-channel Buffer. Use PerChannel to apply to multi-channel data.
#[derive(Derivative)]
#[derivative(Debug)]
pub struct OpFFT {
    desc: OpFftDesc,
    #[derivative(Debug = "ignore")]
    planner: RealFftPlanner<f32>,
}

impl OpFFT {
    pub fn new(desc: &OpFftDesc) -> Self {
        Self {
            desc: desc.clone(),
            planner: RealFftPlanner::new(),
        }
    }
}

impl Operation for OpFFT {
    fn label(&self) -> &str {
        self.desc.label.as_deref().unwrap_or("FFT")
    }

    fn execute(&mut self, ctx: &mut GpuContext) -> Result<Vec<Data>> {
        let Data::Buffer(samples) = ctx.resolve_data(self.desc.audio.from)? else {
            return Err(internal_error!(
                "the FFT node was wired to something other than a buffer"
            ));
        };

        if samples.is_empty() {
            return Ok(vec![Data::Buffer(Arc::new(vec![
                0.0;
                self.desc.output_sample_count
                    as usize
            ]))]);
        }

        let fft = self.planner.plan_fft_forward(samples.len());
        let magnitudes = compute_fft_magnitude(samples.as_slice(), &fft)?;
        let result = max_downsample(&magnitudes, self.desc.output_sample_count as usize);

        Ok(vec![Data::Buffer(Arc::new(result))])
    }

    fn kind(&self) -> OpKind {
        OpKind::Cpu
    }

    fn version(&self, ctx: &ResolveContext) -> Result<OpVersion> {
        ctx.version_from_inputs(&self.desc.inputs())
    }
}

/// Applies a Hann window before the FFT to reduce spectral leakage.
fn compute_fft_magnitude(
    samples: &[f32],
    fft: &std::sync::Arc<dyn realfft::RealToComplex<f32>>,
) -> Result<Vec<f32>> {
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
    // Fails only on buffers of the wrong length: ours to size.
    fft.process(&mut windowed, &mut spectrum)
        .internal_context("the FFT was given buffers of the wrong length")?;

    // A real FFT of N samples produces N/2+1 frequency bins (DC to Nyquist).
    // No 1/N normalization: ISF hosts pass raw magnitudes and let the shader's gain control
    // handle scaling.
    Ok(spectrum.iter().map(|c| c.norm()).collect())
}

/// Taking the max of each group preserves frequency peaks, matching the VVISFKit reference implementation for audioFFT.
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
