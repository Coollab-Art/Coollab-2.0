use crate::resource_monitor::{HistoryPoint, ResourceMonitor, ResourceSample};
use std::time::Duration;
use utils::in_mebibytes;

/// One value of the history, over time; `None` where it is unknown.
type Series = fn(&HistoryPoint) -> Option<f64>;

/// What the GPU, the cache store and the process hold now, and how it went
/// over the last hour: a leak is a line that keeps rising.
pub fn show_runtime_resources(ui: &mut egui::Ui, monitor: &ResourceMonitor) {
    // Sampled once a second.
    ui.ctx().request_repaint_after(Duration::from_secs(1));
    let Some(latest) = monitor.latest() else {
        ui.label("No sample yet.");
        return;
    };
    egui::ScrollArea::vertical().show(ui, |ui| {
        ui.heading("Over the last hour");
        let series: [(&str, Series); 5] = [
            ("Textures (MiB)", |point| {
                Some(in_mebibytes(point.texture_bytes))
            }),
            ("Buffers (MiB)", |point| {
                Some(in_mebibytes(point.buffer_bytes))
            }),
            ("Cache store on the GPU (MiB)", |point| {
                Some(in_mebibytes(point.cache_vram_bytes))
            }),
            ("Cache store in RAM (MiB)", |point| {
                Some(in_mebibytes(point.cache_ram_bytes))
            }),
            ("Process (MiB)", |point| {
                point.process_resident_bytes.map(in_mebibytes)
            }),
        ];
        for (name, read) in series {
            show_history(ui, name, monitor, read);
        }
        ui.heading("Now");
        show_now(ui, latest);
    });
}

fn show_now(ui: &mut egui::Ui, sample: &ResourceSample) {
    let (gpu, cache) = (&sample.held.gpu, &sample.held.cache);
    let format_mebibytes = |bytes: u64| format!("{:.1} MiB", in_mebibytes(bytes));
    egui::Grid::new("runtime_resources_now")
        .striped(true)
        .num_columns(2)
        .show(ui, |ui| {
            let mut row = |name: &str, value: String| {
                ui.label(name);
                ui.label(value);
                ui.end_row();
            };
            row(
                "Textures",
                format!("{} ({})", gpu.textures, format_mebibytes(gpu.texture_bytes)),
            );
            row(
                "Buffers",
                format!("{} ({})", gpu.buffers, format_mebibytes(gpu.buffer_bytes)),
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
            if let Some(allocator) = sample.gpu_allocator {
                row(
                    "Driver memory",
                    format!(
                        "{} used of {} reserved",
                        format_mebibytes(allocator.allocated_bytes),
                        format_mebibytes(allocator.reserved_bytes)
                    ),
                );
            }
            row(
                "Cache store",
                format!(
                    "{} entries, {} on the GPU, {} in RAM, {} memos",
                    cache.entries,
                    format_mebibytes(cache.bytes.vram),
                    format_mebibytes(cache.bytes.ram),
                    cache.memos
                ),
            );
            row(
                "Free for reuse",
                format!(
                    "{} textures, {} buffers",
                    cache.free_textures, cache.free_buffers
                ),
            );
            for (kind, outputs) in &cache.outputs_by_kind {
                row(
                    &format!("  {kind} outputs"),
                    format!(
                        "{} ({} in RAM)",
                        outputs.count,
                        format_mebibytes(outputs.ram_bytes)
                    ),
                );
            }
            row(
                "Process",
                sample
                    .process_resident_bytes
                    .map_or("unknown".to_owned(), format_mebibytes),
            );
        });
}

/// One series over the kept history, as a line, with its range; the points
/// where it is unknown left out. A pixel column draws the highest of its
/// points, so an hour costs what the window is wide.
fn show_history(ui: &mut egui::Ui, name: &str, monitor: &ResourceMonitor, read: Series) {
    let values: Vec<f64> = monitor.history().iter().filter_map(read).collect();
    let Some(&latest) = values.last() else {
        ui.label(format!("{name}: unknown"));
        return;
    };
    let (low, high) = values
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), value| {
            (low.min(*value), high.max(*value))
        });
    ui.label(format!("{name}: {latest:.1} now, {low:.1} to {high:.1}"));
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
    let columns = (rect.width() as usize).max(2);
    let per_column = values.len().div_ceil(columns).max(1);
    let peaks: Vec<f64> = values
        .chunks(per_column)
        .map(|chunk| chunk.iter().copied().fold(f64::NEG_INFINITY, f64::max))
        .collect();
    if peaks.len() < 2 {
        return;
    }
    let range = (high - low).max(f64::EPSILON);
    let step = rect.width() / (peaks.len() - 1) as f32;
    let points: Vec<egui::Pos2> = peaks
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
