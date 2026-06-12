//! Raises a (post-finalize) `RuntimeGraphDesc` back into an `LlGraph` - the
//! mechanical inverse of `lower`. A transitional bridge: it lets the runtime
//! reach the `OpSequence` executable form (via `lower`) while the ISF compiler
//! still emits `RuntimeGraphDesc`. Deleted once the compiler builds `LlGraph`
//! natively. See `85-IrGraph and OpList.md`.
//!
//! `raise(desc)` then `lower(...)` round-trips to a byte-identical desc:
//! operations keep their original order (so `RuntimeNodeIndex`es line up) and
//! `Constant`/`Variable`/`PingPongRead`/`FlatColor` inputs become source nodes
//! that `lower` folds straight back.

use super::*;
use utils::Result;

pub fn raise(desc: &RuntimeGraphDesc) -> Result<LlGraph> {
    let mut graph = LlGraph {
        resources: desc.resources.clone(),
        variables: desc.variables.clone(),
        signature_input_pins: desc.input_pins.clone(),
        ..LlGraph::default()
    };

    // Pass 1: create one LlNode per runtime node, in order (so lowering re-derives
    // the same RuntimeNodeIndexes), stashing each operation's per-pin sources.
    let mut runtime_to_ll: Vec<LlNodeIndex> = Vec::with_capacity(desc.nodes.len());
    let mut pending: Vec<Vec<Option<DataSource>>> = Vec::with_capacity(desc.nodes.len());
    for node_desc in &desc.nodes {
        if let RuntimeNodeDesc::GraphInput { slot } = node_desc {
            runtime_to_ll.push(graph.add_source(SourceNode::GraphInput { slot: *slot }));
            pending.push(Vec::new());
        } else {
            let (operation, pin_sources) = raise_operation(node_desc)?;
            runtime_to_ll.push(graph.add_operation(operation));
            pending.push(pin_sources);
        }
    }

    // Pass 2: wire each operation's pins (source nodes are appended after the
    // operations, so they fold away without shifting operation indices).
    for (runtime_index, pin_sources) in pending.iter().enumerate() {
        let to_node = runtime_to_ll[runtime_index];
        for (pin_index, source) in pin_sources.iter().enumerate() {
            if let Some(source) = source {
                connect_source(&mut graph, &runtime_to_ll, to_node, pin_index, source)?;
            }
        }
    }

    if let Some(output) = desc.output_node_index {
        graph.set_output(runtime_to_ll[output.0], 0);
    }

    Ok(graph)
}

fn connect_source(
    graph: &mut LlGraph,
    runtime_to_ll: &[LlNodeIndex],
    to_node: LlNodeIndex,
    to_pin: usize,
    source: &DataSource,
) -> Result<()> {
    let from_node = match source {
        DataSource::NodeOutput(index) => runtime_to_ll[index.0],
        DataSource::Constant(value) => graph.add_source(SourceNode::Constant(value.clone())),
        DataSource::Variable(id) => graph.add_source(SourceNode::Variable(id.clone())),
        DataSource::PingPongRead { resource_index } => graph.add_source(SourceNode::PingPongRead {
            resource_index: *resource_index,
        }),
        DataSource::FlatColor { r, g, b, a } => graph.add_source(SourceNode::FlatColor {
            r: *r,
            g: *g,
            b: *b,
            a: *a,
        }),
        DataSource::InputPin { pin_index } => {
            return Err(format!(
                "raise saw DataSource::InputPin {{ pin_index: {pin_index} }} - the desc was not finalized"
            )
            .into());
        }
    };
    graph.connect(from_node, 0, to_node, to_pin);
    Ok(())
}

/// Returns the operation node (pins + kind, no connections yet) and the ordered
/// per-pin sources to wire in pass 2 (`None` = an unplugged pin).
fn raise_operation(node: &RuntimeNodeDesc) -> Result<(OperationNode, Vec<Option<DataSource>>)> {
    let label = node.label().map(str::to_owned);
    let image_output = vec![OutputPin::new("output", PinType::Image)];

    let (input_pins, output_pins, kind, pin_sources) = match node {
        RuntimeNodeDesc::GraphInput { .. } => {
            return Err("raise_operation called on a GraphInput (it is a source node)".into());
        }
        RuntimeNodeDesc::RenderPass(pass) => {
            let mut input_pins = Vec::new();
            let mut pin_sources = Vec::new();
            let mut bind_groups = Vec::with_capacity(pass.bind_groups.len());
            for bind_group in &pass.bind_groups {
                let mut entries = Vec::with_capacity(bind_group.entries.len());
                for entry in &bind_group.entries {
                    let pin = input_pins.len();
                    let lowered = match entry {
                        BindGroupEntryDesc::UniformBuffer(source) => {
                            input_pins.push(InputPin::required("uniforms", PinType::UniformBuffer));
                            pin_sources.push(Some(source.clone()));
                            LlBindGroupEntry::UniformBuffer { pin }
                        }
                        BindGroupEntryDesc::Texture2d(desc) => {
                            input_pins.push(InputPin::required("texture", PinType::Image));
                            pin_sources.push(Some(desc.source.clone()));
                            LlBindGroupEntry::Texture2d {
                                pin,
                                filter: desc.filter,
                            }
                        }
                    };
                    entries.push(lowered);
                }
                bind_groups.push(LlBindGroup { entries });
            }
            let kind = OperationKind::RenderPass(Box::new(LlRenderPass {
                pipeline: pass.pipeline.clone(),
                bind_groups,
                output_target: pass.output_target.clone(),
                output_format: pass.output_format,
                output_size: pass.output_size.clone(),
            }));
            (input_pins, image_output, kind, pin_sources)
        }
        RuntimeNodeDesc::LoadImage(load) => (
            vec![InputPin::required("path", PinType::Value)],
            image_output,
            OperationKind::LoadImage {
                is_hot_reloaded: load.is_hot_reloaded,
            },
            vec![Some(load.path.clone())],
        ),
        RuntimeNodeDesc::UniformBuffer(ubo) => (
            Vec::new(),
            vec![OutputPin::new("uniforms", PinType::UniformBuffer)],
            OperationKind::UniformBuffer {
                size: ubo.size,
                uniforms: ubo.uniforms.clone(),
            },
            Vec::new(),
        ),
        RuntimeNodeDesc::ResizeImage(resize) => (
            vec![
                InputPin::required("image", PinType::Image),
                InputPin::required("placement", PinType::Value),
                InputPin::required("filter", PinType::Value),
            ],
            image_output,
            OperationKind::ResizeImage {
                target_size: resize.target_size,
            },
            vec![
                Some(DataSource::NodeOutput(resize.input_node)),
                Some(resize.behaviour.placement.clone()),
                Some(resize.behaviour.filter.clone()),
            ],
        ),
        RuntimeNodeDesc::Switcher(switcher) => {
            let subgraphs = switcher
                .subgraphs
                .iter()
                .map(raise)
                .collect::<Result<Vec<_>>>()?;
            let kind = OperationKind::Switcher(LlSwitcher {
                subgraphs,
                active_subgraph_variable_id: switcher.active_subgraph_variable_id.clone(),
                variables_per_subgraph: switcher.variables_per_subgraph.clone(),
                reset_time_on_scene_change_variable_id: switcher
                    .reset_time_on_scene_change_variable_id
                    .clone(),
            });
            (Vec::new(), image_output, kind, Vec::new())
        }
        RuntimeNodeDesc::Subgraph(subgraph) => {
            let inner = raise(&subgraph.graph)?;
            let input_pins = subgraph
                .input_pin_sources
                .iter()
                .map(|_| InputPin {
                    name: "input".to_owned(),
                    description: None,
                    pin_type: PinType::Image,
                    metadata: None,
                    required: false,
                })
                .collect();
            let pin_sources = subgraph
                .input_pin_sources
                .iter()
                .map(|source| source.map(DataSource::NodeOutput))
                .collect();
            (
                input_pins,
                image_output,
                OperationKind::Subgraph(Box::new(inner)),
                pin_sources,
            )
        }
        RuntimeNodeDesc::AudioInput(audio) => (
            Vec::new(),
            vec![OutputPin::new("audio", PinType::MultiChannelBuffer)],
            OperationKind::AudioInput {
                input_duration: audio.input_duration,
                output_sample_count: audio.output_sample_count,
            },
            Vec::new(),
        ),
        RuntimeNodeDesc::FFT(fft) => (
            vec![InputPin::required("audio", PinType::MultiChannelBuffer)],
            vec![OutputPin::new("spectrum", PinType::MultiChannelBuffer)],
            OperationKind::FFT {
                output_sample_count: fft.output_sample_count,
            },
            vec![Some(DataSource::NodeOutput(fft.input_node))],
        ),
        RuntimeNodeDesc::AudioVolume(volume) => (
            vec![InputPin::required("audio", PinType::Buffer)],
            vec![OutputPin::new("volume", PinType::Value)],
            OperationKind::AudioVolume,
            vec![Some(DataSource::NodeOutput(volume.input_node))],
        ),
        RuntimeNodeDesc::PerChannel(per_channel) => {
            let inner = raise_decorator_inner(&per_channel.inner_node)?;
            (
                vec![InputPin::required("audio", PinType::MultiChannelBuffer)],
                vec![OutputPin::new("output", PinType::MultiChannelBuffer)],
                OperationKind::PerChannel(Box::new(inner)),
                vec![Some(DataSource::NodeOutput(per_channel.input_node))],
            )
        }
        RuntimeNodeDesc::VideoPlayer(video) => (
            Vec::new(),
            image_output,
            OperationKind::VideoPlayer {
                path: video.path.clone(),
                time_variable_id: video.time_variable_id.clone(),
            },
            Vec::new(),
        ),
    };

    Ok((
        OperationNode {
            label,
            input_pins,
            output_pins,
            kind,
        },
        pin_sources,
    ))
}

/// Reconstructs a decorator's inner operation (FFT / AudioVolume). Its buffer
/// input is supplied per-channel by the decorator at runtime, so its pin is left
/// unplugged - `lower` re-derives the inner's `input_node` from the decorator.
fn raise_decorator_inner(inner: &RuntimeNodeDesc) -> Result<OperationNode> {
    let label = inner.label().map(str::to_owned);
    let kind = match inner {
        RuntimeNodeDesc::FFT(fft) => OperationKind::FFT {
            output_sample_count: fft.output_sample_count,
        },
        RuntimeNodeDesc::AudioVolume(_) => OperationKind::AudioVolume,
        other => {
            return Err(format!(
                "raise: PerChannel inner node must be FFT or AudioVolume, got {other:?}"
            )
            .into());
        }
    };
    Ok(OperationNode {
        label,
        input_pins: vec![InputPin {
            name: "audio".to_owned(),
            description: None,
            pin_type: PinType::Buffer,
            metadata: None,
            required: false,
        }],
        output_pins: vec![OutputPin::new("output", PinType::Buffer)],
        kind,
    })
}
