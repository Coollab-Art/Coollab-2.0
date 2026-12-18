//! Keeping the preview in step with the document: recompiling when what the
//! compiled executable depends on changes, and rendering one frame of it.
//!
//! The compile runs as a task on the Cpu lane, so an edit never stalls the UI
//! thread: the frame that sees the change starts it, and the frame that sees
//! it done installs the simulation. In between the last good frame stays up,
//! with a spinner once the wait is long enough to notice.

use super::EditorState;
use super::GpuLane;
use super::driven_simulation::bind_texture;
use super::widget_renders::WidgetSubject;
use crate::command::PreviewSource;
use crate::debug_options::{self, CACHE_TINY_BUDGET, FAULT_COMPILE, FAULT_GPU_DEVICE};
use crate::document::{NodeId, SceneId, TranslatedParticleScene};
use crate::errors::{Location, StatusKey};
use crate::preview::BoundTexture;
use crate::preview_png::GraphPng;
use crate::switchers_shown::SwitchersShown;
use compiler::{BakeDecisions, CompileDebugOptions};
use coollab_formats::ui_graph::{
    ParticleSceneParts, build_particle_preview_graph, makes_no_particles,
};
use coollab_formats::ui_graph::{
    UiGraph, UiNodeIndex, build_preview_graph, build_scene_preview_graph,
};
use coollab_formats::{AuthoredSceneKind, ParticleRules, ParticleSceneSettings, ParticleScenes};
use runtime::debug_options::FAULT_CALL;
use runtime::{AuthoredId, DeviceLost, OutOfGpuMemory};
use runtime::{
    LiveClock, LiveEvaluation, Runtime, RuntimeHandle, SetOutcome, Simulation, ValueKey,
    ValueStore, WriteOrigin,
};
use scene_format::Scenes;
use slots::prelude::{EventValue, Value};
use std::collections::BTreeMap;
use std::time::Duration;
use tasks::{
    Family, InPerform, KeyPolicy, Lane, OnQuit, Task, TaskContext, TaskEnd, TaskHandle, TaskKey,
    UserCancel, Visibility, WhenUnwanted,
};
use utils::{Error, ErrorKind, OptionExt, Result, internal_error, user_error};
use web_time::Instant;

/// The UiNode of `node_ids` an error or a warning points at, by the
/// `AuthoredId` the build or the compile attached, if it points at one. The
/// outermost first: a scene's own UiNodes, attached inside it, are not the
/// graph's.
pub(super) fn node_of(error: &Error, node_ids: &[NodeId]) -> Option<NodeId> {
    let attached = error.find_all::<AuthoredId>();
    attached
        .into_iter()
        .rev()
        .map(|node| NodeId::from_authored(*node))
        .find(|node| node_ids.contains(node))
}

/// What a [`GraphCompile`] gives: its graph instantiated, with the warnings of compiling it and
/// which functions it reads baked.
pub(super) struct CompiledSimulation {
    pub(super) simulation: Simulation,
    pub(super) warnings: Vec<Error>,
    pub(super) bake_decisions: BakeDecisions,
}

/// The preview's compile in flight.
pub(super) struct Compiling {
    handle: TaskHandle<CompiledSimulation>,
    /// The UiNodes of the graph it builds: where a failure points.
    node_ids: Vec<NodeId>,
}

impl Compiling {
    /// For the spinner, which waits a moment before showing.
    pub fn age(&self) -> Duration {
        self.handle.age()
    }
}

/// Builds a graph - the preview's, a widget render's - compiles it and instantiates it, so the
/// scenes' compiles and the shader compiles happen off the UI thread
/// (`217-Instantiation Off the UI Thread.md`). A scene compiles the first time
/// a graph placing it is compiled, in a child task of its own, in parallel
/// with the other scenes the graph reaches, and is shared by every compile
/// after while the document keeps it. One at a time: a newer edit supersedes a
/// compile still running, since its result would be stale on arrival. Its
/// output also holds the warnings of the scenes it placed, each pointing at
/// its UiNode.
pub(super) struct GraphCompile {
    pub(super) compiled_for: CompiledFor,
    pub(super) shown: ShownPart,
    /// A clone of the document's: each scene's compile is shared with it.
    pub(super) compilable_scenes: Scenes,
    pub(super) runtime: RuntimeHandle,
    /// What its compile reads of the debug options, as its compile key took them.
    pub(super) debug_options: CompileDebugOptions,
}

/// What a compile is for: each supersedes a compile still running for the same, and no other.
pub(super) enum CompiledFor {
    Preview,
    /// The render an Inspector widget draws over (`widget_renders`).
    Widget(WidgetSubject),
}

/// What a compile shows.
pub(super) enum ShownPart {
    /// The UiNode at `index` of `ui_graph`, shown as what it gives.
    UiNode {
        ui_graph: UiGraph,
        index: UiNodeIndex,
    },
    /// The particle scene `ui_graph`, whole: its renderers' images, added.
    ParticleScene {
        ui_graph: UiGraph,
        settings: ParticleSceneSettings,
        rules: ParticleRules,
        packs: ParticleScenes,
    },
    /// A scene, whole, as a fresh placement of it shows it: a Switcher, which has no Output UiNode
    /// to preview (`coollab_formats::ui_graph::build_scene_preview_graph`).
    Scene(SceneId),
}

impl std::fmt::Debug for GraphCompile {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Not the graph itself: the monitor wants a line, not every shader.
        let mut debug = formatter.debug_struct("GraphCompile");
        match &self.shown {
            ShownPart::UiNode { ui_graph, .. } | ShownPart::ParticleScene { ui_graph, .. } => {
                debug.field("nodes", &ui_graph.nodes.len())
            }
            ShownPart::Scene(scene) => debug.field("scene", scene),
        };
        debug.finish()
    }
}

impl Task for GraphCompile {
    type Output = CompiledSimulation;

    fn name(&self) -> String {
        match &self.compiled_for {
            CompiledFor::Preview => "Compile the preview".to_owned(),
            CompiledFor::Widget(_) => "Compile an Inspector widget's render".to_owned(),
        }
    }

    /// The preview shows a stale frame until it lands.
    fn family(&self) -> Family {
        Family::Awaited
    }

    fn lane(&self) -> Lane {
        Lane::Cpu
    }

    fn deadline(&self) -> Option<Duration> {
        None
    }

    /// Dropping the handle is how the app drops a compile it no longer wants.
    fn when_unwanted(&self) -> WhenUnwanted {
        WhenUnwanted::Cancel
    }

    fn visibility(&self) -> Visibility {
        Visibility::Invisible
    }

    fn in_perform(&self) -> InPerform {
        InPerform::Continue
    }

    fn on_app_quit(&self) -> OnQuit {
        OnQuit::Cancel
    }

    fn user_cancel(&self) -> UserCancel {
        UserCancel::Allowed
    }

    fn key(&self) -> Option<(TaskKey, KeyPolicy)> {
        let key = match &self.compiled_for {
            CompiledFor::Preview => "preview_compile".to_owned(),
            CompiledFor::Widget(at) => format!("widget_compile {at:?}"),
        };
        Some((TaskKey(key), KeyPolicy::Supersede))
    }

    /// Its scenes compile in tasks of their own, which the compile awaits;
    /// the rest of the body runs on the Cpu lane, with a checkpoint between
    /// its three stages.
    async fn run(self, task: TaskContext) -> Result<CompiledSimulation> {
        // Timed by its scopes, and the compile and the instantiation by theirs
        // (`guidelines/profiling.md`); the whole task by its kind's statistics.
        let (graph, mut warnings) = {
            let _scope = tracing::info_span!("build_preview_graph").entered();
            match &self.shown {
                ShownPart::UiNode { ui_graph, index } => {
                    build_preview_graph(ui_graph, *index, &self.compilable_scenes)?
                }
                ShownPart::ParticleScene {
                    ui_graph,
                    settings,
                    rules,
                    packs,
                } => build_particle_preview_graph(ParticleSceneParts {
                    ui_graph,
                    scenes: &self.compilable_scenes,
                    rules,
                    packs,
                    settings: *settings,
                })?,
                ShownPart::Scene(scene) => {
                    build_scene_preview_graph(*scene, &self.compilable_scenes)?
                }
            }
        };
        task.checkpoint()?;
        let compiled = compiler::compile_root(Box::new(graph), self.debug_options, &task).await?;
        warnings.extend(compiled.warnings);
        task.checkpoint()?;
        let simulation = self.runtime.instantiate(compiled.executable)?;
        Ok(CompiledSimulation {
            simulation,
            warnings,
            bake_decisions: compiled.bake_decisions,
        })
    }
}

impl EditorState {
    /// Start compiling what the user authored, superseding a compile still
    /// running. The preview keeps the simulation it has until the new one
    /// lands, so it goes on showing the last good frame meanwhile.
    /// `debug_options` are those its compile key took.
    pub(super) fn start_compile(
        &mut self,
        previewed: Previewed,
        debug_options: CompileDebugOptions,
    ) {
        let particle_scene = self.shown_particle_scene();
        self.show_particle_hints(particle_scene);
        if let Some(scene) = particle_scene {
            return self.start_particle_scene_compile(scene, debug_options);
        }
        if let Some(scene) = self.shown_switcher_scene() {
            return self.start_switcher_scene_compile(scene, debug_options);
        }
        let Some(previewed) =
            (previewed.ui_node).filter(|previewed| !self.document.is_unwired_output(*previewed))
        else {
            // A scene with no Output UiNode, or nothing wired into it yet.
            return self.show_empty_preview();
        };
        let translated = self
            .document
            .scene_of(previewed)
            .with_internal_context(|| format!("previewing node {previewed}, which is in no scene"))
            .and_then(|scene| self.document.to_ui_graph(scene));
        let ui_graph = match translated {
            Ok(built) => built,
            Err(error) => return self.fail_to_start_compile(error, None),
        };
        let node_ids: Vec<NodeId> = ui_graph.nodes.iter().map(|node| node.id()).collect();
        let Some(index) = node_ids.iter().position(|id| *id == previewed) else {
            let error = internal_error!("node {previewed} is not in the graph of its scene");
            return self.fail_to_start_compile(error, None);
        };
        if FAULT_COMPILE.is_on() {
            let error = user_error!("a pretend compile error, from the Debug menu")
                .fix("turn off Fault: Compile error in the Debug menu");
            return self.fail_to_start_compile(error, Some(Location::Nodes(vec![previewed])));
        }
        let started = self.tasks.spawn(GraphCompile {
            compiled_for: CompiledFor::Preview,
            shown: ShownPart::UiNode {
                ui_graph,
                index: UiNodeIndex(index),
            },
            compilable_scenes: self.document.compilable_scenes().clone(),
            runtime: self.gpu_lane.runtime.handle(),
            debug_options,
        });
        match started {
            Ok(handle) => self.compiling = Some(Compiling { handle, node_ids }),
            Err(error) => self.fail_to_start_compile(error, None),
        }
    }

    /// The preview empty, with a hint: a compile in flight is dropped, and
    /// nothing is wrong with a scene being built, which compiles nothing.
    fn show_empty_preview(&mut self) {
        self.compiling = None;
        self.gpu_lane.preview.drop_simulation();
        self.drop_preview_texture();
        self.errors.clear_status(&StatusKey::Compile);
        self.show_scene_warnings(Vec::new(), &[]);
    }

    /// The particle scene the canvas shows, which the preview shows whole.
    fn shown_particle_scene(&self) -> Option<SceneId> {
        let scene = self.node_graph.shown_scene(&self.document)?;
        (self.document.scene(scene))
            .is_some_and(|shown| shown.authored_kind() == Some(AuthoredSceneKind::Particles))
            .then_some(scene)
    }

    /// The Switcher scene the scene view shows, which the preview shows whole.
    pub(super) fn shown_switcher_scene(&self) -> Option<SceneId> {
        let scene = self.node_graph.shown_scene(&self.document)?;
        self.document.switcher(scene).map(|_| scene)
    }

    /// Start compiling the Switcher scene `scene`, shown whole.
    fn start_switcher_scene_compile(&mut self, scene: SceneId, debug_options: CompileDebugOptions) {
        let started = self.tasks.spawn(GraphCompile {
            compiled_for: CompiledFor::Preview,
            shown: ShownPart::Scene(scene),
            compilable_scenes: self.document.compilable_scenes().clone(),
            runtime: self.gpu_lane.runtime.handle(),
            debug_options,
        });
        match started {
            Ok(handle) => {
                self.compiling = Some(Compiling {
                    handle,
                    node_ids: Vec::new(),
                });
            }
            Err(error) => self.fail_to_start_compile(error, None),
        }
    }

    /// Start compiling the particle scene `scene`, shown whole; nothing for
    /// one that makes no particles yet.
    fn start_particle_scene_compile(&mut self, scene: SceneId, debug_options: CompileDebugOptions) {
        let translated = match self.document.translated_particle_scene(scene) {
            Ok(Some(translated)) => translated,
            Ok(None) => {
                let error = internal_error!("previewing scene {scene}, which is no particle scene");
                return self.fail_to_start_compile(error, None);
            }
            Err(error) => return self.fail_to_start_compile(error, None),
        };
        let TranslatedParticleScene {
            ui_graph,
            rules,
            settings,
        } = translated;
        let roles = (ui_graph.nodes.iter())
            .filter_map(|node| self.document.node(node.id()))
            .map(|node| node.payload.derived().particle_role());
        if makes_no_particles(roles) {
            return self.show_empty_preview();
        }
        let node_ids: Vec<NodeId> = ui_graph.nodes.iter().map(|node| node.id()).collect();
        let packs = (self.document.entries())
            .particle_scenes_among(ui_graph.nodes.iter().flat_map(|node| node.kind().scene()));
        let started = self.tasks.spawn(GraphCompile {
            compiled_for: CompiledFor::Preview,
            shown: ShownPart::ParticleScene {
                ui_graph,
                settings,
                rules,
                packs,
            },
            compilable_scenes: self.document.compilable_scenes().clone(),
            runtime: self.gpu_lane.runtime.handle(),
            debug_options,
        });
        match started {
            Ok(handle) => self.compiling = Some(Compiling { handle, node_ids }),
            Err(error) => self.fail_to_start_compile(error, None),
        }
    }

    /// The hints about the particle scene shown whole, as statuses: what its
    /// rules leave to defaults that may hide a mistake. None for anything
    /// else shown.
    fn show_particle_hints(&mut self, scene: Option<SceneId>) {
        let hints = scene.map_or_else(Vec::new, |scene| self.document.particle_hints(scene));
        let statuses =
            (hints.into_iter()).map(|hint| (StatusKey::ParticleHint(hint), hint.error(), None));
        self.errors
            .replace_statuses(|key| matches!(key, StatusKey::ParticleHint(_)), statuses);
    }

    /// Why each UiNode or nested placement whose interface was read again has no pins, as a
    /// status on it: one whose interface is pending or ready again, or that is gone, loses its own.
    pub(super) fn show_interface_failures(&mut self) {
        for id in self.document.take_interfaces_read() {
            let failure =
                (self.document.derived(id)).and_then(|derived| derived.interface_state().failure());
            match failure {
                Some(error) => self.errors.set_status(
                    StatusKey::Interface(id),
                    error.clone(),
                    Some(Location::Nodes(vec![id])),
                ),
                None => self.errors.clear_status(&StatusKey::Interface(id)),
            }
        }
    }

    /// Why the defaults of each UiNode or layer cannot be placed, as a status on it, once a
    /// convergence of the document ran ([`crate::document::Document::take_default_failures`]).
    pub(super) fn show_default_failures(&mut self) {
        let Some(failures) = self.document.take_default_failures() else {
            return;
        };
        let statuses: Vec<_> = (failures.into_iter())
            .map(|(id, error)| {
                let key = StatusKey::DefaultFunctions(id);
                // TODO(Switcher) a layer's failure points nowhere: a `Location` of a layer, whose
                // "Show me where" selects it in its Switcher's grid, which `canvas.select` cannot
                // do yet (it takes UiNodes, and a layer is none).
                (
                    key,
                    error,
                    id.node().map(|node| Location::Nodes(vec![node])),
                )
            })
            .collect();
        (self.errors).replace_statuses(
            |key| matches!(key, StatusKey::DefaultFunctions(_)),
            statuses,
        );
    }

    /// [`Self::show_interface_failures`] for every UiNode and nested placement of the document,
    /// the statuses of another's gone: for a document opened in place of another.
    pub(super) fn show_every_interface_failure(&mut self) {
        self.document.take_interfaces_read();
        let nested = (self.document.nodes())
            .flat_map(|(_, node)| node.payload.node.nested_placements())
            .map(|placement| (NodeId::placing(placement.id), &placement.values.derived));
        let canvas = (self.document.nodes()).map(|(id, node)| (id, node.payload.derived()));
        let failures: Vec<_> = (canvas.chain(nested))
            .filter_map(|(id, derived)| {
                let error = derived.interface_state().failure()?.clone();
                Some((
                    StatusKey::Interface(id),
                    error,
                    Some(Location::Nodes(vec![id])),
                ))
            })
            .collect();
        self.errors
            .replace_statuses(|key| matches!(key, StatusKey::Interface(_)), failures);
    }

    fn fail_to_start_compile(&mut self, error: Error, location: Option<Location>) {
        // A compile of an earlier edit, still in flight, would land after
        // this and clear the error of the graph as it is now.
        self.compiling = None;
        self.errors.set_status(StatusKey::Compile, error, location);
    }

    /// Installs a finished compile as the preview, and records how it went
    /// as the `Compile` status: a compile that lands clears it, one that
    /// fails points at its UiNode when the error knows one - a graph that cannot
    /// be built, a scene that does not compile. Nothing happens while none has
    /// finished.
    pub(super) fn apply_finished_compile(&mut self) {
        let Some(Compiling { handle, node_ids }) = self
            .compiling
            .take_if(|compiling| compiling.handle.is_finished())
        else {
            return;
        };
        let Some(end) = handle.try_take_end() else {
            // Finished says the output is there (`try_take_end`).
            self.errors.set_status(
                StatusKey::Compile,
                internal_error!("a finished compile has no outcome"),
                None,
            );
            return;
        };
        match end {
            TaskEnd::Done(CompiledSimulation {
                simulation,
                warnings,
                bake_decisions,
            }) => {
                self.show_scene_warnings(warnings, &node_ids);
                self.preview_bake_decisions = bake_decisions;
                self.install_simulation(simulation);
                self.simulated_node_ids = node_ids;
                self.preview_compiled_at = Some(Instant::now());
                self.errors.clear_status(&StatusKey::Compile);
            }
            // Cancelled from the monitor: the preview stays as it is until
            // the next edit. A superseded compile never gets here, since its
            // handle was replaced unread.
            TaskEnd::Cancelled => {}
            // TODO(Compiler) a build error, a scene's compile error and an
            // error `runtime.instantiate` raises in a placed scene carry the
            // UiNode's `AuthoredId` - the last by its call's `call_site`, on the
            // error's route - but an error lowering the root graph itself
            // points at no UiNode.
            TaskEnd::Failed(error) => {
                let node = node_of(&error, &node_ids);
                // Said once: a UiNode whose own pins fail says why in its `Interface` status, which
                // a compile placing it only repeats.
                let said_on_node = (node
                    .and_then(|node| self.errors.status(&StatusKey::Interface(node))))
                .is_some_and(|status| error.grew_from(&status.error));
                if said_on_node {
                    self.errors.clear_status(&StatusKey::Compile);
                } else {
                    self.errors.set_status(
                        StatusKey::Compile,
                        error,
                        node.map(|node| Location::Nodes(vec![node])),
                    );
                }
            }
        }
    }

    /// Each UiNode's scene warnings, of the build and of the compile, as its
    /// status, replacing those of the last compile.
    fn show_scene_warnings(&mut self, warnings: Vec<Error>, node_ids: &[NodeId]) {
        let mut by_node: BTreeMap<NodeId, Vec<Error>> = BTreeMap::new();
        for warning in warnings {
            match node_of(&warning, node_ids) {
                Some(node) => by_node.entry(node).or_default().push(warning),
                None => self.errors.report(warning, None),
            }
        }
        let statuses = by_node.into_iter().filter_map(|(node, warnings)| {
            let warning = Error::merged("the node's scene loaded with warnings", warnings)?;
            Some((
                StatusKey::SceneWarning(node),
                warning,
                Some(Location::Nodes(vec![node])),
            ))
        });
        self.errors
            .replace_statuses(|key| matches!(key, StatusKey::SceneWarning(_)), statuses);
    }

    /// Installs the preview's new simulation (`DrivenSimulation::install`), reporting a state it
    /// could not take.
    fn install_simulation(&mut self, simulation: Simulation) {
        if let Err(error) = self.gpu_lane.preview.install(simulation) {
            self.errors.report(
                error.context("keeping the preview's state across the recompile"),
                None,
            );
        }
    }

    /// Forgets the preview's simulation, the key it was compiled from and a
    /// compile still in flight, so the next frame compiles afresh and nothing
    /// of the old one lands.
    pub(super) fn drop_simulation(&mut self) {
        self.gpu_lane.preview.drop_simulation();
        self.last_compiled = None;
        self.compiling = None;
        self.drop_preview_texture();
    }

    /// Frees the texture the preview handed egui, which egui never frees on
    /// its own.
    fn drop_preview_texture(&mut self) {
        if let Some(preview_texture) = self.preview_texture.take() {
            self.egui_renderer.free_texture(&preview_texture.texture_id);
        }
    }

    /// Writes into the preview's simulation what the document says of what it reads
    /// (`DrivenSimulation::project`): for each value its graph reads, the value the user set on an
    /// input left unwired, or its default, and each Value's value; and each authored table it
    /// reads. Asked every frame, it does something only when the document's revision moved or a
    /// simulation landed; the store drops a write that changes nothing. A compile in flight is no
    /// matter: an executable reads the columns it was compiled for by id, newer cells included
    /// (`OpReadTable`).
    ///
    /// A value that no longer fits its input - its shader changed the input's type
    /// since - is reported on what holds it, and the input keeps its default.
    pub(super) fn project_authored_document(&mut self) {
        let Some(projected) = self.gpu_lane.preview.project(&self.document) else {
            return;
        };
        self.errors.replace_statuses(
            |key| matches!(key, StatusKey::SlotValue(_)),
            projected.misfits.into_iter().map(|(holder, error)| {
                (
                    StatusKey::SlotValue(holder),
                    error,
                    holder.node().map(|node| Location::Nodes(vec![node])),
                )
            }),
        );
        for error in projected.table_failures {
            self.errors.report(error, None);
        }
    }

    /// Render one frame of the graph and bind it into egui, the document's
    /// values projected into the simulation first
    /// ([`Self::project_authored_document`]).
    pub(super) fn render_preview(&mut self) -> Result<()> {
        let Some(render_size) = self.preview_size else {
            return Ok(()); // The Preview tab hasn't been laid out yet.
        };
        // Paused by a GPU crash: no render, and no error here, `StatusKey::GpuCrash` shows it. A
        // capture under way is told no frame comes.
        if self.preview_gpu_crash.is_some() {
            self.preview_captures.no_frame();
            return Ok(());
        }
        // A few textures' worth.
        const TINY_BUDGET_IN_BYTES: u64 = 16 << 20;
        self.gpu_lane
            .runtime
            .set_memory_budget_override(CACHE_TINY_BUDGET.is_on().then_some(TINY_BUDGET_IN_BYTES));
        if self.gpu_lane.preview.simulation().is_none() {
            self.preview_captures.no_frame();
            return Ok(()); // Nothing compiled yet.
        }
        let clock = self.gpu_lane.clock.current();
        // Once per frame: the render must find what the step made. In the
        // export's encoding, so that the preview shows what an export saves.
        // TODO(Editor) the preview's plot view panned and zoomed by the user.
        // TODO(Time) A pause freezes the audio but no other live input: the date read here, and
        // a future webcam, would freeze too if sampled at the step (`Time.md`).
        let preview_roles = self.preview_roles(render_size, clock);
        let GpuLane {
            runtime, preview, ..
        } = &mut self.gpu_lane;
        // A frame every frame: what is loading shows what stands in for it.
        // TODO(Profiling) Capture the next export too, a Gpu-lane task of its own
        // (`236-GPU Captures.md`).
        let frame_capture = self.preview_captures.before_frame(runtime);
        // TODO(Profiling) Off in Perform mode, once it exists: nothing may hitch there.
        let profiler = self.preview_profile.profiler_mut();
        let roles = |clock| preview_roles.on(clock);
        let Some(rendered) =
            preview.advance_and_render_image(runtime, clock, roles, Some(profiler))
        else {
            return Ok(());
        };
        let rendered = debug_options::or_pretend(&FAULT_GPU_DEVICE, rendered, || {
            user_error!("the GPU was lost (pretend, from the Debug menu)").attach(DeviceLost)
        });
        self.preview_captures.after_frame(runtime, frame_capture);
        // A one-off: the frames go on, untimed.
        if let Err(error) = self.preview_profile.after_frame(runtime) {
            self.errors
                .report(error.context("timing the preview"), None);
        }
        let loading = matches!(rendered, Ok(LiveEvaluation::Loading(_)));
        self.preview_loading_since =
            loading.then(|| self.preview_loading_since.unwrap_or_else(Instant::now));
        let image = match rendered {
            Ok(LiveEvaluation::Done(Some(image)) | LiveEvaluation::Loading(Some(image))) => image,
            // Nothing to show yet while its first files load: the last image
            // stays.
            Ok(LiveEvaluation::Loading(None)) => return Ok(()),
            // A graph with no output UiNode shows nothing.
            Ok(LiveEvaluation::Done(None)) => {
                self.drop_preview_texture();
                return Ok(());
            }
            // The device was recreated, the simulation dropped: the graph compiles again, for the
            // new one, in the background, and renders once the user resumes it - a scene too
            // heavy for the GPU would crash it again and again
            // (`368-Preview Paused by a GPU Crash.md`).
            Err(error) if error.find::<DeviceLost>().is_some() => {
                return self.pause_after_a_gpu_crash(error);
            }
            Err(error) if error.find::<OutOfGpuMemory>().is_some() => {
                return Err(error.fix("reset the preview's time to 0"));
            }
            Err(error) => return Err(error),
        };
        bind_texture(
            &mut self.egui_renderer,
            &self.device,
            runtime,
            image,
            &mut self.preview_texture,
        )
    }
}

impl EditorState {
    /// The GPU crashed rendering the preview, as `lost` says: its simulation, built for the device
    /// gone, is dropped, and it renders nothing until resumed, the project's view keeping it.
    fn pause_after_a_gpu_crash(&mut self, lost: Error) -> Result<()> {
        self.drop_simulation();
        self.preview_gpu_crash = Some(paused_by_a_gpu_crash(Some(lost)));
        self.projects.view_changed()
    }

    /// Everything the compiled executable depends on. Moving a UiNode is not in
    /// it, so a drag does not recompile.
    pub(super) fn compile_key(&self, previewed: Previewed) -> CompileKey {
        let Previewed {
            ui_node: previewed_ui_node,
            scene,
        } = previewed;
        // A scene not derived keys nothing: the compile it starts reports
        // why.
        let scene_key = scene.and_then(|scene| self.document.compiled_scene_key(scene).ok());
        CompileKey {
            scene_key,
            previewed_ui_node,
            pretend_failure: FAULT_COMPILE.is_on(),
            pretend_call_failure: FAULT_CALL.is_on(),
            debug_options: CompileDebugOptions::current(),
        }
    }

    /// Whether the preview's compile waits for the interface of the scene it compiles: pending
    /// while a rule it places, directly or not, is reflected - compiled against its last
    /// reflection, it would be stale on arrival.
    pub(super) fn compile_waits(&self, previewed: Previewed) -> bool {
        (previewed.scene).is_some_and(|scene| {
            (self.document.compilable_scenes().get(scene))
                .is_ok_and(|scene| scene.interface().is_pending())
        })
    }

    /// What the preview shows: the UiNode it renders, and the scene it compiles - that of the
    /// UiNode, else the particle scene or the Switcher shown, whole.
    pub(super) fn previewed(&self) -> Previewed {
        let ui_node = self.node_graph.rendered_ui_node(&self.document);
        let scene = (ui_node.and_then(|node| self.document.scene_of(node)))
            .or_else(|| self.shown_particle_scene())
            .or_else(|| self.shown_switcher_scene());
        Previewed { ui_node, scene }
    }
}

/// What the preview shows ([`EditorState::previewed`]), worked out once a frame.
#[derive(Clone, Copy)]
pub(super) struct Previewed {
    pub ui_node: Option<NodeId>,
    pub scene: Option<SceneId>,
}

impl GpuLane {
    /// Starts the preview over on the executable it runs, its values kept, its clock back to 0.
    pub(super) fn restart_preview(&mut self) {
        if self.preview.restart() {
            self.clock.restart();
        }
    }

    /// Triggers the Event `key` of the preview's simulation for its next
    /// step: a paused preview's comes once it plays or its time is stepped.
    pub(super) fn trigger_event(&mut self, key: ValueKey) -> Result<()> {
        let simulation = self
            .preview
            .simulation_mut()
            .with_internal_context(|| format!("triggering {key} with nothing compiled"))?;
        let trigger = Value::Event(EventValue::triggered_if(true));
        match simulation.values_mut().set(key, trigger, WriteOrigin::Ui)? {
            SetOutcome::Queued | SetOutcome::Ignored => Ok(()),
            // Its input stopped taking an Event since: the compile under way
            // drops it.
            SetOutcome::TypeChanged => Ok(()),
        }
    }
}

/// Why the preview renders nothing until resumed: the GPU crashed rendering it. `lost` is the
/// device's loss when it happened in this session, `None` when the reopened project remembers it.
/// "Crashed" for the user, whatever lost the device: a timeout's reset, a driver's crash, its
/// memory.
pub(super) fn paused_by_a_gpu_crash(lost: Option<Error>) -> Error {
    let headline = "paused the preview: the GPU crashed while rendering this scene";
    match lost {
        // The runtime tells the loss itself to the first pull only: a later one, of a simulation
        // built for the device lost, is told it is stale, which is no bug here.
        Some(lost) if lost.kind() == ErrorKind::User => lost.context(headline),
        Some(_) | None => user_error!("{headline}"),
    }
    .fix("make the scene lighter (fewer particles, a smaller radius, a lower resolution), then resume the preview")
}

/// The preview as `preview.screenshot` reads it: frames read back from
/// the GPU and PNG-encoded by a task.
pub(super) struct RuntimePreview<'a> {
    pub runtime: &'a mut Runtime,
    pub preview_texture: Option<&'a BoundTexture>,
    /// The values its simulation reads; `None` until a compile lands.
    pub values: Option<&'a ValueStore>,
    pub clock: &'a mut LiveClock,
    /// Why it renders nothing until resumed, if the GPU crashed rendering it.
    pub gpu_crash: &'a mut Option<Error>,
    pub switchers_shown: &'a SwitchersShown,
}

impl PreviewSource for RuntimePreview<'_> {
    fn has_preview(&self) -> bool {
        self.preview_texture.is_some()
    }

    fn is_paused_by_a_gpu_crash(&self) -> bool {
        self.gpu_crash.is_some()
    }

    fn resume_after_a_gpu_crash(&mut self) {
        *self.gpu_crash = None;
    }

    fn has_simulation(&self) -> bool {
        self.values.is_some()
    }

    fn clock(&self) -> &LiveClock {
        self.clock
    }

    fn clock_mut(&mut self) -> &mut LiveClock {
        self.clock
    }

    fn reads_value(&self, key: &ValueKey) -> bool {
        (self.values).is_some_and(|values| values.declaration(key).is_some())
    }

    fn last_frame(&mut self) -> Result<GraphPng> {
        let Some(preview_texture) = self.preview_texture else {
            return Err(user_error!("nothing has been rendered yet"));
        };
        Ok(GraphPng::LastFrame(
            self.runtime.submit_image_readback(&preview_texture.image)?,
        ))
    }

    fn counter_snapshot(&self) -> runtime::CounterSnapshot {
        self.runtime.counter_snapshot()
    }

    fn switchers_shown(&self) -> &SwitchersShown {
        self.switchers_shown
    }
}

/// What the preview's executable was compiled from - see `EditorState::compile_key`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct CompileKey {
    /// The shown scene's (`Document::compiled_scene_key`).
    pub(super) scene_key: Option<u64>,
    previewed_ui_node: Option<NodeId>,
    /// `fault.compile_error`: switching it recompiles.
    pretend_failure: bool,
    /// `fault.call_error`: switching it recompiles, so a pull that
    /// changed nothing else is not reused from before.
    pretend_call_failure: bool,
    /// What the compile reads of the debug options: switching `bakes.force` recompiles.
    pub(super) debug_options: CompileDebugOptions,
}

impl CompileKey {
    /// What differs from `previous`, in words.
    pub(super) fn describe_changes_since(&self, previous: Option<&CompileKey>) -> String {
        let Some(previous) = previous else {
            return "nothing compiled yet, or a recompile was asked for".to_owned();
        };
        let changes: Vec<&str> = [
            (
                self.scene_key != previous.scene_key,
                "the scene's nodes, wires, or a scene they run",
            ),
            (
                self.previewed_ui_node != previous.previewed_ui_node,
                "the UiNode previewed",
            ),
            (
                self.pretend_failure != previous.pretend_failure,
                "the fault.compile_error debug option",
            ),
            (
                self.pretend_call_failure != previous.pretend_call_failure,
                "the fault.call_error debug option",
            ),
            (
                self.debug_options != previous.debug_options,
                "a debug option the compiler reads",
            ),
        ]
        .into_iter()
        .filter_map(|(changed, what)| changed.then_some(what))
        .collect();
        changes.join(", ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A scene's own UiNode, attached inside it, is not the graph's: the
    /// error points at the graph's UiNode placing the scene, attached
    /// around it, and at none when only another graph's UiNode is attached.
    #[test]
    fn an_error_points_at_the_outermost_of_the_graph_s_ui_nodes() {
        let (inside, placing, other) = (NodeId::new(1, 0), NodeId::new(1, 1), NodeId::new(2, 0));
        let graph = [placing, other];
        let error = user_error!("broken")
            .attach(inside.as_authored())
            .context("the scene")
            .attach(placing.as_authored());
        assert_eq!(node_of(&error, &graph), Some(placing));
        assert_eq!(
            node_of(&user_error!("broken").attach(inside.as_authored()), &graph),
            None
        );
    }
}
