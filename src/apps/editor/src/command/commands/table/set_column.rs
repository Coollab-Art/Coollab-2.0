use super::{authored_table, edit_columns, require_column};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::SceneId;
use schemars::JsonSchema;
use serde::Deserialize;
use slots::{Role, SlotId, TypeKind};
use utils::{OptionExt, Result};

/// Declare a column of a table again: rename it (its header in the CSV
/// follows, its cells stay), retype it, or change the role it plays.
/// Recompiles the table. Retyping leaves the cells as they are: one the new
/// type does not read is reported, naming its row.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetColumn {
    pub scene: SceneId,
    /// The column's id now.
    #[schemars(with = "String")]
    pub column: SlotId,
    /// Its id from now on: `column` keeps it.
    #[schemars(with = "String")]
    pub id: SlotId,
    /// `"Number"`, `"Integer"` or `"Text"`.
    #[schemars(with = "String")]
    pub kind: TypeKind,
    /// The part it plays in each row - `{"Element": "Position"}` - or none.
    #[serde(default)]
    #[schemars(with = "Option<serde_json::Value>")]
    pub role: Option<Role>,
}

impl Command for SetColumn {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        edit_columns(ctx, self.scene, |columns, cells| {
            let declared = columns
                .iter_mut()
                .find(|declared| declared.id == self.column)
                .with_internal_context(|| format!("the table has no column `{}`", self.column))?;
            if self.id != self.column {
                cells.rename_column(&self.column, &self.id)?;
                // Its header is its id now.
                declared.label = None;
            }
            declared.id = self.id;
            declared.kind = self.kind;
            declared.role = self.role;
            Ok(())
        })?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        let taken = self.id != self.column
            && authored_table(ctx.document, self.scene)
                .is_ok_and(|(table, _)| table.columns.iter().any(|column| column.id == self.id));
        if taken {
            return Availability::Unavailable {
                reason: format!(
                    "table {} has a column `{}` already: give this one another id",
                    self.scene, self.id
                ),
            };
        }
        require_column(ctx, self.scene, &self.column)
    }

    fn display_name(&self) -> String {
        format!("Declare the column {} again", self.column)
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for SetColumn {
    const RISK: Risk = Risk::Undoable;
}
