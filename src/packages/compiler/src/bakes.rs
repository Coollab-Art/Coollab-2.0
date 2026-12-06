//! The pass making a ValueFunction data where data is required: wherever one reaches an input
//! of data - an input requiring storage (`StorageRequirement`), an image a pass binds - or a
//! unit's output its caller reads as data, it inserts a `HirBake` of it, at the resolution the
//! input's requirement says (`ResolutionSource`), in a format it allows, one per function,
//! reader type, resolution and formats, shared by every input needing it. It is the one place
//! deciding to bake: a consumer composing a function into its own shader reads it through a
//! pin of a ValueFunction, which it never meets. It runs once per unit, after expansion and
//! before `insert_conversions`, which then converts each bake's image like any other. See
//! `307-ValueFunctions in the Compiler.md`.

use crate::gpu_helpers::HirBake;
use crate::hir_graph::HirNode;
use crate::image::HirReferenceFrameSize;
use crate::ir::{IrGraph, IrNode, ValueFunctionType, output_spec};
use crate::pin::{
    InputPinGroup, NodeIndex, OutputPin, OutputPinAddress, PinType, TypedAtConstruction,
};
use runtime::operations::prelude::{DataType, DtyImageSize};
use slots::{Format, InheritedRole, ResolutionSource, Role, StorageRequirement};
use std::collections::HashMap;
use utils::{OptionExt, Result, ResultExt, internal_error};

/// The pass the module's `//!` describes, on `graph`.
pub(crate) fn insert_bakes(graph: &mut IrGraph) -> Result<()> {
    let mut bakes = Bakes::default();
    for reading in readings_of_functions(graph)? {
        let Reading {
            reader,
            function,
            function_type,
            read,
            storage,
        } = reading;
        let what = match &reader {
            Reader::Pin { node, pin } => format!(
                "baking what the input `{pin}` of {} reads",
                graph_node_name(graph, *node)
            ),
            Reader::Output(index) => format!(
                "baking the output `{}`",
                (graph.outputs.get(*index)).map_or("", |output| output.name.as_str())
            ),
        };
        let baked = bakes
            .baked(
                graph,
                &reader,
                function,
                &function_type,
                &read,
                storage.as_ref(),
            )
            .with_context(|| what)?;
        match reader {
            Reader::Pin { node, pin } => {
                (graph.nodes.get_mut(node.0))
                    .with_internal_context(|| format!("no IrNode {}", node.0))?
                    .input_pin_view_mut(&pin)?
                    .connect(baked)?;
            }
            Reader::Output(index) => {
                let output = (graph.outputs.get_mut(index))
                    .with_internal_context(|| format!("no output {index}"))?;
                output.from = baked.address;
            }
        }
    }
    Ok(())
}

/// What reads a ValueFunction as data.
enum Reader {
    /// The input `pin` of the IrNode `node`.
    Pin { node: NodeIndex, pin: String },
    /// The unit's output of this index.
    Output(usize),
}

/// A ValueFunction read as data.
struct Reading {
    reader: Reader,
    function: OutputPinAddress,
    function_type: ValueFunctionType,
    /// What the reader reads it as.
    read: DataType,
    /// `None` for an input of data declaring none, which takes any format at the native
    /// resolution - for a function, the render size.
    storage: Option<StorageRequirement>,
}

/// Every input of data and every output of `graph` reading a ValueFunction. Only a
/// ValueFunction's own inputs, and a sampler's, compose what they read.
fn readings_of_functions(graph: &IrGraph) -> Result<Vec<Reading>> {
    let function_at = |from: OutputPinAddress| -> Result<Option<ValueFunctionType>> {
        match output_spec(&graph.nodes, from)?.pin_type {
            PinType::ValueFunction(function) => Ok(Some(function)),
            PinType::Data(_) => Ok(None),
        }
    };
    let mut readings = Vec::new();
    for (index, node) in graph.nodes.iter().enumerate() {
        if let IrNode::ValueFunction(_) | IrNode::SampleImage(_) = node {
            continue;
        }
        for pin in node.input_pins() {
            let (Some(from), PinType::Data(read)) = (pin.from(), pin.pin_type()) else {
                continue;
            };
            let Some(function_type) = function_at(from)? else {
                continue;
            };
            readings.push(Reading {
                reader: Reader::Pin {
                    node: NodeIndex(index),
                    pin: pin.name().to_owned(),
                },
                function: from,
                function_type,
                read,
                storage: pin.root_storage().cloned(),
            });
        }
    }
    for (index, output) in graph.outputs.iter().enumerate() {
        let PinType::Data(read) = &output.pin_type else {
            continue;
        };
        let Some(function_type) = function_at(output.from)? else {
            continue;
        };
        readings.push(Reading {
            reader: Reader::Output(index),
            function: output.from,
            function_type,
            read: read.clone(),
            storage: None,
        });
    }
    Ok(readings)
}

fn graph_node_name(graph: &IrGraph, node: NodeIndex) -> String {
    match graph.nodes.get(node.0) {
        Some(node) => match node.label() {
            Some(label) => format!("'{label}'"),
            None => <&'static str>::from(node).to_owned(),
        },
        None => format!("the IrNode {}", node.0),
    }
}

/// The bakes inserted so far, each shared by every input reading the same function baked alike:
/// into the same type, stored in the same format, at the same resolution.
#[derive(Default)]
struct Bakes {
    inserted: HashMap<BakeKey, OutputPin<TypedAtConstruction>>,
    /// The size of the grid a host footprint gives, added once.
    host_footprint_size: Option<OutputPin<DtyImageSize>>,
}

#[derive(PartialEq, Eq, Hash)]
struct BakeKey {
    function: OutputPinAddress,
    baked: ValueFunctionType,
    format: Format,
    resolution: OutputPinAddress,
}

impl Bakes {
    /// The image of the function at `function` baked for `reader`, which reads it as `read` and
    /// requires `storage`, if anything.
    fn baked(
        &mut self,
        graph: &mut IrGraph,
        reader: &Reader,
        function: OutputPinAddress,
        function_type: &ValueFunctionType,
        read: &DataType,
        storage: Option<&StorageRequirement>,
    ) -> Result<OutputPin<TypedAtConstruction>> {
        let source = storage.map_or(&ResolutionSource::Native, |storage| &storage.resolution);
        let resolution = self.resolution(graph, reader, source)?;
        let formats = storage.map(|storage| &storage.formats);
        let mut bake = HirBake::read_by(function_type, read, formats)?;
        let key = BakeKey {
            function,
            baked: bake.function_type().clone(),
            format: bake.stored().format(),
            resolution: resolution.address,
        };
        if let Some(baked) = self.inserted.get(&key) {
            return Ok(baked.clone());
        }
        bake.function
            .connect(OutputPin::new_typed(function, function_type.pin_type()))?;
        bake.resolution.connect(resolution);
        let baked = graph.add_node(bake)?.image;
        self.inserted.insert(key, baked.clone());
        Ok(baked)
    }

    /// The size `source` gives a bake for `reader`.
    fn resolution(
        &mut self,
        graph: &mut IrGraph,
        reader: &Reader,
        source: &ResolutionSource,
    ) -> Result<OutputPin<DtyImageSize>> {
        match source {
            // A function has no size of its own.
            ResolutionSource::Native | ResolutionSource::RenderSize => render_size(graph),
            ResolutionSource::FromInput(slot) => {
                let Reader::Pin { node, .. } = reader else {
                    return Err(internal_error!(
                        "an output takes its resolution from the input `{slot}`"
                    ));
                };
                let node = (graph.nodes.get(node.0))
                    .with_internal_context(|| format!("no IrNode {}", node.0))?;
                let input = (node.input_pins().into_iter())
                    .find(|pin| pin.name() == slot.as_str())
                    .with_internal_context(|| {
                        format!("the resolution comes from the input `{slot}`, which it has not")
                    })?;
                // Where nothing gives a size, a function has none of its own.
                match input.from() {
                    Some(from) => Ok(OutputPin::new(from)),
                    None => render_size(graph),
                }
            }
            ResolutionSource::HostFootprint => {
                if let Some(size) = &self.host_footprint_size {
                    return Ok(size.clone());
                }
                let mut size = HirReferenceFrameSize::new();
                size.render_size.connect(render_size(graph)?);
                let size = graph.add_node(size)?;
                self.host_footprint_size = Some(size.clone());
                Ok(size)
            }
        }
    }
}

/// The unit's render size: the parameter playing it, which a graph reading a function as data
/// declares (`HirGraph::add_node`).
fn render_size(graph: &IrGraph) -> Result<OutputPin<DtyImageSize>> {
    let render_size = InheritedRole::render_size();
    (graph.nodes.iter().enumerate())
        .find_map(|(index, node)| match node {
            IrNode::Parameter(parameter)
                if parameter.role.as_ref().and_then(Role::inherited) == Some(&render_size) =>
            {
                Some(OutputPin::new(OutputPinAddress {
                    node: NodeIndex(index),
                    output: 0,
                }))
            }
            _ => None,
        })
        .internal_context("a function is baked at the render size, which the unit takes not")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compile::expand;
    use crate::gpu_helpers::{HirFullscreenPass, HirInitialColorAttachment, TextureReads};
    use crate::hir_graph::HirGraph;
    use crate::ir::{HirConstant, HirValueFunction};
    use crate::pin::InputPinGroup;
    use crate::wgsl_composer::CodeEnvironment;
    use slots::prelude::ColorValue;
    use slots::{
        AcceptedEncodings, AlphaEncoding, Encoding, Form, InputKind, Parameter, Parameters, SlotId,
        Stored, ValueType,
    };

    const COLOR: Encoding = Encoding::linear_color(AlphaEncoding::Premultiplied);

    /// A pass loading the texture `picture`, as its binding declares it.
    const READS_A_TEXTURE: &str = r"
@group(0) @binding(0) var picture: texture_2d<f32>;
@fragment
fn main(@builtin(position) pixel: vec4f) -> @location(0) vec4f {
    return textureLoad(picture, vec2i(pixel.xy), 0);
}
";

    fn of_a_position() -> ValueFunctionType {
        ValueFunctionType {
            encoding: COLOR,
            form: Form::IMAGE,
        }
    }

    fn red() -> HirValueFunction {
        HirValueFunction::new(
            "fn main(position: vec2f) -> vec4f { return vec4f(1.0, 0.0, 0.0, 1.0); }",
            "main",
            of_a_position(),
            vec![],
            CodeEnvironment::none(),
        )
        .unwrap()
    }

    /// A pass reading `picture` into an image of the render size, `picture` connected by
    /// `connect`.
    fn pass_reading(
        graph: &mut HirGraph,
        connect: impl FnOnce(&mut HirFullscreenPass),
    ) -> OutputPin<TypedAtConstruction> {
        let stored = Stored::of_shader_encoding(COLOR).unwrap();
        let attachment = {
            let mut attachment = HirInitialColorAttachment::new(stored);
            attachment.size.connect(graph.render_size());
            attachment
                .clear_color
                .connect(graph.add_node(HirConstant::new(ColorValue::TRANSPARENT)));
            graph.add_node(attachment)
        };
        let reads =
            TextureReads::ByName(vec![("picture".to_owned(), AcceptedEncodings::only(COLOR))]);
        let mut pass = HirFullscreenPass::new(READS_A_TEXTURE, stored, reads).unwrap();
        pass.color_attachment.connect(attachment);
        connect(&mut pass);
        graph.add_node(pass)
    }

    /// The address of every input of an IrNode other than a ValueFunction reading a function in
    /// `graph`: what codegen refuses (`verify_value_functions_stay_in_their_unit`).
    fn functions_read_as_data(graph: &IrGraph) -> Vec<(usize, String)> {
        let mut read = Vec::new();
        for (index, node) in graph.nodes.iter().enumerate() {
            if let IrNode::ValueFunction(_) | IrNode::SampleImage(_) = node {
                continue;
            }
            for pin in node.input_pins() {
                let Some(from) = pin.from() else { continue };
                let pin_type = output_spec(&graph.nodes, from).unwrap().pin_type;
                if let PinType::ValueFunction(_) = pin_type {
                    read.push((index, pin.name().to_owned()));
                }
            }
        }
        read
    }

    /// Whether the input `pin` of a ValueFunction of `graph` reads a ValueFunction.
    fn composes(graph: &IrGraph, pin: &str) -> bool {
        (graph.nodes.iter())
            .filter(|node| matches!(node, IrNode::ValueFunction(_)))
            .flat_map(|node| node.input_pins())
            .filter(|input| input.name() == pin)
            .filter_map(|input| input.from())
            .any(|from| {
                let pin_type = output_spec(&graph.nodes, from).unwrap().pin_type;
                matches!(pin_type, PinType::ValueFunction(_))
            })
    }

    /// A pass's texture is baked into; a ValueFunction composing the same function still reads
    /// the function.
    #[test]
    fn a_function_read_as_data_is_baked_and_one_composed_is_not() {
        let mut graph = HirGraph::new();
        let red = graph.add_node(red());
        let image = pass_reading(&mut graph, |pass| {
            pass.input_pin("picture")
                .unwrap()
                .connect(red.clone())
                .unwrap();
        });
        let mut composing = HirValueFunction::new(
            "fn main(position: vec2f) -> vec4f { return color(position) * 0.5; }",
            "main",
            of_a_position(),
            vec![(
                SlotId::new("color").unwrap(),
                of_a_position(),
                InputKind::Ordinary,
            )],
            CodeEnvironment::none(),
        )
        .unwrap();
        composing.input_pin("color").unwrap().connect(red).unwrap();
        graph.add_node(composing);
        graph.set_output(image);
        let mut expanded = expand(Box::new(graph)).unwrap();
        assert!(!functions_read_as_data(&expanded).is_empty());
        insert_bakes(&mut expanded).unwrap();
        assert!(functions_read_as_data(&expanded).is_empty());
        assert!(composes(&expanded, "color"));
    }

    /// Wired once its pass is in the graph, which `HirGraph::add_node` never sees.
    #[test]
    fn a_pin_connected_after_its_node_is_added_is_baked() {
        let mut graph = HirGraph::new();
        let red = graph.add_node(red());
        let image = pass_reading(&mut graph, |pass| {
            pass.input_pin("picture").unwrap().connect(red).unwrap();
        });
        graph.set_output(image);
        let mut expanded = expand(Box::new(graph)).unwrap();
        let other = expanded.add_node(super::tests::red());
        for (node, pin) in functions_read_as_data(&expanded) {
            (expanded.nodes[node].input_pin_view_mut(&pin).unwrap())
                .connect(other.clone())
                .unwrap();
        }
        insert_bakes(&mut expanded).unwrap();
        assert!(functions_read_as_data(&expanded).is_empty());
    }

    /// No colour is laid on a grid yet, so a function of one has nothing to be baked into: its
    /// wire is refused.
    #[test]
    fn a_function_of_a_colour_read_as_data_is_refused() {
        let of_a_color = ValueFunctionType {
            encoding: COLOR,
            form: Form::Function {
                parameters: Parameters::new(vec![Parameter {
                    id: "color".into(),
                    value_type: ValueType::Color,
                }])
                .unwrap(),
            },
        };
        let mut graph = HirGraph::new();
        let tint = graph.add_node(
            HirValueFunction::new(
                "fn main(color: vec4f) -> vec4f { return color * 0.5; }",
                "main",
                of_a_color,
                vec![],
                CodeEnvironment::none(),
            )
            .unwrap(),
        );
        pass_reading(&mut graph, |pass| {
            assert!(pass.input_pin("picture").unwrap().connect(tint).is_err());
        });
    }
}
