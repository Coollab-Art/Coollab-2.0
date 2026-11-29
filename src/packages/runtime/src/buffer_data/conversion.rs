//! A buffer's elements in another encoding of their kind: what a shader's
//! array declares, when a column arrives in another one (a Table's 64-bit
//! numbers bound as `array<f32>`, its sRGB colours as linear ones, its
//! angles in degrees as radians). On the CPU while uploading them, on the
//! GPU by a dispatch of its own, each through the steps an image's texels
//! take (`TexelConversion`).

use super::{
    BufferElement, ElementBytes, ElementComponents, array_element_type, storage_buffer_spec,
};
use crate::gpu::buffer_pipeline::{PerElementPipeline, StorageAccess};
use crate::gpu::texel_conversion::encoding_conversion_wgsl;
use crate::prelude::*;
use slots::IntWidth;

/// What an element is made of: a number, or a vector's components.
pub(super) trait Component: BufferElement + Copy {
    fn widened(self) -> Wide;
    /// `None` when `wide` does not fit.
    fn narrowed(wide: Wide) -> Option<Self>;
}

/// A component at its widest. Elements of one kind hold either floats or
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

/// `elements`, of `from` laid out as `Source`, in `to`, laid out as
/// `Target`: one element of the same kind for each. A user error on an
/// integer `to` cannot hold: what the user wrote in a Table.
pub(super) fn converted<Source: ElementComponents, Target: ElementComponents>(
    from: &Encoding,
    elements: &[u8],
    to: &Encoding,
) -> Result<Box<dyn ElementBytes>> {
    let conversion = EncodingConversion::between(from, to)?;
    let components: Vec<Source::Component> = bytemuck::pod_collect_to_vec(elements);
    let (source_len, target_len) = (
        components_per_element::<Source>(),
        components_per_element::<Target>(),
    );
    let narrowed = |wide: Wide| {
        Target::Component::narrowed(wide).ok_or_else(|| {
            let (min, max) = integer_range(to);
            user_error!("{wide} does not fit an array of {to:?}")
                .fix(format!("keep the column's values between {min} and {max}"))
        })
    };
    let converted = match conversion {
        // Component by component, integers among them.
        EncodingConversion::Unchanged | EncodingConversion::Components => {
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
            let mut floats = [0.; 4];
            for element in components.chunks_exact(source_len) {
                let floats = &mut floats[..element.len()];
                for (float, component) in floats.iter_mut().zip(element) {
                    *float = match component.widened() {
                        Wide::Float(value) => value,
                        Wide::Integer(_) => {
                            return Err(internal_error!("a colour or an angle of integers"));
                        }
                    };
                }
                for component in conversion.applied_to(floats)?.into_iter().take(target_len) {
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

/// The integers an encoding's components hold.
fn integer_range(encoding: &Encoding) -> (i64, i64) {
    match encoding.int_width() {
        Some(IntWidth::I32) => (i64::from(i32::MIN), i64::from(i32::MAX)),
        Some(IntWidth::U32) => (0, i64::from(u32::MAX)),
        Some(IntWidth::I64) | None => (i64::MIN, i64::MAX),
    }
}

/// `source`, `len` elements of `from` on the GPU, converted into a buffer of
/// `to`, recorded in the frame. A colour or an angle is converted as on the
/// CPU; of an integer, only a signedness changes: a shader's arrays hold
/// 32-bit components alone, so a float or an integer is always one width
/// there. A negative integer becomes 0 in an unsigned
/// one, and one past `i32::MAX` becomes it in a signed one: the GPU cannot
/// report one that does not fit.
pub(super) fn converted_on_gpu(
    source: &PooledBuffer,
    len: usize,
    from: Encoding,
    to: Encoding,
    ctx: &mut FrameContext<'_>,
) -> Result<(PooledBuffer, u64)> {
    let element_size = super::buffer_element_size_in_bytes(&to)?;
    let size_in_bytes = element_size * len as u64;
    let destination = ctx
        .store
        .acquire_buffer(ctx.gpu, &storage_buffer_spec(size_in_bytes))?;
    // Built once per pair of encodings.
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

/// The shader converting an array of `from` into one of `to`. Errs on a pair
/// a shader's arrays never hold, or whose integers differ by more than
/// signedness.
fn conversion_wgsl(from: &Encoding, to: &Encoding) -> Result<String> {
    let unsupported = || unsupported_error!("converting a buffer of {from:?} to {to:?} on the GPU");
    let (from_type, to_type) = (
        array_element_type(from).ok_or_else(unsupported)?.wgsl(),
        array_element_type(to).ok_or_else(unsupported)?.wgsl(),
    );
    let converted = match EncodingConversion::between(from, to)? {
        // A float or an integer is always one width in a shader's array.
        EncodingConversion::Components => {
            let clamped = match (from.int_width(), to.int_width()) {
                (Some(IntWidth::I32), Some(IntWidth::U32)) => format!("max(value, {from_type}(0))"),
                (Some(IntWidth::U32), Some(IntWidth::I32)) => {
                    format!("min(value, {from_type}(2147483647u))")
                }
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
    let encoding = Encoding::Vector4(FloatWidth::F32);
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
        let (source, size_in_bytes) = source.to_gpu_buffer(encoding, ctx).unwrap();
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
        super::BufferData::from_gpu(Key::of(&"mapped"), destination, size_in_bytes, encoding)
            .unwrap()
            .to_cpu(ctx)
            .unwrap()
            .elements::<[f32; 4]>()
            .unwrap()
            .to_vec()
    })
}
