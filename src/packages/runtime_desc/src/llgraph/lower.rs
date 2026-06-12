//! Lowers an `LlGraph` (IR) to a `RuntimeGraphDesc` the existing executor runs.
//! Folds `Constant`/`Variable` source nodes into each consumer's `DataSource`,
//! turns operation-output and `GraphInput` connections into
//! `DataSource::NodeOutput`, and validates pin wiring (a required unplugged pin
//! is an error; an unplugged optional texture pin gets the magenta fallback).
//! See `85-IrGraph and OpList.md`.
//!
//! This step is transitional scaffolding: chunk D lowers `LlGraph` straight to
//! the `OpSequence` executable form and deletes both this pass and
//! `RuntimeGraphDesc`.

use super::*;
use std::collections::HashMap;
use utils::Result;

pub fn lower(graph: &LlGraph) -> Result<RuntimeGraphDesc> {
    Lowering::new(graph).run()
}

struct Lowering<'a> {
    graph: &'a LlGraph,
    /// `(consumer node, input pin) -> (producer node, output pin)`.
    incoming: HashMap<(LlNodeIndex, usize), (LlNodeIndex, usize)>,
    /// `RuntimeNodeIndex` for each `LlNode` that survives lowering as a runtime
    /// node (operations + `GraphInput` sources); `None` for folded sources.
    ll_to_runtime: Vec<Option<RuntimeNodeIndex>>,
}

impl<'a> Lowering<'a> {
    fn new(graph: &'a LlGraph) -> Self {
        let mut incoming = HashMap::new();
        for connection in &graph.connections {
            incoming.insert(
                (connection.to_node, connection.to_pin),
                (connection.from_node, connection.from_pin),
            );
        }

        // Assign RuntimeNodeIndex in node order, skipping folded sources, so the
        // add order in `run` matches these indices.
        let mut ll_to_runtime = vec![None; graph.nodes.len()];
        let mut next = 0;
        for (i, node) in graph.nodes.iter().enumerate() {
            if becomes_runtime_node(node) {
                ll_to_runtime[i] = Some(RuntimeNodeIndex(next));
                next += 1;
            }
        }

        Self {
            graph,
            incoming,
            ll_to_runtime,
        }
    }

    fn run(&self) -> Result<RuntimeGraphDesc> {
        let mut desc = RuntimeGraphDesc {
            output_node_index: None,
            nodes: Vec::new(),
            resources: self.graph.resources.clone(),
            variables: self.graph.variables.clone(),
            input_pins: self.graph.signature_input_pins.clone(),
        };

        for (i, node) in self.graph.nodes.iter().enumerate() {
            match node {
                LlNode::Source(SourceNode::GraphInput { slot }) => {
                    desc.add_node(RuntimeNodeDesc::GraphInput { slot: *slot });
                }
                LlNode::Source(
                    SourceNode::Constant(_)
                    | SourceNode::Variable(_)
                    | SourceNode::PingPongRead { .. }
                    | SourceNode::FlatColor { .. },
                ) => {
                    // Folded into consumers' DataSources; not a runtime node.
                }
                LlNode::Operation(operation) => {
                    let runtime_node = self.lower_operation(operation, LlNodeIndex(i))?;
                    desc.add_node(runtime_node);
                }
            }
        }

        if let Some((node, _output_pin)) = self.graph.output {
            desc.output_node_index = Some(self.runtime_index(node)?);
        }

        Ok(desc)
    }

    /// The `RuntimeNodeIndex` a surviving `LlNode` lowered to.
    fn runtime_index(&self, node: LlNodeIndex) -> Result<RuntimeNodeIndex> {
        self.ll_to_runtime[node.0].ok_or_else(|| {
            format!("LlNode {node:?} has no runtime node (it was folded or is out of range)").into()
        })
    }

    /// Resolve what feeds an operation's input pin into a `DataSource`.
    fn resolve_pin(
        &self,
        node: LlNodeIndex,
        pin_index: usize,
        pin: &InputPin,
    ) -> Result<DataSource> {
        let Some(&(from_node, _from_pin)) = self.incoming.get(&(node, pin_index)) else {
            // Unplugged.
            if pin.required {
                return Err(format!(
                    "required input pin '{}' of node {node:?} is unplugged",
                    pin.name
                )
                .into());
            }
            return match pin.pin_type {
                PinType::Image => Ok(DataSource::rgba(1.0, 0.0, 1.0, 1.0)),
                PinType::Value
                | PinType::UniformBuffer
                | PinType::Buffer
                | PinType::MultiChannelBuffer => Err(format!(
                    "optional input pin '{}' of node {node:?} is unplugged and has no fallback for type {:?}",
                    pin.name, pin.pin_type
                )
                .into()),
            };
        };

        match &self.graph.nodes[from_node.0] {
            LlNode::Source(SourceNode::Constant(value)) => Ok(DataSource::Constant(value.clone())),
            LlNode::Source(SourceNode::Variable(id)) => Ok(DataSource::Variable(id.clone())),
            LlNode::Source(SourceNode::PingPongRead { resource_index }) => {
                Ok(DataSource::PingPongRead {
                    resource_index: *resource_index,
                })
            }
            LlNode::Source(SourceNode::FlatColor { r, g, b, a }) => Ok(DataSource::FlatColor {
                r: *r,
                g: *g,
                b: *b,
                a: *a,
            }),
            LlNode::Source(SourceNode::GraphInput { .. }) => {
                Ok(DataSource::NodeOutput(self.runtime_index(from_node)?))
            }
            LlNode::Operation(_) => Ok(DataSource::NodeOutput(self.runtime_index(from_node)?)),
        }
    }

    /// For pins that must be fed by another node's output (images / buffers).
    fn resolve_node_output(
        &self,
        node: LlNodeIndex,
        pin_index: usize,
        pin: &InputPin,
    ) -> Result<RuntimeNodeIndex> {
        match self.resolve_pin(node, pin_index, pin)? {
            DataSource::NodeOutput(index) => Ok(index),
            other => Err(format!(
                "input pin '{}' of node {node:?} expected a node-output connection, got {other:?}",
                pin.name
            )
            .into()),
        }
    }

    fn lower_operation(
        &self,
        operation: &OperationNode,
        node: LlNodeIndex,
    ) -> Result<RuntimeNodeDesc> {
        let label = operation.label.clone();
        let pins = &operation.input_pins;
        Ok(match &operation.kind {
            OperationKind::RenderPass(render_pass) => RuntimeNodeDesc::RenderPass(Box::new(
                self.lower_render_pass(render_pass, node, pins, label)?,
            )),
            OperationKind::LoadImage { is_hot_reloaded } => {
                let path = self.resolve_pin(node, 0, pin(pins, 0, "path")?)?;
                RuntimeNodeDesc::LoadImage(RtnLoadImageDesc {
                    label,
                    path,
                    is_hot_reloaded: *is_hot_reloaded,
                })
            }
            OperationKind::UniformBuffer { size, uniforms } => {
                RuntimeNodeDesc::UniformBuffer(RtnUniformBufferDesc {
                    label,
                    size: *size,
                    uniforms: uniforms.clone(),
                })
            }
            OperationKind::ResizeImage { target_size } => {
                let input_node = self.resolve_node_output(node, 0, pin(pins, 0, "image")?)?;
                let placement = self.resolve_pin(node, 1, pin(pins, 1, "placement")?)?;
                let filter = self.resolve_pin(node, 2, pin(pins, 2, "filter")?)?;
                RuntimeNodeDesc::ResizeImage(RtnResizeImageDesc {
                    label,
                    input_node,
                    target_size: *target_size,
                    behaviour: ResizeBehaviourDesc { placement, filter },
                })
            }
            OperationKind::Switcher(switcher) => {
                let subgraphs = switcher
                    .subgraphs
                    .iter()
                    .map(lower)
                    .collect::<Result<Vec<_>>>()?;
                RuntimeNodeDesc::Switcher(RtnSwitcherDesc {
                    label,
                    subgraphs,
                    active_subgraph_variable_id: switcher.active_subgraph_variable_id.clone(),
                    variables_per_subgraph: switcher.variables_per_subgraph.clone(),
                    reset_time_on_scene_change_variable_id: switcher
                        .reset_time_on_scene_change_variable_id
                        .clone(),
                })
            }
            OperationKind::Subgraph(inner_graph) => {
                let lowered = lower(inner_graph)?;
                let mut input_pin_sources = Vec::with_capacity(pins.len());
                for (pin_index, pin) in pins.iter().enumerate() {
                    let source = if self.incoming.contains_key(&(node, pin_index)) {
                        Some(self.resolve_node_output(node, pin_index, pin)?)
                    } else {
                        None
                    };
                    input_pin_sources.push(source);
                }
                RuntimeNodeDesc::Subgraph(Box::new(RtnSubgraphDesc {
                    label,
                    graph: lowered,
                    input_pin_sources,
                }))
            }
            OperationKind::AudioInput {
                input_duration,
                output_sample_count,
            } => RuntimeNodeDesc::AudioInput(RtnAudioInputDesc {
                label,
                input_duration: *input_duration,
                output_sample_count: *output_sample_count,
            }),
            OperationKind::FFT {
                output_sample_count,
            } => {
                let input_node = self.resolve_node_output(node, 0, pin(pins, 0, "audio")?)?;
                RuntimeNodeDesc::FFT(RtnFFTDesc {
                    label,
                    input_node,
                    output_sample_count: *output_sample_count,
                })
            }
            OperationKind::AudioVolume => {
                let input_node = self.resolve_node_output(node, 0, pin(pins, 0, "audio")?)?;
                RuntimeNodeDesc::AudioVolume(RtnAudioVolumeDesc { label, input_node })
            }
            OperationKind::PerChannel(inner) => {
                let input_node = self.resolve_node_output(node, 0, pin(pins, 0, "audio")?)?;
                // The inner operation's buffer input is fed per-channel by the
                // decorator at runtime, not by a graph connection - so its
                // `input_node` mirrors the decorator's (matching today's compiler).
                let inner_node = self.lower_decorator_inner(inner, input_node)?;
                RuntimeNodeDesc::PerChannel(RtnPerChannelDesc {
                    input_node,
                    inner_node: Box::new(inner_node),
                })
            }
            OperationKind::VideoPlayer {
                path,
                time_variable_id,
            } => RuntimeNodeDesc::VideoPlayer(RtnVideoPlayerDesc {
                label,
                path: path.clone(),
                time_variable_id: time_variable_id.clone(),
            }),
        })
    }

    fn lower_render_pass(
        &self,
        render_pass: &LlRenderPass,
        node: LlNodeIndex,
        pins: &[InputPin],
        label: Option<String>,
    ) -> Result<RtnRenderPassDesc> {
        let mut bind_groups = Vec::with_capacity(render_pass.bind_groups.len());
        for bind_group in &render_pass.bind_groups {
            let mut entries = Vec::with_capacity(bind_group.entries.len());
            for entry in &bind_group.entries {
                let lowered = match entry {
                    LlBindGroupEntry::UniformBuffer { pin: pin_index } => {
                        BindGroupEntryDesc::UniformBuffer(self.resolve_pin(
                            node,
                            *pin_index,
                            pin(pins, *pin_index, "uniform buffer")?,
                        )?)
                    }
                    LlBindGroupEntry::Texture2d {
                        pin: pin_index,
                        filter,
                    } => BindGroupEntryDesc::Texture2d(Texture2dDesc {
                        source: self.resolve_pin(
                            node,
                            *pin_index,
                            pin(pins, *pin_index, "texture")?,
                        )?,
                        filter: *filter,
                    }),
                };
                entries.push(lowered);
            }
            bind_groups.push(BindGroupDesc { entries });
        }
        Ok(RtnRenderPassDesc {
            label,
            pipeline: render_pass.pipeline.clone(),
            bind_groups,
            output_target: render_pass.output_target.clone(),
            output_format: render_pass.output_format,
            output_size: render_pass.output_size.clone(),
        })
    }

    /// Builds a decorator's inner node (FFT / Volume), whose buffer input is
    /// supplied by the decorator rather than a graph connection.
    fn lower_decorator_inner(
        &self,
        inner: &OperationNode,
        input_node: RuntimeNodeIndex,
    ) -> Result<RuntimeNodeDesc> {
        let label = inner.label.clone();
        Ok(match &inner.kind {
            OperationKind::FFT {
                output_sample_count,
            } => RuntimeNodeDesc::FFT(RtnFFTDesc {
                label,
                input_node,
                output_sample_count: *output_sample_count,
            }),
            OperationKind::AudioVolume => {
                RuntimeNodeDesc::AudioVolume(RtnAudioVolumeDesc { label, input_node })
            }
            other => {
                return Err(format!(
                    "PerChannel inner operation must be FFT or AudioVolume, got {other:?}"
                )
                .into());
            }
        })
    }
}

/// True for `LlNode`s that lower to a runtime node (operations + `GraphInput`
/// sources). `Constant`/`Variable` sources fold into consumers' DataSources.
fn becomes_runtime_node(node: &LlNode) -> bool {
    match node {
        LlNode::Source(SourceNode::GraphInput { .. }) => true,
        LlNode::Source(
            SourceNode::Constant(_)
            | SourceNode::Variable(_)
            | SourceNode::PingPongRead { .. }
            | SourceNode::FlatColor { .. },
        ) => false,
        LlNode::Operation(_) => true,
    }
}

fn pin<'a>(pins: &'a [InputPin], index: usize, name: &str) -> Result<&'a InputPin> {
    pins.get(index)
        .ok_or_else(|| format!("missing input pin {index} ('{name}')").into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use values::prelude::{EnumValueBridge, PathValue, Value};

    fn load_image() -> OperationNode {
        OperationNode {
            label: Some("load".to_owned()),
            input_pins: vec![InputPin::required("path", PinType::Value)],
            output_pins: vec![OutputPin::new("image", PinType::Image)],
            kind: OperationKind::LoadImage {
                is_hot_reloaded: false,
            },
        }
    }

    fn resize() -> OperationNode {
        OperationNode {
            label: Some("resize".to_owned()),
            input_pins: vec![
                InputPin::required("image", PinType::Image),
                InputPin::required("placement", PinType::Value),
                InputPin::required("filter", PinType::Value),
            ],
            output_pins: vec![OutputPin::new("image", PinType::Image)],
            kind: OperationKind::ResizeImage {
                target_size: ResizeTarget::RenderSize,
            },
        }
    }

    /// Source nodes fold away (no runtime node), runtime indices skip them, and
    /// operation-output connections become `NodeOutput` of the remapped index.
    #[test]
    fn folds_sources_remaps_indices_and_resolves_node_outputs() {
        let mut graph = LlGraph::default();
        let path = graph.add_source(SourceNode::Constant(Value::Path(PathValue::new("a.png"))));
        let load = graph.add_operation(load_image());
        let resize_node = graph.add_operation(resize());
        let placement = graph.add_source(SourceNode::Constant(ResizePlacement::Fit.to_value()));
        let filter = graph.add_source(SourceNode::Constant(ResizeFilter::Linear.to_value()));

        graph.connect(path, 0, load, 0);
        graph.connect(load, 0, resize_node, 0);
        graph.connect(placement, 0, resize_node, 1);
        graph.connect(filter, 0, resize_node, 2);
        graph.set_output(resize_node, 0);

        let desc = lower(&graph).unwrap();

        // The two Constant sources folded; only the operations remain.
        assert_eq!(desc.nodes.len(), 2);

        let RuntimeNodeDesc::LoadImage(load_desc) = &desc.nodes[0] else {
            panic!("expected LoadImage at index 0");
        };
        assert!(matches!(
            &load_desc.path,
            DataSource::Constant(Value::Path(p)) if p.raw() == std::path::Path::new("a.png")
        ));

        let RuntimeNodeDesc::ResizeImage(resize_desc) = &desc.nodes[1] else {
            panic!("expected ResizeImage at index 1");
        };
        // The image pin's operation-output connection -> NodeOutput of LoadImage,
        // whose runtime index is 0 (sources took no index).
        assert_eq!(resize_desc.input_node, RuntimeNodeIndex(0));
        assert!(matches!(
            resize_desc.behaviour.placement,
            DataSource::Constant(_)
        ));
        assert_eq!(desc.output_node_index, Some(RuntimeNodeIndex(1)));
    }

    /// A `GraphInput` source survives as a runtime node and is referenced via
    /// `NodeOutput`.
    #[test]
    fn graph_input_source_becomes_a_runtime_node() {
        let mut graph = LlGraph::default();
        let input = graph.add_source(SourceNode::GraphInput { slot: 0 });
        let resize_node = graph.add_operation(resize());
        let placement = graph.add_source(SourceNode::Constant(ResizePlacement::Fit.to_value()));
        let filter = graph.add_source(SourceNode::Constant(ResizeFilter::Linear.to_value()));
        graph.connect(input, 0, resize_node, 0);
        graph.connect(placement, 0, resize_node, 1);
        graph.connect(filter, 0, resize_node, 2);
        graph.set_output(resize_node, 0);

        let desc = lower(&graph).unwrap();

        assert!(matches!(
            desc.nodes[0],
            RuntimeNodeDesc::GraphInput { slot: 0 }
        ));
        let RuntimeNodeDesc::ResizeImage(resize_desc) = &desc.nodes[1] else {
            panic!("expected ResizeImage at index 1");
        };
        assert_eq!(resize_desc.input_node, RuntimeNodeIndex(0));
    }

    #[test]
    fn unplugged_required_pin_is_an_error() {
        let mut graph = LlGraph::default();
        let load = graph.add_operation(load_image());
        graph.set_output(load, 0);
        assert!(lower(&graph).is_err());
    }
}
