use super::BufferData;
use super::conversion::{self, Component};
use crate::gpu::shader_type::ShaderType;
use crate::prelude::*;
use slots::{BoolWidth, IntWidth};

/// A Rust type a buffer's elements are laid out as, and the encoding a
/// buffer of it is made in (`BufferData::from_cpu`). Encodings differing
/// only in what their numbers mean - a colour's space, an angle's unit -
/// share a type (`with_element_type`), so reading by type checks the
/// layout, and the buffer says the encoding.
pub trait BufferElement: bytemuck::Pod + Send + Sync {
    const ENCODING: Encoding;
}

/// What an element is made of, for a conversion to read it component by
/// component.
pub(super) trait ElementComponents: BufferElement {
    type Component: Component;
}

/// Calls `$body` with `$element` the `BufferElement` type `$encoding` is
/// stored as, `$otherwise` for an encoding no buffer stores: the one list of
/// them, which the `BufferElement` impls below follow. Beside the CPU's own,
/// an element is laid out as the shader type holding it (`ShaderType::of`).
macro_rules! with_element_type {
    ($encoding:expr, |$element:ident| $body:expr, $otherwise:expr) => {
        // By value, given an `Encoding` or a reference: its constants match
        // as patterns only then.
        match Encoding::clone(&$encoding) {
            // A Table's: on the CPU alone, since a shader has no 64-bit
            // number, and its arrays no byte.
            Encoding::Number(FloatWidth::F64)
            | Encoding::Angle {
                width: FloatWidth::F64,
                ..
            }
            | Encoding::Rotation2D {
                width: FloatWidth::F64,
                ..
            } => {
                type $element = f64;
                $body
            }
            Encoding::Integer(IntWidth::I64) => {
                type $element = i64;
                $body
            }
            Encoding::Vector2(FloatWidth::F64) => {
                type $element = [f64; 2];
                $body
            }
            Encoding::Vector3(FloatWidth::F64) => {
                type $element = [f64; 3];
                $body
            }
            Encoding::Vector4(FloatWidth::F64) => {
                type $element = [f64; 4];
                $body
            }
            Encoding::SRGB_F64_OPAQUE => {
                type $element = OpaqueSrgbF64;
                $body
            }
            Encoding::SRGB_F64_STRAIGHT => {
                type $element = StraightSrgbF64;
                $body
            }
            Encoding::Bool(BoolWidth::Native) => {
                type $element = BoolByte;
                $body
            }
            encoding => match ShaderType::of(&encoding) {
                Some(ShaderType::F32) => {
                    type $element = f32;
                    $body
                }
                Some(ShaderType::I32) => {
                    type $element = i32;
                    $body
                }
                Some(ShaderType::U32) => {
                    type $element = u32;
                    $body
                }
                Some(ShaderType::Vec2F32) => {
                    type $element = [f32; 2];
                    $body
                }
                Some(ShaderType::Vec4F32) => {
                    type $element = [f32; 4];
                    $body
                }
                Some(ShaderType::Vec2I32) => {
                    type $element = [i32; 2];
                    $body
                }
                Some(ShaderType::Vec4I32) => {
                    type $element = [i32; 4];
                    $body
                }
                Some(ShaderType::Vec2U32) => {
                    type $element = [u32; 2];
                    $body
                }
                Some(ShaderType::Vec4U32) => {
                    type $element = [u32; 4];
                    $body
                }
                // TODO(Slots) a 3-component vector is laid out in 16 bytes
                // in a shader's array: storing one needs a padded element
                // type.
                Some(
                    ShaderType::Vec3F32
                    | ShaderType::Vec3I32
                    | ShaderType::Vec3U32
                    | ShaderType::Mat3F32
                    | ShaderType::Mat4F32,
                )
                | None => $otherwise,
            },
        }
    };
}

/// The shader type of an element of `encoding` in a shader's array; `None`
/// for one no shader's array of ours holds.
pub(super) fn array_element_type(encoding: &Encoding) -> Option<ShaderType> {
    with_element_type!(encoding, |_Element| ShaderType::of(encoding), None)
}

macro_rules! impl_buffer_element {
    ($($element:ty => $encoding:expr, made_of $component:ty;)*) => { $(
        impl BufferElement for $element {
            const ENCODING: Encoding = $encoding;
        }
        impl ElementComponents for $element {
            type Component = $component;
        }
    )* };
}

impl_buffer_element! {
    f32 => Encoding::Number(FloatWidth::F32), made_of f32;
    f64 => Encoding::Number(FloatWidth::F64), made_of f64;
    i32 => Encoding::Integer(IntWidth::I32), made_of i32;
    i64 => Encoding::Integer(IntWidth::I64), made_of i64;
    u32 => Encoding::Integer(IntWidth::U32), made_of u32;
    [f32; 2] => Encoding::Vector2(FloatWidth::F32), made_of f32;
    [f32; 4] => Encoding::Vector4(FloatWidth::F32), made_of f32;
    [i32; 2] => Encoding::IntVector2(IntWidth::I32), made_of i32;
    [i32; 4] => Encoding::IntVector4(IntWidth::I32), made_of i32;
    [u32; 2] => Encoding::IntVector2(IntWidth::U32), made_of u32;
    [u32; 4] => Encoding::IntVector4(IntWidth::U32), made_of u32;
    [f64; 2] => Encoding::Vector2(FloatWidth::F64), made_of f64;
    [f64; 3] => Encoding::Vector3(FloatWidth::F64), made_of f64;
    [f64; 4] => Encoding::Vector4(FloatWidth::F64), made_of f64;
    OpaqueSrgbF64 => Encoding::SRGB_F64_OPAQUE, made_of f64;
    StraightSrgbF64 => Encoding::SRGB_F64_STRAIGHT, made_of f64;
    BoolByte => Encoding::Bool(BoolWidth::Native), made_of BoolByte;
}

/// A truth value, an element of a Table's column: a byte, since `bool`
/// has bit patterns that are none, which reading bytes as elements cannot
/// rule out. Any byte but 0 is true.
#[derive(Clone, Copy, PartialEq, Eq, Debug, bytemuck::Pod, bytemuck::Zeroable)]
#[repr(transparent)]
pub struct BoolByte(u8);

impl BoolByte {
    pub fn get(self) -> bool {
        self.0 != 0
    }
}

impl From<bool> for BoolByte {
    fn from(value: bool) -> Self {
        Self(u8::from(value))
    }
}

/// An sRGB colour without alpha, an element of a Table's column: a type of
/// its own, since `[f64; 3]` is a `Vector3`'s.
#[derive(Clone, Copy, PartialEq, Debug, bytemuck::Pod, bytemuck::Zeroable)]
#[repr(transparent)]
pub struct OpaqueSrgbF64(pub [f64; 3]);

/// An sRGB colour, its alpha beside it, an element of a Table's column: a
/// type of its own, since `[f64; 4]` is a `Vector4`'s.
#[derive(Clone, Copy, PartialEq, Debug, bytemuck::Pod, bytemuck::Zeroable)]
#[repr(transparent)]
pub struct StraightSrgbF64(pub [f64; 4]);

/// What one element stored as `encoding` takes, in a buffer on the CPU and
/// in a shader's array alike. Errs on an encoding no buffer stores, a text
/// among them: each is of its own size.
pub fn buffer_element_size_in_bytes(encoding: &Encoding) -> Result<u64> {
    with_element_type!(
        encoding,
        |Element| Ok(size_of::<Element>() as u64),
        Err(unsupported_error!(
            "a buffer whose elements are stored as {encoding:?}"
        ))
    )
}

/// The typed array behind a `BufferData`, seen as bytes: a `Vec<T>` of the
/// element type its buffer's encoding names, so the bytes are aligned for it.
pub(super) trait ElementBytes: Send + Sync {
    fn bytes(&self) -> &[u8];
    /// How many elements, not bytes.
    fn len(&self) -> usize;
}

impl<T: BufferElement> ElementBytes for Vec<T> {
    fn bytes(&self) -> &[u8] {
        bytemuck::cast_slice(self)
    }
    fn len(&self) -> usize {
        Vec::len(self)
    }
}

/// `bytes` as a typed array of the elements `encoding` is stored as: copied,
/// since bytes are not aligned for a wider type.
pub(super) fn elements_from_bytes(
    encoding: &Encoding,
    bytes: &[u8],
) -> Result<Arc<dyn ElementBytes>> {
    with_element_type!(
        encoding,
        |Element| {
            if !bytes.len().is_multiple_of(size_of::<Element>()) {
                return Err(internal_error!(
                    "{} bytes are not a whole number of {encoding:?} elements",
                    bytes.len()
                ));
            }
            let elements: Vec<Element> = bytemuck::pod_collect_to_vec(bytes);
            Ok(Arc::new(elements) as Arc<dyn ElementBytes>)
        },
        Err(internal_error!(
            "a buffer of {encoding:?} was made, which no buffer stores"
        ))
    )
}

/// The elements of `buffer`, on the CPU, at `positions`, in their order:
/// copied once, as the type they are stored as.
pub(super) fn elements_at(
    buffer: &BufferData,
    positions: impl Iterator<Item = Result<usize>>,
) -> Result<Arc<dyn ElementBytes>> {
    with_element_type!(
        buffer.encoding,
        |Element| {
            let elements = buffer.elements::<Element>()?;
            let picked = positions
                .map(|position| {
                    elements
                        .get(position?)
                        .copied()
                        .internal_context("an element out of its buffer")
                })
                .collect::<Result<Vec<Element>>>()?;
            Ok(Arc::new(picked) as Arc<dyn ElementBytes>)
        },
        Err(internal_error!(
            "a buffer of {:?} was made, which no buffer stores",
            buffer.encoding
        ))
    )
}

/// `elements`, stored as `from`, as elements of `to`, of the same ValueType.
pub(super) fn converted_elements(
    from: &Encoding,
    elements: &[u8],
    to: &Encoding,
) -> Result<Box<dyn ElementBytes>> {
    let unstored = |encoding: &Encoding| {
        internal_error!("a buffer of {encoding:?} was made, which no buffer stores")
    };
    with_element_type!(
        from,
        |Source| with_element_type!(
            to,
            |Target| conversion::converted::<Source, Target>(from, elements, to),
            Err(unstored(to))
        ),
        Err(unstored(from))
    )
}

/// Whether elements stored as `encoding` are laid out as `T`.
pub(super) fn is_laid_out_as<T: BufferElement>(encoding: &Encoding) -> bool {
    with_element_type!(
        encoding,
        |Element| std::any::TypeId::of::<Element>() == std::any::TypeId::of::<T>(),
        false
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `with_element_type` and the `BufferElement` impls are two lists of
    /// one mapping: each element type must be what its encoding is stored as.
    #[test]
    fn every_element_type_is_the_one_its_encoding_is_stored_as() {
        fn verify<T: BufferElement>() {
            assert_eq!(
                buffer_element_size_in_bytes(&T::ENCODING).unwrap(),
                size_of::<T>() as u64,
                "{:?}",
                T::ENCODING
            );
            let elements = elements_from_bytes(&T::ENCODING, &vec![0u8; size_of::<T>()]).unwrap();
            assert_eq!(elements.len(), 1);
        }
        verify::<f32>();
        verify::<f64>();
        verify::<i32>();
        verify::<i64>();
        verify::<u32>();
        verify::<[f32; 2]>();
        verify::<[f32; 4]>();
        verify::<[i32; 2]>();
        verify::<[i32; 4]>();
        verify::<[u32; 2]>();
        verify::<[u32; 4]>();
        verify::<[f64; 2]>();
        verify::<[f64; 3]>();
        verify::<[f64; 4]>();
        verify::<OpaqueSrgbF64>();
        verify::<StraightSrgbF64>();
        verify::<BoolByte>();
    }

    /// An element a shader's array holds takes the room of its shader type.
    #[test]
    fn every_element_of_a_shader_type_takes_its_room() {
        use strum::IntoEnumIterator;
        for shader_type in ShaderType::iter() {
            if let Ok(size) = buffer_element_size_in_bytes(&shader_type.layout()) {
                assert_eq!(
                    size,
                    4 * shader_type.component_count() as u64,
                    "{shader_type:?}"
                );
            }
        }
    }
}
