//! Answering `window.ui_tree` and `window.click` from egui's AccessKit tree.
//! Whether egui builds that tree is the host's call (`wants_accesskit`): it
//! also knows whether a screen reader is reading it.

use super::EditorState;
use crate::command::{CommandOutput, PendingOutputSender};
use crate::ui_tree::{UiTree, UiTreeRequest};
use egui::accesskit::{ActionRequest, TreeUpdate};
use std::sync::{Arc, Mutex, PoisonError};

/// The commands waiting on a frame. Each is answered from a frame drawn
/// entirely after it was asked, so it sees what every earlier command did
/// (`187-Window Click and UI Tree.md`).
pub(super) struct UiAutomation {
    /// The tree egui described this frame, while a request waits on one.
    captured: Arc<Mutex<CapturedTree>>,
    /// Asked by this frame's commands, answered from the next frame's tree.
    asked: Vec<UiTreeRequest>,
    /// Asked earlier, answered from the tree this frame draws.
    due: Vec<UiTreeRequest>,
    /// Clicks to hand egui with the next frame's input.
    to_click: Vec<(ActionRequest, PendingOutputSender)>,
    /// Clicks egui got with this frame's input, done once it has run.
    clicked: Vec<PendingOutputSender>,
}

impl UiAutomation {
    /// Reads the tree off every frame `ctx` runs from now on.
    pub(super) fn installed_on(ctx: &egui::Context) -> Self {
        let captured = Arc::new(Mutex::new(CapturedTree::default()));
        ctx.add_plugin(TreeCapture {
            captured: captured.clone(),
        });
        Self {
            captured,
            asked: Vec::new(),
            due: Vec::new(),
            to_click: Vec::new(),
            clicked: Vec::new(),
        }
    }

    pub(super) fn asked(&mut self, requests: Vec<UiTreeRequest>) {
        self.asked.extend(requests);
    }

    fn is_idle(&self) -> bool {
        self.asked.is_empty()
            && self.due.is_empty()
            && self.to_click.is_empty()
            && self.clicked.is_empty()
    }
}

impl EditorState {
    /// Whether egui should describe the UI next frame, for a command waiting
    /// on the tree. Building it costs every frame, so only while it is read.
    pub fn wants_accesskit(&self) -> bool {
        !self.ui_automation.is_idle()
    }

    /// What the host adds to the next frame's input: the clicks
    /// `window.click` resolved. Through egui's own input, so a click lands the
    /// same whichever host runs the frame.
    pub fn take_input_events(&mut self) -> Vec<egui::Event> {
        let automation = &mut self.ui_automation;
        std::mem::take(&mut automation.to_click)
            .into_iter()
            .map(|(request, reply)| {
                automation.clicked.push(reply);
                egui::Event::AccessKitActionRequest(request)
            })
            .collect()
    }

    /// Once the frame has run.
    pub(super) fn answer_ui_tree_requests(&mut self) {
        let automation = &mut self.ui_automation;
        let update = lock(&automation.captured).update.take();
        let update = update.as_ref();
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
        let asked = std::mem::take(&mut automation.asked);
        automation.due.extend(asked);
        lock(&automation.captured).wanted = !automation.is_idle();
    }
}

/// Copies the tree out of each frame's output while a request waits on one.
/// A hook inside egui rather than the host's `FullOutput`, so every host
/// gets it: `egui_kittest` takes the tree out of the output before handing
/// the output back.
struct TreeCapture {
    captured: Arc<Mutex<CapturedTree>>,
}

#[derive(Default)]
struct CapturedTree {
    wanted: bool,
    update: Option<TreeUpdate>,
}

impl egui::Plugin for TreeCapture {
    fn debug_name(&self) -> &'static str {
        "ui_automation"
    }

    fn output_hook(&mut self, _ctx: &egui::Context, output: &mut egui::FullOutput) {
        let mut captured = lock(&self.captured);
        if captured.wanted && output.platform_output.accesskit_update.is_some() {
            captured.update = output.platform_output.accesskit_update.clone();
        }
    }
}

/// Only this module locks it, and nothing in it panics while holding it.
fn lock(captured: &Mutex<CapturedTree>) -> std::sync::MutexGuard<'_, CapturedTree> {
    captured.lock().unwrap_or_else(PoisonError::into_inner)
}
