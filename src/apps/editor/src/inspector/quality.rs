use super::hint;
use crate::command::commands::{graph, history};
use crate::command::{CoalesceKey, CommandQueue};
use crate::document::{AuthoredId, QualityTrade};
use crate::number_widget::{NumberWidget, Shown, gesture_ended};
use compiler::{BakeDecisions, BakeSetting};
use egui::{RichText, Ui};
use slots::{Domain, ResolutionScale, SoftRange};

/// The user's trade of the image of the UiNode `id` for speed: its resolution scale, and under
/// Advanced, its bake switch with what Auto decided and why, from the preview's last compile
/// (`bake_decisions`).
pub(super) fn quality_editor(
    ui: &mut Ui,
    id: AuthoredId,
    quality: QualityTrade,
    bake_decisions: &BakeDecisions,
    commands: &mut CommandQueue,
) {
    ui.separator();
    node_resolution_scale_row(ui, id, quality.resolution_scale, commands);
    egui::CollapsingHeader::new("Advanced")
        .id_salt(("inspector_advanced", id))
        .show(ui, |ui| {
            bake_row(ui, id, quality.bake_setting, commands);
            let mut decided = bake_decisions.of_ui_node(id).peekable();
            if decided.peek().is_none() {
                return hint(
                    ui,
                    "Nothing reads what it outputs where a bake could help, in what the preview shows.",
                );
            }
            for bake in decided {
                ui.label(RichText::new(format!("{}: {}", bake.function_label, bake.decision)).weak());
            }
        });
}

fn node_resolution_scale_row(
    ui: &mut Ui,
    id: AuthoredId,
    scale: ResolutionScale,
    commands: &mut CommandQueue,
) {
    let (edited, ended) = resolution_scale_field(
        ui,
        scale,
        "What it computes renders at this fraction of the scene's resolution, and the nodes reading it read it upscaled: lower is faster and blurrier, above 100% supersamples.",
    );
    if let Some(scale) = edited {
        commands.push(graph::SetResolutionScale { node: id, scale });
    }
    if ended {
        commands.push(history::EndEntry {
            key: CoalesceKey::ResolutionScale(id),
        });
    }
}

/// A row editing a resolution scale, `hover` saying what it scales: the scale edited, and whether
/// the gesture editing it ended.
pub(super) fn resolution_scale_field(
    ui: &mut Ui,
    scale: ResolutionScale,
    hover: &str,
) -> (Option<ResolutionScale>, bool) {
    const SOFT_MIN: f64 = 0.1;
    let mut edited = scale.get();
    let response = ui
        .horizontal(|ui| {
            // TODO(UI) a `widgets::help_icon` after the label, as "Bake" and
            // the scene's "Shape" too: an explanation on a plain label's hover
            // is never found.
            ui.label("Resolution").on_hover_text(hover);
            #[expect(
                clippy::unwrap_used,
                reason = "a constant range, its min below its max"
            )]
            let range = SoftRange::verified(Some(SOFT_MIN), Some(1.)).unwrap();
            ui.add(
                NumberWidget::new(&mut edited)
                    .range(range)
                    .domain(Some(Domain::POSITIVE))
                    .shown(Shown::InPercent),
            )
        })
        .inner;
    (
        (ResolutionScale::new(edited).ok()).filter(|edited| *edited != scale),
        gesture_ended(&response),
    )
}

fn bake_row(ui: &mut Ui, id: AuthoredId, bake: BakeSetting, commands: &mut CommandQueue) {
    ui.horizontal(|ui| {
        ui.label("Bake").on_hover_text(
            "Whether the nodes reading what it outputs read it from an image computed once per pixel, or compute it at each read. Auto bakes where it estimates a bake cheaper and losing no detail; Always may trade detail for speed; Never may only cost speed.",
        );
        for setting in [BakeSetting::Auto, BakeSetting::Always, BakeSetting::Never] {
            if ui
                .radio(bake == setting, setting.to_string())
                .clicked()
                && bake != setting
            {
                commands.push(graph::SetBake {
                    node: id,
                    bake: setting,
                });
            }
        }
    });
}
