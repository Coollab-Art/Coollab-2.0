//! What to do with files too big to copy into a project without asking:
//! asked for when importing one, with the limit editable right there
//! (`208-Project Assets.md`).

use crate::command::CommandQueue;
use crate::command::commands::{project, user_settings};
use crate::number_widget::NumberWidget;
use crate::project::ImportMode;
use slots::{Domain, DragSpeed};
use std::path::PathBuf;

/// An import waiting for the user's answer.
pub struct LargeImport {
    pub paths: Vec<PathBuf>,
    /// Those bigger than the limit, what the question is about.
    pub large: Vec<PathBuf>,
    pub place_at: Option<crate::project::PlaceAt>,
}

pub fn show_large_import_prompt(
    ctx: &egui::Context,
    pending: &mut Option<LargeImport>,
    limit_in_megabytes: u64,
    commands: &mut CommandQueue,
) {
    let Some(import) = pending else {
        return;
    };
    let mut answer = None;
    let response = egui::Modal::new(egui::Id::new("large_import_prompt")).show(ctx, |ui| {
        ui.set_width(460.0);
        ui.heading("Big files");
        ui.label(match import.large.len() {
            1 => format!("This file is bigger than {limit_in_megabytes} MB:"),
            count => format!("These {count} files are bigger than {limit_in_megabytes} MB:"),
        });
        for path in &import.large {
            ui.label(utils::display_filename(path));
        }
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if ui
                .button("Move into the project")
                .on_hover_text("The original goes to the recycle bin")
                .clicked()
            {
                answer = Some(ImportMode::Move);
            }
            if ui.button("Copy into the project").clicked() {
                answer = Some(ImportMode::Copy);
            }
            if ui
                .button("Leave in place")
                .on_hover_text("The project links to the file where it is")
                .clicked()
            {
                answer = Some(ImportMode::Link);
            }
        });
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label("Ask above");
            let mut limit = limit_in_megabytes;
            let field = NumberWidget::new(&mut limit)
                .speed(DragSpeed::Logarithmic {
                    decades_per_cm: 0.2,
                })
                .domain(Some(Domain::NON_NEGATIVE))
                .suffix(" MB");
            if ui
                .add_sized([96.0, ui.spacing().interact_size.y], field)
                .changed()
            {
                commands.push(user_settings::Set {
                    id: "import_ask_above_in_megabytes".to_owned(),
                    value: serde_json::json!(limit),
                });
            }
        });
    });
    if let Some(large_files) = answer {
        if let Some(import) = pending.take() {
            commands.push(project::Import {
                paths: import.paths,
                large_files: Some(large_files),
                place_at: import.place_at,
            });
        }
    } else if response.should_close() {
        *pending = None;
    }
}
