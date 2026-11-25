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
        // TODO(Particles) a grid's cell table is sized by this same power of two: one
        // definition, shared with the table, once the grid sorts by its cells.
        KeyBits::BelowCapacity => capacity.next_power_of_two().trailing_zeros(),
    };
    bits.min(u32::BITS).div_ceil(DIGIT_BITS)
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

/// How a sort's workgroups are made, from the sizes of the adapter's
/// subgroups: each subgroup ranks its keys apart, so a workgroup keeps a
/// count of each digit per subgroup it may hold.
struct WorkgroupLayout {
    /// A multiple of every subgroup size, so a workgroup holds whole
    /// subgroups, which cover its tile.
    size: u32,
    /// The most subgroups a workgroup holds: of the smallest size.
    subgroup_slots: u32,
}

impl WorkgroupLayout {
    /// A user error on an adapter without subgroup operations, or whose
    /// subgroups this sort cannot rank keys with.
    fn of(gpu: &GpuDevice) -> Result<Self> {
        let info = gpu.adapter.get_info();
        let fix = "update the GPU driver, or pick another GPU";
        if !gpu.device.features().contains(wgpu::Features::SUBGROUP) {
            let error = user_error!(
                "the GPU {} has no subgroup operations, which sorting on the GPU needs",
                info.name
            )
            .fix(fix);
            return Err(if info.backend == wgpu::Backend::Dx12 {
                // FXC compiles no subgroup operation: only DXC does, which a
                // release links.
                error.fix("a build without DXC: enable `runtime`'s `static-dxc` feature")
            } else {
                error
            });
        }
        let (min, max) = (info.subgroup_min_size, info.subgroup_max_size);
        // A ballot holds 128 invocations.
        if !min.is_power_of_two() || !max.is_power_of_two() || min > max || max > 128 {
            return Err(user_error!(
                "the GPU {} has subgroups of {min} to {max} invocations, which sorting on the GPU cannot rank keys with",
                info.name
            )
            .fix(fix));
        }
        let size = (SUBGROUPS_PER_WORKGROUP * min)
            .max(max)
            .min(MAX_WORKGROUP_SIZE);
        let layout = Self {
            size,
            subgroup_slots: size / min,
        };
        // The scatter's counts, two per word, the start of each digit, the
        // sum of each subgroup, and the sorted length.
        let shared_bytes =
            (layout.subgroup_slots * DIGITS / 2 + DIGITS + layout.subgroup_slots + 1)
                * WORD_SIZE_IN_BYTES as u32;
        let limit = gpu.device.limits().max_compute_workgroup_storage_size;
        if shared_bytes > limit {
            return Err(user_error!(
                "sorting on the GPU {} takes {shared_bytes} bytes of workgroup memory, past the {limit} it has",
                info.name
            )
            .fix(fix));
        }
        Ok(layout)
    }

    /// The keys a workgroup sorts per pass.
    fn tile(&self) -> u32 {
        self.size * KEYS_PER_INVOCATION
    }

    /// What every kernel starts with: its constants, the count of keys
    /// sorted, its parameters, `sorted_length` and `workgroup_sums`.
    fn prelude(&self) -> String {
        format!(
            r"
const WORKGROUP_SIZE: u32 = {size}u;
const KEYS_PER_INVOCATION: u32 = {KEYS_PER_INVOCATION}u;
const TILE: u32 = {tile}u;
const DIGIT_BITS: u32 = {DIGIT_BITS}u;
const DIGITS: u32 = {DIGITS}u;
const SUBGROUP_SLOTS: u32 = {subgroup_slots}u;

/// What a dispatch reads besides its buffers, one per pass.
struct Parameters {{
    /// The elements every sorted buffer holds, which the count is clamped
    /// to.
    capacity: u32,
    /// Where the pass's digit starts in its key word.
    shift: u32,
    /// Where the pass's digit totals start in `totals`.
    totals_start: u32,
}}

@group(0) @binding(0) var<storage, read> count: u32;
@group(0) @binding(1) var<uniform> parameters: Parameters;

var<workgroup> shared_length: u32;

/// How many keys are sorted: the count, at most the capacity, uniform
/// across the workgroup.
fn sorted_length(local: u32) -> u32 {{
    if local == 0u {{
        shared_length = min(count, parameters.capacity);
    }}
    return workgroupUniformLoad(&shared_length);
}}

var<workgroup> subgroup_sums: array<u32, SUBGROUP_SLOTS>;

struct WorkgroupSums {{
    /// Over the invocations before this one.
    before: u32,
    /// Over all of them.
    total: u32,
}}

/// The sums of `value` over the workgroup's invocations.
fn workgroup_sums(value: u32, subgroup: u32, lane: u32, subgroups: u32) -> WorkgroupSums {{
    var before = subgroupExclusiveAdd(value);
    let subgroup_sum = subgroupAdd(value);
    if lane == 0u {{
        subgroup_sums[subgroup] = subgroup_sum;
    }}
    workgroupBarrier();
    var total = 0u;
    for (var other = 0u; other < subgroups; other++) {{
        let sum = subgroup_sums[other];
        if other < subgroup {{
            before += sum;
        }}
        total += sum;
    }}
    workgroupBarrier();
    return WorkgroupSums(before, total);
}}

fn tiles_of(length: u32) -> u32 {{
    return (length + TILE - 1u) / TILE;
}}

fn digit_of(key: u32) -> u32 {{
    return (key >> parameters.shift) & (DIGITS - 1u);
}}
",
            size = self.size,
            tile = self.tile(),
            subgroup_slots = self.subgroup_slots,
        )
    }

    /// Counts the keys of each digit in each tile, into `tile_counts`, and
    /// in all, into `totals`.
    fn tile_histogram_wgsl(&self) -> String {
        format!(
            r"{prelude}
@group(0) @binding(2) var<storage, read> keys: array<u32>;
@group(0) @binding(3) var<storage, read_write> tile_counts: array<u32>;
@group(0) @binding(4) var<storage, read_write> totals: array<atomic<u32>>;

var<workgroup> histogram: array<atomic<u32>, DIGITS>;

@compute @workgroup_size(WORKGROUP_SIZE)
fn main(
    @builtin(local_invocation_index) local: u32,
    @builtin(workgroup_id) workgroup: vec3u,
) {{
    for (var digit = local; digit < DIGITS; digit += WORKGROUP_SIZE) {{
        atomicStore(&histogram[digit], 0u);
    }}
    let length = sorted_length(local);
    let tiles = tiles_of(length);
    let tile = workgroup.x;
    let end = min((tile + 1u) * TILE, length);
    for (var key = tile * TILE + local; key < end; key += WORKGROUP_SIZE) {{
        atomicAdd(&histogram[digit_of(keys[key])], 1u);
    }}
    workgroupBarrier();
    for (var digit = local; digit < DIGITS; digit += WORKGROUP_SIZE) {{
        let keys_of_digit = atomicLoad(&histogram[digit]);
        tile_counts[digit * tiles + tile] = keys_of_digit;
        if keys_of_digit != 0u {{
            atomicAdd(&totals[parameters.totals_start + digit], keys_of_digit);
        }}
    }}
}}
",
            prelude = self.prelude(),
        )
    }

    /// Turns each digit's count in each tile into where the tile's keys of
    /// that digit start: one workgroup per digit, after the keys of every
    /// smaller digit and of the same digit in the tiles before.
    fn scan_wgsl(&self) -> String {
        format!(
            r"{prelude}
@group(0) @binding(2) var<storage, read> totals: array<u32>;
@group(0) @binding(3) var<storage, read_write> tile_counts: array<u32>;

@compute @workgroup_size(WORKGROUP_SIZE)
fn main(
    @builtin(local_invocation_index) local: u32,
    @builtin(workgroup_id) workgroup: vec3u,
    @builtin(subgroup_id) subgroup: u32,
    @builtin(num_subgroups) subgroups: u32,
    @builtin(subgroup_invocation_id) lane: u32,
) {{
    let tiles = tiles_of(sorted_length(local));
    let digit = workgroup.x;
    var smaller = 0u;
    for (var other = local; other < digit; other += WORKGROUP_SIZE) {{
        smaller += totals[parameters.totals_start + other];
    }}
    var start = workgroup_sums(smaller, subgroup, lane, subgroups).total;
    for (var first = 0u; first < tiles; first += WORKGROUP_SIZE) {{
        let tile = first + local;
        var keys_in_tile = 0u;
        if tile < tiles {{
            keys_in_tile = tile_counts[digit * tiles + tile];
        }}
        let sums = workgroup_sums(keys_in_tile, subgroup, lane, subgroups);
        if tile < tiles {{
            tile_counts[digit * tiles + tile] = start + sums.before;
        }}
        start += sums.total;
    }}
}}
",
            prelude = self.prelude(),
        )
    }

    /// Moves `moved` buffers - key words and the values - from as many
    /// sources into as many destinations, each element where its key's
    /// digit sorts it: where its tile's keys of its digit start (`offsets`),
    /// then the keys of its digit before it in its tile - in the subgroups
    /// before its own, then in its subgroup, which ranks them by ballots.
    fn scatter_wgsl(&self, moved: usize, offsets: TileOffsets) -> String {
        let (first_source_binding, totals_binding_wgsl, digit_starts_wgsl) = match offsets {
            TileOffsets::Scanned => (
                4,
                "",
                r"
    for (var digit = local; digit < DIGITS; digit += WORKGROUP_SIZE) {
        digit_starts[digit] = tile_counts[digit * tiles + tile];
    }",
            ),
            TileOffsets::Summed => (
                5,
                "@group(0) @binding(4) var<storage, read> totals: array<u32>;",
                r"
    var smaller = 0u;
    for (var first_digit = 0u; first_digit < DIGITS; first_digit += WORKGROUP_SIZE) {
        let digit = first_digit + local;
        var keys_of_digit = 0u;
        if digit < DIGITS {
            keys_of_digit = totals[parameters.totals_start + digit];
        }
        let sums = workgroup_sums(keys_of_digit, subgroup, lane, num_subgroups);
        if digit < DIGITS {
            var start = smaller + sums.before;
            for (var other = 0u; other < tile; other++) {
                start += tile_counts[digit * tiles + other];
            }
            digit_starts[digit] = start;
        }
        smaller += sums.total;
    }",
            ),
        };
        let mut bindings = String::new();
        let mut moves = String::new();
        for buffer in 0..moved {
            bindings += &format!(
                "@group(0) @binding({}) var<storage, read> source_{buffer}: array<u32>;\n",
                first_source_binding + buffer
            );
            bindings += &format!(
                "@group(0) @binding({}) var<storage, read_write> destination_{buffer}: array<u32>;\n",
                first_source_binding + moved + buffer
            );
            moves += &format!(
                "            destination_{buffer}[destination] = source_{buffer}[index];\n"
            );
        }
        format!(
            r"{prelude}
@group(0) @binding(2) var<storage, read> keys: array<u32>;
/// The tile histogram's counts, which the scan turned into where each
/// tile's keys of each digit start when it ran (`TileOffsets::Scanned`).
@group(0) @binding(3) var<storage, read> tile_counts: array<u32>;
{totals_binding_wgsl}
{bindings}
/// The keys of each digit in each subgroup slot, two digits per word: a
/// tile holds fewer than 2^16 keys. Then, once every subgroup counted its
/// own, the keys of each digit in the slots before.
var<workgroup> subgroup_digit_counts: array<atomic<u32>, SUBGROUP_SLOTS * DIGITS / 2u>;
/// Where the tile's keys of each digit start.
var<workgroup> digit_starts: array<u32, DIGITS>;

/// The lanes of a ballot before `lane`.
fn lanes_below(lane: u32) -> vec4u {{
    var mask = vec4u(0u);
    for (var word = 0u; word < 4u; word++) {{
        let first = word * 32u;
        if lane >= first + 32u {{
            mask[word] = 0xffffffffu;
        }} else if lane > first {{
            mask[word] = (1u << (lane - first)) - 1u;
        }}
    }}
    return mask;
}}

fn lanes_in(mask: vec4u) -> u32 {{
    let counts = countOneBits(mask);
    return counts.x + counts.y + counts.z + counts.w;
}}

/// The first lane of `mask`, 0 when it has none.
fn first_lane(mask: vec4u) -> u32 {{
    for (var word = 0u; word < 4u; word++) {{
        if mask[word] != 0u {{
            return word * 32u + firstTrailingBit(mask[word]);
        }}
    }}
    return 0u;
}}

/// The keys of `digit` in the subgroups of the tile before `subgroup`,
/// once they are counted.
fn keys_before_subgroup(subgroup: u32, digit: u32) -> u32 {{
    let slot = subgroup * DIGITS + digit;
    return (atomicLoad(&subgroup_digit_counts[slot / 2u]) >> ((slot % 2u) * 16u)) & 0xffffu;
}}

@compute @workgroup_size(WORKGROUP_SIZE)
fn main(
    @builtin(local_invocation_index) local: u32,
    @builtin(workgroup_id) workgroup: vec3u,
    @builtin(subgroup_id) subgroup: u32,
    @builtin(subgroup_size) subgroup_size: u32,
    @builtin(num_subgroups) num_subgroups: u32,
    @builtin(subgroup_invocation_id) lane: u32,
) {{
    for (var pair = local; pair < SUBGROUP_SLOTS * DIGITS / 2u; pair += WORKGROUP_SIZE) {{
        atomicStore(&subgroup_digit_counts[pair], 0u);
    }}
    let length = sorted_length(local);
    let tiles = tiles_of(length);
    let tile = workgroup.x;{digit_starts_wgsl}

    // Each subgroup ranks a run of keys of its own, in their order, a round
    // of one key per lane at a time. In each round, the first lane of each
    // set of peers (lanes holding the same digit) adds their number to its
    // subgroup's count of that digit; each peer's rank is that count before
    // the add, shuffled from that lane, plus its peers below.
    let below = lanes_below(lane);
    let first = tile * TILE + subgroup * KEYS_PER_INVOCATION * subgroup_size;
    var digits: array<u32, KEYS_PER_INVOCATION>;
    var ranks: array<u32, KEYS_PER_INVOCATION>;
    for (var round = 0u; round < KEYS_PER_INVOCATION; round++) {{
        let index = first + round * subgroup_size + lane;
        let is_key = index < length;
        var digit = 0u;
        if is_key {{
            digit = digit_of(keys[index]);
        }}
        var peers = subgroupBallot(is_key);
        for (var bit = 0u; bit < DIGIT_BITS; bit++) {{
            let is_set = ((digit >> bit) & 1u) == 1u;
            let lanes_set = subgroupBallot(is_set);
            peers &= select(~lanes_set, lanes_set, is_set);
        }}
        let peers_below = lanes_in(peers & below);
        var before = 0u;
        if is_key && peers_below == 0u {{
            let slot = subgroup * DIGITS + digit;
            let half = (slot % 2u) * 16u;
            before = (atomicAdd(&subgroup_digit_counts[slot / 2u], lanes_in(peers) << half) >> half) & 0xffffu;
        }}
        digits[round] = digit;
        ranks[round] = subgroupShuffle(before, first_lane(peers)) + peers_below;
        // The next round's adds see this one's: subgroup operations order
        // no memory access, and an atomic orders only itself.
        workgroupBarrier();
    }}

    // Each slot's counts replaced by the keys of the slots before, both
    // digits of a word at once: neither half carries into the other.
    for (var pair = local; pair < DIGITS / 2u; pair += WORKGROUP_SIZE) {{
        var before = 0u;
        for (var slot = 0u; slot < SUBGROUP_SLOTS; slot++) {{
            let counts = atomicLoad(&subgroup_digit_counts[slot * DIGITS / 2u + pair]);
            atomicStore(&subgroup_digit_counts[slot * DIGITS / 2u + pair], before);
            before += counts;
        }}
    }}
    workgroupBarrier();

    for (var round = 0u; round < KEYS_PER_INVOCATION; round++) {{
        let index = first + round * subgroup_size + lane;
        if index < length {{
            let digit = digits[round];
            let destination = digit_starts[digit] + keys_before_subgroup(subgroup, digit) + ranks[round];
{moves}        }}
    }}
}}
",
            prelude = self.prelude(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Runtime;
    use crate::graph::{PullKind, in_frame};
    use crate::op_profiler::GpuTiming;
    use utils::SeededRandom;

    /// Deterministic pseudo-random words, below `bound`.
    fn random_words(length: usize, bound: u64, seed: u64) -> Vec<u32> {
        let mut random = SeededRandom::new(seed);
        (0..length)
            .map(|_| (random.next_u64() % bound) as u32)
            .collect()
    }

    /// The key words and values sorted by a stable sort on the CPU.
    fn sorted_on_cpu(keys: &[Vec<u32>], values: &[u32]) -> (Vec<Vec<u32>>, Vec<u32>) {
        let mut order: Vec<usize> = (0..values.len()).collect();
        order.sort_by_key(|&index| keys.iter().map(|word| word[index]).collect::<Vec<_>>());
        (
            keys.iter()
                .map(|word| order.iter().map(|&index| word[index]).collect())
                .collect(),
            order.iter().map(|&index| values[index]).collect(),
        )
    }

    /// Each word of `keys`, of `bits`, returned.
    fn key_words(keys: &[Vec<u32>], bits: KeyBits) -> Vec<KeyWord> {
        keys.iter()
            .enumerate()
            .map(|(index, word)| KeyWord {
                buffer: BufferData::from_cpu(Key::of(&("key", index)), word.clone()),
                bits,
                output_cache_key: Some(Key::of(&("sorted", index))),
            })
            .collect()
    }

    fn values_of(values: &[u32]) -> (BufferData, Key) {
        (
            BufferData::from_cpu(Key::of(&"values"), values.to_vec()),
            Key::of(&"sorted values"),
        )
    }

    fn read(buffer: &BufferData, ctx: &mut FrameContext<'_>) -> Vec<u32> {
        buffer
            .to_cpu(ctx)
            .unwrap()
            .elements::<u32>()
            .unwrap()
            .to_vec()
    }

    /// The key words and values, sorted on the GPU, read back.
    fn sorted_on_gpu(
        runtime: &Runtime,
        keys: Vec<KeyWord>,
        values: &[u32],
    ) -> (Vec<Vec<u32>>, Vec<u32>) {
        let store = CacheStore::default();
        in_frame(runtime, &store, 1, |ctx| {
            let (keys, values) = sorted_by_keys(keys, values_of(values), ctx).unwrap();
            (
                keys.iter().map(|word| read(word, ctx)).collect(),
                read(&values, ctx),
            )
        })
    }

    fn tile(runtime: &Runtime) -> usize {
        WorkgroupLayout::of(runtime.gpu()).unwrap().tile() as usize
    }

    /// Random keys of every bit, and keys of a few values, many of them
    /// equal, whose values keep their order: across lengths filling no
    /// tile, one past a tile, several tiles, and too many tiles for the
    /// scatter to sum their offsets.
    #[test]
    fn keys_are_sorted_as_a_stable_sort_does() {
        let runtime = Runtime::new_headless().unwrap();
        let tile = tile(&runtime);
        let scanned = (MAX_TILES_SUMMED_IN_SCATTER as usize + 2) * tile + 3;
        for length in [0, 1, 1000, tile + 1, 5 * tile + 17, scanned] {
            for bound in [1 << 32, 5] {
                let keys = vec![random_words(length, bound, length as u64)];
                let values: Vec<u32> = (0..length as u32).collect();
                assert_eq!(
                    sorted_on_gpu(&runtime, key_words(&keys, KeyBits::All), &values),
                    sorted_on_cpu(&keys, &values),
                    "{length} keys below {bound}"
                );
            }
        }
    }

    #[test]
    fn a_million_keys_are_sorted() {
        let runtime = Runtime::new_headless().unwrap();
        let keys = vec![random_words(1 << 20, 1 << 32, 7)];
        let values = random_words(1 << 20, 1 << 32, 8);
        // Not `assert_eq!`, which would print two million elements.
        assert!(
            sorted_on_gpu(&runtime, key_words(&keys, KeyBits::All), &values)
                == sorted_on_cpu(&keys, &values)
        );
    }

    /// The first word decides, the second among equal firsts: (cell,
    /// element id).
    #[test]
    fn a_key_of_two_words_sorts_by_the_first_then_the_second() {
        let runtime = Runtime::new_headless().unwrap();
        let length = 3 * tile(&runtime) + 5;
        let keys = vec![
            random_words(length, 40, 1),
            random_words(length, 1 << 32, 2),
        ];
        let values: Vec<u32> = (0..length as u32).collect();
        assert_eq!(
            sorted_on_gpu(&runtime, key_words(&keys, KeyBits::All), &values),
            sorted_on_cpu(&keys, &values)
        );
    }

    /// A word below its capacity sorts in fewer passes to the same order: a
    /// grid's (cell, element id), the cell below the particles' capacity, the
    /// element id - a running birth count - of all its bits.
    #[test]
    fn words_below_their_capacity_are_sorted_as_a_stable_sort_does() {
        let runtime = Runtime::new_headless().unwrap();
        let length = 3 * tile(&runtime) + 5;
        let cells = random_words(length, length as u64, 3);
        let element_ids = random_words(length, 1 << 32, 4);
        let values: Vec<u32> = (0..length as u32).collect();
        let keys = vec![cells, element_ids];
        let mut words = key_words(&keys, KeyBits::All);
        words[0].bits = KeyBits::BelowCapacity;
        assert_eq!(
            sorted_on_gpu(&runtime, words, &values),
            sorted_on_cpu(&keys, &values)
        );
    }

    /// A word of keys below its capacity sorts in a pass per 8 bits of that
    /// capacity's next power of two; one of a single key, in none.
    #[test]
    fn a_word_below_its_capacity_sorts_in_a_pass_per_digit_it_uses() {
        for (capacity, passes) in [(0, 0), (1, 0), (2, 1), (256, 1), (257, 2), (1 << 20, 3)] {
            assert_eq!(
                passes_of(KeyBits::BelowCapacity, capacity),
                passes,
                "a capacity of {capacity}"
            );
        }
        assert_eq!(passes_of(KeyBits::All, 1), 4);
    }

    /// A word only sorted by is not returned: the values and the returned
    /// words come out sorted by both.
    #[test]
    fn a_key_word_not_returned_is_not_output() {
        let runtime = Runtime::new_headless().unwrap();
        let length = 2 * tile(&runtime) + 7;
        let keys = vec![
            random_words(length, 30, 5),
            random_words(length, 1 << 32, 6),
        ];
        let values: Vec<u32> = (0..length as u32).collect();
        let mut words = key_words(&keys, KeyBits::All);
        words[1].output_cache_key = None;
        let (sorted_keys, sorted_values) = sorted_on_gpu(&runtime, words, &values);
        let (expected_keys, expected_values) = sorted_on_cpu(&keys, &values);
        assert_eq!(sorted_keys, expected_keys[..1]);
        assert_eq!(sorted_values, expected_values);
    }

    /// A signed key would sort its negatives after its positives.
    #[test]
    fn a_key_word_not_of_u32s_is_refused() {
        let runtime = Runtime::new_headless().unwrap();
        let store = CacheStore::default();
        in_frame(&runtime, &store, 1, |ctx| {
            let keys = vec![KeyWord {
                buffer: BufferData::from_cpu(Key::of(&"keys"), vec![-1_i32, 2]),
                bits: KeyBits::All,
                output_cache_key: None,
            }];
            assert!(sorted_by_keys(keys, values_of(&[0, 1]), ctx).is_err());
        });
    }

    #[test]
    fn keys_of_every_bit_are_sorted() {
        let runtime = Runtime::new_headless().unwrap();
        let keys = vec![vec![
            u32::MAX,
            0,
            1 << 31,
            u32::MAX,
            0,
            255,
            256,
            u32::MAX - 1,
        ]];
        let values = vec![u32::MAX, 1, 2, 3, 0, 5, 6, 7];
        assert_eq!(
            sorted_on_gpu(&runtime, key_words(&keys, KeyBits::All), &values),
            (
                vec![vec![
                    0,
                    0,
                    255,
                    256,
                    1 << 31,
                    u32::MAX - 1,
                    u32::MAX,
                    u32::MAX
                ]],
                vec![1, 0, 5, 6, 2, 7, u32::MAX, 3],
            )
        );
    }

    /// Only the elements the GPU counts are sorted, and every output is
    /// counted by that count.
    #[test]
    fn a_count_on_the_gpu_sorts_only_the_counted_elements() {
        let runtime = Runtime::new_headless().unwrap();
        let store = CacheStore::default();
        let length = 2 * tile(&runtime) + 3;
        let counted = tile(&runtime) + 9;
        let keys = random_words(length, 1 << 32, 3);
        let values: Vec<u32> = (0..length as u32).collect();
        let (sorted_keys, sorted_values) = in_frame(&runtime, &store, 1, |ctx| {
            let count = CountData::Known(counted as u32).into_writable(ctx).unwrap();
            let values = BufferData::from_cpu(Key::of(&"values"), values.clone())
                .into_writable(Key::of(&"values on the GPU"), U32, ctx)
                .unwrap()
                .counted_by(count)
                .unwrap();
            let (keys, values) = sorted_by_keys(
                key_words(std::slice::from_ref(&keys), KeyBits::All),
                (values, Key::of(&"sorted values")),
                ctx,
            )
            .unwrap();
            (read(&keys[0], ctx), read(&values, ctx))
        });
        let (expected_keys, expected_values) =
            sorted_on_cpu(&[keys[..counted].to_vec()], &values[..counted]);
        assert_eq!(sorted_keys, expected_keys[0]);
        assert_eq!(sorted_values, expected_values);
    }

    /// Not a check: prints how long the GPU takes to sort random keys with
    /// their values, the time of its passes summed - the copy of its input
    /// and the clear of its totals left out. Run it alone:
    /// `cargo test -p runtime --lib sort_timings -- --ignored --nocapture`.
    /// A bench scenario would time it as the app runs it, once the tests app
    /// skips a snapshot on an adapter without subgroups; until then this
    /// drives the op profiler's `GpuTiming` by hand (`Benchmarking.md`).
    #[test]
    #[ignore = "a measurement, not a check"]
    fn sort_timings() {
        const SORTS: u32 = 20;
        let runtime = Runtime::new_headless().unwrap();
        let info = runtime.gpu().adapter.get_info();
        let layout = WorkgroupLayout::of(runtime.gpu()).unwrap();
        println!(
            "{} ({:?}), subgroups of {} to {}: workgroups of {}, tiles of {}",
            info.name,
            info.backend,
            info.subgroup_min_size,
            info.subgroup_max_size,
            layout.size,
            layout.tile()
        );
        for (length, bound) in [1000, 100_000, 1_000_000]
            .into_iter()
            .flat_map(|length| [(length, 1 << 32), (length, 1 << 12)])
        {
            let store = CacheStore::default();
            let took = in_frame(&runtime, &store, 1, |ctx| {
                let on_gpu = |seed: u64, ctx: &mut FrameContext<'_>| {
                    BufferData::from_cpu(Key::of(&seed), random_words(length, bound, seed))
                        .into_writable(Key::of(&(seed, "on the GPU")), U32, ctx)
                        .unwrap()
                };
                let (keys, values) = (on_gpu(1, ctx), on_gpu(2, ctx));
                let sort = |ctx: &mut FrameContext<'_>| {
                    let words = vec![KeyWord {
                        buffer: keys.clone(),
                        bits: KeyBits::All,
                        output_cache_key: Some(Key::of(&"sorted keys")),
                    }];
                    sorted_by_keys(words, (values.clone(), Key::of(&"sorted")), ctx).unwrap();
                };
                // Builds the pipelines.
                sort(ctx);
                let mut timing = GpuTiming::new(ctx.gpu, ctx.store).unwrap().unwrap();
                ctx.frame.start_timing(timing.start());
                for _ in 0..SORTS {
                    sort(ctx);
                }
                let timer = ctx.frame.finish_timing().unwrap();
                ctx.frame.flush().unwrap();
                timing.read_back(timer, 0, PullKind::Step);
                ctx.gpu.wait_until_idle().unwrap();
                let (times, _) = timing.take_finished();
                times[0].total / SORTS
            });
            println!("{length} keys below {bound} sorted in {took:?} on the GPU");
        }
    }
}
