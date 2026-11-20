//! A buffer's elements picked by index, in the order of the indices: what
//! sorting, filtering or pairing a Table's rows does to each of its columns,
//! once the rows are chosen. On the CPU a copy of them, on the GPU a dispatch
//! of its own.

use super::storage_pass::StoragePass;
use super::{BufferContent, BufferData, TextColumn, elements_from_bytes, storage_buffer_spec};
use crate::prelude::*;
use slots::IntWidth;

impl BufferData {
    /// Its elements at `indices` - a column of integers, each one of its
    /// elements' - in their order, as a buffer of `key`: an element picked
    /// twice is there twice. Where it is made, CPU or GPU, the gathered
    /// buffer is too. Errs on an index past its end: whoever computed the
    /// indices computed them for another buffer.
    pub fn gathered(
        &self,
        key: Key,
        indices: &BufferData,
        ctx: &mut FrameContext<'_>,
    ) -> Result<BufferData> {
        let picked = indices.elements::<i64>()?;
        let len = self.len();
        let positions = picked
            .iter()
            .map(|&index| {
                usize::try_from(index)
                    .ok()
                    .filter(|&index| index < len)
                    .with_internal_context(|| {
                        format!("element {index} of a buffer of {len} is gathered")
                    })
            })
            .collect::<Result<Vec<usize>>>()?;
        let content = match &self.content {
            BufferContent::Cpu(elements) => {
                let element_size = super::buffer_element_size_in_bytes(&self.encoding)? as usize;
                let bytes = elements.bytes();
                let mut gathered = Vec::with_capacity(positions.len() * element_size);
                for &position in &positions {
                    let start = position * element_size;
                    gathered.extend_from_slice(
                        bytes
                            .get(start..start + element_size)
                            .internal_context("an element out of its buffer's bytes")?,
                    );
                }
                BufferContent::Cpu(elements_from_bytes(&self.encoding, &gathered)?)
            }
            BufferContent::Text(texts) => {
                let gathered = positions
                    .iter()
                    .map(|&position| {
                        texts
                            .get(position)
                            .internal_context("a text out of its column")
                    })
                    .collect::<Result<Vec<&str>>>()?;
                BufferContent::Text(Arc::new(gathered.into_iter().collect::<TextColumn>()))
            }
            BufferContent::Gpu {
                buffer,
                size_in_bytes,
                ..
            } => {
                let (gathered, gathered_size) = gathered_on_gpu(
                    (buffer, *size_in_bytes),
                    indices,
                    positions.len(),
                    self.encoding,
                    ctx,
                )?;
                BufferContent::Gpu {
                    buffer: gathered,
                    size_in_bytes: gathered_size,
                    len: positions.len(),
                }
            }
        };
        Ok(BufferData {
            key,
            encoding: self.encoding,
            content,
        })
    }
}

/// The `count` elements of `encoding` of `source` (the buffer and the size
/// of its elements) at `indices`, gathered into a buffer on the GPU, the
/// indices uploaded once per key. An element is gathered word by word: every
/// encoding a shader's array holds is made of 32-bit components.
fn gathered_on_gpu(
    source: (&PooledBuffer, u64),
    indices: &BufferData,
    count: usize,
    encoding: Encoding,
    ctx: &mut FrameContext<'_>,
) -> Result<(PooledBuffer, u64)> {
    let element_size = super::buffer_element_size_in_bytes(&encoding)?;
    if !element_size.is_multiple_of(4) {
        return Err(internal_error!(
            "a buffer of {encoding:?} on the GPU is not made of 32-bit words"
        ));
    }
    let words_per_element = element_size / 4;
    let size_in_bytes = element_size * count as u64;
    let destination = ctx
        .store
        .acquire_buffer(ctx.gpu, &storage_buffer_spec(size_in_bytes))?;
    if count == 0 {
        return Ok((destination, 0));
    }
    let (indices, indices_size) = indices.to_gpu_buffer(Encoding::Integer(IntWidth::U32), ctx)?;
    // Built once per element size.
    let gather = ctx
        .store
        .memo(Key::of(&("buffer gather", words_per_element)), || {
            StoragePass::new(
                ctx.gpu,
                "buffer gather",
                gather_wgsl(words_per_element),
                &[true, true, false],
            )
        })?;
    gather.dispatch(
        &[
            source,
            (&indices, indices_size),
            (&destination, size_in_bytes),
        ],
        count as u64 * words_per_element,
        ctx,
    )?;
    Ok((destination, size_in_bytes))
}

/// The shader gathering elements of `words` 32-bit words each, one word per
/// invocation.
fn gather_wgsl(words: u64) -> String {
    format!(
        r"
@group(0) @binding(0) var<storage, read> source: array<u32>;
@group(0) @binding(1) var<storage, read> indices: array<u32>;
@group(0) @binding(2) var<storage, read_write> destination: array<u32>;

@compute @workgroup_size({workgroup_size})
fn main(
    @builtin(global_invocation_id) id: vec3u,
    @builtin(num_workgroups) workgroups: vec3u,
) {{
    let index = id.x + id.y * workgroups.x * {workgroup_size}u;
    if index >= arrayLength(&destination) {{
        return;
    }}
    let element = index / {words}u;
    let word = index % {words}u;
    destination[index] = source[indices[element] * {words}u + word];
}}
",
        workgroup_size = StoragePass::WORKGROUP_SIZE,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Runtime;
    use crate::graph::in_frame;

    fn indices(indices: &[i64]) -> BufferData {
        BufferData::from_cpu(Key::of(&"indices"), indices.to_vec())
    }

    /// In the order of the indices, an element picked twice there twice, of
    /// every kind of content on the CPU.
    #[test]
    fn elements_are_gathered_in_the_order_of_their_indices() {
        let runtime = Runtime::new_headless().unwrap();
        let store = CacheStore::default();
        let numbers =
            BufferData::from_cpu(Key::of(&0u8), vec![[1.0f64, 2.0], [3.0, 4.0], [5.0, 6.0]]);
        let texts =
            BufferData::from_texts(Key::of(&1u8), ["un", "deux", "trois"].into_iter().collect());
        in_frame(&runtime, &store, 1, |ctx| {
            let picked = indices(&[2, 0, 2]);
            let numbers = numbers.gathered(Key::of(&2u8), &picked, ctx).unwrap();
            assert_eq!(
                numbers.elements::<[f64; 2]>().unwrap(),
                [[5.0, 6.0], [1.0, 2.0], [5.0, 6.0]]
            );
            let texts = texts.gathered(Key::of(&3u8), &picked, ctx).unwrap();
            let texts: Vec<&str> = texts.texts().unwrap().iter().collect();
            assert_eq!(texts, ["trois", "un", "trois"]);
            assert!(
                numbers
                    .gathered(Key::of(&4u8), &indices(&[]), ctx)
                    .unwrap()
                    .is_empty()
            );
        });
    }

    /// An index computed for another buffer is our bug, never a read past
    /// the end.
    #[test]
    fn an_index_past_the_end_is_refused() {
        let runtime = Runtime::new_headless().unwrap();
        let store = CacheStore::default();
        let numbers = BufferData::from_cpu(Key::of(&0u8), vec![1.0f64, 2.0]);
        in_frame(&runtime, &store, 1, |ctx| {
            assert!(
                numbers
                    .gathered(Key::of(&1u8), &indices(&[2]), ctx)
                    .is_err()
            );
            assert!(
                numbers
                    .gathered(Key::of(&1u8), &indices(&[-1]), ctx)
                    .is_err()
            );
        });
    }

    /// Made on the GPU, gathered there: elements of several words each, read
    /// back in the order of the indices.
    #[test]
    fn a_gpu_buffer_is_gathered_on_the_gpu() {
        let runtime = Runtime::new_headless().unwrap();
        let store = CacheStore::default();
        let column =
            BufferData::from_cpu(Key::of(&0u8), vec![[1.0f32, 2.0], [3.0, 4.0], [5.0, 6.0]]);
        let gathered = in_frame(&runtime, &store, 1, |ctx| {
            let on_the_gpu = column
                .into_writable(Key::of(&1u8), Encoding::Vector2(FloatWidth::F32), ctx)
                .unwrap();
            let gathered = on_the_gpu
                .gathered(Key::of(&2u8), &indices(&[1, 2, 1, 0]), ctx)
                .unwrap();
            assert!(gathered.is_made_on_gpu());
            gathered.to_cpu(ctx).unwrap()
        });
        assert_eq!(
            gathered.elements::<[f32; 2]>().unwrap(),
            [[3.0, 4.0], [5.0, 6.0], [3.0, 4.0], [1.0, 2.0]]
        );
    }
}
