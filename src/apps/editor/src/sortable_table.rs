//! A table whose columns sort on a click of their header: once ascending,
//! again descending. A thin layer over `egui_extras`' `TableBuilder`, which
//! has no sorting of its own.

use egui::{Id, Ui};
use egui_extras::{Column, TableBuilder, TableRow};
use std::cmp::Ordering;

pub struct SortableColumn<Row> {
    pub title: &'static str,
    pub width: Column,
    /// `None` for a column that does not sort, like one of buttons.
    pub compare: Option<fn(&Row, &Row) -> Ordering>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sort {
    /// Index into the table's columns.
    pub column: usize,
    pub descending: bool,
}

pub struct SortableTable<'a, Row> {
    id: Id,
    columns: &'a [SortableColumn<Row>],
    sort: Sort,
}

impl<'a, Row> SortableTable<'a, Row> {
    /// `default_sort` applies until the user clicks a header; the choice is
    /// then remembered under `id_salt` for the session.
    pub fn new(
        ui: &Ui,
        id_salt: impl egui::AsIdSalt,
        columns: &'a [SortableColumn<Row>],
        default_sort: Sort,
    ) -> Self {
        let id = ui.scope_id().with(id_salt);
        let sort = ui
            .data(|data| data.get_temp::<Sort>(id))
            .filter(|sort| {
                columns
                    .get(sort.column)
                    .is_some_and(|column| column.compare.is_some())
            })
            .unwrap_or(default_sort);
        Self { id, columns, sort }
    }

    /// What the rows are sorted by: the caller sorts them, so it can keep
    /// them in groups.
    pub fn compare(&self, a: &Row, b: &Row) -> Ordering {
        let Some(compare) = self
            .columns
            .get(self.sort.column)
            .and_then(|column| column.compare)
        else {
            return Ordering::Equal;
        };
        let ordering = compare(a, b);
        if self.sort.descending {
            ordering.reverse()
        } else {
            ordering
        }
    }

    /// Draws the header and `rows` in the order given. A header click takes
    /// effect from the next frame, which it asks for. The rows need not be
    /// what the columns compare: grouped rows sort by their group.
    pub fn show<Item>(
        self,
        ui: &mut Ui,
        rows: &[Item],
        row_height: f32,
        mut row_ui: impl FnMut(&mut TableRow<'_, '_>, &Item),
    ) {
        let mut clicked = None;
        let mut builder = TableBuilder::new(ui).id_salt(self.id).striped(true);
        for column in self.columns {
            builder = builder.column(column.width);
        }
        builder
            .header(18.0, |mut header| {
                for (index, column) in self.columns.iter().enumerate() {
                    header.col(|ui| {
                        if column.compare.is_none() {
                            ui.strong(column.title);
                            return;
                        }
                        let active = self.sort.column == index;
                        let title = match (active, self.sort.descending) {
                            (false, _) => column.title.to_owned(),
                            (true, false) => format!("{} \u{23F6}", column.title),
                            (true, true) => format!("{} \u{23F7}", column.title),
                        };
                        let response = ui
                            .selectable_label(active, egui::RichText::new(title).strong())
                            .on_hover_text("Sort by this column; click again to reverse");
                        if response.clicked() {
                            clicked = Some(index);
                        }
                    });
                }
            })
            .body(|mut body| {
                for row in rows {
                    body.row(row_height, |mut table_row| row_ui(&mut table_row, row));
                }
            });
        if let Some(column) = clicked {
            let sort = Sort {
                column,
                descending: column == self.sort.column && !self.sort.descending,
            };
            ui.data_mut(|data| data.insert_temp(self.id, sort));
            ui.ctx().request_repaint();
        }
    }
}
