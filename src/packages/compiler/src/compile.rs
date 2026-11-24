//! The compiler's entry points, and the signature check a gated container's
//! body goes through. A scene format hands out a graph and never compiles it
//! (`258-Scenes Hand Out a Graph.md`).

use crate::data_graph::{DataGraph, DataNode, ErasedDataNode};
use crate::encodings::{image_conversion, insert_conversions};
use crate::ir::{DtnConvertImage, IrGraph, codegen};
use crate::pin::{OutputPin, TypedAtConstruction, connects};
use runtime::operations::prelude::{
    DataType, DtyImageEncoding, InterpolationFilter, Module, ResizeBehaviour, ResizePlacement,
};
use slots::{
    AcceptedRange, Accepts, AlphaEncoding, AlphaRemoval, ClampReason, ColorAccepts, ColorLosses,
    ColorParts, ColorSpace, InheritedRole, NormalizedWidth, Part, RadianceToColor, Shape,
    SimpleType, SlotType,
};
use tasks::TaskContext;
use utils::{Error, OptionExt, Result, internal_error, unsupported_error};

/// What a driver renders, compiled: `root` through [`compile_unit`], each of
/// its simple image outputs fitted, letterboxed, to the render size the
/// driver gives and converted to the encoding it asks
/// (`InheritedRole::OutputEncoding`), in one op (`DtnConvertImage::fitted`).
/// Only the root is sized: a scene placed
/// in it keeps its own size (`253-Root Fitted to the Render Size.md`).
/// Errors on a Bundle output holding an image, which is not fitted yet.
pub async fn compile_root(
    root: Box<dyn ErasedDataNode>,
    task: &TaskContext,
) -> Result<(Module, Vec<Error>)> {
    compile_unit(fitted_to_render_size(root)?, task).await
}

/// **The whole compiler**, and the only way to a module: expand `node`, insert
/// the conversions its inputs need, then codegen it into the module the
/// runtime runs, `node` its entry function, and what compiled degraded. What
/// the unit calls - a scene, a gated container's body - is a [`Callee`]
/// compiled through here too, in a task of its own, a child of `task`, and
/// linked in. What a driver renders compiles through [`compile_root`]. See
/// `222-Flat Module.md`.
///
/// [`Callee`]: crate::Callee
#[tracing::instrument(skip_all)]
pub async fn compile_unit(
    node: Box<dyn ErasedDataNode>,
    task: &TaskContext,
) -> Result<(Module, Vec<Error>)> {
    compile_expanded(expand(node)?, task).await
}

/// What a gated container passes its body and reads back from it.
#[derive(Debug, Clone)]
pub(crate) struct BodySignature {
    /// Before the parameters playing inherited roles, which the container
    /// forwards.
    pub(crate) parameters: Vec<DataType>,
    pub(crate) outputs: Vec<BodyOutput>,
}

/// An output a container reads back from its body.
#[derive(Debug, Clone)]
pub(crate) struct BodyOutput {
    pub(crate) data_type: DataType,
    /// What reads an image output not plugging into `data_type`, converted
    /// in the body as before an input accepting it (`GraphOutput::accepts`).
    /// `None`: it must plug.
    pub(crate) accepts: Option<Accepts>,
}

impl BodySignature {
    /// Each output read as it is, plugging into what it is read as.
    pub(crate) fn plugged(parameters: Vec<DataType>, outputs: Vec<DataType>) -> Self {
        Self {
            parameters,
            outputs: (outputs.into_iter())
                .map(|data_type| BodyOutput {
                    data_type,
                    accepts: None,
                })
                .collect(),
        }
    }
}

/// A gated container's body compiled as [`compile_unit`] does, each output
/// what its container reads (`verify_signature`): one not plugging into it
/// is converted in the body, read through its `accepts`.
pub(crate) async fn compile_body(
    node: Box<dyn ErasedDataNode>,
    outputs: &[BodyOutput],
    task: &TaskContext,
) -> Result<(Module, Vec<Error>)> {
    let mut graph = expand(node)?;
    for (output, read) in graph.outputs.iter_mut().zip(outputs) {
        if let Some(accepts) = &read.accepts
            && !output.data_type.plugs_into(&read.data_type)
        {
            output.accepts = Some(accepts.clone());
            // `insert_conversions` converts it to the type it now declares.
            output.data_type = read.data_type.clone();
        }
    }
    compile_expanded(graph, task).await
}

/// Whether an image output of `produced`, read through `accepts` by an
/// input named `name`, is converted into an image of `read_as`: its kind a
/// colour, its wrappers kept, the kind `accepts` converts it to
/// `read_as`'s.
fn converts_into(produced: &DataType, read_as: &DataType, accepts: &Accepts, name: &str) -> bool {
    let image = |data_type: &DataType| {
        data_type
            .as_slot()
            .and_then(SlotType::as_simple)
            .filter(|simple| simple.shape() == Shape::Image)
            .cloned()
    };
    let (Some(produced), Some(read_as)) = (image(produced), image(read_as)) else {
        return false;
    };
    produced.kind().is_color()
        && produced.wrappers().optional == read_as.wrappers().optional
        && image_conversion(produced.kind(), accepts, name, None)
            .ok()
            .flatten()
            .is_some_and(|conversion| conversion.target.kind() == *read_as.kind())
}

/// [`compile_unit`] past the expansion: every pass between it and codegen
/// runs here, so no graph reaches codegen without them.
pub(crate) async fn compile_expanded(
    mut graph: IrGraph,
    task: &TaskContext,
) -> Result<(Module, Vec<Error>)> {
    let mut warnings = insert_conversions(&mut graph)?;
    let (module, codegen_warnings) = codegen(graph, task).await?;
    warnings.extend(codegen_warnings);
    Ok((module, warnings))
}

/// `root`, each image it outputs fitted to the render size, its own inputs
/// still the first parameters, in order.
fn fitted_to_render_size(mut root: Box<dyn ErasedDataNode>) -> Result<Box<dyn ErasedDataNode>> {
    let is_image = |data_type: &DataType| connects(data_type, &DataType::ANY_IMAGE);
    let specs = root.output_pin_specs();
    // TODO(Slots) split a Bundle output by member and fit each image.
    if let Some(bundle) = specs
        .iter()
        .find(|output| holds_an_image_in_a_bundle(&output.data_type))
    {
        return Err(unsupported_error!(
            "rendering the Bundle output `{}`, which holds an image",
            bundle.name
        ));
    }
    if !specs.iter().any(|output| is_image(&output.data_type)) {
        return Ok(root);
    }
    let mut graph = DataGraph::new();
    for pin in root.input_pins_mut() {
        if pin.from().is_none() && !pin.is_inherited() {
            graph.forward_input(pin)?;
        }
    }
    let outputs = graph.add_erased_node(root);
    for (name, output) in outputs.iter() {
        if is_image(&output.data_type()) {
            let fitted = fitted_and_encoded(&mut graph, output.clone(), name)?;
            graph.add_output(name, fitted);
        } else {
            graph.add_output(name, output.clone());
        }
    }
    Ok(Box::new(graph))
}

/// A Bundle with an image among its leaves.
fn holds_an_image_in_a_bundle(data_type: &DataType) -> bool {
    match data_type.as_slot() {
        Some(slot_type @ SlotType::Bundle { .. }) => slot_type
            .leaf_types()
            .iter()
            .any(|leaf| leaf.shape() == Shape::Image),
        Some(SlotType::Simple(_)) | None => false,
    }
}

/// `image`, the output `name`, fitted to the render size, in the encoding
/// its driver asks: a conversion alone when it already has that size,
/// nothing when it is in that encoding too. What that encoding can't hold
/// is lost as a sink reading it would (`display_sink`, through
/// `image_conversion`): an image declared `Radiance` is tonemapped where
/// its driver asks a `Color`, a `Color` never is.
fn fitted_and_encoded(
    graph: &mut DataGraph,
    image: OutputPin<TypedAtConstruction>,
    name: &str,
) -> Result<OutputPin<TypedAtConstruction>> {
    let data_type = image.data_type();
    let declared_kind = data_type
        .as_slot()
        .and_then(SlotType::as_simple)
        .map(SimpleType::kind)
        .with_internal_context(|| format!("the output `{name}` is a {data_type:?}"))?;
    // Its encoding is known only once expanded: the driver's is asked at
    // each render.
    let losses = image_conversion(declared_kind, &display_sink(), name, None)?
        .map_or(ColorLosses::default(), |conversion| conversion.losses);
    let output_encoding = graph
        .role_parameter(&InheritedRole::OutputEncoding)
        .try_typed::<DtyImageEncoding>()?;
    let mut fitted = DtnConvertImage::fitted(
        graph.render_size(),
        ResizeBehaviour {
            placement: ResizePlacement::Fit,
            filter: InterpolationFilter::Linear,
        },
    );
    fitted.label = Some("Fit to the render size".into());
    fitted.losses = losses;
    fitted.image.connect(image)?;
    fitted.target.connect(output_encoding);
    Ok(graph.add_node(fitted))
}

/// What a driver showing or saving the root's image reads: a `Color` in
/// [0, 1], its clamp what it shows (`ClampReason::Display`), `Radiance`
/// tonemapped. A driver asking `Radiance` (an extended-range window) gets
/// it as it is: the tonemap applies only into a `Color`
/// (`TexelSteps::between`).
fn display_sink() -> Accepts {
    Accepts::Color(ColorAccepts {
        color: Some(ColorParts {
            spaces: Part::List(vec![ColorSpace::Srgb, ColorSpace::LinearSrgb]),
            alphas: Part::List(vec![
                AlphaEncoding::Premultiplied,
                AlphaEncoding::Straight,
                AlphaEncoding::Opaque,
            ]),
            widths: Part::List(vec![NormalizedWidth::U8, NormalizedWidth::F16]),
            range: AcceptedRange::InRange(ClampReason::Display),
        }),
        radiance: None,
        alpha_removal: AlphaRemoval::default(),
        radiance_to_color: RadianceToColor::default(),
    })
}

/// The expand phase alone: `node` into a fresh `IrGraph`, its outputs wired
/// to the graph's, for inspecting the graph before codegen.
#[tracing::instrument(skip_all)]
pub fn expand(node: Box<dyn ErasedDataNode>) -> Result<IrGraph> {
    let mut graph = IrGraph::new();
    let outputs = node.expand_into_dyn(&mut graph)?;
    for (name, output) in outputs.iter() {
        graph.add_output(name, output.clone());
    }
    Ok(graph)
}

/// Verify a gated container's body against the signature the container needs:
/// its declared input pins are the unit's *parameters* (the container feeds one
/// per call, so they are legitimately unconnected - anything else unconnected is
/// a codegen error): ones `parameters` plug into, then ones playing an
/// inherited role, which the container forwards. Its outputs are what the
/// container reads back, each plugging into the one of `outputs` it gives -
/// an image of `Color` where one of `Radiance` is read - or converted into
/// it through its `accepts` (`compile_body`).
pub(crate) fn verify_signature(node: &dyn DataNode, signature: &BodySignature) -> Result<()> {
    let BodySignature {
        parameters,
        outputs,
    } = signature;
    let pins = node.input_pins();
    let actual_parameters: Vec<DataType> = pins
        .iter()
        .take(parameters.len())
        .map(|pin| pin.data_type())
        .collect();
    let plug_into = |produced: &[DataType], expected: &[DataType]| {
        produced.len() == expected.len()
            && produced
                .iter()
                .zip(expected)
                .all(|(produced, expected)| produced.plugs_into(expected))
    };
    if !plug_into(parameters, &actual_parameters) {
        return Err(internal_error!(
            "this container needs a body taking {parameters:?}, but the DataNode it holds takes {actual_parameters:?}"
        ));
    }
    for pin in pins.iter().skip(parameters.len()) {
        if !pin.is_inherited() {
            return Err(internal_error!(
                "this container needs a body taking {parameters:?}, but the DataNode it holds also takes '{}'",
                pin.name()
            ));
        }
    }
    let actual_outputs = node.output_pin_specs();
    let outputs_fit = actual_outputs.len() == outputs.len()
        && actual_outputs.iter().zip(outputs).all(|(produced, read)| {
            produced.data_type.plugs_into(&read.data_type)
                || read.accepts.as_ref().is_some_and(|accepts| {
                    converts_into(&produced.data_type, &read.data_type, accepts, &produced.name)
                })
        });
    if !outputs_fit {
        let read: Vec<&DataType> = outputs.iter().map(|output| &output.data_type).collect();
        let returned: Vec<&DataType> = actual_outputs.iter().map(|spec| &spec.data_type).collect();
        return Err(internal_error!(
            "this container needs a body returning {read:?}, but the DataNode it holds returns {returned:?}"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image::flat_color_image;
    use crate::ir::{DtnBundle, DtnConstant, DtnFlatColorImage, DtnUninitializedImage};
    use crate::pin::{NodeIndex, OutputPinAddress};
    use crate::test_utils::compile_blocking;
    use runtime::operations::prelude::{DtyColor, DtyColorImage, DtyNumber, Operation};
    use slots::prelude::{ColorValue, ImageSizeValue, NumberValue};
    use slots::{Bundle, Encoding, FloatWidth, InheritedRole, Member, RadianceUnit, Role, SlotId};
    use utils::ImageSize;

    /// An image root of its own size is fitted to the render size its
    /// driver gives: it reads it, into a fitted conversion.
    #[test]
    fn an_image_root_is_fitted_to_the_render_size() {
        let unfitted = compile_blocking(Box::new(fixed_size_image())).unwrap();
        assert!(!reads_the_render_size(&unfitted));
        let fitted = fitted_to_render_size(Box::new(fixed_size_image())).unwrap();
        let module = compile_blocking(fitted).unwrap();
        assert!(reads_the_render_size(&module));
        assert!(
            module
                .entry_function()
                .code.operations
                .iter()
                .any(|operation| matches!(operation, Operation::ConvertImage(convert) if convert.fitted.is_some()))
        );
    }

    /// Each image a root outputs is fitted, a value beside them left as it is.
    #[test]
    fn each_image_output_of_a_root_is_fitted() {
        let mut graph = DataGraph::new();
        let size = graph.add_node(DtnConstant::new(ImageSizeValue(
            ImageSize::new(4, 4).unwrap(),
        )));
        let red = flat_color_image(&mut graph, size, ColorValue::new(1., 0., 0., 1.));
        let green = flat_color_image(&mut graph, size, ColorValue::new(0., 1., 0., 1.));
        let number = graph.add_node(DtnConstant::new(NumberValue(1.0)));
        graph.add_output("red", red);
        graph.add_output("number", number);
        graph.add_output("green", green);
        let module = compile_blocking(fitted_to_render_size(Box::new(graph)).unwrap()).unwrap();
        let function = module.entry_function();
        assert_eq!(function.code.outputs.len(), 3);
        let fits = function
            .code.operations
            .iter()
            .filter(|operation| matches!(operation, Operation::ConvertImage(convert) if convert.fitted.is_some()))
            .count();
        assert_eq!(fits, 2);
    }

    /// A root's own inputs are the entry function's parameters named after
    /// them, whichever of its inputs comes first - the render size is read
    /// before them here: what a driver giving them by name (a test's) finds.
    #[test]
    fn a_fitted_root_names_its_own_inputs_parameters_after_them() {
        let mut graph = DataGraph::new();
        let size = graph.render_size();
        let _ = graph.add_parameter::<DtyNumber>("amount");
        let color = graph.add_parameter::<DtyColor>("color");
        let image = {
            let mut flat_color = DtnFlatColorImage::new();
            flat_color.color.connect(color);
            flat_color.size.connect(size);
            graph.add_node(flat_color)
        };
        graph.set_output(image);
        let root = fitted_to_render_size(Box::new(graph)).unwrap();
        let module = compile_blocking(root).unwrap();
        let own: Vec<Option<&str>> = module
            .entry_function()
            .code
            .parameters
            .values()
            .filter(|parameter| !parameter.role.as_ref().is_some_and(Role::is_inherited))
            .map(|parameter| parameter.name.as_deref())
            .collect();
        // `amount`, read by nothing, is no parameter.
        assert_eq!(own, [Some("color")]);
    }

    /// A value has no size: it is left as it is, and reads no render size.
    #[test]
    fn a_value_root_is_not_fitted() {
        let mut graph = DataGraph::new();
        let number = graph.add_node(DtnConstant::new(NumberValue(1.0)));
        graph.set_output(number);
        let root = fitted_to_render_size(Box::new(graph)).unwrap();
        assert!(!reads_the_render_size(&compile_blocking(root).unwrap()));
    }

    /// An image inside a Bundle would reach its driver unfitted and in no
    /// encoding it asked for: refused until it is fitted.
    #[test]
    fn a_bundle_root_holding_an_image_is_refused() {
        let mut graph = DataGraph::new();
        let size = graph.add_node(DtnConstant::new(ImageSizeValue(
            ImageSize::new(4, 4).unwrap(),
        )));
        let red = flat_color_image(&mut graph, size, ColorValue::new(1., 0., 0., 1.));
        let image = Member {
            id: SlotId::new("image").unwrap(),
            slot_type: SlotType::RADIANCE_IMAGE,
            role: None,
        };
        let bundle = {
            let mut bundle = DtnBundle::new(Bundle::new(vec![image], false).unwrap());
            bundle.input_pin("image").unwrap().connect(red).unwrap();
            graph.add_node(bundle)
        };
        graph.set_output(bundle);
        assert!(fitted_to_render_size(Box::new(graph)).is_err());
    }

    /// The root shows an output declared `Radiance` tonemapped, as a sink
    /// reading a `Color` does; one declared a `Color` it never tonemaps.
    #[test]
    fn the_root_tonemaps_a_radiance_output_and_passes_a_color_one() {
        let shown_as = |encoding| {
            let mut graph = DataGraph::new();
            let size = graph.render_size();
            let image = {
                let mut image = DtnUninitializedImage::new(encoding).unwrap();
                image.size.connect(size);
                graph.add_node(image)
            };
            graph.set_output(image);
            let module = compile_blocking(fitted_to_render_size(Box::new(graph)).unwrap()).unwrap();
            module
                .entry_function()
                .code
                .operations
                .iter()
                .find_map(|operation| match operation {
                    Operation::ConvertImage(convert) if convert.fitted.is_some() => {
                        Some(convert.losses.radiance)
                    }
                    _ => None,
                })
                .expect("the root is fitted")
        };
        let radiance = Encoding::radiance(
            FloatWidth::F16,
            RadianceUnit::Relative,
            AlphaEncoding::Straight,
        );
        assert_eq!(shown_as(radiance), Some(RadianceToColor::Tonemap));
        assert_eq!(shown_as(Encoding::SRGB_U8_STRAIGHT), None);
    }

    /// A 4x4 red image, whatever the render size.
    fn fixed_size_image() -> DataGraph {
        let mut graph = DataGraph::new();
        let size = graph.add_node(DtnConstant::new(ImageSizeValue(
            ImageSize::new(4, 4).unwrap(),
        )));
        let image = flat_color_image(&mut graph, size, ColorValue::new(1., 0., 0., 1.));
        graph.set_output(image);
        graph
    }

    fn reads_the_render_size(module: &Module) -> bool {
        module
            .entry_function()
            .code
            .parameters
            .values()
            .any(|parameter| parameter.role == Some(Role::Inherited(InheritedRole::render_size())))
    }

    /// A container's declared signature is what separates a legitimate
    /// *parameter* (fed per call) from a wrong body: what it passes must plug
    /// into the parameters, and the outputs into what it reads back - a
    /// `Color` image where a `Radiance` one is read.
    #[test]
    fn verify_signature_checks_parameters_and_outputs() {
        // A generator: no parameters, one Image out - a switcher scene or a
        // state's argumentless seed.
        let mut generator = DataGraph::new();
        let size = generator.render_size();
        let flat_color = {
            let mut flat_color = DtnFlatColorImage::new();
            flat_color
                .color
                .connect(generator.add_node(DtnConstant::new(ColorValue::new(1., 0., 1., 1.))));
            flat_color.size.connect(size);
            generator.add_node(flat_color)
        };
        generator.set_output(flat_color);

        let verify = |node: &dyn DataNode, parameters: &[DataType], outputs: &[DataType]| {
            verify_signature(
                node,
                &BodySignature::plugged(parameters.to_vec(), outputs.to_vec()),
            )
        };
        // Its render size is a role parameter, which its container forwards.
        assert!(verify(&generator, &[], &[DataType::COLOR_IMAGE]).is_ok());
        assert!(verify(&generator, &[], &[DataType::RADIANCE_IMAGE]).is_ok());
        // Right outputs, but this container feeds a parameter the body doesn't take.
        assert!(verify(&generator, &[DataType::NUMBER_BUFFER], &[DataType::COLOR_IMAGE]).is_err());
        // Right parameters, wrong output type.
        assert!(verify(&generator, &[], &[DataType::NUMBER_BUFFER]).is_err());
    }

    /// A body's image of `Radiance` is read as a `Color` only through what
    /// accepts it, which converts it.
    #[test]
    fn a_radiance_output_is_read_as_a_color_only_through_accepts() {
        let mut generator = DataGraph::new();
        let size = generator.render_size();
        let mut image = DtnUninitializedImage::new(Encoding::radiance(
            FloatWidth::F16,
            RadianceUnit::Relative,
            AlphaEncoding::Premultiplied,
        ))
        .unwrap();
        image.size.connect(size);
        let image = generator.add_node(image);
        generator.set_output(image);
        let read_as_color = |accepts: Option<Accepts>| BodySignature {
            parameters: Vec::new(),
            outputs: vec![BodyOutput {
                data_type: DataType::COLOR_IMAGE,
                accepts,
            }],
        };
        assert!(verify_signature(&generator, &read_as_color(None)).is_err());
        let working = Accepts::Color(ColorAccepts::working(AlphaEncoding::Premultiplied));
        assert!(verify_signature(&generator, &read_as_color(Some(working))).is_ok());
    }

    /// A `DataGraph` child may only read a child added before it - a forward
    /// reference is a construction bug, not a silently-dropped edge.
    #[test]
    fn a_data_graph_child_cannot_read_a_later_node() {
        let mut graph = DataGraph::new();
        let mut flat_color = DtnFlatColorImage::new();
        // An address one past the end: no DataNode lives there yet.
        flat_color
            .size
            .connect(OutputPin::<TypedAtConstruction>::new_typed(
                OutputPinAddress::new(NodeIndex(7)),
                DataType::IMAGE_SIZE,
            ))
            .unwrap();
        graph.add_node(flat_color);

        let mut target = IrGraph::new();
        assert!(target.add_node(graph).is_err());
    }

    /// A graph output reports its producer's real data type - a Float-outputting
    /// subgraph must not pass for an Image (`try_typed` errs).
    #[test]
    fn graph_outputs_report_their_producers_data_type() {
        let mut graph = DataGraph::new();
        let constant = graph.add_node(DtnConstant::new(NumberValue(1.0)));
        graph.set_output(constant);

        assert_eq!(graph.output_pin_specs()[0].data_type, DataType::NUMBER);

        let mut parent = IrGraph::new();
        let subgraph = parent.add_node(graph).unwrap();
        let output = subgraph.output_pin().unwrap();
        assert_eq!(output.data_type(), DataType::NUMBER);
        assert!(output.try_typed::<DtyColorImage>().is_err());
        assert!(output.try_typed::<DtyNumber>().is_ok());
    }
}
