//! What every place that shows an error draws: its kind, its headline,
//! what to try, and the desktop link for a browser limit.

use super::{Location, Report};
use crate::command::{CommandQueue, commands};
use crate::document::NodeId;
use egui::{Color32, RichText, Ui};
use utils::{Error, ErrorKind};

/// Magenta: nothing else in the UI is this colour, so a bug of ours is
/// never mistaken for the user's error.
const INTERNAL_COLOR: Color32 = Color32::from_rgb(0xff, 0x55, 0xff);

/// What a kind is called next to an error, in its colour.
pub fn kind_label(ui: &Ui, kind: ErrorKind) -> RichText {
    match kind {
        ErrorKind::User => RichText::new("Error").color(ui.visuals().error_fg_color),
        ErrorKind::Internal => RichText::new("Internal error").color(INTERNAL_COLOR),
        ErrorKind::Unsupported => {
            RichText::new("Not supported yet").color(ui.visuals().warn_fg_color)
        }
    }
}

/// The kind, what failed and why (the whole chain, outermost first: a
/// headline alone such as "Operation 'Load File' failed" hides the path and
/// the reason), the fixes and, for a browser limit, the link to the desktop
/// version. Returns the message's response, for a hover.
pub fn show_error_body(ui: &mut Ui, error: &Error) -> egui::Response {
    ui.label(kind_label(ui, error.kind()).strong());
    let headline = ui.add(egui::Label::new(error.to_string()).wrap());
    for fix in error.fixes() {
        ui.label(format!("Try: {fix}"));
    }
    if utils::is_unsupported_in_browser(error) {
        ui.hyperlink_to(
            "Download the desktop version",
            "https://coollab-art.com/Download",
        );
    }
    headline
}

/// The link to where the user fixes it, when the report knows: a node is
/// selected and brought into view, the export dialog reopened. Hovering it
/// outlines the node.
pub fn show_location_link(ui: &mut Ui, report: &Report, commands: &mut CommandQueue) {
    match &report.location {
        None => {}
        Some(Location::Nodes(nodes)) => {
            let go = ui.link("Show me where");
            if go.contains_pointer()
                && let Some(node) = nodes.first()
            {
                highlight_node(ui.ctx(), *node);
            }
            if go.clicked() {
                commands.push(commands::canvas::Select {
                    nodes: nodes.iter().copied().collect(),
                });
                commands.push(commands::canvas::Focus {
                    target: commands::canvas::FocusTarget::Nodes(nodes.clone()),
                });
            }
        }
        Some(Location::ExportDialog) => {
            let open = ui.link("Open the export dialog");
            if open.clicked() {
                commands.push(commands::image_export_dialog::Open);
            }
        }
    }
}

/// Where the node an error points at waits for the canvas to outline it.
const HIGHLIGHTED_NODE: &str = "error_highlighted_node";

/// The pointer is on an error that points at `node`: the canvas outlines it.
pub fn highlight_node(ctx: &egui::Context, node: NodeId) {
    ctx.data_mut(|data| data.insert_temp(egui::Id::new(HIGHLIGHTED_NODE), Some(node)));
}

/// The node to outline, if the pointer was on an error pointing at one
/// since the last call, which clears it.
pub fn take_highlighted_node(ctx: &egui::Context) -> Option<NodeId> {
    ctx.data_mut(|data| data.remove_temp::<Option<NodeId>>(egui::Id::new(HIGHLIGHTED_NODE)))
        .flatten()
}
