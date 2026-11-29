use super::{new_id, require_column_type, require_table, scene_or_shown, table_of};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{Edit, SceneId};
use runtime::ColumnId;
use schemars::JsonSchema;
use serde::Deserialize;
use slots::{Member, SlotId, ValueType};
use table::{Column, ColumnAlpha};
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
    /// `"Bool"`, `"Vector2"`, `"Vector3"`, `"Vector4"` or `"Color"`. A
    /// vector's or a colour's cell holds its components separated by spaces
    /// (`0.5 1`), a Bool's `true` or `false`. `"Number"` when left out.
    #[schemars(with = "String")]
    pub kind: ValueType,
    /// A `"Color"`'s: `"Straight"`, its alpha after its red, green and
    /// blue, or `"Opaque"`, without, when left out. Refused on another kind.
    pub alpha: Option<ColumnAlpha>,
}

/// What the Table tab's button adds, for the user to rename and retype from
/// its header.
impl Default for AddColumn {
    fn default() -> Self {
        Self {
            scene: None,
            name: "column".to_owned(),
            kind: ValueType::Number,
            alpha: None,
        }
    }
}

impl Command for AddColumn {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let scene = scene_or_shown(ctx, self.scene)?;
        let table = table_of(ctx.document, scene)?;
        // As an import deduces it: a column named `position` plays it.
        let role = Member::role_named_by(&SlotId::normalized_from(&self.name));
        let column = Column {
            id: ColumnId::from_raw(new_id()?),
            name: self.name,
            kind: self.kind,
            alpha: ColumnAlpha::for_kind(self.kind, self.alpha),
            role,
            creation_rank: table.next_creation_rank(),
        };
        let at = table.columns.len();
        ctx.apply(Edit::AddColumn { scene, column, at })?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        require_column_type(self.kind, self.alpha).and_then(|| require_table(ctx, self.scene))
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
