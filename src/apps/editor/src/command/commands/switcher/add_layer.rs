use super::switcher;
use crate::command::commands::{Placing, SceneToRun, missing_library_entry, placed_kind};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{Edit, NodeId, SceneId, output_id};
use coollab_formats::{LayerId, blend_input, transition_input};
use coollab_scenes::{Group, LibraryLoad};
use schemars::JsonSchema;
use serde::Deserialize;
use slots::{ArchetypePart, SlotId};
use std::collections::BTreeMap;
use utils::{OptionExt, Result, first_unused, internal_error, order_after_last};

/// Add a layer on top of a Switcher's others, empty, its transition a Mix of Colors and its blend
/// Normal: each picked as a Blend node's (`graph.pick_implementation`). Answers with its id.
#[derive(Clone, Hash, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AddLayer {
    pub scene: SceneId,
    /// "Layer 2" when none is given: the first number no layer of the Switcher is named after.
    #[serde(default)]
    pub name: Option<String>,
}

impl Command for AddLayer {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let (order, name) = {
            let switcher = switcher(ctx, self.scene)?;
            let top = order_after_last(switcher.layers().values().map(|layer| layer.order));
            let name = self.name.clone().unwrap_or_else(|| {
                first_unused(
                    |number| format!("Layer {number}"),
                    |name| switcher.layers().values().any(|layer| layer.name == name),
                )
            });
            (top, name)
        };
        let id: LayerId = ctx.node_ids.mint();
        ctx.apply(Edit::AddLayer {
            scene: self.scene,
            id,
            name,
            order,
        })?;
        for (group, input, output) in nested_defaults() {
            nest_default(ctx, (self.scene, id), group, input, output)?;
        }
        Ok(CommandOutput::Json(serde_json::json!({ "layer": id })).into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        let available = switcher(ctx, self.scene).and_then(|_| verify_defaults_loaded(ctx));
        Availability::from(&available)
    }

    fn display_name(&self) -> String {
        "Add a layer".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for AddLayer {
    const RISK: Risk = Risk::Undoable;
}

/// What a new layer nests: each group's default implementation, in the input it goes into, from
/// its output playing that input's part.
fn nested_defaults() -> [(Group, SlotId, ArchetypePart); 2] {
    [
        (
            Group::Transition,
            transition_input(),
            ArchetypePart::TransitionOutput,
        ),
        (Group::Blend, blend_input(), ArchetypePart::BlendOutput),
    ]
}

/// Errs while the library lacks an entry a new layer nests ([`nested_defaults`]): a user error
/// while it is still loading - the editor starts with an empty library, its files loaded on a
/// task - and an internal one once loaded, since we ship them.
pub(in crate::command) fn verify_defaults_loaded(ctx: &CommandContext) -> Result<()> {
    for (group, ..) in nested_defaults() {
        let entry = group.default_implementation();
        if ctx.library.find(&entry).is_some() {
            continue;
        }
        return Err(match ctx.library.load_state() {
            LibraryLoad::Loading => missing_library_entry(ctx.library, &entry),
            LibraryLoad::Loaded => internal_error!(
                "the library we ship lacks '{entry}', the default {} of a layer",
                group.label()
            ),
        });
    }
    Ok(())
}

/// Nests in `input` of the layer `layer` of the Switcher `scene` the default implementation of
/// `group`, from its output playing `output`.
fn nest_default(
    ctx: &mut CommandContext,
    (scene, layer): (SceneId, LayerId),
    group: Group,
    input: SlotId,
    output: ArchetypePart,
) -> Result<()> {
    let entry = SceneToRun::Library(group.default_implementation());
    let feeding = {
        let interface = (ctx.library.find(&group.default_implementation()))
            .map(|entry| entry.interface().as_ref())
            .with_internal_context(|| format!("the library has no default {}", group.label()))?;
        let output = (interface.output_playing(output)).with_internal_context(|| {
            format!(
                "the default {} has no output playing its part",
                group.label()
            )
        })?;
        output_id(output.contract.id.as_str())
    };
    let kind = placed_kind(ctx, &Placing::Scene(entry), scene)?;
    let id: NodeId = ctx.node_ids.mint();
    ctx.apply(Edit::AddOwned {
        id,
        owner: layer.into(),
        input,
        output: feeding,
        kind,
        values_set_by_owner: BTreeMap::new(),
    })
}
