//! Values sorted by their keys on the GPU: a stable least-significant-digit
//! radix sort of `u32` keys of one or several words, each word sorted in
//! passes of 8 bits, least significant first. A pass counts each digit in
//! each tile of keys (`histogram`), turns the counts into where each tile's
//! keys of each digit go (`scan`), then moves every key and its value there
//! (`scatter`), ranking keys of the same digit within a subgroup by ballots
//! rather than through workgroup memory.

use super::{BufferContent, BufferData, storage_buffer_spec};
use crate::count_data::COUNT_SIZE_IN_BYTES;
use crate::gpu::indirect::Dispatch;
use crate::gpu::storage_pass::{BufferAccess, BufferPipeline};
use crate::prelude::*;
use slots::IntWidth;

/// The bits of a key a pass sorts by. 4 bits, twice the passes, measured
/// slower at every length (RTX 2060: 0.42 ms instead of 0.36 at 100k keys).
const DIGIT_BITS: u32 = 8;
const BINS: u32 = 1 << DIGIT_BITS;
const PASSES_PER_WORD: u32 = u32::BITS / DIGIT_BITS;
// Each pass moves the keys to the other buffers: an even count brings them
// back into the ones they came in.
const _: () = assert!(PASSES_PER_WORD.is_multiple_of(2));
/// The keys each invocation ranks per pass: a tile is a workgroup's
/// invocations times as many. Measured on an RTX 2060 against 2, 8 and 16:
/// as fast as 8 at a million keys, the fastest at 100k, where 16 leaves too
/// few workgroups to fill the GPU.
const KEYS_PER_INVOCATION: u32 = 4;
/// The subgroups a workgroup aims to hold, where the adapter's smallest
/// subgroups allow it.
const SUBGROUPS_PER_WORKGROUP: u32 = 8;
const MAX_WORKGROUP_SIZE: u32 = 256;
const U32: Encoding = Encoding::Integer(IntWidth::U32);

/// `values` sorted by `keys`, stably, and the keys sorted too, as buffers of
/// `output_keys` (each key word's, then the values'): each key a word of
/// each buffer of `keys`, the most significant first - (cell, element id)
/// sorts by cell, then by element id. As many elements are sorted as
/// `values` counts, on the CPU or on the GPU; past that count, the buffers
/// hold what they held. Every buffer holds `u32`s, written in place when
/// the caller holds it alone (`BufferData::into_writable`). A user error on
/// a GPU without subgroup operations.
#[tracing::instrument(skip_all)]
pub fn sorted_by_keys(
    keys: Vec<BufferData>,
    values: BufferData,
    output_keys: &[Key],
    ctx: &mut FrameContext<'_>,
) -> Result<(Vec<BufferData>, BufferData)> {
    let layout = WorkgroupLayout::of(ctx.gpu)?;
    if keys.is_empty() || output_keys.len() != keys.len() + 1 {
        return Err(internal_error!(
            "a sort by {} key words, its outputs keyed by {} keys",
            keys.len(),
            output_keys.len()
        ));
    }
    // The capacity every buffer holds, which a pass binds them all over.
    let capacity = keys
        .iter()
        .map(BufferData::capacity)
        .fold(values.capacity(), usize::min);
    let count = match values.count()? {
        CountData::Known(count) if count as usize > capacity => {
            return Err(internal_error!(
                "{count} values sorted by keys of {capacity} elements"
            ));
        }
        CountData::Known(count) => CountData::Known(count),
        CountData::OnGpu(count) => CountData::OnGpu(count.counting(capacity)),
    };
    let mut buffers = keys
        .into_iter()
        .chain([values])
        .zip(output_keys)
        .map(|(buffer, &key)| buffer.into_writable(key, U32, ctx))
        .collect::<Result<Vec<_>>>()?;
    let tiles = (capacity as u64).div_ceil(u64::from(layout.tile()));
    // One workgroup per tile; none for no key.
    if capacity > 0
        && let Some(dispatch) = Dispatch::new(
            [&count, &CountData::Known(1), &CountData::Known(1)],
            [layout.tile(), 1, 1],
            ctx,
        )?
    {
        let size_in_bytes = capacity as u64 * u64::from(u32::BITS / 8);
        let count = count.to_gpu_buffer(ctx)?;
        let mut sources = buffers
            .iter()
            .map(|buffer| match &buffer.content {
                BufferContent::Gpu { buffer, .. } => Ok(buffer.clone()),
                BufferContent::Cpu(_) | BufferContent::Text(_) => Err(internal_error!(
                    "a buffer to sort is not on the GPU once writable"
                )),
            })
            .collect::<Result<Vec<_>>>()?;
        let mut destinations = sources
            .iter()
            .map(|_| {
                ctx.store
                    .acquire_buffer(ctx.gpu, &storage_buffer_spec(size_in_bytes))
            })
            .collect::<Result<Vec<_>>>()?;
        let tile_counts_size = u64::from(BINS) * tiles * 4;
        let scratch = Scratch {
            count,
            tile_counts: ctx
                .store
                .acquire_buffer(ctx.gpu, &storage_buffer_spec(tile_counts_size))?,
            totals: ctx
                .store
                .acquire_buffer(ctx.gpu, &storage_buffer_spec(u64::from(BINS) * 4))?,
            size_in_bytes,
            tile_counts_size,
        };
        // TODO(Particles) a sort costs about 0.2 ms however few its keys (RTX
        // 2060: 12 passes per key word, about 15 us each): skip the passes
        // over bits no key sets - a key word declaring its significant bits,
        // as a grid's cells use only its table's - or count every pass's
        // digits in one histogram up front.
        let words = sources.len() - 1;
        for word in (0..words).rev() {
            for pass in 0..PASSES_PER_WORD {
                let digit = Digit {
                    word,
                    shift: pass * DIGIT_BITS,
                };
                run_pass(
                    &layout,
                    digit,
                    &dispatch,
                    &scratch,
                    &sources,
                    &destinations,
                    ctx,
                )?;
                std::mem::swap(&mut sources, &mut destinations);
            }
        }
    }
    let values = buffers.pop().internal_context("a sort with no values")?;
    Ok((buffers, values))
}

/// Which bits of which key word a pass sorts by.
#[derive(Clone, Copy)]
struct Digit {
    /// Its index among the key words, the most significant first.
    word: usize,
    shift: u32,
}

/// What a sort's passes share, besides the keys and values.
struct Scratch {
    count: PooledBuffer,
    /// How many keys of each digit each tile holds, then where they go:
    /// digit by digit, tile by tile.
    tile_counts: PooledBuffer,
    /// How many keys of each digit there are.
    totals: PooledBuffer,
    /// What each buffer sorted is bound over.
    size_in_bytes: u64,
    tile_counts_size: u64,
}

/// One pass: the keys and values of `sources` moved into `destinations`,
/// sorted by `digit`, stably.
fn run_pass(
    layout: &WorkgroupLayout,
    digit: Digit,
    dispatch: &Dispatch,
    scratch: &Scratch,
    sources: &[PooledBuffer],
    destinations: &[PooledBuffer],
    ctx: &mut FrameContext<'_>,
) -> Result<()> {
    let count = (&scratch.count, COUNT_SIZE_IN_BYTES);
    let tile_counts = (&scratch.tile_counts, scratch.tile_counts_size);
    let totals = (&scratch.totals, u64::from(BINS) * 4);
    let keys = (
        sources
            .get(digit.word)
            .internal_context("a pass sorts by a key word the sort does not have")?,
        scratch.size_in_bytes,
    );
    ctx.frame.encoder().clear_buffer(&scratch.totals, 0, None);
    let histogram = kernel(
        ctx,
        "sort histogram",
        layout.histogram_wgsl(digit.shift),
        &[READ, READ, WRITE, WRITE],
    )?;
    run(
        &histogram,
        &[count, keys, tile_counts, totals],
        dispatch,
        ctx,
    )?;
    // One workgroup per digit.
    let scan = kernel(
        ctx,
        "sort scan",
        layout.scan_wgsl(),
        &[READ, READ, READ, WRITE],
    )?;
    run(
        &scan,
        &[count, keys, totals, tile_counts],
        &Dispatch::Direct([BINS, 1, 1]),
        ctx,
    )?;
    let buffers: Vec<(&PooledBuffer, u64)> = [count, tile_counts]
        .into_iter()
        .chain(
            sources
                .iter()
                .chain(destinations)
                .map(|buffer| (buffer, scratch.size_in_bytes)),
        )
        .collect();
    let access: Vec<BufferAccess> = [READ, READ]
        .into_iter()
        .chain(sources.iter().map(|_| READ))
        .chain(destinations.iter().map(|_| WRITE))
        .collect();
    let scatter = kernel(
        ctx,
        "sort scatter",
        layout.scatter_wgsl(digit, sources.len()),
        &access,
    )?;
    run(&scatter, &buffers, dispatch, ctx)
}

const READ: BufferAccess = BufferAccess::ReadOnly;
const WRITE: BufferAccess = BufferAccess::ReadWrite;

/// The pipeline running `wgsl`, built once per shader.
fn kernel(
    ctx: &FrameContext<'_>,
    label: &'static str,
    wgsl: String,
    access: &[BufferAccess],
) -> Result<Arc<BufferPipeline>> {
    ctx.store.memo(Key::of(&(label, &wgsl)), || {
        BufferPipeline::new(ctx.gpu, label, wgsl, access)
    })
}

/// Records `dispatch` of `pipeline` in a compute pass of its own, each
/// buffer of `buffers` bound over its first bytes, as many as it says.
fn run(
    pipeline: &BufferPipeline,
    buffers: &[(&PooledBuffer, u64)],
    dispatch: &Dispatch,
    ctx: &mut FrameContext<'_>,
) -> Result<()> {
    let bindings: Vec<wgpu::BufferBinding<'_>> = buffers
        .iter()
        .map(|(buffer, size_in_bytes)| wgpu::BufferBinding {
            buffer,
            offset: 0,
            size: wgpu::BufferSize::new(*size_in_bytes),
        })
        .collect();
    let bind_group = ctx.gpu.catch_errors("bind a sort pass", || {
        pipeline.bind_group(&ctx.gpu.device, &bindings)
    })?;
    let mut pass = ctx.frame.begin_compute_pass(Some("sort"));
    pipeline.record(&mut pass, &bind_group, &[], dispatch);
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
            return Err(user_error!(
                "the GPU {} has no subgroup operations, which sorting on the GPU needs",
                info.name
            )
            .fix(fix));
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
        // The scatter's counts, two per word, and the start of each digit.
        let shared_bytes = (layout.subgroup_slots * BINS / 2 + BINS + 1) * 4;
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

    /// The keys a workgroup sorts per pass. Under 2^16, which a count packed
    /// in half a word holds.
    fn tile(&self) -> u32 {
        self.size * KEYS_PER_INVOCATION
    }

    /// What every kernel starts with: its constants, the count of keys
    /// sorted, and `sorted_length`.
    fn prelude(&self) -> String {
        format!(
            r"
const WORKGROUP_SIZE: u32 = {size}u;
const KEYS_PER_INVOCATION: u32 = {KEYS_PER_INVOCATION}u;
const TILE: u32 = {tile}u;
const DIGIT_BITS: u32 = {DIGIT_BITS}u;
const BINS: u32 = {BINS}u;
const SUBGROUP_SLOTS: u32 = {subgroup_slots}u;

@group(0) @binding(0) var<storage, read> count: u32;

var<workgroup> shared_length: u32;

/// How many keys are sorted: the count, at most `capacity`, uniform across
/// the workgroup.
fn sorted_length(local: u32, capacity: u32) -> u32 {{
    if local == 0u {{
        shared_length = min(count, capacity);
    }}
    return workgroupUniformLoad(&shared_length);
}}

fn tiles_of(length: u32) -> u32 {{
    return (length + TILE - 1u) / TILE;
}}
",
            size = self.size,
            tile = self.tile(),
            subgroup_slots = self.subgroup_slots,
        )
    }

    /// Counts the keys of each digit in each tile, into `tile_counts`, and
    /// in all, into `totals`.
    fn histogram_wgsl(&self, shift: u32) -> String {
        format!(
            r"{prelude}
const SHIFT: u32 = {shift}u;

@group(0) @binding(1) var<storage, read> keys: array<u32>;
@group(0) @binding(2) var<storage, read_write> tile_counts: array<u32>;
@group(0) @binding(3) var<storage, read_write> totals: array<atomic<u32>>;

var<workgroup> histogram: array<atomic<u32>, BINS>;

@compute @workgroup_size(WORKGROUP_SIZE)
fn main(
    @builtin(local_invocation_index) local: u32,
    @builtin(workgroup_id) workgroup: vec3u,
) {{
    for (var bin = local; bin < BINS; bin += WORKGROUP_SIZE) {{
        atomicStore(&histogram[bin], 0u);
    }}
    let length = sorted_length(local, arrayLength(&keys));
    let tiles = tiles_of(length);
    let tile = workgroup.x;
    let end = min((tile + 1u) * TILE, length);
    for (var key = tile * TILE + local; key < end; key += WORKGROUP_SIZE) {{
        atomicAdd(&histogram[(keys[key] >> SHIFT) & (BINS - 1u)], 1u);
    }}
    workgroupBarrier();
    for (var bin = local; bin < BINS; bin += WORKGROUP_SIZE) {{
        let keys_in_bin = atomicLoad(&histogram[bin]);
        tile_counts[bin * tiles + tile] = keys_in_bin;
        if keys_in_bin != 0u {{
            atomicAdd(&totals[bin], keys_in_bin);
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
@group(0) @binding(1) var<storage, read> keys: array<u32>;
@group(0) @binding(2) var<storage, read> totals: array<u32>;
@group(0) @binding(3) var<storage, read_write> tile_counts: array<u32>;

var<workgroup> subgroup_sums: array<u32, SUBGROUP_SLOTS>;

/// The sum of `value` over the invocations before this one in the
/// workgroup, and over all of them.
fn workgroup_sums(value: u32, subgroup: u32, lane: u32, subgroups: u32) -> vec2u {{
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
    return vec2u(before, total);
}}

@compute @workgroup_size(WORKGROUP_SIZE)
fn main(
    @builtin(local_invocation_index) local: u32,
    @builtin(workgroup_id) workgroup: vec3u,
    @builtin(subgroup_id) subgroup: u32,
    @builtin(num_subgroups) subgroups: u32,
    @builtin(subgroup_invocation_id) lane: u32,
) {{
    let length = sorted_length(local, arrayLength(&keys));
    let tiles = tiles_of(length);
    let bin = workgroup.x;
    var smaller = 0u;
    for (var other = local; other < bin; other += WORKGROUP_SIZE) {{
        smaller += totals[other];
    }}
    var start = workgroup_sums(smaller, subgroup, lane, subgroups).y;
    for (var first = 0u; first < tiles; first += WORKGROUP_SIZE) {{
        let tile = first + local;
        var keys_in_tile = 0u;
        if tile < tiles {{
            keys_in_tile = tile_counts[bin * tiles + tile];
        }}
        let sums = workgroup_sums(keys_in_tile, subgroup, lane, subgroups);
        if tile < tiles {{
            tile_counts[bin * tiles + tile] = start + sums.x;
        }}
        start += sums.y;
    }}
}}
",
            prelude = self.prelude(),
        )
    }

    /// Moves every key word and the value of each key, from `buffers`
    /// sources into as many destinations, where `digit` sorts it: its
    /// digit's start in its tile's (from `tile_offsets`), then the keys of
    /// its digit before it in its tile - in the subgroups before its own,
    /// then in its subgroup, which ranks them by ballots.
    fn scatter_wgsl(&self, digit: Digit, buffers: usize) -> String {
        let mut bindings = String::new();
        let mut moves = String::new();
        for buffer in 0..buffers {
            bindings += &format!(
                "@group(0) @binding({}) var<storage, read> source_{buffer}: array<u32>;\n",
                2 + buffer
            );
            bindings += &format!(
                "@group(0) @binding({}) var<storage, read_write> destination_{buffer}: array<u32>;\n",
                2 + buffers + buffer
            );
            moves += &format!(
                "            destination_{buffer}[destination] = source_{buffer}[index];\n"
            );
        }
        format!(
            r"{prelude}
const SHIFT: u32 = {shift}u;

@group(0) @binding(1) var<storage, read> tile_offsets: array<u32>;
{bindings}
/// The keys of each digit in each subgroup slot, two digits per word: a
/// tile holds fewer than 2^16 keys.
var<workgroup> subgroup_bins: array<atomic<u32>, SUBGROUP_SLOTS * BINS / 2u>;
/// Where the tile's keys of each digit start.
var<workgroup> bin_starts: array<u32, BINS>;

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
    let slot = subgroup * BINS + digit;
    return (atomicLoad(&subgroup_bins[slot / 2u]) >> ((slot % 2u) * 16u)) & 0xffffu;
}}

@compute @workgroup_size(WORKGROUP_SIZE)
fn main(
    @builtin(local_invocation_index) local: u32,
    @builtin(workgroup_id) workgroup: vec3u,
    @builtin(subgroup_id) subgroup: u32,
    @builtin(subgroup_size) subgroup_size: u32,
    @builtin(subgroup_invocation_id) lane: u32,
) {{
    for (var pair = local; pair < SUBGROUP_SLOTS * BINS / 2u; pair += WORKGROUP_SIZE) {{
        atomicStore(&subgroup_bins[pair], 0u);
    }}
    let length = sorted_length(local, arrayLength(&source_0));
    let tiles = tiles_of(length);
    let tile = workgroup.x;
    for (var bin = local; bin < BINS; bin += WORKGROUP_SIZE) {{
        bin_starts[bin] = tile_offsets[bin * tiles + tile];
    }}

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
            digit = (source_{word}[index] >> SHIFT) & (BINS - 1u);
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
            let slot = subgroup * BINS + digit;
            let half = (slot % 2u) * 16u;
            before = (atomicAdd(&subgroup_bins[slot / 2u], lanes_in(peers) << half) >> half) & 0xffffu;
        }}
        digits[round] = digit;
        ranks[round] = subgroupShuffle(before, first_lane(peers)) + peers_below;
        // The next round's adds see this one's: subgroup operations order
        // no memory access, and an atomic orders only itself.
        workgroupBarrier();
    }}

    // Each slot's counts replaced by the keys of the slots before, both
    // digits of a word at once: neither half carries into the other.
    for (var pair = local; pair < BINS / 2u; pair += WORKGROUP_SIZE) {{
        var before = 0u;
        for (var slot = 0u; slot < SUBGROUP_SLOTS; slot++) {{
            let counts = atomicLoad(&subgroup_bins[slot * BINS / 2u + pair]);
            atomicStore(&subgroup_bins[slot * BINS / 2u + pair], before);
            before += counts;
        }}
    }}
    workgroupBarrier();

    for (var round = 0u; round < KEYS_PER_INVOCATION; round++) {{
        let index = first + round * subgroup_size + lane;
        if index < length {{
            let digit = digits[round];
            let destination = bin_starts[digit] + keys_before_subgroup(subgroup, digit) + ranks[round];
{moves}        }}
    }}
}}
",
            prelude = self.prelude(),
            shift = digit.shift,
            word = digit.word,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Runtime;
    use crate::graph::{PullKind, in_frame};
    use crate::op_profiler::GpuTiming;

    /// Deterministic pseudo-random words, below `bound` (splitmix64).
    fn random_words(len: usize, bound: u64, seed: u64) -> Vec<u32> {
        let mut state = seed;
        (0..len)
            .map(|_| {
                state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
                let mut mixed = state;
                mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
                mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
                ((mixed ^ (mixed >> 31)) % bound) as u32
            })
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

    fn output_keys(words: usize) -> Vec<Key> {
        (0..=words)
            .map(|index| Key::of(&("sorted", index)))
            .collect()
    }

    /// The key words and values, sorted on the GPU, read back.
    fn sorted_on_gpu(
        runtime: &Runtime,
        keys: &[Vec<u32>],
        values: &[u32],
    ) -> (Vec<Vec<u32>>, Vec<u32>) {
        let store = CacheStore::default();
        in_frame(runtime, &store, 1, |ctx| {
            let key_buffers = keys
                .iter()
                .enumerate()
                .map(|(index, word)| BufferData::from_cpu(Key::of(&("key", index)), word.clone()))
                .collect();
            let values = BufferData::from_cpu(Key::of(&"values"), values.to_vec());
            let (keys, values) =
                sorted_by_keys(key_buffers, values, &output_keys(keys.len()), ctx).unwrap();
            let read = |buffer: &BufferData, ctx: &mut FrameContext<'_>| {
                buffer
                    .to_cpu(ctx)
                    .unwrap()
                    .elements::<u32>()
                    .unwrap()
                    .to_vec()
            };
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
    /// tile, one past a tile, and several tiles.
    #[test]
    fn keys_are_sorted_as_a_stable_sort_does() {
        let runtime = Runtime::new_headless().unwrap();
        let tile = tile(&runtime);
        for len in [0, 1, 1000, tile + 1, 5 * tile + 17] {
            for bound in [1 << 32, 5] {
                let keys = vec![random_words(len, bound, len as u64)];
                let values: Vec<u32> = (0..len as u32).collect();
                assert_eq!(
                    sorted_on_gpu(&runtime, &keys, &values),
                    sorted_on_cpu(&keys, &values),
                    "{len} keys below {bound}"
                );
            }
        }
    }

    #[test]
    fn a_million_keys_are_sorted() {
        let runtime = Runtime::new_headless().unwrap();
        let keys = vec![random_words(1 << 20, 1 << 32, 7)];
        let values = random_words(1 << 20, 1 << 32, 8);
        assert!(sorted_on_gpu(&runtime, &keys, &values) == sorted_on_cpu(&keys, &values));
    }

    /// The first word decides, the second among equal firsts: (cell,
    /// element id).
    #[test]
    fn a_key_of_two_words_sorts_by_the_first_then_the_second() {
        let runtime = Runtime::new_headless().unwrap();
        let len = 3 * tile(&runtime) + 5;
        let keys = vec![random_words(len, 40, 1), random_words(len, 1 << 32, 2)];
        let values: Vec<u32> = (0..len as u32).collect();
        assert_eq!(
            sorted_on_gpu(&runtime, &keys, &values),
            sorted_on_cpu(&keys, &values)
        );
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
            sorted_on_gpu(&runtime, &keys, &values),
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

    /// Only the elements the GPU counts are sorted; the ones past the count
    /// stay as they were.
    #[test]
    fn a_count_on_the_gpu_sorts_only_the_counted_elements() {
        let runtime = Runtime::new_headless().unwrap();
        let store = CacheStore::default();
        let len = 2 * tile(&runtime) + 3;
        let counted = tile(&runtime) + 9;
        let keys = random_words(len, 1 << 32, 3);
        let values: Vec<u32> = (0..len as u32).collect();
        let (sorted_keys, sorted_values) = in_frame(&runtime, &store, 1, |ctx| {
            let count = CountData::Known(counted as u32).into_writable(ctx).unwrap();
            let keys = BufferData::from_cpu(Key::of(&"keys"), keys.clone());
            let values = BufferData::from_cpu(Key::of(&"values"), values.clone())
                .into_writable(Key::of(&"values on the GPU"), U32, ctx)
                .unwrap()
                .counted_by(count)
                .unwrap();
            let (keys, values) = sorted_by_keys(vec![keys], values, &output_keys(1), ctx).unwrap();
            let read = |buffer: BufferData, ctx: &mut FrameContext<'_>| {
                let buffer = buffer.uncounted().to_cpu(ctx).unwrap();
                buffer.elements::<u32>().unwrap().to_vec()
            };
            let [keys] = <[BufferData; 1]>::try_from(keys).unwrap();
            (read(keys, ctx), read(values, ctx))
        });
        let (expected_keys, expected_values) =
            sorted_on_cpu(&[keys[..counted].to_vec()], &values[..counted]);
        assert_eq!(sorted_keys[..counted], expected_keys[0]);
        assert_eq!(sorted_values[..counted], expected_values);
        assert_eq!(sorted_keys[counted..], keys[counted..]);
        assert_eq!(sorted_values[counted..], values[counted..]);
    }

    /// Not a check: prints how long the GPU takes to sort random keys with
    /// their values, the time of its passes summed - the copy of its input
    /// and the clears of its counts left out. Run it alone:
    /// `cargo test -p runtime --lib sort_timings -- --ignored --nocapture`.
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
        for (len, bound) in [1000, 100_000, 1_000_000]
            .into_iter()
            .flat_map(|len| [(len, 1 << 32), (len, 1 << 12)])
        {
            let store = CacheStore::default();
            let took = in_frame(&runtime, &store, 1, |ctx| {
                let on_gpu = |seed: u64, ctx: &mut FrameContext<'_>| {
                    BufferData::from_cpu(Key::of(&seed), random_words(len, bound, seed))
                        .into_writable(Key::of(&(seed, "on the GPU")), U32, ctx)
                        .unwrap()
                };
                let (keys, values) = (on_gpu(1, ctx), on_gpu(2, ctx));
                let sort = |ctx: &mut FrameContext<'_>| {
                    sorted_by_keys(vec![keys.clone()], values.clone(), &output_keys(1), ctx)
                        .unwrap();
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
            println!("{len} keys below {bound} sorted in {took:?} on the GPU");
        }
    }
}
