//! One module per command group, one file per command, so a command's Rust
//! path spells its id: `history.end_entry` is `commands::history::EndEntry`.
//! Always written that way at the call site - `AddNode` is both a command
//! and an edit, and the path is what tells them apart. See
//! `184-Command Ids and Groups.md`.

pub mod canvas;
pub mod commands_registry;
pub mod debug_options;
pub mod document;
pub mod errors;
pub mod feedback;
pub mod graph;
pub mod help;
pub mod history;
pub mod image_export_dialog;
pub mod log;
pub mod machine_settings;
pub mod nodes_menu;
pub mod palette;
pub mod preview;
pub mod process;
pub mod project;
pub mod render;
pub mod switcher;
pub mod tasks;
pub mod user_settings;
pub mod window;

use crate::command::{Availability, Command, CommandContext};
use crate::document::NodeId;
use compiler_frontend::nodeslib::NodeDefinitionId;

/// Every command the palette offers: the ones that take no arguments, since
/// the palette has none to give. `graph::AddNode` is not here -
/// `nodes_menu::Open` is, and collects the arguments. One line per command;
/// adding one here is part of adding a command. Then an "Enable" and a
/// "Disable" row per debug option, both always there so a user told to run
/// one gets the state they were told to, whatever they started from.
pub fn palette_commands() -> Vec<Box<dyn Command>> {
    let mut palette_commands: Vec<Box<dyn Command>> = vec![
        Box::new(history::Undo),
        Box::new(history::Redo),
        Box::new(canvas::Focus::default()),
        Box::new(nodes_menu::Open::default()),
        Box::new(process::Status),
        Box::new(process::Quit),
        Box::new(preview::Recompile),
        Box::new(image_export_dialog::Open),
        Box::new(image_export_dialog::Export),
        Box::new(image_export_dialog::ExportAndOverwrite),
        Box::new(debug_options::ResetAll),
        Box::new(log::Reveal),
        Box::new(help::About),
        Box::new(feedback::Open::default()),
        Box::new(tasks::StartDummy::default()),
    ];
    for option in crate::debug_options::all_options() {
        for value in [true, false] {
            palette_commands.push(Box::new(debug_options::Set {
                id: option.id.to_owned(),
                value,
            }));
        }
    }
    // Last, so a test running every row has the debug options act on the
    // document it built, not on a new project's.
    palette_commands.extend([
        Box::new(project::New) as Box<dyn Command>,
        Box::new(project::OpenDialog),
        Box::new(project::SaveAsDialog),
    ]);
    palette_commands
}

/// Available only while every node named is in the document.
fn require_nodes<'a>(
    ctx: &CommandContext,
    nodes: impl IntoIterator<Item = &'a NodeId>,
) -> Availability {
    match nodes
        .into_iter()
        .find(|node| !ctx.document.graph().contains(**node))
    {
        Some(missing) => Availability::Unavailable {
            reason: format!("node {missing} is no longer in the graph"),
        },
        None => Availability::Available,
    }
}

/// What every command that names a library node answers when it is not there.
fn missing_definition(definition: &NodeDefinitionId) -> Availability {
    Availability::Unavailable {
        reason: format!(
            "no node named {} in the library - check the file exists under res/Nodes",
            definition.name
        ),
    }
}
