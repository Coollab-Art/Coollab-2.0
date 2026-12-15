//! The renders the Inspector's widgets draw over: beside the preview's executable, one small
//! executable per widget shown - the UiNode holding the table it edits, placed alone, wired into
//! the built-in Plot or Color Plot as a user would to see it: a Keyframes' curve, a Color
//! Ramp's colours; or the Spectrum an Audio Levels UiNode's bands are drawn over, smoothed as that
//! UiNode smooths. Each compiles, as a task like
//! the preview's, when what that UiNode placed alone compiles to changes, never on a key edit,
//! which only changes the table's version; it is stepped and rendered with the preview, hearing
//! the audio of its step, over the view its widget asks for, a role value - so panning recompiles
//! nothing - and dropped once its widget is no longer shown. Not a CPU copy of the evaluator:
//! `323-Keyframes.md`.

use super::driven_simulation::{DrivenSimulation, bind_texture, role_values};
use super::graph::{CompiledFor, CompiledSimulation, GraphCompile, ShownPart};
use super::{EditorState, PlotView};
use crate::document::{Document, AuthoredId, SceneId, TableAt, new_scene_id};
use crate::preview::BoundTexture;
use crate::preview_png::PNG_STORAGE;
use compiler::CompileDebugOptions;
use compiler::gpu_helpers::DRAWN_FUNCTION_INPUT;
use coollab_formats::ui_graph::{UiConnection, UiGraph, UiNode, UiNodeIndex};
use coollab_formats::{
    BuiltInScene, DrawnBy, PlacedScene, SPECTRUM_OUTPUT, UiNodeKind, spectrum_built_in,
};
use runtime::{DeviceLost, LiveEvaluation, Simulation};
use scene_format::Scene;
use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, HashMap};
use std::hash::{DefaultHasher, Hash, Hasher};
use tasks::{TaskEnd, TaskHandle};
use utils::{Error, ImageSize, OptionExt, Result};

/// What a widget render shows.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum WidgetSubject {
    /// The table a UiNode holds for one of its inputs, drawn by the UiNode placed alone: a
    /// Keyframes' curve, a Color Ramp's colours.
    Table(TableAt),
    /// The spectrum the Audio Levels UiNode hears, smoothed by its floor, attack and release:
    /// Spectrum's level of each frequency, which its bands are drawn over.
    Spectrum(AuthoredId),
}

impl WidgetSubject {
    /// The UiNode it shows something of; `None` for a scene's table, which no widget renders.
    fn node(&self) -> Option<AuthoredId> {
        match self {
            WidgetSubject::Table(TableAt::NodeInput { node, .. })
            | WidgetSubject::Spectrum(node) => Some(*node),
            WidgetSubject::Table(TableAt::Scene(_)) => None,
        }
    }
}

/// What a widget shown this frame asks to draw over: its render's size, the view of the
/// function it shows, and what draws that function.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WidgetRequest {
    pub size: ImageSize,
    pub view: PlotView,
    pub drawn_by: DrawnBy,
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

/// The Inspector's widget renders, by what each shows. The widgets ask for theirs while the UI is
/// drawn; the next frame renders those asked for, and drops the others.
#[derive(Default)]
pub struct WidgetRenders {
    requested: BTreeMap<WidgetSubject, WidgetRequest>,
    renders: BTreeMap<WidgetSubject, WidgetRender>,
    /// The built-in scenes they place, by their ids, each made the first time a widget asks for
    /// it, under a scene id of its own: the document holds one only where the user placed it.
    built_in_scenes: HashMap<&'static str, Scene>,
}

#[derive(Default)]
struct WidgetRender {
    /// The compile key (`widget_compile_key`) it was last compiled for: set as the compile starts,
    /// so a failing one is not retried every frame.
    compiled_from: Option<u64>,
    /// What its compile key was last worked out from: the key is worked out again only once one
    /// of them changes, not every frame.
    keyed_at: Option<KeyedAt>,
    compiling: Option<TaskHandle<CompiledSimulation>>,
    driven: DrivenSimulation,
    texture: Option<BoundTexture>,
    /// Each failure apart, so that one going away does not hide another: the compile's, filling in
    /// the tables', and the last render's.
    compile_failure: Option<Error>,
    fill_failure: Option<Error>,
    render_failure: Option<Error>,
}

/// All a widget render's compile key depends on.
#[derive(Clone, Copy, PartialEq)]
struct KeyedAt {
    revision: u64,
    drawn_by: DrawnBy,
    debug_options: CompileDebugOptions,
}

impl WidgetRenders {
    /// Asks for the render of `of`, as `request` says, for the next frame; returns what the last
    /// one gave.
    pub fn show(&mut self, of: WidgetSubject, request: WidgetRequest) -> WidgetImage<'_> {
        self.requested.insert(of.clone(), request);
        let Some(render) = self.renders.get(&of) else {
            return WidgetImage::Waiting;
        };
        match (render.failure(), &render.texture) {
            (Some(error), _) => WidgetImage::Failed(error),
            (None, Some(texture)) => WidgetImage::Shown(texture.texture_id),
            (None, None) => WidgetImage::Waiting,
        }
    }

    /// The simulations of those compiled.
    pub(super) fn simulations(&self) -> impl Iterator<Item = &Simulation> {
        (self.renders.values()).filter_map(|render| render.driven.simulation())
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(super) fn is_compiling(&self) -> bool {
        (self.renders.values()).any(|render| render.compiling.is_some())
    }

    /// Why each that failed shows nothing.
    #[cfg(any(test, feature = "test-support"))]
    pub(super) fn failures(&self) -> Vec<Error> {
        (self.renders.values())
            .filter_map(|render| render.failure().cloned())
            .collect()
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
        for (of, request) in requested {
            let Some(node) = of.node() else {
                continue; // A scene's table: no widget renders one.
            };
            let Some(scene) = self.document.scene_of(node) else {
                continue; // Gone: its widget is no longer shown.
            };
            self.refresh_widget_render(&of, (scene, node), request);
        }
    }

    /// Drops the widget renders not `requested`, freeing their textures.
    fn drop_hidden_widget_renders(&mut self, requested: &BTreeMap<WidgetSubject, WidgetRequest>) {
        let renders = &mut self.widget_renders.renders;
        let hidden: Vec<WidgetSubject> = (renders.keys())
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

    /// Compiles the render of `of`, of the UiNode `node` of `scene`, when what it shows changed,
    /// installs a compile once finished, and renders it as `request` asks.
    fn refresh_widget_render(
        &mut self,
        of: &WidgetSubject,
        (scene, node): (SceneId, AuthoredId),
        request: WidgetRequest,
    ) {
        let keyed_at = KeyedAt {
            revision: self.document.revision(),
            drawn_by: request.drawn_by,
            debug_options: CompileDebugOptions::current(),
        };
        let is_keyed = (self.widget_renders.renders.get(of))
            .is_some_and(|render| render.keyed_at == Some(keyed_at));
        if !is_keyed {
            self.compile_widget_render_if_changed(of, (scene, node), keyed_at);
        }
        let clock = self.gpu_lane.clock.current();
        let audio = self.stepped_audio_argument(clock);
        let Some(render) = self.widget_renders.renders.get_mut(of) else {
            return;
        };
        render.apply_finished_compile();
        // The preview says which values no longer fit their inputs.
        if let Some(projected) = render.driven.project(&self.document) {
            render.fill_failure = projected.table_failures.into_iter().next();
        }
        let runtime = &mut self.gpu_lane.runtime;
        let date = runtime::wall_clock_date();
        let roles = |clock| {
            role_values(
                request.size,
                PNG_STORAGE,
                date.clone(),
                clock,
                request.view,
                audio.clone(),
            )
        };
        let Some(rendered) = render
            .driven
            .advance_and_render_image(runtime, clock, roles, None)
        else {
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
            //
            // TODO(Editor) Only the preview pauses after a GPU crash, at its next pull whoever saw
            // the loss first: a widget render too heavy for the GPU renders again and crashes it
            // again (`368-Preview Paused by a GPU Crash.md`).
            Err(error) if error.find::<DeviceLost>().is_some() => {
                (render.compiled_from, render.keyed_at) = (None, None);
                if let Some(texture) = render.texture.take() {
                    self.egui_renderer.free_texture(&texture.texture_id);
                }
                Err(error)
            }
            Err(error) => Err(error),
        };
        render.render_failure = bound.err();
    }

    /// Works out the compile key of the render of `of`, of the UiNode `node` of `scene`, as
    /// `keyed_at` says, and compiles it when the key changed.
    fn compile_widget_render_if_changed(
        &mut self,
        of: &WidgetSubject,
        shown: (SceneId, AuthoredId),
        keyed_at: KeyedAt,
    ) {
        let debug_options = keyed_at.debug_options;
        let keyed = self.widget_compile_key(of, shown, keyed_at.drawn_by, debug_options);
        let render = match keyed {
            Ok((key, ui_graph)) => {
                let compiled_from =
                    (self.widget_renders.renders.get(of)).and_then(|render| render.compiled_from);
                let started = (compiled_from != Some(key))
                    .then(|| self.start_widget_compile(of, ui_graph, debug_options));
                let render = self.widget_renders.renders.entry(of.clone()).or_default();
                match started {
                    Some(Ok(handle)) => {
                        render.compiling = Some(handle);
                        render.compile_failure = None;
                    }
                    Some(Err(error)) => render.compile_failure = Some(error),
                    None => {}
                }
                render.compiled_from = Some(key);
                render
            }
            // Compiled again once the key can be worked out, after the document changes.
            Err(error) => {
                let render = self.widget_renders.renders.entry(of.clone()).or_default();
                render.compiled_from = None;
                render.compile_failure = Some(error);
                render
            }
        };
        render.keyed_at = Some(keyed_at);
    }

    /// The compile key of the render of `of`, of the UiNode `node` of `scene`, drawn as `drawn_by`
    /// says, and the graph it compiles.
    fn widget_compile_key(
        &mut self,
        of: &WidgetSubject,
        shown: (SceneId, AuthoredId),
        drawn_by: DrawnBy,
        debug_options: CompileDebugOptions,
    ) -> Result<(u64, UiGraph)> {
        let drawing = self.widget_renders.built_in_scene(drawn_by.built_in())?;
        match of {
            WidgetSubject::Table(_) => {
                table_compile_key(&self.document, shown, &drawing, debug_options)
            }
            WidgetSubject::Spectrum(_) => {
                let spectrum = self.widget_renders.built_in_scene(spectrum_built_in())?;
                spectrum_compile_key(&self.document, shown, (&spectrum, &drawing), debug_options)
            }
        }
    }

    /// Compiles `ui_graph`, made by [`Self::widget_compile_key`], showing what draws it.
    fn start_widget_compile(
        &self,
        of: &WidgetSubject,
        ui_graph: UiGraph,
        debug_options: CompileDebugOptions,
    ) -> Result<TaskHandle<CompiledSimulation>> {
        let mut compilable_scenes = self.document.compilable_scenes().clone();
        for built_in in self.widget_renders.built_in_scenes.values() {
            compilable_scenes.insert_keeping_compiles(built_in.clone());
        }
        // TODO(Editor) an input of the UiNode a wire feeds is read at its slot value here, not as
        // the wire gives it: the render of a Keyframes whose extrapolation is wired shows its own.
        self.tasks.spawn(GraphCompile {
            compiled_for: CompiledFor::Widget(of.clone()),
            ui_graph,
            shown: ShownPart::UiNode(DRAWING),
            compilable_scenes,
            runtime: self.gpu_lane.runtime.handle(),
            debug_options,
        })
    }
}

/// Where the UiNode drawing a widget's function is, in the graphs [`table_compile_key`] and
/// [`spectrum_compile_key`] make.
const DRAWING: UiNodeIndex = UiNodeIndex(1);

/// The UiNode `node` of `scene` placed alone, its one output wired into a UiNode placing
/// `drawing`, and what its compile depends on: the graph's compile hash, the scenes the UiNode
/// places, as they compile (`Document::compiled_scene_key`), and the debug options its compile
/// reads. An edit elsewhere in its scene, or that only its interface reads, recompiles nothing.
fn table_compile_key(
    document: &Document,
    (scene, node): (SceneId, AuthoredId),
    drawing: &Scene,
    debug_options: CompileDebugOptions,
) -> Result<(u64, UiGraph)> {
    let mut ui_graph = document.ui_graph_of_node_alone(scene, node)?;
    let mut hasher = DefaultHasher::new();
    for placed_scene in (ui_graph.nodes.iter()).filter_map(|ui_node| ui_node.kind.scene()) {
        document.compiled_scene_key(placed_scene)?.hash(&mut hasher);
    }
    let output = (document.node(node))
        .and_then(|placed| placed.payload.scene_outputs().next())
        .with_internal_context(|| format!("node {node}, drawn by a widget, has no output"))?;
    add_drawing(&mut ui_graph, node, output.contract.id.as_str(), drawing)?;
    (ui_graph.compile_hash(), debug_options).hash(&mut hasher);
    Ok((hasher.finish(), ui_graph))
}

/// The Audio Levels UiNode `node` of `scene` placed alone as `spectrum` instead, its level of a
/// frequency wired into a UiNode placing `drawing`, and what its compile depends on: the graph's
/// compile hash and the debug options its compile reads. Under `node`'s id, so the floor, the
/// attack and the release `node` sets are its own, written in as they change; nothing of its
/// bands is compiled, so editing them recompiles nothing.
fn spectrum_compile_key(
    document: &Document,
    (scene, node): (SceneId, AuthoredId),
    (spectrum, drawing): (&Scene, &Scene),
    debug_options: CompileDebugOptions,
) -> Result<(u64, UiGraph)> {
    let mut ui_graph = document.ui_graph_of_node_alone(scene, node)?;
    let alone = (ui_graph.nodes.first_mut())
        .with_internal_context(|| format!("node {node} placed alone is no UiNode"))?;
    *alone = UiNode::new(
        node,
        spectrum.name(),
        UiNodeKind::Scene(PlacedScene::new(spectrum.id())),
    );
    add_drawing(&mut ui_graph, node, SPECTRUM_OUTPUT, drawing)?;
    let mut hasher = DefaultHasher::new();
    (ui_graph.compile_hash(), debug_options).hash(&mut hasher);
    Ok((hasher.finish(), ui_graph))
}

/// Adds to `ui_graph`, holding the UiNode `node` alone, a UiNode placing `drawing`, the output
/// `output` of `node` wired into what it draws.
fn add_drawing(ui_graph: &mut UiGraph, node: AuthoredId, output: &str, drawing: &Scene) -> Result<()> {
    ui_graph.nodes.push(UiNode::new(
        node.derived(drawing.name()),
        drawing.name(),
        UiNodeKind::Scene(PlacedScene::new(drawing.id())),
    ));
    ui_graph.connections.push(UiConnection::new(
        UiNodeIndex(0),
        output,
        DRAWING,
        DRAWN_FUNCTION_INPUT,
    )?);
    Ok(())
}

impl WidgetRenders {
    /// The scene of `built_in`, made the first time it is asked for.
    fn built_in_scene(&mut self, built_in: &'static BuiltInScene) -> Result<Scene> {
        Ok(match self.built_in_scenes.entry(built_in.id) {
            Entry::Occupied(entry) => entry.get().clone(),
            Entry::Vacant(entry) => entry.insert(built_in.scene(new_scene_id()?)).clone(),
        })
    }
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
            Some(TaskEnd::Done(CompiledSimulation { simulation, .. })) => {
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
