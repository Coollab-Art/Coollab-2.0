//! A scene outputs a Bundle of two flat colours, red and blue, and the graph
//! placing it shows its blue member alone: blue everywhere.

use crate::Result;
use compiler::Callee;
use compiler::data_graph::*;
use compiler::image::flat_color_image;
use compiler::ir::UpdateRate;
use compiler::ir::*;
use compiler::pin::InputPinGroup;
use slots::prelude::*;
use slots::{
    BoundTypes, Bundle, BundleContract, Encoding, InheritedRole, InputSlot, Interface, OutputSlot,
    OutputSlotContract, Produces, SimpleType, SlotId, SlotType,
};

pub fn test() -> Result<Box<dyn ErasedDataNode>> {
    let images = images()?;
    let SlotType::Bundle { bundle, .. } = images.slot_type() else {
        unreachable!("a Bundle contract is a Bundle");
    };
    let interface = Interface {
        inputs: vec![InputSlot::of_inherited_role(InheritedRole::render_size())],
        outputs: vec![OutputSlot::new(OutputSlotContract::bundle(
            SlotId::new("images")?,
            images,
        ))],
        functions: Vec::new(),
    };
    let mut graph = DataGraph::new();
    let call = graph.add_node(DtnCall::new(
        "two colours",
        &interface,
        &BoundTypes::default(),
        Callee::compiling("two colours", scene(bundle.clone())),
        UpdateRate::EveryFrame,
    )?);
    let blue = {
        let mut blue = DtnBundleMember::new(bundle, &SlotId::new("blue")?)?;
        blue.bundle.connect(call.output_pin()?)?;
        graph.add_node(blue)
    };
    graph.set_output(blue);
    Ok(Box::new(graph))
}

/// The scene's output: a red and a blue image.
fn images() -> Result<BundleContract<OutputSlotContract>> {
    let image = |id: &str| -> Result<OutputSlotContract> {
        Ok(OutputSlotContract::new(
            SlotId::new(id)?,
            SimpleType::COLOR_IMAGE,
            Produces::Fixed(Encoding::SRGB_U8_STRAIGHT),
        ))
    };
    BundleContract::new(vec![image("red")?, image("blue")?], false)
}

/// Fills the render size with red and with blue, as the members of `bundle`.
fn scene(bundle: Bundle) -> DataGraph {
    let mut scene = DataGraph::new();
    let mut images = DtnBundle::new(bundle);
    for (id, color) in [
        ("red", ColorValue::new(1., 0., 0., 1.)),
        ("blue", ColorValue::new(0., 0., 1., 1.)),
    ] {
        let size = scene.render_size();
        let image = flat_color_image(&mut scene, size, color);
        images
            .input_pin(id)
            .expect("the Bundle has this member")
            .connect(image)
            .expect("an image plugs into an image member");
    }
    let images = scene.add_node(images);
    scene.add_output("images", images);
    scene
}
