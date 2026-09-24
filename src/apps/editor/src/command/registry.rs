//! Every command, by id: what an external caller names it, the schema of its
//! arguments, and how to build one from JSON. The one list adding a command
//! must be added to - the palette, `commands.list` and `POST /command` all
//! read it, so nothing can be reachable from one and not the others. Why a
//! list rather than link-time registration: `177-Command and Edit.md`.

use super::{Command, commands};
use serde::Deserialize;
use serde_json::Value;
use utils::Result;

pub struct CommandInfo {
    /// Dotted, `area.verb` - `graph.add_node`. What a client sends, and what
    /// an MCP tool is called.
    pub id: &'static str,
    /// The JSON Schema of the arguments, from the command's own derive. Its
    /// `description` is the struct's doc comment, so the help text is written
    /// once and cannot drift from the code.
    pub schema: fn() -> schemars::Schema,
    parse: fn(Value) -> Result<Box<dyn Command>>,
}

macro_rules! entry {
    ($id:literal, $command:ty) => {
        CommandInfo {
            id: $id,
            schema: || schemars::schema_for!($command),
            parse: |args| Ok(Box::new(serde_json::from_value::<$command>(args)?)),
        }
    };
}

pub const REGISTRY: &[CommandInfo] = &[
    entry!("graph.add_node", commands::AddNode),
    entry!(
        "graph.add_node_completing_wire",
        commands::AddNodeCompletingWire
    ),
    entry!("graph.insert_node_into_wire", commands::InsertNodeIntoWire),
    entry!("graph.splice_node_into_wire", commands::SpliceNodeIntoWire),
    entry!("graph.move_nodes", commands::MoveNodes),
    entry!("graph.move_nodes_by", commands::MoveNodesBy),
    entry!("graph.connect", commands::Connect),
    entry!("graph.delete", commands::Delete),
    entry!("graph.open_nodes_menu", commands::OpenNodesMenu),
    entry!("switcher.set_active_card", commands::SetSwitcherActiveCard),
    entry!("switcher.add_card", commands::AddSwitcherCard),
    entry!("switcher.set_transition", commands::SetSwitcherTransition),
    entry!("canvas.select", commands::Select),
    entry!("edit.undo", commands::Undo),
    entry!("edit.redo", commands::Redo),
    entry!("edit.end", commands::EndEdit),
    entry!("edit.batch", commands::Batch),
    entry!("view.toggle_palette", commands::TogglePalette),
    entry!("view.screenshot", commands::Screenshot),
    entry!("document.dump", commands::DumpDocument),
    entry!("commands.list", commands::ListCommands),
    entry!("coollab.status", commands::Status),
];

/// One command as a client writes it: its id and, unless it takes none, its
/// arguments.
#[derive(Deserialize)]
pub struct CommandCall {
    pub id: String,
    #[serde(default)]
    pub args: Option<Value>,
}

/// Builds the command a client asked for. An unknown id lists what it could
/// have been.
pub fn parse(call: CommandCall) -> Result<Box<dyn Command>> {
    let Some(info) = REGISTRY.iter().find(|info| info.id == call.id) else {
        let candidates = utils::list_by_similarity(&call.id, REGISTRY.iter().map(|info| info.id));
        return Err(format!(
            "no command named `{}` - did you mean one of: {candidates}",
            call.id
        )
        .into());
    };
    // A command with no arguments deserializes from `null`; a client that
    // sends `{}` for one meant the same thing.
    let args = match call.args {
        None => Value::Null,
        Some(Value::Object(fields)) if fields.is_empty() => Value::Null,
        Some(args) => args,
    };
    (info.parse)(args)
        .map_err(|error| format!("`{}` did not accept these arguments: {error}", call.id).into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn call(id: &str, args: Value) -> CommandCall {
        CommandCall {
            id: id.to_owned(),
            args: Some(args),
        }
    }

    #[test]
    fn an_unknown_id_is_an_error() {
        assert!(parse(call("graph.add_nod", json!({}))).is_err());
    }

    #[test]
    fn missing_or_mistyped_arguments_are_an_error() {
        assert!(parse(call("graph.move_nodes_by", json!({}))).is_err());
        assert!(
            parse(call(
                "graph.move_nodes_by",
                json!({ "nodes": [], "delta": "sideways" })
            ))
            .is_err()
        );
    }

    /// The leniency the docs promise: `{}` and nothing at all both mean "no
    /// arguments".
    #[test]
    fn a_command_without_arguments_takes_none_or_an_empty_object() {
        assert!(parse(call("edit.undo", json!({}))).is_ok());
        assert!(
            parse(CommandCall {
                id: "edit.undo".to_owned(),
                args: None,
            })
            .is_ok()
        );
    }

    /// Every registered command has a schema that says what it is, so
    /// `commands.list` never hands an agent a nameless tool.
    #[test]
    fn every_command_documents_itself() {
        for info in REGISTRY {
            let schema = (info.schema)();
            let description = schema.as_value().get("description");
            assert!(
                description.is_some_and(|text| !text.as_str().unwrap_or("").is_empty()),
                "`{}` has no doc comment to describe it with",
                info.id
            );
        }
    }

    #[test]
    fn ids_are_unique() {
        let mut ids: Vec<&str> = REGISTRY.iter().map(|info| info.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), REGISTRY.len());
    }
}
