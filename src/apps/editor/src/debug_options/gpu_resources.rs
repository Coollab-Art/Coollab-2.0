use crate::resource_monitor::{ResourceMonitor, ResourceSample};
use std::time::Duration;

/// What the GPU, the cache store and the process hold now, and how it went
/// over the session: a leak is a line that keeps rising.
pub fn show_gpu_resources(ui: &mut egui::Ui, monitor: &ResourceMonitor) {
    // Sampled once a second.
    ui.ctx().request_repaint_after(Duration::from_secs(1));
    let Some(latest) = monitor.latest() else {
        ui.label("No sample yet.");
        return;
    };
    egui::ScrollArea::vertical().show(ui, |ui| {
        ui.heading("Over the session");
        fn mebibytes(bytes: u64) -> f64 {
            bytes as f64 / f64::from(1 << 20)
        }
        for (name, value) in [
            (
                "Textures (MiB)",
                (|sample: &ResourceSample| mebibytes(sample.gpu.texture_bytes))
                    as fn(&ResourceSample) -> f64,
            ),
            ("Buffers (MiB)", |sample| mebibytes(sample.gpu.buffer_bytes)),
            ("Cache store on the GPU (MiB)", |sample| {
                mebibytes(sample.cache_bytes.vram)
            }),
            ("Cache store in RAM (MiB)", |sample| {
                mebibytes(sample.cache_bytes.ram)
            }),
            ("Process (MiB)", |sample| {
                mebibytes(sample.resident_bytes.unwrap_or(0))
            }),
        ] {
            show_history(ui, name, monitor, value);
        }
        ui.heading("Now");
        show_now(ui, latest);
    });
}

fn show_now(ui: &mut egui::Ui, sample: &ResourceSample) {
    let gpu = &sample.gpu;
    egui::Grid::new("gpu_resources_now")
        .striped(true)
        .num_columns(2)
        .show(ui, |ui| {
            let mut row = |name: &str, value: String| {
                ui.label(name);
                ui.label(value);
                ui.end_row();
            };
            let mebibytes = |bytes: u64| format!("{:.1} MiB", bytes as f64 / f64::from(1 << 20));
            row(
                "Textures",
                format!("{} ({})", gpu.textures, mebibytes(gpu.texture_bytes)),
            );
            row(
                "Buffers",
                format!("{} ({})", gpu.buffers, mebibytes(gpu.buffer_bytes)),
            );
            row("Texture views", gpu.texture_views.to_string());
            row("Bind groups", gpu.bind_groups.to_string());
            row(
                "Pipelines",
                format!(
                    "{} render, {} compute",
                    gpu.render_pipelines, gpu.compute_pipelines
                ),
            );
            row("Shader modules", gpu.shader_modules.to_string());
            row("Samplers", gpu.samplers.to_string());
            if let (Some(allocated), Some(reserved)) = (gpu.allocated_bytes, gpu.reserved_bytes) {
                row(
                    "Driver memory",
                    format!(
                        "{} used of {} reserved",
                        mebibytes(allocated),
                        mebibytes(reserved)
                    ),
                );
            }
            row(
                "Cache store",
                format!(
                    "{} entries, {} on the GPU, {} in RAM, {} memos",
                    sample.cache.entries,
                    mebibytes(sample.cache_bytes.vram),
                    mebibytes(sample.cache_bytes.ram),
                    sample.cache.memos
                ),
            );
            row(
                "Free for reuse",
                format!(
                    "{} textures, {} buffers",
                    sample.cache.free_textures, sample.cache.free_buffers
                ),
            );
            for (kind, outputs) in &sample.cache.outputs_by_kind {
                row(
                    &format!("  {kind} outputs"),
                    format!(
                        "{} ({} in RAM)",
                        outputs.count,
                        mebibytes(outputs.ram_bytes)
                    ),
                );
            }
            row(
                "Process",
                sample
                    .resident_bytes
                    .map_or("unknown".to_owned(), mebibytes),
            );
        });
}

/// One value over the kept samples, as a line, with its range.
fn show_history(
    ui: &mut egui::Ui,
    name: &str,
    monitor: &ResourceMonitor,
    value: fn(&ResourceSample) -> f64,
) {
    let values: Vec<f64> = monitor.samples().iter().map(value).collect();
    let (low, high) = values
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), value| {
            (low.min(*value), high.max(*value))
        });
    ui.label(format!(
        "{name}: {:.1} now, {low:.1} to {high:.1}",
        values.last().copied().unwrap_or(0.0)
    ));
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width().max(200.0), 40.0),
        egui::Sense::hover(),
    );
    let painter = ui.painter_at(rect);
    painter.rect_stroke(
        rect,
        0.0,
        ui.visuals().widgets.noninteractive.bg_stroke,
        egui::StrokeKind::Inside,
    );
    if values.len() < 2 {
        return;
    }
    let range = (high - low).max(f64::EPSILON);
    let step = rect.width() / (values.len() - 1) as f32;
    let points: Vec<egui::Pos2> = values
        .iter()
        .enumerate()
        .map(|(index, value)| {
            let height = ((value - low) / range) as f32;
            egui::pos2(
                rect.left() + index as f32 * step,
                rect.bottom() - height * rect.height(),
            )
        })
        .collect();
    painter.add(egui::Shape::line(
        points,
        egui::Stroke::new(1.5, ui.visuals().selection.bg_fill),
    ));
}
