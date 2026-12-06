//! A buffer's elements stored another way: what a shader's array declares, when a column
//! arrives stored otherwise (a Table's 64-bit numbers bound as `array<f32>`, its sRGB colours as
//! linear ones, its angles in degrees as radians). On the CPU while uploading them, on the GPU by
//! a dispatch of its own; their encoding through the steps an image's texels take
//! (`EncodingConversion`), their format by their writer.

use super::{
    BufferElement, ElementBytes, ElementComponents, array_element_type, storage_buffer_spec,
};
use crate::gpu::buffer_pipeline::{PerElementPipeline, StorageAccess};
use crate::gpu::texel_conversion::encoding_conversion_wgsl;
use crate::prelude::*;
use slots::Scalar;

/// What an element is made of: a number, or a vector's components.
pub(super) trait Component: BufferElement + Copy {
    fn widened(self) -> Wide;
    /// `None` when `wide` does not fit.
    fn narrowed(wide: Wide) -> Option<Self>;
}

/// A component at its widest. Elements of one ValueType hold either floats or
/// integers, so a conversion never meets both.
#[derive(Clone, Copy, Debug)]
pub(super) enum Wide {
    Float(f64),
    Integer(i64),
}

impl std::fmt::Display for Wide {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Wide::Float(value) => write!(formatter, "{value}"),
            Wide::Integer(value) => write!(formatter, "{value}"),
        }
    }
}

macro_rules! impl_float_component {
    ($($component:ty),*) => { $(
        impl Component for $component {
            fn widened(self) -> Wide {
                Wide::Float(f64::from(self))
            }
            fn narrowed(wide: Wide) -> Option<Self> {
                match wide {
                    // To the nearest: a float loses precision, never fails.
                    Wide::Float(value) => Some(value as $component),
                    Wide::Integer(_) => None,
                }
            }
        }
    )* };
}

macro_rules! impl_integer_component {
    ($($component:ty),*) => { $(
        impl Component for $component {
            fn widened(self) -> Wide {
                Wide::Integer(i64::from(self))
            }
            fn narrowed(wide: Wide) -> Option<Self> {
                match wide {
                    Wide::Integer(value) => <$component>::try_from(value).ok(),
                    Wide::Float(_) => None,
                }
            }
        }
    )* };
}

impl_float_component!(f32, f64);
impl_integer_component!(i32, i64, u32);

/// A truth value is never converted - one encoding stores it - but is a
/// component as every element's is.
impl Component for super::BoolByte {
    fn widened(self) -> Wide {
        Wide::Integer(i64::from(self.get()))
    }
    fn narrowed(wide: Wide) -> Option<Self> {
        match wide {
            Wide::Integer(value) => Some(Self::from(value != 0)),
            Wide::Float(_) => None,
        }
    }
}

/// `elements`, stored as `from` laid out as `Source`, stored as `to`, laid out as
/// `Target`: one element of the same ValueType for each. A user error on an
/// integer `to` cannot hold: what the user wrote in a Table.
pub(super) fn converted<Source: ElementComponents, Target: ElementComponents>(
    from: &Stored,
    elements: &[u8],
    to: &Stored,
) -> Result<Box<dyn ElementBytes>> {
    let conversion = EncodingConversion::between(&from.encoding(), &to.encoding())?;
    let components: Vec<Source::Component> = bytemuck::pod_collect_to_vec(elements);
    let (source_len, target_len) = (
        components_per_element::<Source>(),
        components_per_element::<Target>(),
    );
    let narrowed = |wide: Wide| {
        Target::Component::narrowed(wide).ok_or_else(|| {
            let (min, max) = integer_range(&to.format());
            user_error!("{wide} does not fit an array of {to:?}")
                .fix(format!("keep the column's values between {min} and {max}"))
        })
    };
    let converted = match conversion {
        // Component by component, integers among them: only the format changes.
        EncodingConversion::Unchanged => {
            if source_len != target_len {
                return Err(internal_error!(
                    "an element of {source_len} components converted into one of {target_len}"
                ));
            }
            (components.into_iter())
                .map(|component| narrowed(component.widened()))
                .collect::<Result<Vec<_>>>()?
        }
        EncodingConversion::Texel(_) | EncodingConversion::Angle { .. } => {
            let mut converted = Vec::with_capacity(components.len() / source_len * target_len);
            let mut floats = Vec::with_capacity(source_len);
            for element in components.chunks_exact(source_len) {
                floats.clear();
                for component in element {
                    floats.push(match component.widened() {
                        Wide::Float(value) => value,
                        Wide::Integer(_) => {
                            return Err(internal_error!("a colour or an angle of integers"));
                        }
                    });
                }
                for component in conversion.applied_to(&floats)?.into_iter().take(target_len) {
                    converted.push(narrowed(Wide::Float(component))?);
                }
            }
            converted
        }
    };
    Ok(Box::new(converted))
}

fn components_per_element<Element: ElementComponents>() -> usize {
    size_of::<Element>() / size_of::<Element::Component>()
}

/// The integers a format's components hold.
fn integer_range(format: &Format) -> (i64, i64) {
    match *format {
        Format::I32 => (i64::from(i32::MIN), i64::from(i32::MAX)),
        Format::U32 => (0, i64::from(u32::MAX)),
        _ => (i64::MIN, i64::MAX),
    }
}

/// `source`, `len` elements stored as `from` on the GPU, converted into a buffer stored as
/// `to`, recorded in the frame. A colour or an angle is converted as on the
/// CPU; of an integer, only a signedness changes: a shader's arrays hold
/// 32-bit components alone, so a float or an integer is always one width
/// there. A negative integer becomes 0 in an unsigned
/// one, and one past `i32::MAX` becomes it in a signed one: the GPU cannot
/// report one that does not fit.
pub(super) fn converted_on_gpu(
    source: &PooledBuffer,
    len: usize,
    from: Stored,
    to: Stored,
    ctx: &mut FrameContext<'_>,
) -> Result<(PooledBuffer, u64)> {
    let element_size = super::buffer_element_size_in_bytes(&to)?;
    let size_in_bytes = element_size * len as u64;
    let destination = ctx
        .store
        .acquire_buffer(ctx.gpu, &storage_buffer_spec(size_in_bytes))?;
    // Built once per pair of descriptions.
    let conversion = ctx
        .store
        .memo(Key::of(&("buffer conversion", from, to)), || {
            PerElementPipeline::new(
                ctx.gpu,
                "buffer conversion",
                conversion_wgsl(&from, &to)?,
                &[StorageAccess::ReadOnly, StorageAccess::ReadWrite],
            )
        })?;
    conversion.dispatch(
        &[(source, size_in_bytes), (&destination, size_in_bytes)],
        len as u64,
        ctx,
    )?;
    Ok((destination, size_in_bytes))
}

/// The shader converting an array stored as `from` into one stored as `to`. Errs on a pair a
/// shader's arrays never hold, or whose integers differ by more than signedness.
fn conversion_wgsl(from: &Stored, to: &Stored) -> Result<String> {
    let unsupported = || unsupported_error!("converting a buffer of {from:?} to {to:?} on the GPU");
    let (from_type, to_type) = (
        array_element_type(from).ok_or_else(unsupported)?.wgsl(),
        array_element_type(to).ok_or_else(unsupported)?.wgsl(),
    );
    let converted = match EncodingConversion::between(&from.encoding(), &to.encoding())? {
        // A float or an integer is always one width in a shader's array: only a signedness
        // changes.
        EncodingConversion::Unchanged if from.format() != to.format() => {
            let clamped = match (from.format().scalar, to.format().scalar) {
                (Scalar::Int, Scalar::Uint) => format!("max(value, {from_type}(0))"),
                (Scalar::Uint, Scalar::Int) => format!("min(value, {from_type}(2147483647u))"),
                _ => return Err(unsupported()),
            };
            format!("{to_type}({clamped})")
        }
        conversion => conversion.wgsl("value")?,
    };
    Ok(PerElementPipeline::wgsl(
        &format!(
            r"
@group(0) @binding(0) var<storage, read> source: array<{from_type}>;
@group(0) @binding(1) var<storage, read_write> destination: array<{to_type}>;
{}",
            encoding_conversion_wgsl()
        ),
        &format!(
            r"
    let value = source[index];
    destination[index] = {converted};"
        ),
    ))
}

/// `elements` mapped on the GPU by `expression`, of `source[index]`, in a
/// shader `prelude` begins: what a test compares with the CPU.
#[cfg(test)]
pub(crate) fn mapped_on_gpu(
    runtime: &crate::Runtime,
    prelude: &str,
    expression: &str,
    elements: &[[f32; 4]],
) -> Vec<[f32; 4]> {
    let stored = Stored::VECTOR4_F32;
    let wgsl = PerElementPipeline::wgsl(
        &format!(
            r"
@group(0) @binding(0) var<storage, read> source: array<vec4<f32>>;
@group(0) @binding(1) var<storage, read_write> destination: array<vec4<f32>>;
{prelude}"
        ),
        &format!("    destination[index] = {expression};"),
    );
    let store = CacheStore::default();
    crate::graph::in_frame(runtime, &store, 1, |ctx| {
        let source = super::BufferData::from_cpu(Key::of(&"source"), elements.to_vec());
        let (source, size_in_bytes) = source.to_gpu_buffer(stored, ctx).unwrap();
        let destination = ctx
            .store
            .acquire_buffer(ctx.gpu, &storage_buffer_spec(size_in_bytes))
            .unwrap();
        PerElementPipeline::new(
            ctx.gpu,
            "mapped on the GPU",
            wgsl,
            &[StorageAccess::ReadOnly, StorageAccess::ReadWrite],
        )
        .unwrap()
        .dispatch(
            &[(&source, size_in_bytes), (&destination, size_in_bytes)],
            elements.len() as u64,
            ctx,
        )
        .unwrap();
        super::BufferData::from_gpu(Key::of(&"mapped"), destination, size_in_bytes, stored)
            .unwrap()
            .to_cpu(ctx)
            .unwrap()
            .elements::<[f32; 4]>()
            .unwrap()
            .to_vec()
    })
}
