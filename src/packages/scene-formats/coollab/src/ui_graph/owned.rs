//! The functions a UiNode places into its inputs left unwired, as UiNodes it owns
//! ([`UiNode::owner`]): an input's default function, the functions nested in it, and the scene
//! the user picks in its place. What the editor keeps its document converged to, after each
//! command, and what [`place_owned_defaults`] does to a [`UiGraph`] built without an editor. See
//! `333-Function Inputs and Owned Picks.md`.

use super::{Owner, UiConnection, UiGraph, UiNode, UiNodeIndex};
use crate::default_function::places_a_function;
use crate::{PlacedScene, UiNodeKind};
use runtime::NodeId;
use scene_format::{Scene, SceneId, Scenes};
use slots::{DefaultInput, InputSlot, SlotId, SlotPath, TableRows};
use std::collections::BTreeMap;
use table::AuthoredTable;
use utils::{Result, ResultExt, user_error};

/// A function to place into the input `input`, as a UiNode owned by the UiNode holding it.
#[derive(Debug, Clone, PartialEq)]
pub struct DefaultToPlace {
    pub input: SlotId,
    pub scene: SceneId,
    /// The values its default sets on its inputs ([`UiNode::values_set_by_owner`]).
    pub values: BTreeMap<SlotId, serde_json::Value>,
    /// The functions placed into its own inputs, each owned by it.
    pub placed: Vec<DefaultToPlace>,
}

/// What a UiNode placing the scene `holder` places into each of its inputs that `is_fed` says
/// nothing feeds - no wire, nor UiNode it owns - and that places a function
/// ([`places_a_function`]): its default function, nested defaults included, each entry the scene
/// its holder resolved it to ([`Scene::resolved_entry`]). An input no function stands in for,
/// or whose default the project holds no copy of, is left out, for the compile to say so. A user
/// error where a default sets an input its function has not, or places itself.
pub fn defaults_to_place(
    scenes: &Scenes,
    holder: SceneId,
    is_fed: impl Fn(&SlotId) -> bool,
) -> Result<Vec<DefaultToPlace>> {
    defaults_of(scenes, scenes.get(holder)?, None, &is_fed, &mut Vec::new())
}

/// [`defaults_to_place`] of `holder`, the functions `set` sets - with the scene resolving their
/// entries - placed in place of its own defaults. `placing` are the defaults being placed, the
/// outermost first.
fn defaults_of(
    scenes: &Scenes,
    holder: &Scene,
    set: Option<(&BTreeMap<SlotId, DefaultInput>, &Scene)>,
    is_fed: &dyn Fn(&SlotId) -> bool,
    placing: &mut Vec<SceneId>,
) -> Result<Vec<DefaultToPlace>> {
    let interface = holder.interface().ready_or_error()?;
    let mut placed = Vec::new();
    for slot in (interface.inputs.iter()).filter(|slot| places_a_function(slot)) {
        let id = &slot.contract.id;
        if is_fed(id) {
            continue;
        }
        let set_here = set.and_then(|(inputs, resolver)| match inputs.get(id)? {
            DefaultInput::Function(function) => Some((function, resolver)),
            DefaultInput::Value(_) => None,
        });
        let (declared, resolver) = match (set_here, &slot.default_function) {
            (Some(set), _) => set,
            (None, Some(declared)) => (declared, holder),
            (None, None) => continue,
        };
        let in_its_default = || format!("placing the default of the input '{id}'");
        let Some(default) = resolver.resolved_entry(&declared.entry) else {
            continue;
        };
        let scene = scenes.get(default)?;
        if placing.contains(&default) {
            let names: Vec<&str> = (placing.iter())
                .filter_map(|outer| scenes.name(*outer))
                .collect();
            return Err(user_error!(
                "the default function '{}' places itself, through {}",
                scene.name(),
                names.join(", then ")
            )
            .fix(format!(
                "declare another default in '{}', or none",
                scene.name()
            )));
        }
        let its_interface = scene.interface().ready_or_error()?;
        if let Some(unknown) =
            (declared.inputs.keys()).find(|input| its_interface.input(input.as_str()).is_none())
        {
            return Err(user_error!(
                "the default function '{}' has no input '{unknown}' to set",
                scene.name()
            )
            .fix("set one of its inputs, or none"))
            .with_context(in_its_default);
        }
        let value_set =
            |input: &SlotId| matches!(declared.inputs.get(input), Some(DefaultInput::Value(_)));
        placing.push(default);
        let nested = defaults_of(
            scenes,
            scene,
            Some((&declared.inputs, resolver)),
            &value_set,
            placing,
        );
        placing.pop();
        let values = (declared.inputs.iter())
            .filter_map(|(input, set)| match set {
                DefaultInput::Value(value) => Some((input.clone(), value.clone())),
                DefaultInput::Function(_) => None,
            })
            .collect();
        placed.push(DefaultToPlace {
            input: id.clone(),
            scene: default,
            values,
            placed: nested.with_context(in_its_default)?,
        });
    }
    Ok(placed)
}

/// The id of the UiNode `owner` owns for its input `input`, placing `scene`: derived, so two
/// peers placing it make one UiNode.
pub fn owned_id(owner: NodeId, input: &SlotId, scene: SceneId) -> NodeId {
    owner.derived(&format!("{input}/{scene}"))
}

/// Each UiNode of `ui_graph` placing a scene or a rule given, for each input nothing is wired
/// into, the UiNodes its defaults place there ([`defaults_to_place`]), owned by it and wired into
/// it ([`owned_id`]): what the editor's document holds of every UiNode it shows, for a graph
/// built without one.
pub fn place_owned_defaults(ui_graph: &mut UiGraph, scenes: &Scenes) -> Result<()> {
    for index in 0..ui_graph.nodes.len() {
        let owner = &ui_graph.nodes[index];
        // A scene gone or not loaded has no inputs to feed, which the compile says.
        let Some(placed) =
            (owner.kind.scene_or_rule_entry()).filter(|placed| scenes.interface(*placed).is_some())
        else {
            continue;
        };
        // A value its owner's default sets on an input feeds it, as a wire does.
        let is_fed = |input: &SlotId| {
            owner.values_set_by_owner.contains_key(input)
                || (ui_graph.connections.iter())
                    .any(|wire| wire.to == UiNodeIndex(index) && wire.to_input.slot == *input)
        };
        let defaults = defaults_to_place(scenes, placed, is_fed)
            .with_context(|| format!("the node '{}'", owner.instance_label))?;
        let owner = owner.id;
        for default in &defaults {
            add_owned(ui_graph, scenes, (owner, UiNodeIndex(index)), default)?;
        }
    }
    Ok(())
}

/// The table each Table input of each UiNode of `ui_graph` placing a scene or a rule holds as
/// placed ([`placed_table`]), by its UiNode and its input: what the editor's document holds of
/// each, for a graph built without one, whose driver fills its tables store with them.
pub fn placed_node_tables(
    ui_graph: &UiGraph,
    scenes: &Scenes,
) -> Result<Vec<(NodeId, SlotPath, AuthoredTable)>> {
    let mut tables = Vec::new();
    for node in &ui_graph.nodes {
        let Some(interface) = (node.kind.scene_or_rule_entry()).and_then(|entry| scenes.interface(entry))
        else {
            continue;
        };
        for input in interface.positional_inputs() {
            let declared = node.values_set_by_owner.get(&input.contract.id);
            if let Some(table) = placed_table(input, declared)? {
                let slot = SlotPath::of_slot(input.contract.id.clone());
                tables.push((node.id, slot, table));
            }
        }
    }
    Ok(tables)
}

/// The table the Table input `input` of a UiNode holds as placed: the rows `declared` - its
/// owner's default sets them ([`UiNode::values_set_by_owner`]) -, else those its input declares, else
/// none (`AuthoredTable::of_declared`). `None` for an input taking no Table.
pub fn placed_table(
    input: &InputSlot,
    declared: Option<&serde_json::Value>,
) -> Result<Option<AuthoredTable>> {
    let Some(named) = input.contract.slot_type().named_table() else {
        return Ok(None);
    };
    let rows = match declared {
        Some(written) => TableRows::read(&named, written)?,
        None => input.default_rows.clone().unwrap_or_default(),
    };
    let table = AuthoredTable::of_declared(&named, &rows)
        .with_context(|| format!("creating the table of the input '{}'", input.contract.id))?;
    Ok(Some(table))
}

/// `default` into `ui_graph` as a UiNode owned by `owner`, at its index, wired into it, and its
/// nested defaults owned by it.
fn add_owned(
    ui_graph: &mut UiGraph,
    scenes: &Scenes,
    owner: (NodeId, UiNodeIndex),
    default: &DefaultToPlace,
) -> Result<()> {
    let scene = scenes.get(default.scene)?;
    let interface = scene.interface().ready_or_error()?;
    let output = (interface.outputs.first()).ok_or_else(|| {
        user_error!("'{}' gives nothing to feed an input with", scene.name())
            .fix("declare another default function, or none")
    })?;
    let id = owned_id(owner.0, &default.input, default.scene);
    let mut ui_node = UiNode::new(
        id,
        scene.name(),
        UiNodeKind::Scene(PlacedScene::new(default.scene)),
    );
    ui_node.owner = Some(Owner {
        node: owner.0,
        input: default.input.clone(),
    });
    ui_node.values_set_by_owner = default.values.clone();
    let index = UiNodeIndex(ui_graph.nodes.len());
    ui_graph.nodes.push(ui_node);
    ui_graph.connections.push(UiConnection {
        from: index,
        from_output: SlotPath::of_slot(output.contract.id.clone()),
        to: owner.1,
        to_input: SlotPath::of_slot(default.input.clone()),
        conversion: None,
    });
    for nested in &default.placed {
        add_owned(ui_graph, scenes, (id, index), nested)?;
    }
    Ok(())
}
