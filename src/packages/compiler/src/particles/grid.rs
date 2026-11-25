//! The spatial hash grid a system builds each step for its neighbour rules, after the births:
//! each particle's cell hashed into a table of a fixed length - so the grid has no bounds - its
//! cell as large as the largest of their radii, a live value. The particles are sorted by their
//! cell, stably - a pool's by their `element_id` too, its slots being in no fixed order - then a
//! pass marks where each cell's particles start and end in the sorted order, which the update
//! kernel traverses (`Entry::traversal`). The order inside a cell is thus the same on every run,
//! and so is every sum over neighbours.

use super::kernels::{BoundInput, InputBinding, rule_input_name};
use super::system::{RuleArguments, rule_argument};
use super::{Dimension, ParticleSystemPlan, RuleInstance, SystemSource, attribute_wgsl_type};
use super::{generated::parameter_stored_as, generated::parameter_wgsl_type};
use crate::data_graph::DataGraph;
use crate::gpu_helpers::{DtnAllInOneComputePass, TextureReads};
use crate::ir::*;
use crate::pin::{IntoOutputPin, OutputPin, TypedAtConstruction};
use runtime::operations::prelude::*;
use slots::{Encoding, IntWidth};
use utils::{OptionExt, Result};

/// The update kernel's bindings of the grid: each particle's cell, its slot, sorted by cell; and
/// for each entry of the table, where its cell's particles start and end in that order.
pub const GRID_CELLS: &str = "grid_cells";
pub const GRID_SLOTS: &str = "grid_slots";
pub const GRID_START: &str = "grid_start";
pub const GRID_END: &str = "grid_end";
/// The functions `grid_functions_wgsl` declares, which a kernel calls by these names.
pub const GRID_CELL_SIZE: &str = "grid_cell_size";
pub const GRID_CELL_OF: &str = "grid_cell_of";
pub const GRID_HASH: &str = "grid_hash";
pub const GRID_CELL_AROUND: &str = "grid_cell_around";
/// The key and mark kernels' binding of how many particles the grid holds.
const GRID_COUNT: &str = "grid_count";
/// The key kernel's binding of each particle's `element_id`, a pool's second key word.
const GRID_ELEMENT_IDS: &str = "grid_element_ids";
const U32: Encoding = Encoding::Integer(IntWidth::U32);

/// How many cells a particle's neighbours are in, its own included: a 3 by 3 square in 2D, a 3 by
/// 3 by 3 cube in 3D.
pub fn cells_around(dimension: Dimension) -> u32 {
    match dimension {
        Dimension::Two => 9,
        Dimension::Three => 27,
    }
}

/// The functions placing a position in the grid: the cell size from the largest radius - never
/// 0 - the cell of a position, a cell's entry in a table of `table_length` (a power of two), and
/// the `around`th cell around a cell, of `cells_around`. The one definition both the kernel
/// building the grid and the update traversing it compose.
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
        r"fn {GRID_CELL_SIZE}(largest_radius: f32) -> f32 {{ return max(largest_radius, 1e-6); }}
fn {GRID_CELL_OF}(position: Vec, cell_size: f32) -> {cell} {{ return {cell}(floor(position / cell_size)); }}
fn {GRID_HASH}(cell: {cell}, table_length: u32) -> u32 {{
    let mixed = bitcast<{unsigned}>(cell) * {primes};
    return ({fold}) & (table_length - 1u);
}}
fn {GRID_CELL_AROUND}(cell: {cell}, around: u32) -> {cell} {{ return cell + {around}; }}
",
        unsigned = cell.replace("i32", "u32"),
    )
}

/// What a grid is built from: the particles' positions, and which particles there are.
pub(super) struct GridParticles {
    /// Each slot's position.
    pub position: OutputPin<TypedAtConstruction>,
    pub alive: Alive,
}

/// Which slots hold a particle.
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

/// A grid built, as the update kernel binds it (`GRID_CELLS`...).
pub(super) struct Grid {
    pub cells: OutputPin<TypedAtConstruction>,
    pub slots: OutputPin<TypedAtConstruction>,
    pub start: OutputPin<TypedAtConstruction>,
    pub end: OutputPin<TypedAtConstruction>,
}

impl Grid {
    /// Wires it into `update`, the pass of an update kernel traversing it.
    pub(super) fn connect(&self, update: &mut DtnAllInOneComputePass) -> Result<()> {
        for (name, pin) in [
            (GRID_CELLS, &self.cells),
            (GRID_SLOTS, &self.slots),
            (GRID_START, &self.start),
            (GRID_END, &self.end),
        ] {
            update.input_pin(name)?.connect(pin.clone())?;
        }
        Ok(())
    }
}

/// The grid of `particles` this step: each one's cell and slot - and in a pool its
/// `element_id` - sorted by them, then each cell's start and end marked in its table.
pub(super) fn build_grid(
    graph: &mut DataGraph,
    source: &SystemSource,
    plan: &ParticleSystemPlan,
    particles: GridParticles,
    rule_arguments: &RuleArguments,
) -> Result<Grid> {
    // Each sized like a buffer apart, so no two are one op, which their writers would share.
    let fresh = |graph: &mut DataGraph,
                 length: BufferLength,
                 like: &OutputPin<TypedAtConstruction>|
     -> Result<OutputPin<TypedAtConstruction>> {
        let mut buffer = DtnUninitializedBuffer::new(U32, like.data_type())?;
        buffer.length = length;
        buffer.like.connect(like.clone())?;
        Ok(graph.add_node(buffer))
    };
    let cells = fresh(graph, BufferLength::Like, &particles.position)?;
    let slots = fresh(graph, BufferLength::Like, &cells)?;
    // A table indexed by the cells' keys, as long as the sort takes them to be: the one length
    // the keys hash into (`key_table_length`).
    let start = fresh(graph, BufferLength::KeyTable, &cells)?;
    let end = fresh(graph, BufferLength::KeyTable, &slots)?;
    let (radii, wgsl) = key_kernel_wgsl(source, plan, &particles.alive)?;
    let keys = {
        let mut keys = DtnAllInOneComputePass::new(&wgsl, TextureReads::NONE)?;
        keys.label = Some("particle grid keys".to_owned());
        for radius in &radii {
            radius.connect(&mut keys, rule_argument(rule_arguments, radius)?)?;
        }
        keys.input_pin(GRID_START)?.connect(start.clone())?;
        keys.input_pin("attribute_position")?
            .connect(particles.position.clone())?;
        let mut written = vec![(GRID_CELLS, cells), (GRID_SLOTS, slots.clone())];
        match &particles.alive {
            Alive::Rows(row_count) => {
                keys.invocation_count_x.connect(*row_count);
                keys.input_pin(GRID_COUNT)?.connect(*row_count)?;
            }
            Alive::List {
                alive,
                alive_count,
                element_id,
            } => {
                keys.invocation_count_x
                    .connect(alive_count.try_typed::<DtyCount>()?);
                keys.input_pin(GRID_COUNT)?.connect(alive_count.clone())?;
                keys.input_pin("alive")?.connect(alive.clone())?;
                keys.input_pin("attribute_element_id")?
                    .connect(element_id.clone())?;
                written.push((GRID_ELEMENT_IDS, fresh(graph, BufferLength::Like, &slots)?));
            }
        }
        for (name, buffer) in written {
            keys.input_pin(name)?.connect(buffer)?;
            keys.buffer_counted_by(name, GRID_COUNT)?;
        }
        graph.add_node(keys)
    };
    let sorted = {
        let mut sort = DtnSortByKeys::new(
            keys.output_pin_named(GRID_CELLS)?.try_typed()?,
            KeyBits::BelowCapacity,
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
    let marked = {
        let mut mark = DtnAllInOneComputePass::new(MARK_WGSL, TextureReads::NONE)?;
        mark.label = Some("particle grid".to_owned());
        let count = match &particles.alive {
            Alive::Rows(row_count) => row_count.into_output_pin(),
            Alive::List { alive_count, .. } => alive_count.clone(),
        };
        mark.invocation_count_x
            .connect(count.try_typed::<DtyCount>()?);
        mark.input_pin(GRID_COUNT)?.connect(count)?;
        mark.input_pin(GRID_CELLS)?.connect(cells.clone())?;
        mark.input_pin(GRID_START)?.connect(start)?;
        mark.input_pin(GRID_END)?.connect(end)?;
        graph.add_node(mark)
    };
    Ok(Grid {
        cells,
        slots: sorted.output_pin_named("values")?,
        start: marked.output_pin_named(GRID_START)?,
        end: marked.output_pin_named(GRID_END)?,
    })
}

/// The kernel giving each particle its cell's key - the hash of its cell, the cell as large as
/// the neighbour rules' largest radius - and its slot, in the grid's order before the sort: a
/// pool's through its alive list, with its `element_id`. What it binds of the rules' radii.
fn key_kernel_wgsl(
    source: &SystemSource,
    plan: &ParticleSystemPlan,
    alive: &Alive,
) -> Result<(Vec<BoundInput>, String)> {
    let rules: Vec<&RuleInstance> = super::system_plan::sorted(&source.rules);
    let mut radii = Vec::new();
    let mut fields = String::new();
    for id in &plan.neighbor_rules {
        let index = (rules.iter().position(|rule| rule.id == *id))
            .with_internal_context(|| format!("no rule {id} in the system"))?;
        let rule = rules[index];
        let radius = (rule.rule.neighbors.as_ref())
            .map(|neighbors| &neighbors.radius)
            .with_internal_context(|| format!("{id} reads no neighbours"))?;
        let input = (rule
            .rule
            .inputs(source.dimension)
            .unwrap_or_default()
            .iter())
        .find(|input| input.contract.id == *radius)
        .with_internal_context(|| format!("{id} has no radius `{radius}`"))?;
        let name = rule_input_name(index, radius);
        fields += &format!("    {name}: {},\n", parameter_wgsl_type(input)?);
        radii.push(BoundInput {
            name,
            rule: id.clone(),
            slot: radius.clone(),
            binding: InputBinding::Uniform {
                stored_as: parameter_stored_as(input)?,
            },
        });
    }
    let largest = (radii.iter()).fold(String::new(), |largest, radius| {
        let reach = format!("max(parameters.{}, 0.0)", radius.name);
        if largest.is_empty() {
            reach
        } else {
            format!("max({largest}, {reach})")
        }
    });
    let position = attribute_wgsl_type(source.dimension.vec_encoding())?;
    let (alive_bindings, slot, element_id) = match alive {
        Alive::Rows(_) => (String::new(), "index", String::new()),
        Alive::List { .. } => (
            "@group(0) @binding(8) var<storage, read> alive: array<u32>;
@group(0) @binding(9) var<storage, read> attribute_element_id: array<u32>;
@group(0) @binding(10) var<storage, read_write> grid_element_ids: array<u32>;
"
            .to_owned(),
            "alive[index]",
            format!("    {GRID_ELEMENT_IDS}[index] = attribute_element_id[slot];\n"),
        ),
    };
    let wgsl = format!(
        r"{aliases}struct Parameters {{
{fields}}}
@group(0) @binding(0) var<uniform> parameters: Parameters;
@group(0) @binding(1) var<storage, read> {GRID_COUNT}: u32;
@group(0) @binding(2) var<storage, read> attribute_position: array<{position}>;
@group(0) @binding(3) var<storage, read> {GRID_START}: array<u32>;
@group(0) @binding(4) var<storage, read_write> {GRID_CELLS}: array<u32>;
@group(0) @binding(5) var<storage, read_write> {GRID_SLOTS}: array<u32>;
{alive_bindings}{functions}
@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3u) {{
    let index = id.x;
    if index >= {GRID_COUNT} {{ return; }}
    let slot = {slot};
    let cell = {GRID_CELL_OF}(attribute_position[slot], {GRID_CELL_SIZE}({largest}));
    {GRID_CELLS}[index] = {GRID_HASH}(cell, arrayLength(&{GRID_START}));
    {GRID_SLOTS}[index] = slot;
{element_id}}}
",
        aliases = source.dimension.aliases_wgsl(),
        functions = grid_functions_wgsl(source.dimension),
    );
    Ok((radii, wgsl))
}

/// Marks where each cell's particles start and end among the particles sorted by cell, in the
/// cell's entry of the table. An entry no particle's cell hashes to keeps whatever it held: the
/// traversal knows it by its start, past the count or at a particle of another cell - so the
/// table is never cleared.
const MARK_WGSL: &str = r"
@group(0) @binding(0) var<storage, read> grid_count: u32;
@group(0) @binding(1) var<storage, read> grid_cells: array<u32>;
@group(0) @binding(2) var<storage, read_write> grid_start: array<u32>;
@group(0) @binding(3) var<storage, read_write> grid_end: array<u32>;

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3u) {
    let index = id.x;
    if index >= grid_count { return; }
    let cell = grid_cells[index];
    if index == 0u || grid_cells[index - 1u] != cell { grid_start[cell] = index; }
    if index + 1u == grid_count || grid_cells[index + 1u] != cell { grid_end[cell] = index + 1u; }
}
";
