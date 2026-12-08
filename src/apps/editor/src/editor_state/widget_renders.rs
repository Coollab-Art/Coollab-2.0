//! The renders the Inspector's widgets draw over: beside the preview's executable, one small
//! executable per widget shown - the function of a number of the UiNode holding the table it
//! edits, placed alone, a Keyframes' plot or a Color Gradient's ramp. Each compiles, as a task like
//! the preview's, when what that UiNode placed alone compiles to changes, never on a key edit,
//! which only changes the table's version; it is stepped and rendered with the preview, over the
//! view its widget asks for, a role value - so panning recompiles nothing - and dropped once its
//! widget is no longer shown. Not a CPU copy of the evaluator: `323-Keyframes.md`.

use super::driven_simulation::{DrivenSimulation, bind_texture, role_values};
use super::graph::{CompiledFor, GraphCompile, ShownPart};
use super::{EditorState, PlotView};
use crate::document::{Document, NodeId, SceneId, TableAt};
use crate::preview::BoundTexture;
use crate::preview_png::PNG_STORAGE;
use compiler::{BakeDecisions, CompileDebugOptions};
use coollab_formats::ui_graph::UiNodeIndex;
use runtime::{DeviceLost, LiveEvaluation, Simulation};
use std::collections::BTreeMap;
use std::hash::{DefaultHasher, Hash, Hasher};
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
    /// The compile key of its UiNode placed alone (`widget_compile_key`) it was last compiled for:
    /// set as the compile starts, so a failing one is not retried every frame.
    compiled_from: Option<u64>,
    compiling: Option<TaskHandle<(Simulation, Vec<Error>, BakeDecisions)>>,
    driven: DrivenSimulation,
    texture: Option<BoundTexture>,
    /// Each failure apart, so that one going away does not hide another: the compile's, filling in
    /// the tables', and the last render's.
    compile_failure: Option<Error>,
    fill_failure: Option<Error>,
    render_failure: Option<Error>,
}

impl WidgetRenders {
    /// Asks for the render of the UiNode holding the table `at`, as `request` says, for the next
    /// frame; returns what the last one gave.
    pub fn show(&mut self, at: &TableAt, request: WidgetRequest) -> WidgetImage<'_> {
        self.requested.insert(at.clone(), request);
        let Some(render) = self.renders.get(at) else {
            return WidgetImage::Waiting;
        };
        match (render.failure(), &render.texture) {
            (Some(error), _) => WidgetImage::Failed(error),
            (None, Some(texture)) => WidgetImage::Shown(texture.texture_id),
            (None, None) => WidgetImage::Waiting,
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
            .filter(|render| render.texture.is_some() && render.failure().is_none())
            .count()
    }
}

impl EditorState {
    /// Renders each widget render asked for while the last frame's UI was drawn, compiling it
    /// first when what it shows changed, and drops the others.
    pub(super) fn update_widget_renders(&mut self) {
        let requested = std::mem::take(&mut self.widget_renders.requested);
        self.drop_hidden_widget_renders(&requested);
        for (at, request) in requested {
            let TableAt::NodeInput { node, .. } = &at else {
                continue; // A scene's table: no widget renders one.
            };
            let Some(scene) = self.document.scene_of(*node) else {
                continue; // Gone: its widget is no longer shown.
            };
            self.refresh_widget_render(&at, scene, *node, request);
        }
    }

    /// Drops the widget renders not `requested`, freeing their textures.
    fn drop_hidden_widget_renders(&mut self, requested: &BTreeMap<TableAt, WidgetRequest>) {
        let renders = &mut self.widget_renders.renders;
        let hidden: Vec<TableAt> = (renders.keys())
            .filter(|at| !requested.contains_key(*at))
            .cloned()
            .collect();
        for at in hidden {
            if let Some(WidgetRender {
                texture: Some(texture),
                ..
            }) = renders.remove(&at)
            {
                self.egui_renderer.free_texture(&texture.texture_id);
            }
        }
    }

    /// Compiles the render of the UiNode `node` of `scene` when what it shows changed, installs a
    /// compile once finished, and renders it as `request` asks.
    fn refresh_widget_render(
        &mut self,
        at: &TableAt,
        scene: SceneId,
        node: NodeId,
        request: WidgetRequest,
    ) {
        let debug_options = CompileDebugOptions::current();
        match widget_compile_key(&self.document, scene, node, debug_options) {
            Ok(key) => {
                let compiled_from =
                    (self.widget_renders.renders.get(at)).and_then(|render| render.compiled_from);
                if compiled_from != Some(key) {
                    let started = self.start_widget_compile(at, scene, node, debug_options);
                    let render = self.widget_renders.renders.entry(at.clone()).or_default();
                    render.compiled_from = Some(key);
                    match started {
                        Ok(handle) => {
                            render.compiling = Some(handle);
                            render.compile_failure = None;
                        }
                        Err(error) => render.compile_failure = Some(error),
                    }
                }
            }
            // Compiled again once the key can be worked out.
            Err(error) => {
                let render = self.widget_renders.renders.entry(at.clone()).or_default();
                render.compiled_from = None;
                render.compile_failure = Some(error);
            }
        }
        let Some(render) = self.widget_renders.renders.get_mut(at) else {
            return;
        };
        render.apply_finished_compile();
        // The preview says which values no longer fit their pins.
        if let Some(projected) = render.driven.project(&self.document) {
            render.fill_failure = projected.table_failures.into_iter().next();
        }
        let runtime = &mut self.gpu_lane.runtime;
        let roles = role_values(
            request.size,
            PNG_STORAGE,
            runtime::wall_clock_date(),
            self.gpu_lane.clock.last,
            request.view,
        );
        let Some(rendered) = render.driven.render_image(runtime, &roles, None) else {
            return; // Nothing compiled yet.
        };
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
            // The device was recreated, the simulation dropped: it compiles again, for the new
            // one, at the next frame.
            Err(error) if error.find::<DeviceLost>().is_some() => {
                render.compiled_from = None;
                if let Some(texture) = render.texture.take() {
                    self.egui_renderer.free_texture(&texture.texture_id);
                }
                Err(error)
            }
            Err(error) => Err(error),
        };
        render.render_failure = bound.err();
    }

    /// Compiles the UiNode `node` of `scene` placed alone, unwired: what it shows is the function
    /// of the number its role input takes, which a wire into that input would otherwise give.
    fn start_widget_compile(
        &self,
        at: &TableAt,
        scene: SceneId,
        node: NodeId,
        debug_options: CompileDebugOptions,
    ) -> Result<TaskHandle<(Simulation, Vec<Error>, BakeDecisions)>> {
        // TODO(Editor) an input of the UiNode a wire feeds is read at its pin's value here, not as
        // the wire gives it: the render of a Keyframes whose extrapolation is wired shows its own.
        let ui_graph = self.document.ui_graph_of_node_alone(scene, node)?;
        self.tasks.spawn(GraphCompile {
            compiled_for: CompiledFor::Widget(at.clone()),
            ui_graph,
            shown: ShownPart::UiNode(UiNodeIndex(0)),
            compilable_scenes: self.document.compilable_scenes().clone(),
            runtime: self.gpu_lane.runtime.handle(),
            debug_options,
        })
    }
}

/// What the UiNode `node` of `scene` placed alone compiles from: its kind, its trade of quality
/// for speed and its scene's resolution scale, and the scenes it places, as they compile
/// (`Document::compiled_scene_key`), and the debug options its compile reads. An edit elsewhere in its scene, or that only its interface
/// reads, recompiles nothing.
fn widget_compile_key(
    document: &Document,
    scene: SceneId,
    node: NodeId,
    debug_options: CompileDebugOptions,
) -> Result<u64> {
    let placed = (document.node(node))
        .with_internal_context(|| format!("node {node} is not in the document"))?;
    let kind = placed.payload.kind();
    let quality = placed.payload.quality();
    let scene_scale = (document.scene(scene).and_then(|scene| scene.graph_source()))
        .with_internal_context(|| format!("scene {scene} is no graph"))?
        .resolution_scale();
    let mut hasher = DefaultHasher::new();
    (scene, kind.compile_hash(), quality.bake, debug_options).hash(&mut hasher);
    (quality.resolution_scale.to_bits(), scene_scale.to_bits()).hash(&mut hasher);
    if let Some(placed_scene) = kind.scene() {
        document.compiled_scene_key(placed_scene)?.hash(&mut hasher);
    }
    Ok(hasher.finish())
}

impl WidgetRender {
    /// Why it shows nothing, if it failed: its compile, else filling in its tables, else its last
    /// render.
    fn failure(&self) -> Option<&Error> {
        (self.compile_failure.as_ref())
            .or(self.fill_failure.as_ref())
            .or(self.render_failure.as_ref())
    }

    /// Installs its compile once finished, its values and tables written in at the next render.
    fn apply_finished_compile(&mut self) {
        let Some(handle) = self.compiling.take_if(|compiling| compiling.is_finished()) else {
            return;
        };
        match handle.try_take_end() {
            // The preview says the scene's warnings.
            Some(TaskEnd::Done((simulation, _warnings, _bake_decisions))) => {
                // A failure to take the last one's state only starts it over.
                if let Err(error) = self.driven.install(simulation) {
                    tracing::debug!("a widget render started over: {error}");
                }
                self.fill_failure = None;
                self.render_failure = None;
            }
            Some(TaskEnd::Failed(error)) => self.compile_failure = Some(error),
            Some(TaskEnd::Cancelled) | None => {}
        }
    }
}
