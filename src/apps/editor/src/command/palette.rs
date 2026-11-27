//! The command palette: every command a user can run without arguments,
//! searchable, with the recent ones first. A row that cannot run now is
//! greyed out and says why, so the palette doubles as the place to learn
//! what a command needs.

use super::{Availability, Command, CommandQueue};
use crate::widgets::{self, Enabled};
use egui::{Key, RichText};
use utils::ranked_by_similarity;

/// How many recently run commands are shown before the rest.
const RECENT_SHOWN: usize = 5;

/// View state of the palette. Lives in the app; opened by
/// `commands::palette::Open`, closed by `commands::palette::Close` or by the
/// modal itself (Escape, a click outside, a row picked).
#[derive(Default)]
pub struct Palette {
    open: bool,
    query: String,
    /// Display names, most recent first, no duplicates.
    recent: Vec<String>,
}

/// One row: a command ready to run, and whether it can.
pub struct PaletteRow {
    pub command: Box<dyn Command>,
    pub availability: Availability,
}

impl Palette {
    /// Opens it with an empty search. Already open, it keeps what was typed.
    pub fn open(&mut self) {
        if !self.open {
            self.query.clear();
        }
        self.open = true;
    }

    pub fn close(&mut self) {
        self.open = false;
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Draws the palette if it is open. `rows` is every command the palette
    /// offers, already judged for availability; the one the user picks is
    /// pushed to `commands`.
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        rows: Vec<PaletteRow>,
        commands: &mut CommandQueue,
    ) {
        if !self.open {
            return;
        }
        let mut picked: Option<usize> = None;
        let ranked = self.ranked(&rows);

        let response = egui::Modal::new(egui::Id::new("command_palette")).show(ctx, |ui| {
            ui.set_width(ctx.content_rect().width() * 0.5);
            let search = widgets::text_field(
                ui,
                egui::TextEdit::singleline(&mut self.query).desired_width(f32::INFINITY),
                "Type a command...",
            );
            search.request_focus();
            let enter = ui.input(|input| input.key_pressed(Key::Enter));

            egui::ScrollArea::vertical()
                .max_height(ctx.content_rect().height() * 0.5)
                .show(ui, |ui| {
                    for (rank, &index) in ranked.iter().enumerate() {
                        let row = &rows[index];
                        let name = row.command.display_name();
                        match &row.availability {
                            Availability::Available => {
                                let label = if rank == 0 {
                                    RichText::new(&name).strong()
                                } else {
                                    RichText::new(&name)
                                };
                                if ui.selectable_label(false, label).clicked()
                                    || (enter && rank == 0)
                                {
                                    picked = Some(index);
                                }
                            }
                            Availability::Unavailable { reason }
                            | Availability::NothingToDo { reason } => {
                                widgets::add_enabled(
                                    ui,
                                    Enabled::No {
                                        why: reason.clone(),
                                    },
                                    egui::Label::new(
                                        RichText::new(&name).color(ui.visuals().weak_text_color()),
                                    ),
                                );
                                let weak = ui.visuals().weak_text_color();
                                ui.small(RichText::new(reason).color(weak).italics());
                            }
                        }
                    }
                });
        });

        if let Some(index) = picked {
            let mut rows = rows;
            let row = rows.swap_remove(index);
            self.remember(row.command.display_name());
            commands.push_boxed(row.command);
            self.open = false;
        } else if response.should_close() {
            self.open = false;
        }
    }

    /// Row indices, best first: with no query, the recent commands then the
    /// rest in the order given; with a query, ranked by similarity to it.
    fn ranked(&self, rows: &[PaletteRow]) -> Vec<usize> {
        let names: Vec<String> = rows.iter().map(|row| row.command.display_name()).collect();
        let index_of = |name: &str| names.iter().position(|candidate| candidate == name);
        if self.query.trim().is_empty() {
            let recent: Vec<usize> = self
                .recent
                .iter()
                .take(RECENT_SHOWN)
                .filter_map(|name| index_of(name))
                .collect();
            let rest: Vec<usize> = (0..rows.len())
                .filter(|index| !recent.contains(index))
                .collect();
            recent.into_iter().chain(rest).collect()
        } else {
            // It only reorders: every row stays.
            ranked_by_similarity(
                &self.query,
                0..rows.len(),
                |index| [(&names[*index], 1.0)],
                0.0,
            )
        }
    }

    fn remember(&mut self, name: String) {
        self.recent.retain(|recent| *recent != name);
        self.recent.insert(0, name);
    }
}
