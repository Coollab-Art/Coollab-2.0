use super::set_wire_conversion::no_wire_selected;
use super::{require_wire, wire_or_selected};
use crate::command::schema;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{Edit, NodeId};
use egui_noodle::Wire;
use schemars::JsonSchema;
use serde::Deserialize;
use utils::{OptionExt, Result};

/// Put a wire's conversion back to its default: each part as `graph.connect`
/// converts the wire's two types.
#[derive(Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ResetWireConversion {
    /// The selected wire when left out.
    #[serde(default)]
    #[schemars(with = "Option<schema::Wire>")]
    pub wire: Option<Wire<NodeId>>,
}

impl Command for ResetWireConversion {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let wire = wire_or_selected(ctx, self.wire)
            .internal_context("resetting the conversion of no wire, which availability refuses")?;
        ctx.apply(Edit::SetWireConversion {
            to: wire.to,
            conversion: None,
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
        match ctx.document.wire_conversion(wire.to) {
            Some(_) => Availability::Available,
            None => Availability::Unavailable {
                reason: "the wire's conversion is already its default".to_owned(),
            },
        }
    }

    fn display_name(&self) -> String {
        "Reset wire conversion".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for ResetWireConversion {
    const RISK: Risk = Risk::Undoable;
}
