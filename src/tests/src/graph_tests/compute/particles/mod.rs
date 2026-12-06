//! A buffer state: 64 particle positions, advanced each step by a compute pass
//! from their value the step before, then drawn as disks. They start on an 8x8
//! grid (the state's seed, itself a compute pass over a zeroed buffer)
//! and each drifts at its own speed, wrapping around the frame: frame 0 shows
//! the grid moved once, frame 1 twice, and frame 10 a grid scattered by eleven
//! steps of different speeds - which only a state carried from step to step
//! draws, since a pass starting from the initial grid each frame would show
//! the frame-0 picture forever.

use crate::Result;
use crate::graph_tests::one_invocation_per_pixel;
use compiler::gpu_helpers::HirAllInOneComputePass;
use compiler::gpu_helpers::TextureReads;
use compiler::hir_graph::*;
use compiler::ir::*;
use compiler::pin::{OutputPin, TypedAtConstruction};
use runtime::operations::prelude::{DtyBuffer, DtyVector2, StateId};
use slots::prelude::*;
use slots::{Encoding, Stored};
use std::num::NonZeroUsize;

const PARTICLE_COUNT: i64 = 64;

pub fn test() -> Result<Box<dyn ErasedHirNode>> {
    let mut graph = HirGraph::new();
    let positions = StateSpec::<DtyBuffer<DtyVector2>>::new(
        StateId(0),
        NonZeroUsize::MIN,
        initial_positions()?,
    );
    let advanced_positions = advance(&mut graph, &positions)?;
    let particles = draw(&mut graph, advanced_positions)?;
    graph.set_output(particles);
    Ok(Box::new(graph))
}

/// The positions of the step before, advanced, and written to `positions`
/// for the next step to read.
fn advance(
    graph: &mut HirGraph,
    positions: &StateSpec<DtyBuffer<DtyVector2>>,
) -> Result<OutputPin<TypedAtConstruction>> {
    let previous_positions = {
        let mut previous_positions = HirStateRead::new(positions);
        previous_positions
            .steps_ago
            .connect(graph.add_node(HirConstant::new(IntegerValue(1))));
        graph.add_node(previous_positions)
    };
    let advanced_positions = {
        let mut pass = HirAllInOneComputePass::new(ADVANCE_WGSL, TextureReads::NONE, &[])?;
        pass.invocation_count_x
            .connect(graph.add_node(HirConstant::new(IntegerValue(PARTICLE_COUNT))));
        pass.input_pin("positions")?.connect(previous_positions)?;
        graph.add_node(pass).output_pin_named("positions")?
    };
    let mut write = HirStateWrite::new(positions);
    write.next.connect(advanced_positions.clone())?;
    graph.add_node(write);
    Ok(advanced_positions)
}

/// The particles at `positions` drawn as disks, one invocation per pixel.
fn draw(
    graph: &mut HirGraph,
    positions: OutputPin<TypedAtConstruction>,
) -> Result<OutputPin<TypedAtConstruction>> {
    let render_size = graph.render_size();
    let mut pass = HirAllInOneComputePass::new(
        DRAW_WGSL,
        TextureReads::NONE,
        &[("image", Encoding::SRGB_STRAIGHT_IN_RANGE)],
    )?;
    pass.output_size()?.connect(render_size);
    one_invocation_per_pixel(graph, &mut pass, render_size);
    pass.input_pin("positions")?.connect(positions)?;
    graph.add_node(pass).output_pin_named("image")
}

/// The state's seed: the particles on an 8x8 grid.
fn initial_positions() -> Result<HirGraph> {
    let mut graph = HirGraph::new();
    let zeroed = {
        let zeroed = HirZeroedBuffer::new(
            Stored::VECTOR2_F32,
            BufferLengthSlot::count(graph.add_node(HirConstant::new(IntegerValue(PARTICLE_COUNT)))),
        )?;
        graph.add_node(zeroed)
    };
    let grid = {
        let mut pass = HirAllInOneComputePass::new(GRID_WGSL, TextureReads::NONE, &[])?;
        pass.invocation_count_x
            .connect(graph.add_node(HirConstant::new(IntegerValue(PARTICLE_COUNT))));
        pass.input_pin("positions")?.connect(zeroed)?;
        graph.add_node(pass)
    };
    graph.set_output(grid.output_pin_named("positions")?);
    Ok(graph)
}

// Positions are fractions of the frame, in multiples of 1/128, which every GPU
// adds exactly, so the disks land on the same texels everywhere.

const GRID_WGSL: &str = r"
@group(0) @binding(0) var<storage, read_write> positions: array<vec2f>;

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3u) {
    if id.x >= arrayLength(&positions) {
        return;
    }
    let cell = vec2f(f32(id.x % 8u), f32(id.x / 8u));
    positions[id.x] = (cell + 0.5) / 8.0;
}
";

const ADVANCE_WGSL: &str = r"
@group(0) @binding(0) var<storage, read_write> positions: array<vec2f>;

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3u) {
    if id.x >= arrayLength(&positions) {
        return;
    }
    let velocity = vec2f(f32(id.x % 5u) + 1.0, f32(id.x % 3u) - 1.0) / 128.0;
    positions[id.x] = fract(positions[id.x] + velocity);
}
";

const DRAW_WGSL: &str = r"
@group(0) @binding(0) var<storage, read> positions: array<vec2f>;
@group(0) @binding(1) var image: texture_storage_2d<rgba8unorm, write>;

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3u) {
    let size = textureDimensions(image);
    if id.x >= size.x || id.y >= size.y {
        return;
    }
    let count = arrayLength(&positions);
    var color = vec4f(0.0, 0.0, 0.0, 1.0);
    for (var index = 0u; index < count; index++) {
        let offset = vec2f(id.xy) + 0.5 - positions[index] * vec2f(size);
        if dot(offset, offset) < 6.25 {
            // Colored by index, so a particle can be followed between frames.
            color = vec4f(1.0, f32(index) / f32(count), 0.5, 1.0);
        }
    }
    textureStore(image, id.xy, color);
}
";
