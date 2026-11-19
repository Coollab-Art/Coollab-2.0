use crate::counters::Counter;
use crate::gpu::readback::{PendingReadback, ReadbackMapping, acquire_readback_buffer};
use crate::prelude::*;
use slots::IntWidth;

/// A `Buffer<T>` of any kind - a Table's column, an audio channel, the
/// positions a compute pass advances: what identifies its elements, the
/// encoding each is stored in, and the one representation it was made as - a
/// native typed array on the CPU, or a GPU buffer. Its other form, when
/// needed, is a store entry under its key: its upload (`to_gpu_buffer`) or
/// its readback (`submit_readback`), so both can be alive at once without
/// syncing, as an `ImageData`'s (`221-ImageData as a Handle.md`). Which kind
/// it holds is its slot type's, checked at compile time; the encoding is
/// what reading it checks. Cloning shares the elements.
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
    Cpu(Arc<dyn ElementBytes>),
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
    ($($element:ty => $encoding:expr;)*) => { $(
        impl BufferElement for $element {
            const ENCODING: Encoding = $encoding;
        }
    )* };
}

impl_buffer_element! {
    f32 => Encoding::Number(FloatWidth::F32);
    f64 => Encoding::Number(FloatWidth::F64);
    i32 => Encoding::Integer(IntWidth::I32);
    i64 => Encoding::Integer(IntWidth::I64);
    u32 => Encoding::Integer(IntWidth::U32);
    [f32; 2] => Encoding::Vector2(FloatWidth::F32);
    [f32; 4] => Encoding::Vector4(FloatWidth::F32);
    [i32; 2] => Encoding::IntVector2(IntWidth::I32);
    [i32; 4] => Encoding::IntVector4(IntWidth::I32);
    [u32; 2] => Encoding::IntVector2(IntWidth::U32);
    [u32; 4] => Encoding::IntVector4(IntWidth::U32);
}

/// What one element stored as `encoding` takes, in a buffer on the CPU and
/// in a shader's array alike. Errs on an encoding no buffer stores.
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
/// element type its tag names, so the bytes are aligned for it.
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

impl BufferData {
    pub fn from_cpu<T: BufferElement>(key: Key, elements: Vec<T>) -> Self {
        Self {
            key,
            encoding: T::ENCODING,
            content: BufferContent::Cpu(Arc::new(elements)),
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

    /// The buffer on the GPU and the size of its elements: its own, or its
    /// elements uploaded - once for every buffer of its key, kept in the
    /// store when its key is asked for again in a later step. Errs on an
    /// empty buffer, which no shader can bind.
    pub fn to_gpu_buffer(&self, ctx: &mut FrameContext<'_>) -> Result<(PooledBuffer, u64)> {
        let elements = match &self.content {
            BufferContent::Gpu {
                buffer,
                size_in_bytes,
                ..
            } => return Ok((buffer.clone(), *size_in_bytes)),
            BufferContent::Cpu(elements) => elements,
        };
        if let Some(upload) = self.existing_upload(ctx) {
            return Ok(upload);
        }
        let buffer = upload_elements(elements.bytes(), ctx)?;
        let size_in_bytes = elements.bytes().len() as u64;
        ctx.keep_twin(
            self.upload_key(),
            Data::Buffer(BufferData::from_gpu(
                self.key,
                buffer.clone(),
                size_in_bytes,
                self.encoding,
            )?),
        );
        Ok((buffer, size_in_bytes))
    }

    /// The buffer an op writes, under `key`, the op's output key: itself
    /// when it is on the GPU and the op holds it alone (`GpuContext::take`),
    /// a copy otherwise. WGSL has no write-only storage buffer, so a write
    /// always keeps the content. See `225-Ownership and In-Place Writes.md`.
    pub fn into_writable(self, key: Key, ctx: &mut FrameContext<'_>) -> Result<BufferData> {
        let (source, size_in_bytes) = match &self.content {
            BufferContent::Gpu { buffer, .. } if buffer.is_uniquely_held() => {
                ctx.frame.count(Counter::InPlaceWrites);
                return Ok(BufferData { key, ..self });
            }
            BufferContent::Gpu {
                buffer,
                size_in_bytes,
                ..
            } => (buffer.clone(), *size_in_bytes),
            BufferContent::Cpu(elements) => match self.existing_upload(ctx) {
                Some(upload) => upload,
                // Uploaded straight into the buffer written, keeping no upload.
                None => {
                    let written = upload_elements(elements.bytes(), ctx)?;
                    let size_in_bytes = elements.bytes().len() as u64;
                    return BufferData::from_gpu(key, written, size_in_bytes, self.encoding);
                }
            },
        };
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
        BufferData::from_gpu(key, copy, size_in_bytes, self.encoding)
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
    /// store under its key, for the next readback of its key.
    pub fn submit_readback(&self, ctx: &mut FrameContext<'_>) -> Result<PendingBufferReadback> {
        let (buffer, size_in_bytes) = match &self.content {
            BufferContent::Cpu(_) => return Ok(PendingBufferReadback::ready(self.clone())),
            BufferContent::Gpu {
                buffer,
                size_in_bytes,
                ..
            } => (buffer, *size_in_bytes),
        };
        let readback_key = self.readback_key();
        if let Some(Data::Buffer(read_before)) = ctx.find_twin(readback_key) {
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
        ))
    }

    /// The upload of its elements, by this frame or an earlier one, and the
    /// size of its elements.
    fn existing_upload(&self, ctx: &FrameContext<'_>) -> Option<(PooledBuffer, u64)> {
        match ctx.find_twin(self.upload_key())? {
            Data::Buffer(BufferData {
                content:
                    BufferContent::Gpu {
                        buffer,
                        size_in_bytes,
                        ..
                    },
                ..
            }) => Some((buffer, size_in_bytes)),
            _ => None,
        }
    }

    /// What the upload of its elements is kept under.
    fn upload_key(&self) -> Key {
        Key::of(&(self.key, "gpu"))
    }

    /// What the readback of its elements is kept under.
    fn readback_key(&self) -> Key {
        Key::of(&(self.key, "cpu"))
    }

    /// What its elements take in RAM, when they are there.
    pub(crate) fn cpu_bytes(&self) -> u64 {
        match &self.content {
            BufferContent::Cpu(elements) => elements.bytes().len() as u64,
            BufferContent::Gpu { .. } => 0,
        }
    }

    /// As `Data::pooled_bytes_held_alone`.
    pub(crate) fn pooled_bytes_held_alone(&self) -> u64 {
        match &self.content {
            BufferContent::Gpu { buffer, .. } => buffer.bytes_held_alone(),
            BufferContent::Cpu(_) => 0,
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
    }

    fn column(key: u8) -> BufferData {
        BufferData::from_cpu(Key::of(&key), vec![[0.25f32, 0.5], [0.75, 1.0]])
    }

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
                    .map(|column| (*column.to_gpu_buffer(ctx).unwrap().0).clone())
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

    /// A buffer made on the GPU is read back once: the next readback of its
    /// key, by any buffer of that key, is the store's.
    #[test]
    fn a_buffer_is_read_back_once_per_key() {
        let runtime = Runtime::new_headless().unwrap();
        let store = CacheStore::default();
        let on_the_gpu = in_frame(&runtime, &store, 1, |ctx| {
            column(1).into_writable(Key::of(&2u8), ctx).unwrap()
        });
        assert!(on_the_gpu.is_made_on_gpu());
        let readbacks = || store.counters().snapshot().get(Counter::Readbacks);
        for pull in 2..4 {
            let read = in_frame(&runtime, &store, pull, |ctx| {
                on_the_gpu.clone().to_cpu(ctx).unwrap()
            });
            assert_eq!(
                read.elements::<[f32; 2]>().unwrap(),
                [[0.25, 0.5], [0.75, 1.0]]
            );
            assert_eq!(read.key(), on_the_gpu.key());
        }
        assert_eq!(readbacks(), 1);
    }

    /// A GPU buffer held alone is written in place; a shared one is copied,
    /// so what else holds it keeps its elements.
    #[test]
    fn only_a_gpu_buffer_held_alone_is_written_in_place() {
        let runtime = Runtime::new_headless().unwrap();
        let store = CacheStore::default();
        in_frame(&runtime, &store, 1, |ctx| {
            let alone = column(1).into_writable(Key::of(&2u8), ctx).unwrap();
            // The `wgpu::Buffer` alone: a `PooledBuffer` would share it.
            let buffer = (*alone.to_gpu_buffer(ctx).unwrap().0).clone();
            let written = alone.into_writable(Key::of(&3u8), ctx).unwrap();
            assert_eq!(*written.to_gpu_buffer(ctx).unwrap().0, buffer);
            let kept = written.clone();
            let copy = written.into_writable(Key::of(&4u8), ctx).unwrap();
            assert_ne!(
                *copy.to_gpu_buffer(ctx).unwrap().0,
                *kept.to_gpu_buffer(ctx).unwrap().0
            );
        });
    }
}
