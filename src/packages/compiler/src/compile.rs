//! The compiler's entry points, and the signature check a gated container's
//! body goes through. A scene format hands out a graph and never compiles it
//! (`258-Scenes Hand Out a Graph.md`).

use crate::bakes::insert_bakes;
use crate::convert::image_read_as_function;
use crate::encodings::{image_conversion, insert_conversions};
use crate::gpu_helpers::{
    HirBake, HirColorPlot, HirPlot, is_read_as, is_shown_as_a_color_plot, is_shown_as_a_plot,
};
use crate::hir_graph::{DataOutputNode, ErasedHirNode, HirGraph, HirNode, TypedHirNode};
use crate::ir::{
    HirConvertImage, HirStored, IrGraph, ValueFunctionType, codegen,
    verify_value_functions_stay_in_their_unit,
};
use crate::pin::{
    InputPin, InputPinGroup, OutputPin, OutputPinSpec, PinType, TypedAtConstruction,
    baked_data_type,
};
use crate::{Callee, CompileDebugOptions, Compiled};
use runtime::AuthoredId;
use runtime::operations::prelude::{
    DataType, DtyImageStorage, InterpolationFilter, ResizeBehaviour, ResizePlacement,
};
use slots::{
    AcceptedEncodings, AcceptedRange, AlphaEncoding, AlphaRemoval, ClampReason, ColorAccepts,
    ColorLosses, ColorParts, ColorSpaceId, Form, GridShape, InheritedRole, LeafType, Part,
    RadianceToColor, SlotType, ValueType, ValueTypeStep,
};
use std::sync::Arc;
use tasks::TaskContext;
use utils::{OptionExt, Result, ResultExt, internal_error, unsupported_error};

/// What a driver renders, compiled: `root` through [`compile_unit`], each of its leaf image
/// outputs brought to the render size the driver gives - a colour ImageData read over the frame
/// as any reader reads it, placed where its span says and what it is outside it beyond - and
/// converted to the encoding it asks (`InheritedRole::OutputStorage`, `HirConvertImage::fitted`). A
/// ValueFunction it outputs is drawn first, at the render size: a function of one number plotted
/// (`HirPlot`), or shown as a ramp where it computes a colour (`HirColorPlot`), a single value no
/// image shows read as a colour input reads it (a number as a grey), any other baked
/// (`HirStored::at_render_size`). Only the root is sized: a scene placed in it keeps its own
/// size (`253-Root Fitted to the Render Size.md`). Errors on a Bundle output holding an ImageData,
/// which is not fitted yet, and on a ValueFunction output no image shows
/// ([`NotShownAsAnImage`]).
pub async fn compile_root(
    root: Box<dyn ErasedHirNode>,
    options: CompileDebugOptions,
    task: &TaskContext,
) -> Result<Compiled> {
    compile_unit(brought_to_render_size(root)?, options, task).await
}

/// **The whole compiler**, and the only way to an executable: build the callees `node` calls,
/// expand it, insert the conversions its inputs need, then codegen it into the executable the
/// runtime runs, `node` its entry function, and what compiled degraded. What the unit calls - a
/// scene, a gated container's body - is a [`Callee`] compiled through here too, in a task of its
/// own, a child of `task`, and linked in. What a driver renders compiles through
/// [`compile_root`]. Its compositions read `options` (`IrGraph::debug_options`), taken once by its caller; a
/// callee compiles under those it was made under. See `222-Flat Module.md`.
///
/// [`Callee`]: crate::Callee
#[tracing::instrument(skip_all)]
pub async fn compile_unit(
    node: Box<dyn ErasedHirNode>,
    options: CompileDebugOptions,
    task: &TaskContext,
) -> Result<Compiled> {
    build_callees(node.callees(), task).await?;
    compile_expanded(expand(node, options)?, task).await
}

/// Builds `callees`, all in parallel, then the callees of the HirNodes they built, one round per
/// nesting level: a call a function crosses expands its callee's built graph, specialized for the
/// code wired into it, so every callee an expansion may meet is built before it starts. A
/// callee's own build error is cached with it, for the UiNode placing it; this fails only when a
/// build could not run to its end.
pub(crate) async fn build_callees(mut callees: Vec<Callee>, task: &TaskContext) -> Result<()> {
    let mut met: Vec<Callee> = Vec::new();
    while !callees.is_empty() {
        let mut round: Vec<Callee> = Vec::new();
        for callee in callees {
            // Each state read and write holds its seed, and a scene placed twice is one callee.
            if !(met.iter().chain(&round)).any(|seen| seen.is_same(&callee)) {
                round.push(callee);
            }
        }
        let started: Vec<_> = (round.iter())
            .map(|callee| callee.start_build(task))
            .collect();
        for build in started {
            build.await?;
        }
        callees = (round.iter())
            .filter_map(|callee| callee.built()?.ok())
            .flat_map(|built| built.node.callees())
            .collect();
        met.extend(round);
    }
    Ok(())
}

/// What a gated container passes its body and reads back from it.
#[derive(Debug, Clone)]
pub(crate) struct BodySignature {
    /// Before the parameters playing inherited roles, which the container
    /// forwards. A ValueFunction among them is refused once the body is
    /// expanded (`verify_value_functions_stay_in_their_unit`).
    pub(crate) parameters: Vec<PinType>,
    pub(crate) outputs: Vec<BodyOutput>,
}

/// An output a container reads back from its body.
#[derive(Debug, Clone)]
pub(crate) struct BodyOutput {
    pub(crate) data_type: DataType,
    /// What reads an image output, which `insert_conversions` converts in
    /// the body as before an input accepting it (`GraphOutput::accepts`).
    /// `None`: it is read as it is, and must plug into `data_type`.
    pub(crate) accepts: Option<AcceptedEncodings>,
}

impl BodySignature {
    /// Each output read as it is, plugging into what it is read as.
    pub(crate) fn plugged(parameters: Vec<PinType>, outputs: Vec<DataType>) -> Self {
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
/// what its container reads (`verify_signature`): one read through an
/// `accepts` is converted in the body, where it needs to be.
pub(crate) async fn compile_body(
    node: Box<dyn ErasedHirNode>,
    outputs: &[BodyOutput],
    options: CompileDebugOptions,
    task: &TaskContext,
) -> Result<Compiled> {
    build_callees(node.callees(), task).await?;
    let mut graph = expand(node, options)?;
    for (output, read) in graph.outputs.iter_mut().zip(outputs) {
        if let Some(accepts) = &read.accepts {
            output.accepts = Some(accepts.clone());
            // `insert_conversions` converts it to the type it now declares,
            // or errs when nothing can.
            output.pin_type = read.data_type.clone().into();
        }
    }
    compile_expanded(graph, task).await
}

/// [`compile_unit`] past the expansion: every pass between it and codegen
/// runs here, so no graph reaches codegen without them.
pub(crate) async fn compile_expanded(mut graph: IrGraph, task: &TaskContext) -> Result<Compiled> {
    let mut warnings = insert_bakes(&mut graph)?;
    verify_value_functions_stay_in_their_unit(&graph)?;
    warnings.extend(insert_conversions(&mut graph)?);
    let mut bake_decisions = std::mem::take(&mut graph.bake_decisions);
    let placed: Vec<(Callee, Option<AuthoredId>)> = (graph.nodes.iter())
        .flat_map(|node| {
            let placed_by = node.placed_by();
            (node.callees().into_iter()).map(move |callee| (callee, placed_by))
        })
        .collect();
    let (executable, codegen_warnings) = codegen(graph, task).await?;
    warnings.extend(codegen_warnings);
    // Each callee compiled before the graph was lowered.
    for (callee, placed_by) in placed {
        bake_decisions.extend_placed_by(&callee.compiled()?.bake_decisions, placed_by);
    }
    Ok(Compiled {
        executable: Arc::new(executable),
        warnings,
        bake_decisions,
    })
}

/// `root`, each image output brought to the render size: a colour ImageData read over the frame
/// as any reader reads it, any other fitted - drawn first where it is a ValueFunction
/// ([`Rendered`]) - its own inputs still the first parameters, in order.
fn brought_to_render_size(mut root: Box<dyn ErasedHirNode>) -> Result<Box<dyn ErasedHirNode>> {
    let rendered = (root.output_pin_specs().iter())
        .map(|spec| Rendered::of(&spec.name, &spec.pin_type))
        .collect::<Result<Vec<_>>>()?;
    if rendered
        .iter()
        .all(|output| matches!(output, Rendered::AsIs))
    {
        return Ok(root);
    }
    let mut graph = HirGraph::new();
    for pin in root.input_pins_mut() {
        if pin.from().is_none() && !pin.is_inherited() {
            graph.forward_input(pin)?;
        }
    }
    let outputs = graph.add_erased_node(root);
    for ((name, output), rendered) in outputs.iter().zip(rendered) {
        let rendered = match rendered {
            Rendered::Drawn(drawing) => {
                let drawn = (drawing.draw)(&mut graph, output.clone())?;
                fitted_and_encoded(&mut graph, drawn, name)?
            }
            Rendered::Baked(image_type) => {
                let baked = {
                    let mut baked = HirStored::at_render_size(image_type)?;
                    baked.image.connect(output.clone())?;
                    graph.add_node(baked)
                };
                fitted_and_encoded(&mut graph, baked, name)?
            }
            Rendered::ReadOverTheFrame(function_type) => {
                // TODO(Perf) two passes where one would do: the bake could write straight into
                // the output's storage, known only at runtime, so `fitted_and_encoded`'s same-size
                // conversion goes; and an image already at the render size spanning the frame,
                // read 1:1, needs no bake at all (a choice at runtime, its size and span unknown
                // here).
                let over_the_frame = {
                    let mut bake = HirBake::new(function_type)?;
                    bake.label = Some("The image over the frame".into());
                    bake.function.connect(output.clone())?;
                    graph.add_node(bake)
                };
                fitted_and_encoded(&mut graph, over_the_frame, name)?
            }
            Rendered::Fitted => fitted_and_encoded(&mut graph, output.clone(), name)?,
            Rendered::AsIs => output.clone(),
        };
        graph.add_output(name, rendered);
    }
    Ok(Box::new(graph))
}

/// The data type the root's output `spec` has once rendered, before it is brought to the render
/// size: a ValueFunction plotted, as a ramp or baked, a colour ImageData read over the frame.
/// Errors as [`compile_root`] does on what the root cannot render.
pub fn rendered_output_type(spec: &OutputPinSpec) -> Result<DataType> {
    match Rendered::of(&spec.name, &spec.pin_type)? {
        Rendered::Drawn(drawing) => Ok(drawing.data_type),
        Rendered::Baked(image_type) => Ok(image_type),
        Rendered::ReadOverTheFrame(function_type) => Ok(HirBake::new(function_type)?.data_type()),
        Rendered::Fitted | Rendered::AsIs => spec.pin_type.data().cloned(),
    }
}

/// The attachment of the error refusing to render a function of a value no image shows yet (a
/// vector field, a position), or of a 3D position: a gap of the root, not of what it computes.
#[derive(Debug)]
pub struct NotShownAsAnImage;

/// How the root renders one of its outputs.
enum Rendered {
    /// A ValueFunction drawn into an image, then fitted: plotted or shown as a ramp at the render
    /// size.
    Drawn(Drawing),
    /// A ValueFunction baked into an image of this type at the render size, then fitted.
    Baked(DataType),
    /// A colour ImageData read as a function of the point over the render frame, as any reader
    /// of it reads it: placed where its span says, what it is outside it filling the rest
    /// (`356-Root Read Over the Frame.md`).
    ReadOverTheFrame(ValueFunctionType),
    /// An ImageData of anything else, or of a type known only at runtime, fitted.
    // TODO(Compiler) read every ImageData over the frame, once a function of a point reads one
    // of numbers or depths.
    Fitted,
    AsIs,
}

/// What draws a ValueFunction output into an image: the type of that image, and what adds the
/// HirNode drawing the function it is given.
struct Drawing {
    data_type: DataType,
    #[expect(
        clippy::type_complexity,
        reason = "a one-shot callback, named by its field"
    )]
    draw: Box<
        dyn FnOnce(
            &mut HirGraph,
            OutputPin<TypedAtConstruction>,
        ) -> Result<OutputPin<TypedAtConstruction>>,
    >,
}

impl Drawing {
    /// `node` drawing the function plugged into its pin `function`.
    fn of<N>(mut node: N, function: fn(&mut N) -> &mut InputPin<TypedAtConstruction>) -> Self
    where
        N: TypedHirNode<Outputs = Result<OutputPin<TypedAtConstruction>>>
            + DataOutputNode
            + Clone
            + 'static,
    {
        Self {
            data_type: node.data_type(),
            draw: Box::new(move |graph, drawn| {
                function(&mut node).connect(drawn)?;
                Ok(graph.add_node(node))
            }),
        }
    }
}

impl Rendered {
    /// How the root renders an output of `pin_type`: a function of one number plotted, or shown
    /// as a ramp where it computes a colour; a single value a colour input reads - a number -
    /// shown as the colour it reads, a grey. Errors on any other ValueFunction - of a 3D position,
    /// of a parameter no grid holds, of a value no ImageFunction shows, a distance of no 2D
    /// position - and on a Bundle holding an ImageData.
    fn of(name: &str, pin_type: &PinType) -> Result<Self> {
        match pin_type {
            PinType::ValueFunction(function_type) if is_shown_as_a_plot(function_type) => {
                let plot = HirPlot::new(function_type.clone())?;
                Ok(Rendered::Drawn(Drawing::of(plot, |plot| &mut plot.function)))
            }
            PinType::ValueFunction(function_type) if is_shown_as_a_color_plot(function_type) => {
                let ramp = HirColorPlot::new(function_type.clone())?;
                Ok(Rendered::Drawn(Drawing::of(ramp, |ramp| &mut ramp.function)))
            }
            // TODO(Editor) show a 3D shape through a default renderer, as Base Renderer draws it.
            PinType::ValueFunction(function_type)
                if function_type.form.is_function_of_a_position_3d() =>
            {
                Err(unsupported_error!(
                    "showing the output `{name}`, a {} of a 3D position, on its own: for now only a renderer shows one",
                    function_type.pin_type()
                )
                .fix("wire it into a renderer")
                .attach(NotShownAsAnImage))
            }
            // A shape is shown drawn, as a colour, a number as a grey; a constant function fills
            // the ImageData.
            PinType::ValueFunction(function_type) => {
                let value_type = function_type.encoding.value_type();
                let is_drawn =
                    ValueTypeStep::between(&value_type, &function_type.form, &ValueType::Color)
                        == Some(ValueTypeStep::Drawn);
                // Only a function of a 2D position is drawn: a distance alone is no shape.
                if value_type == ValueType::SignedDistance && !is_drawn {
                    return Err(unsupported_error!(
                        "showing the output `{name}`, a {}: a distance is shown drawn, as a function of a 2D position",
                        function_type.pin_type()
                    )
                    .attach(NotShownAsAnImage));
                }
                if !is_read_as(&function_type.encoding, ValueType::Color)? {
                    return Err(unsupported_error!(
                        "showing the output `{name}`, a {} computed by a function: only colours, shapes and functions of one number are shown yet",
                        function_type.pin_type()
                    )
                    .attach(NotShownAsAnImage));
                }
                // The question the bake asks: a function with no grid of values can't be baked.
                if matches!(function_type.form, Form::Function { .. })
                    && GridShape::of_function(&function_type.form).is_none()
                {
                    return Err(unsupported_error!(
                        "showing the output `{name}`, a {}: only functions of a 2D position or of one number are shown yet",
                        function_type.pin_type()
                    )
                    .attach(NotShownAsAnImage));
                }
                let image_type = baked_data_type(function_type, &DataType::ANY_IMAGE)
                    .with_context(|| format!("rendering the output `{name}`"))?;
                Ok(Rendered::Baked(image_type))
            }
            // TODO(Slots) split a Bundle output by member and fit each ImageData.
            PinType::Data(data_type) if holds_image_data_in_a_bundle(data_type) => Err(
                unsupported_error!("rendering the Bundle output `{name}`, which holds an image"),
            ),
            PinType::Data(data_type)
                if pin_type
                    .connection_into(&DataType::ANY_IMAGE.into())
                    .is_some() =>
            {
                Ok(function_type_over_the_frame(data_type)?
                    .map_or(Rendered::Fitted, Rendered::ReadOverTheFrame))
            }
            PinType::Data(_) => Ok(Rendered::AsIs),
        }
    }
}

/// The function a colour ImageData of `data_type` is read as over the frame, as code reads one
/// (`image_read_as_function`); `None` for an ImageData of anything else, or of a type known only
/// at runtime.
fn function_type_over_the_frame(data_type: &DataType) -> Result<Option<ValueFunctionType>> {
    let Some(leaf) = data_type.as_slot().and_then(SlotType::as_leaf) else {
        return Ok(None);
    };
    match leaf.value_type() {
        // With alpha even where the image has none: past its extent it is what its span says,
        // transparent unless told otherwise.
        ValueType::Color | ValueType::Radiance => {
            image_read_as_function(&leaf.clone().with_alpha()).map(Some)
        }
        _ => Ok(None),
    }
}

/// A Bundle with an ImageData among its leaves.
fn holds_image_data_in_a_bundle(data_type: &DataType) -> bool {
    match data_type.as_slot() {
        Some(slot_type @ SlotType::Bundle { .. }) => slot_type
            .leaf_types()
            .iter()
            .any(|leaf| leaf.is_function_of_a_position_2d()),
        Some(SlotType::Leaf(_)) | None => false,
    }
}

/// `image`, the output `name`, fitted to the render size, in the encoding
/// its driver asks: a conversion alone when it already has that size,
/// nothing when it is in that encoding too. What that encoding can't hold
/// is lost as a sink reading it would (`display_sink`, through
/// `image_conversion`): an image declared `Radiance` is tonemapped where
/// its driver asks a `Color`, a `Color` never is.
fn fitted_and_encoded(
    graph: &mut HirGraph,
    image: OutputPin<TypedAtConstruction>,
    name: &str,
) -> Result<OutputPin<TypedAtConstruction>> {
    let pin_type = image.pin_type();
    let declared_kind = (pin_type.as_data_slot())
        .and_then(SlotType::as_leaf)
        .map(LeafType::value_type)
        .with_internal_context(|| format!("the output `{name}` is a {pin_type}"))?;
    // Its encoding is known only once expanded: the driver's is asked at
    // each render.
    let losses = image_conversion(declared_kind, &display_sink(), None, name, None)?
        .map_or(ColorLosses::default(), |conversion| conversion.losses);
    let output_storage = graph
        .role_parameter(&InheritedRole::OutputStorage)
        .try_typed::<DtyImageStorage>()?;
    let mut fitted = HirConvertImage::fitted(
        graph.render_size(),
        ResizeBehaviour {
            placement: ResizePlacement::Fit,
            filter: InterpolationFilter::Linear,
        },
    );
    fitted.label = Some("Fit to the render size".into());
    fitted.losses = losses;
    fitted.image.connect(image)?;
    fitted.target.connect(output_storage);
    Ok(graph.add_node(fitted))
}

/// What a driver showing or saving the root's image reads: a `Color` in
/// [0, 1], its clamp what it shows (`ClampReason::Display`), `Radiance`
/// tonemapped. A driver asking `Radiance` (an extended-range window) gets
/// it as it is: the tonemap applies only into a `Color`
/// (`TexelSteps::between`).
fn display_sink() -> AcceptedEncodings {
    AcceptedEncodings::Color(ColorAccepts {
        color: Some(ColorParts {
            spaces: Part::List(vec![ColorSpaceId::Srgb, ColorSpaceId::LinearSrgb]),
            alphas: Part::List(vec![
                AlphaEncoding::Premultiplied,
                AlphaEncoding::Straight,
                AlphaEncoding::Opaque,
            ]),
            range: AcceptedRange::InRange(ClampReason::Display),
        }),
        radiance: None,
        alpha_removal: AlphaRemoval::default(),
        radiance_to_color: RadianceToColor::default(),
    })
}

/// The expand phase alone: `node` into a fresh `IrGraph`, its outputs wired to the graph's. Every
/// callee a function crosses the call of is built already ([`build_callees`]).
#[tracing::instrument(skip_all)]
pub(crate) fn expand(
    node: Box<dyn ErasedHirNode>,
    options: CompileDebugOptions,
) -> Result<IrGraph> {
    let mut graph = IrGraph::new();
    graph.debug_options = options;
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
/// an image of `Color` where one of `Radiance` is read - unless read through
/// its `accepts`, which `compile_body` converts it to.
pub(crate) fn verify_signature(node: &dyn HirNode, signature: &BodySignature) -> Result<()> {
    let BodySignature {
        parameters,
        outputs,
    } = signature;
    let pins = node.input_pins();
    let actual_parameters: Vec<PinType> = pins
        .iter()
        .take(parameters.len())
        .map(|pin| pin.pin_type())
        .collect();
    let parameters_connect_as_is = parameters.len() == actual_parameters.len()
        && (parameters.iter().zip(&actual_parameters))
            .all(|(produced, expected)| produced.connects_as_is(expected));
    if !parameters_connect_as_is {
        return Err(internal_error!(
            "this container needs a body taking {parameters:?}, but the HirNode it holds takes {actual_parameters:?}"
        ));
    }
    for pin in pins.iter().skip(parameters.len()) {
        if !pin.is_inherited() {
            return Err(internal_error!(
                "this container needs a body taking {parameters:?}, but the HirNode it holds also takes '{}'",
                pin.name()
            ));
        }
    }
    let actual_outputs = node.output_pin_specs();
    // What can't be converted into what it is read as, `insert_conversions`
    // refuses.
    let outputs_fit = actual_outputs.len() == outputs.len()
        && actual_outputs.iter().zip(outputs).all(|(produced, read)| {
            read.accepts.is_some()
                || (produced.pin_type).connects_as_is(&PinType::Data(read.data_type.clone()))
        });
    if !outputs_fit {
        let read: Vec<&DataType> = outputs.iter().map(|output| &output.data_type).collect();
        let returned: Vec<&PinType> = actual_outputs.iter().map(|spec| &spec.pin_type).collect();
        return Err(internal_error!(
            "this container needs a body returning {read:?}, but the HirNode it holds returns {returned:?}"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image::flat_color_image;
    use crate::ir::{HirBundle, HirConstant, HirFlatColorImage, HirUninitializedImage};
    use crate::pin::{NodeIndex, OutputPinAddress};
    use crate::test_utils::{compile_blocking, function_of_one, radiance_f16, reads_role};
    use runtime::operations::prelude::{DtyColor, DtyColorImage, DtyNumber, Executable, Operation};
    use slots::prelude::{ColorValue, ImageSizeValue, NumberValue};
    use slots::{Bundle, Encoding, InheritedRole, Member, Role, SlotId, Stored};
    use utils::ImageSize;

    /// An image root of its own size is fitted to the render size its
    /// driver gives: it reads it, into a fitted conversion.
    #[test]
    fn an_image_root_is_fitted_to_the_render_size() {
        let unfitted = compile_blocking(Box::new(fixed_size_image())).unwrap();
        assert!(!reads_the_render_size(&unfitted));
        let fitted = brought_to_render_size(Box::new(fixed_size_image())).unwrap();
        let executable = compile_blocking(fitted).unwrap();
        assert!(reads_the_render_size(&executable));
        assert!(
            executable
                .entry_function()
                .code.operations
                .iter()
                .any(|operation| matches!(operation, Operation::ConvertImage(convert) if convert.fitted.is_some()))
        );
    }

    /// Each image a root outputs is fitted, a value beside them left as it is.
    #[test]
    fn each_image_output_of_a_root_is_fitted() {
        let mut graph = HirGraph::new();
        let size = graph.add_node(HirConstant::new(ImageSizeValue(
            ImageSize::new(4, 4).unwrap(),
        )));
        let red = flat_color_image(&mut graph, size, ColorValue::new(1., 0., 0., 1.));
        let green = flat_color_image(&mut graph, size, ColorValue::new(0., 1., 0., 1.));
        let number = graph.add_node(HirConstant::new(NumberValue(1.0)));
        graph.add_output("red", red);
        graph.add_output("number", number);
        graph.add_output("green", green);
        let executable =
            compile_blocking(brought_to_render_size(Box::new(graph)).unwrap()).unwrap();
        let function = executable.entry_function();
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
        let mut graph = HirGraph::new();
        let size = graph.render_size();
        let _ = graph.add_parameter::<DtyNumber>("amount");
        let color = graph.add_parameter::<DtyColor>("color");
        let image = {
            let mut flat_color = HirFlatColorImage::new();
            flat_color.color.connect(color);
            flat_color.size.connect(size);
            graph.add_node(flat_color)
        };
        graph.set_output(image);
        let root = brought_to_render_size(Box::new(graph)).unwrap();
        let executable = compile_blocking(root).unwrap();
        let own: Vec<Option<&str>> = executable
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
        let mut graph = HirGraph::new();
        let number = graph.add_node(HirConstant::new(NumberValue(1.0)));
        graph.set_output(number);
        let root = brought_to_render_size(Box::new(graph)).unwrap();
        assert!(!reads_the_render_size(&compile_blocking(root).unwrap()));
    }

    /// An image inside a Bundle would reach its driver unfitted and in no
    /// encoding it asked for: refused until it is fitted.
    #[test]
    fn a_bundle_root_holding_an_image_is_refused() {
        let mut graph = HirGraph::new();
        let size = graph.add_node(HirConstant::new(ImageSizeValue(
            ImageSize::new(4, 4).unwrap(),
        )));
        let red = flat_color_image(&mut graph, size, ColorValue::new(1., 0., 0., 1.));
        let image = Member {
            id: SlotId::new("image").unwrap(),
            slot_type: SlotType::RADIANCE_IMAGE,
            role: None,
        };
        let bundle = {
            let mut bundle = HirBundle::new(Bundle::new(vec![image], false).unwrap());
            bundle.input_pin("image").unwrap().connect(red).unwrap();
            graph.add_node(bundle)
        };
        graph.set_output(bundle);
        assert!(brought_to_render_size(Box::new(graph)).is_err());
    }

    /// The root shows an output declared `Radiance` tonemapped, as a sink
    /// reading a `Color` does; one declared a `Color` it never tonemaps.
    #[test]
    fn the_root_tonemaps_a_radiance_output_and_passes_a_color_one() {
        let shown_as = |encoding| {
            let mut graph = HirGraph::new();
            let size = graph.render_size();
            let image = {
                let mut image = HirUninitializedImage::new(encoding);
                image.size.connect(size);
                graph.add_node(image)
            };
            graph.set_output(image);
            let executable =
                compile_blocking(brought_to_render_size(Box::new(graph)).unwrap()).unwrap();
            executable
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
        let radiance = radiance_f16(AlphaEncoding::Straight);
        assert_eq!(shown_as(radiance), Some(RadianceToColor::Tonemap));
        assert_eq!(shown_as(Stored::SRGB_U8_STRAIGHT), None);
    }

    /// A 4x4 red image, whatever the render size.
    fn fixed_size_image() -> HirGraph {
        let mut graph = HirGraph::new();
        let size = graph.add_node(HirConstant::new(ImageSizeValue(
            ImageSize::new(4, 4).unwrap(),
        )));
        let image = flat_color_image(&mut graph, size, ColorValue::new(1., 0., 0., 1.));
        graph.set_output(image);
        graph
    }

    fn reads_the_render_size(executable: &Executable) -> bool {
        reads_role(executable, InheritedRole::render_size())
    }

    /// A root outputting `wgsl`, a function of one number computing `encoding`, compiled.
    fn root_of_a_function_of_a_number(wgsl: &str, encoding: Encoding) -> Result<Executable> {
        use crate::ir::HirValueFunction;
        use crate::wgsl_composer::CodeEnvironment;
        let function_type = function_of_one(ValueType::Number, encoding);
        let mut graph = HirGraph::new();
        let function = graph.add_node(
            HirValueFunction::new(wgsl, "main", function_type, vec![], CodeEnvironment::none())
                .unwrap(),
        );
        graph.set_output(function);
        compile_blocking(brought_to_render_size(Box::new(graph))?)
    }

    /// A function of a number computing one is plotted over the arguments and values its driver
    /// gives at each render.
    #[test]
    fn a_function_of_a_number_at_the_root_is_plotted() {
        let executable = root_of_a_function_of_a_number(
            "fn main(t: f32) -> f32 { return t * t; }",
            Encoding::Number,
        )
        .unwrap();
        assert!(reads_role(&executable, InheritedRole::ViewedArguments));
        assert!(reads_role(&executable, InheritedRole::ViewedValues));
    }

    /// A function of a number computing a colour is a ramp along the arguments its driver gives:
    /// it shows no values.
    #[test]
    fn a_colour_function_of_a_number_at_the_root_is_a_ramp() {
        let executable = root_of_a_function_of_a_number(
            "fn main(t: f32) -> vec4f { return vec4f(t, 0.0, 1.0 - t, 1.0); }",
            Encoding::linear_color(AlphaEncoding::Premultiplied),
        )
        .unwrap();
        assert!(reads_role(&executable, InheritedRole::ViewedArguments));
        assert!(!reads_role(&executable, InheritedRole::ViewedValues));
    }

    /// A container's declared signature is what separates a legitimate
    /// *parameter* (fed per call) from a wrong body: what it passes must plug
    /// into the parameters, and the outputs into what it reads back - a
    /// `Color` image where a `Radiance` one is read.
    #[test]
    fn verify_signature_checks_parameters_and_outputs() {
        // A generator: no parameters, one Image out - a switcher scene or a
        // state's argumentless seed.
        let mut generator = HirGraph::new();
        let size = generator.render_size();
        let flat_color = {
            let mut flat_color = HirFlatColorImage::new();
            flat_color
                .color
                .connect(generator.add_node(HirConstant::new(ColorValue::new(1., 0., 1., 1.))));
            flat_color.size.connect(size);
            generator.add_node(flat_color)
        };
        generator.set_output(flat_color);

        let verify = |node: &dyn HirNode, parameters: &[DataType], outputs: &[DataType]| {
            verify_signature(
                node,
                &BodySignature::plugged(
                    parameters.iter().cloned().map(PinType::Data).collect(),
                    outputs.to_vec(),
                ),
            )
        };
        // Its render size is a role parameter, which its container forwards.
        assert!(verify(&generator, &[], &[DataType::COLOR_IMAGE]).is_ok());
        assert!(verify(&generator, &[], &[DataType::RADIANCE_IMAGE]).is_ok());
        // Right outputs, but this container feeds a parameter the body doesn't take.
        assert!(
            verify(
                &generator,
                &[DataType::NUMBER_BUFFER],
                &[DataType::COLOR_IMAGE]
            )
            .is_err()
        );
        // Right parameters, wrong output type.
        assert!(verify(&generator, &[], &[DataType::NUMBER_BUFFER]).is_err());
    }

    /// A body's image of `Radiance` is read as a `Color` only through what
    /// accepts it, which converts it.
    #[test]
    fn a_radiance_output_is_read_as_a_color_only_through_accepts() {
        let mut generator = HirGraph::new();
        let size = generator.render_size();
        let mut image = HirUninitializedImage::new(radiance_f16(AlphaEncoding::Premultiplied));
        image.size.connect(size);
        let image = generator.add_node(image);
        generator.set_output(image);
        let read_as_color = |accepts: Option<AcceptedEncodings>| BodySignature {
            parameters: Vec::new(),
            outputs: vec![BodyOutput {
                data_type: DataType::COLOR_IMAGE,
                accepts,
            }],
        };
        assert!(verify_signature(&generator, &read_as_color(None)).is_err());
        let working =
            AcceptedEncodings::Color(ColorAccepts::every_color(AlphaEncoding::Premultiplied));
        assert!(verify_signature(&generator, &read_as_color(Some(working))).is_ok());
    }

    /// A `HirGraph` child may only read a child added before it - a forward
    /// reference is a construction bug, not a silently-dropped edge.
    #[test]
    fn a_hir_graph_child_cannot_read_a_later_node() {
        let mut graph = HirGraph::new();
        let mut flat_color = HirFlatColorImage::new();
        // An address one past the end: no HirNode lives there yet.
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
        let mut graph = HirGraph::new();
        let constant = graph.add_node(HirConstant::new(NumberValue(1.0)));
        graph.set_output(constant);

        assert_eq!(
            graph.output_pin_specs()[0].pin_type,
            DataType::NUMBER.into()
        );

        let mut parent = IrGraph::new();
        let subgraph = parent.add_node(graph).unwrap();
        let output = subgraph.output_pin().unwrap();
        assert_eq!(output.pin_type(), DataType::NUMBER.into());
        assert!(output.try_typed::<DtyColorImage>().is_err());
        assert!(output.try_typed::<DtyNumber>().is_ok());
    }
}
