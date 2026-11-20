use super::{available_wire, wire_or_selected};
use crate::command::schema;
use crate::command::{
    Availability, Coalesce, CoalesceKey, Command, CommandCompletion, CommandContext, CommandOutput,
    Risk, StaticRisk,
};
use crate::document::{Edit, NodeId, WirePlug};
use egui_noodle::Wire;
use schemars::JsonSchema;
use serde::Deserialize;
use slots::Conversion;
use utils::{OptionExt, Result};

/// Choose how a wire converts what it carries into what its input takes:
/// how a number is rounded into an integer, the range a 0-1 value is
/// remapped onto, how light is shown as a display colour, how alpha is
/// removed... Each part offered for the wire's two types, as
/// `graph.connect` would convert it by default. Consecutive choices on the
/// same wire, named, merge into one undo entry.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetWireConversion {
    /// The selected wire when left out. Only a choice naming its wire merges
    /// with the one before: the selection may have changed in between.
    #[serde(default)]
    #[schemars(with = "Option<schema::Wire>")]
    pub wire: Option<Wire<NodeId>>,
    pub conversion: Conversion,
}

impl Command for SetWireConversion {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let wire = wire_or_selected(ctx, self.wire)
            .internal_context("setting the conversion of no wire, which availability refuses")?;
        ctx.apply(Edit::SetWireConversion {
            to: wire.to,
            conversion: Some(self.conversion),
        })?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        let wire = match available_wire(ctx, self.wire) {
            Ok(wire) => wire,
            Err(unavailable) => return unavailable,
        };
        match ctx
            .document
            .projected_plug(wire)
            .map(|projected| &projected.plug)
        {
            Some(WirePlug::Allowed(offer)) if offer.admits(&self.conversion) => {
                Availability::Available
            }
            Some(WirePlug::Allowed(_)) => Availability::Unavailable {
                reason: "the wire does not offer that conversion: only the parts its two types need, its kind read between those two kinds, and a wrap or a remap only into a range with both ends".to_owned(),
            },
            Some(WirePlug::RowsRead | WirePlug::Refused { .. } | WirePlug::Unknown) | None => {
                Availability::Unavailable {
                    reason: "that wire converts nothing there is a choice about".to_owned(),
                }
            }
        }
    }

    fn display_name(&self) -> String {
        "Set wire conversion".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        Some(Coalesce {
            key: CoalesceKey::WireConversion(self.wire?.to),
            idle_timeout: None,
        })
    }
}

impl StaticRisk for SetWireConversion {
    const RISK: Risk = Risk::Undoable;
}
