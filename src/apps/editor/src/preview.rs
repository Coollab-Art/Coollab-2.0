//! The last frame the graph produced, and the widget that draws it.

use runtime::ImageData;
use std::time::Duration;
use utils::{Error, ImageSize, Result};

/// A compile shorter than this shows no spinner, so a quick edit doesn't
/// flicker one.
const SPINNER_DELAY: Duration = Duration::from_millis(200);

pub fn encode_png(image: &image::RgbaImage) -> Result<Vec<u8>> {
    let mut png = std::io::Cursor::new(Vec::new());
    image.write_to(&mut png, image::ImageFormat::Png)?;
    Ok(png.into_inner())
}

/// The last frame the graph produced, and its binding into egui.
pub struct Preview {
    /// Held so the runtime's texture pool cannot recycle the texture egui is
    /// about to sample: it only reuses one nothing else still references.
    pub image: ImageData,
    pub texture_id: egui::TextureId,
}

/// Draws the rendered graph, and records the size to render the *next* frame at
/// (the graph is rendered before egui lays this out, so a resize takes one frame
/// to follow).
pub fn show_preview(
    ui: &mut egui::Ui,
    preview: Option<&Preview>,
    preview_size: &mut Option<ImageSize>,
    last_error: Option<&Error>,
    frames_per_second: f32,
    compiling_for: Option<Duration>,
) {
    let available = ui.available_size();
    *preview_size = Some(ImageSize::new_clamped(
        (available.x * ui.ctx().pixels_per_point()) as u32,
        (available.y * ui.ctx().pixels_per_point()) as u32,
    ));

    if let Some(preview) = preview {
        egui::Image::from_texture((preview.texture_id, available))
            .fit_to_exact_size(available)
            .paint_at(ui, ui.max_rect());
    }

    // TODO(Editor) a corner of the preview is where it fits today, not where it
    // belongs - it measures the whole app, not the render. It moves to a status
    // bar once there is one; see [[Editor]].
    ui.painter().text(
        ui.max_rect().right_top() + egui::vec2(-6.0, 6.0),
        egui::Align2::RIGHT_TOP,
        format!("{frames_per_second:.0} FPS"),
        egui::FontId::monospace(12.0),
        egui::Color32::from_white_alpha(160),
    );

    // The last good frame stays up while the next one compiles; this says
    // the edit was seen.
    if compiling_for.is_some_and(|age| age >= SPINNER_DELAY) {
        let corner = ui.max_rect().left_top() + egui::vec2(8.0, 8.0);
        ui.put(
            egui::Rect::from_min_size(corner, egui::vec2(18.0, 18.0)),
            egui::Spinner::new(),
        )
        .on_hover_text(
            "Your changes to the graph are being processed and will take effect shortly.",
        );
    }

    // Over the image rather than instead of it: the last good frame stays
    // visible while a broken edit is being fixed.
    if let Some(error) = last_error {
        let (label, color) = if utils::is_internal(error) {
            (
                "Internal error (this is a bug)",
                egui::Color32::from_rgb(0xff, 0x55, 0xff),
            )
        } else {
            ("Error", egui::Color32::from_rgb(0xff, 0x80, 0x40))
        };
        egui::Frame::popup(ui.style())
            .fill(egui::Color32::from_black_alpha(220))
            .show(ui, |ui| {
                ui.colored_label(color, label);
                ui.label(error.to_string());
                if utils::is_unsupported_in_browser(error) {
                    ui.hyperlink_to(
                        "Download the desktop version",
                        "https://coollab-art.com/Download",
                    );
                }
            });
    }
}
