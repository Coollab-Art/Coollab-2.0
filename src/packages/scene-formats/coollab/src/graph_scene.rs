//! The node graph as a scene: placed in another graph like any scene, it
//! takes what its Input UiNodes declare and gives what its Output UiNodes
//! do, and is built by lowering its UiGraph (`ui_graph::build_scene_graph`).

use crate::UiNodeKind;
use crate::ui_graph::{UiGraph, UiNodeIndex, build_scene_graph};
use compiler::BoundSlots;
use compiler::data_graph::DataGraph;
use runtime::operations::UpdateRate;
use scene_format::{CallableScenes, SceneFormat};
use slots::{ClockRole, InheritedRole, InputSlot, Interface, OutputSlot, SlotPath};
use tasks::TaskContext;
use utils::{Error, Result, ResultExt};

/// A graph scene, and the scenes its UiNodes place, as they were when it
/// was derived: whoever derives it derives it again when one of those
/// changes. Not a file: a graph lives in its project's document.
#[derive(Debug, Clone)]
pub struct GraphScene {
    graph: UiGraph,
    scenes: CallableScenes,
}

impl GraphScene {
    /// `graph`, whose UiNodes place scenes of `scenes`.
    pub fn new(graph: UiGraph, scenes: CallableScenes) -> Self {
        Self { graph, scenes }
    }
}

impl SceneFormat for GraphScene {
    fn interface(&self) -> Result<(Interface, Vec<Error>)> {
        Ok((graph_interface(&self.graph, &self.scenes)?, Vec::new()))
    }

    async fn build_graph(
        &self,
        _: &str,
        bound: &BoundSlots,
        _: &TaskContext,
    ) -> Result<(DataGraph, Vec<Error>)> {
        build_scene_graph(&self.graph, &self.scenes, bound)
    }
}

/// What a graph whose UiNodes place scenes of `scenes` takes and gives: an
/// input per Input UiNode, an output per Output UiNode, each sorted by label
/// (then id: two may share one); then an input per inherited role its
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
            UiNodeKind::Input(input) => inputs.push(input.slot().with_context(at_node)?),
            UiNodeKind::Output(output) => outputs.push(output.slot().with_context(at_node)?),
        }
    }
    inputs.sort_by(|a, b| (a.label(), &a.contract.id).cmp(&(b.label(), &b.contract.id)));
    outputs.sort_by(|a, b| (a.label(), &a.contract.id).cmp(&(b.label(), &b.contract.id)));
    inputs.extend(
        inherited_roles(ui_graph, scenes)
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

/// The inherited roles the lowering of `ui_graph` reads, sorted by id:
/// those its Time, Date and Render Size Input UiNodes read, those of each
/// scene its UiNodes place that no wire overrides, the render size where an
/// image input of one is plugged with black, the clock a UiNode at a fixed
/// rate is ticked on. Its graph declares them first, in this order, so the
/// parameters its calls pass are the ones its function reads. A scene that
/// does not load gives none: the graph does not build.
fn inherited_roles(ui_graph: &UiGraph, scenes: &CallableScenes) -> Vec<InheritedRole> {
    let mut roles: Vec<InheritedRole> = Vec::new();
    let mut add = |role: InheritedRole| {
        if !roles.contains(&role) {
            roles.push(role);
        }
    };
    for (index, node) in ui_graph.nodes.iter().enumerate() {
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
            let wired = ui_graph
                .connections
                .iter()
                .any(|wire| wire.to == UiNodeIndex(index) && wire.to_input == path);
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
    roles
}
