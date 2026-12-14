//! What to do with files too big to copy into a project without asking:
//! asked for when importing one, with the limit editable right there
//! (`208-Project Assets.md`).

use crate::command::CommandQueue;
use crate::command::commands::{project, user_settings};
use crate::number_widget::NumberWidget;
use crate::project::{ImportMode, LargeFile};
use crate::widgets::help_icon;
use slots::{Domain, DragSpeed};
use std::path::PathBuf;
use utils::format_file_size;

/// An import waiting for the user's answer.
// TODO(Assets) keep the candidates found, so the answer resumes the import
// without walking the folders again: a file grown past the limit since gets a
// mode nobody was asked about. The files left out (`find_candidates`) are kept
// with them, for the warning the resumed import gives.
pub struct LargeImport {
    pub paths: Vec<PathBuf>,
    /// The files bigger than the limit, which the question is about.
    pub large: Vec<LargeFile>,
    pub place_at: Option<crate::placeable::PlaceAt>,
}

/// The answers, in the order they are offered.
const ANSWERS: [ImportMode; 3] = [ImportMode::Copy, ImportMode::Link, ImportMode::Move];

/// The label of `mode`'s button, and what it does, for its help icon.
fn answer_texts(mode: ImportMode) -> (&'static str, &'static str) {
    match mode {
        ImportMode::Copy => (
            "Copy anyway",
            r"Copies the file into the project folder, and leaves the original where it is.

+ The project holds everything it needs: it keeps working wherever the original goes, and can be moved or sent to another computer as one folder.
- The file takes twice the disk space: once for the original, once for the copy.",
        ),
        ImportMode::Link => (
            "Leave in place",
            r"The project uses the file where it is now, without copying it.

+ Takes no extra disk space.
- If the file is moved, renamed or deleted, the project can no longer find it, until you locate it again.
- The file is not in the project folder: moving the project to another computer leaves it behind, and the people you share the project with don't have it.",
        ),
        ImportMode::Move => (
            "Move into the project",
            r"Moves the file into the project folder: it is no longer where it was.

+ The project holds everything it needs, and the file takes no extra disk space.
- Anything else that used the file from its old place can no longer find it.",
        ),
    }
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
    let response = egui::Modal::new(egui::Id::unique("large_import_prompt")).show(ctx, |ui| {
        ui.set_width(460.0);
        ui.heading("Big file");
        ui.label(match import.large.len() {
            1 => format!("This file is bigger than {limit_in_megabytes} MB:"),
            count => format!("These {count} files are bigger than {limit_in_megabytes} MB:"),
        });
        egui::Grid::new("large_files").show(ui, |ui| {
            for file in &import.large {
                ui.label(utils::display_filename(&file.path));
                ui.weak(format_file_size(file.size_in_bytes));
                ui.end_row();
            }
        });
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            for mode in ANSWERS {
                let (label, explanation) = answer_texts(mode);
                if ui.button(label).clicked() {
                    answer = Some(mode);
                }
                help_icon(ui, explanation);
                ui.add_space(8.0);
            }
        });
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label("Ask above");
            let mut limit = limit_in_megabytes;
            let field = NumberWidget::new(&mut limit)
                .speed(DragSpeed::DEFAULT_LOGARITHMIC)
                .domain(Some(Domain::NON_NEGATIVE))
                .suffix(" MB")
                .width(96.0);
            if ui.add(field).changed() {
                commands.push(user_settings::Set {
                    id: "import_ask_above_in_megabytes".to_owned(),
                    value: serde_json::json!(limit),
                });
            }
            help_icon(
                ui,
                "Importing a file bigger than this asks this question. Smaller ones are copied into the project without asking.",
            );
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
