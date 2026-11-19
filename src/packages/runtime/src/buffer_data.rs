use slots::{Encoding, FloatWidth, IntWidth};
use std::sync::Arc;
use utils::{Result, internal_error};

/// A `Buffer<T>` of any kind: its elements in their native typed array, and
/// the encoding each is stored in, as a runtime tag (as `ImageData` carries
/// its `Encoding`). Which kind it holds is its slot type's, checked at
/// compile time; the tag is what reading it checks. Cloning shares the
/// elements.
#[derive(Clone)]
pub struct BufferData {
    encoding: Encoding,
    len: usize,
    elements: Arc<dyn ElementBytes>,
}

/// A Rust type a buffer's elements are stored as, and the encoding it
/// stands for: one type per encoding, so reading by type is reading by
/// encoding.
pub trait BufferElement: bytemuck::Pod + Send + Sync {
    const ENCODING: Encoding;
}

impl BufferElement for f32 {
    const ENCODING: Encoding = Encoding::Number(FloatWidth::F32);
}

impl BufferElement for f64 {
    const ENCODING: Encoding = Encoding::Number(FloatWidth::F64);
}

impl BufferElement for i32 {
    const ENCODING: Encoding = Encoding::Integer(IntWidth::I32);
}

impl BufferElement for i64 {
    const ENCODING: Encoding = Encoding::Integer(IntWidth::I64);
}

impl BufferElement for u32 {
    const ENCODING: Encoding = Encoding::Integer(IntWidth::U32);
}

/// The typed array behind a `BufferData`, seen as bytes: a `Vec<T>` of the
/// element type its tag names, so the bytes are aligned for it.
trait ElementBytes: Send + Sync {
    fn bytes(&self) -> &[u8];
}

impl<T: BufferElement> ElementBytes for Vec<T> {
    fn bytes(&self) -> &[u8] {
        bytemuck::cast_slice(self)
    }
}

impl BufferData {
    pub fn new<T: BufferElement>(elements: Vec<T>) -> Self {
        Self {
            encoding: T::ENCODING,
            len: elements.len(),
            elements: Arc::new(elements),
        }
    }

    pub fn encoding(&self) -> Encoding {
        self.encoding
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Its elements, read as `T`. Reading them in another encoding than
    /// they are stored in is our bug: the slot type says which kind
    /// arrives, and its producer which encoding.
    pub fn elements<T: BufferElement>(&self) -> Result<&[T]> {
        if T::ENCODING != self.encoding {
            return Err(internal_error!(
                "a buffer of {:?} is read as {:?}",
                self.encoding,
                T::ENCODING
            ));
        }
        bytemuck::try_cast_slice(self.elements.bytes()).map_err(|error| {
            internal_error!("a buffer of {:?} is not laid out as one: {error}", self.encoding)
        })
    }

    pub fn bytes(&self) -> &[u8] {
        self.elements.bytes()
    }
}

/// Prints the encoding and the length rather than the elements: a buffer
/// reaches `{:?}` through pin-mismatch error messages.
impl std::fmt::Debug for BufferData {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "BufferData({} of {:?})",
            self.len, self.encoding
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn its_elements_read_back_in_their_encoding() {
        let buffer = BufferData::new(vec![0.5f32, -1.0, 2.0]);
        assert_eq!(buffer.elements::<f32>().unwrap(), [0.5, -1.0, 2.0]);
        assert_eq!(buffer.bytes().len(), 3 * size_of::<f32>());
    }

    /// The same width in another encoding is still another encoding: an
    /// `f32` buffer read as `u32` would reinterpret its bits.
    #[test]
    fn reading_it_in_another_encoding_is_refused() {
        let buffer = BufferData::new(vec![0.5f32; 4]);
        assert!(buffer.elements::<u32>().is_err());
        assert!(buffer.elements::<f64>().is_err());
    }
}
