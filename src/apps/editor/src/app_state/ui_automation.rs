//! Answering `window.ui_tree` and `window.click` from egui's AccessKit tree,
//! and having egui build that tree only while something reads it: a screen
//! reader, or one of those commands.

use super::AppState;
use crate::command::{CommandOutput, PendingOutputSender};
use crate::ui_tree::{UiTree, UiTreeRequest};
use egui::accesskit::{ActionRequest, TreeUpdate};
use egui_winit::accesskit_winit;

/// The commands waiting on a frame. Each is answered from a frame drawn
/// entirely after it was asked, so it sees what every earlier command did
/// (`187-Window Click and UI Tree.md`).
#[derive(Default)]
pub(super) struct UiAutomation {
    /// Asked last frame, answered from the tree this frame draws.
    due: Vec<UiTreeRequest>,
    /// Clicks to hand egui with the next frame's input.
    to_click: Vec<(ActionRequest, PendingOutputSender)>,
    /// Clicks egui got with this frame's input, done once it has run.
    clicked: Vec<PendingOutputSender>,
}

impl UiAutomation {
    fn is_idle(&self) -> bool {
        self.due.is_empty() && self.to_click.is_empty() && self.clicked.is_empty()
    }
}

impl AppState {
    /// From the operating system's accessibility layer, through the event
    /// loop.
    pub fn on_accesskit_event(&mut self, event: accesskit_winit::WindowEvent) {
        match event {
            accesskit_winit::WindowEvent::InitialTreeRequested => {
                self.assistive_technology_attached = true;
                self.egui_ctx.enable_accesskit();
            }
            accesskit_winit::WindowEvent::ActionRequested(request) => {
                self.egui_winit_state.on_accesskit_action_request(request);
            }
            accesskit_winit::WindowEvent::AccessibilityDeactivated => {
                self.assistive_technology_attached = false;
            }
        }
        self.window.request_redraw();
    }

    /// Before the frame takes its input.
    pub(super) fn send_pending_clicks(&mut self) {
        for (request, reply) in std::mem::take(&mut self.ui_automation.to_click) {
            self.egui_winit_state.on_accesskit_action_request(request);
            self.ui_automation.clicked.push(reply);
        }
    }

    /// After the frame is built, before its output goes to the platform.
    /// `asked` are the requests this frame's commands made.
    pub(super) fn answer_ui_tree_requests(
        &mut self,
        update: Option<&TreeUpdate>,
        asked: Vec<UiTreeRequest>,
    ) {
        let automation = &mut self.ui_automation;
        for reply in automation.clicked.drain(..) {
            reply.send(Ok(CommandOutput::Nothing));
        }

        let due: Vec<UiTreeRequest> = std::mem::take(&mut automation.due)
            .into_iter()
            .filter(|request| !request.is_abandoned())
            .collect();
        match update {
            // The tree was off this frame: it is on from the next.
            None => automation.due = due,
            Some(_) if due.is_empty() => {}
            Some(update) => match UiTree::new(update) {
                // An error is not `Clone`; a client only ever reads its message.
                Err(error) => {
                    for request in due {
                        request.into_reply().send(Err(error.to_string().into()));
                    }
                }
                Ok(tree) => {
                    for request in due {
                        match request {
                            UiTreeRequest::Describe(reply) => {
                                reply.send(Ok(CommandOutput::Json(tree.describe())));
                            }
                            UiTreeRequest::Click { widget, reply } => {
                                match tree.click_request(&widget) {
                                    Ok(click) => automation.to_click.push((click, reply)),
                                    Err(error) => reply.send(Err(error)),
                                }
                            }
                        }
                    }
                }
            },
        }
        automation.due.extend(asked);

        // Building the tree costs every frame, so only while it is read.
        if self.assistive_technology_attached || !self.ui_automation.is_idle() {
            self.egui_ctx.enable_accesskit();
        } else {
            self.egui_ctx.disable_accesskit();
        }
    }
}
