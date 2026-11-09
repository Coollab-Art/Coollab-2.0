//! The last frame the graph produced, and the widget that draws it.

use crate::command::CommandQueue;
use crate::errors::{Errors, StatusKey, show_error_body, show_location_link};
use runtime::ImageData;
use std::time::Duration;
use utils::{ImageSize, Result};

/// A compile or a load shorter than this shows no spinner, so a quick edit
/// doesn't flicker one.
pub(crate) const SPINNER_DELAY: Duration = Duration::from_millis(200);

pub fn encode_png(image: &image::RgbaImage) -> Result<Vec<u8>> {
    let mut png = std::io::Cursor::new(Vec::new());
    image.write_to(&mut png, image::ImageFormat::Png)?;
    Ok(png.into_inner())
}

/// The last frame the graph produced, and its binding into egui.
pub struct PreviewTexture {
    /// Held so the runtime's texture pool cannot recycle the texture egui is
    /// about to sample: it only reuses one nothing else still references.
    pub image: ImageData,
    pub texture_id: egui::TextureId,
}

/// Draws the rendered graph, and records the size to render the *next* frame at
/// (the graph is rendered before egui lays this out, so a resize takes one frame
/// to follow).
#[expect(
    clippy::too_many_arguments,
    reason = "independent handles of the editor's state, not one concept to bundle"
)]
pub fn show_preview(
    ui: &mut egui::Ui,
    preview_texture: Option<&PreviewTexture>,
    preview_size: &mut Option<ImageSize>,
    errors: &Errors,
    commands: &mut CommandQueue,
    frames_per_second: f32,
    compiling_for: Option<Duration>,
    loading_for: Option<Duration>,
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

    // The last good frame stays up while the next one compiles, and a file
    // still loading shows what stands in for it: this says it is coming.
    let busy = if compiling_for.is_some_and(|age| age >= SPINNER_DELAY) {
        Some("Your changes to the graph are being processed and will take effect shortly.")
    } else if loading_for.is_some_and(|age| age >= SPINNER_DELAY) {
        Some(
            "Some files the graph uses are still loading: the preview shows what they held before, or nothing, until they are here.",
        )
    } else {
        None
    };
    if let Some(why) = busy {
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
