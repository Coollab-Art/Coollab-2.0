use super::{require_wire, wire_or_selected};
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
/// remapped onto, how an HDR colour is brought into 0-1, how alpha is
/// dropped... Each part offered for the wire's two types, as
/// `graph.connect` would convert it by default. Consecutive choices on the
/// same wire merge into one undo entry.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetWireConversion {
    /// The selected wire when left out.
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
        let Some(wire) = wire_or_selected(ctx, self.wire) else {
            return no_wire_selected();
        };
        if let unavailable @ Availability::Unavailable { .. } = require_wire(ctx, wire) {
            return unavailable;
        }
        match ctx.document.wire_plug(wire) {
            Some(plug @ WirePlug::Allowed { .. }) => match plug.applied(Some(&self.conversion)) {
                Some((_, false)) => Availability::Available,
                Some((_, true)) | None => Availability::Unavailable {
                    reason: "that conversion does not fit the wire's two types: it needs the parts, and the variants, its default has".to_owned(),
                },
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

/// What every wire command acting on the selection answers without one.
pub(super) fn no_wire_selected() -> Availability {
    Availability::Unavailable {
        reason: "no wire is selected - click a wire, or pass `wire`".to_owned(),
    }
}

impl StaticRisk for SetWireConversion {
    const RISK: Risk = Risk::Undoable;
}
