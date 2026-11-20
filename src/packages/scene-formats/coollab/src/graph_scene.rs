//! The node graph as a scene: placed in another graph like any scene, it
//! takes what its Input UiNodes declare and gives what its Output UiNodes
//! do, and is built by lowering its UiGraph (`ui_graph::build_scene_graph`).
//! See `266-Graph Scenes.md`.

use crate::UiNodeKind;
use crate::ui_graph::{UiGraph, UiNodeIndex, build_scene_graph, upstream_of};
use compiler::BoundSlots;
use compiler::data_graph::DataGraph;
use runtime::operations::UpdateRate;
use scene_format::{CallableScenes, SceneFormat};
use slots::{ClockRole, InheritedRole, InputSlot, Interface, OutputSlot, SlotId, SlotPath};
use std::collections::HashSet;
use tasks::TaskContext;
use utils::{Error, Result, ResultExt};

/// A graph scene, and the scenes its UiNodes run, as they were when it was
/// derived: whoever derives it derives it again when one of those changes.
/// Not a file: a graph lives in its project's document.
#[derive(Debug, Clone)]
pub struct GraphScene {
    graph: UiGraph,
    scenes: CallableScenes,
    /// Its interface, read once: what its graph is built against.
    interface: Result<Interface>,
}

impl GraphScene {
    /// `graph`, whose UiNodes run scenes of `scenes`.
    pub fn new(graph: UiGraph, scenes: CallableScenes) -> Self {
        let interface = graph_interface(&graph, &scenes);
        Self {
            graph,
            scenes,
            interface,
        }
    }
}

impl SceneFormat for GraphScene {
    fn interface(&self) -> Result<(Interface, Vec<Error>)> {
        Ok((self.interface.clone()?, Vec::new()))
    }

    async fn build_graph(
        &self,
        _: &str,
        bound: &BoundSlots,
        _: &TaskContext,
    ) -> Result<(DataGraph, Vec<Error>)> {
        let interface = self.interface.as_ref().map_err(Error::clone)?;
        build_scene_graph(&self.graph, &self.scenes, interface, bound)
    }
}

/// What a graph whose UiNodes run scenes of `scenes` takes and gives: an
/// input per Input UiNode, an output per Output UiNode, each in
/// [`sort_in_interface_order`]; then an input per inherited role its
/// UiNodes read ([`inherited_roles`]), which its callers fill.
// TODO(Slots) in the order and groups the user authors, in an inputs list of
// the scene's properties (the plan's section K).
pub fn graph_interface(ui_graph: &UiGraph, scenes: &CallableScenes) -> Result<Interface> {
    let mut inputs: Vec<InputSlot> = Vec::new();
    let mut outputs: Vec<OutputSlot> = Vec::new();
    for node in &ui_graph.nodes {
        let at_node = || format!("the node '{}'", node.instance_label);
        match &node.kind {
            UiNodeKind::Scene(_) | UiNodeKind::InheritedInput(_) | UiNodeKind::Value(_) => {}
            UiNodeKind::Input(input) => inputs.push(
                input
                    .interface_slot(node.input_default.as_ref())
                    .with_context(at_node)?,
            ),
            UiNodeKind::Output(output) => {
                outputs.push(output.interface_slot().with_context(at_node)?);
            }
        }
    }
    sort_in_interface_order(&mut inputs, |input| (input.label(), &input.contract.id));
    sort_in_interface_order(&mut outputs, |output| (output.label(), &output.contract.id));
    inputs.extend(
        inherited_roles(ui_graph, scenes)?
            .into_iter()
            .map(InputSlot::of_inherited_role),
    );
    let interface = Interface {
        inputs,
        outputs,
        functions: Vec::new(),
    };
    interface
        .verify()
        .fix("delete one of them, and add it again")?;
    Ok(interface)
}

/// Sorts the inputs or the outputs of a graph, each `(label, id)` as
/// `key_of` reads it, as its interface lists them: by label, then by id,
/// since two may share a label.
pub fn sort_in_interface_order<T>(items: &mut [T], key_of: impl Fn(&T) -> (&str, &SlotId)) {
    items.sort_by(|a, b| key_of(a).cmp(&key_of(b)));
}

/// The inherited roles the lowering of `ui_graph` reads, sorted by id:
/// those of each UiNode an Output depends on - a Time, Date or Render Size
/// Input reading one, a placed scene's role inputs no wire overrides, the
/// render size where an image input of one is plugged with black, the
/// clock a UiNode at a fixed rate is ticked on. Its graph declares them
/// before lowering any UiNode, in this order, so the parameters its calls
/// pass are the ones its function reads: `build_scene_graph` checks the
/// lowering read no other. A scene that does not load gives none: the
/// graph does not build.
fn inherited_roles(ui_graph: &UiGraph, scenes: &CallableScenes) -> Result<Vec<InheritedRole>> {
    let mut roles: Vec<InheritedRole> = Vec::new();
    let mut add = |role: InheritedRole| {
        if !roles.contains(&role) {
            roles.push(role);
        }
    };
    let outputs: Vec<UiNodeIndex> = ui_graph.output_nodes().map(|(index, _)| index).collect();
    let wired_inputs: HashSet<(UiNodeIndex, &SlotPath)> = ui_graph
        .connections
        .iter()
        .map(|wire| (wire.to, &wire.to_input))
        .collect();
    for index in upstream_of(ui_graph, &outputs)? {
        let Some(node) = ui_graph.nodes.get(index.0) else {
            continue;
        };
        if let UiNodeKind::InheritedInput(input) = &node.kind {
            add(input.role.clone());
        }
        let Some(scene) = node.kind.scene() else {
            continue;
        };
        if let UpdateRate::Fixed(_) = node.update_rate {
            add(InheritedRole::Clock(ClockRole::CurrentTime));
            add(InheritedRole::Clock(ClockRole::TimeJump));
        }
        let Some(interface) = scenes.interface(scene) else {
            continue;
        };
        for input in &interface.inputs {
            let contract = &input.contract;
            let path = SlotPath::of_slot(contract.id.clone());
            let wired = wired_inputs.contains(&(index, &path));
            if let Some(role) = contract.role.as_ref().and_then(|role| role.inherited()) {
                if !wired {
                    add(role.clone());
                }
                continue;
            }
            if contract.slot_type().is_image() && !wired {
                add(InheritedRole::render_size());
            }
        }
    }
    roles.sort_by_key(InheritedRole::slot_id);
    Ok(roles)
}
