use super::{new_id, require_column_type, require_table, scene_or_shown, table_of};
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
#[serde(default, deny_unknown_fields)]
pub struct AddColumn {
    /// The table the Table tab shows when left out.
    pub scene: Option<SceneId>,
    /// What the user calls it: `"Word weight"`. `"column"` when left out.
    pub name: String,
    /// One of `table::COLUMN_KINDS`: `"Number"`, `"Integer"`, `"Text"`,
    /// `"Bool"`, `"Vector2"`, `"Vector3"`, `"Vector4"` or `"SdrColor"`. A
    /// vector's or a colour's cell holds its components separated by spaces
    /// (`0.5 1`), a Bool's `true` or `false`. `"Number"` when left out.
    #[schemars(with = "String")]
    pub kind: TypeKind,
    /// An `"SdrColor"`'s: its alpha after its red, green and blue.
    pub with_alpha: bool,
}

/// What the Table tab's button adds, for the user to rename and retype from
/// its header.
impl Default for AddColumn {
    fn default() -> Self {
        Self {
            scene: None,
            name: "column".to_owned(),
            kind: TypeKind::Number,
            with_alpha: false,
        }
    }
}

impl Command for AddColumn {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let scene = scene_or_shown(ctx, self.scene)?;
        let table = table_of(ctx.document, scene)?;
        let column = Column {
            id: ColumnId::from_raw(new_id()?),
            name: self.name,
            kind: self.kind,
            with_alpha: self.with_alpha,
            role: None,
            creation_rank: table.next_creation_rank(),
        };
        let at = table.columns.len();
        ctx.apply(Edit::AddColumn { scene, column, at })?;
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
