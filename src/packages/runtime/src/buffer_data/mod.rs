mod conversion;
mod gather;
mod storage_pass;
mod text_column;
mod values;

pub use text_column::{TextColumn, TextColumnBuilder};

use crate::counters::Counter;
use crate::gpu::readback::{PendingReadback, ReadbackMapping, acquire_readback_buffer};
use crate::prelude::*;
use conversion::Component;
use slots::{BoolWidth, IntWidth};

/// A `Buffer<T>` of any kind - a Table's column, an audio channel, the
/// positions a compute pass advances: what identifies its elements, the
/// encoding each is stored in, and the one representation it was made as - a
/// native typed array or a column of texts on the CPU, or a GPU buffer. Its
/// other forms, when needed, are store entries under its key: its upload in
/// the encoding a shader's array declares (`to_gpu_buffer`) or its readback
/// (`submit_readback`), so they can be alive at once without syncing, as an
/// `ImageData`'s (`221-ImageData as a Handle.md`). Which kind it holds is its
/// slot type's, checked at compile time; the encoding is what reading it
/// checks. Cloning shares the elements.
#[derive(Clone, Debug)]
pub struct BufferData {
    /// Two buffers of one key hold the same elements. An op's output takes
    /// its op's (`GpuContext::output_key`).
    key: Key,
    encoding: Encoding,
    content: BufferContent,
}

#[derive(Clone)]
enum BufferContent {
    /// Elements of a fixed size, the `BufferElement` its encoding names.
    Cpu(Arc<dyn ElementBytes>),
    /// Texts, each of its own size.
    Text(Arc<TextColumn>),
    Gpu {
        /// Padded: only its first `size_in_bytes` are the elements, the
        /// range a pass binds, so `arrayLength` counts the elements.
        buffer: PooledBuffer,
        size_in_bytes: u64,
        len: usize,
    },
}

/// Leaves the elements out: a buffer reaches `{:?}` through pin-mismatch
/// error messages.
impl std::fmt::Debug for BufferContent {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BufferContent::Cpu(elements) => write!(formatter, "Cpu({} elements)", elements.len()),
            BufferContent::Text(texts) => write!(formatter, "Text({} texts)", texts.len()),
            BufferContent::Gpu { len, .. } => write!(formatter, "Gpu({len} elements)"),
        }
    }
}

/// A Rust type a buffer's elements are stored as, and the encoding it
/// stands for: one type per encoding, so reading by type is reading by
/// encoding.
pub trait BufferElement: bytemuck::Pod + Send + Sync {
    const ENCODING: Encoding;
}

/// What an element is made of, for a conversion to read it component by
/// component.
trait ElementComponents: BufferElement {
    type Component: Component;
}

/// Calls `$body` with `$element` the `BufferElement` type `$encoding` is
/// stored as, `$otherwise` for an encoding no buffer stores: the one list of
/// them, which the `BufferElement` impls below follow.
macro_rules! with_element_type {
    ($encoding:expr, |$element:ident| $body:expr, $otherwise:expr) => {
        match $encoding {
            Encoding::Number(FloatWidth::F32) => {
                type $element = f32;
                $body
            }
            Encoding::Number(FloatWidth::F64) => {
                type $element = f64;
                $body
            }
            Encoding::Integer(IntWidth::I32) => {
                type $element = i32;
                $body
            }
            Encoding::Integer(IntWidth::I64) => {
                type $element = i64;
                $body
            }
            Encoding::Integer(IntWidth::U32) => {
                type $element = u32;
                $body
            }
            Encoding::Vector2(FloatWidth::F32) => {
                type $element = [f32; 2];
                $body
            }
            Encoding::Vector4(FloatWidth::F32) => {
                type $element = [f32; 4];
                $body
            }
            // A Table's: on the CPU alone, since a shader has no 64-bit float.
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
            Encoding::SdrColor {
                width: NormalizedWidth::F64,
                space: ColorSpace::Srgb,
                alpha: AlphaEncoding::Opaque,
            } => {
                type $element = OpaqueSrgbF64;
                $body
            }
            Encoding::SdrColor {
                width: NormalizedWidth::F64,
                space: ColorSpace::Srgb,
                alpha: AlphaEncoding::Straight,
            } => {
                type $element = StraightSrgbF64;
                $body
            }
            // A Table's: on the CPU alone, since a shader's array has no
            // byte.
            Encoding::Bool(BoolWidth::Native) => {
                type $element = BoolByte;
                $body
            }
            Encoding::IntVector2(IntWidth::I32) => {
                type $element = [i32; 2];
                $body
            }
            Encoding::IntVector4(IntWidth::I32) => {
                type $element = [i32; 4];
                $body
            }
            Encoding::IntVector2(IntWidth::U32) => {
                type $element = [u32; 2];
                $body
            }
            Encoding::IntVector4(IntWidth::U32) => {
                type $element = [u32; 4];
                $body
            }
            // TODO(Slots) a 3-component vector is laid out in 16 bytes in a
            // shader's array: storing one needs a padded element type.
            _ => $otherwise,
        }
    };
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
    OpaqueSrgbF64 => Encoding::SdrColor {
        width: NormalizedWidth::F64,
        space: ColorSpace::Srgb,
        alpha: AlphaEncoding::Opaque,
    }, made_of f64;
    StraightSrgbF64 => Encoding::SdrColor {
        width: NormalizedWidth::F64,
        space: ColorSpace::Srgb,
        alpha: AlphaEncoding::Straight,
    }, made_of f64;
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
trait ElementBytes: Send + Sync {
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
fn elements_from_bytes(encoding: &Encoding, bytes: &[u8]) -> Result<Arc<dyn ElementBytes>> {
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
fn elements_at(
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

/// `elements`, stored as `from`, as elements of `to`, of the same kind.
fn converted_elements(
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
            |Target| conversion::converted::<Source, Target>(elements),
            Err(unstored(to))
        ),
        Err(unstored(from))
    )
}

impl BufferData {
    pub fn from_cpu<T: BufferElement>(key: Key, elements: Vec<T>) -> Self {
        Self {
            key,
            encoding: T::ENCODING,
            content: BufferContent::Cpu(Arc::new(elements)),
        }
    }

    /// The elements of `encoding` in `bytes`: copied, since bytes are not
    /// aligned for a wider type.
    pub fn from_cpu_bytes(key: Key, encoding: Encoding, bytes: &[u8]) -> Result<Self> {
        Ok(Self {
            key,
            encoding,
            content: BufferContent::Cpu(elements_from_bytes(&encoding, bytes)?),
        })
    }

    pub fn from_texts(key: Key, texts: TextColumn) -> Self {
        Self {
            key,
            encoding: Encoding::Text,
            content: BufferContent::Text(Arc::new(texts)),
        }
    }

    /// The elements of `encoding` in the first `size_in_bytes` of `buffer`.
    pub fn from_gpu(
        key: Key,
        buffer: PooledBuffer,
        size_in_bytes: u64,
        encoding: Encoding,
    ) -> Result<Self> {
        let element_size = buffer_element_size_in_bytes(&encoding)?;
        if !size_in_bytes.is_multiple_of(element_size) || size_in_bytes > buffer.size() {
            return Err(internal_error!(
                "{size_in_bytes} bytes of a {} bytes buffer are not a whole number of {encoding:?} elements",
                buffer.size()
            ));
        }
        Ok(Self {
            key,
            encoding,
            content: BufferContent::Gpu {
                buffer,
                size_in_bytes,
                len: (size_in_bytes / element_size) as usize,
            },
        })
    }

    pub fn key(&self) -> Key {
        self.key
    }

    pub fn encoding(&self) -> Encoding {
        self.encoding
    }

    pub fn len(&self) -> usize {
        match &self.content {
            BufferContent::Cpu(elements) => elements.len(),
            BufferContent::Text(texts) => texts.len(),
            BufferContent::Gpu { len, .. } => *len,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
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
        let elements = match &self.content {
            BufferContent::Cpu(elements) => elements,
            BufferContent::Text(_) => {
                return Err(internal_error!(
                    "a column of texts is read as {:?}",
                    T::ENCODING
                ));
            }
            // TODO(Slots) a CPU op reading a buffer made on the GPU awaits
            // its readback as a job, rather than blocking the pull.
            BufferContent::Gpu { .. } => {
                return Err(unsupported_error!(
                    "reading on the CPU a buffer computed on the GPU"
                ));
            }
        };
        bytemuck::try_cast_slice(elements.bytes()).map_err(|error| {
            internal_error!(
                "a buffer of {:?} is not laid out as one: {error}",
                self.encoding
            )
        })
    }

    /// Its first `count` elements, all of them when it has fewer, as a
    /// buffer of `key`: on the CPU a copy of them, on the GPU the same
    /// buffer, bound over a shorter range.
    pub fn first_elements(&self, key: Key, count: usize) -> Result<BufferData> {
        let count = count.min(self.len());
        let content = match &self.content {
            BufferContent::Cpu(elements) => {
                let element_size = buffer_element_size_in_bytes(&self.encoding)? as usize;
                let bytes = elements
                    .bytes()
                    .get(..count * element_size)
                    .with_internal_context(|| {
                        format!("{count} elements of {:?} out of their bytes", self.encoding)
                    })?;
                BufferContent::Cpu(elements_from_bytes(&self.encoding, bytes)?)
            }
            BufferContent::Text(texts) => BufferContent::Text(Arc::new(texts.first_texts(count))),
            BufferContent::Gpu { buffer, .. } => BufferContent::Gpu {
                buffer: buffer.clone(),
                size_in_bytes: count as u64 * buffer_element_size_in_bytes(&self.encoding)?,
                len: count,
            },
        };
        Ok(BufferData {
            key,
            encoding: self.encoding,
            content,
        })
    }

    /// Its texts. Reading another buffer as texts is our bug, as for
    /// `elements`.
    pub fn texts(&self) -> Result<&TextColumn> {
        match &self.content {
            BufferContent::Text(texts) => Ok(texts),
            BufferContent::Cpu(_) | BufferContent::Gpu { .. } => Err(internal_error!(
                "a buffer of {:?} is read as texts",
                self.encoding
            )),
        }
    }

    /// The buffer on the GPU holding its elements as `element` - what a
    /// shader's array declares - and their size: its own when it is there
    /// in that encoding, otherwise its elements uploaded, or converted on
    /// the GPU, into `element` - once for every buffer of its key, kept in
    /// the store when its key is asked for again in a later step. Errs on an
    /// empty buffer, which no shader can bind, on a column of texts, and on
    /// an integer `element` cannot hold.
    pub fn to_gpu_buffer(
        &self,
        element: Encoding,
        ctx: &mut FrameContext<'_>,
    ) -> Result<(PooledBuffer, u64)> {
        if let BufferContent::Gpu {
            buffer,
            size_in_bytes,
            ..
        } = &self.content
            && self.encoding == element
        {
            return Ok((buffer.clone(), *size_in_bytes));
        }
        let twin_key = self.twin_key(element);
        if let Some(Data::Buffer(BufferData {
            content:
                BufferContent::Gpu {
                    buffer,
                    size_in_bytes,
                    ..
                },
            ..
        })) = ctx.find_twin(twin_key)
        {
            return Ok((buffer, size_in_bytes));
        }
        let (buffer, size_in_bytes) = match &self.content {
            BufferContent::Cpu(elements) if self.encoding == element => (
                upload_elements(elements.bytes(), ctx)?,
                elements.bytes().len() as u64,
            ),
            BufferContent::Cpu(elements) => {
                let converted = converted_elements(&self.encoding, elements.bytes(), &element)?;
                (
                    upload_elements(converted.bytes(), ctx)?,
                    converted.bytes().len() as u64,
                )
            }
            BufferContent::Gpu { buffer, len, .. } => {
                conversion::converted_on_gpu(buffer, *len, self.encoding, element, ctx)?
            }
            BufferContent::Text(_) => {
                return Err(internal_error!(
                    "a column of texts is bound as an array of {element:?}: a shader has no text"
                ));
            }
        };
        ctx.keep_twin(
            twin_key,
            Data::Buffer(BufferData::from_gpu(
                self.key,
                buffer.clone(),
                size_in_bytes,
                element,
            )?),
        );
        Ok((buffer, size_in_bytes))
    }

    /// The buffer an op writes as `element`, under `key`, the op's output
    /// key: itself when it is on the GPU in that encoding and the op holds
    /// it alone (`GpuContext::take`), otherwise a copy of what
    /// `to_gpu_buffer` binds - a constant column is uploaded once, and
    /// copied on the GPU by every write. WGSL has no write-only storage
    /// buffer, so a write always keeps the content. See
    /// `225-Ownership and In-Place Writes.md`.
    pub fn into_writable(
        self,
        key: Key,
        element: Encoding,
        ctx: &mut FrameContext<'_>,
    ) -> Result<BufferData> {
        if let BufferContent::Gpu { buffer, .. } = &self.content
            && self.encoding == element
            && buffer.is_uniquely_held()
        {
            ctx.frame.count(Counter::InPlaceWrites);
            return Ok(BufferData { key, ..self });
        }
        let (source, size_in_bytes) = self.to_gpu_buffer(element, ctx)?;
        if !source.usage().contains(wgpu::BufferUsages::COPY_SRC) {
            return Err(internal_error!(
                "a buffer is shared but cannot be copied: it lacks COPY_SRC"
            ));
        }
        let copy = ctx
            .store
            .acquire_buffer(ctx.gpu, &storage_buffer_spec(size_in_bytes))?;
        ctx.frame.count(Counter::BufferCopies);
        ctx.frame
            .encoder()
            .copy_buffer_to_buffer(&source, 0, &copy, 0, size_in_bytes);
        BufferData::from_gpu(key, copy, size_in_bytes, element)
    }

    /// Itself on the CPU, reading it back when it is on the GPU, which
    /// blocks until the GPU is done. Native only, and never on a thread a
    /// frame must not wait on: a task awaits `submit_readback` instead.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn to_cpu(&self, ctx: &mut FrameContext<'_>) -> Result<BufferData> {
        self.submit_readback(ctx)?.wait_and_read()
    }

    /// Itself on the CPU: at once when it is there or an earlier readback of
    /// its key was kept, otherwise the frame recorded so far submitted with
    /// a readback, without waiting for it. What is read back is kept in the
    /// store under its key, for the next readback of its key, once its key
    /// is asked for in a second step (`PendingReadback`).
    pub fn submit_readback(&self, ctx: &mut FrameContext<'_>) -> Result<PendingBufferReadback> {
        let (buffer, size_in_bytes) = match &self.content {
            BufferContent::Cpu(_) | BufferContent::Text(_) => {
                return Ok(PendingBufferReadback::ready(self.clone()));
            }
            BufferContent::Gpu {
                buffer,
                size_in_bytes,
                ..
            } => (buffer, *size_in_bytes),
        };
        let readback_key = self.readback_key();
        let (read_before, asked) = ctx.find_twin_and_record_ask(readback_key);
        if let Some(Data::Buffer(read_before)) = read_before {
            return Ok(PendingBufferReadback::ready(read_before));
        }
        if !buffer.usage().contains(wgpu::BufferUsages::COPY_SRC) {
            return Err(internal_error!(
                "a buffer cannot be read back: it lacks COPY_SRC"
            ));
        }
        ctx.frame.count(Counter::Readbacks);
        let readback = acquire_readback_buffer(ctx, size_in_bytes)?;
        ctx.frame
            .encoder()
            .copy_buffer_to_buffer(buffer, 0, &readback, 0, size_in_bytes);
        ctx.frame.flush()?;
        let (key, encoding) = (self.key, self.encoding);
        Ok(PendingBufferReadback::in_flight(
            ReadbackMapping::new(readback, ctx.gpu.device.clone(), size_in_bytes),
            move |bytes| {
                Ok(BufferData {
                    key,
                    encoding,
                    content: BufferContent::Cpu(elements_from_bytes(&encoding, bytes)?),
                })
            },
            |buffer| Data::Buffer(buffer.clone()),
            ctx.store.clone(),
            readback_key,
            asked,
        ))
    }

    /// What its elements on the GPU as `element` are kept under: its upload,
    /// or its conversion.
    fn twin_key(&self, element: Encoding) -> Key {
        Key::of(&(self.key, "gpu", element))
    }

    /// What the readback of its elements is kept under.
    fn readback_key(&self) -> Key {
        Key::of(&(self.key, "cpu"))
    }

    /// What its elements take in RAM, when they are there.
    pub(crate) fn cpu_bytes(&self) -> u64 {
        match &self.content {
            BufferContent::Cpu(elements) => elements.bytes().len() as u64,
            BufferContent::Text(texts) => texts.bytes_in_ram(),
            BufferContent::Gpu { .. } => 0,
        }
    }

    /// As `Data::pooled_bytes_held_alone`.
    pub(crate) fn pooled_bytes_held_alone(&self) -> u64 {
        match &self.content {
            BufferContent::Gpu { buffer, .. } => buffer.bytes_held_alone(),
            BufferContent::Cpu(_) | BufferContent::Text(_) => 0,
        }
    }

    /// Whether it was made on the GPU, so a device loss takes it.
    pub(crate) fn is_made_on_gpu(&self) -> bool {
        matches!(self.content, BufferContent::Gpu { .. })
    }
}

/// A buffer holding `bytes` once the frame's upload ran, which a pass can
/// bind for storage and copy.
fn upload_elements(bytes: &[u8], ctx: &mut FrameContext<'_>) -> Result<PooledBuffer> {
    if bytes.is_empty() {
        // TODO(Slots) bind a one-element buffer for an empty one, which
        // `arrayLength` then counts wrong: the shader needs its length too.
        return Err(unsupported_error!("binding an empty buffer to a shader"));
    }
    ctx.upload_buffer(
        wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        bytes,
    )
}

/// The buffer a storage buffer of `size_in_bytes` lives in: bound for storage,
/// cleared, and copied from and into.
pub(crate) fn storage_buffer_spec(size_in_bytes: u64) -> BufferSpec {
    BufferSpec {
        size: padded_buffer_size(size_in_bytes as usize),
        usage: wgpu::BufferUsages::STORAGE
            | wgpu::BufferUsages::COPY_SRC
            | wgpu::BufferUsages::COPY_DST,
    }
}

/// A buffer's readback, not yet on the CPU.
pub type PendingBufferReadback = PendingReadback<BufferData>;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Runtime;
    use crate::graph::in_frame;

    /// The first elements are the first, of every kind of content, and a
    /// count past the end keeps them all.
    #[test]
    fn its_first_elements_are_kept_in_order() {
        let numbers = BufferData::from_cpu(Key::of(&0u8), vec![1.0f32, 2.0, 3.0]);
        let first = numbers.first_elements(Key::of(&1u8), 2).unwrap();
        assert_eq!(first.elements::<f32>().unwrap(), [1.0, 2.0]);
        assert_eq!(numbers.first_elements(Key::of(&2u8), 7).unwrap().len(), 3);
        let mut texts = TextColumnBuilder::new();
        for text in ["un", "deux", "trois"] {
            texts.push(text);
        }
        let texts = BufferData::from_texts(Key::of(&3u8), texts.build());
        let first: Vec<_> = texts
            .first_elements(Key::of(&4u8), 2)
            .unwrap()
            .texts()
            .unwrap()
            .iter()
            .map(str::to_owned)
            .collect();
        assert_eq!(first, ["un", "deux"]);
        assert!(texts.first_elements(Key::of(&5u8), 0).unwrap().is_empty());
    }

    #[test]
    fn its_elements_are_read_in_their_encoding() {
        let buffer = BufferData::from_cpu(Key::of(&0u8), vec![0.5f32, -1.0, 2.0]);
        assert_eq!(buffer.elements::<f32>().unwrap(), [0.5, -1.0, 2.0]);
        assert_eq!(buffer.cpu_bytes(), 3 * size_of::<f32>() as u64);
    }

    /// The same width in another encoding is still another encoding: an
    /// `f32` buffer read as `u32` would reinterpret its bits.
    #[test]
    fn reading_it_in_another_encoding_is_refused() {
        let buffer = BufferData::from_cpu(Key::of(&0u8), vec![0.5f32; 4]);
        assert!(buffer.elements::<u32>().is_err());
        assert!(buffer.elements::<f64>().is_err());
    }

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

    fn column(key: u8) -> BufferData {
        BufferData::from_cpu(Key::of(&key), vec![[0.25f32, 0.5], [0.75, 1.0]])
    }

    const VECTOR2: Encoding = Encoding::Vector2(FloatWidth::F32);

    /// The upload is the key's, not the buffer's: within a frame, and once
    /// its key is asked for in a second step, in later ones from the store.
    #[test]
    fn a_column_is_uploaded_once_per_key() {
        let runtime = Runtime::new_headless().unwrap();
        let store = CacheStore::default();
        let uploads_in_pull = |pull, columns: &[BufferData]| {
            in_frame(&runtime, &store, pull, |ctx| {
                columns
                    .iter()
                    .map(|column| (*column.to_gpu_buffer(VECTOR2, ctx).unwrap().0).clone())
                    .collect::<Vec<wgpu::Buffer>>()
            })
        };
        let uploads = || store.counters().snapshot().get(Counter::Uploads);
        let first_pull = uploads_in_pull(1, &[column(1), column(1), column(2)]);
        assert_eq!(first_pull[0], first_pull[1]);
        assert_ne!(first_pull[0], first_pull[2]);
        assert_eq!(uploads(), 2);
        // Asked for again in a later step: uploaded again, and kept.
        uploads_in_pull(2, &[column(1)]);
        assert_eq!(uploads(), 3);
        let third_pull = uploads_in_pull(3, &[column(1)]);
        assert_eq!(uploads(), 3);
        let fourth_pull = uploads_in_pull(4, &[column(1)]);
        assert_eq!(third_pull, fourth_pull);
        assert_eq!(uploads(), 3);
    }

    /// A readback is kept as an upload is: a key read back in one step alone
    /// is not kept; asked for again in a later step, it is read back once
    /// more and kept, and every later readback of its key, by any buffer of
    /// that key, is the store's.
    #[test]
    fn a_buffer_read_back_in_a_second_step_is_kept() {
        let runtime = Runtime::new_headless().unwrap();
        let store = CacheStore::default();
        let on_the_gpu = in_frame(&runtime, &store, 1, |ctx| {
            column(1)
                .into_writable(Key::of(&2u8), VECTOR2, ctx)
                .unwrap()
        });
        assert!(on_the_gpu.is_made_on_gpu());
        let readbacks = || store.counters().snapshot().get(Counter::Readbacks);
        let read_back = |pull| {
            let read = in_frame(&runtime, &store, pull, |ctx| {
                on_the_gpu.clone().to_cpu(ctx).unwrap()
            });
            assert_eq!(
                read.elements::<[f32; 2]>().unwrap(),
                [[0.25, 0.5], [0.75, 1.0]]
            );
            assert_eq!(read.key(), on_the_gpu.key());
        };
        read_back(2);
        assert!(!store.holds(on_the_gpu.readback_key()));
        read_back(3);
        assert_eq!(readbacks(), 2);
        read_back(4);
        read_back(5);
        assert_eq!(readbacks(), 2);
    }

    /// A GPU buffer held alone is written in place; a shared one is copied,
    /// so what else holds it keeps its elements.
    #[test]
    fn only_a_gpu_buffer_held_alone_is_written_in_place() {
        let runtime = Runtime::new_headless().unwrap();
        let store = CacheStore::default();
        in_frame(&runtime, &store, 1, |ctx| {
            let alone = column(1)
                .into_writable(Key::of(&2u8), VECTOR2, ctx)
                .unwrap();
            // The `wgpu::Buffer` alone: a `PooledBuffer` would share it.
            let buffer = (*alone.to_gpu_buffer(VECTOR2, ctx).unwrap().0).clone();
            let written = alone.into_writable(Key::of(&3u8), VECTOR2, ctx).unwrap();
            assert_eq!(*written.to_gpu_buffer(VECTOR2, ctx).unwrap().0, buffer);
            let kept = written.clone();
            let copy = written.into_writable(Key::of(&4u8), VECTOR2, ctx).unwrap();
            assert_ne!(
                *copy.to_gpu_buffer(VECTOR2, ctx).unwrap().0,
                *kept.to_gpu_buffer(VECTOR2, ctx).unwrap().0
            );
        });
    }

    /// A constant column a pass writes every step is uploaded as any column
    /// is - kept once asked for in a second step - and copied on the GPU by
    /// each write, rather than uploaded by each.
    #[test]
    fn a_constant_column_written_every_step_is_uploaded_until_kept() {
        let runtime = Runtime::new_headless().unwrap();
        let store = CacheStore::default();
        for pull in 1..5 {
            in_frame(&runtime, &store, pull, |ctx| {
                column(1)
                    .into_writable(Key::of(&(2u8, pull)), VECTOR2, ctx)
                    .unwrap()
            });
        }
        let snapshot = store.counters().snapshot();
        assert_eq!(snapshot.get(Counter::Uploads), 2);
        assert_eq!(snapshot.get(Counter::BufferCopies), 4);
    }

    /// `column` bound as an array of `element` - written, so it is on the
    /// GPU - then read back as the shader's array holds it.
    fn bound_and_read_back<T: BufferElement>(column: &BufferData, element: Encoding) -> Vec<T> {
        let runtime = Runtime::new_headless().unwrap();
        let store = CacheStore::default();
        in_frame(&runtime, &store, 1, |ctx| {
            let written = column
                .clone()
                .into_writable(Key::of(&"written"), element, ctx)
                .unwrap();
            written
                .to_cpu(ctx)
                .unwrap()
                .elements::<T>()
                .unwrap()
                .to_vec()
        })
    }

    #[test]
    fn a_column_is_uploaded_in_the_encoding_its_shader_declares() {
        let numbers = BufferData::from_cpu(Key::of(&0u8), vec![0.5f64, -1.25e3]);
        assert_eq!(
            bound_and_read_back::<f32>(&numbers, Encoding::Number(FloatWidth::F32)),
            [0.5, -1.25e3]
        );
        let integers = BufferData::from_cpu(Key::of(&1u8), vec![3i64, -4]);
        assert_eq!(
            bound_and_read_back::<i32>(&integers, Encoding::Integer(IntWidth::I32)),
            [3, -4]
        );
    }

    /// An integer the shader's array cannot hold is what the user wrote: it
    /// is refused rather than silently changed.
    #[test]
    fn an_integer_the_shaders_array_cannot_hold_is_a_user_error() {
        let runtime = Runtime::new_headless().unwrap();
        let store = CacheStore::default();
        let integers = BufferData::from_cpu(Key::of(&0u8), vec![1i64, -1]);
        let error = in_frame(&runtime, &store, 1, |ctx| {
            integers
                .to_gpu_buffer(Encoding::Integer(IntWidth::U32), ctx)
                .unwrap_err()
        });
        assert_eq!(error.kind(), utils::ErrorKind::User);
    }

    /// The GPU cannot report a value that does not fit: a negative integer
    /// becomes 0 in an unsigned array.
    #[test]
    fn a_gpu_column_is_converted_on_the_gpu() {
        let signed = BufferData::from_cpu(Key::of(&0u8), vec![[-2i32, 5], [7, -9]]);
        let runtime = Runtime::new_headless().unwrap();
        let store = CacheStore::default();
        let unsigned = in_frame(&runtime, &store, 1, |ctx| {
            let on_the_gpu = signed
                .into_writable(Key::of(&1u8), Encoding::IntVector2(IntWidth::I32), ctx)
                .unwrap();
            on_the_gpu
                .into_writable(Key::of(&2u8), Encoding::IntVector2(IntWidth::U32), ctx)
                .unwrap()
                .to_cpu(ctx)
                .unwrap()
        });
        assert_eq!(unsigned.elements::<[u32; 2]>().unwrap(), [[0, 5], [7, 0]]);
    }

    #[test]
    fn a_column_of_texts_is_read_as_texts_alone() {
        let texts: TextColumn = ["star", "wars"].into_iter().collect();
        let column = BufferData::from_texts(Key::of(&0u8), texts.clone());
        assert_eq!(column.len(), 2);
        assert_eq!(*column.texts().unwrap(), texts);
        assert!(column.elements::<u32>().is_err());
    }

    #[test]
    fn a_column_of_texts_is_never_uploaded() {
        let runtime = Runtime::new_headless().unwrap();
        let store = CacheStore::default();
        let column = BufferData::from_texts(Key::of(&0u8), ["star"].into_iter().collect());
        in_frame(&runtime, &store, 1, |ctx| {
            assert!(
                column
                    .to_gpu_buffer(Encoding::Integer(IntWidth::U32), ctx)
                    .is_err()
            );
        });
    }
}
