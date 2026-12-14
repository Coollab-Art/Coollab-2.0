mod conversion;
mod elements;
mod gather;
mod sort_by_keys;
mod text_column;
mod values;

#[cfg(test)]
pub(crate) use conversion::mapped_on_gpu;
pub use elements::*;
pub use sort_by_keys::{KeyBits, KeyWord, KeyWordOutput, sorted_by_keys};
pub use text_column::{TextColumn, TextColumnBuilder};

use crate::count_data::{COUNT_SIZE_IN_BYTES, CountData, GpuCount, count_from_bytes};
use crate::counters::Counter;
use crate::gpu::readback::{KeptAs, PendingReadback, ReadbackMapping, acquire_readback_buffer};
use crate::prelude::*;

/// A `Buffer<T>` of any ValueType - a Table's column, an audio channel, the
/// positions a compute pass advances: what identifies its elements, how
/// each is stored (a text's encoding alone), and the one representation it was made as - a
/// native typed array or a column of texts on the CPU, or a GPU buffer. Its
/// other forms, when needed, are store entries under its key: its upload in
/// the description a shader's array declares (`to_gpu_buffer`) or its readback
/// (`submit_readback`), so they can be alive at once without syncing, as an
/// `ImageData`'s (`221-ImageData as a Handle.md`). Which ValueType it holds is its
/// slot type's, checked at compile time; its description is what reading it
/// checks. Cloning shares the elements.
#[derive(Clone, Debug)]
pub struct BufferData {
    /// Two buffers of one key hold the same elements. An op's output takes
    /// its op's (`GpuContext::output_key`).
    key: Key,
    /// A stored description for elements, a text's encoding for texts.
    held: Held,
    content: BufferContent,
}

#[derive(Clone)]
enum BufferContent {
    /// Elements of a fixed size, the `BufferElement` its description names.
    Cpu(Arc<dyn ElementBytes>),
    /// Texts, each of its own size.
    Text(Arc<TextColumn>),
    Gpu {
        /// Padded: only its first `size_in_bytes` are the elements its
        /// capacity holds, the range a pass binds, so `arrayLength` counts
        /// them - but for an empty buffer, bound over the room for one
        /// (`ELEMENT_ROOM_IN_BYTES`).
        buffer: PooledBuffer,
        size_in_bytes: u64,
        /// How many elements its first `size_in_bytes` hold: what a shader
        /// may index.
        capacity: usize,
        /// The count of its elements, when the GPU alone knows it - a pass
        /// appended them through an atomic counter - otherwise its
        /// capacity. A Table's columns share one: a pool's columns, one
        /// count.
        counted_on_gpu: Option<GpuCount>,
    },
}

/// Leaves the elements out: a buffer reaches `{:?}` through pin-mismatch
/// error messages.
impl std::fmt::Debug for BufferContent {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BufferContent::Cpu(elements) => write!(formatter, "Cpu({} elements)", elements.len()),
            BufferContent::Text(texts) => write!(formatter, "Text({} texts)", texts.len()),
            BufferContent::Gpu {
                capacity,
                counted_on_gpu: None,
                ..
            } => write!(formatter, "Gpu({capacity} elements)"),
            BufferContent::Gpu {
                capacity,
                counted_on_gpu: Some(_),
                ..
            } => write!(formatter, "Gpu(counted on the GPU, at most {capacity})"),
        }
    }
}

impl BufferData {
    pub fn from_cpu<T: BufferElement>(key: Key, elements: Vec<T>) -> Self {
        Self {
            key,
            held: Held::Stored(T::STORED),
            content: BufferContent::Cpu(Arc::new(elements)),
        }
    }

    /// `elements`, keyed by their bytes: for what a driver gives, which no op computed (a window
    /// of audio), so the same elements are the same key whoever gave them.
    pub fn from_cpu_keyed_by_content<T: BufferElement>(elements: Vec<T>) -> Self {
        let key = Key::of(&(T::STORED, bytemuck::cast_slice::<T, u8>(&elements)));
        Self::from_cpu(key, elements)
    }

    /// The elements stored as `stored` in `bytes`: copied, since bytes are not
    /// aligned for a wider type.
    pub fn from_cpu_bytes(key: Key, stored: Stored, bytes: &[u8]) -> Result<Self> {
        Ok(Self {
            key,
            held: Held::Stored(stored),
            content: BufferContent::Cpu(elements_from_bytes(&stored, bytes)?),
        })
    }

    pub fn from_texts(key: Key, texts: TextColumn) -> Self {
        // TODO(Tables) `Held::Value` here means "a column of texts", not a single value: derive the
        // text case from `BufferContent::Text` once slots has a column storage type for texts.
        Self {
            key,
            held: Held::Value(Encoding::Text),
            content: BufferContent::Text(Arc::new(texts)),
        }
    }

    /// The elements stored as `stored` in the first `size_in_bytes` of `buffer`.
    pub fn from_gpu(
        key: Key,
        buffer: PooledBuffer,
        size_in_bytes: u64,
        stored: Stored,
    ) -> Result<Self> {
        let capacity = capacity_of(&buffer, size_in_bytes, &stored)?;
        Ok(Self {
            key,
            held: Held::Stored(stored),
            content: BufferContent::Gpu {
                buffer,
                size_in_bytes,
                capacity,
                counted_on_gpu: None,
            },
        })
    }

    /// The first `count` elements stored as `stored` in `buffer`, whose first
    /// `size_in_bytes` hold its capacity: what a pass appended through the
    /// atomic counter `count`, which counts at most that capacity.
    pub fn from_gpu_counted(
        key: Key,
        buffer: PooledBuffer,
        size_in_bytes: u64,
        stored: Stored,
        count: GpuCount,
    ) -> Result<Self> {
        let capacity = capacity_of(&buffer, size_in_bytes, &stored)?;
        Ok(Self {
            key,
            held: Held::Stored(stored),
            content: BufferContent::Gpu {
                buffer,
                size_in_bytes,
                capacity,
                counted_on_gpu: Some(count.counting(capacity)),
            },
        })
    }

    pub fn key(&self) -> Key {
        self.key
    }

    /// How its elements are stored, or a text's encoding.
    pub fn held(&self) -> Held {
        self.held
    }

    /// How its elements are stored; our bug on a column of texts, which has no format.
    pub fn stored(&self) -> Result<Stored> {
        self.held
            .stored()
            .with_internal_context(|| format!("a buffer of {:?} read as elements", self.held))
    }

    /// How many elements it holds, for a reader on the CPU: unsupported for
    /// a buffer counted on the GPU, which a readback brings to the CPU with
    /// its count.
    pub fn known_len(&self) -> Result<usize> {
        match &self.content {
            BufferContent::Gpu {
                counted_on_gpu: Some(_),
                ..
            } => Err(unsupported_error!(
                "reading on the CPU how many elements a buffer counted on the GPU holds"
            )
            .fix("read the buffer back first")),
            BufferContent::Cpu(_) | BufferContent::Text(_) | BufferContent::Gpu { .. } => {
                Ok(self.capacity())
            }
        }
    }

    /// How many elements its storage holds, what a shader may index: as many
    /// as it holds, unless it is counted on the GPU.
    pub fn capacity(&self) -> usize {
        match &self.content {
            BufferContent::Cpu(elements) => elements.len(),
            BufferContent::Text(texts) => texts.len(),
            BufferContent::Gpu { capacity, .. } => *capacity,
        }
    }

    /// How many elements it holds, as a pass dispatches or draws them.
    pub fn count(&self) -> Result<CountData> {
        match &self.content {
            BufferContent::Gpu {
                counted_on_gpu: Some(count),
                ..
            } => Ok(CountData::OnGpu(count.clone())),
            BufferContent::Cpu(_) | BufferContent::Text(_) | BufferContent::Gpu { .. } => {
                CountData::of_len(self.capacity())
            }
        }
    }

    /// Its elements, read as `T`, as they are stored. Reading them as another
    /// type than they are laid out as is our bug: the slot type says which
    /// ValueType arrives, and its producer how it is stored.
    pub fn elements<T: BufferElement>(&self) -> Result<&[T]> {
        let elements = match &self.content {
            BufferContent::Cpu(elements) => elements,
            BufferContent::Text(_) => {
                return Err(internal_error!(
                    "a column of texts is read as {:?}",
                    T::STORED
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
        let stored = self.stored()?;
        if !is_laid_out_as::<T>(&stored) {
            return Err(internal_error!(
                "a buffer of {stored:?} is read as {:?}",
                T::STORED
            ));
        }
        bytemuck::try_cast_slice(elements.bytes()).map_err(|error| {
            internal_error!("a buffer of {stored:?} is not laid out as one: {error}")
        })
    }

    /// Its first `count` elements, all of them when it has fewer, as a
    /// buffer of `key`: on the CPU a copy of them, on the GPU the same
    /// buffer, bound over a shorter range.
    pub fn first_elements(&self, key: Key, count: usize) -> Result<BufferData> {
        // TODO(Particles) the first elements of a buffer counted on the GPU:
        // its count clamped there, by a one-invocation kernel.
        let count = count.min(self.known_len()?);
        let content = match &self.content {
            BufferContent::Cpu(elements) => {
                let stored = self.stored()?;
                let element_size = buffer_element_size_in_bytes(&stored)? as usize;
                let bytes = elements
                    .bytes()
                    .get(..count * element_size)
                    .with_internal_context(|| {
                        format!("{count} elements of {stored:?} out of their bytes")
                    })?;
                BufferContent::Cpu(elements_from_bytes(&stored, bytes)?)
            }
            BufferContent::Text(texts) => BufferContent::Text(Arc::new(texts.first_texts(count))),
            BufferContent::Gpu { buffer, .. } => BufferContent::Gpu {
                buffer: buffer.clone(),
                size_in_bytes: count as u64 * buffer_element_size_in_bytes(&self.stored()?)?,
                capacity: count,
                counted_on_gpu: None,
            },
        };
        Ok(BufferData {
            key,
            held: self.held,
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
                self.held
            )),
        }
    }

    /// The buffer on the GPU holding its elements as `element` - what a
    /// shader's array declares - and their size: its own when it is there
    /// stored so, otherwise its elements uploaded, or converted on
    /// the GPU, into `element` - once for every buffer of its key, kept in
    /// the store when its key is asked for again in a later step. Errs on a
    /// column of texts, and on an integer `element` cannot hold. An empty
    /// buffer's size is 0, its buffer the room for an element
    /// (`ELEMENT_ROOM_IN_BYTES`).
    pub fn to_gpu_buffer(
        &self,
        element: Stored,
        ctx: &mut FrameContext<'_>,
    ) -> Result<(PooledBuffer, u64)> {
        if let BufferContent::Gpu {
            buffer,
            size_in_bytes,
            ..
        } = &self.content
            && self.held == Held::Stored(element)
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
            BufferContent::Cpu(elements) if self.held == Held::Stored(element) => (
                upload_elements(elements.bytes(), ctx)?,
                elements.bytes().len() as u64,
            ),
            BufferContent::Cpu(elements) => {
                let converted = converted_elements(&self.stored()?, elements.bytes(), &element)?;
                (
                    upload_elements(converted.bytes(), ctx)?,
                    converted.bytes().len() as u64,
                )
            }
            BufferContent::Gpu { buffer, .. } => {
                conversion::converted_on_gpu(buffer, self.capacity(), self.stored()?, element, ctx)?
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
    /// key: itself when the op holds it alone (`into_gpu_buffer`),
    /// otherwise a copy of what `to_gpu_buffer` binds - a constant column
    /// is uploaded once, and copied on the GPU by every write. WGSL has no
    /// write-only storage buffer, so a write always keeps the content. See
    /// `225-Ownership and In-Place Writes.md`.
    pub fn into_writable(
        self,
        key: Key,
        element: Stored,
        ctx: &mut FrameContext<'_>,
    ) -> Result<BufferData> {
        // What it writes holds as many elements as it held.
        let count = self.count()?;
        let (taken, size_in_bytes) = self.into_gpu_buffer(element, ctx)?;
        let written = ctx.reuse_or(taken, |shared, ctx| {
            if !shared.usage().contains(wgpu::BufferUsages::COPY_SRC) {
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
                .copy_buffer_to_buffer(&shared, 0, &copy, 0, size_in_bytes);
            Ok(copy)
        })?;
        match count {
            CountData::Known(_) => BufferData::from_gpu(key, written, size_in_bytes, element),
            CountData::OnGpu(count) => {
                BufferData::from_gpu_counted(key, written, size_in_bytes, element, count)
            }
        }
    }

    /// Its buffer on the GPU holding its elements as `element` - what
    /// `to_gpu_buffer` binds - handed over to the caller, this handle given
    /// up, and their size. `Shared` while another handle holds it, and for
    /// an upload or a conversion, which the store keeps under its key; never
    /// `Fresh`. See `225-Ownership and In-Place Writes.md`.
    pub fn into_gpu_buffer(
        self,
        element: Stored,
        ctx: &mut FrameContext<'_>,
    ) -> Result<(Taken<PooledBuffer>, u64)> {
        let (buffer, size_in_bytes) = match self.content {
            BufferContent::Gpu {
                buffer,
                size_in_bytes,
                ..
            } if self.held == Held::Stored(element) => (buffer, size_in_bytes),
            BufferContent::Cpu(_) | BufferContent::Text(_) | BufferContent::Gpu { .. } => {
                self.to_gpu_buffer(element, ctx)?
            }
        };
        Ok((Taken::handed_over(buffer), size_in_bytes))
    }

    /// Itself, its length the count `count` - which a pass appending its
    /// elements through an atomic wrote - and its capacity its own length.
    /// Our bug on a buffer not on the GPU.
    pub fn counted_by(self, count: GpuCount) -> Result<BufferData> {
        let stored = self.stored()?;
        let BufferContent::Gpu {
            buffer,
            size_in_bytes,
            ..
        } = self.content
        else {
            return Err(internal_error!("only a buffer on the GPU is counted there"));
        };
        BufferData::from_gpu_counted(self.key, buffer, size_in_bytes, stored, count)
    }

    /// Itself with no count of the GPU's, its length its capacity: what a pass
    /// writing it through a count it also writes holds it as, so the count it
    /// was counted by - often the one the pass writes - has no second holder,
    /// and is written in place.
    pub(crate) fn uncounted(self) -> BufferData {
        match self.content {
            BufferContent::Gpu {
                buffer,
                size_in_bytes,
                capacity,
                counted_on_gpu: Some(_),
            } => BufferData {
                content: BufferContent::Gpu {
                    buffer,
                    size_in_bytes,
                    capacity,
                    counted_on_gpu: None,
                },
                ..self
            },
            BufferContent::Cpu(_) | BufferContent::Text(_) | BufferContent::Gpu { .. } => self,
        }
    }

    /// Itself as a buffer of `key` whose storage holds at least `capacity`
    /// elements: itself when it already does, otherwise its elements copied
    /// into a bigger buffer on the GPU, zeros after them - counted by its
    /// count, when the GPU counts it. What a pool growing does to each of its
    /// columns. Errs on a buffer not on the GPU, which nothing grows.
    pub fn grown(
        self,
        key: Key,
        capacity: usize,
        ctx: &mut FrameContext<'_>,
    ) -> Result<BufferData> {
        let BufferContent::Gpu {
            buffer,
            size_in_bytes,
            capacity: held,
            counted_on_gpu,
        } = &self.content
        else {
            return Err(internal_error!("only a buffer on the GPU grows"));
        };
        if *held >= capacity {
            return Ok(BufferData { key, ..self });
        }
        let stored = self.stored()?;
        let grown_size = capacity as u64 * buffer_element_size_in_bytes(&stored)?;
        let grown = ctx
            .store
            .acquire_buffer(ctx.gpu, &storage_buffer_spec(grown_size))?;
        let encoder = ctx.frame.encoder();
        encoder.copy_buffer_to_buffer(buffer, 0, &grown, 0, *size_in_bytes);
        encoder.clear_buffer(&grown, *size_in_bytes, Some(grown_size - size_in_bytes));
        match counted_on_gpu {
            None => BufferData::from_gpu(key, grown, grown_size, stored),
            Some(count) => BufferData::from_gpu_counted(
                key,
                grown,
                grown_size,
                stored,
                count.clone().unbounded(),
            ),
        }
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
    /// a readback, without waiting for it (`record_readback`).
    pub fn submit_readback(&self, ctx: &mut FrameContext<'_>) -> Result<PendingBufferReadback> {
        let pending = self.record_readback(ctx)?;
        ctx.frame.flush()?;
        Ok(pending)
    }

    /// Itself on the CPU: at once when it is there or an earlier readback of
    /// its key was kept, otherwise its copy into a readback recorded into the
    /// frame, which reaches the GPU with the frame's next submit. What is
    /// read back is kept in the store under its key, for the next readback
    /// of its key, once its key is asked for in a second step
    /// (`KeptAs::when_asked_again`). A buffer counted on the GPU is read
    /// back with its count, in the same readback: its counted elements, of a
    /// length known on the CPU.
    pub(crate) fn record_readback(
        &self,
        ctx: &mut FrameContext<'_>,
    ) -> Result<PendingBufferReadback> {
        let (buffer, size_in_bytes, counted_on_gpu) = match &self.content {
            BufferContent::Cpu(_) | BufferContent::Text(_) => {
                return Ok(PendingBufferReadback::ready(self.clone()));
            }
            BufferContent::Gpu {
                buffer,
                size_in_bytes,
                counted_on_gpu,
                ..
            } => (buffer, *size_in_bytes, counted_on_gpu),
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
        // The count first, in the first word, when it is on the GPU: a copy
        // offset is a multiple of 4 bytes, and the decode copies the
        // elements out of their unaligned bytes.
        let count_size = match counted_on_gpu {
            None => 0,
            Some(_) => COUNT_SIZE_IN_BYTES,
        };
        let readback_size = count_size + size_in_bytes;
        let readback = acquire_readback_buffer(ctx, readback_size)?;
        if let Some(count) = counted_on_gpu {
            ctx.frame.encoder().copy_buffer_to_buffer(
                count.buffer(),
                0,
                &readback,
                0,
                COUNT_SIZE_IN_BYTES,
            );
        }
        ctx.frame
            .encoder()
            .copy_buffer_to_buffer(buffer, 0, &readback, count_size, size_in_bytes);
        let (key, stored) = (self.key, self.stored()?);
        let element_size = buffer_element_size_in_bytes(&stored)?;
        Ok(PendingBufferReadback::in_flight(
            ReadbackMapping::new(readback, ctx.gpu.device.clone(), readback_size),
            move |bytes| {
                let elements = match count_size {
                    0 => bytes,
                    _ => {
                        let capacity = (bytes.len() as u64 - count_size) / element_size;
                        let count = u64::from(count_from_bytes(bytes)?).min(capacity);
                        bytes
                            .get(count_size as usize..(count_size + count * element_size) as usize)
                            .internal_context("the counted elements out of their readback")?
                    }
                };
                Ok(BufferData {
                    key,
                    held: Held::Stored(stored),
                    content: BufferContent::Cpu(elements_from_bytes(&stored, elements)?),
                })
            },
            KeptAs::when_asked_again(
                asked,
                |buffer| Data::Buffer(buffer.clone()),
                ctx.store.clone(),
                readback_key,
            ),
        ))
    }

    /// What its elements on the GPU as `element` are kept under: its upload,
    /// or its conversion.
    fn twin_key(&self, element: Stored) -> Key {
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
            BufferContent::Gpu {
                buffer,
                counted_on_gpu,
                ..
            } => {
                buffer.bytes_held_alone()
                    + counted_on_gpu
                        .as_ref()
                        .map_or(0, GpuCount::bytes_held_alone)
            }
            BufferContent::Cpu(_) | BufferContent::Text(_) => 0,
        }
    }

    /// Whether it was made on the GPU, so a device loss takes it.
    pub(crate) fn is_made_on_gpu(&self) -> bool {
        matches!(self.content, BufferContent::Gpu { .. })
    }
}

/// How many elements stored as `stored` the first `size_in_bytes` of `buffer`
/// hold, which must be a whole number of them.
fn capacity_of(buffer: &PooledBuffer, size_in_bytes: u64, stored: &Stored) -> Result<usize> {
    let element_size = buffer_element_size_in_bytes(stored)?;
    if !size_in_bytes.is_multiple_of(element_size) || size_in_bytes > buffer.size() {
        return Err(internal_error!(
            "{size_in_bytes} bytes of a {} bytes buffer are not a whole number of {stored:?} elements",
            buffer.size()
        ));
    }
    Ok((size_in_bytes / element_size) as usize)
}

/// A buffer holding `bytes` once the frame's upload ran, which a pass can
/// bind for storage and copy: zeros when there are none, the room for an
/// element an empty buffer is bound over (`ELEMENT_ROOM_IN_BYTES`).
fn upload_elements(bytes: &[u8], ctx: &mut FrameContext<'_>) -> Result<PooledBuffer> {
    let room = [0; ELEMENT_ROOM_IN_BYTES as usize];
    ctx.upload_buffer(
        wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        if bytes.is_empty() { &room } else { bytes },
    )
}

/// The room every storage buffer has at the least, the widest element a
/// shader's array holds, a `vec4` of 32-bit components: WGSL has no empty
/// array, so an empty buffer is bound over one element
/// (`BoundResource::storage_buffer`), its length still 0. See
/// `297-Empty Buffers.md`.
pub(crate) const ELEMENT_ROOM_IN_BYTES: u64 = size_of::<[f32; 4]>() as u64;

/// The buffer a storage buffer of `size_in_bytes` lives in: bound for storage,
/// cleared, and copied from and into, with room for an element when it holds
/// none.
pub(crate) fn storage_buffer_spec(size_in_bytes: u64) -> BufferSpec {
    BufferSpec {
        size: padded_buffer_size(size_in_bytes.max(ELEMENT_ROOM_IN_BYTES) as usize),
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
    use crate::operations::BoundResource;
    use slots::AngleUnit;

    /// The first elements are the first, of every kind of content, and a
    /// count past the end keeps them all.
    #[test]
    fn its_first_elements_are_kept_in_order() {
        let numbers = BufferData::from_cpu(Key::of(&0u8), vec![1.0f32, 2.0, 3.0]);
        let first = numbers.first_elements(Key::of(&1u8), 2).unwrap();
        assert_eq!(first.elements::<f32>().unwrap(), [1.0, 2.0]);
        assert_eq!(
            numbers
                .first_elements(Key::of(&2u8), 7)
                .unwrap()
                .known_len()
                .unwrap(),
            3
        );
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
        assert_eq!(
            texts
                .first_elements(Key::of(&5u8), 0)
                .unwrap()
                .known_len()
                .unwrap(),
            0
        );
    }

    #[test]
    fn its_elements_are_read_in_their_format() {
        let buffer = BufferData::from_cpu(Key::of(&0u8), vec![0.5f32, -1.0, 2.0]);
        assert_eq!(buffer.elements::<f32>().unwrap(), [0.5, -1.0, 2.0]);
        assert_eq!(buffer.cpu_bytes(), 3 * size_of::<f32>() as u64);
    }

    /// The same width in another format is still another format: an `f32`
    /// buffer read as `u32` would reinterpret its bits.
    #[test]
    fn reading_it_in_another_format_is_refused() {
        let buffer = BufferData::from_cpu(Key::of(&0u8), vec![0.5f32; 4]);
        assert!(buffer.elements::<u32>().is_err());
        assert!(buffer.elements::<f64>().is_err());
    }

    fn column(key: u8) -> BufferData {
        BufferData::from_cpu(Key::of(&key), vec![[0.25f32, 0.5], [0.75, 1.0]])
    }

    const VECTOR2: Stored = Stored::VECTOR2_F32;
    const VECTOR4: Stored = Stored::VECTOR4_F32;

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

    /// A GPU buffer is handed over alone when nothing else holds it, and
    /// shared while a clone is held elsewhere.
    #[test]
    fn a_gpu_buffer_is_handed_over_alone_only_when_nothing_else_holds_it() {
        let runtime = Runtime::new_headless().unwrap();
        let store = CacheStore::default();
        in_frame(&runtime, &store, 1, |ctx| {
            let on_the_gpu = |ctx: &mut FrameContext<'_>| {
                column(1)
                    .into_writable(Key::of(&2u8), VECTOR2, ctx)
                    .unwrap()
            };
            let (taken, _) = on_the_gpu(ctx).into_gpu_buffer(VECTOR2, ctx).unwrap();
            assert_eq!(taken.handover(), Handover::Alone);
            let shared = on_the_gpu(ctx);
            let _kept = shared.clone();
            let (taken, _) = shared.into_gpu_buffer(VECTOR2, ctx).unwrap();
            assert_eq!(taken.handover(), Handover::Shared);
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
    fn bound_and_read_back<T: BufferElement>(column: &BufferData, element: Stored) -> Vec<T> {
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
            bound_and_read_back::<f32>(&numbers, Stored::NUMBER_F32),
            [0.5, -1.25e3]
        );
        let integers = BufferData::from_cpu(Key::of(&1u8), vec![3i64, -4]);
        assert_eq!(
            bound_and_read_back::<i32>(&integers, Stored::INTEGER_I32),
            [3, -4]
        );
    }

    fn assert_close(actual: &[f32], expected: &[f32]) {
        assert_eq!(actual.len(), expected.len(), "{actual:?}");
        for (actual, expected) in actual.iter().zip(expected) {
            assert!((actual - expected).abs() < 1e-3, "{actual} != {expected}");
        }
    }

    /// A Table's sRGB colours reach a shader reading linear ones decoded,
    /// and premultiplied where it reads them so.
    #[test]
    fn a_colour_column_is_uploaded_in_the_space_and_alpha_its_shader_declares() {
        let colors =
            BufferData::from_cpu(Key::of(&0u8), vec![StraightSrgbF64([0.5, 1.0, 0.0, 0.5])]);
        let straight =
            bound_and_read_back::<[f32; 4]>(&colors, Stored::shader_color(AlphaEncoding::Straight));
        assert_close(&straight[0], &[0.214, 1.0, 0.0, 0.5]);
        let premultiplied = bound_and_read_back::<[f32; 4]>(
            &colors,
            Stored::shader_color(AlphaEncoding::Premultiplied),
        );
        assert_close(&premultiplied[0], &[0.107, 0.5, 0.0, 0.5]);
    }

    /// A colour without alpha gains one of 1.
    #[test]
    fn an_opaque_colour_column_gains_an_alpha_of_one() {
        let colors = BufferData::from_cpu(Key::of(&0u8), vec![OpaqueSrgbF64([0.5, 0.5, 0.5])]);
        let read =
            bound_and_read_back::<[f32; 4]>(&colors, Stored::shader_color(AlphaEncoding::Straight));
        assert_close(&read[0], &[0.214, 0.214, 0.214, 1.0]);
    }

    fn angles(format: Format, unit: AngleUnit) -> Stored {
        Stored::new(Encoding::Angle { unit }, format).unwrap()
    }

    #[test]
    fn an_angle_column_is_uploaded_in_the_unit_its_shader_declares() {
        let degrees = BufferData::from_cpu_bytes(
            Key::of(&0u8),
            angles(Format::F64, AngleUnit::Degrees),
            bytemuck::cast_slice(&[180f64, -90.]),
        )
        .unwrap();
        let radians = bound_and_read_back::<f32>(&degrees, angles(Format::F32, AngleUnit::Radians));
        assert_close(
            &radians,
            &[std::f32::consts::PI, -std::f32::consts::FRAC_PI_2],
        );
    }

    /// A buffer made on the GPU is converted there as the CPU converts one:
    /// a colour's space and alpha, an angle's unit.
    #[test]
    fn a_gpu_column_converts_colours_and_angles_as_the_cpu_does() {
        let runtime = Runtime::new_headless().unwrap();
        let store = CacheStore::default();
        let srgb = Stored::new(Encoding::SRGB_STRAIGHT_IN_RANGE, Format::F32).unwrap();
        let converted_on_the_gpu = |pull, column: BufferData, to: Stored| {
            in_frame(&runtime, &store, pull, |ctx| {
                let from = column.stored().unwrap();
                column
                    .into_writable(Key::of(&(1u8, from)), from, ctx)
                    .unwrap()
                    .into_writable(Key::of(&(2u8, to)), to, ctx)
                    .unwrap()
                    .to_cpu(ctx)
                    .unwrap()
            })
        };
        let colors = BufferData::from_cpu_bytes(
            Key::of(&0u8),
            srgb,
            bytemuck::cast_slice(&[0.5f32, 1.0, 0.0, 0.5]),
        )
        .unwrap();
        let premultiplied = Stored::shader_color(AlphaEncoding::Premultiplied);
        let on_the_gpu = converted_on_the_gpu(1, colors.clone(), premultiplied);
        let on_the_cpu = bound_and_read_back::<[f32; 4]>(&colors, premultiplied);
        assert_close(
            &on_the_gpu.elements::<[f32; 4]>().unwrap()[0],
            &on_the_cpu[0],
        );
        assert_close(&on_the_cpu[0], &[0.107, 0.5, 0.0, 0.5]);
        let degrees = BufferData::from_cpu_bytes(
            Key::of(&3u8),
            angles(Format::F32, AngleUnit::Degrees),
            bytemuck::cast_slice(&[90f32]),
        )
        .unwrap();
        let turns = converted_on_the_gpu(2, degrees, angles(Format::F32, AngleUnit::Turns));
        assert_close(turns.elements::<f32>().unwrap(), &[0.25]);
    }

    /// A colour is never bound as plain numbers: that takes a reading the
    /// compiler inserts, not an upload.
    #[test]
    fn a_column_bound_as_another_kind_is_refused() {
        let runtime = Runtime::new_headless().unwrap();
        let store = CacheStore::default();
        let colors =
            BufferData::from_cpu(Key::of(&0u8), vec![StraightSrgbF64([0.5, 1.0, 0.0, 0.5])]);
        in_frame(&runtime, &store, 1, |ctx| {
            assert!(colors.to_gpu_buffer(VECTOR4, ctx).is_err());
        });
    }

    /// An empty column, on the CPU or made on the GPU, is bound over the room
    /// for its widest element, and stays empty - its binding flagged when the
    /// shader reads its length, which would count that room as an element.
    #[test]
    fn an_empty_column_is_bound_over_one_element_and_flags_a_read_length() {
        let runtime = Runtime::new_headless().unwrap();
        let store = CacheStore::default();
        let empty = BufferData::from_cpu(Key::of(&0u8), Vec::<[f32; 4]>::new());
        in_frame(&runtime, &store, 1, |ctx| {
            let on_the_gpu = (empty.clone())
                .into_writable(Key::of(&1u8), VECTOR4, ctx)
                .unwrap();
            for column in [&empty, &on_the_gpu] {
                for length_read in [false, true] {
                    let BoundResource::StorageBuffer {
                        size_in_bytes,
                        misread_length,
                        ..
                    } = BoundResource::storage_buffer(column, VECTOR4, length_read, ctx).unwrap()
                    else {
                        panic!("a column is bound as a storage buffer");
                    };
                    assert_eq!(size_in_bytes, ELEMENT_ROOM_IN_BYTES);
                    assert_eq!(misread_length, length_read);
                }
            }
            assert_eq!(on_the_gpu.to_cpu(ctx).unwrap().known_len().unwrap(), 0);
        });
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
                .to_gpu_buffer(Stored::INTEGER_U32, ctx)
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
                .into_writable(Key::of(&1u8), Stored::INT_VECTOR2_I32, ctx)
                .unwrap();
            on_the_gpu
                .into_writable(Key::of(&2u8), Stored::INT_VECTOR2_U32, ctx)
                .unwrap()
                .to_cpu(ctx)
                .unwrap()
        });
        assert_eq!(unsigned.elements::<[u32; 2]>().unwrap(), [[0, 5], [7, 0]]);
    }

    /// A buffer counted on the GPU is read back with its count: its counted
    /// elements alone, of a length the CPU then knows, though its storage
    /// holds more.
    #[test]
    fn a_buffer_counted_on_the_gpu_reads_back_its_counted_elements() {
        let runtime = Runtime::new_headless().unwrap();
        let store = CacheStore::default();
        let read = in_frame(&runtime, &store, 1, |ctx| {
            let storage = BufferData::from_cpu(Key::of(&0u8), vec![1.0f32, 2.0, 3.0, 4.0])
                .into_writable(Key::of(&1u8), NUMBER, ctx)
                .unwrap();
            let (buffer, size_in_bytes) = storage.to_gpu_buffer(NUMBER, ctx).unwrap();
            let count = CountData::Known(3).into_writable(ctx).unwrap();
            let counted =
                BufferData::from_gpu_counted(Key::of(&2u8), buffer, size_in_bytes, NUMBER, count)
                    .unwrap();
            assert!(counted.known_len().is_err());
            assert_eq!(counted.capacity(), 4);
            let CountData::OnGpu(count) = counted.count().unwrap() else {
                panic!("a buffer counted on the GPU has a count known on the CPU");
            };
            assert_eq!(count.capacity(), 4);
            counted.to_cpu(ctx).unwrap()
        });
        assert_eq!(read.elements::<f32>().unwrap(), [1.0, 2.0, 3.0]);
        assert_eq!(read.known_len().unwrap(), 3);
    }

    /// A buffer counted on the GPU, written into a copy since something else
    /// holds it, keeps its count: the copy holds as many elements.
    #[test]
    fn a_copy_of_a_buffer_counted_on_the_gpu_keeps_its_count() {
        let runtime = Runtime::new_headless().unwrap();
        let store = CacheStore::default();
        let read = in_frame(&runtime, &store, 1, |ctx| {
            let storage = BufferData::from_cpu(Key::of(&0u8), vec![1.0f32, 2.0, 3.0, 4.0])
                .into_writable(Key::of(&1u8), NUMBER, ctx)
                .unwrap();
            let count = CountData::Known(2).into_writable(ctx).unwrap();
            let counted = storage.counted_by(count).unwrap();
            let kept = counted.clone();
            let copy = counted.into_writable(Key::of(&2u8), NUMBER, ctx).unwrap();
            let (CountData::OnGpu(copy_count), CountData::OnGpu(kept_count)) =
                (copy.count().unwrap(), kept.count().unwrap())
            else {
                panic!("a copy of a buffer counted on the GPU is not counted there");
            };
            assert_eq!(**copy_count.buffer(), **kept_count.buffer());
            copy.to_cpu(ctx).unwrap()
        });
        assert_eq!(read.elements::<f32>().unwrap(), [1.0, 2.0]);
    }

    /// Grown, a buffer keeps its elements, zeros after them; one already
    /// holding as many stays the buffer it is.
    #[test]
    fn a_grown_buffer_keeps_its_elements() {
        let runtime = Runtime::new_headless().unwrap();
        let store = CacheStore::default();
        let grown = in_frame(&runtime, &store, 1, |ctx| {
            let on_the_gpu = BufferData::from_cpu(Key::of(&0u8), vec![1.0f32, 2.0])
                .into_writable(Key::of(&1u8), NUMBER, ctx)
                .unwrap();
            let buffer = (*on_the_gpu.to_gpu_buffer(NUMBER, ctx).unwrap().0).clone();
            let kept = on_the_gpu.grown(Key::of(&2u8), 2, ctx).unwrap();
            assert_eq!(*kept.to_gpu_buffer(NUMBER, ctx).unwrap().0, buffer);
            let grown = kept.grown(Key::of(&3u8), 5, ctx).unwrap();
            assert_eq!(grown.capacity(), 5);
            grown.to_cpu(ctx).unwrap()
        });
        assert_eq!(grown.elements::<f32>().unwrap(), [1.0, 2.0, 0.0, 0.0, 0.0]);
    }

    const NUMBER: Stored = Stored::NUMBER_F32;

    #[test]
    fn a_column_of_texts_is_read_as_texts_alone() {
        let texts: TextColumn = ["star", "wars"].into_iter().collect();
        let column = BufferData::from_texts(Key::of(&0u8), texts.clone());
        assert_eq!(column.known_len().unwrap(), 2);
        assert_eq!(*column.texts().unwrap(), texts);
        assert!(column.elements::<u32>().is_err());
    }

    #[test]
    fn a_column_of_texts_is_never_uploaded() {
        let runtime = Runtime::new_headless().unwrap();
        let store = CacheStore::default();
        let column = BufferData::from_texts(Key::of(&0u8), ["star"].into_iter().collect());
        in_frame(&runtime, &store, 1, |ctx| {
            assert!(column.to_gpu_buffer(Stored::INTEGER_U32, ctx).is_err());
        });
    }
}
