//! A buffer's elements in another encoding of their kind: what a shader's
//! array declares, when a column arrives in another one (a Table's 64-bit
//! numbers bound as `array<f32>`, its sRGB colours as linear ones, its
//! angles in degrees as radians). On the CPU while uploading them, on the
//! GPU by a dispatch of its own, each through the steps an image's texels
//! take (`TexelConversion`).

use super::{BufferElement, ElementBytes, ElementComponents, storage_buffer_spec};
use crate::gpu::buffer_pipeline::{PerElementPipeline, StorageAccess};
use crate::gpu::texel_conversion::{encoding_conversion_wgsl, wgsl_angle_converted};
use crate::prelude::*;
use slots::{AngleUnit, IntWidth};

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
    let conversion = ElementConversion::between(from, to)?;
    let components: Vec<Source::Component> = bytemuck::pod_collect_to_vec(elements);
    let (source_len, target_len) = (
        components_per_element::<Source>(),
        components_per_element::<Target>(),
    );
    let mut converted = Vec::with_capacity(components.len() / source_len * target_len);
    for element in components.chunks_exact(source_len) {
        let wide: Vec<Wide> = element
            .iter()
            .map(|component| component.widened())
            .collect();
        for wide in conversion.applied_to(&wide, target_len)? {
            converted.push(Target::Component::narrowed(wide).ok_or_else(|| {
                let (min, max) = integer_range(to);
                user_error!("{wide} does not fit an array of {to:?}")
                    .fix(format!("keep the column's values between {min} and {max}"))
            })?);
        }
    }
    Ok(Box::new(converted))
}

fn components_per_element<Element: ElementComponents>() -> usize {
    size_of::<Element>() / size_of::<Element::Component>()
}

/// What turns an element of one encoding into one of another of its kind.
enum ElementConversion {
    /// Its components as they are, in another width or signedness.
    Components,
    /// A colour, as a texel of an image is (`TexelConversion`).
    Texel(TexelConversion),
    Angle {
        from: AngleUnit,
        to: AngleUnit,
    },
}

impl ElementConversion {
    /// Errs between two kinds, and between two encodings no conversion
    /// joins.
    fn between(from: &Encoding, to: &Encoding) -> Result<Self> {
        if from.kind() != to.kind() {
            return Err(internal_error!(
                "a buffer of {from:?} is bound as an array of {to:?}, another kind"
            ));
        }
        Ok(match (from, to) {
            (Encoding::Color { .. } | Encoding::Radiance { .. }, _) => {
                // An element losing its alpha composites over black, the default removal.
                ElementConversion::Texel(TexelConversion::between(
                    from,
                    to,
                    ColorLosses::default(),
                )?)
            }
            (
                Encoding::Angle { unit: from, .. } | Encoding::Rotation2D { unit: from, .. },
                Encoding::Angle { unit: to, .. } | Encoding::Rotation2D { unit: to, .. },
            ) => ElementConversion::Angle {
                from: *from,
                to: *to,
            },
            _ if from.differs_only_in_storage(to) => ElementConversion::Components,
            _ => {
                return Err(unsupported_error!(
                    "converting a buffer of {from:?} into one of {to:?}"
                ));
            }
        })
    }

    /// `element`'s components, of its source, as the `target_len`
    /// components of its target.
    fn applied_to(&self, element: &[Wide], target_len: usize) -> Result<Vec<Wide>> {
        let float = |wide: &Wide| match wide {
            Wide::Float(value) => Ok(*value),
            Wide::Integer(_) => Err(internal_error!("a colour or an angle of integers")),
        };
        match self {
            ElementConversion::Components => {
                if element.len() != target_len {
                    return Err(internal_error!(
                        "an element of {} components converted into one of {target_len}",
                        element.len()
                    ));
                }
                Ok(element.to_vec())
            }
            ElementConversion::Texel(conversion) => {
                // A colour without alpha has an alpha of 1, which a target
                // without one drops.
                let mut texel = [0., 0., 0., 1.];
                for (channel, component) in texel.iter_mut().zip(element) {
                    *channel = float(component)? as f32;
                }
                let converted = conversion.applied_to(texel)?;
                Ok(converted
                    .into_iter()
                    .take(target_len)
                    .map(|channel| Wide::Float(f64::from(channel)))
                    .collect())
            }
            ElementConversion::Angle { from, to } => element
                .iter()
                .map(|component| Ok(Wide::Float(from.converted(float(component)?, *to))))
                .collect(),
        }
    }

    /// The WGSL converting the element `value` of `from_type`, the shader's
    /// type for `from`, into `to_type`, the one for `to`. Errs on a pair a
    /// GPU's arrays cannot convert between: a float or an integer is always
    /// one width there.
    fn wgsl(
        &self,
        from: &Encoding,
        to: &Encoding,
        from_type: &str,
        to_type: &str,
    ) -> Result<String> {
        let unsupported =
            || unsupported_error!("converting a buffer of {from:?} to {to:?} on the GPU");
        match self {
            ElementConversion::Components => {
                let clamped = match (from.int_width(), to.int_width()) {
                    (Some(IntWidth::I32), Some(IntWidth::U32)) => {
                        format!("max(value, {from_type}(0))")
                    }
                    (Some(IntWidth::U32), Some(IntWidth::I32)) => {
                        format!("min(value, {from_type}(2147483647u))")
                    }
                    _ => return Err(unsupported()),
                };
                Ok(format!("{to_type}({clamped})"))
            }
            ElementConversion::Texel(conversion) => conversion.wgsl_applied_to("value"),
            ElementConversion::Angle { from, to } => Ok(wgsl_angle_converted("value", *from, *to)),
        }
    }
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
        wgsl_type(from).ok_or_else(unsupported)?,
        wgsl_type(to).ok_or_else(unsupported)?,
    );
    let converted = ElementConversion::between(from, to)?.wgsl(from, to, &from_type, &to_type)?;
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

/// How a shader's array declares an element stored as `encoding`; `None` for
/// one no shader's array holds.
fn wgsl_type(encoding: &Encoding) -> Option<String> {
    let component = |width: &IntWidth| match width {
        IntWidth::I32 => Some("i32"),
        IntWidth::U32 => Some("u32"),
        IntWidth::I64 => None,
    };
    Some(match encoding {
        Encoding::Number(FloatWidth::F32) => "f32".to_owned(),
        Encoding::Vector2(FloatWidth::F32) => "vec2<f32>".to_owned(),
        Encoding::Vector4(FloatWidth::F32) => "vec4<f32>".to_owned(),
        Encoding::Color {
            storage:
                ColorStorage::Float {
                    width: FloatWidth::F32,
                    ..
                },
            alpha: AlphaEncoding::Straight | AlphaEncoding::Premultiplied,
            ..
        }
        | Encoding::Radiance {
            width: FloatWidth::F32,
            alpha: AlphaEncoding::Straight | AlphaEncoding::Premultiplied,
            ..
        } => "vec4<f32>".to_owned(),
        Encoding::Angle {
            width: FloatWidth::F32,
            ..
        }
        | Encoding::Rotation2D {
            width: FloatWidth::F32,
            ..
        } => "f32".to_owned(),
        Encoding::Integer(width) => component(width)?.to_owned(),
        Encoding::IntVector2(width) => format!("vec2<{}>", component(width)?),
        Encoding::IntVector4(width) => format!("vec4<{}>", component(width)?),
        _ => return None,
    })
}
