//! The WGSL a ValueFunction's conversion writes to convert one number as a wire's value conversion
//! says (`slots::ResolvedValueConversion`): the functions `value_conversion.wgsl` declares, and
//! the calls of them [`fit_wgsl`] and [`affine_wgsl`] write.

use slots::{Affine, REC_709_LUMINANCE_WEIGHTS, ResolvedFit};
use std::sync::LazyLock;
use utils::{Clamped, Result, user_error};

/// `value_conversion.wgsl`, with [`luminance_wgsl`]'s function. Written once: every
/// ValueFunction's shader declares them.
pub(crate) fn value_conversion_wgsl() -> &'static str {
    static WGSL: LazyLock<String> =
        LazyLock::new(|| include_str!("value_conversion.wgsl").to_owned() + &luminance_wgsl());
    &WGSL
}

/// The `f32` WGSL expression `value`, an `f32` expression, fitted as `fit` says, by the function
/// of [`value_conversion_wgsl`] it calls. An infinite bound of a clamp is written as the largest
/// `f32`, which no WGSL literal goes beyond. A user error on a bound beyond an `f32`'s range.
pub(crate) fn fit_wgsl(fit: ResolvedFit, value: &str) -> Result<String> {
    Ok(match fit {
        ResolvedFit::Clamp { min, max } => {
            let bound =
                |bound: f64| wgsl_float_literal(bound.clamped(f32::MIN.into(), f32::MAX.into()));
            format!("clamp({value}, {}, {})", bound(min.0)?, bound(max.0)?)
        }
        ResolvedFit::Wrap { start, period } => format!(
            "wrapped_into({value}, {}, {})",
            wgsl_float_literal(start.0)?,
            wgsl_float_literal(period.0)?
        ),
        ResolvedFit::Remap(affine) => affine_wgsl(affine, value)?,
    })
}

/// The `f32` WGSL expression `value`, an `f32` expression, mapped by `affine`, by the function of
/// [`value_conversion_wgsl`] it calls. A user error as [`fit_wgsl`].
pub(crate) fn affine_wgsl(affine: Affine, value: &str) -> Result<String> {
    Ok(format!(
        "affine_mapped({value}, {}, {})",
        wgsl_float_literal(affine.scale.0)?,
        wgsl_float_literal(affine.offset.0)?
    ))
}

/// `value` as a WGSL `f32` literal, parenthesized when negative. A user error beyond an `f32`'s
/// range.
pub(crate) fn wgsl_float_literal(value: f64) -> Result<String> {
    let single = value as f32;
    if !single.is_finite() {
        return Err(
            user_error!("{value} is beyond what a shader's 32-bit numbers hold")
                .fix("choose a number between -3.4e38 and 3.4e38"),
        );
    }
    Ok(if single < 0. {
        format!("({single:?})")
    } else {
        format!("{single:?}")
    })
}

/// The WGSL function `luminance(rgb: vec3<f32>) -> f32`, the luminance of a linear colour
/// ([`REC_709_LUMINANCE_WEIGHTS`]).
pub(crate) fn luminance_wgsl() -> String {
    let [red, green, blue] = REC_709_LUMINANCE_WEIGHTS;
    format!(
        "fn luminance(rgb: vec3<f32>) -> f32 {{ return dot(rgb, vec3<f32>({red:?}, {green:?}, {blue:?})); }}\n"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_utils::run_on_the_gpu;
    use utils::FloatBits;

    /// Each fit a ValueFunction's conversion writes fits a number on the GPU as
    /// `ResolvedFit::fitted` does on the CPU: below, inside and past the domain, a
    /// negative one wrapped included.
    #[test]
    fn every_fit_is_applied_on_the_gpu_as_on_the_cpu() {
        let samples = [-2.75, -0.5, 0.0, 0.25, 1.0, 3.5];
        let fits = [
            ResolvedFit::Clamp {
                min: FloatBits(0.),
                max: FloatBits(1.),
            },
            ResolvedFit::Clamp {
                min: FloatBits(0.),
                max: FloatBits(f64::INFINITY),
            },
            ResolvedFit::Wrap {
                start: FloatBits(-1.),
                period: FloatBits(2.),
            },
            ResolvedFit::Remap(Affine::new(-0.5, 1.)),
        ];
        let mut body = String::new();
        for (fit_index, fit) in fits.iter().enumerate() {
            for (sample_index, sample) in samples.iter().enumerate() {
                let fitted = fit_wgsl(*fit, &wgsl_float_literal(*sample).unwrap()).unwrap();
                let index = fit_index * samples.len() + sample_index;
                body += &format!("    results[{index}] = bitcast<u32>({fitted});\n");
            }
        }
        let words = run_on_the_gpu(
            value_conversion_wgsl(),
            &[],
            &body,
            fits.len() * samples.len(),
        );
        for (fit_index, fit) in fits.iter().enumerate() {
            for (sample_index, sample) in samples.iter().enumerate() {
                let gpu = f32::from_bits(words[fit_index * samples.len() + sample_index]);
                let cpu = fit.fitted((*sample).into()) as f32;
                assert!(
                    (gpu - cpu).abs() <= 1e-5,
                    "{fit:?} of {sample}: {gpu} on the GPU, {cpu} on the CPU"
                );
            }
        }
    }
}
