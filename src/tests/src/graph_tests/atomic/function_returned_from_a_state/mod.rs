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
use shadertoy::HirShadertoy;
use slots::prelude::*;
use slots::{
    AlphaEncoding, Carrier, Encoding, Form, Held, InputKind, InputSlot, Interface, LeafType,
    OutputSlot, OutputSlotContract, ProducedEncoding, SlotId,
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
    let image = scene.add_node(HirShadertoy::new(
        "void mainImage(out vec4 color, in vec2 coord) {color = vec4(float(iFrame) * 0.1, 0.3, 0.6, 1.0);}",
    )?);
    let state = StateSpec::<DtyColorImage>::new(
        StateId(0),
        NonZeroUsize::new(STEPS_AGO as usize).unwrap(),
        flat_color_initial(ColorValue::new(1., 0., 1., 1.)),
    );
    {
        let mut write = HirStateWrite::new(&state);
        write.next.connect(image);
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
    let mut returned = OutputSlotContract::new(
        SlotId::new("main")?,
        LeafType::COLOR_IMAGE,
        ProducedEncoding::Fixed(Held::Value(colours().encoding)),
    );
    for leaf in returned.leaves_mut() {
        leaf.carrier = Carrier::Code;
    }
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
