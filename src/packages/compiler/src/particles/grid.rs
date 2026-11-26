//! The spatial hash grids a system builds each step for its neighbour rules (`GridPlan`):
//! each particle's cell hashed into a table of a fixed length (`GRID_TABLE_BITS`) - so the grid
//! has no bounds - its cell as large as the farthest any of them reaches, a live value the grid's
//! first passes compute for every other to read (`grid_cell_size`): the largest of their radii,
//! and for rules needing the neighbours they touch, the largest size alive. The particles are
//! sorted by their cell, stably - a pool's by their `element_id` too, its slots being in no fixed
//! order - then a pass marks where each cell's particles start and end in the sorted order, in a
//! table cleared each step, and copies what the traversal reads of a neighbour in that order, so
//! a cell's particles are read from contiguous memory, and as the grid found them while the
//! update writes them in place. A kernel traverses it (`Entry::traversal`). The order inside a
//! cell is the same on every run, and so is every sum over neighbours. The choices measured, and
//! the alternatives rejected: `298-Particle Neighbors.md`.

use super::generated::sides_wgsl;
use super::kernels::{
    ALIVE, BoundInput, Kernel, parameters_wgsl, role_binding, run_time_inputs, uniform_input,
};
use super::shape::shape_declaration_wgsl;
use super::system::{RuleArguments, rule_argument};
use super::system_plan::sorted;
use super::{
    AttributeKey, Derived, Dimension, GridPlan, NeighborReach, RuleInstance, SystemSource,
    attribute_wgsl_type,
};
use crate::data_graph::DataGraph;
use crate::gpu_helpers::{DtnAllInOneComputePass, TextureReads};
use crate::ir::*;
use crate::pin::{IntoOutputPin, OutputPin, OutputPins, TypedAtConstruction};
use runtime::UiNodePath;
use runtime::operations::prelude::*;
use slots::prelude::IntegerValue;
use slots::{ElementRole, Encoding, InputSlot, IntWidth};
use utils::{OptionExt, Result};

// The buffers of a grid, as its passes and the kernels traversing it bind them.

/// The cell size, one element: the bits of an `f32` (`GRID_LARGEST_SIZE`).
pub const GRID_CELL_SIZE: &str = "grid_cell_size";
/// Each particle's cell, sorted.
const GRID_CELLS: &str = "grid_cells";
/// Each particle's slot, sorted by cell.
pub const GRID_SLOTS: &str = "grid_slots";
/// For each entry of the table, where its cell's particles start and end in the sorted order,
/// side by side - both 0 for an entry no particle's cell hashes to.
pub const GRID_RANGES: &str = "grid_ranges";
/// How many particles the grid holds, which its passes bind.
const GRID_COUNT: &str = "grid_count";
/// Each particle's `element_id`, a pool's second key word.
const GRID_ELEMENT_IDS: &str = "grid_element_ids";

/// Each particle's position as the grid sorted it, in its order: the cell a kernel after the
/// cut walks the cells around, whatever the passes before it moved the particle since
/// (`UpdatePart::is_after_the_cut`), so that two particles see each other or neither does.
pub const GRID_SORTED_POSITIONS: &str = "grid_sorted_positions";

/// The largest size alive, one element: the bits of an `f32`, which the pass computing it takes
/// the maximum of atomically, as a `u32` (the order of positive floats) - the cell size itself
/// when it is computed every step.
const GRID_LARGEST_SIZE: &str = "grid_largest_size";

/// What a kernel traversing a grid binds of it, each with the type of its elements.
pub const GRID_BINDINGS: [(&str, &str); 3] = [
    (GRID_CELL_SIZE, "u32"),
    (GRID_SLOTS, "u32"),
    (GRID_RANGES, "u32"),
];

// The functions `grid_functions_wgsl` declares, which a kernel calls by these names.

pub const GRID_CELL_OF: &str = "grid_cell_of";
pub const GRID_HASH: &str = "grid_hash";
pub const GRID_CELL_AROUND: &str = "grid_cell_around";

/// The bits of the table's length, a power of two, which the cells hash into: the sort sorts
/// that many bits of each. Not rounded down to whole radix digits: 16 bits sort in a pass fewer,
/// but a hundred thousand particles' cells then collide enough that the traversal, testing every
/// particle of a colliding cell, measured 25 to 35% slower on the GPU (RTX 2060).
// TODO(Particles) a table sized by the particles' capacity, once its length reaches the kernels
// as a value: 17 bits is the one length for a thousand particles and a million.
const GRID_TABLE_BITS: u32 = 17;
const GRID_TABLE_LENGTH: u32 = 1 << GRID_TABLE_BITS;
const U32: Encoding = Encoding::Integer(IntWidth::U32);

/// How many cells a particle's neighbours are in, its own included: a 3 by 3 square in 2D, a 3 by
/// 3 by 3 cube in 3D.
pub fn cell_count_around(dimension: Dimension) -> u32 {
    match dimension {
        Dimension::Two => 9,
        Dimension::Three => 27,
    }
}

/// The functions placing a position in the grid: the cell of a position, a cell's entry in the
/// table, and the `around`th cell around a cell, of `cell_count_around`. The one definition both
/// the kernel building the grid and those traversing it compose.
pub fn grid_functions_wgsl(dimension: Dimension) -> String {
    let (cell, primes, around) = match dimension {
        Dimension::Two => (
            "vec2<i32>",
            "vec2<u32>(73856093u, 19349663u)",
            "vec2<i32>(i32(around % 3u) - 1, i32(around / 3u) - 1)",
        ),
        Dimension::Three => (
            "vec3<i32>",
            "vec3<u32>(73856093u, 19349663u, 83492791u)",
            "vec3<i32>(i32(around % 3u) - 1, i32(around / 3u % 3u) - 1, i32(around / 9u) - 1)",
        ),
    };
    let fold = match dimension {
        Dimension::Two => "mixed.x ^ mixed.y",
        Dimension::Three => "mixed.x ^ mixed.y ^ mixed.z",
    };
    format!(
        r"fn {GRID_CELL_OF}(position: Vec, cell_size: f32) -> {cell} {{ return {cell}(floor(position / cell_size)); }}
fn {GRID_HASH}(cell: {cell}) -> u32 {{
    let mixed = bitcast<{unsigned}>(cell) * {primes};
    return ({fold}) & {mask}u;
}}
fn {GRID_CELL_AROUND}(cell: {cell}, around: u32) -> {cell} {{ return cell + {around}; }}
",
        unsigned = cell.replace("i32", "u32"),
        mask = (1u32 << GRID_TABLE_BITS) - 1,
    )
}

/// What a grid is built from: what the traversal reads of a neighbour, and which particles
/// there are.
pub(super) struct GridParticles {
    /// Each attribute of `GridPlan::reads`, `position` among them, of its encoding.
    pub neighbor_reads: Vec<(AttributeKey, Encoding, OutputPin<TypedAtConstruction>)>,
    pub alive: Alive,
    pub sizes: Sizes,
}

/// How the particles' sizes change, which decides how often a grid of touching neighbours, as
/// large as the largest of them, computes it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Sizes {
    /// Every particle's is the default: its largest is known when compiling.
    Folded,
    /// Given at birth to a fixed population, which keeps every particle: its largest, computed
    /// once, kept as long as the particles are.
    GivenOnce,
    /// Changed by a step, or a pool's births and deaths: its largest computed every step.
    Changing,
}

impl GridParticles {
    fn position(&self) -> Result<&OutputPin<TypedAtConstruction>> {
        (self.neighbor_reads.iter())
            .find(|(key, _, _)| *key == AttributeKey::Role(ElementRole::Position))
            .map(|(_, _, position)| position)
            .internal_context("a grid over particles of no position")
    }
}

/// Which slots hold a particle.
#[derive(Clone)]
pub(super) enum Alive {
    /// A fixed population's: the first `row_count`, in `element_id` order already.
    Rows(OutputPin<DtyCount>),
    /// A pool's alive list and its count, and each slot's `element_id`, which orders a cell.
    List {
        alive: OutputPin<TypedAtConstruction>,
        alive_count: OutputPin<TypedAtConstruction>,
        element_id: OutputPin<TypedAtConstruction>,
    },
}

impl Alive {
    fn count(&self) -> OutputPin<TypedAtConstruction> {
        match self {
            Alive::Rows(row_count) => row_count.into_output_pin(),
            Alive::List { alive_count, .. } => alive_count.clone(),
        }
    }
}

/// A grid built, as a kernel traversing it binds it (`GRID_BINDINGS`, `Kernel::neighbor_bindings`).
pub(super) struct BuiltGrid {
    cell_size: OutputPin<TypedAtConstruction>,
    slots: OutputPin<TypedAtConstruction>,
    ranges: OutputPin<TypedAtConstruction>,
    /// `GRID_SORTED_POSITIONS`.
    sorted_positions: OutputPin<TypedAtConstruction>,
    /// The copy, in the grid's order, of each attribute the traversal reads of a neighbour: the
    /// one the grid made, or the one the previous pass of the constraints wrote anew
    /// (`Self::set_copy`).
    neighbor_reads: Vec<(AttributeKey, OutputPin<TypedAtConstruction>)>,
}

impl BuiltGrid {
    /// Its copy of `key`, in its order.
    pub(super) fn copy(&self, key: &AttributeKey) -> Result<&OutputPin<TypedAtConstruction>> {
        (self.neighbor_reads.iter())
            .find(|(copied, _)| copied == key)
            .map(|(_, copy)| copy)
            .with_internal_context(|| format!("the grid copies no {key:?}"))
    }

    /// Makes `copy` its copy of `key`, which the previous pass of the constraints wrote anew for
    /// the next.
    pub(super) fn set_copy(
        &mut self,
        key: &AttributeKey,
        copy: OutputPin<TypedAtConstruction>,
    ) -> Result<()> {
        let (_, held) = (self.neighbor_reads.iter_mut())
            .find(|(copied, _)| copied == key)
            .with_internal_context(|| format!("the grid copies no {key:?}"))?;
        *held = copy;
        Ok(())
    }

    /// Wires it into `pass`, which dispatches `kernel`, a kernel traversing it - after the cut
    /// when `after_the_cut`.
    pub(super) fn connect(
        &self,
        pass: &mut DtnAllInOneComputePass,
        kernel: &Kernel,
        after_the_cut: bool,
    ) -> Result<()> {
        let pins = [&self.cell_size, &self.slots, &self.ranges];
        for ((name, _), pin) in GRID_BINDINGS.iter().zip(pins) {
            pass.input_pin(name)?.connect(pin.clone())?;
        }
        if after_the_cut {
            pass.input_pin(GRID_SORTED_POSITIONS)?
                .connect(self.sorted_positions.clone())?;
        }
        for (key, name) in &kernel.neighbor_bindings {
            pass.input_pin(name)?.connect(self.copy(key)?.clone())?;
        }
        Ok(())
    }
}

/// The grid `grid` of `particles` this step, the rules' radius inputs fed by `rule_arguments`:
/// its table cleared and its cell size computed (`grid_start`), each particle's cell and slot -
/// and in a pool its `element_id` - sorted by them, then each cell's start and end marked in its
/// table and what the traversal reads copied in that order.
pub(super) fn build_grid(
    graph: &mut DataGraph,
    source: &SystemSource,
    grid: &GridPlan,
    rule_arguments: &RuleArguments,
    particles: GridParticles,
) -> Result<BuiltGrid> {
    let dimension = source.dimension;
    let position = particles.position()?.clone();
    let largest_size = match (grid.touching, particles.sizes) {
        (false, _) => LargestSize::Unread,
        (true, Sizes::Folded) => LargestSize::Folded,
        (true, Sizes::GivenOnce) => {
            let zero = {
                let mut zero = DtnZeroedBuffer::new(U32)?;
                zero.length.connect({
                    let mut one = DtnCountFromInteger::new("a largest size's length");
                    one.integer
                        .connect(graph.add_node(DtnConstant::new(IntegerValue(1))));
                    graph.add_node(one)
                });
                graph.add_node(zero)
            };
            LargestSize::Kept(largest_size_pass(
                graph,
                source,
                zero.into_output_pin(),
                &particles,
            )?)
        }
        (true, Sizes::Changing) => LargestSize::EachStep,
    };
    let GridStart {
        mut cell_size,
        ranges,
    } = grid_start(
        graph,
        source,
        (&grid.rules, &largest_size),
        rule_arguments,
        position,
    )?;
    if let LargestSize::EachStep = largest_size {
        cell_size = largest_size_pass(graph, source, cell_size, &particles)?;
    }
    let keys = grid_keys(graph, dimension, &cell_size, &particles)?;
    let sorted = {
        let mut sort = DtnSortByKeys::new(
            keys.output_pin_named(GRID_CELLS)?.try_typed()?,
            KeyBits::Low(GRID_TABLE_BITS),
            KeyWordOutput::Returned,
        );
        sort.label = Some("particle grid sort".to_owned());
        // A pool's slots are in no fixed order: its `element_id`s, a running count of its
        // births, order each cell. A fixed population's slots are its rows, in that order.
        if let Alive::List { .. } = particles.alive {
            sort.add_key_word(
                keys.output_pin_named(GRID_ELEMENT_IDS)?.try_typed()?,
                KeyBits::All,
                KeyWordOutput::Omitted,
            );
        }
        sort.values.connect(
            keys.output_pin_named(GRID_SLOTS)?
                .try_typed::<DtyBuffer<DtyInteger>>()?,
        );
        graph.add_node(sort)
    };
    let cells = sorted.output_pin_named("key_0")?;
    let slots = sorted.output_pin_named("values")?;
    let (ranges, neighbor_reads) =
        mark_cells(graph, dimension, (&cells, &slots), ranges, &particles)?;
    let sorted_positions = (neighbor_reads.iter())
        .find(|(key, _)| *key == AttributeKey::Role(ElementRole::Position))
        .map(|(_, copy)| copy.clone())
        .internal_context("a grid over particles of no position")?;
    Ok(BuiltGrid {
        cell_size,
        slots,
        ranges,
        sorted_positions,
        neighbor_reads,
    })
}

/// How a grid's cell size reaches the largest size alive, over which two touching particles may
/// be (`largest_size_pass`).
enum LargestSize {
    /// No rule of the grid reaches the neighbours it touches.
    Unread,
    /// Every particle's size is the default: `grid_start` folds it.
    Folded,
    /// Computed into this buffer while the sizes stay, which `grid_start` reads.
    Kept(OutputPin<TypedAtConstruction>),
    /// Raised to after `grid_start`, every step.
    EachStep,
}

/// What a grid's first pass gives the passes building it: its cell size, and its table cleared.
struct GridStart {
    cell_size: OutputPin<TypedAtConstruction>,
    ranges: OutputPin<TypedAtConstruction>,
}

/// The pass starting a grid for the neighbour rules `rules`: it clears its table and computes
/// its cell size, the largest radius of those reading one, and the largest size as
/// `largest_size` has it, never 0. Every pass of the grid and every kernel traversing it read
/// that cell size.
fn grid_start(
    graph: &mut DataGraph,
    source: &SystemSource,
    (rules, largest_size): (&[UiNodePath], &LargestSize),
    rule_arguments: &RuleArguments,
    like: OutputPin<TypedAtConstruction>,
) -> Result<GridStart> {
    let (radii, wgsl) = grid_start_wgsl(source, rules, largest_size)?;
    let mut pass = DtnAllInOneComputePass::new(&wgsl, TextureReads::NONE)?;
    pass.label = Some("particle grid start".to_owned());
    for radius in &radii {
        radius.connect(&mut pass, rule_argument(rule_arguments, radius)?)?;
    }
    pass.invocation_count_x.connect({
        let mut table_length = DtnCountFromInteger::new("a grid's table length");
        table_length
            .integer
            .connect(graph.add_node(DtnConstant::new(IntegerValue(
                (2 * GRID_TABLE_LENGTH).into(),
            ))));
        graph.add_node(table_length)
    });
    let cell_size = DtnUninitializedBuffer::new(U32, BufferLength::Elements(1), like.clone())?;
    pass.input_pin(GRID_CELL_SIZE)?
        .connect(graph.add_node(cell_size))?;
    let ranges =
        DtnUninitializedBuffer::new(U32, BufferLength::Elements(2 * GRID_TABLE_LENGTH), like)?;
    pass.input_pin(GRID_RANGES)?
        .connect(graph.add_node(ranges))?;
    if let LargestSize::Kept(largest) = largest_size {
        pass.input_pin(GRID_LARGEST_SIZE)?
            .connect(largest.clone())?;
    }
    let pass = graph.add_node(pass);
    Ok(GridStart {
        cell_size: pass.output_pin_named(GRID_CELL_SIZE)?,
        ranges: pass.output_pin_named(GRID_RANGES)?,
    })
}

/// The kernel starting a grid from the radii of the neighbour rules `rules` and the largest size
/// as `largest_size` has it (`grid_start`), and what it binds of those radii.
fn grid_start_wgsl(
    source: &SystemSource,
    rules: &[UiNodePath],
    largest_size: &LargestSize,
) -> Result<(Vec<BoundInput>, String)> {
    let radii = radius_inputs(source, rules)?;
    let mut fields = String::new();
    let mut bound = Vec::new();
    for (index, rule, input) in radii {
        bound.push(uniform_input(index, &rule.id, input, &mut fields)?);
    }
    let mut largest = (bound.iter()).fold("1e-6".to_owned(), |largest, radius| {
        format!("max({largest}, parameters.{})", radius.name)
    });
    let mut prelude = String::new();
    match largest_size {
        LargestSize::Unread | LargestSize::EachStep => {}
        LargestSize::Folded => {
            prelude = extent_wgsl(source);
            let size = Derived::Size.default_wgsl(source.dimension)?;
            largest = format!("max({largest}, extent_of({size}))");
        }
        LargestSize::Kept(_) => {
            prelude = format!(
                "@group(0) @binding(3) var<storage, read> {GRID_LARGEST_SIZE}: array<u32>;\n"
            );
            largest = format!("max({largest}, bitcast<f32>({GRID_LARGEST_SIZE}[0]))");
        }
    }
    let wgsl = format!(
        r"{prelude}{parameters}@group(0) @binding(1) var<storage, read_write> {GRID_CELL_SIZE}: array<u32>;
@group(0) @binding(2) var<storage, read_write> {GRID_RANGES}: array<u32>;

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3u) {{
    let index = id.x;
    if index >= arrayLength(&{GRID_RANGES}) {{ return; }}
    {GRID_RANGES}[index] = 0u;
    if index == 0u {{ {GRID_CELL_SIZE}[0] = bitcast<u32>({largest}); }}
}}
",
        parameters = parameters_wgsl(&fields),
    );
    Ok((bound, wgsl))
}

/// The radius input of each neighbour rule of `rules` reading one, with the rule and its index
/// among the system's rules sorted by id, which names its uniform field.
fn radius_inputs<'a>(
    source: &'a SystemSource,
    rules: &[UiNodePath],
) -> Result<Vec<(usize, &'a RuleInstance<'a>, &'a InputSlot)>> {
    let sorted_rules = sorted(&source.rules);
    let mut radii = Vec::new();
    for id in rules {
        let index = (sorted_rules.iter().position(|rule| rule.id == *id))
            .with_internal_context(|| format!("no rule {id} in the system"))?;
        let rule = sorted_rules[index];
        let reach = (rule.rule.neighbors.as_ref())
            .map(|neighbors| &neighbors.reach)
            .with_internal_context(|| format!("{id} reads no neighbours"))?;
        let NeighborReach::Radius(radius) = reach else {
            continue;
        };
        let input = (run_time_inputs(rule, source.dimension)?.into_iter())
            .find(|input| input.contract.id == *radius)
            .with_internal_context(|| format!("{id} has no run-time radius `{radius}`"))?;
        radii.push((index, rule, input));
    }
    Ok(radii)
}

// TODO(Particles) a grid levelled by size: a cell as large as the largest size alive makes one
// outlier put nearly every particle in every 3 by 3 square, its traversal quadratic in them.
/// The pass raising `largest`, the bits of an `f32` in one element, to the largest size alive
/// among `particles`, as an extent over which two particles' shapes may touch (`extent_wgsl`).
/// Each workgroup takes the largest of its particles', then the largest of its own and
/// `largest`'s, atomically.
fn largest_size_pass(
    graph: &mut DataGraph,
    source: &SystemSource,
    largest: OutputPin<TypedAtConstruction>,
    particles: &GridParticles,
) -> Result<OutputPin<TypedAtConstruction>> {
    let dimension = source.dimension;
    let mut bindings = String::new();
    // After the count and the largest size.
    let mut binding_index = 2u32;
    let mut binding = || {
        binding_index += 1;
        binding_index - 1
    };
    let mut size_part_buffers = Vec::new();
    let [first, second] = Derived::Size.parts().map(|key| -> Result<String> {
        let read = (particles.neighbor_reads.iter()).find(|(read, _, _)| *read == key);
        match read {
            Some((_, encoding, buffer)) => {
                let name = format!("size_part{}", size_part_buffers.len());
                bindings += &format!(
                    "@group(0) @binding({}) var<storage, read> {name}: array<{}>;\n",
                    binding(),
                    attribute_wgsl_type(*encoding)?
                );
                size_part_buffers.push((name.clone(), buffer.clone()));
                Ok(format!("{name}[slot]"))
            }
            // Folded: no particle has another.
            None => key.default_wgsl(dimension),
        }
    });
    let size = Derived::Size.wgsl([first?, second?]);
    let slot = match &particles.alive {
        Alive::Rows(_) => "index".to_owned(),
        Alive::List { .. } => {
            bindings += &format!(
                "@group(0) @binding({}) var<storage, read> {ALIVE}: array<u32>;\n",
                binding()
            );
            format!("{ALIVE}[index]")
        }
    };
    let wgsl = format!(
        r"{extent}@group(0) @binding(0) var<storage, read> {GRID_COUNT}: u32;
@group(0) @binding(1) var<storage, read_write> {GRID_LARGEST_SIZE}: array<atomic<u32>>;
{bindings}
var<workgroup> largest: array<f32, 64>;

@compute @workgroup_size(64)
fn main(
    @builtin(global_invocation_id) id: vec3u,
    @builtin(local_invocation_index) lane: u32,
) {{
    let index = id.x;
    var extent = 0.0;
    if index < {GRID_COUNT} {{
        let slot = {slot};
        extent = extent_of({size});
    }}
    largest[lane] = extent;
    for (var half = 32u; half > 0u; half >>= 1u) {{
        workgroupBarrier();
        if lane < half {{ largest[lane] = max(largest[lane], largest[lane + half]); }}
    }}
    if lane == 0u {{ atomicMax(&{GRID_LARGEST_SIZE}[0], bitcast<u32>(largest[0])); }}
}}
",
        extent = extent_wgsl(source),
    );
    let mut pass = DtnAllInOneComputePass::new(&wgsl, TextureReads::NONE)?;
    pass.label = Some("particle largest size".to_owned());
    let count = particles.alive.count();
    pass.invocation_count_x
        .connect(count.try_typed::<DtyCount>()?);
    pass.input_pin(GRID_COUNT)?.connect(count)?;
    pass.input_pin(GRID_LARGEST_SIZE)?.connect(largest)?;
    for (name, buffer) in size_part_buffers {
        pass.input_pin(&name)?.connect(buffer)?;
    }
    if let Alive::List { alive, .. } = &particles.alive {
        pass.input_pin(ALIVE)?.connect(alive.clone())?;
    }
    graph.add_node(pass).output_pin_named(GRID_LARGEST_SIZE)
}

/// The WGSL of `extent_of(size: Vec) -> f32`, with the declarations it needs: how far apart two
/// particles of the scene's shape, one of `size`, may be while they touch, as a cell size - a
/// Disk's largest side, a Box's diagonal - 0 for a size of no finite extent, which reaches
/// nothing.
// TODO(Particles) a rotated box's diagonal still bounds it, once something writes `rotation`.
fn extent_wgsl(source: &SystemSource) -> String {
    format!(
        r"{aliases}{shape}{sides}fn extent_of(size: Vec) -> f32 {{
    let sides = abs(size);
    let extent = select(largest_side(sides), length(sides), PARTICLE_SHAPE_IS_BOX);
    return select(0.0, extent, extent <= 3.0e38);
}}
",
        aliases = source.dimension.aliases_wgsl(),
        shape = shape_declaration_wgsl(source.shape),
        sides = sides_wgsl(source.dimension),
    )
}

/// The pass giving each particle its cell's key - the hash of its cell - and its slot, in the
/// grid's order before the sort: a pool's through its alive list, with its `element_id`.
fn grid_keys(
    graph: &mut DataGraph,
    dimension: Dimension,
    cell_size: &OutputPin<TypedAtConstruction>,
    particles: &GridParticles,
) -> Result<OutputPins> {
    let position = particles.position()?;
    let mut keys =
        DtnAllInOneComputePass::new(&keys_wgsl(dimension, &particles.alive)?, TextureReads::NONE)?;
    keys.label = Some("particle grid keys".to_owned());
    let count = particles.alive.count();
    keys.invocation_count_x
        .connect(count.try_typed::<DtyCount>()?);
    keys.input_pin(GRID_COUNT)?.connect(count)?;
    keys.input_pin(GRID_CELL_SIZE)?.connect(cell_size.clone())?;
    keys.input_pin(&role_binding(ElementRole::Position))?
        .connect(position.clone())?;
    // Written up to the count, which counts them: no need to clear them.
    let mut written = vec![GRID_CELLS, GRID_SLOTS];
    if let Alive::List {
        alive, element_id, ..
    } = &particles.alive
    {
        keys.input_pin(ALIVE)?.connect(alive.clone())?;
        keys.input_pin(&role_binding(ElementRole::Id))?
            .connect(element_id.clone())?;
        written.push(GRID_ELEMENT_IDS);
    }
    for name in written {
        let buffer = DtnUninitializedBuffer::new(U32, BufferLength::Like, position.clone())?;
        keys.input_pin(name)?.connect(graph.add_node(buffer))?;
        keys.buffer_counted_by(name, GRID_COUNT)?;
    }
    Ok(graph.add_node(keys))
}

/// The WGSL of the pass giving each particle its cell's key and its slot (`grid_keys`).
fn keys_wgsl(dimension: Dimension, alive: &Alive) -> Result<String> {
    let position = attribute_wgsl_type(dimension.vec_encoding())?;
    let position_binding = role_binding(ElementRole::Position);
    let (alive_bindings, slot, element_id) = match alive {
        Alive::Rows(_) => (String::new(), "index".to_owned(), String::new()),
        Alive::List { .. } => {
            let element_id_binding = role_binding(ElementRole::Id);
            (
                format!(
                    "@group(0) @binding(5) var<storage, read> {ALIVE}: array<u32>;
@group(0) @binding(6) var<storage, read> {element_id_binding}: array<u32>;
@group(0) @binding(7) var<storage, read_write> {GRID_ELEMENT_IDS}: array<u32>;
"
                ),
                format!("{ALIVE}[index]"),
                format!("    {GRID_ELEMENT_IDS}[index] = {element_id_binding}[slot];\n"),
            )
        }
    };
    Ok(format!(
        r"{aliases}@group(0) @binding(0) var<storage, read> {GRID_COUNT}: u32;
@group(0) @binding(1) var<storage, read> {GRID_CELL_SIZE}: array<u32>;
@group(0) @binding(2) var<storage, read> {position_binding}: array<{position}>;
@group(0) @binding(3) var<storage, read_write> {GRID_CELLS}: array<u32>;
@group(0) @binding(4) var<storage, read_write> {GRID_SLOTS}: array<u32>;
{alive_bindings}{functions}
@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3u) {{
    let index = id.x;
    if index >= {GRID_COUNT} {{ return; }}
    let slot = {slot};
    {GRID_CELLS}[index] = {GRID_HASH}({GRID_CELL_OF}({position_binding}[slot], bitcast<f32>({GRID_CELL_SIZE}[0])));
    {GRID_SLOTS}[index] = slot;
{element_id}}}
",
        aliases = dimension.aliases_wgsl(),
        functions = grid_functions_wgsl(dimension),
    ))
}

/// The pass marking, in the table `ranges`, where each cell's particles start and end among the
/// particles sorted by cell - their cells and their slots - and copying in that order what the
/// traversal reads of a neighbour.
fn mark_cells(
    graph: &mut DataGraph,
    dimension: Dimension,
    (cells, slots): (
        &OutputPin<TypedAtConstruction>,
        &OutputPin<TypedAtConstruction>,
    ),
    ranges: OutputPin<TypedAtConstruction>,
    particles: &GridParticles,
) -> Result<MarkedCells> {
    let encodings: Vec<Encoding> = (particles.neighbor_reads.iter())
        .map(|(_, encoding, _)| *encoding)
        .collect();
    let mut mark =
        DtnAllInOneComputePass::new(&mark_wgsl(dimension, &encodings)?, TextureReads::NONE)?;
    mark.label = Some("particle grid".to_owned());
    let count = particles.alive.count();
    mark.invocation_count_x
        .connect(count.try_typed::<DtyCount>()?);
    mark.input_pin(GRID_COUNT)?.connect(count)?;
    mark.input_pin(GRID_CELLS)?.connect(cells.clone())?;
    mark.input_pin(GRID_SLOTS)?.connect(slots.clone())?;
    // Written up to the count: no need to clear them.
    for (index, (_, encoding, attribute)) in particles.neighbor_reads.iter().enumerate() {
        mark.input_pin(&neighbor_read(index))?
            .connect(attribute.clone())?;
        let copy = DtnUninitializedBuffer::new(*encoding, BufferLength::Like, attribute.clone())?;
        mark.input_pin(&neighbor_copy(index))?
            .connect(graph.add_node(copy))?;
    }
    mark.input_pin(GRID_RANGES)?.connect(ranges)?;
    let mark = graph.add_node(mark);
    let neighbor_reads = (particles.neighbor_reads.iter().enumerate())
        .map(|(index, (key, _, _))| {
            Ok((key.clone(), mark.output_pin_named(&neighbor_copy(index))?))
        })
        .collect::<Result<_>>()?;
    Ok((mark.output_pin_named(GRID_RANGES)?, neighbor_reads))
}

/// The table of each cell's start and end, and the copies in the grid's order (`BuiltGrid`).
type MarkedCells = (
    OutputPin<TypedAtConstruction>,
    Vec<(AttributeKey, OutputPin<TypedAtConstruction>)>,
);

/// The WGSL of the pass marking each cell's start and end (`mark_cells`), and copying each
/// attribute of `encodings` in the grid's order.
fn mark_wgsl(dimension: Dimension, encodings: &[Encoding]) -> Result<String> {
    let mut copy_bindings = String::new();
    let mut copies = String::new();
    for (index, encoding) in encodings.iter().enumerate() {
        let (read, copy) = (neighbor_read(index), neighbor_copy(index));
        let ty = attribute_wgsl_type(*encoding)?;
        copy_bindings += &format!(
            "@group(0) @binding({}) var<storage, read> {read}: array<{ty}>;
@group(0) @binding({}) var<storage, read_write> {copy}: array<{ty}>;
",
            4 + 2 * index,
            5 + 2 * index,
        );
        copies += &format!("    {copy}[index] = {read}[slot];\n");
    }
    Ok(format!(
        r"{aliases}@group(0) @binding(0) var<storage, read> {GRID_COUNT}: u32;
@group(0) @binding(1) var<storage, read> {GRID_CELLS}: array<u32>;
@group(0) @binding(2) var<storage, read> {GRID_SLOTS}: array<u32>;
@group(0) @binding(3) var<storage, read_write> {GRID_RANGES}: array<u32>;
{copy_bindings}
@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3u) {{
    let index = id.x;
    if index >= {GRID_COUNT} {{ return; }}
    let cell = {GRID_CELLS}[index];
    if index == 0u || {GRID_CELLS}[index - 1u] != cell {{ {GRID_RANGES}[2u * cell] = index; }}
    if index + 1u == {GRID_COUNT} || {GRID_CELLS}[index + 1u] != cell {{ {GRID_RANGES}[2u * cell + 1u] = index + 1u; }}
    let slot = {GRID_SLOTS}[index];
{copies}}}
",
        aliases = dimension.aliases_wgsl(),
    ))
}

/// The mark pass's binding of the `index`th attribute it copies, and of its copy.
fn neighbor_read(index: usize) -> String {
    format!("read{index}")
}

fn neighbor_copy(index: usize) -> String {
    format!("copy{index}")
}
