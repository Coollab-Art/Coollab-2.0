use super::{column_of, require_column, require_column_type};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{Edit, SceneId};
use schemars::JsonSchema;
use serde::Deserialize;
use slots::{Role, SlotId, TypeKind};
use table::{Column, ColumnAlpha};
use utils::Result;

/// Declare a column of a table again: rename it (its cells stay, its pin's
/// id follows its name), retype it, or change the role it plays.
/// Recompiles the table. Retyping leaves the cells as they are: one the new
/// type does not read is reported, naming its row.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetColumn {
    pub scene: SceneId,
    /// The column's pin id now.
    #[schemars(with = "String")]
    pub column: SlotId,
    /// What the user calls it from now on: its name again keeps it.
    pub name: String,
    /// One of `table::COLUMN_KINDS`: `"Number"`, `"Integer"`, `"Text"`,
    /// `"Bool"`, `"Vector2"`, `"Vector3"`, `"Vector4"` or `"SdrColor"`. A
    /// vector's or a colour's cell holds its components separated by spaces
    /// (`0.5 1`), a Bool's `true` or `false`.
    #[schemars(with = "String")]
    pub kind: TypeKind,
    /// An `"SdrColor"`'s: `"Straight"`, its alpha after its red, green and
    /// blue, or `"Opaque"`, without, when left out. Refused on another kind.
    #[serde(default)]
    pub alpha: Option<ColumnAlpha>,
    /// The part it plays in each row - `{"Element": "Position"}` - or none.
    #[serde(default)]
    #[schemars(with = "Option<serde_json::Value>")]
    pub role: Option<Role>,
}

impl Command for SetColumn {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let column = Column {
            name: self.name,
            kind: self.kind,
            alpha: ColumnAlpha::for_kind(self.kind, self.alpha),
            role: self.role,
            ..column_of(ctx.document, self.scene, &self.column)?.clone()
        };
        ctx.apply(Edit::SetColumn {
            scene: self.scene,
            column,
        })?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        require_column_type(self.kind, self.alpha)
            .and_then(|| require_column(ctx, self.scene, &self.column))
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
