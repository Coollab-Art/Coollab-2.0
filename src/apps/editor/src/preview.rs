//! The last frame the graph produced, and the widget that draws it.

use crate::command::commands::history::EndEntry;
use crate::command::commands::preview::{
    Pause, Play, ResetTime, ResumeAfterGpuCrash, Seek, SeekBy, SetSpeed,
};
use crate::command::{CoalesceKey, CommandQueue, commands};
use crate::command_button::{command_button, command_icon_button};
use crate::controller_widgets::{CellName, MappingContext, learn_mode_cell, show_mappings};
use crate::document::output_ui_nodes;
use crate::document::{
    Document, EntryInProject, NodeId, PreviewEvent, PreviewValue, ProjectedNode, ValueAddress,
};
use crate::errors::{Errors, StatusKey, highlight_nodes, show_error_body, show_location_link};
use crate::node_graph::NodeGraphState;
use crate::number_widget::{NumberWidget, Shown, gesture_ended, time_field};
use coollab_formats::ui_graph::makes_no_particles;
use coollab_formats::{AuthoredSceneKind, TableUse};
use egui_noodle::Graph;
use egui_phosphor::regular as icons;
use runtime::{ImageData, PlaybackSpeed};
use slots::{Domain, EditingSpec, Scale, ValueType};
use utils::{Error, FloatBits, ImageSize, MillisecondsShown, Result};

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

/// The last frame a graph produced - the preview's, a widget render's - and its binding into egui.
pub struct BoundTexture {
    /// The frame, stored as the PNG export stores it (`PNG_STORAGE`): what a
    /// screenshot reads back.
    pub image: ImageData,
    /// `image` premultiplied, as egui blends it: straight-blended over the
    /// checkerboard, as a PNG viewer shows it. Held so the runtime's
    /// texture pool cannot recycle the texture egui is about to sample: it
    /// only reuses one nothing else still references.
    pub shown: ImageData,
    pub texture_id: egui::TextureId,
}

/// `size`, in points, in physical pixels.
pub fn physical_size(ui: &egui::Ui, size: egui::Vec2) -> ImageSize {
    let pixels = size * ui.ctx().pixels_per_point();
    ImageSize::new_clamped(pixels.x.round() as u32, pixels.y.round() as u32)
}

/// `rect` on whole physical pixels, and its size in them: its corner rounded and its size the one
/// [`physical_size`] gives, so an image of that size drawn over it puts one texel on each pixel.
/// Rounding both corners instead could make it a pixel wider than that size.
pub fn on_pixel_grid(ui: &egui::Ui, rect: egui::Rect) -> (egui::Rect, ImageSize) {
    let pixels_per_point = ui.ctx().pixels_per_point();
    let size = physical_size(ui, rect.size());
    let on_pixels = egui::Rect::from_min_size(
        ((rect.min.to_vec2() * pixels_per_point).round() / pixels_per_point).to_pos2(),
        egui::vec2(size.width() as f32, size.height() as f32) / pixels_per_point,
    );
    (on_pixels, size)
}

/// Draws the rendered graph - or, paused by a GPU crash, a button resuming it - and records the size to render the *next* frame at
/// (the graph is rendered before egui lays this out, so a resize takes one frame
/// to follow).
pub fn show_preview(
    ui: &mut egui::Ui,
    preview_texture: Option<&BoundTexture>,
    preview_size: &mut Option<ImageSize>,
    errors: &Errors,
    commands: &mut CommandQueue,
    frames_per_second: f32,
    busy: Option<Busy>,
) {
    // On whole physical pixels, one texel each: a rect off the pixel grid, at a fractional scale
    // or a panel edge between pixels, filters each pixel with its neighbour, blurring the image.
    let (on_pixels, size) = on_pixel_grid(
        ui,
        egui::Rect::from_min_size(ui.max_rect().min, ui.available_size()),
    );
    *preview_size = Some(size);

    if let Some(crash) = errors.status(&StatusKey::GpuCrash) {
        show_paused_by_a_gpu_crash_hint(ui, &crash.error, commands);
    } else if let Some(preview_texture) = preview_texture {
        paint_checkerboard(ui, ui.max_rect());
        ui.painter().image(
            preview_texture.texture_id,
            on_pixels,
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            egui::Color32::WHITE,
        );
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
        // On a dark backdrop, to stand out over whatever the image is.
        let backdrop = egui::Rect::from_center_size(ui.max_rect().center(), egui::vec2(56.0, 56.0));
        ui.painter()
            .rect_filled(backdrop, 12.0, egui::Color32::from_black_alpha(150));
        ui.put(
            backdrop,
            egui::Spinner::new()
                .size(28.0)
                .color(egui::Color32::from_white_alpha(220)),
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
        StatusKey::AudioFile,
    ]
    .iter()
    .filter_map(|key| errors.status(key))
    .collect();
    if shown.is_empty() {
        return;
    }
    egui::Frame::popup(ui.style()).show(ui, |ui| {
        for report in shown {
            show_error_body(ui, &report.error);
            show_location_link(ui, report, commands);
        }
    });
}

/// In place of the image of a preview paused by a GPU crash, centred: what happened, and a button
/// resuming it. How to make the scene lighter, `crash`'s fix, shows on hover.
fn show_paused_by_a_gpu_crash_hint(ui: &mut egui::Ui, crash: &Error, commands: &mut CommandQueue) {
    let rect = egui::Rect::from_center_size(
        ui.max_rect().center(),
        egui::vec2(ui.max_rect().width(), 64.0),
    );
    // A child that takes no room in `ui`: the errors are laid out after.
    let mut hint = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::top_down(egui::Align::Center)),
    );
    hint.label(
        egui::RichText::new(
            "The GPU crashed while rendering this scene. Make it lighter, then resume.",
        )
        .weak(),
    )
    .on_hover_ui(|ui| {
        show_error_body(ui, crash);
    });
    let resume = egui::Button::new(egui::RichText::new("Resume the preview").heading());
    command_button::<ResumeAfterGpuCrash>(&mut hint, commands, resume);
}

/// Two greys in squares over `rect`, below the preview image, so a transparent image reads as
/// transparent. The squares keep their size in screen pixels, whatever the image's.
pub(crate) fn paint_checkerboard(ui: &egui::Ui, rect: egui::Rect) {
    const SQUARE_IN_PIXELS: f32 = 8.0;
    let texture = checkerboard_texture(ui.ctx());
    // The texture holds two squares a side, repeated.
    let repeats = rect.size() * ui.ctx().pixels_per_point() / (2.0 * SQUARE_IN_PIXELS);
    let mut mesh = egui::Mesh::with_texture(texture.id());
    mesh.add_rect_with_uv(
        rect,
        egui::Rect::from_min_size(egui::Pos2::ZERO, repeats),
        egui::Color32::WHITE,
    );
    ui.painter().add(egui::Shape::mesh(mesh));
}

/// Two squares of each grey, crossed, sampled nearest and repeated: loaded once, then kept in
/// egui's memory.
fn checkerboard_texture(ctx: &egui::Context) -> egui::TextureHandle {
    let id = egui::Id::unique("preview_checkerboard");
    if let Some(texture) = ctx.data(|data| data.get_temp::<egui::TextureHandle>(id)) {
        return texture;
    }
    let (light, dark) = (egui::Color32::from_gray(120), egui::Color32::from_gray(85));
    let texture = ctx.load_texture(
        "preview checkerboard",
        egui::ColorImage::new([2, 2], vec![light, dark, dark, light]),
        egui::TextureOptions::NEAREST_REPEAT,
    );
    ctx.data_mut(|data| data.insert_temp(id, texture.clone()));
    texture
}

/// The playback bar's height, in points, below the preview image.
pub const PLAYBACK_BAR_HEIGHT: f32 = 28.0;

/// What the playback bar is named for a screen reader.
const PLAYBACK_BAR_LABEL: &str = "Playback";

/// Under the preview: reset, play or pause, the project's speed, and the time, each a command.
/// `context.sources.preview` is read from the preview's clock before the frame's commands move
/// it. A controller can be mapped onto the reset, the play state and the speed, as onto a value of
/// the Inspector; in Learn mode they select what the next control moved maps onto.
pub fn show_playback_bar(ui: &mut egui::Ui, context: MappingContext, commands: &mut CommandQueue) {
    // A named group, so a screen reader names it.
    ui.ctx().accesskit_node_builder(ui.unique_id(), |node| {
        node.set_role(egui::accesskit::Role::Group);
        node.set_label(PLAYBACK_BAR_LABEL);
    });
    let reset = ValueAddress::PreviewEvent(PreviewEvent::ResetTime);
    let playing = ValueAddress::Preview(PreviewValue::Playing);
    let speed = ValueAddress::Preview(PreviewValue::Speed);
    let mappings = [&reset, &playing, &speed].map(|target| context.mappings_of(target));
    let [onto_reset, onto_playing, onto_speed] = &mappings;
    let shown = context.sources.preview;
    type IconButton = fn(&mut egui::Ui, &mut CommandQueue, &str, &str) -> egui::Response;
    let (play_icon, play_action, play_or_pause): (_, _, IconButton) = if shown.playback.playing {
        (icons::PAUSE, "Pause", command_icon_button::<Pause>)
    } else {
        (icons::PLAY, "Play", command_icon_button::<Play>)
    };
    if context.controllers.learn_mode {
        let cells = [
            (
                &reset,
                onto_reset,
                icons::ARROW_COUNTER_CLOCKWISE,
                "Reset time",
            ),
            (&playing, onto_playing, play_icon, "Play / pause"),
            (&speed, onto_speed, "Speed", "Speed"),
        ];
        for (target, mappings, shown, accessible) in cells {
            let name = CellName { shown, accessible };
            let mapped = !mappings.is_empty();
            learn_mode_cell(ui, context, target, Some(name), mapped, commands);
        }
    } else {
        let response = command_icon_button::<ResetTime>(
            ui,
            commands,
            icons::ARROW_COUNTER_CLOCKWISE,
            "Reset time to 0",
        );
        show_mappings(ui, context, &reset, onto_reset, response, commands);
        let response = play_or_pause(ui, commands, play_icon, play_action);
        show_mappings(ui, context, &playing, onto_playing, response, commands);
        let response = speed_field(ui, context.sources.document.playback_speed(), commands);
        show_mappings(ui, context, &speed, onto_speed, response, commands);
    }

    let mut time_in_nanoseconds = shown.time_in_nanoseconds;
    let width = ui.available_width();
    let response = time_field(ui, &mut time_in_nanoseconds, |widget| {
        widget
            .shown(Shown::AsDuration(MillisecondsShown::Always))
            .monospace()
            .width(width)
    });
    if response.changed() {
        let by = if response.dragged() {
            SeekBy::Stepping
        } else {
            SeekBy::Jump
        };
        commands.push(Seek {
            time_in_nanoseconds,
            by,
        });
    }
}

/// How the preview's speed is edited, which a controller learned onto it copies: from a tenth to
/// ten times real time, real time in the middle.
pub fn playback_speed_spec() -> EditingSpec {
    EditingSpec {
        scale: Scale::Logarithmic {
            drag_log_speed: Some(FloatBits(0.1)),
        },
        precision: Some(2),
        ..EditingSpec::of_soft_range(0.1, 10.0)
    }
}

/// Strictly positive: pausing is how time stops.
pub const PLAYBACK_SPEED_DOMAIN: Domain = Domain::POSITIVE;

/// The project's speed, edited as [`playback_speed_spec`] says, dragged as one undo entry.
fn speed_field(
    ui: &mut egui::Ui,
    speed: PlaybackSpeed,
    commands: &mut CommandQueue,
) -> egui::Response {
    let spec = playback_speed_spec();
    let mut speed = speed.get();
    // Tinted off x1, so a preview playing slower or faster is no surprise: off what its decimals
    // show as 1, a drag rarely landing on 1 exactly.
    let shown_as = |speed: f64| Shown::AsIs.format(speed, spec.precision);
    let off_x1 = shown_as(speed) != shown_as(1.0);
    let domain = Some(&PLAYBACK_SPEED_DOMAIN);
    let response = ui
        .add(
            NumberWidget::new(&mut speed)
                .speed(spec.drag_speed(domain, ValueType::Number))
                .range(spec.display_range(domain, ValueType::Number))
                .domain(Some(PLAYBACK_SPEED_DOMAIN))
                .step(spec.step)
                .precision(spec.precision)
                .suffix("x")
                .warned(off_x1)
                .width(64.0),
        )
        .on_hover_text("Speed");
    if response.changed() {
        commands.push(SetSpeed { speed });
    }
    if gesture_ended(&response) {
        commands.push(EndEntry {
            key: CoalesceKey::PlaybackSpeed,
        });
    }
    response
}

/// What the preview shows of the scene, over it: a hint over an empty
/// preview, and along its bottom edge what it shows.
pub fn show_preview_overlay(
    ui: &mut egui::Ui,
    document: &Document,
    node_graph: &NodeGraphState,
    commands: &mut CommandQueue,
) {
    let Some(graph) = node_graph.shown_graph(document) else {
        return;
    };
    show_empty_preview_hint(ui, document, node_graph, commands);
    // A child that takes no room in `ui`: the errors are laid out after.
    let rect = ui.max_rect();
    let bar = egui::Rect::from_min_max(
        rect.left_bottom() + egui::vec2(8.0, -30.0),
        rect.right_bottom() + egui::vec2(-8.0, -6.0),
    );
    let mut bar = ui.new_child(egui::UiBuilder::new().max_rect(bar));
    bar.horizontal(|ui| show_preview_bar(ui, document, node_graph, graph, commands));
}

/// A hint over an empty preview, for a node graph with no Output node, or
/// nothing wired into it, and a particle scene that makes no particles yet:
/// the preview shows nothing of its own choosing. An unwired Output node gets
/// a link to it instead.
fn show_empty_preview_hint(
    ui: &mut egui::Ui,
    document: &Document,
    node_graph: &NodeGraphState,
    commands: &mut CommandQueue,
) {
    let shown_id = node_graph.shown_scene(document);
    // A Switcher shows what its layers show, transparent while they show nothing.
    if shown_id.is_some_and(|scene| document.switcher(scene).is_some()) {
        return;
    }
    let shown = shown_id.and_then(|scene| document.scene(scene));
    let hint = match shown.and_then(EntryInProject::authored_kind) {
        Some(AuthoredSceneKind::Particles) => {
            let graph = shown.and_then(EntryInProject::graph_source);
            let nodes = graph.into_iter().flat_map(|graph| graph.nodes());
            let roles = nodes.map(|(_, node)| node.payload.derived().particle_role());
            if !makes_no_particles(roles) {
                return;
            }
            format!(
                "Add a rule, '{}', '{}' or another particle scene to the scene to see its particles here.",
                TableUse::Population.name(),
                TableUse::Spawner.name()
            )
        }
        // Returned above: a Switcher shows what its layers show.
        Some(AuthoredSceneKind::Switcher) => return,
        Some(AuthoredSceneKind::Graph) | None => match node_graph.rendered_ui_node(document) {
            None => {
                "Add an Output node to the scene, and wire what it makes into it, to see it here."
                    .to_owned()
            }
            Some(previewed) if document.is_unwired_output(previewed) => {
                show_unwired_output_hint(ui, previewed, commands);
                return;
            }
            Some(_) => return,
        },
    };
    // A child that takes no room in `ui`: the errors are laid out after.
    let layout = egui::Layout::centered_and_justified(egui::Direction::TopDown);
    ui.new_child(
        egui::UiBuilder::new()
            .max_rect(ui.max_rect())
            .layout(layout),
    )
    .label(egui::RichText::new(hint).weak());
}

/// Over the preview's centre: nothing reaches the Output node `output`, and a
/// button selecting it and bringing it into view.
fn show_unwired_output_hint(ui: &mut egui::Ui, output: NodeId, commands: &mut CommandQueue) {
    let rect = egui::Rect::from_center_size(
        ui.max_rect().center(),
        egui::vec2(ui.max_rect().width(), 48.0),
    );
    // A child that takes no room in `ui`: the errors are laid out after.
    let mut hint = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::top_down(egui::Align::Center)),
    );
    hint.label(egui::RichText::new("Nothing is plugged into the Output node").weak());
    let go = hint.button("Show me where");
    if go.contains_pointer() {
        highlight_nodes(hint.ctx(), &[output]);
    }
    if go.clicked() {
        commands.push(commands::canvas::Select {
            nodes: [output].into_iter().collect(),
            wires: Default::default(),
        });
        commands.push(commands::canvas::Focus {
            target: commands::canvas::FocusTarget::Nodes(vec![output]),
        });
    }
}

/// Which output the preview shows, of a scene of several.
fn show_preview_bar(
    ui: &mut egui::Ui,
    document: &Document,
    node_graph: &NodeGraphState,
    graph: &Graph<ProjectedNode, NodeId>,
    commands: &mut CommandQueue,
) {
    let outputs = output_ui_nodes(graph);
    if outputs.len() <= 1 {
        return;
    }
    let picked = node_graph.previewed_output(document);
    let shown = picked.as_ref().map_or("", |output| output.label.as_str());
    ui.label("Output");
    egui::ComboBox::from_id_salt("preview_output")
        .selected_text(shown)
        .show_ui(ui, |ui| {
            for output in &outputs {
                let is_picked = picked.as_ref().is_some_and(|picked| picked.id == output.id);
                if ui.selectable_label(is_picked, &output.label).clicked() {
                    commands.push(commands::preview::ShowOutput {
                        output: output.id.clone(),
                    });
                }
            }
        });
}
