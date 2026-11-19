use super::{new_id, require_column_type, require_table, table_of};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{Edit, SceneId};
use runtime::ColumnId;
use schemars::JsonSchema;
use serde::Deserialize;
use slots::TypeKind;
use table::Column;
use utils::Result;

/// Add a column to a table, last, each of its cells at the column's start -
/// 0 for a number. Its pin's id is its name normalized; a name another
/// column has too gets a suffix (`size_2`). Recompiles the table.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AddColumn {
    pub scene: SceneId,
    /// What the user calls it: `"Word weight"`.
    pub name: String,
    /// One of `table::COLUMN_KINDS`: `"Number"`, `"Integer"`, `"Text"`,
    /// `"Vector2"`, `"Vector3"`, `"Vector4"` or `"SdrColor"`. A vector's or
    /// a colour's cell holds its components separated by spaces (`0.5 1`).
    #[schemars(with = "String")]
    pub kind: TypeKind,
    /// An `"SdrColor"`'s: its alpha after its red, green and blue.
    #[serde(default)]
    pub with_alpha: bool,
}

impl Command for AddColumn {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let table = table_of(ctx.document, self.scene)?;
        let column = Column {
            id: ColumnId::from_raw(new_id()?),
            name: self.name,
            kind: self.kind,
            with_alpha: self.with_alpha,
            role: None,
            created: table.next_created(),
        };
        let at = table.columns.len();
        ctx.apply(Edit::AddColumn {
            scene: self.scene,
            column,
            at,
        })?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        match require_column_type(self.kind, self.with_alpha) {
            Availability::Available => require_table(ctx, self.scene),
            unavailable => unavailable,
        }
    }

    fn display_name(&self) -> String {
        format!("Add the column {}", self.name)
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for AddColumn {
    const RISK: Risk = Risk::Undoable;
}
