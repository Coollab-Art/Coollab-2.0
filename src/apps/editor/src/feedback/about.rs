//! About Coollab: which version this is - the answer to "am I up to date?"
//! and to "which version are you on?" - and where to find us. No system
//! info: the log has it, and a bug report sends the log.

use super::links::{DISCORD, GITHUB, WEBSITE};
use egui::RichText;

/// Whether the window is open. Opened by `help.about`.
#[derive(Default)]
pub struct About {
    pub open: bool,
}

pub fn show_about_window(ctx: &egui::Context, about: &mut About) {
    if !about.open {
        return;
    }
    let mut open = true;
    egui::Window::new("About Coollab")
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .show(ctx, |ui| {
            ui.heading(format!("Coollab {}", env!("CARGO_PKG_VERSION")));
            // Selectable: what a user copies into a message to us.
            ui.add(
                egui::Label::new(
                    RichText::new(format!(
                        "commit {}{}",
                        env!("COOLLAB_GIT_COMMIT"),
                        if cfg!(debug_assertions) {
                            ", debug build"
                        } else {
                            ""
                        }
                    ))
                    .small()
                    .weak(),
                )
                .selectable(true),
            );
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.hyperlink_to("Website", WEBSITE);
                ui.hyperlink_to("Discord", DISCORD);
                ui.hyperlink_to("GitHub", GITHUB);
            });
            ui.add_space(8.0);
            ui.label(RichText::new("Free software, under the GNU GPL v3 or later.").small());
        });
    about.open = open;
}
