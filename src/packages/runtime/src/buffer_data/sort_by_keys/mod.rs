//! Values sorted by their keys on the GPU: a stable least-significant-digit
//! radix sort of `u32` keys of one or several words, each word sorted in
//! passes of 8 bits, least significant first, as many as the bits it uses.
//! A pass counts each digit in each tile of keys (`tile histogram`), turns
//! the counts into where each tile's keys of each digit go (`scan`, which a
//! sort of few tiles leaves to the scatter), then moves every key and its
//! value there (`scatter`), ranking keys of the same digit within a subgroup
//! by ballots rather than through workgroup memory. Every pass of a sort is
//! recorded into one compute pass. The choices measured, and the
//! alternatives rejected: `296-GPU Radix Sort.md`.

use super::{BufferData, storage_buffer_spec};
use crate::gpu::buffer_pipeline::{BufferAccess, BufferPipeline};
use crate::gpu::dispatch::Dispatch;
use crate::prelude::*;
use slots::IntWidth;
use workgroup_layout::WorkgroupLayout;

mod workgroup_layout;

const DIGIT_BITS: u32 = 8;
/// The values a digit takes.
const DIGITS: u32 = 1 << DIGIT_BITS;
/// The keys each invocation ranks per pass: a tile is a workgroup's
/// invocations times as many.
const KEYS_PER_INVOCATION: u32 = 4;
/// The subgroups a workgroup aims to hold, where the adapter's smallest
/// subgroups allow it.
const SUBGROUPS_PER_WORKGROUP: u32 = 8;
const MAX_WORKGROUP_SIZE: u32 = 256;
// A tile's count of a digit fits in half a `u32`, which the scatter packs
// two of in a word.
const _: () = assert!(MAX_WORKGROUP_SIZE * KEYS_PER_INVOCATION < 1 << 16);
/// The most tiles a sort sums the offsets of in its scatter, rather than
/// scanning them in a dispatch of their own.
const MAX_TILES_SUMMED_IN_SCATTER: u64 = 32;
const U32: Encoding = Encoding::Integer(IntWidth::U32);
const WORD_SIZE_IN_BYTES: u64 = size_of::<u32>() as u64;

/// The bits of a key word its keys use, which says how many passes sort by
/// it.
#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub enum KeyBits {
    All,
    /// Below the next power of two of its buffer's capacity: an index into
    /// the buffer, a cell of a table of its size. A key past it is
    /// mis-sorted, silently.
    BelowCapacity,
}

/// Whether a sort returns a key word, sorted.
#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub enum KeyWordOutput {
    Returned,
    /// Only sorted by: the sort stops moving it once no later pass reads it.
    Omitted,
}

/// A word of the keys a sort sorts by.
pub struct KeyWord {
    pub buffer: BufferData,
    pub bits: KeyBits,
    /// The cache key of its sorted copy, `None` for a word only sorted by
    /// (`KeyWordOutput::Omitted`).
    pub output_cache_key: Option<Key>,
}

/// `values` sorted stably by `keys`, the most significant word first, and
/// the key words returned (those with an output cache key), sorted too. As
/// many elements are sorted as `values` counts, which counts every output.
/// Every buffer holds `u32`s. The results are where the passes leave them,
/// in an input the sort holds alone. A user error on a GPU without subgroup
/// operations.
#[tracing::instrument(skip_all)]
pub fn sorted_by_keys(
    keys: Vec<KeyWord>,
    values: (BufferData, Key),
    ctx: &mut FrameContext<'_>,
) -> Result<(Vec<BufferData>, BufferData)> {
    let layout = ctx.store.memo(Key::of(&"sort workgroup layout"), || {
        WorkgroupLayout::of(ctx.gpu)
    })?;
    let (values, values_cache_key) = values;
    if keys.is_empty() {
        return Err(internal_error!("a sort by no key word"));
    }
    for buffer in keys.iter().map(|word| &word.buffer).chain([&values]) {
        if buffer.encoding() != U32 {
            return Err(internal_error!(
                "a buffer of {:?} sorted by keys, which sorts u32s alone: a signed key would sort its negatives after its positives",
                buffer.encoding()
            ));
        }
    }
    // The capacity every buffer holds, which the passes sort at most.
    let capacity = keys
        .iter()
        .map(|word| word.buffer.capacity())
        .fold(values.capacity(), usize::min);
    let count = match values.count()? {
        CountData::Known(count) if count as usize > capacity => {
            return Err(internal_error!(
                "{count} values sorted by keys of {capacity} elements"
            ));
        }
        known @ CountData::Known(_) => known,
        CountData::OnGpu(count) => CountData::OnGpu(count.counting(capacity)),
    };
    let passes = Passes::of(&keys);
    let (mut moved, output_cache_keys) = moved_buffers(keys, values, &passes, ctx)?;
    // One workgroup per tile of the keys counted, dispatched indirectly when
    // the GPU alone knows the count - measured faster than a direct dispatch
    // over the capacity whose workgroups past the count return at once.
    if passes.total() > 0
        && let Some(dispatch) = Dispatch::new(
            [&count, &CountData::Known(1), &CountData::Known(1)],
            [layout.tile(), 1, 1],
            ctx,
        )?
    {
        let scratch = Scratch::new(&layout, capacity, &count, &passes, ctx)?;
        let (steps, bind_groups) = plan_steps(&passes, &moved, &scratch)?;
        record_steps(&layout, &steps, bind_groups, &scratch, &dispatch, ctx)?;
    }
    let output_size_in_bytes = capacity as u64 * WORD_SIZE_IN_BYTES;
    let output = |buffer: &PooledBuffer, cache_key: Key| match &count {
        CountData::Known(_) => {
            BufferData::from_gpu(cache_key, buffer.clone(), output_size_in_bytes, U32)
        }
        CountData::OnGpu(count) => BufferData::from_gpu_counted(
            cache_key,
            buffer.clone(),
            output_size_in_bytes,
            U32,
            count.clone(),
        ),
    };
    let values = moved.pop().internal_context("a sort with no values")?;
    let keys = moved
        .iter()
        .zip(output_cache_keys)
        .filter_map(|(word, cache_key)| Some(output(word.after(passes.total()), cache_key?)))
        .collect::<Result<Vec<_>>>()?;
    Ok((
        keys,
        output(values.after(passes.total()), values_cache_key)?,
    ))
}

/// How many passes sort by each key word.
struct Passes {
    /// Each word's, the most significant first.
    per_word: Vec<u32>,
}

impl Passes {
    fn of(keys: &[KeyWord]) -> Self {
        Self {
            per_word: keys
                .iter()
                .map(|word| passes_of(word.bits, word.buffer.capacity()))
                .collect(),
        }
    }

    fn total(&self) -> usize {
        self.per_word.iter().map(|&passes| passes as usize).sum()
    }

    /// The passes before the first one sorting by `word`.
    fn before_word(&self, word: usize) -> usize {
        self.per_word
            .iter()
            .skip(word + 1)
            .map(|&passes| passes as usize)
            .sum()
    }

    /// Every pass, in order: the word it sorts by, and where its digit
    /// starts in the word.
    fn iter(&self) -> impl Iterator<Item = DigitPlace> + '_ {
        (self.per_word.iter().enumerate().rev()).flat_map(|(word, &passes)| {
            (0..passes).map(move |pass| DigitPlace {
                word,
                shift: pass * DIGIT_BITS,
            })
        })
    }
}

/// The passes sorting by a word of `bits`, in a buffer of `capacity`
/// elements: one per digit, none for a word whose keys are all 0.
fn passes_of(bits: KeyBits, capacity: usize) -> u32 {
    let bits = match bits {
        KeyBits::All => u32::BITS,
        KeyBits::BelowCapacity => key_table_length(capacity).trailing_zeros(),
    };
    bits.min(u32::BITS).div_ceil(DIGIT_BITS)
}

/// The length of a table a key word of `KeyBits::BelowCapacity` indexes, in
/// a buffer of `capacity` elements: the power of two its keys stay below. A
/// grid's cell table is this long (`BufferLength::KeyTable`), and its cells
/// sort in as few passes as that many bits need.
pub fn key_table_length(capacity: usize) -> usize {
    capacity.next_power_of_two()
}

/// Which bits of which key word a pass sorts by.
#[derive(Clone, Copy)]
struct DigitPlace {
    /// Its index among the key words, the most significant first.
    word: usize,
    shift: u32,
}

/// A buffer a sort moves - a key word or the values: its elements in
/// `input`, then in each of `ping_pong` in turn, one move per pass of the
/// first `moves` passes.
struct MovedBuffer {
    input: PooledBuffer,
    /// Where its moves write, the first into the first; the second into the
    /// second, or into the input when it is `None`: an input the sort holds
    /// alone, or one moved only once. `None` when it never moves.
    ping_pong: Option<(PooledBuffer, Option<PooledBuffer>)>,
    moves: usize,
}

/// The key words, then the values, each moved as long as a pass reads it or
/// it is returned; and the output cache key of each word.
fn moved_buffers(
    keys: Vec<KeyWord>,
    values: BufferData,
    passes: &Passes,
    ctx: &mut FrameContext<'_>,
) -> Result<(Vec<MovedBuffer>, Vec<Option<Key>>)> {
    let total = passes.total();
    let mut moved = Vec::with_capacity(keys.len() + 1);
    let mut output_cache_keys = Vec::with_capacity(keys.len());
    for (index, (word, &own_passes)) in keys.into_iter().zip(&passes.per_word).enumerate() {
        let moves = match (word.output_cache_key, own_passes) {
            (Some(_), _) => total,
            (None, 0) => 0,
            // Until its last pass, which reads it a last time.
            (None, own_passes) => passes.before_word(index) + own_passes as usize - 1,
        };
        moved.push(MovedBuffer::new(word.buffer, moves, ctx)?);
        output_cache_keys.push(word.output_cache_key);
    }
    moved.push(MovedBuffer::new(values, total, ctx)?);
    Ok((moved, output_cache_keys))
}

impl MovedBuffer {
    fn new(buffer: BufferData, moves: usize, ctx: &mut FrameContext<'_>) -> Result<Self> {
        let (taken, size_in_bytes) = buffer.into_gpu_buffer(U32, ctx)?;
        let acquire = |ctx: &mut FrameContext<'_>| {
            ctx.store
                .acquire_buffer(ctx.gpu, &storage_buffer_spec(size_in_bytes))
        };
        // Moved into once at most, never into the second.
        if moves <= 1 {
            let ping_pong = if moves == 0 {
                None
            } else {
                Some((acquire(ctx)?, None))
            };
            return Ok(Self {
                input: taken.into_handle(),
                ping_pong,
                moves,
            });
        }
        let first = acquire(ctx)?;
        let mut shared_input = None;
        let reused = ctx.reuse_or(taken, |shared, ctx| {
            shared_input = Some(shared);
            acquire(ctx)
        })?;
        let (input, second) = match shared_input {
            Some(input) => (input, Some(reused)),
            None => (reused, None),
        };
        Ok(Self {
            input,
            ping_pong: Some((first, second)),
            moves,
        })
    }

    /// Where its elements are once `passes` passes ran.
    fn after(&self, passes: usize) -> &PooledBuffer {
        let moved = passes.min(self.moves);
        match (&self.ping_pong, moved) {
            (_, 0) | (None, _) => &self.input,
            (Some((first, _)), moved) if moved % 2 == 1 => first,
            (Some((_, Some(second))), _) => second,
            (Some((_, None)), _) => &self.input,
        }
    }
}

/// What a sort's passes share, besides the buffers they move.
struct Scratch {
    count: PooledBuffer,
    /// One `Parameters` per pass, each at its own offset.
    parameters: PooledBuffer,
    parameters_stride: u32,
    /// How many keys of each digit each tile holds, digit by digit, tile by
    /// tile, which the scan, when it runs, turns into where they go.
    tile_counts: PooledBuffer,
    /// The tiles of the capacity, which the count never passes.
    max_tiles: u64,
    /// How many keys of each digit there are, pass by pass.
    totals: PooledBuffer,
}

/// What a dispatch of a sort reads besides its buffers: the WGSL
/// `Parameters`.
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
#[repr(C)]
struct Parameters {
    capacity: u32,
    shift: u32,
    totals_start: u32,
    /// The WGSL struct's size rounded to 16 bytes, as a uniform's is.
    padding: u32,
}

impl Scratch {
    fn new(
        layout: &WorkgroupLayout,
        capacity: usize,
        count: &CountData,
        passes: &Passes,
        ctx: &mut FrameContext<'_>,
    ) -> Result<Self> {
        let parameters_stride = ctx.gpu.device.limits().min_uniform_buffer_offset_alignment;
        let mut parameters = Vec::new();
        for (index, place) in passes.iter().enumerate() {
            let entry = Parameters {
                capacity: capacity as u32,
                shift: place.shift,
                totals_start: index as u32 * DIGITS,
                padding: 0,
            };
            parameters.extend_from_slice(bytemuck::bytes_of(&entry));
            parameters.resize(
                parameters
                    .len()
                    .next_multiple_of(parameters_stride as usize),
                0,
            );
        }
        let max_tiles = (capacity as u64).div_ceil(u64::from(layout.tile()));
        let storage = |words: u64| {
            ctx.store
                .acquire_buffer(ctx.gpu, &storage_buffer_spec(words * WORD_SIZE_IN_BYTES))
        };
        let tile_counts = storage(u64::from(DIGITS) * max_tiles)?;
        let totals = storage(u64::from(DIGITS) * passes.total() as u64)?;
        Ok(Self {
            count: count.to_gpu_buffer(ctx)?,
            parameters: ctx.upload_buffer(wgpu::BufferUsages::UNIFORM, &parameters)?,
            parameters_stride,
            tile_counts,
            max_tiles,
            totals,
        })
    }

    fn parameters_binding(&self) -> wgpu::BufferBinding<'_> {
        wgpu::BufferBinding {
            buffer: &self.parameters,
            offset: 0,
            size: wgpu::BufferSize::new(size_of::<Parameters>() as u64),
        }
    }
}

/// The kernels of a sort.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Kernel {
    TileHistogram,
    Scan,
    /// Moving `moved` buffers.
    Scatter {
        moved: usize,
        offsets: TileOffsets,
    },
}

/// Where a scatter finds where its tile's keys of each digit go.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum TileOffsets {
    /// In the tile counts, which the scan turned into them.
    Scanned,
    /// It sums the totals of the smaller digits and the tile counts of the
    /// tiles before: for a sort of a few tiles, where a scan's dispatch
    /// costs more than the sums.
    Summed,
}

impl Kernel {
    fn label(self) -> &'static str {
        match self {
            Kernel::TileHistogram => "sort tile histogram",
            Kernel::Scan => "sort scan",
            Kernel::Scatter { .. } => "sort scatter",
        }
    }

    /// Its pipeline, built once per device: the shader written on a miss.
    fn pipeline(
        self,
        layout: &WorkgroupLayout,
        ctx: &FrameContext<'_>,
    ) -> Result<Arc<BufferPipeline>> {
        let key = Key::of(&(self.label(), layout.size, layout.subgroup_slots, self));
        ctx.store.memo(key, || {
            let (wgsl, access) = match self {
                Kernel::TileHistogram => (
                    layout.tile_histogram_wgsl(),
                    vec![READ, READ_WRITE, READ_WRITE],
                ),
                Kernel::Scan => (layout.scan_wgsl(), vec![READ, READ_WRITE]),
                Kernel::Scatter { moved, offsets } => (
                    layout.scatter_wgsl(moved, offsets),
                    [READ, READ]
                        .into_iter()
                        .chain(match offsets {
                            TileOffsets::Scanned => None,
                            TileOffsets::Summed => Some(READ),
                        })
                        .chain((0..moved).map(|_| READ))
                        .chain((0..moved).map(|_| READ_WRITE))
                        .collect(),
                ),
            };
            let access: Vec<BufferAccess> = [READ, BufferAccess::UniformAtDynamicOffset]
                .into_iter()
                .chain(access)
                .collect();
            BufferPipeline::new(ctx.gpu, self.label(), wgsl, &access)
        })
    }
}

const READ: BufferAccess = BufferAccess::ReadOnly;
const READ_WRITE: BufferAccess = BufferAccess::ReadWrite;

/// One dispatch of a sort: the bind group of its buffers, which says its
/// kernel, its parameters' offset and how many workgroups it runs.
struct Step {
    bind_group_index: usize,
    parameters_offset: u32,
    workgroups: Workgroups,
}

/// How many workgroups a dispatch of a sort runs.
#[derive(Clone, Copy)]
enum Workgroups {
    /// One per tile of the keys counted.
    PerTile,
    /// One per value of a digit.
    PerDigit,
}

/// The distinct bind groups of a sort's dispatches, each its kernel and its
/// buffers after the count and the parameters, which every one binds first.
#[derive(Default)]
struct BindGroups<'a>(Vec<(Kernel, Vec<&'a PooledBuffer>)>);

impl<'a> BindGroups<'a> {
    /// The index of the bind group of `kernel` over `buffers`, added unless
    /// one already binds them.
    fn index_or_insert(&mut self, kernel: Kernel, buffers: Vec<&'a PooledBuffer>) -> usize {
        let found = self.0.iter().position(|(other_kernel, other_buffers)| {
            *other_kernel == kernel
                && other_buffers.len() == buffers.len()
                && (other_buffers.iter().zip(&buffers))
                    .all(|(other, buffer)| same_buffer(other, buffer))
        });
        found.unwrap_or_else(|| {
            self.0.push((kernel, buffers));
            self.0.len() - 1
        })
    }
}

/// Whether `first` and `second` are one buffer.
fn same_buffer(first: &PooledBuffer, second: &PooledBuffer) -> bool {
    **first == **second
}

/// Every pass's dispatches - its tile histogram, its scan and its scatter -
/// and the distinct bind groups they bind.
fn plan_steps<'a>(
    passes: &Passes,
    moved: &'a [MovedBuffer],
    scratch: &'a Scratch,
) -> Result<(Vec<Step>, BindGroups<'a>)> {
    let mut bind_groups = BindGroups::default();
    let mut bind_group_index = |kernel, buffers| bind_groups.index_or_insert(kernel, buffers);
    let mut steps = Vec::new();
    let offsets = if scratch.max_tiles <= MAX_TILES_SUMMED_IN_SCATTER {
        TileOffsets::Summed
    } else {
        TileOffsets::Scanned
    };
    for (index, place) in passes.iter().enumerate() {
        let parameters_offset = index as u32 * scratch.parameters_stride;
        let keys = moved
            .get(place.word)
            .internal_context("a pass sorts by a key word the sort does not have")?
            .after(index);
        steps.push(Step {
            bind_group_index: bind_group_index(
                Kernel::TileHistogram,
                vec![keys, &scratch.tile_counts, &scratch.totals],
            ),
            parameters_offset,
            workgroups: Workgroups::PerTile,
        });
        if offsets == TileOffsets::Scanned {
            steps.push(Step {
                bind_group_index: bind_group_index(
                    Kernel::Scan,
                    vec![&scratch.totals, &scratch.tile_counts],
                ),
                parameters_offset,
                workgroups: Workgroups::PerDigit,
            });
        }
        let moved_by_pass: Vec<&MovedBuffer> =
            moved.iter().filter(|buffer| buffer.moves > index).collect();
        let scatter = Kernel::Scatter {
            moved: moved_by_pass.len(),
            offsets,
        };
        steps.push(Step {
            bind_group_index: bind_group_index(
                scatter,
                [keys, &scratch.tile_counts]
                    .into_iter()
                    .chain(match offsets {
                        TileOffsets::Scanned => None,
                        TileOffsets::Summed => Some(&scratch.totals),
                    })
                    .chain(moved_by_pass.iter().map(|buffer| buffer.after(index)))
                    .chain(moved_by_pass.iter().map(|buffer| buffer.after(index + 1)))
                    .collect(),
            ),
            parameters_offset,
            workgroups: Workgroups::PerTile,
        });
    }
    Ok((steps, bind_groups))
}

/// Builds each bind group once, then records every step into one compute
/// pass, its tiles dispatched by `dispatch`.
fn record_steps(
    layout: &WorkgroupLayout,
    steps: &[Step],
    bind_groups: BindGroups<'_>,
    scratch: &Scratch,
    dispatch: &Dispatch,
    ctx: &mut FrameContext<'_>,
) -> Result<()> {
    let bind_groups = bind_groups.0;
    let pipelines = bind_groups
        .iter()
        .map(|(kernel, _)| kernel.pipeline(layout, ctx))
        .collect::<Result<Vec<_>>>()?;
    let bound = ctx.gpu.catch_errors("bind a sort's buffers", || {
        bind_groups
            .iter()
            .zip(pipelines)
            .map(|((_, buffers), pipeline)| {
                let bindings: Vec<wgpu::BufferBinding<'_>> = [
                    scratch.count.as_entire_buffer_binding(),
                    scratch.parameters_binding(),
                ]
                .into_iter()
                .chain(
                    buffers
                        .iter()
                        .map(|buffer| buffer.as_entire_buffer_binding()),
                )
                .collect();
                let bind_group = pipeline.bind_group(&ctx.gpu.device, &bindings);
                (pipeline, bind_group)
            })
            .collect::<Vec<_>>()
    })?;
    ctx.frame.encoder().clear_buffer(&scratch.totals, 0, None);
    let per_digit = Dispatch::Direct([DIGITS, 1, 1]);
    let mut pass = ctx.frame.begin_compute_pass(Some("sort"));
    for step in steps {
        let (pipeline, bind_group) = bound
            .get(step.bind_group_index)
            .internal_context("a sort's dispatch binds a bind group it never made")?;
        let workgroups = match step.workgroups {
            Workgroups::PerTile => dispatch,
            Workgroups::PerDigit => &per_digit,
        };
        pipeline.record(&mut pass, bind_group, &[step.parameters_offset], workgroups);
    }
    Ok(())
}

#[cfg(test)]
mod tests;
