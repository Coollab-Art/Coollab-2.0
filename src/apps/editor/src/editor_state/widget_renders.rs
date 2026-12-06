//! The renders the Inspector's widgets draw over: beside the preview's executable, one small
//! executable per widget shown - the function of a number of the UiNode holding the table it
//! edits, placed alone, a Keyframes' plot or a Color Gradient's ramp. Each compiles, as a task like
//! the preview's, when the structure of its UiNode's scene changes, never on a key edit, which
//! only changes the table's version; it is stepped and rendered with the preview, over the view
//! its widget asks for, a role value - so panning recompiles nothing - and dropped once its widget
//! is no longer shown.

use super::EditorState;
use super::graph::{
    CompiledFor, PreviewCompile, PreviewedPart, TablesFilledAt, bind_texture, fill_authored_tables,
    first_image, role_values, write_authored_values,
};
use crate::document::{NodeId, SceneId, TableAt};
use crate::preview::PreviewTexture;
use crate::preview_png::PNG_ENCODING;
use coollab_formats::ui_graph::UiNodeIndex;
use super::PlotView;
use runtime::{Live, LiveEvaluation, Simulation};
use std::collections::BTreeMap;
use tasks::{TaskEnd, TaskHandle};
use utils::{Error, ImageSize, OptionExt, Result};

/// What a widget shown this frame asks to draw over: its render's size, and the view of the
/// function it shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WidgetRequest {
    pub size: ImageSize,
    pub view: PlotView,
}

/// What a widget draws over.
pub enum WidgetImage<'a> {
    Shown(egui::TextureId),
    /// Nothing rendered yet: its first compile is under way.
    Waiting,
    Failed(&'a Error),
}

impl WidgetImage<'_> {
    /// Paints it over `rect`; why there is none, if it failed.
    pub fn paint(self, painter: &egui::Painter, rect: egui::Rect) -> Option<Error> {
        match self {
            WidgetImage::Shown(texture) => {
                let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
                painter.image(texture, rect, uv, egui::Color32::WHITE);
                None
            }
            WidgetImage::Waiting => None,
            WidgetImage::Failed(error) => Some(error.clone()),
        }
    }
}

/// The Inspector's widget renders, by the table each widget edits. The widgets ask for theirs
/// while the UI is drawn; the next frame renders those asked for, and drops the others.
#[derive(Default)]
pub struct WidgetRenders {
    requested: BTreeMap<TableAt, WidgetRequest>,
    renders: BTreeMap<TableAt, WidgetRender>,
}

#[derive(Default)]
struct WidgetRender {
    /// The compile key of the UiNode's scene (`Document::compiled_scene_key`) it was last compiled
    /// for: set as the compile starts, so a failing one is not retried every frame.
    compiled_from: Option<u64>,
    compiling: Option<TaskHandle<(Simulation, Vec<Error>)>>,
    simulation: Option<Simulation>,
    /// The document revision whose values and tables `simulation` holds, as the preview's.
    values_of: Option<u64>,
    tables_of: Option<u64>,
    tables_filled_at: TablesFilledAt,
    texture: Option<PreviewTexture>,
    failure: Option<Error>,
}

impl WidgetRenders {
    /// Asks for the render of the UiNode holding the table `at`, as `request` says, for the next
    /// frame; returns what the last one gave.
    pub fn show(&mut self, at: &TableAt, request: WidgetRequest) -> WidgetImage<'_> {
        self.requested.insert(at.clone(), request);
        match self.renders.get(at) {
            Some(WidgetRender {
                failure: Some(error),
                ..
            }) => WidgetImage::Failed(error),
            Some(WidgetRender {
                texture: Some(texture),
                ..
            }) => WidgetImage::Shown(texture.texture_id),
            _ => WidgetImage::Waiting,
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(super) fn is_compiling(&self) -> bool {
        (self.renders.values()).any(|render| render.compiling.is_some())
    }

    /// How many show a render.
    #[cfg(any(test, feature = "test-support"))]
    pub(super) fn shown_count(&self) -> usize {
        (self.renders.values())
            .filter(|render| render.texture.is_some() && render.failure.is_none())
            .count()
    }
}

impl EditorState {
    /// Renders each widget render asked for while the last frame's UI was drawn, compiling it
    /// first when its scene changed, and drops the others, freeing their textures.
    pub(super) fn update_widget_renders(&mut self) {
        let requested = std::mem::take(&mut self.widget_renders.requested);
        let hidden: Vec<TableAt> = (self.widget_renders.renders.keys())
            .filter(|at| !requested.contains_key(*at))
            .cloned()
            .collect();
        for at in hidden {
            if let Some(WidgetRender {
                texture: Some(texture),
                ..
            }) = self.widget_renders.renders.remove(&at)
            {
                self.egui_renderer.free_texture(&texture.texture_id);
            }
        }
        for (at, request) in requested {
            let TableAt::NodeInput { node, .. } = &at else {
                continue; // A scene's table: no widget renders one.
            };
            let Some(scene) = self.document.scene_of(*node) else {
                continue; // Gone: its widget is no longer shown.
            };
            let compiled_from = self.document.compiled_scene_key(scene).ok();
            let wants_compile = compiled_from.is_some()
                && (self.widget_renders.renders.get(&at))
                    .is_none_or(|render| render.compiled_from != compiled_from);
            if wants_compile {
                let started = self.start_widget_compile(&at, scene, *node);
                let render = self.widget_renders.renders.entry(at.clone()).or_default();
                render.compiled_from = compiled_from;
                match started {
                    Ok(handle) => render.compiling = Some(handle),
                    Err(error) => render.failure = Some(error),
                }
            }
            let Some(render) = self.widget_renders.renders.get_mut(&at) else {
                continue;
            };
            render.apply_finished_compile();
            let Some(simulation) = &mut render.simulation else {
                continue; // Nothing compiled yet.
            };
            let revision = self.document.revision();
            if render.values_of != Some(revision) {
                // The preview says which no longer fit their pins.
                write_authored_values(&self.document, simulation);
                render.values_of = Some(revision);
            }
            if render.tables_of != Some(revision) {
                let failures =
                    fill_authored_tables(&self.document, simulation, &mut render.tables_filled_at);
                render.tables_of = Some(revision);
                if let Some(failure) = failures.into_iter().next() {
                    render.failure = Some(failure);
                    continue;
                }
            }
            let runtime = &mut self.gpu_lane.runtime;
            let roles = role_values(
                request.size,
                PNG_ENCODING,
                runtime::wall_clock_date(),
                self.gpu_lane.clock.last,
                request.view,
            );
            let rendered = runtime
                .step::<Live>(simulation, &roles, None)
                .and_then(|_| runtime.render::<Live>(simulation, &roles, None))
                .map(|rendered| rendered.map(first_image));
            let bound = match rendered {
                Ok(LiveEvaluation::Done(Some(image)) | LiveEvaluation::Loading(Some(image))) => {
                    bind_texture(
                        &mut self.egui_renderer,
                        &self.device,
                        runtime,
                        image,
                        &mut render.texture,
                    )
                }
                Ok(LiveEvaluation::Done(None) | LiveEvaluation::Loading(None)) => Ok(()),
                Err(error) => Err(error),
            };
            render.failure = bound.err();
        }
    }

    /// Compiles the UiNode `node` of `scene` placed alone, unwired: what it shows is the function
    /// of the number its role input takes, which a wire into that input would otherwise give.
    fn start_widget_compile(
        &self,
        at: &TableAt,
        scene: SceneId,
        node: NodeId,
    ) -> Result<TaskHandle<(Simulation, Vec<Error>)>> {
        let mut ui_graph = self.document.to_ui_graph(scene)?;
        // TODO(Editor) an input of the UiNode a wire feeds is read at its pin's value here, not as
        // the wire gives it: the render of a Keyframes whose extrapolation is wired shows its own.
        ui_graph.connections.clear();
        ui_graph.nodes.retain(|ui_node| ui_node.id == node);
        (ui_graph.nodes.first())
            .with_internal_context(|| format!("node {node} is not in the graph of its scene"))?;
        self.tasks.spawn(PreviewCompile {
            compiled_for: CompiledFor::Widget(at.clone()),
            ui_graph,
            previewed: PreviewedPart::UiNode(UiNodeIndex(0)),
            compilable_scenes: self.document.compilable_scenes().clone(),
            runtime: self.gpu_lane.runtime.handle(),
        })
    }
}

impl WidgetRender {
    /// Installs its compile once finished, its values and tables written in at the next render.
    fn apply_finished_compile(&mut self) {
        let Some(handle) = self.compiling.take_if(|compiling| compiling.is_finished()) else {
            return;
        };
        match handle.try_take_end() {
            Some(TaskEnd::Done((simulation, _warnings))) => {
                // The preview says the scene's warnings.
                *self = WidgetRender {
                    compiled_from: self.compiled_from,
                    simulation: Some(simulation),
                    texture: self.texture.take(),
                    ..WidgetRender::default()
                };
            }
            Some(TaskEnd::Failed(error)) => self.failure = Some(error),
            Some(TaskEnd::Cancelled) | None => {}
        }
    }
}
