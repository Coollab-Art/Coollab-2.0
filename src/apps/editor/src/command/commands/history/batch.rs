use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Mutates,
    StaticMutates, registry,
};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Several commands as one: one undo entry, and all or nothing - if one
/// fails part-way, everything before it is rolled back too. How an external
/// caller groups what it sends, and how a script's worth of work undoes in a
/// single press. Answers one output per step; only commands that mutate the
/// document may be steps (see [`Mutates`]).
pub struct Batch {
    /// Shown in the palette and the logs for the batch as a whole.
    pub label: String,
    pub commands: Vec<Box<dyn Command>>,
}

impl Command for Batch {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        // Before anything runs, so a refused step has nothing to roll back.
        for command in &self.commands {
            verify_can_be_a_step(command.as_ref())?;
        }
        let mut outputs = Vec::with_capacity(self.commands.len());
        for command in self.commands {
            // A sub-command that is unavailable fails the batch: half a batch
            // is not what was asked for.
            match ctx.execute_in_current_history_entry(command)? {
                CommandCompletion::Done(output) => outputs.push(output),
                // Only document edits are steps, and every one answers now.
                CommandCompletion::Pending(_) => {
                    return Err(utils::internal!(
                        "a batch step answered later, which no step may"
                    ));
                }
                CommandCompletion::Unavailable { reason } => {
                    return Err(format!(
                        "the batch stopped because a step could not run: {reason}"
                    )
                    .into());
                }
            }
        }
        Ok(CommandOutput::Batch(outputs).into())
    }

    fn availability(&self, _ctx: &CommandContext) -> Availability {
        // Each step is checked as it runs, against the document as the steps
        // before it left it - checking them all up front would judge the
        // later ones against the wrong state.
        Availability::Available
    }

    fn display_name(&self) -> String {
        self.label.clone()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticMutates for Batch {
    const MUTATES: Mutates = Mutates::Document;
}

fn verify_can_be_a_step(command: &dyn Command) -> Result<()> {
    let why = match command.mutates() {
        Mutates::Document => return Ok(()),
        Mutates::Nothing => {
            "a batch only groups edits, and a query sent after it sees what the batch did"
        }
        Mutates::EditorState => {
            "it changes editor state outside the batch's undo entry, which neither undoing the batch nor rolling it back would reverse"
        }
    };
    Err(format!(
        "`{}` cannot be a step of a batch: {why} - send it as its own request",
        command.display_name()
    )
    .into())
}

/// The wire form of a batch: each step is a command call, looked up in the
/// registry like a top-level one. Also what the schema describes.
#[derive(Deserialize, JsonSchema)]
#[schemars(
    rename = "Batch",
    description = "Several commands as one: one undo entry, and all or nothing - if one fails part-way, everything before it is rolled back too. How an external caller groups what it sends. Answers an array with one output per step, in order (`null` for a step that returns nothing). Only edits may be steps: queries, undo/redo and editor-state commands (the palette, debug options) go in requests of their own, after the batch."
)]
struct BatchCall {
    /// Shown in the palette and the logs for the batch as a whole.
    label: String,
    /// The steps, in order. Each is `{ "id": "...", "args": { ... } }`.
    #[schemars(with = "Vec<CommandCallSchema>")]
    commands: Vec<registry::CommandCall>,
}

/// `registry::CommandCall`, for the schema.
#[derive(JsonSchema)]
#[schemars(rename = "CommandCall")]
#[allow(dead_code)] // Read by the schema derive only.
struct CommandCallSchema {
    /// A command id from `commands_registry.list`.
    id: String,
    /// Its arguments; left out for a command that takes none.
    args: Option<serde_json::Value>,
}

impl<'de> Deserialize<'de> for Batch {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        let call = BatchCall::deserialize(deserializer)?;
        let commands = call
            .commands
            .into_iter()
            .map(|step| registry::parse(step).map_err(serde::de::Error::custom))
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(Batch {
            label: call.label,
            commands,
        })
    }
}

impl JsonSchema for Batch {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        BatchCall::schema_name()
    }

    fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        BatchCall::json_schema(generator)
    }
}
