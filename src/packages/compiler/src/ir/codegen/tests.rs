use super::*;
use crate::gpu_helpers::HirInitialColorAttachment;
use crate::hir_graph::ErasedHirNode;
use crate::hir_graph::HirGraph;
use crate::image::{flat_color_image, flat_color_initial};
use crate::ir::UpdateRate;
use crate::pin::{OutputPin, OutputPinAddress, TypedAtConstruction};
use crate::table::HirAudioWindow;
use crate::test_utils::{codegen_blocking, codegen_with_warnings, compile_blocking, radiance_f16};
use runtime::Key;
use runtime::operations::CallRate;
use runtime::operations::prelude::WhileHidden;
use runtime::operations::wgpu;
use runtime::{AuthoredId, UiNodePath};
use runtime::{EntryDeclaration, SceneId, ValueKey};
use slots::SlotPath;
use slots::prelude::{
    ColorValue, DurationValue, EnumValue, FrequencyValue, IntegerValue, NumberValue, PathValue,
    Value,
};
use slots::{
    AcceptedEncodings, AlphaEncoding, BoundTypes, Bundle, BundleContract, Encoding, InheritedRole,
    InputSlot, InputSlotContract, Interface, LeafType, Member, OutputSlot, OutputSlotContract,
    ProducedEncoding, RadianceToColor, SlotId, SlotType, Stored, ValueType, audio_sample_rate_id,
    audio_table,
};
use std::num::NonZeroUsize;
use std::sync::Arc;
use std::time::Duration;

/// A minimal render pass writing into `attachment_images` (one color
/// attachment per producer, in order), returning its `OutputPins`. Shader
/// source is never compiled by `codegen`, so a placeholder suffices.
fn add_render_pass(
    graph: &mut IrGraph,
    attachment_images: Vec<OutputPin<TypedAtConstruction>>,
) -> OutputPins {
    let vertex = graph.add_node(HirShaderModule::wgsl("// wgsl", ShaderStage::Vertex));
    let fragment = graph.add_node(HirShaderModule::wgsl("// wgsl", ShaderStage::Fragment));
    let pipeline = {
        let mut pipeline = HirRenderPipeline::new();
        for _ in &attachment_images {
            pipeline.add_color_target(wgpu::TextureFormat::Rgba8Unorm);
        }
        pipeline.vertex_shader.connect(vertex);
        pipeline.fragment_shader.connect(fragment);
        graph.add_node(pipeline)
    };

    let mut render_pass = HirRenderPass::new();
    render_pass.pipeline.connect(pipeline);
    render_pass.set_vertex_end(graph.add_node(HirConstant::new(IntegerValue(3))));
    for (index, image) in attachment_images.into_iter().enumerate() {
        let mut color_attachment = HirColorAttachment::new();
        color_attachment.image.connect(image).unwrap();
        render_pass.add_color_attachment(
            format!("attachment_{index}"),
            graph.add_node(color_attachment),
            LeafType::IMAGE,
        );
    }
    graph.add_node(render_pass)
}

fn add_uninitialized_image(graph: &mut IrGraph) -> OutputPin<TypedAtConstruction> {
    let mut uninit = HirUninitializedImage::new(Stored::SRGB_U8_STRAIGHT);
    uninit.size.connect(graph.test_render_size_parameter());
    graph.add_node(uninit).into_output_pin()
}

/// Give a hand-built test pass one color attachment (a scratch image) so it
/// has an output to expose.
fn attach_color_attachment(graph: &mut IrGraph, render_pass: &mut HirRenderPass) {
    let image = add_uninitialized_image(graph);
    let mut color_attachment = HirColorAttachment::new();
    color_attachment.image.connect(image).unwrap();
    render_pass.add_color_attachment("color", graph.add_node(color_attachment), LeafType::IMAGE);
}

/// An *absent* `vertex_end` is legal - the pass counts its buffers at
/// execute - but a pin that was added and left unplugged is a forgotten
/// connection, which is always a codegen error.
#[test]
fn render_pass_with_unplugged_vertex_end_errors() {
    let mut graph = IrGraph::new();
    let vertex = graph.add_node(HirShaderModule::wgsl("// wgsl", ShaderStage::Vertex));
    let fragment = graph.add_node(HirShaderModule::wgsl("// wgsl", ShaderStage::Fragment));
    let pipeline = {
        let mut pipeline = HirRenderPipeline::new();
        pipeline.add_color_target(wgpu::TextureFormat::Rgba8Unorm);
        pipeline.vertex_shader.connect(vertex);
        pipeline.fragment_shader.connect(fragment);
        graph.add_node(pipeline)
    };
    let mut render_pass = HirRenderPass::new();
    render_pass.pipeline.connect(pipeline);
    attach_color_attachment(&mut graph, &mut render_pass);
    render_pass.vertex_end = Some(crate::pin::InputPin::new("vertex_end"));
    let pass = graph.add_node(render_pass);
    graph.set_output(pass.output_pin().unwrap());
    assert!(codegen_blocking(&graph).is_err());
}

/// A pass rendering into the join of its images' encodings, known only at
/// runtime, codegens: its pipeline's target and its attachment both read
/// the join's op.
#[test]
fn a_pass_rendering_into_the_runtime_join_of_its_images_codegens() {
    let mut graph = IrGraph::new();
    let join = {
        let mut join = HirJoinImageStorage::new();
        for _ in 0..2 {
            join.add_image(add_uninitialized_image(&mut graph)).unwrap();
        }
        graph.add_node(join)
    };
    let vertex = graph.add_node(HirShaderModule::wgsl("// wgsl", ShaderStage::Vertex));
    let fragment = graph.add_node(HirShaderModule::wgsl("// wgsl", ShaderStage::Fragment));
    let pipeline = {
        let mut pipeline = HirRenderPipeline::new();
        pipeline.add_color_target_from_pin(join, None);
        pipeline.vertex_shader.connect(vertex);
        pipeline.fragment_shader.connect(fragment);
        graph.add_node(pipeline)
    };
    let color_attachment = {
        let size = graph.test_render_size_parameter();
        let target = ColorTarget::from_pin(LeafType::IMAGE, join).unwrap();
        let attachment = HirInitialColorAttachment::transparent(&mut graph, target, size);
        graph.add_node(attachment).unwrap()
    };
    let mut render_pass = HirRenderPass::new();
    render_pass.pipeline.connect(pipeline);
    render_pass.set_vertex_end(graph.add_node(HirConstant::new(IntegerValue(3))));
    render_pass.add_color_attachment("color", color_attachment, LeafType::IMAGE);
    let pass = graph.add_node(render_pass);
    graph.set_output(pass.output_pin().unwrap());

    let executable = codegen_blocking(&graph).unwrap();
    let function = executable.entry_function();
    let join = Operand::Op {
        op: OpIndex(op_index_where(function, |op| {
            matches!(op, Operation::JoinImageStorage(_))
        })),
        output: 0,
    };
    let target_format = function
        .code
        .operations
        .iter()
        .find_map(|op| match op {
            Operation::RenderPipeline(pipeline) => Some(pipeline.color_targets[0].format.clone()),
            _ => None,
        })
        .unwrap();
    assert!(matches!(target_format, TargetFormat::FromPin(pin) if pin.from == join));
    let attachment_encoded_by_join = function.code.operations.iter().any(|op| {
        matches!(op, Operation::UninitializedImage(image)
            if matches!(&image.stored, StorageSource::FromPin(pin) if pin.from == join))
    });
    assert!(attachment_encoded_by_join);
}

/// Index of the single operation matching `matches`; panics on 0 or 2+.
fn op_index_where(function: &DataFunction, matches: impl Fn(&Operation) -> bool) -> usize {
    let indices: Vec<usize> = function
        .code
        .operations
        .iter()
        .enumerate()
        .filter_map(|(index, op)| matches(op).then_some(index))
        .collect();
    assert_eq!(indices.len(), 1, "expected exactly one matching operation");
    indices[0]
}

/// Consuming a multi-output HirNode's second output resolves to the generated
/// op's output index 1 (guards `OutputPins::producer` + `resolve_pin_ref`).
#[test]
fn consuming_a_second_output_addresses_output_index_1() {
    let mut graph = IrGraph::new();
    let image_a = add_uninitialized_image(&mut graph);
    let image_b = add_uninitialized_image(&mut graph);
    let pass = add_render_pass(&mut graph, vec![image_a, image_b]);
    graph.set_output(pass.output_pin_named("attachment_1").unwrap());

    let executable = codegen_blocking(&graph).unwrap();
    let function = executable.entry_function();

    let pass_op = op_index_where(function, |op| matches!(op, Operation::RenderPass(_)));
    assert_eq!(
        function.code.output_pins().collect::<Vec<_>>(),
        [Operand::Op {
            op: OpIndex(pass_op),
            output: 1
        }]
    );
}

/// Codegen never rewrites the wiring for in-place mutation: a producer
/// shared between a render pass's attachment and another reader codegens with
/// both consumers referencing it directly. Correctness is the runtime's job:
/// the pass renders into an attachment in place only when it holds it alone,
/// into a copy otherwise (see `225-Ownership and In-Place Writes.md`).
#[test]
fn shared_producer_feeds_all_consumers_directly() {
    let mut graph = IrGraph::new();
    let image = add_uninitialized_image(&mut graph);
    let pass = add_render_pass(&mut graph, vec![image.clone()]);
    // Another reader of the same image.
    graph.add_node(HirImageSize::new(image));
    graph.set_output(pass.output_pin_named("attachment_0").unwrap());

    let executable = codegen_blocking(&graph).unwrap();
    let function = executable.entry_function();

    let uninit = op_index_where(function, |op| {
        matches!(op, Operation::UninitializedImage(_))
    });
    let uninit_ref = Operand::Op {
        op: OpIndex(uninit),
        output: 0,
    };
    let attachment = op_index_where(function, |op| matches!(op, Operation::ColorAttachment(_)));
    let Operation::ColorAttachment(color_attachment) = &function.code.operations[attachment] else {
        unreachable!()
    };
    assert_eq!(color_attachment.image.from, uninit_ref);
    let image_size = op_index_where(function, |op| matches!(op, Operation::ImageSize(_)));
    let Operation::ImageSize(image_size_op) = &function.code.operations[image_size] else {
        unreachable!()
    };
    assert_eq!(image_size_op.image.from, uninit_ref);
}

/// The typed convert builder returns a statically-typed handle and codegens
/// to an `OpConvert` targeting its `To`, fed by the resolved producer.
#[test]
fn convert_node_codegens_with_its_target_type() {
    let mut graph = IrGraph::new();
    let producer = graph.add_node(test_read("s", DataType::IMAGE_SIZE));
    let mut convert = HirConvertTo::<DtyVector2>::new_from(DataType::IMAGE_SIZE);
    convert.input.connect(producer).unwrap();
    let converted: OutputPin<DtyVector2> = graph.add_node(convert);
    graph.set_output(converted);
    let executable = codegen_blocking(&graph).unwrap();
    let function = executable.entry_function();
    let convert = function
        .code
        .operations
        .iter()
        .find_map(|op| match op {
            Operation::Convert(convert) => Some(convert),
            _ => None,
        })
        .expect("expected a Convert operation");
    assert_eq!(convert.to, DataType::VECTOR2);
}

/// An unsupported `from -> to` pair is rejected at codegen time.
#[test]
fn unsupported_conversion_fails_to_codegen() {
    let mut graph = IrGraph::new();
    let producer = graph.add_node(test_read("x", DataType::NUMBER));
    let mut convert = HirConvertTo::<DtyMatrix4>::new_from(DataType::NUMBER);
    convert.input.connect(producer).unwrap();
    let converted = graph.add_node(convert);
    graph.set_output(converted);
    assert!(codegen_blocking(&graph).is_err());
}

/// A read of the stored value `id`, of `data_type`, at its type's default
/// value - for tests that just need a value producer. Returns the HirNode
/// rather than inserting it, so either graph type can take it.
fn test_read(id: &str, data_type: DataType) -> HirStoredReadDyn {
    let declaration = EntryDeclaration {
        default: data_type.default_value().expect("a value data type"),
        data_type,
        label: id.to_owned(),
    };
    HirStoredReadDyn::new(test_key(id), declaration)
}

/// What a test names the stored value `id` by.
fn test_key(id: &str) -> ValueKey {
    ValueKey::AuthoredValue {
        scene: SceneId::from_raw(0),
        of: AuthoredId::new(0, 0),
        slot: SlotPath::of_slot(SlotId::new(id).unwrap()),
    }
}

/// The point of `AddressedOutputs` taking the HirNode: a dynamically-typed
/// source hands back the *same* single typed producer whichever graph it
/// goes into - the `HirGraph` rebuilds it from the HirNode, since the address
/// alone can't say what type it is.
#[test]
fn a_dyn_source_gets_the_same_handle_from_either_graph() {
    let node = test_read("v", DataType::COLOR);

    let mut ir_graph = IrGraph::new();
    let from_ir_graph = ir_graph.add_node(node.clone());

    let mut hir_graph = HirGraph::new();
    let from_hir_graph = hir_graph.add_node(node);

    assert_eq!(from_ir_graph.pin_type(), DataType::COLOR.into());
    assert_eq!(from_hir_graph.pin_type(), DataType::COLOR.into());
    assert_eq!(from_ir_graph.address, from_hir_graph.address);
}

/// A constant is the odd one out of the three dynamic sources: it stores no
/// `data_type`, deriving it from the `Value` instead - so it is the case
/// where `DynOutputNode` earns its keep, and it still codegens to the same
/// `Operand::Constant` the typed `HirConstant<V>` produces.
#[test]
fn a_dyn_constant_matches_its_typed_form() {
    let value = ColorValue::new(1., 0., 1., 1.);

    let typed = {
        let mut graph = IrGraph::new();
        let constant = graph.add_node(HirConstant::new(value));
        graph.set_output(constant);
        graph
    };
    let dynamic = {
        let mut graph = IrGraph::new();
        let constant = graph.add_node(HirConstantDyn::new(value.into_value()));
        assert_eq!(constant.pin_type(), DataType::COLOR.into());
        graph.set_output(constant);
        graph
    };

    assert_eq!(
        codegen_blocking(&typed)
            .unwrap()
            .entry_function()
            .code
            .constants,
        codegen_blocking(&dynamic)
            .unwrap()
            .entry_function()
            .code
            .constants,
    );
}

/// A scene: a flat colour of the named stored value, filling the render size.
fn scene_declaring(value: &str) -> HirGraph {
    let mut scene = HirGraph::new();
    let mut flat_color = HirFlatColorImage::new();
    flat_color.size.connect(scene.render_size());
    flat_color.color.connect(
        scene
            .add_node(test_read(value, DataType::COLOR))
            .try_typed::<DtyColor>()
            .unwrap(),
    );
    let image = scene.add_node(flat_color);
    scene.set_output(image);
    scene
}

/// A switcher with its control pins plugged, ready for a caller to add
/// scenes and a transition. The pins are constants rather than stored values:
/// what a graph wires into them is the frontend's business, and a test of
/// codegen should not depend on that policy.
fn switcher_in(graph: &mut HirGraph) -> HirSwitcher {
    let mut switcher = HirSwitcher::new();
    let first_column = EnumValue::label_only(column_label(0));
    switcher
        .selection
        .connect(graph.add_node(HirConstant::new(first_column)));
    switcher
}

/// The label selecting the column `add_clip` adds at `place`.
fn column_label(place: usize) -> String {
    format!("column {place}")
}

/// Puts `scene` in a new column of the switcher, resumed while hidden.
fn add_clip(switcher: &mut HirSwitcher, scene: Box<dyn ErasedHirNode>) {
    let place = switcher.columns().len();
    let column = AuthoredId::new(3, place as u64);
    switcher.add_column(column, column_label(place)).unwrap();
    (switcher.add_clip(column, Key::of(&place), WhileHidden::Resume, scene)).unwrap();
}

/// A switcher with a transition, and the duration pin that came with it wired.
/// It is reached by name because the HirNode builds it rather than declaring
/// it as a field - see `HirSwitcher::set_transition`.
fn with_transition(
    switcher: &mut HirSwitcher,
    graph: &mut HirGraph,
    transition: Box<dyn ErasedHirNode>,
) -> Result<()> {
    switcher.set_transition(Some(transition));
    let duration = graph.add_node(HirConstant::new(DurationValue::from_seconds_f64(1.0)));
    switcher
        .input_pin("transition_duration")?
        .connect(duration)?;
    Ok(())
}

/// A switcher whose scene reads the render size has a pin of it, which its
/// graph forwards to the root's parameter: the switcher passes it on.
#[test]
fn a_scene_reading_the_render_size_makes_its_caller_declare_it() {
    let mut graph = HirGraph::new();
    let mut switcher = switcher_in(&mut graph);
    add_clip(&mut switcher, Box::new(scene_declaring("first")));
    let switcher = graph.add_node(switcher);
    graph.set_output(switcher);

    let executable = compile_blocking(Box::new(graph)).unwrap();
    let entry = executable.entry_function();
    let render_size = entry
        .code
        .parameters
        .iter()
        .find(|(_, parameter)| {
            matches!(
                parameter.role,
                Some(Role::Inherited(InheritedRole::RenderSize { .. }))
            )
        })
        .map(|(index, _)| *index)
        .expect("the root takes the render size its scene reads");
    let Some(Operation::Switcher(switcher)) = entry
        .code
        .operations
        .iter()
        .find(|operation| matches!(operation, Operation::Switcher(_)))
    else {
        panic!("the switcher is an operation of the root");
    };
    assert!(
        switcher
            .roles
            .inputs
            .iter()
            .any(|input| input.from == Operand::Parameter(render_size)),
        "the switcher passes its scene the root's render size"
    );
}

/// A clip baking a function at the render size reads a role only its compile adds
/// (`insert_bakes`), which no pin of its switcher plays before it compiles: the switcher passes it
/// the root's all the same, as a call passes its callee one.
#[test]
fn a_clip_whose_compile_reads_the_render_size_is_passed_it() {
    let clip = {
        let mut clip = HirGraph::new();
        let red = clip.add_node(crate::test_utils::image_function(
            "fn main(position: vec2f) -> vec4f { return vec4f(1.0, 0.0, 0.0, 1.0); }",
            slots::Encoding::linear_color(AlphaEncoding::Premultiplied),
        ));
        let mut baked = HirStored::at_render_size(DataType::COLOR_IMAGE).unwrap();
        baked.image.connect(red).unwrap();
        let baked = clip.add_node(baked);
        clip.set_output(baked);
        clip
    };
    let mut graph = HirGraph::new();
    let mut switcher = switcher_in(&mut graph);
    add_clip(&mut switcher, Box::new(clip));
    let switcher = graph.add_node(switcher);
    graph.set_output(switcher);

    let executable = compile_blocking(Box::new(graph)).unwrap();
    let entry = executable.entry_function();
    let render_size = (entry.code.parameters.iter())
        .find(|(_, parameter)| {
            matches!(
                parameter.inherited_role(),
                Some(InheritedRole::RenderSize { .. })
            )
        })
        .map(|(index, _)| Operand::Parameter(*index))
        .expect("the root takes the render size");
    let switcher = (entry.code.operations.iter())
        .find_map(|operation| match operation {
            Operation::Switcher(switcher) => Some(switcher),
            _ => None,
        })
        .expect("the switcher is an operation of the root");
    let clip_reads = executable.function(switcher.clips[0].scene).unwrap();
    assert_eq!(clip_reads.code.parameters.len(), 1);
    let passed: Vec<Operand> = (switcher.roles.per_body[0].iter())
        .map(|&input| switcher.roles.inputs[input].from)
        .collect();
    assert_eq!(passed, [render_size]);
}

/// An empty switcher's transparent image, what it shows while it shows no
/// clip, is keyed by the render size, as every op reading it: read ambiently,
/// a resize kept serving the old size. It reads it through its pin, which its
/// graph forwards to its caller.
#[test]
fn an_empty_switcher_reads_the_render_size_through_a_pin() {
    let mut graph = HirGraph::new();
    let switcher = switcher_in(&mut graph);
    let switcher = graph.add_node(switcher);
    graph.set_output(switcher);

    let executable = compile_blocking(Box::new(graph)).unwrap();
    let function = executable.entry_function();
    let Some(Operand::Op { op, .. }) = function.code.output_pins().next() else {
        panic!("the output is an op's");
    };
    let reads_render_size =
        function.code.operations[op.0]
            .inputs()
            .iter()
            .any(|input| match input {
                Operand::Parameter(index) => matches!(
                    function.code.parameters[index].role,
                    Some(Role::Inherited(InheritedRole::RenderSize { .. }))
                ),
                _ => false,
            });
    assert!(reads_render_size);
}

/// A switcher shows a `Color`: a scene giving `Radiance` returns it
/// tonemapped, as a `Color` reader shows it, and a scene giving a `Color`
/// returns it unconverted.
#[test]
fn a_switcher_shows_a_radiance_scene_as_a_color_and_leaves_a_color_one() {
    let scene_of = |encoding| {
        let mut scene = HirGraph::new();
        let size = scene.render_size();
        let mut image = HirUninitializedImage::new(encoding);
        image.size.connect(size);
        let image = scene.add_node(image);
        scene.set_output(image);
        scene
    };
    let mut graph = HirGraph::new();
    let mut switcher = switcher_in(&mut graph);
    add_clip(
        &mut switcher,
        Box::new(scene_of(radiance_f16(AlphaEncoding::Premultiplied))),
    );
    add_clip(&mut switcher, Box::new(scene_of(Stored::SRGB_U8_STRAIGHT)));
    let switcher = graph.add_node(switcher);
    graph.set_output(switcher);

    let executable = compile_blocking(Box::new(graph)).unwrap();
    let clips = executable
        .entry_function()
        .code
        .operations
        .iter()
        .find_map(|operation| match operation {
            Operation::Switcher(switcher) => Some(switcher.clips.clone()),
            _ => None,
        })
        .expect("the switcher is an operation of the root");
    let shown = |scene: DataFunctionId| {
        let function = executable.function(scene).unwrap();
        let returned = function.code.outputs[0].data_type.clone();
        let tonemaps = function.code.operations.iter().any(|operation| {
            matches!(operation, Operation::ConvertImage(convert)
                if convert.losses.radiance == Some(RadianceToColor::Tonemap))
        });
        let converts = function
            .code
            .operations
            .iter()
            .any(|operation| matches!(operation, Operation::ConvertImage(_)));
        (returned, tonemaps, converts)
    };
    assert_eq!(shown(clips[0].scene), (DataType::COLOR_IMAGE, true, true));
    assert_eq!(shown(clips[1].scene), (DataType::COLOR_IMAGE, false, false));
}

/// Two HirNodes reading one value in one unit are our bug: a producer fans out.
#[test]
fn a_value_read_by_two_hir_nodes_in_one_unit_is_refused() {
    let mut graph = HirGraph::new();
    let first = graph.add_node(test_read("x", DataType::NUMBER));
    let second = graph.add_node(test_read("x", DataType::NUMBER));
    graph.add_output("first", first);
    graph.add_output("second", second);
    assert!(compile_blocking(Box::new(graph)).is_err());
}

/// A graph asked twice for one value - one particle scene packed twice - reads it once, whatever its
/// label, which is only shown; asked for it of another type, it is our bug.
#[test]
fn a_graph_reads_a_value_once() {
    let read = *test_read("x", DataType::NUMBER).read;
    let mut relabelled = read.declaration.clone();
    relabelled.label = "another label".to_owned();
    let mut graph = HirGraph::new();
    let first = (graph.stored_read(read.key.clone(), read.declaration.clone())).unwrap();
    let second = graph.stored_read(read.key.clone(), relabelled).unwrap();
    graph.add_output("first", first);
    graph.add_output("second", second);
    let executable = compile_blocking(Box::new(graph)).unwrap();
    assert_eq!(executable.entry_function().code.stored_reads.len(), 1);

    let mut graph = HirGraph::new();
    (graph.stored_read(read.key.clone(), read.declaration)).unwrap();
    let integer = *test_read("x", DataType::INTEGER).read;
    assert!(graph.stored_read(read.key, integer.declaration).is_err());
}

/// The regression the declaration-on-the-HirNode design exists to prevent: a
/// *gated* unit's body may read stored values, and they land on that unit's
/// own function - reachable from the root, but not hoisted into it.
#[test]
fn a_gated_units_stored_reads_land_on_its_own_function() {
    let mut graph = HirGraph::new();
    let mut switcher = switcher_in(&mut graph);
    add_clip(&mut switcher, Box::new(scene_declaring("scene_color")));
    let switcher = graph.add_node(switcher);
    graph.set_output(switcher);

    let executable = compile_blocking(Box::new(graph)).unwrap();
    let function = executable.entry_function();

    assert!(
        !function
            .code
            .stored_reads
            .iter()
            .any(|read| read.key == test_key("scene_color")),
        "the scene's read belongs to the scene's unit, not the parent's"
    );
    assert!(
        executable
            .stored_reads()
            .unwrap()
            .iter()
            .any(|read| read.key == test_key("scene_color")),
        "and it is reachable from the root, for seeding the value store"
    );
}

/// A transition is a gated unit like a scene: compiled separately, and its
/// stored reads stay on its own function rather than being hoisted into the
/// parent's. What it is *handed* - two images and a progress - is enforced
/// by `verify_signature`, which the next test covers.
#[test]
fn a_transition_compiles_to_its_own_unit() {
    let mut graph = HirGraph::new();
    let mut switcher = switcher_in(&mut graph);
    add_clip(&mut switcher, Box::new(scene_declaring("first")));
    add_clip(&mut switcher, Box::new(scene_declaring("second")));
    with_transition(&mut switcher, &mut graph, Box::new(transition_body())).unwrap();
    let switcher = graph.add_node(switcher);
    graph.set_output(switcher);

    let executable = compile_blocking(Box::new(graph)).unwrap();
    let function = executable.entry_function();

    let switcher_op = function
        .code
        .operations
        .iter()
        .find_map(|operation| match operation {
            Operation::Switcher(switcher) => Some(switcher),
            _ => None,
        })
        .expect("the switcher is an operation of the root unit");
    assert!(
        switcher_op.transition.is_some(),
        "the transition compiled into a unit of its own"
    );
    assert!(
        function.code.stored_reads.is_empty(),
        "neither the scenes' nor the transition's stored reads reach the parent"
    );
}

/// A transition that does not take (image, image, float) would be handed
/// arguments it cannot read, so it is refused at compile time rather than
/// failing per-frame.
#[test]
fn a_transition_with_the_wrong_signature_is_rejected() {
    let mut graph = HirGraph::new();
    let mut switcher = switcher_in(&mut graph);
    add_clip(&mut switcher, Box::new(scene_declaring("only_scene")));
    // A scene, not a transition: it takes no parameters at all.
    with_transition(
        &mut switcher,
        &mut graph,
        Box::new(scene_declaring("wrong_shape")),
    )
    .unwrap();
    let switcher = graph.add_node(switcher);
    graph.set_output(switcher);

    assert!(compile_blocking(Box::new(graph)).is_err());
}

/// `(from, to, progress) -> image`, a placeholder pass drawing over `from`:
/// enough to exercise the unit boundary, where the picture is the snapshot
/// suite's business.
fn transition_body() -> HirGraph {
    let mut transition = HirGraph::new();
    let from = transition.add_parameter::<DtyColorImage>("from");
    transition.add_parameter::<DtyColorImage>("to");
    transition.add_parameter::<DtyNumber>("progress");
    let vertex = transition.add_node(HirShaderModule::wgsl("// wgsl", ShaderStage::Vertex));
    let fragment = transition.add_node(HirShaderModule::wgsl("// wgsl", ShaderStage::Fragment));
    let pipeline = {
        let mut pipeline = HirRenderPipeline::new();
        pipeline.add_color_target(wgpu::TextureFormat::Rgba8Unorm);
        pipeline.vertex_shader.connect(vertex);
        pipeline.fragment_shader.connect(fragment);
        transition.add_node(pipeline)
    };
    let mut color_attachment = HirColorAttachment::new();
    color_attachment.image.connect(from);
    let color_attachment = transition.add_node(color_attachment);
    let mut render_pass = HirRenderPass::new();
    render_pass.pipeline.connect(pipeline);
    render_pass.set_vertex_end(transition.add_node(HirConstant::new(IntegerValue(3))));
    render_pass.add_color_attachment("attachment_0", color_attachment, LeafType::IMAGE);
    let drawn = transition.add_node(render_pass);
    transition.set_output(drawn.output_pin().unwrap());
    transition
}

/// A generator unit (no parameters, one Image out) - what an image
/// state's argumentless seed needs.
fn transparent_generator() -> HirGraph {
    flat_color_initial(ColorValue::TRANSPARENT)
}

/// An image state, 2 steps deep, transparent until written.
fn image_state(id: StateId) -> StateSpec<DtyColorImage> {
    StateSpec::new(id, NonZeroUsize::new(2).unwrap(), transparent_generator())
}

/// A `StateWrite` of a produced image and a `StateRead` serving it back
/// both codegen to operations naming one state, which the function
/// declares once; its seed is a function of its own.
#[test]
fn codegens_a_state_read_and_write() {
    let mut graph = IrGraph::new();
    let state = image_state(StateId(0));

    let read = {
        let mut read = HirStateRead::new(&state);
        read.steps_ago
            .connect(graph.add_node(HirConstant::new(IntegerValue(1))));
        graph.add_forwarding(read)
    };

    let size = graph.test_render_size_parameter();
    let produced = flat_color_image(&mut graph, size, ColorValue::new(1., 0., 0., 1.));

    let mut write = HirStateWrite::new(&state);
    write.next.connect(produced);
    graph.add_node(write); // a sink; force-resolved as an operation

    graph.set_output(read);

    let executable = codegen_blocking(&graph).unwrap();
    let function = executable.entry_function();

    let state_write = function
        .code
        .operations
        .iter()
        .find_map(|op| match op {
            Operation::StateWrite(state_write) => Some(state_write),
            _ => None,
        })
        .expect("expected a StateWrite operation");
    let state_read = function
        .code
        .operations
        .iter()
        .find_map(|op| match op {
            Operation::StateRead(state_read) => Some(state_read),
            _ => None,
        })
        .expect("expected a StateRead operation");
    assert_eq!(state_write.id, state_read.id);
    let declaration = function.code.state(state_read.id).unwrap();
    assert_eq!(declaration.data_type, DataType::COLOR_IMAGE);
    assert_eq!(declaration.history_depth.get(), 2);
    let seed = executable.function(declaration.seed).unwrap();
    assert!(
        seed.code
            .operations
            .iter()
            .any(|op| matches!(op, Operation::FlatColorImage(_)))
    );
}

/// A state seeded with an argument: its read passes it to the seed, which
/// takes it as a parameter, and its write carries what feeds it too, to
/// stamp what it writes.
#[test]
fn a_state_s_read_and_write_carry_its_seed_arguments() {
    let mut graph = IrGraph::new();
    let color = graph.add_node(HirConstant::new(ColorValue::new(1., 0., 0., 1.)));
    let seed = HirGraph::of_one_parameter::<DtyColor, _>("color", |graph, color| {
        let size = graph.render_size();
        let mut flat_color = HirFlatColorImage::new();
        flat_color.color.connect(color);
        flat_color.size.connect(size);
        graph.add_node(flat_color)
    });
    let state = StateSpec::<DtyColorImage>::with_seed_arguments(
        StateId(0),
        NonZeroUsize::MIN,
        seed,
        vec![color.into_output_pin()],
    );
    let read = {
        let mut read = HirStateRead::new(&state);
        read.steps_ago
            .connect(graph.add_node(HirConstant::new(IntegerValue(1))));
        graph.add_forwarding(read)
    };
    let mut write = HirStateWrite::new(&state);
    write.next.connect(read);
    graph.add_node(write);
    graph.set_output(read);

    let executable = codegen_blocking(&graph).unwrap();
    let function = executable.entry_function();
    let (read, write) = (
        function.code.operations.iter().find_map(|op| match op {
            Operation::StateRead(read) => Some(read),
            _ => None,
        }),
        function.code.operations.iter().find_map(|op| match op {
            Operation::StateWrite(write) => Some(write),
            _ => None,
        }),
    );
    let (read, write) = (read.unwrap(), write.unwrap());
    let fed_by = |pins: &[UntypedInputPin]| pins.iter().map(|pin| pin.from).collect::<Vec<_>>();
    assert_eq!(fed_by(&read.seed_arguments).len(), 1);
    assert_eq!(fed_by(&read.seed_arguments), fed_by(&write.seed_arguments));
    let seed = executable
        .function(function.code.state(read.id).unwrap().seed)
        .unwrap();
    assert!(
        seed.code
            .parameters
            .values()
            .any(|parameter| parameter.data_type == DataType::COLOR && parameter.role.is_none())
    );
}

/// State ids are unique per function: two states named distinctly stay
/// distinct when a `HirGraph` is expanded into its parent.
#[test]
fn state_ids_stay_distinct_across_a_nested_hir_graph() {
    // Inner generator: owns a state and writes to it.
    let inner_state = image_state(StateId::named("inner"));
    let mut inner = HirGraph::new();
    let inner_read = {
        let mut inner_read = HirStateRead::new(&inner_state);
        inner_read
            .steps_ago
            .connect(inner.add_node(HirConstant::new(IntegerValue(1))));
        inner.add_node(inner_read)
    };
    let mut inner_write = HirStateWrite::new(&inner_state);
    inner_write.next.connect(inner_read);
    inner.add_node(inner_write);
    inner.set_output(inner_read);

    // Parent: its own state, and it inlines `inner`.
    let parent_state = image_state(StateId::named("parent"));
    assert_ne!(inner_state.id, parent_state.id);
    let mut parent = IrGraph::new();
    let parent_read = {
        let mut parent_read = HirStateRead::new(&parent_state);
        parent_read
            .steps_ago
            .connect(parent.add_node(HirConstant::new(IntegerValue(1))));
        parent.add_forwarding(parent_read)
    };
    let mut parent_write = HirStateWrite::new(&parent_state);
    parent_write.next.connect(parent_read);
    parent.add_node(parent_write);
    let subgraph = parent.add_node(inner).unwrap();
    parent.set_output(subgraph.output_pin().unwrap());

    let executable = codegen_blocking(&parent).unwrap();
    assert_eq!(executable.entry_function().code.states.len(), 2);
}

/// So a composite holding a state can be placed once per function: placed
/// twice, its state is written twice.
#[test]
fn a_stateful_graph_placed_twice_in_one_function_is_refused() {
    let state = image_state(StateId::named("inner"));
    let mut inner = HirGraph::new();
    let read = {
        let mut read = HirStateRead::new(&state);
        read.steps_ago
            .connect(inner.add_node(HirConstant::new(IntegerValue(1))));
        inner.add_node(read)
    };
    let mut write = HirStateWrite::new(&state);
    write.next.connect(read);
    inner.add_node(write);
    inner.set_output(read);

    let mut parent = IrGraph::new();
    let first = parent.add_node(inner.clone()).unwrap();
    parent.add_node(inner).unwrap();
    parent.set_output(first.output_pin().unwrap());
    assert!(codegen_blocking(&parent).is_err());
}

/// Each HirNode reaching a state declares it; two disagreeing - here on its
/// depth - would leave the depth to whichever codegen met first.
#[test]
fn two_nodes_declaring_one_state_differently_are_refused() {
    let mut graph = IrGraph::new();
    let read = {
        let mut read = HirStateRead::new(&StateSpec::<DtyColorImage>::new(
            StateId(0),
            NonZeroUsize::MIN,
            transparent_generator(),
        ));
        read.steps_ago
            .connect(graph.add_node(HirConstant::new(IntegerValue(1))));
        graph.add_forwarding(read)
    };
    let mut write = HirStateWrite::new(&image_state(StateId(0)));
    write.next.connect(read);
    graph.add_node(write);
    graph.set_output(read);
    assert!(codegen_blocking(&graph).is_err());
}

/// Two writers of one state in one step would each overwrite the other.
#[test]
fn a_state_written_twice_is_refused() {
    let mut graph = IrGraph::new();
    let state = image_state(StateId(0));
    let read = {
        let mut read = HirStateRead::new(&state);
        read.steps_ago
            .connect(graph.add_node(HirConstant::new(IntegerValue(1))));
        graph.add_forwarding(read)
    };
    for _ in 0..2 {
        let mut write = HirStateWrite::new(&state);
        write.next.connect(read);
        graph.add_node(write);
    }
    graph.set_output(read);
    assert!(codegen_blocking(&graph).is_err());
}

/// Two HirNodes of one state agreeing on everything but their
/// seeds are refused too.
#[test]
fn two_nodes_declaring_one_state_with_two_seeds_are_refused() {
    let mut graph = IrGraph::new();
    let read = {
        let mut read = HirStateRead::new(&StateSpec::<DtyColorImage>::new(
            StateId(0),
            NonZeroUsize::new(2).unwrap(),
            flat_color_initial(ColorValue::new(1., 0., 0., 1.)),
        ));
        read.steps_ago
            .connect(graph.add_node(HirConstant::new(IntegerValue(1))));
        graph.add_forwarding(read)
    };
    let mut write = HirStateWrite::new(&image_state(StateId(0)));
    write.next.connect(read);
    graph.add_node(write);
    graph.set_output(read);
    assert!(codegen_blocking(&graph).is_err());
}

/// A state read with no write in its graph - as when the write is in the
/// graph around the body reading it - would show its seed
/// forever.
#[test]
fn a_state_read_but_not_written_in_its_graph_is_refused() {
    let mut graph = IrGraph::new();
    let state = image_state(StateId(0));
    let read = {
        let mut read = HirStateRead::new(&state);
        read.steps_ago
            .connect(graph.add_node(HirConstant::new(IntegerValue(1))));
        graph.add_forwarding(read)
    };
    graph.set_output(read);
    assert!(codegen_blocking(&graph).is_err());
}

/// Constant sources fold into the pool, and the operation references them.
#[test]
fn codegens_a_constant_fed_load_file() {
    let mut graph = IrGraph::new();
    let path = graph.add_node(HirConstant::new(PathValue::new("a.png")));
    let file = {
        let mut load_file = HirLoadFile::new();
        load_file.label = Some("load".to_owned());
        load_file.path.connect(path);
        graph.add_node(load_file)
    };
    graph.set_output(file);

    let executable = codegen_blocking(&graph).unwrap();
    let function = executable.entry_function();

    let load_op = op_index_where(function, |op| matches!(op, Operation::LoadFile(_)));
    assert_eq!(
        function.code.constants.len(),
        1,
        "the path constant folded into the function"
    );
    let Operation::LoadFile(load) = &function.code.operations[load_op] else {
        unreachable!()
    };
    assert_eq!(load.path.from, Operand::Constant(ConstantIndex(0)));
}

/// Each case of a match is checked against what it is called with: the
/// read bytes for the decode, nothing for the image standing in.
#[test]
fn a_load_image_codegens_both_its_cases() {
    let mut graph = HirGraph::new();
    let image = {
        let mut image = crate::image::HirLoadImage::new();
        image
            .path
            .connect(graph.add_node(HirConstant::new(PathValue::new("a.png"))));
        graph.add_node(image)
    };
    graph.set_output(image);
    let executable = compile_blocking(Box::new(graph)).unwrap();
    assert!(
        executable
            .entry_function()
            .code
            .operations
            .iter()
            .any(|op| matches!(op, Operation::MatchOption(_)))
    );
}

/// A case returning another type than the match is refused at codegen,
/// not when the case runs.
#[test]
fn a_match_whose_case_returns_another_type_is_an_error() {
    let mut graph = IrGraph::new();
    let file = {
        let mut file = HirLoadFile::new();
        file.path
            .connect(graph.add_node(HirConstant::new(PathValue::new("a.png"))));
        graph.add_node(file)
    };
    let decoded = HirGraph::of_one_parameter::<DtyBytes, _>("bytes", |graph, bytes| {
        let mut decode = HirDecodeImage::new();
        decode.data.connect(bytes);
        graph.add_node(decode)
    });
    let mut match_option = HirMatchOption::new(
        DataType::BYTES,
        DataType::COLOR_IMAGE,
        Box::new(decoded),
        Box::new(HirDefaultFont::new()),
    );
    match_option.option.connect(file).unwrap();
    let image = graph.add_node(match_option);
    graph.set_output(image);
    assert!(codegen_blocking(&graph).is_err());
}

/// Every container forwards the roles its bodies read: a case of a match
/// rendering at the render size gets the match's own.
#[test]
fn a_match_case_reading_the_render_size_gets_the_match_s() {
    let mut graph = IrGraph::new();
    let file = {
        let mut file = HirLoadFile::new();
        file.path
            .connect(graph.add_node(HirConstant::new(PathValue::new("a.png"))));
        graph.add_node(file)
    };
    let decoded = HirGraph::of_one_parameter::<DtyBytes, _>("bytes", |graph, bytes| {
        let mut decode = HirDecodeImage::new();
        decode.data.connect(bytes);
        graph.add_node(decode)
    });
    let missing = {
        let mut missing = HirGraph::new();
        let size = missing.render_size();
        let image = flat_color_image(&mut missing, size, ColorValue::TRANSPARENT);
        missing.set_output(image);
        missing
    };
    let mut match_option = HirMatchOption::new(
        DataType::BYTES,
        DataType::COLOR_IMAGE,
        Box::new(decoded),
        Box::new(missing),
    );
    match_option.option.connect(file).unwrap();
    let image = graph.add_forwarding(match_option);
    graph.set_output(image);
    codegen_blocking(&graph).unwrap();
}

#[test]
fn unplugged_pin_is_an_error() {
    let mut graph = IrGraph::new();
    let load = graph.add_node(HirLoadFile::new());
    graph.set_output(load);
    assert!(codegen_blocking(&graph).is_err());
}

/// The shader -> pipeline -> render-pass chain codegens so the render pass's
/// `pipeline` pin references a `RenderPipeline` op, whose two shader pins
/// reference `ShaderModule` ops.
#[test]
fn codegens_shader_pipeline_render_pass_chain() {
    use runtime::operations::prelude::ShaderStage;
    use runtime::operations::wgpu;

    let mut graph = IrGraph::new();
    let vertex = graph.add_node(HirShaderModule::wgsl("// wgsl", ShaderStage::Vertex));
    let fragment = graph.add_node(HirShaderModule::wgsl("// wgsl", ShaderStage::Fragment));

    let pipeline = {
        let mut pipeline = HirRenderPipeline::new();
        pipeline.add_color_target(wgpu::TextureFormat::Rgba8Unorm);
        pipeline.vertex_shader.connect(vertex);
        pipeline.fragment_shader.connect(fragment);
        graph.add_node(pipeline)
    };

    let mut render_pass = HirRenderPass::new();
    render_pass.pipeline.connect(pipeline);
    render_pass.set_vertex_end(graph.add_node(HirConstant::new(IntegerValue(3))));
    attach_color_attachment(&mut graph, &mut render_pass);
    let pass = graph.add_node(render_pass);
    graph.set_output(pass.output_pin().unwrap());

    let executable = codegen_blocking(&graph).unwrap();
    let function = executable.entry_function();

    // The render pass's pipeline pin -> a RenderPipeline op.
    let render_pass_op = function
        .code
        .operations
        .iter()
        .find_map(|op| match op {
            Operation::RenderPass(render_pass) => Some(render_pass),
            _ => None,
        })
        .expect("expected a RenderPass operation");
    let Operand::Op {
        op: pipeline_op, ..
    } = render_pass_op.pipeline.from
    else {
        panic!("pipeline pin should be fed by an operation");
    };
    let Operation::RenderPipeline(render_pipeline) = &function.code.operations[pipeline_op.0]
    else {
        panic!("pipeline pin should reference a RenderPipeline op");
    };

    // The pipeline's two shader pins -> ShaderModule ops.
    for shader_pin in [
        render_pipeline.vertex_shader.from,
        render_pipeline.fragment_shader.from,
    ] {
        let Operand::Op { op, .. } = shader_pin else {
            panic!("shader pin should be fed by an operation");
        };
        assert!(matches!(
            function.code.operations[op.0],
            Operation::ShaderModule(_)
        ));
    }
}

fn ubo_layout_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

fn texture_layout_entry(
    binding: u32,
    sample_type: wgpu::TextureSampleType,
) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
        ty: wgpu::BindingType::Texture {
            multisampled: false,
            view_dimension: wgpu::TextureViewDimension::D2,
            sample_type,
        },
        count: None,
    }
}

/// An empty-block uniform-buffer HirNode - a minimal `UniformBuffer` producer to
/// bind at a UBO binding.
fn empty_ubo(graph: &mut IrGraph) -> OutputPin<DtyUniformBuffer> {
    graph.add_node(HirUniformBuffer::new(UboLayout {
        size: 16,
        fields: vec![],
    }))
}

/// A `FlatColorImage` producer to bind at a texture binding.
fn flat_color(graph: &mut IrGraph) -> OutputPin<DtyColorImage> {
    let size = graph.test_render_size_parameter();
    flat_color_image(graph, size, ColorValue::new(1., 0., 0., 1.))
}

/// A render pass whose pipeline links one layout per `(group, entries)`
/// pair, with `bind` adding its bindings - the pass's codegen result.
fn codegen_pass_over_layouts(
    layouts: &[(u32, Vec<wgpu::BindGroupLayoutEntry>)],
    bind: impl FnOnce(&mut IrGraph, &mut HirRenderPass),
) -> Result<Executable> {
    use runtime::operations::prelude::ShaderStage;

    let mut graph = IrGraph::new();
    let vertex = graph.add_node(HirShaderModule::wgsl("// wgsl", ShaderStage::Vertex));
    let fragment = graph.add_node(HirShaderModule::wgsl("// wgsl", ShaderStage::Fragment));
    let pipeline = {
        let mut pipeline = HirRenderPipeline::new();
        pipeline.add_color_target(wgpu::TextureFormat::Rgba8Unorm);
        for (group_index, entries) in layouts {
            let layout = graph.add_node(HirBindGroupLayout {
                label: None,
                layout: BindGroupLayoutDesc {
                    entries: entries.clone(),
                },
            });
            pipeline.add_bind_group_layout(*group_index, layout);
        }
        pipeline.vertex_shader.connect(vertex);
        pipeline.fragment_shader.connect(fragment);
        graph.add_node(pipeline)
    };
    let mut render_pass = HirRenderPass::new();
    bind(&mut graph, &mut render_pass);
    render_pass.pipeline.connect(pipeline);
    render_pass.set_vertex_end(graph.add_node(HirConstant::new(IntegerValue(3))));
    attach_color_attachment(&mut graph, &mut render_pass);
    let pass = graph.add_node(render_pass);
    graph.set_output(pass.output_pin().unwrap());
    codegen_blocking(&graph)
}

fn location(group_index: u32, binding_index: u32) -> BindingLocation {
    BindingLocation {
        group_index,
        binding_index,
    }
}

fn render_pass_op(executable: &Executable) -> &OpRenderPass {
    executable
        .entry_function()
        .code
        .operations
        .iter()
        .find_map(|op| match op {
            Operation::RenderPass(render_pass) => Some(&**render_pass),
            _ => None,
        })
        .expect("expected a RenderPass operation")
}

/// The pass's bindings come out in the order it lists them - the order of
/// a compute pass's outputs - with their binding numbers, each resolved to
/// the right resource kind.
#[test]
fn codegens_bindings_in_the_pass_order() {
    let executable = codegen_pass_over_layouts(
        &[(
            0,
            vec![
                ubo_layout_entry(0),
                texture_layout_entry(1, wgpu::TextureSampleType::Float { filterable: true }),
            ],
        )],
        |graph, render_pass| {
            let texture = flat_color(graph);
            let ubo = empty_ubo(graph);
            render_pass.add_read_binding("tex", location(0, 1), texture);
            render_pass.add_read_binding("ubo", location(0, 0), ubo);
        },
    )
    .unwrap();
    assert!(matches!(
        &render_pass_op(&executable).bindings[..],
        [
            Binding {
                location: BindingLocation {
                    group_index: 0,
                    binding_index: 1,
                },
                resource: BindingResource::Texture(_),
            },
            Binding {
                location: BindingLocation {
                    group_index: 0,
                    binding_index: 0,
                },
                resource: BindingResource::UniformBuffer(_),
            },
        ]
    ));
}

fn storage_texture_layout_entry(access: wgpu::StorageTextureAccess) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding: 0,
        visibility: wgpu::ShaderStages::FRAGMENT | wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::StorageTexture {
            access,
            format: wgpu::TextureFormat::Rgba8Unorm,
            view_dimension: wgpu::TextureViewDimension::D2,
        },
        count: None,
    }
}

/// Whether a binding is written is the shader's to say: a pass reading a
/// storage texture the shader writes fails at codegen, and so does a pass
/// writing one the shader only reads.
#[test]
fn a_binding_whose_access_mismatches_its_layout_errors() {
    let read = |access| {
        codegen_pass_over_layouts(
            &[(0, vec![storage_texture_layout_entry(access)])],
            |graph, render_pass| {
                let image = flat_color(graph);
                render_pass.add_read_binding("image", location(0, 0), image);
            },
        )
    };
    assert!(read(wgpu::StorageTextureAccess::ReadOnly).is_ok());
    assert!(read(wgpu::StorageTextureAccess::WriteOnly).is_err());
    assert!(read(wgpu::StorageTextureAccess::ReadWrite).is_err());

    assert!(codegen_compute_pass_writing(wgpu::StorageTextureAccess::WriteOnly).is_ok());
    assert!(codegen_compute_pass_writing(wgpu::StorageTextureAccess::ReadOnly).is_err());
}

/// A compute pass writing, at group 0 binding 0 of a layout declaring it with
/// `access`, a fresh image.
fn codegen_compute_pass_writing(access: wgpu::StorageTextureAccess) -> Result<Executable> {
    let mut graph = IrGraph::new();
    let layout = graph.add_node(HirBindGroupLayout {
        label: None,
        layout: BindGroupLayoutDesc {
            entries: vec![storage_texture_layout_entry(access)],
        },
    });
    let pipeline = {
        let mut pipeline = HirComputePipeline::new();
        pipeline
            .compute_shader
            .connect(graph.add_node(HirShaderModule::wgsl("// wgsl", ShaderStage::Compute)));
        pipeline.add_bind_group_layout(0, layout);
        graph.add_node(pipeline)
    };
    let image = {
        let mut image = HirUninitializedImage::new(Stored::SRGB_U8_STRAIGHT);
        image.size.connect(graph.test_render_size_parameter());
        graph.add_node(image)
    };
    let compute_pass = {
        let mut pass = HirComputePass::new([1, 1, 1]).unwrap();
        pass.pipeline.connect(pipeline);
        pass.invocation_count_x
            .connect(graph.add_node(HirConstant::new(IntegerValue(1))));
        pass.add_bindings(vec![binding_slot(
            "image",
            location(0, 0),
            BindingAccess::Write(WriteMode::Update),
            TextureSampling::Ignored,
            None,
            image,
        )]);
        graph.add_node(pass)
    };
    graph.set_output(compute_pass.output_pin().unwrap());
    codegen_blocking(&graph)
}

/// An uninitialized image a storage binding writes is given the usage for
/// it, or the runtime would silently copy it into one that has it.
#[test]
fn an_image_a_storage_texture_writes_gets_the_storage_usage() {
    let executable = codegen_compute_pass_writing(wgpu::StorageTextureAccess::WriteOnly).unwrap();
    let usage = executable
        .entry_function()
        .code
        .operations
        .iter()
        .find_map(|op| match op {
            Operation::UninitializedImage(image) => Some(image.extra_usage),
            _ => None,
        })
        .unwrap();
    assert!(usage.contains(wgpu::TextureUsages::STORAGE_BINDING));
}

/// Codegen asserts the bindings cover the layouts the pipeline links
/// exactly - every declared binding once, nothing where no layout declares
/// one - so a wrong location fails at codegen instead of as a wgpu
/// validation error when the pass runs. The order bindings are added in is
/// irrelevant.
#[test]
fn bindings_mismatching_the_pipeline_layouts_error() {
    let build = |locations: &[BindingLocation]| {
        codegen_pass_over_layouts(
            &[
                (0, vec![ubo_layout_entry(0)]),
                (1, vec![ubo_layout_entry(0)]),
            ],
            |graph, render_pass| {
                let ubo = empty_ubo(graph);
                for (index, location) in locations.iter().enumerate() {
                    render_pass.add_read_binding(format!("ubo{index}"), *location, ubo);
                }
            },
        )
    };
    assert!(build(&[location(0, 0), location(1, 0)]).is_ok());
    assert!(build(&[location(1, 0), location(0, 0)]).is_ok()); // order is irrelevant
    assert!(build(&[location(0, 0)]).is_err()); // group 1 left unbound
    assert!(build(&[location(0, 0), location(1, 0), location(1, 0)]).is_err()); // bound twice
    assert!(build(&[location(0, 0), location(1, 0), location(0, 1)]).is_err()); // undeclared binding
    assert!(build(&[location(0, 0), location(1, 0), location(2, 0)]).is_err()); // out of range
}

/// An empty group is a `None` hole in the pipeline's layout slots: the
/// pass binds nothing there (and may not), and the groups past the hole
/// keep their indices.
#[test]
fn bindings_skip_an_empty_group_hole() {
    let build = |bind_at_hole: bool| {
        codegen_pass_over_layouts(
            &[
                (0, vec![ubo_layout_entry(0)]),
                (2, vec![ubo_layout_entry(0)]),
            ],
            |graph, render_pass| {
                let ubo = empty_ubo(graph);
                render_pass.add_read_binding("ubo0", location(0, 0), ubo);
                render_pass.add_read_binding("ubo2", location(2, 0), ubo);
                if bind_at_hole {
                    render_pass.add_read_binding("ubo1", location(1, 0), ubo);
                }
            },
        )
    };
    let executable = build(false).unwrap();
    let group_indices: Vec<u32> = render_pass_op(&executable)
        .bindings
        .iter()
        .map(|binding| binding.location.group_index)
        .collect();
    assert_eq!(group_indices, vec![0, 2]);

    assert!(build(true).is_err());
}

#[test]
fn binding_kind_mismatch_errors() {
    let result = codegen_pass_over_layouts(
        &[(
            0,
            vec![texture_layout_entry(
                0,
                wgpu::TextureSampleType::Float { filterable: true },
            )],
        )],
        |graph, render_pass| {
            let ubo = empty_ubo(graph);
            render_pass.add_read_binding("tex", location(0, 0), ubo);
        },
    );
    assert!(result.is_err());
}

/// The depth/color texture split survives to the op: a color image in a
/// `texture_depth_2d` binding (and depth in a filterable-float one) errors,
/// and a matched pair codegens to the matching resource variants.
/// See `127-Depth Texture Type.md`.
#[test]
fn binding_depth_vs_color_texture_kind_is_checked() {
    enum Producer {
        Color,
        Depth,
    }
    let build = |sample_type: wgpu::TextureSampleType, producer: Producer| {
        codegen_pass_over_layouts(
            &[(0, vec![texture_layout_entry(0, sample_type)])],
            |graph, render_pass| match producer {
                Producer::Color => {
                    let image = flat_color(graph);
                    render_pass.add_read_binding("tex", location(0, 0), image);
                }
                Producer::Depth => {
                    let mut depth = HirUninitializedDepth::new(wgpu::TextureFormat::Depth32Float);
                    depth.size.connect(graph.test_render_size_parameter());
                    let depth = graph.add_node(depth);
                    render_pass.add_read_binding("tex", location(0, 0), depth);
                }
            },
        )
    };
    let float = wgpu::TextureSampleType::Float { filterable: true };
    let depth = wgpu::TextureSampleType::Depth;
    assert!(build(float, Producer::Color).is_ok());
    assert!(build(depth, Producer::Depth).is_ok());
    assert!(build(depth, Producer::Color).is_err());
    assert!(build(float, Producer::Depth).is_err());

    // The matched pairs land on distinct resource variants.
    let executable = build(depth, Producer::Depth).unwrap();
    assert!(matches!(
        render_pass_op(&executable).bindings[0].resource,
        BindingResource::DepthTexture(_)
    ));
}

/// Each value pin fills the layout field of the same name, whatever order
/// they are wired in.
#[test]
fn codegens_uniform_buffer_matching_fields_by_name() {
    let mut graph = IrGraph::new();
    let float_var = graph.add_node(test_read("a", DataType::NUMBER));
    let vec4_var = graph.add_node(test_read("b", DataType::VECTOR4));

    let layout = UboLayout {
        size: 32,
        fields: vec![
            UboField {
                name: "a".to_owned(),
                offset: 0,
                taken_value_type: ValueType::Number,
                stored: Stored::NUMBER_F32,
                role: None,
            },
            UboField {
                name: "b".to_owned(),
                offset: 16,
                taken_value_type: ValueType::Vector4,
                stored: Stored::VECTOR4_F32,
                role: None,
            },
        ],
    };
    let ubo = {
        let mut ubo = HirUniformBuffer::new(layout);
        ubo.label = Some("ubo".to_owned());
        // Wired in the reverse of the field order.
        ubo.input_pin("b").unwrap().connect(vec4_var).unwrap();
        ubo.input_pin("a").unwrap().connect(float_var).unwrap();
        graph.add_node(ubo)
    };
    graph.set_output(ubo);

    let executable = codegen_blocking(&graph).unwrap();
    let function = executable.entry_function();
    let uniform_buffer = function
        .code
        .operations
        .iter()
        .find_map(|op| {
            if let Operation::UniformBuffer(uniform_buffer) = op {
                Some(uniform_buffer)
            } else {
                None
            }
        })
        .expect("expected a UniformBuffer operation");

    assert_eq!(
        uniform_buffer
            .uniforms
            .iter()
            .map(|uniform| {
                let Operand::Stored(index) = uniform.value.from else {
                    panic!("each field reads a stored value");
                };
                let read = &function.code.stored_reads[index.0];
                (uniform.offset_in_bytes, read.declaration.label.as_str())
            })
            .collect::<Vec<_>>(),
        vec![(0, "a"), (16, "b")]
    );
    assert_eq!(uniform_buffer.size_in_bytes, 32);
}

/// A field taking a date its `vec4` stores is fed through a conversion op
/// codegen inserts: the uniform write receives the `vec4` it stores.
#[test]
fn a_uniform_field_taking_another_kind_than_it_stores_reads_a_conversion() {
    let mut graph = IrGraph::new();
    let date = graph.add_node(test_read("date", DataType::DATE));
    let mut layout = UboLayout {
        size: 16,
        fields: vec![UboField {
            name: "date".to_owned(),
            offset: 0,
            taken_value_type: ValueType::Vector4,
            stored: Stored::VECTOR4_F32,
            role: None,
        }],
    };
    layout
        .declare_field("date", ValueType::Date, Encoding::Vector4, None)
        .unwrap();
    let ubo = {
        let mut ubo = HirUniformBuffer::new(layout);
        ubo.input_pin("date").unwrap().connect(date).unwrap();
        graph.add_node(ubo)
    };
    graph.set_output(ubo);

    let executable = codegen_blocking(&graph).unwrap();
    let operations = &executable.entry_function().code.operations;
    let convert_index = operations
        .iter()
        .position(|op| matches!(op, Operation::Convert(convert) if convert.to == DataType::VECTOR4))
        .expect("the date is converted to the vec4 its field stores");
    let uniform = operations
        .iter()
        .find_map(|op| match op {
            Operation::UniformBuffer(uniform_buffer) => uniform_buffer.uniforms.first(),
            _ => None,
        })
        .unwrap();
    assert_eq!(
        uniform.value.from,
        Operand::Op {
            op: OpIndex(convert_index),
            output: 0
        }
    );
    assert_eq!(uniform.field.stored(), Stored::VECTOR4_F32);
}

/// A math expression reads no ambient state: each `{name}` resolves to a
/// source-fed pin (resolved on reference), named after the pin feeding it.
#[test]
fn codegens_math_expression_to_source_fed_pins() {
    let mut graph = IrGraph::new();

    let width = {
        let mut size = HirSplitImageSize::new();
        size.size.connect(graph.test_render_size_parameter());
        let pixels = graph.add_node(size).width;
        let mut as_float = HirConvertTo::<DtyNumber>::new_from(DataType::INTEGER);
        as_float.input.connect(pixels).unwrap();
        graph.add_node(as_float)
    };
    let scale = graph.add_node(test_read("scale", DataType::NUMBER));

    let expression = {
        let mut expression = HirMathExpression::new("{WIDTH} * {scale}");
        expression.label = Some("size".to_owned());
        expression
            .input_pin("WIDTH")
            .unwrap()
            .connect(width)
            .unwrap();
        expression
            .input_pin("scale")
            .unwrap()
            .connect(scale)
            .unwrap();
        graph.add_node(expression)
    };
    graph.set_output(expression);

    let executable = codegen_blocking(&graph).unwrap();
    let function = executable.entry_function();
    let math_expression = function
        .code
        .operations
        .iter()
        .find_map(|op| match op {
            Operation::MathExpression(math_expression) => Some(math_expression),
            _ => None,
        })
        .expect("expected a MathExpression operation");

    assert_eq!(
        math_expression.segments,
        vec![
            Segment::Input(0),
            Segment::Literal(" * ".to_owned()),
            Segment::Input(1),
        ]
    );
    assert!(
        matches!(math_expression.inputs[0].from, Operand::Op { .. }),
        "{{WIDTH}} is fed by the split size, not read ambiently"
    );
    assert!(matches!(math_expression.inputs[1].from, Operand::Stored(_)));
}

/// A malformed template derives no pins, so nothing complains before
/// codegen bakes it.
#[test]
fn a_malformed_template_fails_codegen() {
    let mut graph = IrGraph::new();
    let template = graph.add_node(HirTextTemplate::new("{width"));
    graph.set_output(template);
    assert!(codegen_blocking(&graph).is_err());
}

/// The render size reaches an expression as two numbers and comes back as an
/// `ImageSize` - the chain an ISF pass size expands into.
#[test]
fn codegens_an_image_size_split_and_rebuilt() {
    let mut graph = IrGraph::new();

    let render_size = graph.test_render_size_parameter();
    let split = {
        let mut split = HirSplitImageSize::new();
        split.size.connect(render_size);
        graph.add_node(split)
    };

    let size = {
        let mut size = HirImageSizeFromComponents::new();
        size.width.connect(split.width);
        size.height.connect(split.height);
        graph.add_node(size)
    };
    graph.set_output(size);

    let executable = codegen_blocking(&graph).unwrap();
    let function = executable.entry_function();

    let from_components = function
        .code
        .operations
        .iter()
        .find_map(|op| match op {
            Operation::ImageSizeFromComponents(image_size_from_components) => {
                Some(image_size_from_components)
            }
            _ => None,
        })
        .expect("expected an ImageSizeFromComponents operation");
    // Both outputs of the one split, in its order.
    assert!(matches!(
        from_components.width.from,
        Operand::Op { output: 0, .. }
    ));
    assert!(matches!(
        from_components.height.from,
        Operand::Op { output: 1, .. }
    ));
}

/// An integer wired into a pin taking a number, its subtype, connects; the
/// compiled graph spells the widening out, so the op reads the number it
/// declares.
#[test]
fn a_subtype_connects_and_is_converted_explicitly() {
    let mut graph = IrGraph::new();
    let count = graph.add_node(test_read("count", DataType::INTEGER));
    let halved = {
        let mut halved = HirMathExpression::new("{count} / 2");
        halved.input_pin("count").unwrap().connect(count).unwrap();
        graph.add_node(halved)
    };
    graph.set_output(halved);

    let executable = codegen_blocking(&graph).unwrap();
    let widened = executable
        .entry_function()
        .code
        .operations
        .iter()
        .find_map(|op| match op {
            Operation::Convert(convert) => Some(convert),
            _ => None,
        })
        .expect("the integer is widened by an explicit op");
    assert_eq!(
        widened.conversion.value.value_type_step,
        Some(slots::ValueTypeStep::Subtype)
    );
    assert_eq!(widened.to, DataType::NUMBER);
}

/// What is no subtype still refuses to connect.
#[test]
fn a_number_does_not_connect_into_an_integer() {
    let mut graph = IrGraph::new();
    let scale = graph.add_node(test_read("scale", DataType::NUMBER));
    let mut split = HirImageSizeFromComponents::new();
    let refused = split.width.connect(scale);
    assert!(refused.is_err());
}

/// A scene of a red image, compiled on its own, and its interface.
fn red_scene() -> (Callee, Interface) {
    let scene = Callee::compiling(
        "a scene",
        flat_color_initial(ColorValue::new(1., 0., 0., 1.)),
    );
    let interface = Interface {
        inputs: vec![render_size_slot()],
        outputs: vec![output_slot("image", DataType::COLOR_IMAGE)],
    };
    (scene, interface)
}

/// The input a scene filling the render size takes it through.
fn render_size_slot() -> InputSlot {
    InputSlot::of_inherited_role(InheritedRole::render_size())
}

fn output_slot(id: &str, data_type: DataType) -> OutputSlot {
    OutputSlot::new(OutputSlotContract::new(
        SlotId::new(id).unwrap(),
        data_type.as_slot().unwrap().as_leaf().unwrap().clone(),
        ProducedEncoding::AtRuntime,
    ))
}

fn input_slot(id: &str, data_type: DataType, accepts: Encoding) -> InputSlot {
    InputSlot::new(InputSlotContract::new(
        SlotId::new(id).unwrap(),
        data_type.as_slot().unwrap().as_leaf().unwrap().clone(),
        AcceptedEncodings::List(vec![accepts]),
    ))
}

/// A call whose argument or output types disagree with its executable's entry
/// fails to codegen: the interface and the executable come apart.
#[test]
fn a_call_disagreeing_with_its_executable_is_refused() {
    let (scene, interface) = red_scene();
    let codegen_call = |interface: &Interface| {
        let mut graph = IrGraph::new();
        let call = graph.add_forwarding(
            HirCall::new(
                "red",
                interface,
                &BoundTypes::default(),
                scene.clone(),
                UpdateRate::EveryFrame,
            )
            .unwrap(),
        );
        graph.set_output(call.unwrap().output_pin().unwrap());
        codegen_blocking(&graph)
    };
    assert!(codegen_call(&interface).is_ok());
    let wrong_output = Interface {
        inputs: vec![render_size_slot()],
        outputs: vec![output_slot("image", DataType::NUMBER)],
    };
    assert!(codegen_call(&wrong_output).is_err());

    let reads_a_float = {
        let mut graph = HirGraph::new();
        let progress = graph.add_parameter::<DtyNumber>("progress");
        graph.set_output(progress);
        Callee::compiling("a scene", graph)
    };
    let mut graph = IrGraph::new();
    let mut call = HirCall::new(
        "reads a float",
        &Interface {
            inputs: vec![input_slot("progress", DataType::INTEGER, Encoding::Integer)],
            outputs: vec![output_slot("output", DataType::NUMBER)],
        },
        &BoundTypes::default(),
        reads_a_float,
        UpdateRate::EveryFrame,
    )
    .unwrap();
    call.input_pin("progress")
        .unwrap()
        .connect(graph.add_node(HirConstant::new(IntegerValue(1))))
        .unwrap();
    let call = graph.add_node(call);
    graph.set_output(call.unwrap().output_pin().unwrap());
    assert!(codegen_blocking(&graph).is_err());
}

/// A call at a rate of its own reads its rate from its pin, and the parts
/// of the clock its rate reads from the graph holding it, which forwards
/// them.
#[test]
fn a_call_at_a_rate_of_its_own_reads_its_rate_from_its_pin() {
    let (scene, interface) = red_scene();
    let codegen_call = |update_rate: fn(OutputPin<DtyFrequency>) -> UpdateRate| {
        let mut graph = HirGraph::new();
        let rate = graph.add_node(HirConstant::new(FrequencyValue(240.0)));
        let call = HirCall::new(
            "red",
            &interface,
            &BoundTypes::default(),
            scene.clone(),
            update_rate(rate),
        )
        .unwrap();
        let call = graph.add_node(call);
        graph.set_output(call.output_pin().unwrap());
        let executable = compile_blocking(Box::new(graph))?;
        let rate = executable
            .entry_function()
            .code
            .operations
            .iter()
            .find_map(|op| match op {
                Operation::Call(call) => Some(call.rate.clone()),
                _ => None,
            })
            .expect("expected a Call operation");
        Ok::<_, Error>(rate)
    };
    let min = codegen_call(UpdateRate::min_with_default_cap);
    assert!(matches!(min, Ok(CallRate::Min(_))), "{min:?}");
    let fixed = codegen_call(UpdateRate::fixed_with_default_cap);
    assert!(matches!(fixed, Ok(CallRate::Fixed(_))), "{fixed:?}");
}

/// A callee's inputs named as a call's own pins are - its rate, the parts
/// of the clock its rate reads - still give pins of their own: no two pins
/// of the call share a name, which `input_pin` would confuse.
#[test]
fn a_call_pins_of_its_own_never_share_a_name_with_its_arguments() {
    let (scene, mut interface) = red_scene();
    for id in [
        "update_rate",
        "rate",
        "current_time",
        "frame_delta",
        "time_jump",
    ] {
        interface
            .inputs
            .push(input_slot(id, DataType::NUMBER, Encoding::Number));
    }
    let mut graph = HirGraph::new();
    let rate = graph.add_node(HirConstant::new(FrequencyValue(240.0)));
    let call = HirCall::new(
        "red",
        &interface,
        &BoundTypes::default(),
        scene,
        UpdateRate::min_with_default_cap(rate),
    )
    .unwrap();
    let mut names: Vec<&str> = call.input_pins().iter().map(|pin| pin.name()).collect();
    let pin_count = names.len();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), pin_count, "{names:?}");
}

/// A callee returning a `Color` image fits a call declaring one - but not
/// one declaring `Radiance`, which its caller would show tonemapped, nor an
/// optional image, which is held otherwise.
#[test]
fn a_callee_returning_an_image_fits_a_call_declaring_its_colour_kind() {
    let color_image = {
        let mut graph = HirGraph::new();
        let size = graph.render_size();
        let mut image = HirUninitializedImage::new(Stored::SRGB_U8_STRAIGHT);
        image.size.connect(size);
        let image = graph.add_node(image);
        graph.set_output(image);
        Callee::compiling("a Color image", graph)
    };
    let codegen_call = |output: DataType| {
        let interface = Interface {
            inputs: vec![render_size_slot()],
            outputs: vec![output_slot("output", output)],
        };
        let mut graph = IrGraph::new();
        let call = graph.add_forwarding(
            HirCall::new(
                "a Color image",
                &interface,
                &BoundTypes::default(),
                color_image.clone(),
                UpdateRate::EveryFrame,
            )
            .unwrap(),
        );
        graph.set_output(call.unwrap().output_pin().unwrap());
        codegen_blocking(&graph)
    };
    assert!(codegen_call(DataType::COLOR_IMAGE).is_ok());
    assert!(codegen_call(DataType::RADIANCE_IMAGE).is_err());
    let optional = DataType::COLOR_IMAGE.optional();
    assert!(codegen_call(optional).is_err());
}

/// A scene called from two places is one function of the executable, linked
/// once: the executable holds the entry and the scene.
#[test]
fn two_calls_of_one_executable_link_it_once() {
    let (scene, interface) = red_scene();
    let mut graph = HirGraph::new();
    let first = graph.add_node(
        HirCall::new(
            "first",
            &interface,
            &BoundTypes::default(),
            scene.clone(),
            UpdateRate::EveryFrame,
        )
        .unwrap(),
    );
    graph.add_node(
        HirCall::new(
            "second",
            &interface,
            &BoundTypes::default(),
            scene,
            UpdateRate::EveryFrame,
        )
        .unwrap(),
    );
    graph.set_output(first.output_pin().unwrap());
    let executable = compile_blocking(Box::new(graph)).expect("the calls compile");
    assert_eq!(executable.functions().count(), 2);
}

/// A number and an integer, as two outputs.
fn two_outputs() -> HirGraph {
    let mut graph = HirGraph::new();
    let number = graph.add_node(HirConstant::new(NumberValue(1.0)));
    let integer = graph.add_node(HirConstant::new(IntegerValue(2)));
    graph.add_output("number", number);
    graph.add_output("integer", integer);
    graph
}

/// A unit of two outputs is a function returning both, in order.
#[test]
fn a_graph_of_two_outputs_codegens_to_a_function_returning_both() {
    let executable = compile_blocking(Box::new(two_outputs())).unwrap();
    let returned: Vec<DataType> = executable
        .entry_function()
        .code
        .outputs
        .iter()
        .map(|output| output.data_type.clone())
        .collect();
    assert_eq!(returned, [DataType::NUMBER, DataType::INTEGER]);
}

/// A call of a unit of two outputs has both, each read by its index.
#[test]
fn a_call_outputs_each_output_of_its_callee() {
    let interface = Interface {
        inputs: Vec::new(),
        outputs: vec![
            output_slot("number", DataType::NUMBER),
            output_slot("integer", DataType::INTEGER),
        ],
    };
    let mut graph = HirGraph::new();
    let call = graph.add_node(
        HirCall::new(
            "two outputs",
            &interface,
            &BoundTypes::default(),
            Callee::compiling("two outputs", two_outputs()),
            UpdateRate::EveryFrame,
        )
        .unwrap(),
    );
    graph.add_output("integer", call.at(1).unwrap());
    let executable = compile_blocking(Box::new(graph)).unwrap();
    let function = executable.entry_function();
    let call = op_index_where(function, |op| matches!(op, Operation::Call(_)));
    assert_eq!(
        function.code.output_pins().collect::<Vec<_>>(),
        [Operand::Op {
            op: OpIndex(call),
            output: 1
        }]
    );
}

/// Two calls placed by one UiNode would keep one state between them.
#[test]
fn two_calls_placed_by_one_node_are_refused() {
    let (scene, interface) = red_scene();
    let placed_by_one_node = |label: &str, scene: Callee| {
        let mut call = HirCall::new(
            label,
            &interface,
            &BoundTypes::default(),
            scene,
            UpdateRate::EveryFrame,
        )
        .unwrap();
        call.call_site = Some(UiNodePath::of_ui_node(AuthoredId::new(0, 1)));
        call
    };
    let mut graph = HirGraph::new();
    let first = graph.add_node(placed_by_one_node("first", scene.clone()));
    graph.add_node(placed_by_one_node("second", scene));
    graph.set_output(first.output_pin().unwrap());
    assert!(compile_blocking(Box::new(graph)).is_err());
}

/// A callee's compile error is the error of the UiNode that placed the call,
/// which a UI points at.
#[test]
fn a_callee_that_does_not_compile_points_at_the_node_placing_it() {
    let (_, interface) = red_scene();
    let broken = Callee::new("a broken scene", None, |_| {
        Box::pin(async { Err(utils::user_error!("the scene is broken")) })
    });
    let mut call = HirCall::new(
        "broken",
        &interface,
        &BoundTypes::default(),
        broken,
        UpdateRate::EveryFrame,
    )
    .unwrap();
    call.call_site = Some(UiNodePath::of_ui_node(AuthoredId::new(0, 7)));
    let mut graph = HirGraph::new();
    let call = graph.add_node(call);
    graph.set_output(call.output_pin().unwrap());
    let error = compile_blocking(Box::new(graph)).unwrap_err();
    assert_eq!(error.find::<AuthoredId>(), Some(&AuthoredId::new(0, 7)));
}

/// What a callee compiled degraded is a warning of the compile calling it,
/// pointing at the UiNode that placed the call.
#[test]
fn a_callee_s_warning_points_at_the_node_placing_it() {
    let (_, interface) = red_scene();
    let degraded = Callee::new("a degraded scene", None, |_| {
        Box::pin(async move {
            let graph = flat_color_initial(ColorValue::new(1., 0., 0., 1.));
            let graph: Box<dyn ErasedHirNode> = Box::new(graph);
            Ok((graph, vec![utils::user_error!("it built degraded")]))
        })
    });
    let mut call = HirCall::new(
        "degraded",
        &interface,
        &BoundTypes::default(),
        degraded,
        UpdateRate::EveryFrame,
    )
    .unwrap();
    call.call_site = Some(UiNodePath::of_ui_node(AuthoredId::new(0, 7)));
    let mut graph = IrGraph::new();
    let call = graph.add_forwarding(call);
    graph.set_output(call.unwrap().output_pin().unwrap());
    let warnings = codegen_with_warnings(&graph).unwrap();
    let [warning] = warnings.as_slice() else {
        panic!("expected one warning, got {warnings:?}");
    };
    assert_eq!(warning.find::<AuthoredId>(), Some(&AuthoredId::new(0, 7)));
}

/// A body nested in a body compiles in a task of its own, started once the
/// outer body expands: a switcher whose scene is itself a switcher.
#[test]
fn a_body_nested_in_a_body_compiles() {
    let mut graph = HirGraph::new();
    let inner = {
        let mut inner_graph = HirGraph::new();
        let mut inner = switcher_in(&mut inner_graph);
        add_clip(&mut inner, Box::new(scene_declaring("inner_scene")));
        let inner = inner_graph.add_node(inner);
        inner_graph.set_output(inner);
        inner_graph
    };
    let mut outer = switcher_in(&mut graph);
    add_clip(&mut outer, Box::new(inner));
    let outer = graph.add_node(outer);
    graph.set_output(outer);

    let executable = compile_blocking(Box::new(graph)).unwrap();
    assert!(
        executable
            .stored_reads()
            .unwrap()
            .iter()
            .any(|read| read.key == test_key("inner_scene"))
    );
}

/// A gated body compiles through the same passes as the root: an sRGB image
/// it resizes, which a resize reads in linear light, gets its conversion
/// inside the body's own function.
#[test]
fn a_gated_body_gets_its_conversions() {
    let body = {
        let mut body = HirGraph::new();
        let size = body.render_size();
        let mut image = HirUninitializedImage::new(Stored::SRGB_U8_STRAIGHT);
        image.size.connect(size);
        let image = body.add_node(image);
        let mut resized = HirResizeImage::new(image).unwrap();
        resized
            .placement
            .connect(body.add_node(HirConstant::new(ResizePlacement::Fit)));
        resized
            .filter
            .connect(body.add_node(HirConstant::new(InterpolationFilter::Linear)));
        resized.target_size.connect(size);
        let resized = body.add_node(resized);
        body.set_output(resized);
        body
    };
    let mut graph = HirGraph::new();
    let mut switcher = switcher_in(&mut graph);
    add_clip(&mut switcher, Box::new(body));
    let switcher = graph.add_node(switcher);
    graph.set_output(switcher);

    let executable = compile_blocking(Box::new(graph)).unwrap();
    let entry = executable.entry_function();
    let converting_callees = executable
        .functions()
        .filter(|(_, function)| !Arc::ptr_eq(function, entry))
        .filter(|(_, function)| {
            function
                .code
                .operations
                .iter()
                .any(|operation| matches!(operation, Operation::ConvertImage(_)))
        })
        .count();
    assert_eq!(converting_callees, 1);
}

fn slot_id(id: &str) -> SlotId {
    SlotId::new(id).unwrap()
}

fn member(id: &str, data_type: DataType) -> Member {
    Member {
        id: slot_id(id),
        slot_type: data_type.as_slot().unwrap().clone(),
        role: None,
    }
}

/// A number `a` and an integer `b`.
fn number_and_integer() -> Bundle {
    Bundle::new(
        vec![
            member("a", DataType::NUMBER),
            member("b", DataType::INTEGER),
        ],
        false,
    )
    .unwrap()
}

/// `number_and_integer`, of 1.0 and 2.
fn add_pair(graph: &mut HirGraph) -> OutputPin<TypedAtConstruction> {
    let mut pair = HirBundle::new(number_and_integer());
    pair.input_pin("a")
        .unwrap()
        .connect(graph.add_node(HirConstant::new(NumberValue(1.0))))
        .unwrap();
    pair.input_pin("b")
        .unwrap()
        .connect(graph.add_node(HirConstant::new(IntegerValue(2))))
        .unwrap();
    graph.add_node(pair)
}

/// A scene outputting `add_pair` as its Bundle output `pair`, and its
/// interface.
fn pair_scene() -> (Callee, Interface) {
    let mut graph = HirGraph::new();
    let pair = add_pair(&mut graph);
    graph.add_output("pair", pair);
    let members = vec![
        output_slot("a", DataType::NUMBER).contract,
        output_slot("b", DataType::INTEGER).contract,
    ];
    let interface = Interface {
        inputs: Vec::new(),
        outputs: vec![OutputSlot::new(OutputSlotContract::bundle(
            slot_id("pair"),
            BundleContract::new(members, false).unwrap(),
        ))],
    };
    (Callee::compiling("a pair", graph), interface)
}

/// The constant each output of `function` reads.
fn constant_outputs(function: &DataFunction) -> Vec<Value> {
    function
        .code
        .output_pins()
        .map(|operand| match operand {
            Operand::Constant(index) => function.code.constant(index).unwrap().clone(),
            other => panic!("expected a constant output, got {other:?}"),
        })
        .collect()
}

/// A Bundle output is one function output per member, in order.
#[test]
fn a_bundle_output_codegens_to_one_output_per_member() {
    let mut graph = HirGraph::new();
    let pair = add_pair(&mut graph);
    graph.set_output(pair);
    let executable = compile_blocking(Box::new(graph)).unwrap();
    assert_eq!(
        constant_outputs(executable.entry_function()),
        [NumberValue(1.0).into_value(), IntegerValue(2).into_value()]
    );
}

/// Reading one member of a call's Bundle output reads that member's output
/// of the call alone.
#[test]
fn reading_one_member_of_a_call_reads_its_output_alone() {
    let (scene, interface) = pair_scene();
    let mut graph = HirGraph::new();
    let call = graph.add_node(
        HirCall::new(
            "pair",
            &interface,
            &BoundTypes::default(),
            scene,
            UpdateRate::EveryFrame,
        )
        .unwrap(),
    );
    let b = {
        let mut b = HirBundleMember::new(number_and_integer(), &slot_id("b")).unwrap();
        b.bundle.connect(call.output_pin().unwrap()).unwrap();
        graph.add_node(b)
    };
    graph.set_output(b);
    let executable = compile_blocking(Box::new(graph)).unwrap();
    let function = executable.entry_function();
    let call = op_index_where(function, |op| matches!(op, Operation::Call(_)));
    assert_eq!(
        function.code.output_pins().collect::<Vec<_>>(),
        [Operand::Op {
            op: OpIndex(call),
            output: 1
        }]
    );
}

/// A scene reading the integer `b` of its Bundle input `only_b`, which it
/// outputs, and its interface.
fn reads_b() -> (Callee, Interface) {
    let only_b = Bundle::new(vec![member("b", DataType::INTEGER)], false).unwrap();
    let mut graph = HirGraph::new();
    let parameter = graph.add_node(HirParameterDyn::new(
        0,
        DataType::Slot(SlotType::bundle(only_b.clone())),
    ));
    let b = {
        let mut b = HirBundleMember::new(only_b, &slot_id("b")).unwrap();
        b.bundle.connect(parameter).unwrap();
        graph.add_node(b)
    };
    graph.set_output(b);
    let member = InputSlotContract::new(
        slot_id("b"),
        LeafType::single(ValueType::Integer),
        AcceptedEncodings::only(Encoding::Integer),
    );
    let interface = Interface {
        inputs: vec![InputSlot::new(InputSlotContract::bundle(
            slot_id("only_b"),
            BundleContract::new(vec![member], false).unwrap(),
        ))],
        outputs: vec![output_slot("output", DataType::INTEGER)],
    };
    (Callee::compiling("reads b", graph), interface)
}

/// A Bundle holding more members than a slot asks plugs into it, and passes
/// only the member asked; one holding fewer does not plug.
#[test]
fn a_bundle_with_an_extra_member_connects_as_is_into_a_slot_asking_fewer() {
    let (scene, interface) = reads_b();
    let mut graph = HirGraph::new();
    let pair = add_pair(&mut graph);
    let mut call = HirCall::new(
        "reads b",
        &interface,
        &BoundTypes::default(),
        scene,
        UpdateRate::EveryFrame,
    )
    .unwrap();
    call.input_pin("only_b").unwrap().connect(pair).unwrap();
    let only_b = call.input_pin("only_b").unwrap().pin_type();
    let call = graph.add_node(call);
    graph.set_output(call.output_pin().unwrap());

    let mut asks_more = HirBundleMember::new(number_and_integer(), &slot_id("a")).unwrap();
    let fewer = OutputPin::new_typed(OutputPinAddress::new(NodeIndex(0)), only_b);
    assert!(asks_more.bundle.connect(fewer).is_err());

    let executable = compile_blocking(Box::new(graph)).unwrap();
    let function = executable.entry_function();
    let call = function
        .code
        .operations
        .iter()
        .find_map(|operation| match operation {
            Operation::Call(call) => Some(call),
            _ => None,
        })
        .unwrap();
    let [argument] = call.arguments.as_slice() else {
        panic!("expected one argument, got {:?}", call.arguments);
    };
    let Operand::Constant(index) = argument.from else {
        panic!("expected a constant argument, got {:?}", argument.from);
    };
    assert_eq!(
        function.code.constant(index).unwrap(),
        &IntegerValue(2).into_value()
    );
}

/// A Bundle nested in a Bundle flattens depth first: the inner one's members
/// in place of it.
#[test]
fn a_nested_bundle_flattens_by_member_path() {
    let pair_and_c = Bundle::new(
        vec![
            Member {
                id: slot_id("pair"),
                slot_type: SlotType::bundle(number_and_integer()),
                role: None,
            },
            member("c", DataType::NUMBER),
        ],
        false,
    )
    .unwrap();
    let mut graph = HirGraph::new();
    let pair = add_pair(&mut graph);
    let outer = {
        let mut outer = HirBundle::new(pair_and_c);
        outer.input_pin("pair").unwrap().connect(pair).unwrap();
        outer
            .input_pin("c")
            .unwrap()
            .connect(graph.add_node(HirConstant::new(NumberValue(3.0))))
            .unwrap();
        graph.add_node(outer)
    };
    graph.set_output(outer);
    let executable = compile_blocking(Box::new(graph)).unwrap();
    assert_eq!(
        constant_outputs(executable.entry_function()),
        [
            NumberValue(1.0).into_value(),
            IntegerValue(2).into_value(),
            NumberValue(3.0).into_value()
        ]
    );
}

/// A Bundle parameter is one parameter per part, each playing its own
/// member's role, and the parameters after it are numbered past its parts.
#[test]
fn a_bundle_parameters_parts_play_their_members_roles() {
    let time = Role::Inherited(InheritedRole::Clock(slots::ClockRole::CurrentTime));
    let clock = Bundle::new(
        vec![
            Member {
                role: Some(time.clone()),
                ..member(
                    "time",
                    DataType::Slot(InheritedRole::Clock(slots::ClockRole::CurrentTime).slot_type()),
                )
            },
            member("other", DataType::INTEGER),
        ],
        false,
    )
    .unwrap();
    let mut graph = HirGraph::new();
    let parameter =
        graph.add_parameter_dyn("clock", DataType::Slot(SlotType::bundle(clock.clone())));
    let other = {
        let mut other = HirBundleMember::new(clock, &slot_id("other")).unwrap();
        other.bundle.connect(parameter).unwrap();
        graph.add_node(other)
    };
    let size = graph.render_size();
    graph.add_output("other", other);
    graph.add_output("size", size);
    let executable = compile_blocking(Box::new(graph)).unwrap();
    let parameters = &executable.entry_function().code.parameters;
    assert_eq!(parameters[&0].role, Some(time));
    assert_eq!(parameters[&1].role, None);
    assert_eq!(
        parameters[&2].role,
        Some(Role::Inherited(InheritedRole::render_size()))
    );
}

/// Two readers of the audio role share one role parameter, which asks the driver for the
/// longer of their windows.
#[test]
fn two_audio_readers_ask_for_the_longer_window_once() {
    let mut graph = HirGraph::new();
    let short = graph.add_node(HirAudioWindow::new(Duration::from_millis(100)));
    let long = graph.add_node(HirAudioWindow::new(Duration::from_secs(2)));
    graph.add_output("short", short);
    graph.add_output("long", long);
    let executable = compile_blocking(Box::new(graph)).unwrap();
    assert_eq!(
        audio_parts(&executable),
        audio_parts_asking(Duration::from_secs(2))
    );
}

/// A scene hearing a longer window than its caller makes the caller's audio role parameter
/// ask for that window: the role is forwarded at the longest of its readers, whether the scene's
/// interface lists it or only its compile finds it read (`PassesRoles::roles_read`).
#[test]
fn a_nested_scene_s_longer_window_is_forwarded_to_its_caller() {
    let long = Duration::from_secs(2);
    for listed in [true, false] {
        let mut graph = HirGraph::new();
        let call = graph.add_node(hearing(long, listed));
        let short = graph.add_node(HirAudioWindow::new(Duration::from_millis(100)));
        graph.add_output("rate", call.output_pin().unwrap());
        graph.add_output("short", short);
        let executable = compile_blocking(Box::new(graph)).unwrap();
        assert_eq!(
            audio_parts(&executable),
            audio_parts_asking(long),
            "listed in the interface: {listed}"
        );
    }
}

/// A body hearing a short window, whose compile finds it hears a longer one - through a call whose
/// interface does not list it -, widens its audio parameter: its container's pin, playing the
/// short window, takes the longer one, and so does the root's parameter feeding it.
#[test]
fn a_body_whose_compile_hears_a_longer_window_is_passed_it() {
    let long = Duration::from_secs(2);
    let rate = || DataType::Slot(SlotType::Leaf(LeafType::single(ValueType::Frequency)));
    let some = HirGraph::of_one_parameter::<DtyBytes, _>("bytes", |body, _| {
        hearing_short_then_long(body, long)
    });
    let none = {
        let mut none = HirGraph::new();
        let rate = none.add_node(HirConstant::new(FrequencyValue(48000.0)));
        none.set_output(rate);
        none
    };
    let mut graph = HirGraph::new();
    let file = {
        let mut file = HirLoadFile::new();
        file.path
            .connect(graph.add_node(HirConstant::new(PathValue::new("a.wav"))));
        graph.add_node(file)
    };
    let mut match_option =
        HirMatchOption::new(DataType::BYTES, rate(), Box::new(some), Box::new(none));
    match_option.option.connect(file).unwrap();
    let heard = graph.add_node(match_option);
    graph.add_output("rate", heard);

    let executable = compile_blocking(Box::new(graph)).unwrap();
    assert_eq!(audio_parts(&executable), audio_parts_asking(long));
}

/// A call whose interface lists a short window of the audio, of a scene whose compile finds it
/// hears a longer one: the call's argument takes the longer one, and so does its caller's
/// parameter.
#[test]
fn a_call_whose_compile_hears_a_longer_window_is_passed_it() {
    let long = Duration::from_secs(2);
    let short = Duration::from_millis(100);
    let mut scene = HirGraph::new();
    let rate = hearing_short_then_long(&mut scene, long);
    scene.set_output(rate);
    let interface = Interface {
        inputs: vec![InputSlot::of_inherited_role(InheritedRole::Audio {
            history: short,
        })],
        outputs: vec![OutputSlot::new(OutputSlotContract::new(
            SlotId::new("rate").unwrap(),
            LeafType::single(ValueType::Frequency),
            ProducedEncoding::AtRuntime,
        ))],
    };
    let mut graph = HirGraph::new();
    let call = HirCall::new(
        "hears short",
        &interface,
        &BoundTypes::default(),
        Callee::compiling("hears short, then long", scene),
        UpdateRate::EveryFrame,
    )
    .unwrap();
    let call = graph.add_node(call);
    graph.add_output("rate", call.output_pin().unwrap());

    let executable = compile_blocking(Box::new(graph)).unwrap();
    assert_eq!(audio_parts(&executable), audio_parts_asking(long));
}

/// Into `graph`, a read of a short window of the audio, and a call hearing `long`, which only its
/// compile finds: the rate the call gives.
fn hearing_short_then_long(graph: &mut HirGraph, long: Duration) -> OutputPin<TypedAtConstruction> {
    graph.add_node(HirAudioWindow::new(Duration::from_millis(100)));
    graph.add_node(hearing(long, false)).output_pin().unwrap()
}

/// A call of a scene hearing `history` of the audio, its interface listing that role where
/// `listed`, else only its compile finding it read.
fn hearing(history: Duration, listed: bool) -> HirCall {
    let callee = {
        let mut scene = HirGraph::new();
        let window = scene.add_node(HirAudioWindow::new(history));
        let mut rate =
            HirBundleMember::new(Bundle::from(audio_table()), &audio_sample_rate_id()).unwrap();
        rate.bundle.connect(window).unwrap();
        let rate = scene.add_node(rate);
        scene.set_output(rate);
        Callee::compiling("hears", scene)
    };
    let interface = Interface {
        inputs: (listed.then(|| InputSlot::of_inherited_role(InheritedRole::Audio { history })))
            .into_iter()
            .collect(),
        outputs: vec![OutputSlot::new(OutputSlotContract::new(
            SlotId::new("rate").unwrap(),
            LeafType::single(ValueType::Frequency),
            ProducedEncoding::AtRuntime,
        ))],
    };
    HirCall::new(
        "hears",
        &interface,
        &BoundTypes::default(),
        callee,
        UpdateRate::EveryFrame,
    )
    .unwrap()
}

/// The history and the part index of each entry parameter playing the audio role, in the
/// order of the parameters.
fn audio_parts(executable: &Executable) -> Vec<(Duration, usize)> {
    (executable.entry_function().code.parameters.values())
        .filter_map(|parameter| match parameter.role {
            Some(Role::Inherited(InheritedRole::Audio { history })) => {
                Some((history, parameter.role_part))
            }
            _ => None,
        })
        .collect()
}

/// The parts of the one audio role parameter, each asking for `history`.
fn audio_parts_asking(history: Duration) -> Vec<(Duration, usize)> {
    (0..audio_table().members().len())
        .map(|part| (history, part))
        .collect()
}
