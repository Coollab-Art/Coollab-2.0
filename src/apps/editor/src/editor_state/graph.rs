//! Keeping the preview in step with the document: recompiling when what the
//! compiled executable depends on changes, and rendering one frame of it.
//!
//! The compile runs as a task on the Cpu lane, so an edit never stalls the UI
//! thread: the frame that sees the change starts it, and the frame that sees
//! it done installs the simulation. In between the last good frame stays up,
//! with a spinner once the wait is long enough to notice.

use super::EditorState;
use super::GpuLane;
use crate::command::PreviewSource;
use crate::debug_options::{CACHE_TINY_BUDGET, FAULT_COMPILE};
use crate::document::{Document, NodeId, SceneId, TableAt, TranslatedParticleScene};
use crate::errors::{Location, StatusKey};
use crate::preview::BoundTexture;
use crate::preview_png::{GraphPng, PNG_ENCODING};
use crate::scene_library::apply_library_file_changes;
use coollab_formats::ui_graph::{
    ParticleSceneParts, build_particle_preview_graph, makes_no_particles,
    shows_only_with_its_particle_scene,
};
use coollab_formats::ui_graph::{UiGraph, UiNodeIndex, build_preview_graph};
use coollab_formats::{AuthoredSceneKind, ParticleRules, ParticleSceneSettings, ParticleScenes};
use coollab_scenes::{ImportIndex, LibraryFileChange, LibraryModules};
use runtime::DeviceLost;
use runtime::debug_options::FAULT_CALL;
use runtime::{
    ArgumentProvider, Clock, Data, EntryParameter, ImageData, OpProfiler, Key, Live, LiveEvaluation, Runtime, RuntimeHandle,
    SetOutcome, Simulation, TableId, ValueKey, ValueStore, WriteOrigin, roles_only,
};
use scene_format::Scenes;
use slots::prelude::{
    DateValue, EventValue, ImageEncodingValue, ImageSizeValue, IntegerValue, Value, Vector2Value,
    glam::DVec2,
};
use slots::{ColorLosses, Encoding, InheritedRole};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;
use tasks::{
    Family, InPerform, KeyPolicy, Lane, OnQuit, Task, TaskContext, TaskEnd, TaskHandle, TaskKey,
    UserCancel, Visibility, WhenUnwanted,
};
use utils::{Error, ImageSize, OptionExt, Result, internal_error, user_error};
use web_time::Instant;

/// The UiNode of `node_ids` an error or a warning points at, by the
/// `NodeId` the build or the compile attached, if it points at one. The
/// outermost first: a scene's own UiNodes, attached inside it, are not the
/// graph's.
pub(super) fn node_of(error: &Error, node_ids: &[NodeId]) -> Option<NodeId> {
    let attached = error.find_all::<NodeId>();
    attached
        .into_iter()
        .rev()
        .find(|node| node_ids.contains(node))
        .copied()
}

/// The preview's compile in flight.
pub(super) struct Compiling {
    handle: TaskHandle<(Simulation, Vec<Error>)>,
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
    pub(super) ui_graph: UiGraph,
    pub(super) shown: ShownPart,
    /// A clone of the document's: each scene's compile is shared with it.
    pub(super) compilable_scenes: Scenes,
    pub(super) runtime: RuntimeHandle,
}

/// What a compile is for: each supersedes a compile still running for the same, and no other.
pub(super) enum CompiledFor {
    Preview,
    /// The render an Inspector widget draws over, of the UiNode holding the table it edits
    /// (`widget_renders`).
    Widget(TableAt),
}

/// What of its graph a compile shows.
pub(super) enum ShownPart {
    /// A UiNode of it.
    UiNode(UiNodeIndex),
    /// A particle scene, whole: its renderers' images, added.
    ParticleScene {
        settings: ParticleSceneSettings,
        rules: ParticleRules,
        packs: ParticleScenes,
    },
}

impl std::fmt::Debug for GraphCompile {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Not the graph itself: the monitor wants a line, not every shader.
        formatter
            .debug_struct("GraphCompile")
            .field("nodes", &self.ui_graph.nodes.len())
            .finish()
    }
}

impl Task for GraphCompile {
    type Output = (Simulation, Vec<Error>);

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
    async fn run(self, task: TaskContext) -> Result<(Simulation, Vec<Error>)> {
        // Timed by its scopes, and the compile and the instantiation by theirs
        // (`guidelines/profiling.md`); the whole task by its kind's statistics.
        let (graph, mut warnings) = {
            let _scope =
                tracing::info_span!("build_preview_graph", nodes = self.ui_graph.nodes.len())
                    .entered();
            match &self.shown {
                ShownPart::UiNode(index) => {
                    build_preview_graph(&self.ui_graph, *index, &self.compilable_scenes)?
                }
                ShownPart::ParticleScene {
                    settings,
                    rules,
                    packs,
                } => build_particle_preview_graph(ParticleSceneParts {
                    ui_graph: &self.ui_graph,
                    scenes: &self.compilable_scenes,
                    rules,
                    packs,
                    settings: *settings,
                })?,
            }
        };
        task.checkpoint()?;
        let (executable, compile_warnings) = compiler::compile_root(Box::new(graph), &task).await?;
        warnings.extend(compile_warnings);
        let executable = Arc::new(executable);
        task.checkpoint()?;
        Ok((self.runtime.instantiate(executable)?, warnings))
    }
}

impl EditorState {
    /// Start compiling what the user authored, superseding a compile still
    /// running. The preview keeps the simulation it has until the new one
    /// lands, so it goes on showing the last good frame meanwhile.
    pub(super) fn start_compile(&mut self, previewed: Previewed) {
        let particle_scene = self.shown_particle_scene();
        self.show_particle_hints(particle_scene);
        if let Some(scene) = particle_scene {
            return self.start_particle_scene_compile(scene);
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
        let node_ids: Vec<NodeId> = ui_graph.nodes.iter().map(|node| node.id).collect();
        let Some(index) = node_ids.iter().position(|id| *id == previewed) else {
            let error = internal_error!("node {previewed} is not in the graph of its scene");
            return self.fail_to_start_compile(error, None);
        };
        if FAULT_COMPILE.is_on() {
            let error = user_error!("a pretend compile error, from the Debug menu")
                .fix("turn off Fault: Compile error in the Debug menu");
            return self.fail_to_start_compile(error, Some(Location::node(previewed)));
        }
        let started = self.tasks.spawn(GraphCompile {
            compiled_for: CompiledFor::Preview,
            ui_graph,
            shown: ShownPart::UiNode(UiNodeIndex(index)),
            compilable_scenes: self.document.compilable_scenes().clone(),
            runtime: self.gpu_lane.runtime.handle(),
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
        self.gpu_lane.preview.simulation = None;
        self.drop_preview_texture();
        self.errors.clear_status(&StatusKey::Compile);
        self.show_scene_warnings(Vec::new(), &[]);
    }

    /// The particle scene the canvas shows, while the preview shows it
    /// whole: no UiNode of it inspected (`preview.show_node`), or one that
    /// shows only with the whole scene - a rule, a renderer, a UiNode
    /// reading one (`shows_only_with_its_particle_scene`).
    fn shown_particle_scene(&self) -> Option<SceneId> {
        let scene = self.node_graph.shown_scene(&self.document)?;
        let is_particles = (self.document.scene(scene))
            .is_some_and(|shown| shown.authored_kind() == Some(AuthoredSceneKind::Particles));
        if !is_particles {
            return None;
        }
        let inspected = (self.node_graph.previewed().node)
            .filter(|node| self.document.scene_of(*node) == Some(scene));
        let Some(inspected) = inspected else {
            return Some(scene);
        };
        let translated = self.document.translated_particle_scene(scene).ok()??;
        let index = (translated.ui_graph.nodes.iter()).position(|node| node.id == inspected)?;
        let parts = translated.parts(&self.document);
        shows_only_with_its_particle_scene(parts, UiNodeIndex(index)).then_some(scene)
    }

    /// Start compiling the particle scene `scene`, shown whole; nothing for
    /// one that makes no particles yet.
    fn start_particle_scene_compile(&mut self, scene: SceneId) {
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
            .filter_map(|node| self.document.node(node.id))
            .map(|node| node.payload.particle_role());
        if makes_no_particles(roles) {
            return self.show_empty_preview();
        }
        let node_ids: Vec<NodeId> = ui_graph.nodes.iter().map(|node| node.id).collect();
        let packs = (self.document.entries())
            .particle_scenes_among(ui_graph.nodes.iter().flat_map(|node| node.kind.scenes()));
        let started = self.tasks.spawn(GraphCompile {
            compiled_for: CompiledFor::Preview,
            ui_graph,
            shown: ShownPart::ParticleScene {
                settings,
                rules,
                packs,
            },
            compilable_scenes: self.document.compilable_scenes().clone(),
            runtime: self.gpu_lane.runtime.handle(),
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

    /// Why each UiNode whose interface was read again has no pins, as a status on it: one whose
    /// interface is pending or ready again, or that is gone, loses its own.
    pub(super) fn show_interface_failures(&mut self) {
        for id in self.document.take_interfaces_read() {
            let failure =
                (self.document.node(id)).and_then(|node| node.payload.interface_state().failure());
            match failure {
                Some(error) => self.errors.set_status(
                    StatusKey::Interface(id),
                    error.clone(),
                    Some(Location::node(id)),
                ),
                None => self.errors.clear_status(&StatusKey::Interface(id)),
            }
        }
    }

    /// [`Self::show_interface_failures`] for every UiNode of the document, the statuses of
    /// another's gone: for a document opened in place of another.
    pub(super) fn show_every_interface_failure(&mut self) {
        self.document.take_interfaces_read();
        let failures: Vec<_> = (self.document.nodes())
            .filter_map(|(id, node)| {
                let error = node.payload.interface_state().failure()?.clone();
                Some((StatusKey::Interface(id), error, Some(Location::node(id))))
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
            TaskEnd::Done((simulation, warnings)) => {
                self.show_scene_warnings(warnings, &node_ids);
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
            // UiNode's `NodeId` - the last by its call's `call_site`, on the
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
                    self.errors
                        .set_status(StatusKey::Compile, error, node.map(Location::node));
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
                Some(Location::node(node)),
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
        self.gpu_lane.preview.simulation = None;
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
    /// A value that no longer fits its pin - its shader changed the pin's type
    /// since - is reported on the UiNode, and the pin keeps its default.
    fn project_authored_document(&mut self) {
        let Some(projected) = self.gpu_lane.preview.project(&self.document) else {
            return;
        };
        self.errors.replace_statuses(
            |key| matches!(key, StatusKey::PinValue(_)),
            projected.misfits.into_iter().map(|(node, error)| {
                (StatusKey::PinValue(node), error, Some(Location::node(node)))
            }),
        );
        for error in projected.table_failures {
            self.errors.report(error, None);
        }
    }

    /// Render one frame of the graph and bind it into egui. The document's
    /// values are written into the simulation first, even with no frame to
    /// render, which its next step applies.
    pub(super) fn render_preview(&mut self) -> Result<()> {
        self.project_authored_document();
        let Some(render_size) = self.preview_size else {
            return Ok(()); // The Preview tab hasn't been laid out yet.
        };
        // A few textures' worth.
        const TINY_BUDGET_IN_BYTES: u64 = 16 << 20;
        self.gpu_lane
            .runtime
            .set_memory_budget_override(CACHE_TINY_BUDGET.is_on().then_some(TINY_BUDGET_IN_BYTES));
        let GpuLane {
            runtime,
            preview,
            clock,
        } = &mut self.gpu_lane;
        if preview.simulation.is_none() {
            self.preview_captures.no_frame();
            return Ok(()); // Nothing compiled yet.
        }
        let clock = clock.next();
        // A frame every frame: what is loading shows what stands in for it.
        // TODO(Profiling) Capture the next export too, a Gpu-lane task of its own
        // (`236-GPU Captures.md`).
        let frame_capture = self.preview_captures.before_frame(runtime);
        // TODO(Profiling) Off in Perform mode, once it exists: nothing may hitch there.
        let profiler = self.preview_profile.profiler_mut();
        // Once per frame: the render must find what the step made. In the
        // export's encoding, so that the preview shows what an export saves.
        // TODO(Editor) the preview's plot view panned and zoomed by the user.
        let roles = role_values(
            render_size,
            PNG_ENCODING,
            runtime::wall_clock_date(),
            clock,
            PlotView::default(),
        );
        let Some(rendered) = preview.render_image(runtime, &roles, Some(profiler)) else {
            return Ok(());
        };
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
            // new one, in the background - and a failure is the compile's error.
            Err(error) if error.find::<DeviceLost>().is_some() => {
                self.drop_simulation();
                return Err(error);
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

/// Hands egui `image`, re-pointing the texture id `bound` holds - ids would pile up one per frame
/// otherwise - or registering one.
pub(super) fn bind_texture(
    egui_renderer: &mut egui_wgpu::Renderer,
    device: &wgpu::Device,
    runtime: &mut Runtime,
    image: ImageData,
    bound: &mut Option<BoundTexture>,
) -> Result<()> {
    // Two images of one key hold the same pixels: the one bound already
    // shows this frame.
    if (bound.as_ref()).is_some_and(|bound| bound.image.key() == image.key()) {
        return Ok(());
    }
    // Straight alpha premultiplied in its own space, as egui blends it,
    // is the same as blending it straight.
    let shown = runtime
        .with_frame(|ctx| {
            image.converted_to(
                &Encoding::SRGB_U8_PREMULTIPLIED,
                ColorLosses::default(),
                Key::of(&(image.key(), "premultiplied for egui")),
                ctx,
            )
        })?
        .image;
    // The root renders at the panel's size; the frame just after a resize
    // may alias.
    let texture = runtime.to_gpu_texture(&shown)?;
    let view = texture.whole_view().clone();

    match bound {
        Some(bound) => {
            egui_renderer.update_egui_texture_from_wgpu_texture(
                device,
                &view,
                wgpu::FilterMode::Linear,
                bound.texture_id,
            );
            bound.image = image;
            bound.shown = shown;
        }
        None => {
            let texture_id =
                egui_renderer.register_native_texture(device, &view, wgpu::FilterMode::Linear);
            *bound = Some(BoundTexture {
                image,
                shown,
                texture_id,
            });
        }
    }
    Ok(())
}

impl EditorState {
    /// Applies the library files read and parsed since the last time, added,
    /// changed or removed on disk, and records whether the folder could be
    /// watched as the `LibraryFolder` status; the project's copies current
    /// with the entries just before take their new versions - hot reload
    /// (`314-Library Hot Reload.md`). What `StartWatchingLibraryFiles` and
    /// `ReloadLibraryFiles` do on the Main lane, once the slow part is done.
    pub fn apply_library_reload(
        &mut self,
        changes: Vec<LibraryFileChange>,
        watch_failure: Option<Error>,
    ) {
        self.errors
            .set_status_from(StatusKey::LibraryFolder, watch_failure.map_or(Ok(()), Err));
        if changes.is_empty() {
            return;
        }
        self.set_library_file_statuses(&changes);
        let moved = apply_library_file_changes(&mut self.scene_library, changes);
        self.set_library_ids_status();
        // The project runs its own copies: a library file it copied shows an
        // update on the UiNodes using it, which the user accepts or not - unless
        // the copy was current with it until now.
        if !moved.is_empty() {
            self.hot_reload(&moved);
        }
    }

    /// The status each of `changes` leaves its file: a file that loads with warnings keeps them,
    /// as one that does not load keeps its error; a sidecar has a status of its own.
    fn set_library_file_statuses(&mut self, changes: &[LibraryFileChange]) {
        for change in changes {
            let (key, problem) = match change {
                LibraryFileChange::Upsert { entry, warnings } => (
                    StatusKey::LibraryFile(entry.location().clone()),
                    Error::merged(
                        format!(
                            "the library file '{}' loaded with warnings",
                            entry.location()
                        ),
                        warnings.clone(),
                    ),
                ),
                LibraryFileChange::Remove(location) => {
                    (StatusKey::LibraryFile(location.clone()), None)
                }
                LibraryFileChange::Invalid {
                    location, error, ..
                } => (
                    StatusKey::LibraryFile(location.clone()),
                    Some(error.clone()),
                ),
                LibraryFileChange::Sidecar { location, sidecar } => (
                    StatusKey::LibrarySidecar(location.clone()),
                    sidecar.as_ref().err().cloned(),
                ),
            };
            match problem {
                Some(problem) => self.errors.set_status(key, problem, None),
                None => self.errors.clear_status(&key),
            }
        }
    }

    /// The `LibraryIds` status: the ids two library entries share.
    fn set_library_ids_status(&mut self) {
        (self.errors).set_status_from(StatusKey::LibraryIds, self.scene_library.verify_ids());
    }

    /// What a reload reads the library's entries against: a snapshot of its
    /// modules and of who imports them (`SceneLibrary::modules`,
    /// `SceneLibrary::import_index`).
    pub fn library_imports(&self) -> (Arc<LibraryModules>, Arc<ImportIndex>) {
        (
            self.scene_library.modules().clone(),
            self.scene_library.import_index().clone(),
        )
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

    /// What the preview shows: the UiNode inspected, and the scene it compiles - that of the
    /// UiNode, else the particle scene shown, whole.
    pub(super) fn previewed(&self) -> Previewed {
        let ui_node = self.node_graph.previewed_ui_node(&self.document);
        // A particle scene with no UiNode inspected is shown whole: its own
        // edits recompile it.
        let shown_particle_scene = (self.node_graph.shown_scene(&self.document)).filter(|scene| {
            (self.document.scene(*scene))
                .is_some_and(|shown| shown.authored_kind() == Some(AuthoredSceneKind::Particles))
        });
        let scene =
            (ui_node.and_then(|node| self.document.scene_of(node))).or(shown_particle_scene);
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
    /// Starts the preview over on the executable it runs, its values kept.
    pub(super) fn restart_preview(&mut self) {
        let Some(simulation) = &mut self.preview.simulation else {
            return; // Nothing compiled yet.
        };
        simulation.restart();
        self.clock = PreviewClock::default();
    }

    /// Triggers the Event `key` of the preview's simulation for its next
    /// frame (its first step).
    pub(super) fn trigger_event(&mut self, key: ValueKey) -> Result<()> {
        let simulation = (self.preview.simulation.as_mut())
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

/// The clock the preview runs on: its last frame's, and when it was
/// stepped. Its speed and pause wait for the root clock's settings
/// (`TODO(Time)`).
#[derive(Debug)]
pub struct PreviewClock {
    /// The last frame's: frame 0 before the first.
    pub last: Clock,
    /// `None` before the first frame.
    stepped_at: Option<Instant>,
}

impl Default for PreviewClock {
    fn default() -> Self {
        Self {
            last: Clock::starting_at(0, PREVIEW_FRAME_RATE_IN_HERTZ),
            stepped_at: None,
        }
    }
}

impl PreviewClock {
    /// The clock of the next frame: the last one's, moved by the real time
    /// elapsed since, capped (`Clock::next_live`) - frame 0 the first time.
    pub(super) fn next(&mut self) -> Clock {
        let now = Instant::now();
        if let Some(stepped_at) = self.stepped_at {
            self.last = self.last.next_live(now - stepped_at);
        }
        self.stepped_at = Some(now);
        self.last
    }
}

/// The rate the preview gives its clock: a nominal one, since one over each
/// frame's real delta would re-key every scene reading it with each jitter.
// TODO(Time) the display's refresh rate, or the root clock's setting.
const PREVIEW_FRAME_RATE_IN_HERTZ: f64 = 60.0;

/// The preview as `preview.screenshot` reads it: frames read back from
/// the GPU and PNG-encoded by a task.
pub(super) struct RuntimePreview<'a> {
    pub runtime: &'a mut Runtime,
    pub preview_texture: Option<&'a BoundTexture>,
    /// The values its simulation reads; `None` until a compile lands.
    pub values: Option<&'a ValueStore>,
}

impl PreviewSource for RuntimePreview<'_> {
    fn has_preview(&self) -> bool {
        self.preview_texture.is_some()
    }

    fn has_simulation(&self) -> bool {
        self.values.is_some()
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
                "the previewed node",
            ),
            (
                self.pretend_failure != previous.pretend_failure,
                "the fault.compile_error debug option",
            ),
            (
                self.pretend_call_failure != previous.pretend_call_failure,
                "the fault.call_error debug option",
            ),
        ]
        .into_iter()
        .filter_map(|(changed, what)| changed.then_some(what))
        .collect();
        changes.join(", ")
    }
}

/// What the editor shows and exports of a render's `outputs`: the first
/// image - the preview's graph gives one output, the scene's output the
/// user picked or the UiNode they preview (`NodeGraphState::previewed_ui_node`) -
/// `None` when it is no image.
pub(crate) fn first_image(outputs: Vec<Data>) -> Option<ImageData> {
    outputs.into_iter().find_map(|output| match output {
        Data::Image(image) => Some(image),
        _ => None,
    })
}

/// What the editor gives a scene for each role it reads: the size it is
/// shown or exported at and the encoding it shows or saves it in, `date`,
/// taken from the wall clock once per frame, and the frame of the preview's
/// `clock` (`249-Role Parameters.md`), and the `view` a root plotting a
/// function of one number shows. The root it builds has no inputs of its own.
pub(crate) fn role_values(
    render_size: ImageSize,
    output_encoding: Encoding,
    date: DateValue,
    clock: Clock,
    view: PlotView,
) -> impl Fn(EntryParameter<'_>) -> Result<Value> {
    roles_only(move |role: &InheritedRole| match role {
        InheritedRole::OutputEncoding => {
            Ok(Value::ImageEncoding(ImageEncodingValue(output_encoding)))
        }
        InheritedRole::Clock(role) => Ok(clock.value_of(*role)),
        InheritedRole::RenderSize { .. } => Ok(Value::ImageSize(ImageSizeValue(render_size))),
        InheritedRole::CurrentDate => Ok(Value::Date(date.clone())),
        InheritedRole::TickProgress => Ok(Value::Percentage(Clock::FULLY_ADVANCED_TICK_PROGRESS)),
        InheritedRole::Placement => Ok(Value::Integer(IntegerValue(runtime::ENTRY_PLACEMENT))),
        InheritedRole::ViewedArguments => Ok(Value::Vector2(Vector2Value(view.arguments))),
        InheritedRole::ViewedValues => Ok(Value::Vector2(Vector2Value(view.values))),
    })
}

/// What the editor shows a root computing a function of one number over: the arguments from its
/// image's left edge to its right (`InheritedRole::ViewedArguments`), and the values from its
/// bottom to its top (`InheritedRole::ViewedValues`), each `(start, end)`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlotView {
    pub arguments: DVec2,
    pub values: DVec2,
}

impl Default for PlotView {
    /// The arguments from 0 to 1, and room for the values a wave of amplitude 1 and an easing
    /// from 0 to 1 take.
    fn default() -> Self {
        Self {
            arguments: DVec2::new(0.0, 1.0),
            values: DVec2::new(-1.2, 1.2),
        }
    }
}

/// Writes into `simulation`, for each value its graph reads, what `document` says it holds: the
/// value the user set on an input left unwired, or its default, and each Value's value. The store
/// drops a write that changes nothing. Returns, by UiNode, a value that no longer fits its pin -
/// its shader changed the pin's type since - which keeps its default.
fn write_authored_values(
    document: &Document,
    simulation: &mut Simulation,
) -> BTreeMap<NodeId, Error> {
    let mut misfits = BTreeMap::new();
    let keys: Vec<ValueKey> = simulation.values().keys().cloned().collect();
    for key in keys {
        let ValueKey::UnwiredNodeInput { scene, node, slot } = &key else {
            continue; // None yet.
        };
        let Some((value, misfit)) = document
            .scene_graph(*scene)
            .and_then(|graph| graph.node(*node))
            .and_then(|placed| placed.payload.unwired_value(slot))
        else {
            continue; // Gone from the document since it compiled.
        };
        if let Some(misfit) = misfit {
            misfits.insert(*node, misfit);
        }
        let node = *node;
        match simulation
            .values_mut()
            .set(key, value.into_owned(), WriteOrigin::Document)
        {
            Ok(SetOutcome::Queued | SetOutcome::Ignored) => {}
            // A key names the input, not its type: one compiled before
            // the input changed type waits for the compile already under
            // way, which declares it anew.
            Ok(SetOutcome::TypeChanged) => {}
            Err(error) => {
                misfits.insert(node, error);
            }
        }
    }
    misfits
}

/// A simulation the editor drives - the preview's, a widget render's - and what of the document it
/// holds. The document is the only source of its values and tables, so an undo and a redo reach it
/// the same way as an edit; each is written in when the document's revision moved or a simulation
/// landed (`242-Projection from Change Events.md`).
#[derive(Default)]
pub struct DrivenSimulation {
    /// `None` until a compile lands.
    pub simulation: Option<Simulation>,
    /// The document revision whose values and tables were last written in: `None` until they
    /// are, after a simulation lands.
    projected_at: Option<u64>,
    tables_filled_at: TablesFilledAt,
}

impl DrivenSimulation {
    /// Installs `simulation`, which takes the state of the one it replaces - a feedback trail goes
    /// on across an edit - its tables included; when that fails, which is returned, it starts
    /// over. A simulation built for a device lost since is installed too: the next render refuses
    /// it, and the graph compiles again. Its values and the tables it reads are written in at the
    /// next frame.
    pub(super) fn install(&mut self, mut simulation: Simulation) -> Result<()> {
        let taken = match self.simulation.take() {
            Some(previous) => simulation.take_state_from(previous),
            None => {
                self.tables_filled_at.clear();
                Ok(())
            }
        };
        self.simulation = Some(simulation);
        self.projected_at = None;
        taken
    }

    /// Writes into the simulation what `document` says of what it reads: each value
    /// (`write_authored_values`) and each authored table whose cells or columns changed since it
    /// was last filled in, and none the document no longer holds (`fill_authored_tables`). `None`
    /// when there was nothing to write - nothing compiled, or written at this revision already.
    pub(super) fn project(&mut self, document: &Document) -> Option<Projected> {
        let simulation = self.simulation.as_mut()?;
        let revision = document.revision();
        if self.projected_at == Some(revision) {
            return None;
        }
        self.projected_at = Some(revision);
        Some(Projected {
            misfits: write_authored_values(document, simulation),
            table_failures: fill_authored_tables(
                document,
                simulation,
                &mut self.tables_filled_at,
            ),
        })
    }

    /// Steps the simulation and renders its first image; `None` when nothing is compiled. On a
    /// lost device the simulation is dropped, built for the device gone: its owner compiles again.
    pub(super) fn render_image(
        &mut self,
        runtime: &mut Runtime,
        roles: ArgumentProvider<'_>,
        mut profiler: Option<&mut OpProfiler>,
    ) -> Option<Result<LiveEvaluation<Option<ImageData>>>> {
        let simulation = self.simulation.as_mut()?;
        let rendered = runtime
            .step::<Live>(simulation, roles, profiler.as_deref_mut())
            .and_then(|_| runtime.render::<Live>(simulation, roles, profiler))
            .map(|rendered| rendered.map(first_image));
        if let Err(error) = &rendered
            && error.find::<DeviceLost>().is_some()
        {
            self.simulation = None;
        }
        Some(rendered)
    }
}

/// What [`DrivenSimulation::project`] wrote that did not fit.
pub(super) struct Projected {
    /// The values that no longer fit their pins, by UiNode.
    pub misfits: BTreeMap<NodeId, Error>,
    /// The tables whose cells could not be read.
    pub table_failures: Vec<Error>,
}

/// The authored tables a simulation's store holds: each one's id there, and the revision its cells
/// or columns last changed at when it was filled in (`Document::table_changed_at`). The id is kept
/// for a UiNode's table, which its UiNode gone no longer gives.
type TablesFilledAt = BTreeMap<TableAt, (TableId, Option<u64>)>;

/// Fills the tables store of `simulation` from `document`: each authored table its executable
/// reads whose cells or columns changed since `tables_filled_at` says it was filled in, and none
/// the document no longer holds or the executable no longer reads. Returns the tables whose cells
/// could not be read.
fn fill_authored_tables(
    document: &Document,
    simulation: &mut Simulation,
    tables_filled_at: &mut TablesFilledAt,
) -> Vec<Error> {
    let read = simulation.executable().tables_read();
    let store = simulation.tables_mut();
    let mut failures = Vec::new();
    // TODO(Tables) a table's cells are copied whole at each change, a
    // drag in a number cell included: fine for hand-sized tables, a
    // per-cell update of the store beyond.
    for (id, table, at) in document.tables() {
        if !read.contains(&id) {
            continue;
        }
        let at = at.into_owned();
        let changed_at = document.table_changed_at(&at);
        if tables_filled_at.get(&at) != Some(&(id, changed_at)) {
            match table.cells() {
                Ok(cells) => store.set(id, cells),
                Err(error) => failures.push(error.context("filling in the table's cells")),
            }
            tables_filled_at.insert(at, (id, changed_at));
        }
    }
    // A UiNode's input whose table is gone reads its declared rows again.
    tables_filled_at.retain(|at, (id, _)| {
        let is_held = read.contains(id) && document.authored_table(at).is_some();
        if !is_held {
            store.remove(*id);
        }
        is_held
    });
    failures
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
            .attach(inside)
            .context("the scene")
            .attach(placing);
        assert_eq!(node_of(&error, &graph), Some(placing));
        assert_eq!(node_of(&user_error!("broken").attach(inside), &graph), None);
    }
}
