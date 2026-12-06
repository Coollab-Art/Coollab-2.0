//! Where a ValueFunction becomes data: [`insert_bakes`], the one place deciding to bake. A
//! consumer composing a function into its own shader reads it through a pin of a ValueFunction,
//! which this pass never meets. See `327-The Bake as One Mechanism.md`.

use crate::gpu_helpers::HirBake;
use crate::image::HirReferenceFrameSize;
use crate::ir::{HirBakeRegion, IrGraph, IrNode, ValueFunctionType, output_spec};
use crate::pin::{
    InputPin, InputPinGroup, NodeIndex, OutputPin, OutputPinAddress, PinType, TypedAtConstruction,
};
use runtime::operations::prelude::{DataType, DtyImageSize, DtyNumber};
use slots::{Format, InheritedRole, ResolutionSource, Role, StorageRequirement};
use std::collections::HashMap;
use utils::{OptionExt, Result, ResultExt};

/// Bakes each ValueFunction an input of data of `graph` reads - an input requiring storage, an
/// image a pass binds - at the resolution and in a format its storage requirement says, one bake
/// shared by every input reading it alike. A bake read away from the points it is evaluated at
/// (`HirAsImage::growths`) covers the frame grown by the union of how far each of its readers
/// reads, at the density its resolution gives the frame (`HirBakeRegion`), evaluated each frame
/// (`328-Regions.md`).
/// Runs once per unit, after expansion and before `insert_conversions`, which converts each
/// bake's image like any other.
pub(crate) fn insert_bakes(graph: &mut IrGraph) -> Result<()> {
    let mut bakes = Bakes::default();
    let readings = readings_of_functions(graph)?;
    // Every reading of a bake, so its region is the union of theirs.
    let mut keyed = Vec::new();
    for reading in readings {
        let key = bakes
            .key(graph, &reading)
            .with_context(|| reading.context(graph))?;
        keyed.push((key, reading));
    }
    for (key, reading) in &keyed {
        let sharing = (keyed.iter())
            .filter(|(other, _)| other == key)
            .map(|(_, reading)| reading);
        let baked =
            (bakes.baked(graph, key, reading, sharing)).with_context(|| reading.context(graph))?;
        (graph.nodes.get_mut(reading.node.0))
            .with_internal_context(|| format!("no IrNode {}", reading.node.0))?
            .input_pins_mut()
            .into_iter()
            .nth(reading.pin)
            .with_internal_context(|| {
                format!("no input {} of the IrNode {}", reading.pin, reading.node.0)
            })?
            .connect(baked)?;
    }
    Ok(())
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
    /// How far from its points what reads it reads the function, each in the scene's units
    /// (`HirAsImage::growths`); none for a reading at its points only.
    growths: Vec<OutputPin<DtyNumber>>,
    /// Each reader reading it anywhere, as a warning names it (`HirAsImage::reads_anywhere`).
    reads_anywhere: Vec<String>,
    /// What the bake is of, as its warnings name it.
    label: Option<String>,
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

    /// Whether it reads the function away from its points: a bake of it covers a region.
    fn reads_beyond_its_points(&self) -> bool {
        !self.growths.is_empty() || !self.reads_anywhere.is_empty()
    }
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
            let (growths, reads_anywhere, label) = match node {
                IrNode::AsImage(as_image) => (
                    (as_image.growths.iter())
                        .map(InputPin::<DtyNumber>::require_producer)
                        .collect::<Result<_>>()?,
                    as_image.reads_anywhere.clone(),
                    as_image.label.clone(),
                ),
                _ => (Vec::new(), Vec::new(), None),
            };
            readings.push(Reading {
                node: NodeIndex(index),
                pin: pin_index,
                function: from,
                function_type,
                read_as,
                storage: pin.root_storage().cloned(),
                growths,
                reads_anywhere,
                label,
            });
        }
    }
    Ok(readings)
}

/// The bakes inserted so far, each shared by every input reading the same function baked alike:
/// into the same type, stored in the same format, at the same resolution.
#[derive(Default)]
struct Bakes {
    inserted: HashMap<BakeKey, OutputPin<TypedAtConstruction>>,
    /// The unit's render size, found once.
    render_size: Option<OutputPin<DtyImageSize>>,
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
}

impl Bakes {
    /// What the bake of the function `reading` reads is shared by.
    fn key(&mut self, graph: &mut IrGraph, reading: &Reading) -> Result<BakeKey> {
        let source = (reading.storage.as_ref())
            .map_or(&ResolutionSource::Native, |storage| &storage.resolution);
        let resolution = self.resolution(graph, reading, source)?;
        let bake = self.bake_for(reading)?;
        Ok(BakeKey {
            function: reading.function,
            baked_type: bake.function_type().clone(),
            format: bake.stored().format(),
            resolution: resolution.address,
        })
    }

    /// The bake `reading` reads, unconnected.
    fn bake_for(&self, reading: &Reading) -> Result<HirBake> {
        let formats = StorageRequirement::formats_of(reading.storage.as_ref());
        HirBake::read_by(&reading.function_type, &reading.read_as, formats)
    }

    /// The image of the function `reading` reads, baked for it as `key` says, over the union of
    /// the regions `sharing` - every reading of that bake - read.
    fn baked<'a>(
        &mut self,
        graph: &mut IrGraph,
        key: &BakeKey,
        reading: &Reading,
        sharing: impl Iterator<Item = &'a Reading> + Clone,
    ) -> Result<OutputPin<TypedAtConstruction>> {
        if let Some(baked) = self.inserted.get(key) {
            return Ok(baked.clone());
        }
        let mut bake = self.bake_for(reading)?;
        bake.function.connect(OutputPin::new_typed(
            reading.function,
            reading.function_type.pin_type(),
        ))?;
        let frame_size = OutputPin::<DtyImageSize>::new(key.resolution);
        if sharing.clone().any(Reading::reads_beyond_its_points) {
            let label = (sharing.clone())
                .find_map(|reading| reading.label.clone())
                .unwrap_or_else(|| "a function".to_owned());
            let mut region = HirBakeRegion::new(label);
            region.frame_size.connect(frame_size);
            for reading in sharing {
                for growth in &reading.growths {
                    region.add_growth(*growth);
                }
                region
                    .reads_anywhere
                    .extend(reading.reads_anywhere.iter().cloned());
            }
            let region = graph.add_node(region);
            bake.resolution.connect(region.size);
            bake.set_region(region.min, region.max);
        } else {
            bake.resolution.connect(frame_size);
        }
        let baked = graph.add_node(bake)?;
        self.inserted.insert(key.clone(), baked.clone());
        Ok(baked)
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
            ResolutionSource::Native | ResolutionSource::RenderSize => self.render_size(graph),
            ResolutionSource::FromInput(slot) => {
                let node = (graph.nodes.get(reading.node.0))
                    .with_internal_context(|| format!("no IrNode {}", reading.node.0))?;
                let from =
                    (node.input_pin_view(slot.as_str())?.from()).with_internal_context(|| {
                        format!("the resolution comes from the input `{slot}`, which nothing feeds")
                    })?;
                Ok(OutputPin::new(from))
            }
            ResolutionSource::HostFootprint => {
                if let Some(size) = &self.host_footprint_size {
                    return Ok(*size);
                }
                let mut size = HirReferenceFrameSize::new();
                size.render_size.connect(self.render_size(graph)?);
                let size = graph.add_node(size)?;
                self.host_footprint_size = Some(size);
                Ok(size)
            }
        }
    }

    /// The unit's render size: the parameter playing it, which a graph reading a function as data
    /// declares (`HirGraph::add_node`).
    fn render_size(&mut self, graph: &IrGraph) -> Result<OutputPin<DtyImageSize>> {
        if let Some(size) = &self.render_size {
            return Ok(*size);
        }
        let role = InheritedRole::render_size();
        let size = (graph.nodes.iter().enumerate())
            .find_map(|(index, node)| match node {
                IrNode::Parameter(parameter)
                    if parameter.role.as_ref().and_then(Role::inherited) == Some(&role) =>
                {
                    Some(OutputPin::new(OutputPinAddress {
                        node: NodeIndex(index),
                        output: 0,
                    }))
                }
                _ => None,
            })
            .internal_context(
                "a function is baked at the render size, which the unit does not take",
            )?;
        self.render_size = Some(size);
        Ok(size)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compile::expand;
    use crate::gpu_helpers::{HirFullscreenPass, HirInitialColorAttachment, TextureReads};
    use crate::hir_graph::HirGraph;
    use crate::ir::{
        HirAsImage, HirConstant, HirValueFunction, verify_value_functions_stay_in_their_unit,
    };
    use crate::test_utils::{function_of_one, image_function, image_function_type};
    use crate::wgsl_composer::CodeEnvironment;
    use slots::prelude::{ColorValue, ImageSizeValue, NumberValue};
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
        let attachment =
            {
                let mut attachment = HirInitialColorAttachment::new(stored);
                attachment
                    .size
                    .connect(graph.add_node(HirConstant::new(ImageSizeValue(
                        ImageSize::new_clamped(8, 8),
                    ))));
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
        let mut expanded = expand(Box::new(graph)).unwrap();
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
        let mut expanded = expand(Box::new(graph)).unwrap();
        let other = expanded.add_node(super::tests::red());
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
        let red = graph.add_node(red());
        let storage = StorageRequirement {
            formats: StorageFormats::Sampled(SampleType::Float { filterable: true }),
            resolution: ResolutionSource::FromInput(SlotId::new("resolution").unwrap()),
        };
        let mut image =
            HirAsImage::new(DataType::COLOR_IMAGE, AcceptedEncodings::Any, storage).unwrap();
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
        let red = graph.add_node(red());
        let size = graph.add_node(HirConstant::new(ImageSizeValue(ImageSize::new_clamped(
            8, 4,
        ))));
        let storage = StorageRequirement {
            formats: StorageFormats::Sampled(SampleType::Float { filterable: true }),
            resolution: ResolutionSource::FromInput(SlotId::new("resolution").unwrap()),
        };
        let mut image =
            HirAsImage::new(DataType::COLOR_IMAGE, AcceptedEncodings::Any, storage).unwrap();
        image.image.connect(red).unwrap();
        image.resolution.as_mut().unwrap().connect(size);
        let image = graph.add_node(image);
        graph.set_output(image);
        insert_bakes(&mut graph).unwrap();
        let read_by_the_bake = (graph.nodes.iter())
            .filter(|node| !matches!(node, IrNode::AsImage(_)))
            .flat_map(|node| node.input_pins())
            .any(|pin| pin.from() == Some(size.address));
        assert!(read_by_the_bake);
    }

    /// An image of `function` at the size `size` gives, read as far as each of `growths` from its
    /// points and anywhere by each of `anywhere`, the graph's output.
    fn read_beyond_its_points(
        graph: &mut IrGraph,
        function: OutputPin<TypedAtConstruction>,
        size: OutputPin<DtyImageSize>,
        growths: &[f64],
        anywhere: &[&str],
    ) -> OutputPin<TypedAtConstruction> {
        let storage = StorageRequirement {
            formats: StorageFormats::Sampled(SampleType::Float { filterable: true }),
            resolution: ResolutionSource::FromInput(SlotId::new("resolution").unwrap()),
        };
        let mut image =
            HirAsImage::new(DataType::COLOR_IMAGE, AcceptedEncodings::Any, storage).unwrap();
        image.image.connect(function).unwrap();
        image.resolution.as_mut().unwrap().connect(size);
        for growth in growths {
            image.add_growth(graph.add_node(HirConstant::new(NumberValue(*growth))));
        }
        image.reads_anywhere = anywhere.iter().map(|reader| (*reader).to_owned()).collect();
        graph.add_node(image)
    }

    /// The regions of the bakes of `graph`: how many growths and readers anywhere each has.
    fn regions(graph: &IrGraph) -> Vec<(usize, usize)> {
        (graph.nodes.iter())
            .filter_map(|node| match node {
                IrNode::BakeRegion(region) => {
                    Some((region.growths.len(), region.reads_anywhere.len()))
                }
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
        let red = graph.add_node(red());
        let size = eight_by_four(&mut graph);
        let image = read_beyond_its_points(&mut graph, red, size, &[], &[]);
        graph.set_output(image);
        insert_bakes(&mut graph).unwrap();
        assert!(regions(&graph).is_empty());
    }

    /// Read away from its points by two readers, one bake covers the union of how far each reads,
    /// and one reading it anywhere is warned of.
    #[test]
    fn a_bake_read_away_from_its_points_covers_the_union_of_its_readings() {
        let mut graph = IrGraph::new();
        let red = graph.add_node(red());
        let size = eight_by_four(&mut graph);
        let near = read_beyond_its_points(&mut graph, red.clone(), size, &[0.1], &[]);
        let far = read_beyond_its_points(&mut graph, red, size, &[0.5], &["a reader"]);
        graph.add_output("near", near);
        graph.add_output("far", far);
        insert_bakes(&mut graph).unwrap();
        assert_eq!(regions(&graph), vec![(2, 1)]);
    }

    /// Read anywhere and nowhere else, a bake covers the frame, its reader warned of.
    #[test]
    fn a_bake_read_anywhere_covers_the_frame_and_warns() {
        let mut graph = IrGraph::new();
        let red = graph.add_node(red());
        let size = eight_by_four(&mut graph);
        let image = read_beyond_its_points(&mut graph, red, size, &[], &["a reader"]);
        graph.set_output(image);
        insert_bakes(&mut graph).unwrap();
        assert_eq!(regions(&graph), vec![(0, 1)]);
    }
}
