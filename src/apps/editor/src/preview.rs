//! The last frame the graph produced, and the widget that draws it.

use crate::command::commands::preview::ShowOutput;
use crate::command::{CommandQueue, commands};
use crate::command_button::command_button;
use crate::document::Document;
use crate::errors::{Errors, StatusKey, show_error_body, show_location_link};
use crate::node_graph::{NodeGraphState, output_nodes};
use runtime::ImageData;
use utils::{ImageSize, Result};

/// Why the preview shows a spinner: the last good frame stays up while the
/// next one compiles, and a file still loading shows what stands in for it.
#[derive(Clone, Copy, Debug)]
pub enum Busy {
    Compiling,
    Loading,
}

pub fn encode_png(image: &image::RgbaImage) -> Result<Vec<u8>> {
    let mut png = std::io::Cursor::new(Vec::new());
    image.write_to(&mut png, image::ImageFormat::Png)?;
    Ok(png.into_inner())
}

/// The last frame the graph produced, and its binding into egui.
pub struct PreviewTexture {
    /// The image shown. Held so the runtime's texture pool cannot
    /// recycle the texture egui is about to sample: it only reuses one
    /// nothing else still references.
    pub image: ImageData,
    pub texture_id: egui::TextureId,
}

/// Draws the rendered graph, and records the size to render the *next* frame at
/// (the graph is rendered before egui lays this out, so a resize takes one frame
/// to follow).
pub fn show_preview(
    ui: &mut egui::Ui,
    preview_texture: Option<&PreviewTexture>,
    preview_size: &mut Option<ImageSize>,
    errors: &Errors,
    commands: &mut CommandQueue,
    frames_per_second: f32,
    busy: Option<Busy>,
) {
    let available = ui.available_size();
    *preview_size = Some(ImageSize::new_clamped(
        (available.x * ui.ctx().pixels_per_point()) as u32,
        (available.y * ui.ctx().pixels_per_point()) as u32,
    ));

    if let Some(preview_texture) = preview_texture {
        egui::Image::from_texture((preview_texture.texture_id, available))
            .fit_to_exact_size(available)
            .paint_at(ui, ui.max_rect());
    }

    // TODO(Editor) a corner of the preview is where it fits today, not where it
    // belongs - it measures the whole app, not the render. It moves to a status
    // bar once there is one; see `Editor.md`.
    ui.painter().text(
        ui.max_rect().right_top() + egui::vec2(-6.0, 6.0),
        egui::Align2::RIGHT_TOP,
        format!("{frames_per_second:.0} FPS"),
        egui::FontId::monospace(12.0),
        egui::Color32::from_white_alpha(160),
    );

    if let Some(busy) = busy {
        let why = match busy {
            Busy::Compiling => {
                "Your changes to the graph are being processed and will take effect shortly."
            }
            Busy::Loading => {
                "Some files the graph uses are still loading: the preview shows what they held before, or nothing, until they are here."
            }
        };
        let corner = ui.max_rect().left_top() + egui::vec2(8.0, 8.0);
        ui.put(
            egui::Rect::from_min_size(corner, egui::vec2(18.0, 18.0)),
            egui::Spinner::new(),
        )
        .on_hover_text(why);
    }

    // Over the image rather than instead of it: the last good frame stays
    // visible while a broken edit is being fixed.
    let shown: Vec<_> = [
        StatusKey::Compile,
        StatusKey::Render,
        StatusKey::GpuDevice,
        StatusKey::AudioDevice,
    ]
    .iter()
    .filter_map(|key| errors.status(key))
    .collect();
    if shown.is_empty() {
        return;
    }
    egui::Frame::popup(ui.style())
        .fill(egui::Color32::from_black_alpha(220))
        .show(ui, |ui| {
            for report in shown {
                show_error_body(ui, &report.error);
                show_location_link(ui, report, commands);
            }
        });
}

/// What the preview shows, along its bottom edge: the node "Preview this
/// node" picked, and the way back to the output; or, of a scene of several
/// outputs, which one. A hint over an empty preview for a scene with no
/// Output node, or nothing wired into it: the preview shows nothing of its
/// own choosing.
pub fn show_previewed(
    ui: &mut egui::Ui,
    document: &Document,
    node_graph: &NodeGraphState,
    commands: &mut CommandQueue,
) {
    let Some(graph) = node_graph.shown_graph(document) else {
        return;
    };
    let previewed = node_graph.previewed();
    let previewed_node = previewed
        .node
        .and_then(|node| graph.node(node))
        .map(|node| node.payload.name(document.callable_scenes()));
    let outputs = output_nodes(graph);
    let empty = match node_graph.preview_root(document) {
        None => {
            Some("Add an Output node to the scene, and wire what it makes into it, to see it here.")
        }
        Some(root) if document.is_unwired_output(root) => {
            Some("Wire what the scene makes into its Output node to see it here.")
        }
        Some(_) => None,
    };
    // Children that take no room in `ui`: the errors are laid out after.
    if let Some(hint) = empty {
        let layout = egui::Layout::centered_and_justified(egui::Direction::TopDown);
        ui.new_child(
            egui::UiBuilder::new()
                .max_rect(ui.max_rect())
                .layout(layout),
        )
        .label(egui::RichText::new(hint).weak());
    }
    let rect = ui.max_rect();
    let bar = egui::Rect::from_min_max(
        rect.left_bottom() + egui::vec2(8.0, -30.0),
        rect.right_bottom() + egui::vec2(-8.0, -6.0),
    );
    ui.new_child(egui::UiBuilder::new().max_rect(bar))
        .horizontal(|ui| match previewed_node {
            Some(name) => {
                ui.label(format!("Previewing {name}"));
                command_button::<ShowOutput>(ui, commands, egui::Button::new("Preview the output"));
            }
            None if outputs.len() > 1 => {
                let picked = previewed
                    .output
                    .as_ref()
                    .and_then(|picked| outputs.iter().find(|output| &output.id == picked))
                    .or(outputs.first());
                let shown = picked.map_or("", |output| output.label.as_str());
                ui.label("Output");
                egui::ComboBox::from_id_salt("preview_output")
                    .selected_text(shown)
                    .show_ui(ui, |ui| {
                        for output in &outputs {
                            let is_picked = picked.is_some_and(|picked| picked.id == output.id);
                            if ui.selectable_label(is_picked, &output.label).clicked() {
                                commands.push(commands::preview::ShowOutput {
                                    output: Some(output.id.to_string()),
                                });
                            }
                        }
                    });
            }
            None => {}
        });
}
