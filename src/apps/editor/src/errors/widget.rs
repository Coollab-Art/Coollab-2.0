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

/// The link to where the user fixes it, when the report knows: a UiNode is
/// selected and brought into view, the export dialog reopened. Hovering it
/// outlines the UiNodes.
pub fn show_location_link(ui: &mut Ui, report: &Report, commands: &mut CommandQueue) {
    match &report.location {
        None => {}
        Some(Location::Nodes(nodes)) => {
            let go = ui.link("Show me where");
            if go.contains_pointer() {
                highlight_nodes(ui.ctx(), nodes);
            }
            if go.clicked() {
                commands.push(commands::canvas::Select {
                    nodes: nodes.iter().copied().collect(),
                    wires: Default::default(),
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
        Some(Location::CostliestNodes { nodes, halved }) => {
            if let (Some(costliest), Some(halved)) = (nodes.first(), halved) {
                let halve = ui.link(format!(
                    "Render the costliest node at {:.0}% of its resolution",
                    halved.get() * 100.0
                ));
                if halve.contains_pointer() {
                    highlight_nodes(ui.ctx(), &[*costliest]);
                }
                if halve.clicked() {
                    commands.push(commands::graph::SetResolutionScale {
                        node: *costliest,
                        scale: *halved,
                    });
                }
            }
            let show = ui.link("Show what each node costs");
            if show.contains_pointer() {
                highlight_nodes(ui.ctx(), nodes);
            }
            if show.clicked() {
                commands.push(commands::canvas::ShowPerformance { shown: Some(true) });
                commands.push(commands::canvas::Select {
                    nodes: nodes.iter().copied().collect(),
                    wires: Default::default(),
                });
                commands.push(commands::canvas::Focus {
                    target: commands::canvas::FocusTarget::Nodes(nodes.clone()),
                });
            }
        }
    }
}

/// Where the UiNodes an error points at wait for the canvas to outline them.
const HIGHLIGHTED_NODES: &str = "error_highlighted_nodes";

/// The pointer is on an error that points at `nodes`: the canvas outlines
/// them.
pub fn highlight_nodes(ctx: &egui::Context, nodes: &[NodeId]) {
    ctx.data_mut(|data| data.insert_temp(egui::Id::new(HIGHLIGHTED_NODES), nodes.to_vec()));
}

/// The UiNodes to outline, if the pointer was on an error pointing at some
/// since the last call, which clears them.
pub fn take_highlighted_nodes(ctx: &egui::Context) -> Vec<NodeId> {
    ctx.data_mut(|data| data.remove_temp::<Vec<NodeId>>(egui::Id::new(HIGHLIGHTED_NODES)))
        .unwrap_or_default()
}
