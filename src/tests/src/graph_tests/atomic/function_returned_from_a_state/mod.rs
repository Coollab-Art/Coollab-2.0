//! A scene returning a function of what it holds in a state - a disk of its image from two frames
//! ago, whose colour steps with the frame index - which its caller composes into its own shader,
//! swapping red and green: the state's texture is sampled where the caller reads the function,
//! never baked at the call's boundary. Frames 0 and 1 show the state's seed, magenta, turned
//! cyan; from frame 2, the disk is frame `F - 2`'s colour, its red and green swapped, on
//! transparent.

use crate::Result;
use compiler::hir_graph::*;
use compiler::image::flat_color_initial;
use compiler::ir::*;
use compiler::{Callee, CodeEnvironment, SharedModuleResolver};
use runtime::operations::prelude::{DtyColorImage, StateId};
use compiler::GlslUniformBlock;
use compiler::gpu_helpers::{HirFullscreenPass, HirInitialColorAttachment, TextureReads};
use slots::prelude::*;
use slots::{
    ClockRole, InheritedRole, Role, Stored, AlphaEncoding, Encoding, Form, InputKind, InputSlot, Interface, LeafType,
    OutputSlot, OutputSlotContract, SlotId,
};
use std::num::NonZeroUsize;

pub fn test() -> Result<Box<dyn ErasedHirNode>> {
    let (stateful, interface) = stateful_scene()?;
    let mut graph = HirGraph::new();
    let call = HirCall::new(
        "stateful",
        &interface,
        &slots::BoundTypes::default(),
        Callee::compiling("a scene returning a function of its state", stateful),
        UpdateRate::EveryFrame,
    )?;
    let returned = graph.add_node(call).output_pin_named("main")?;
    let swapped = {
        let mut swapped = HirValueFunction::new(
            "fn main(position: vec2f) -> vec4f { return delayed(position).grba; }",
            "main",
            colours(),
            vec![(SlotId::new("delayed")?, colours(), InputKind::Ordinary)],
            CodeEnvironment::new(SharedModuleResolver::none(), None),
        )?;
        swapped.input_pin("delayed")?.connect(returned)?;
        graph.add_node(swapped)
    };
    graph.set_output(swapped);
    Ok(Box::new(graph))
}

/// The scene: an image whose colour steps with the frame index written into a state, and the
/// function of a position it returns, a disk of that image two frames ago.
fn stateful_scene() -> Result<(HirGraph, Interface)> {
    let mut scene = HirGraph::new();
    let image = {
        let attachment = {
            let mut attachment = HirInitialColorAttachment::new(Stored::SRGB_U8_STRAIGHT);
            attachment.size.connect(scene.render_size());
            attachment
                .clear_color
                .connect(scene.add_node(HirConstant::new(ColorValue::TRANSPARENT)));
            scene.add_node(attachment)
        };
        let mut pass =
            HirFullscreenPass::new(STEPPING_WGSL, Stored::SRGB_U8_STRAIGHT, TextureReads::NONE)?;
        let frame_index = InheritedRole::Clock(ClockRole::FrameIndex);
        let mut uniforms = GlslUniformBlock::new();
        uniforms.add_field(
            Encoding::Integer,
            "frame_index",
            scene.role_parameter(&frame_index),
            Some(Role::Inherited(frame_index)),
        )?;
        pass.connect_uniform_block(uniforms)?;
        pass.color_attachment.connect(attachment);
        scene.add_node(pass)
    };
    let state = StateSpec::<DtyColorImage>::new(
        StateId(0),
        NonZeroUsize::new(STEPS_AGO as usize).unwrap(),
        flat_color_initial(ColorValue::new(1., 0., 1., 1.)),
    );
    {
        let mut write = HirStateWrite::new(&state);
        write.next.connect(image)?;
        scene.add_node(write);
    }
    let delayed = {
        let mut delayed = HirStateRead::new(&state);
        delayed
            .steps_ago
            .connect(scene.add_node(HirConstant::new(IntegerValue(STEPS_AGO.into()))));
        scene.add_node(delayed)
    };
    let disk = {
        let mut disk = HirValueFunction::new(
            "fn main(position: vec2f) -> vec4f { return select(vec4f(0.0), image(position), length(position) < 0.5); }",
            "main",
            colours(),
            vec![(SlotId::new("image")?, colours(), InputKind::Ordinary)],
            CodeEnvironment::new(SharedModuleResolver::none(), None),
        )?;
        disk.input_pin("image")?.connect(delayed)?;
        scene.add_node(disk)
    };
    scene.add_output("main", disk);
    let returned =
        OutputSlotContract::computed_by_code(SlotId::new("main")?, LeafType::COLOR_IMAGE, colours().encoding);
    let interface = Interface {
        inputs: (scene.role_parameters().into_iter())
            .map(|role| InputSlot::of_inherited_role(role.clone()))
            .collect(),
        outputs: vec![OutputSlot::new(returned)],
        functions: Vec::new(),
    };
    Ok((scene, interface))
}

/// A function of a position computing a colour, as a shader works on one.
fn colours() -> ValueFunctionType {
    ValueFunctionType {
        encoding: Encoding::linear_color(AlphaEncoding::Premultiplied),
        form: Form::IMAGE,
    }
}

const STEPS_AGO: i32 = 2;

/// A flat colour whose red steps with the frame index.
const STEPPING_WGSL: &str = r"
struct Inputs {
    frame_index: i32,
}
@group(0) @binding(0) var<uniform> inputs: Inputs;

@fragment
fn main(@location(0) uv: vec2f) -> @location(0) vec4f {
    return vec4f(f32(inputs.frame_index) * 0.1, 0.3, 0.6, 1.0);
}
";
