use crate::document::{Document, NodeId};
use compiler::BakeDecisions;
use egui_extras::{Column, TableBuilder};

/// Every function the preview's last compile read where a bake could happen: the UiNode it serves,
/// how often it is read per point, what one evaluation costs, and whether it is read baked and why.
pub fn show_bake_decisions(ui: &mut egui::Ui, decisions: &BakeDecisions, document: &Document) {
    let all = decisions.all();
    if all.is_empty() {
        ui.label("The preview reads no function where a bake could happen.");
        return;
    }
    TableBuilder::new(ui)
        .striped(true)
        .column(Column::auto().resizable(true))
        .column(Column::auto().resizable(true))
        .column(Column::auto())
        .column(Column::auto())
        .column(Column::remainder().clip(true))
        .header(20.0, |mut header| {
            for title in ["Node", "Function", "Reads per point", "Cost", "Decision"] {
                header.col(|ui| {
                    ui.strong(title);
                });
            }
        })
        .body(|body| {
            body.rows(18.0, all.len(), |mut row| {
                let bake = &all[row.index()];
                let node = (bake.ui_node).map_or_else(
                    || "-".to_owned(),
                    |id| {
                        (document.node(NodeId::from_authored(id))).map_or_else(
                            || id.to_string(),
                            |node| node.payload.name(document.entries()),
                        )
                    },
                );
                row.col(|ui| {
                    ui.label(node);
                });
                row.col(|ui| {
                    ui.label(&bake.function_label);
                });
                row.col(|ui| {
                    ui.label(format!("{}", bake.evaluations_per_point));
                });
                row.col(|ui| {
                    ui.label(format!("{:.0}", bake.cost));
                });
                row.col(|ui| {
                    ui.label(bake.decision.to_string());
                });
            });
        });
}
