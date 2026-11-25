use super::{
    DIGIT_BITS, DIGITS, KEYS_PER_INVOCATION, MAX_WORKGROUP_SIZE, SUBGROUPS_PER_WORKGROUP,
    TileOffsets, WORD_SIZE_IN_BYTES,
};
use crate::gpu::wgpu_context::GpuFeatureMissing;
use crate::prelude::*;

/// How a sort's workgroups are made, from the sizes of the adapter's
/// subgroups: each subgroup ranks its keys apart, so a workgroup keeps a
/// count of each digit per subgroup it may hold.
pub(super) struct WorkgroupLayout {
    /// A multiple of every subgroup size, so a workgroup holds whole
    /// subgroups, which cover its tile.
    pub(super) size: u32,
    /// The most subgroups a workgroup holds: of the smallest size.
    pub(super) subgroup_slots: u32,
}

impl WorkgroupLayout {
    /// A user error on an adapter without subgroup operations, or whose
    /// subgroups this sort cannot rank keys with.
    pub(super) fn of(gpu: &GpuDevice) -> Result<Self> {
        let info = gpu.adapter.get_info();
        let fix = "update the GPU driver, or pick another GPU";
        if !gpu.device.features().contains(wgpu::Features::SUBGROUP) {
            let error = user_error!(
                "the GPU {} has no subgroup operations, which sorting on the GPU needs",
                info.name
            )
            .fix(fix)
            .attach(GpuFeatureMissing {
                feature: "subgroup operations".to_owned(),
            });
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
            .fix(fix)
            .attach(GpuFeatureMissing {
                feature: format!("subgroups of a size sorting can rank keys with, not {min} to {max}"),
            }));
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
    pub(super) fn tile(&self) -> u32 {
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
    pub(super) fn tile_histogram_wgsl(&self) -> String {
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
    pub(super) fn scan_wgsl(&self) -> String {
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
    pub(super) fn scatter_wgsl(&self, moved: usize, offsets: TileOffsets) -> String {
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
