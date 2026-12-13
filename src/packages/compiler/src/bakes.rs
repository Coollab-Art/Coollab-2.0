//! Where a ValueFunction becomes data: [`insert_bakes`], the one place placing every bake, a
//! `HirBake` over the region its readers read (`HirBakeRegion`, evaluated each frame). What a
//! composition reads baked it decides where it composes (`worth_baking`), reading the function
//! through a `HirStored`; what it composes it reads through a pin of a ValueFunction, which this
//! pass never meets. See `327-The Bake as One Mechanism.md`.

use crate::gpu_helpers::HirBake;
use crate::hir_graph::HirNode;
use crate::image::HirReferenceFrameSize;
use crate::ir::{
    HirBakeRegion, HirConvertTo, HirMathExpression, IrGraph, IrNode, ValueFunctionType, output_spec,
};
use crate::pin::{
    InputPinGroup, NodeIndex, OutputPin, OutputPinAddress, PinType, TypedAtConstruction,
};
use runtime::operations::prelude::{DataType, DtyImageSize, DtyNumber};
use slots::{
    Dilation, FOOTPRINT_PLACEHOLDER, Format, ResolutionSource, SlotId, SlotType,
    StorageRequirement, ValueType,
};
use std::collections::HashMap;
use std::collections::hash_map::Entry;
use utils::{Error, OptionExt, Result, ResultExt, internal_error, user_error};

/// Bakes each ValueFunction an input of data of `graph` reads - an input requiring storage, an
/// image a pass binds - at the resolution and in a format its storage requirement says, one bake
/// shared by every input reading it alike. A bake read away from the points it is evaluated at
/// (`Dilation`) covers the frame grown by the union of how far each of its readers reads, at the
/// density its resolution gives the frame (`HirBakeRegion`), evaluated each frame
/// (`328-Regions.md`); apart from a bake read at its points, which a texture binding reads as
/// covering the frame. Returns a warning for each reader reading a bake anywhere, which covers a
/// part of the scene only.
/// Runs once per unit, after expansion and before `insert_conversions`, which converts each
/// bake's image like any other.
/// A bake composes its function as it expands, which may read functions it reads baked too
/// (`worth_baking`): each round bakes what the previous one added, until nothing reads a function.
pub(crate) fn insert_bakes(graph: &mut IrGraph) -> Result<Vec<Error>> {
    let mut bakes = Bakes::default();
    let mut warnings = Vec::new();
    loop {
        let readings = readings_of_functions(graph)?;
        if readings.is_empty() {
            return Ok(warnings);
        }
        warnings.extend(insert_bakes_round(graph, &mut bakes, readings)?);
    }
}

/// One round of [`insert_bakes`], baking what `readings` read.
fn insert_bakes_round(
    graph: &mut IrGraph,
    bakes: &mut Bakes,
    readings: Vec<Reading>,
) -> Result<Vec<Error>> {
    let mut warnings = Vec::new();
    // Each bake once, with every reading of it, in the order its first reading is found.
    let mut grouped: Vec<(HirBake, BakeKey, Vec<Reading>)> = Vec::new();
    let mut group_of: HashMap<BakeKey, usize> = HashMap::new();
    for reading in readings {
        if let ReadDilation::Anywhere = reading.dilation {
            warnings.push(read_anywhere_warning(graph, &reading));
        }
        let (bake, key) = (bakes.add_resolution_and_key(graph, &reading))
            .with_context(|| reading.context(graph))?;
        match group_of.entry(key) {
            Entry::Occupied(group) => grouped[*group.get()].2.push(reading),
            Entry::Vacant(group) => {
                let key = group.key().clone();
                group.insert(grouped.len());
                grouped.push((bake, key, vec![reading]));
            }
        }
    }
    for (bake, key, readings_of_this_bake) in grouped {
        let baked = add_bake(graph, bake, &key, &readings_of_this_bake)?;
        for reading in &readings_of_this_bake {
            (graph.nodes.get_mut(reading.node.0))
                .with_internal_context(|| format!("no IrNode {}", reading.node.0))?
                .input_pins_mut()
                .into_iter()
                .nth(reading.pin)
                .with_internal_context(|| {
                    format!("no input {} of the IrNode {}", reading.pin, reading.node.0)
                })?
                .connect(baked.clone())?;
        }
    }
    Ok(warnings)
}

/// An input of data reading a ValueFunction.
struct Reading {
    node: NodeIndex,
    /// Its index among the IrNode's inputs.
    pin: usize,
    function: OutputPinAddress,
    function_type: ValueFunctionType,
    /// What the input reads it as.
    read_as: DataType,
    /// `None` for an input of data declaring none, which takes any format at the native
    /// resolution - for a function, the render size.
    storage: Option<StorageRequirement>,
    dilation: ReadDilation,
}

/// How far from its points a [`Reading`] reads the function, as its storage requirement says.
enum ReadDilation {
    AtItsPoints,
    /// As far as what this gives, in the scene's units (`Dilation::FromInput`).
    By(OutputPin<DtyNumber>),
    Anywhere,
}

impl Reading {
    /// What baking for it was doing, as an error's context says.
    fn context(&self, graph: &IrGraph) -> String {
        let node = graph.nodes.get(self.node.0);
        let pin = node.and_then(|node| {
            node.input_pins()
                .get(self.pin)
                .map(|pin| pin.name().to_owned())
        });
        format!(
            "baking what the input `{}` of {} reads",
            pin.unwrap_or_default(),
            node.map_or_else(
                || format!("the IrNode {}", self.node.0),
                IrNode::display_name
            )
        )
    }
}

/// That `reading` reads the function wired into it anywhere, which a bake covers over a part of
/// the scene only.
fn read_anywhere_warning(graph: &IrGraph, reading: &Reading) -> Error {
    let reader = (graph.nodes.get(reading.node.0)).map_or_else(
        || format!("the IrNode {}", reading.node.0),
        |node| {
            node.label()
                .map_or_else(|| node.display_name(), str::to_owned)
        },
    );
    user_error!(
        "{reader} reads the function wired into it anywhere, but it is baked over a part of the scene only: past it, it reads its edge"
    )
    .fix("wire a function calling no `dpdx`, `fwidth` nor `textureSample`, which is read where it is needed, unbaked")
}

/// Every input of data of `graph` reading a ValueFunction. Only a ValueFunction's own inputs
/// compose what they read.
fn readings_of_functions(graph: &IrGraph) -> Result<Vec<Reading>> {
    let mut readings = Vec::new();
    for (index, node) in graph.nodes.iter().enumerate() {
        if let IrNode::ValueFunction(_) = node {
            continue;
        }
        for (pin_index, pin) in node.input_pins().into_iter().enumerate() {
            let (Some(from), PinType::Data(read_as)) = (pin.from(), pin.pin_type()) else {
                continue;
            };
            let PinType::ValueFunction(function_type) = output_spec(&graph.nodes, from)?.pin_type
            else {
                continue;
            };
            let storage = pin.root_storage().cloned();
            let dilation = match storage.as_ref().map(|storage| &storage.dilation) {
                None | Some(Dilation::AtItsPoints) => ReadDilation::AtItsPoints,
                Some(Dilation::FromInput(slot)) => {
                    ReadDilation::By(OutputPin::new(sibling_producer(node, slot, "dilation")?))
                }
                Some(Dilation::Unbounded) => ReadDilation::Anywhere,
            };
            readings.push(Reading {
                node: NodeIndex(index),
                pin: pin_index,
                function: from,
                function_type,
                read_as,
                storage,
                dilation,
            });
        }
    }
    Ok(readings)
}

/// What feeds the input `slot` of `node`, which gives the `what` of another of its inputs'
/// bake. Its input existing but unplugged is a forgotten connection, never a default.
fn sibling_producer(node: &IrNode, slot: &SlotId, what: &str) -> Result<OutputPinAddress> {
    (node.input_pin_view(slot.as_str())?.from()).with_internal_context(|| {
        format!("the {what} comes from the input `{slot}`, which nothing feeds")
    })
}

/// Adds `bake`, of the function `readings_of_this_bake` read as `key` says, over the union of the
/// regions they read.
fn add_bake(
    graph: &mut IrGraph,
    mut bake: HirBake,
    key: &BakeKey,
    readings_of_this_bake: &[Reading],
) -> Result<OutputPin<TypedAtConstruction>> {
    let Some(reading) = readings_of_this_bake.first() else {
        return Err(internal_error!("a bake nothing reads"));
    };
    bake.function.connect(OutputPin::new_typed(
        reading.function,
        reading.function_type.pin_type(),
    ))?;
    let frame_size = OutputPin::<DtyImageSize>::new(key.resolution);
    let dilations: Vec<_> = (readings_of_this_bake.iter())
        .filter_map(|reading| match reading.dilation {
            ReadDilation::By(dilation) => Some(dilation),
            ReadDilation::AtItsPoints | ReadDilation::Anywhere => None,
        })
        .collect();
    if dilations.is_empty() {
        bake.resolution.connect(frame_size);
    } else {
        let mut region = HirBakeRegion::new();
        region.label = Some(
            (graph.nodes.get(reading.node.0))
                .and_then(|node| node.label())
                .map_or_else(|| "a function".to_owned(), str::to_owned),
        );
        region.frame_size.connect(frame_size);
        for dilation in dilations {
            region.add_dilation(dilation);
        }
        let region = graph.add_node(region);
        bake.resolution.connect(region.size);
        bake.set_region(region.region);
    }
    graph.add_node(bake)
}

/// The bakes inserted so far, each shared by every input reading the same function baked alike:
/// into the same type, stored in the same format, at the same resolution, read at its points or
/// beyond them.
#[derive(Default)]
struct Bakes {
    /// The size of the grid a host footprint gives, added once.
    host_footprint_size: Option<OutputPin<DtyImageSize>>,
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct BakeKey {
    function: OutputPinAddress,
    baked_type: ValueFunctionType,
    format: Format,
    /// The size of the frame it covers.
    resolution: OutputPinAddress,
    /// Whether it is read away from its points, so may cover a region the frame is a part of,
    /// which only a reader of it as a function reads.
    read_beyond_its_points: bool,
}

impl Bakes {
    /// The bake of the function `reading` reads, unconnected, and what it is shared by, adding to
    /// `graph` the IrNode giving its resolution where none does yet.
    fn add_resolution_and_key(
        &mut self,
        graph: &mut IrGraph,
        reading: &Reading,
    ) -> Result<(HirBake, BakeKey)> {
        let source = (reading.storage.as_ref())
            .map_or(&ResolutionSource::Native, |storage| &storage.resolution);
        let resolution = self.resolution(graph, reading, source)?;
        let formats = StorageRequirement::formats_of(reading.storage.as_ref());
        let bake = HirBake::read_by(&reading.function_type, &reading.read_as, formats)?;
        let key = BakeKey {
            function: reading.function,
            baked_type: bake.function_type().clone(),
            format: bake.format(),
            resolution: resolution.address,
            read_beyond_its_points: match reading.dilation {
                ReadDilation::AtItsPoints => false,
                ReadDilation::By(_) | ReadDilation::Anywhere => true,
            },
        };
        Ok((bake, key))
    }

    /// The size `source` gives the bake for `reading`.
    fn resolution(
        &mut self,
        graph: &mut IrGraph,
        reading: &Reading,
        source: &ResolutionSource,
    ) -> Result<OutputPin<DtyImageSize>> {
        match source {
            // A function has no size of its own.
            ResolutionSource::Native | ResolutionSource::RenderSize => Ok(graph.render_size()),
            ResolutionSource::FromInput(slot) => {
                let node = (graph.nodes.get(reading.node.0))
                    .with_internal_context(|| format!("no IrNode {}", reading.node.0))?;
                Ok(OutputPin::new(sibling_producer(node, slot, "resolution")?))
            }
            ResolutionSource::HostFootprint => {
                if let Some(size) = &self.host_footprint_size {
                    return Ok(*size);
                }
                let mut size = HirReferenceFrameSize::new();
                size.render_size.connect(graph.render_size());
                let size = graph.add_node(size)?;
                self.host_footprint_size = Some(size);
                Ok(size)
            }
        }
    }
}

/// Adds the distance `expression` gives, in the scene's units: a math expression of single values
/// (`value_of` gives each, a Length read as its number of scene units) and of the reader's
/// footprint, which `footprint` adds.
pub(crate) fn add_dilation_expression(
    graph: &mut IrGraph,
    expression: &str,
    value_of: &dyn Fn(&str) -> Result<OutputPin<TypedAtConstruction>>,
    footprint: &dyn Fn(&mut IrGraph) -> Result<OutputPin<DtyNumber>>,
) -> Result<OutputPin<DtyNumber>> {
    let mut dilation = HirMathExpression::new(expression);
    dilation.label = Some(format!("how far `{expression}` reaches"));
    for pin in dilation.input_pins_mut() {
        if pin.name() == FOOTPRINT_PLACEHOLDER {
            pin.connect(footprint(graph)?)?;
            continue;
        }
        let value = value_of(pin.name())?;
        let PinType::Data(data_type) = value.pin_type() else {
            return Err(internal_error!(
                "a dilation reads `{}`, which is no single value",
                pin.name()
            ));
        };
        if data_type.as_slot().and_then(SlotType::single_value_type) == Some(&ValueType::Length) {
            let mut as_number = HirConvertTo::<DtyNumber>::new_from(data_type);
            as_number.input.connect(value)?;
            pin.connect(graph.add_node(as_number))?;
        } else {
            pin.connect(value)?;
        }
    }
    Ok(graph.add_node(dilation))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::CompileDebugOptions;
    use crate::compile::expand;
    use crate::gpu_helpers::{HirFullscreenPass, HirInitialColorAttachment, TextureReads};
    use crate::hir_graph::HirGraph;
    use crate::ir::{
        HirConstant, HirStored, HirValueFunction, verify_value_functions_stay_in_their_unit,
    };
    use crate::pin::InputPinView;
    use crate::test_utils::{function_of_one, image_function, image_function_type};
    use crate::wgsl_composer::CodeEnvironment;
    use slots::prelude::{ImageSizeValue, NumberValue};
    use slots::{
        AcceptedEncodings, AlphaEncoding, Encoding, InputKind, SampleType, SlotId, StorageFormats,
        Stored, ValueType,
    };
    use utils::ImageSize;

    const COLOR: Encoding = Encoding::linear_color(AlphaEncoding::Premultiplied);

    /// A pass loading the texture `picture`, as its binding declares it.
    const READS_A_TEXTURE: &str = r"
@group(0) @binding(0) var picture: texture_2d<f32>;
@fragment
fn main(@builtin(position) pixel: vec4f) -> @location(0) vec4f {
    return textureLoad(picture, vec2i(pixel.xy), 0);
}
";

    fn red() -> HirValueFunction {
        image_function(
            "fn main(position: vec2f) -> vec4f { return vec4f(1.0, 0.0, 0.0, 1.0); }",
            COLOR,
        )
    }

    /// A pass reading `picture` into an image of a constant size, so the graph declares no render
    /// size of its own, `picture` connected by `connect`.
    fn pass_reading(
        graph: &mut HirGraph,
        connect: impl FnOnce(&mut HirFullscreenPass),
    ) -> OutputPin<TypedAtConstruction> {
        let stored = Stored::of_shader_encoding(COLOR).unwrap();
        let attachment = {
            let size = graph.add_node(HirConstant::new(ImageSizeValue(ImageSize::new_clamped(
                8, 8,
            ))));
            let attachment = HirInitialColorAttachment::transparent(graph, stored, size);
            graph.add_node(attachment)
        };
        let reads =
            TextureReads::ByName(vec![("picture".to_owned(), AcceptedEncodings::only(COLOR))]);
        let mut pass = HirFullscreenPass::new(READS_A_TEXTURE, stored, reads).unwrap();
        pass.color_attachment.connect(attachment);
        connect(&mut pass);
        graph.add_node(pass)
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
            image_function_type(COLOR),
            vec![(
                SlotId::new("color").unwrap(),
                image_function_type(COLOR),
                InputKind::Ordinary,
            )],
            CodeEnvironment::none(),
        )
        .unwrap();
        composing.input_pin("color").unwrap().connect(red).unwrap();
        graph.add_node(composing);
        graph.set_output(image);
        let mut expanded = expand(Box::new(graph), CompileDebugOptions::default()).unwrap();
        assert!(verify_value_functions_stay_in_their_unit(&expanded).is_err());
        insert_bakes(&mut expanded).unwrap();
        assert!(verify_value_functions_stay_in_their_unit(&expanded).is_ok());
        assert!(composes(&expanded, "color"));
    }

    /// The pass's input reconnected to another function once its graph expanded, which only the
    /// expanded graph knows: baked as well, at the render size the first function's reading
    /// declared (`HirGraph::add_node`), the pass's own image being of a constant size.
    #[test]
    fn a_pin_connected_once_its_graph_expanded_is_baked() {
        let mut graph = HirGraph::new();
        let red = graph.add_node(red());
        let image = pass_reading(&mut graph, |pass| {
            pass.input_pin("picture").unwrap().connect(red).unwrap();
        });
        graph.set_output(image);
        let mut expanded = expand(Box::new(graph), CompileDebugOptions::default()).unwrap();
        let other = expanded.add_node(super::tests::red()).unwrap();
        for reading in readings_of_functions(&expanded).unwrap() {
            (expanded.nodes[reading.node.0].input_pins_mut())
                .into_iter()
                .nth(reading.pin)
                .unwrap()
                .connect(other.clone())
                .unwrap();
        }
        insert_bakes(&mut expanded).unwrap();
        assert!(readings_of_functions(&expanded).unwrap().is_empty());
        assert!(verify_value_functions_stay_in_their_unit(&expanded).is_ok());
    }

    /// No colour is laid on a grid yet, so a function of one has nothing to be baked into: its
    /// wire is refused.
    #[test]
    fn a_function_of_a_colour_read_as_data_is_refused() {
        let mut graph = HirGraph::new();
        let tint = graph.add_node(
            HirValueFunction::new(
                "fn main(color: vec4f) -> vec4f { return color * 0.5; }",
                "main",
                function_of_one(ValueType::Color, COLOR),
                vec![],
                CodeEnvironment::none(),
            )
            .unwrap(),
        );
        pass_reading(&mut graph, |pass| {
            assert!(pass.input_pin("picture").unwrap().connect(tint).is_err());
        });
    }

    /// Its input of a resolution existing but unplugged is a forgotten connection, never the
    /// render size.
    #[test]
    fn a_resolution_from_an_unplugged_input_is_refused() {
        let mut graph = IrGraph::new();
        let red = graph.add_node(red()).unwrap();
        let storage = StorageRequirement::new(
            StorageFormats::Sampled(SampleType::Float { filterable: true }),
            ResolutionSource::FromInput(SlotId::new(HirStored::RESOLUTION).unwrap()),
        );
        let mut image =
            HirStored::new(DataType::COLOR_IMAGE, AcceptedEncodings::Any, storage).unwrap();
        image.image.connect(red).unwrap();
        let image = graph.add_node(image);
        graph.set_output(image);
        assert!(insert_bakes(&mut graph).is_err());
    }

    /// Plugged, its input of a resolution is the size the function is baked at, never the render
    /// size: what a wire choosing a resolution relies on (`InputPinView::bake_at`).
    #[test]
    fn a_resolution_from_an_input_is_the_size_it_receives() {
        let mut graph = IrGraph::new();
        let red = graph.add_node(red()).unwrap();
        let size = graph.add_node(HirConstant::new(ImageSizeValue(ImageSize::new_clamped(
            8, 4,
        ))));
        let storage = StorageRequirement::new(
            StorageFormats::Sampled(SampleType::Float { filterable: true }),
            ResolutionSource::FromInput(SlotId::new(HirStored::RESOLUTION).unwrap()),
        );
        let mut image =
            HirStored::new(DataType::COLOR_IMAGE, AcceptedEncodings::Any, storage).unwrap();
        image.image.connect(red).unwrap();
        image.resolution.as_mut().unwrap().connect(size);
        let image = graph.add_node(image);
        graph.set_output(image);
        insert_bakes(&mut graph).unwrap();
        let read_by_the_bake = (graph.nodes.iter())
            .filter(|node| !matches!(node, IrNode::Stored(_)))
            .flat_map(|node| node.input_pins())
            .any(|pin| pin.from() == Some(size.address));
        assert!(read_by_the_bake);
    }

    /// How far from its points a test's reader reads the function.
    enum Reach {
        AtItsPoints,
        By(f64),
        Anywhere,
    }

    /// An image of `function` at the size `size` gives, read as far from its points as `reach`
    /// says, added to `graph`.
    fn image_read_beyond_its_points(
        graph: &mut IrGraph,
        function: OutputPin<TypedAtConstruction>,
        size: OutputPin<DtyImageSize>,
        reach: Reach,
    ) -> OutputPin<TypedAtConstruction> {
        let mut storage = StorageRequirement::new(
            StorageFormats::Sampled(SampleType::Float { filterable: true }),
            ResolutionSource::FromInput(SlotId::new(HirStored::RESOLUTION).unwrap()),
        );
        storage.dilation = match reach {
            Reach::AtItsPoints => Dilation::AtItsPoints,
            Reach::By(_) => Dilation::FromInput(SlotId::new(HirStored::DILATION).unwrap()),
            Reach::Anywhere => Dilation::Unbounded,
        };
        let mut image =
            HirStored::new(DataType::COLOR_IMAGE, AcceptedEncodings::Any, storage).unwrap();
        image.label = Some("a reader".to_owned());
        image.image.connect(function).unwrap();
        image.resolution.as_mut().unwrap().connect(size);
        if let Reach::By(distance) = reach {
            let distance = graph.add_node(HirConstant::new(NumberValue(distance)));
            image.dilation.as_mut().unwrap().connect(distance);
        }
        graph.add_node(image)
    }

    /// The regions of the bakes of `graph`: by how many readings each is dilated.
    fn bake_region_reading_counts(graph: &IrGraph) -> Vec<usize> {
        (graph.nodes.iter())
            .filter_map(|node| match node {
                IrNode::BakeRegion(region) => Some(region.dilations.len()),
                _ => None,
            })
            .collect()
    }

    /// What the image of each [`HirStored`] of `graph` is read from, in order.
    fn images_read(graph: &IrGraph) -> Vec<Option<OutputPinAddress>> {
        (graph.nodes.iter())
            .filter_map(|node| match node {
                IrNode::Stored(image) => Some(image.image.from()),
                _ => None,
            })
            .collect()
    }

    fn eight_by_four(graph: &mut IrGraph) -> OutputPin<DtyImageSize> {
        graph.add_node(HirConstant::new(ImageSizeValue(ImageSize::new_clamped(
            8, 4,
        ))))
    }

    /// Read at its points only, a bake covers the frame its resolution gives, sized by it: no
    /// region evaluated.
    #[test]
    fn a_bake_read_at_its_points_covers_the_frame() {
        let mut graph = IrGraph::new();
        let red = graph.add_node(red()).unwrap();
        let size = eight_by_four(&mut graph);
        let image = image_read_beyond_its_points(&mut graph, red, size, Reach::AtItsPoints);
        graph.set_output(image);
        assert!(insert_bakes(&mut graph).unwrap().is_empty());
        assert!(bake_region_reading_counts(&graph).is_empty());
    }

    /// Read away from its points by two readers, one bake covers the union of how far each reads,
    /// which one reading it anywhere shares, warned of.
    #[test]
    fn a_bake_read_away_from_its_points_covers_the_union_of_its_readings() {
        let mut graph = IrGraph::new();
        let red = graph.add_node(red()).unwrap();
        let size = eight_by_four(&mut graph);
        let near = image_read_beyond_its_points(&mut graph, red.clone(), size, Reach::By(0.1));
        let far = image_read_beyond_its_points(&mut graph, red.clone(), size, Reach::By(0.5));
        let anywhere = image_read_beyond_its_points(&mut graph, red, size, Reach::Anywhere);
        graph.add_output("near", near);
        graph.add_output("far", far);
        graph.add_output("anywhere", anywhere);
        assert_eq!(insert_bakes(&mut graph).unwrap().len(), 1);
        assert_eq!(bake_region_reading_counts(&graph), vec![2]);
    }

    /// Read anywhere and nowhere else, a bake covers the frame, its reader warned of.
    #[test]
    fn a_bake_read_anywhere_covers_the_frame_and_warns() {
        let mut graph = IrGraph::new();
        let red = graph.add_node(red()).unwrap();
        let size = eight_by_four(&mut graph);
        let image = image_read_beyond_its_points(&mut graph, red, size, Reach::Anywhere);
        graph.set_output(image);
        assert_eq!(insert_bakes(&mut graph).unwrap().len(), 1);
        assert!(bake_region_reading_counts(&graph).is_empty());
    }

    /// A texture binding reads a bake as covering the frame: one read at its points is never
    /// the bake of a region another reader reads beyond its points.
    #[test]
    fn a_bake_read_at_its_points_is_apart_from_one_over_a_region() {
        let mut graph = IrGraph::new();
        let red = graph.add_node(red()).unwrap();
        let size = eight_by_four(&mut graph);
        let at = image_read_beyond_its_points(&mut graph, red.clone(), size, Reach::AtItsPoints);
        let beyond = image_read_beyond_its_points(&mut graph, red, size, Reach::By(0.5));
        graph.add_output("at", at);
        graph.add_output("beyond", beyond);
        insert_bakes(&mut graph).unwrap();
        let images = images_read(&graph);
        assert_ne!(images[0], images[1]);
        assert_eq!(bake_region_reading_counts(&graph), vec![1]);
    }
}
