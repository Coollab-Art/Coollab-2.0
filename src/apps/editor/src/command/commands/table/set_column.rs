use super::{column_of, require_column, require_column_type, table_of};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{Edit, SceneId, TableAt};
use schemars::JsonSchema;
use serde::Deserialize;
use slots::{Role, SlotId, ValueType};
use table::{Column, ColumnAlpha};
use utils::Result;

/// Declare a column of a table again: rename it (its cells stay, its pin's
/// id follows its name), retype it, or change the role it plays.
/// Recompiles the table. Retyping converts its cells: each keeps the
/// numbers it holds as far as the new type takes them (a number becoming a
/// vector is its first component, the others 0), and one reading as
/// nothing of the new type (a word, as a number) goes back to the type's
/// start.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetColumn {
    pub scene: SceneId,
    /// The column's pin id now.
    #[schemars(with = "String")]
    pub column: SlotId,
    /// What the user calls it from now on: its name again keeps it.
    pub name: String,
    /// One of `table::COLUMN_VALUE_TYPES`: `"Number"`, `"Integer"`, `"Text"`,
    /// `"Bool"`, `"Vector2"`, `"Vector3"`, `"Vector4"` or `"Color"`. A
    /// vector's or a colour's cell holds its components separated by spaces
    /// (`0.5 1`), a Bool's `true` or `false`.
    #[schemars(with = "String")]
    pub value_type: ValueType,
    /// A `"Color"`'s: `"Straight"`, its alpha after its red, green and
    /// blue, or `"Opaque"`, without, when left out. Refused on another ValueType.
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
            value_type: self.value_type,
            alpha: ColumnAlpha::for_value_type(self.value_type, self.alpha),
            role: self.role,
            ..column_of(ctx.document, &TableAt::Scene(self.scene), &self.column)?
        };
        // In the same undo entry, so the table never holds a cell its
        // column's type does not read.
        let cells = table_of(ctx.document, self.scene)?.retyped_cells(&column)?;
        let id = column.id;
        ctx.apply(Edit::SetColumn {
            scene: self.scene,
            column,
        })?;
        for (row, text) in cells {
            ctx.apply(Edit::SetCell {
                table: TableAt::Scene(self.scene),
                row,
                column: id,
                text,
            })?;
        }
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        require_column_type(self.value_type, self.alpha)
            .and_then(|| require_column(ctx, &TableAt::Scene(self.scene), &self.column))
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
