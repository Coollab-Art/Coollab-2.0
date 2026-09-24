use crate::command::{
    Availability, Coalesce, Command, CommandContext, CommandOutcome, CommandOutput, registry,
};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Several commands as one: one undo entry, and all or nothing - if one
/// fails part-way, everything before it is rolled back too. How an external
/// caller groups what it sends, and how a script's worth of work undoes in a
/// single press.
pub struct Batch {
    /// Shown in the palette and the logs for the batch as a whole.
    pub label: String,
    pub commands: Vec<Box<dyn Command>>,
}

impl Command for Batch {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandOutput> {
        let mut last = CommandOutput::Nothing;
        for command in self.commands {
            // A sub-command that is unavailable fails the batch: half a batch
            // is not what was asked for.
            match ctx.execute_in_current_history_entry(command)? {
                CommandOutcome::Done(output) => last = output,
                CommandOutcome::Unavailable { reason } => {
                    return Err(format!(
                        "the batch stopped because a step could not run: {reason}"
                    )
                    .into());
                }
            }
        }
        Ok(last)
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

/// The wire form of a batch: each step is a command call, looked up in the
/// registry like a top-level one. Also what the schema describes.
#[derive(Deserialize, JsonSchema)]
#[schemars(
    rename = "Batch",
    description = "Several commands as one: one undo entry, and all or nothing - if one fails part-way, everything before it is rolled back too. How an external caller groups what it sends."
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
    /// A command id from `commands.list`.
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
