//! Keeping the preview in step with the document: recompiling when what the
//! compiled module depends on changes, and rendering one frame of it.
//!
//! The compile runs as a task on the Cpu lane, so an edit never stalls the UI
//! thread: the frame that sees the change starts it, and the frame that sees
//! it done installs the simulation. In between the last good frame stays up,
//! with a spinner once the wait is long enough to notice.

use super::EditorState;
use super::GpuLane;
use crate::command::PreviewSource;
use crate::debug_options::{CACHE_TINY_BUDGET, FAULT_COMPILE};
use crate::document::pin_takes;
use crate::document::{NodeId, input_id};
use crate::errors::{Location, StatusKey};
use crate::preview::PreviewTexture;
use crate::preview_png::GraphPng;
use crate::scene_library::{LibraryFileChange, apply_library_file_changes};
use coollab_formats::ui_graph::{UiGraph, build_data_graph};
use egui_noodle::InPin;
use runtime::DeviceLost;
use runtime::operations::AuthoredId;
use runtime::{
    Clock, Live, LiveEvaluation, Runtime, RuntimeHandle, Simulation, seeded_blackboard,
};
use scene_format::CallableScenes;
use slots::InheritedRole;
use slots::prelude::{DateValue, ImageSizeValue, Value};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;
use tasks::{
    Family, InPerform, KeyPolicy, Lane, OnQuit, Task, TaskContext, TaskEnd, TaskHandle, TaskKey,
    UserCancel, Visibility, WhenUnwanted,
};
use utils::{Error, ImageSize, Result, internal_error, unsupported_error, user_error};
use variables::prelude::VariableStore;
use web_time::Instant;

/// The node of `node_ids` an error or a warning points at, by the
/// `AuthoredId` the build or the compile attached, if it points at one. The
/// outermost first: a scene's own nodes, attached inside it, are not the
/// graph's.
fn node_of(error: &Error, node_ids: &[NodeId]) -> Option<NodeId> {
    let authored_ids = error.find_all::<AuthoredId>();
    authored_ids.into_iter().rev().find_map(|authored_id| {
        (node_ids.iter().copied()).find(|node| node.authored_id() == *authored_id)
    })
}

/// The preview's compile in flight.
pub(super) struct Compiling {
    handle: TaskHandle<(Simulation, Vec<Error>)>,
    /// The nodes of the graph it builds: where a failure points.
    node_ids: Vec<NodeId>,
}

impl Compiling {
    /// For the spinner, which waits a moment before showing.
    pub fn age(&self) -> Duration {
        self.handle.age()
    }
}

/// Builds the preview's graph, compiles it and instantiates it, so the
/// scenes' compiles and the shader compiles happen off the UI thread
/// (`217-Instantiation Off the UI Thread.md`). A scene compiles the first time
/// a graph placing it is compiled, in a child task of its own, in parallel
/// with the other scenes the graph reaches, and is shared by every compile
/// after while the document keeps it. One at a time: a newer edit supersedes a
/// compile still running, since its result would be stale on arrival. Its
/// output also holds the warnings of the scenes it placed, each pointing at
/// its node.
pub(super) struct PreviewCompile {
    ui_graph: UiGraph,
    /// A clone of the document's: each scene's compile is shared with it.
    callable_scenes: CallableScenes,
    runtime: RuntimeHandle,
}

impl std::fmt::Debug for PreviewCompile {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Not the graph itself: the monitor wants a line, not every shader.
        formatter
            .debug_struct("PreviewCompile")
            .field("nodes", &self.ui_graph.nodes.len())
            .finish()
    }
}

impl Task for PreviewCompile {
    type Output = (Simulation, Vec<Error>);

    fn name(&self) -> String {
        "Compile the preview".to_owned()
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
        Some((TaskKey("preview_compile".to_owned()), KeyPolicy::Supersede))
    }

    /// Its scenes compile in tasks of their own, which the compile awaits;
    /// the rest of the body runs on the Cpu lane, with a checkpoint between
    /// its three stages.
    async fn run(self, task: TaskContext) -> Result<(Simulation, Vec<Error>)> {
        // Timed by its scopes, and the compile and the instantiation by theirs
        // (`guidelines/profiling.md`); the whole task by its kind's statistics.
        let (graph, mut warnings) = {
            let _scope = tracing::info_span!("build_data_graph", nodes = self.ui_graph.nodes.len())
                .entered();
            build_data_graph(&self.ui_graph, &self.callable_scenes)?
        };
        task.checkpoint()?;
        let (module, compile_warnings) = compiler::compile(Box::new(graph), &task).await?;
        warnings.extend(compile_warnings);
        let module = Arc::new(module);
        task.checkpoint()?;
        Ok((self.runtime.instantiate(module)?, warnings))
    }
}

impl EditorState {
    /// Start compiling what the user authored, superseding a compile still
    /// running. The preview keeps the simulation it has until the new one
    /// lands, so it goes on showing the last good frame meanwhile.
    pub(super) fn start_compile(&mut self) {
        let Some(root) = self.node_graph.preview_root(&self.document) else {
            // Nothing selected to preview; a compile in flight is dropped,
            // and nothing is wrong with a graph that is not compiled.
            self.compiling = None;
            self.errors.clear_status(&StatusKey::Compile);
            self.show_scene_warnings(Vec::new(), &[]);
            return;
        };
        let (ui_graph, node_ids) = match self.document.to_ui_graph(root) {
            Ok(built) => built,
            Err(error) => return self.fail_to_start_compile(error, None),
        };
        if FAULT_COMPILE.is_on() {
            let error = user_error!("a pretend compile error, from the Debug menu")
                .fix("turn off Fault: Compile error in the Debug menu");
            return self.fail_to_start_compile(error, Some(Location::node(root)));
        }
        let started = self.tasks.spawn(PreviewCompile {
            ui_graph,
            callable_scenes: self.document.callable_scenes().clone(),
            runtime: self.gpu_lane.runtime.handle(),
        });
        match started {
            Ok(handle) => self.compiling = Some(Compiling { handle, node_ids }),
            Err(error) => self.fail_to_start_compile(error, None),
        }
    }

    fn fail_to_start_compile(&mut self, error: Error, location: Option<Location>) {
        // A compile of an earlier edit, still in flight, would land after
        // this and clear the error of the graph as it is now.
        self.compiling = None;
        self.errors.set_status(StatusKey::Compile, error, location);
    }

    /// Installs a finished compile as the preview, and records how it went
    /// as the `Compile` status: a compile that lands clears it, one that
    /// fails points at its node when the error knows one - a graph that cannot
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
                match self.install_simulation(simulation) {
                    Ok(()) => {
                        self.preview_compiled_at = Some(Instant::now());
                        self.errors.clear_status(&StatusKey::Compile);
                    }
                    Err(error) => self.errors.set_status(StatusKey::Compile, error, None),
                }
            }
            // Cancelled from the monitor: the preview stays as it is until
            // the next edit. A superseded compile never gets here, since its
            // handle was replaced unread.
            TaskEnd::Cancelled => {}
            // TODO(Compiler) only a build error and a scene's compile error
            // carry the node's `AuthoredId`: an error lowering the root graph
            // itself, or one `runtime.instantiate` raises - an ISF that parses
            // but fails naga or wgpu validation - points at no node. The
            // callee's ops are shared by every placement, so the call's label
            // is not on the path of the error.
            TaskEnd::Failed(error) => {
                let location = node_of(&error, &node_ids).map(Location::node);
                self.errors.set_status(StatusKey::Compile, error, location);
            }
        }
    }

    /// Each node's scene warnings, of the build and of the compile, as its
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

    /// A simulation built for a device lost since is installed too: the
    /// next render refuses it, and the graph compiles again. Nothing is
    /// installed when its variables cannot be read. It takes the state of
    /// the simulation it replaces - a feedback trail goes on across an edit -
    /// or, when that fails, which is reported, starts over.
    fn install_simulation(&mut self, mut simulation: Simulation) -> Result<()> {
        let blackboard = seeded_blackboard(simulation.module())?;
        if let Some(previous) = self.gpu_lane.simulation.take()
            && let Err(error) = simulation.take_state_from(previous)
        {
            self.errors.report(
                error.context("keeping the preview's state across the recompile"),
                None,
            );
        }
        self.gpu_lane.simulation = Some(simulation);
        self.gpu_lane.blackboard = blackboard;
        self.gpu_lane.authored_values_of = None;
        Ok(())
    }

    /// Forgets the preview's simulation, the key it was compiled from and a
    /// compile still in flight, so the next frame compiles afresh and nothing
    /// of the old one lands.
    pub(super) fn drop_simulation(&mut self) {
        self.gpu_lane.simulation = None;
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

    /// Fills the variables the graph reads its unwired value pins through
    /// from the document: the value the user set on the pin, or its default.
    /// The document is the only source, so an undo and a redo reach the
    /// preview the same way as an edit. Asked every frame, it does something
    /// only when the document's revision moved or the blackboard was seeded
    /// afresh (`242-Projection from Change Events.md`).
    ///
    /// A value that no longer fits its pin - its shader changed the pin's type
    /// since - is reported on the node, and the pin keeps its default.
    fn project_authored_values(&mut self) {
        // Nothing moved since: the values are on the blackboard already.
        let revision = self.document.revision();
        if self.gpu_lane.authored_values_of == Some(revision) {
            return;
        }
        self.gpu_lane.authored_values_of = Some(revision);
        let mut misfits = BTreeMap::new();
        let nodes = self
            .document
            .graph_scenes()
            .flat_map(|(_, _, scene)| scene.graph().nodes().map(move |node| (scene.graph(), node)));
        for (graph, (id, node)) in nodes {
            for pin in node.payload.input_pins() {
                let Some(metadata) = &pin.editing_spec else {
                    continue; // Only a wire can feed it.
                };
                let input = input_id(pin.contract.id.as_str());
                if graph.sources_of(InPin { node: id, input }).next().is_some() {
                    continue; // The wire drives it.
                }
                // Not compiled - upstream of nothing the preview shows.
                let Some(variable) = self
                    .gpu_lane
                    .blackboard
                    .get_mut(&node.payload.unwired_pin_variable(pin))
                else {
                    continue;
                };
                // A variable id names the pin, not its type: one compiled
                // before the pin changed type waits for the compile already
                // under way, which declares it anew.
                if !pin_takes(pin, &variable.value.to_value()) {
                    continue;
                }
                let (value, misfit) = node.payload.pin_value_or_default(pin, metadata);
                if let Some(misfit) = misfit {
                    misfits.insert(id, misfit);
                }
                if let Err(error) = variable.value.set_value(&value) {
                    misfits.insert(id, error);
                }
            }
        }

        self.errors.replace_statuses(
            |key| matches!(key, StatusKey::PinValue(_)),
            misfits.into_iter().map(|(node, error)| {
                (StatusKey::PinValue(node), error, Some(Location::node(node)))
            }),
        );
    }

    /// Render one frame of the graph and bind it into egui. The document's
    /// values reach the blackboard first, even with no frame to render, so
    /// a Gpu-lane export renders them too.
    pub(super) fn render_preview(&mut self) -> Result<()> {
        self.project_authored_values();
        let Some(render_size) = self.preview_size else {
            return Ok(()); // The Preview tab hasn't been laid out yet.
        };
        // A few textures' worth.
        const TINY_BUDGET_IN_BYTES: u64 = 16 << 20;
        self.gpu_lane
            .runtime
            .set_memory_budget_override(CACHE_TINY_BUDGET.is_on().then_some(TINY_BUDGET_IN_BYTES));
        if self.gpu_lane.simulation.is_none() {
            self.preview_captures.no_frame();
            return Ok(()); // Nothing compiled yet.
        }
        let clock = self.gpu_lane.next_clock();
        let GpuLane {
            runtime,
            simulation,
            blackboard,
            ..
        } = &mut self.gpu_lane;
        let Some(simulation) = simulation else {
            return Ok(());
        };
        // A frame every frame: what is loading shows what stands in for it.
        // TODO(Profiling) Capture the next export too, a Gpu-lane task of its own (`236-GPU Captures.md`).
        let frame_capture = self.preview_captures.before_frame(runtime);
        // TODO(Profiling) Off in Perform mode, once it exists: nothing may hitch there.
        let profiler = self.preview_profile.profiler_mut();
        // Once per frame: the render must find what the step made.
        let roles = role_values(render_size, runtime::wall_clock_date(), clock);
        let stepped = runtime.step::<Live>(simulation, blackboard, &roles, Some(&mut *profiler));
        let rendered = stepped.and_then(|_| {
            runtime.render::<Live>(simulation, blackboard, &roles, Some(profiler))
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
            // A graph with no output node shows nothing.
            Ok(LiveEvaluation::Done(None)) => {
                self.drop_preview_texture();
                return Ok(());
            }
            // The device was recreated: the graph compiles again, for the new
            // one, in the background - and a failure is the compile's error.
            Err(error) if error.find::<DeviceLost>().is_some() => {
                self.drop_simulation();
                return Err(error);
            }
            Err(error) => return Err(error),
        };
        // egui samples it through every level when the panel shows it smaller
        // than it is: the render follows the panel's size, so only while the
        // panel is being resized, or for a scene of a fixed size.
        let image_size = image.size()?;
        let shown_smaller = self.preview_size.is_some_and(|panel| {
            panel.width() < image_size.width() || panel.height() < image_size.height()
        });
        let key_shown = if shown_smaller {
            image.mipmapped_key()
        } else {
            image.key()
        };
        // Two images of one key hold the same pixels: the one bound already
        // shows this frame.
        if (self.preview_texture.as_ref()).is_some_and(|bound| bound.image.key() == key_shown) {
            return Ok(());
        }
        let (image, texture) = if shown_smaller {
            runtime.mipmapped(&image)?
        } else {
            let texture = runtime.to_gpu_texture(&image)?;
            (image, texture)
        };
        let view = texture.whole_view().clone();

        match &mut self.preview_texture {
            // Re-point the id we already handed egui, so ids don't pile up one
            // per frame.
            Some(preview_texture) => {
                self.egui_renderer.update_egui_texture_from_wgpu_texture(
                    &self.device,
                    &view,
                    wgpu::FilterMode::Linear,
                    preview_texture.texture_id,
                );
                preview_texture.image = image;
            }
            None => {
                let texture_id = self.egui_renderer.register_native_texture(
                    &self.device,
                    &view,
                    wgpu::FilterMode::Linear,
                );
                self.preview_texture = Some(PreviewTexture { image, texture_id });
            }
        }
        Ok(())
    }

    /// Applies the library files read and parsed since the last time, added,
    /// changed or removed on disk, and records whether the folder could be
    /// watched as the `LibraryFolder` status. What `ReloadLibraryFiles` does on
    /// the Main lane, once the slow part is done.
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
        // A file that loads with warnings keeps them as its status, as one
        // that does not load keeps its error.
        for change in &changes {
            let (id, problem) = match change {
                LibraryFileChange::Upsert { entry, warnings } => (
                    &entry.id,
                    Error::merged(
                        format!("the library file '{}' loaded with warnings", entry.id.name),
                        warnings.clone(),
                    ),
                ),
                LibraryFileChange::Remove(id) => (id, None),
                LibraryFileChange::Invalid { id, error } => (id, Some(error.clone())),
            };
            let key = StatusKey::LibraryFile(id.clone());
            match problem {
                Some(problem) => self.errors.set_status(key, problem, None),
                None => self.errors.clear_status(&key),
            }
        }
        // The project runs its own copies: a library file it copied shows an
        // update on the nodes using it, which the user accepts or not.
        apply_library_file_changes(&mut self.scene_library, changes);
    }

    /// Everything the compiled module depends on. Moving a node is not in
    /// it, so a drag does not recompile.
    pub(super) fn compile_key(&self) -> CompileKey {
        CompileKey {
            topology_revision: self.document.topology_key(),
            payload_key: self.document.compilation_payload_key(),
            preview_root: self.node_graph.preview_root(&self.document),
            pretend_failure: FAULT_COMPILE.is_on(),
        }
    }
}

impl GpuLane {
    /// Starts the preview over on the module it runs, its variables seeded
    /// afresh: the next frame projects the document's values onto them.
    pub(super) fn restart_preview(&mut self) -> Result<()> {
        let Some(simulation) = &mut self.simulation else {
            return Ok(()); // Nothing compiled yet.
        };
        self.blackboard = seeded_blackboard(simulation.module())?;
        self.authored_values_of = None;
        simulation.restart();
        self.clock = None;
        Ok(())
    }

    /// The clock of the preview's next frame: its last frame's, moved by
    /// the real time elapsed since, at the rate that gives - frame 0 the first
    /// time. Its speed and pause wait for the root clock's settings
    /// (`TODO(Time)`).
    fn next_clock(&mut self) -> Clock {
        let now = Instant::now();
        let clock = match self.clock {
            Some((clock, stepped_at)) => {
                let frame_delta = now - stepped_at;
                let seconds = frame_delta.as_secs_f64();
                let frame_rate_in_hertz = if seconds > 0.0 {
                    1.0 / seconds
                } else {
                    clock.frame_rate_in_hertz
                };
                clock.next(frame_delta, frame_rate_in_hertz)
            }
            None => Clock::starting_at(0, ASSUMED_FRAME_RATE_IN_HERTZ),
        };
        self.clock = Some((clock, now));
        clock
    }

    /// The clock of the preview's last frame, which an export renders at:
    /// frame 0 before the first.
    pub fn last_clock(&self) -> Clock {
        self.clock.map_or(
            Clock::starting_at(0, ASSUMED_FRAME_RATE_IN_HERTZ),
            |(clock, _)| clock,
        )
    }
}

/// The frame rate of a preview's first frame, which has no previous one to
/// measure it from.
const ASSUMED_FRAME_RATE_IN_HERTZ: f64 = 60.0;

/// The preview as `preview.screenshot` reads it: frames read back from
/// the GPU and PNG-encoded by a task.
pub(super) struct RuntimePreview<'a> {
    pub runtime: &'a mut Runtime,
    pub preview_texture: Option<&'a PreviewTexture>,
    pub has_simulation: bool,
}

impl PreviewSource for RuntimePreview<'_> {
    fn has_preview(&self) -> bool {
        self.preview_texture.is_some()
    }

    fn has_simulation(&self) -> bool {
        self.has_simulation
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

/// What the preview's module was compiled from - see `EditorState::compile_key`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct CompileKey {
    topology_revision: u64,
    /// Which scene each node places, and the version of each scene, live
    /// outside the topology, so they change what compiles just as a wire does.
    payload_key: u64,
    preview_root: Option<NodeId>,
    /// `fault.compile_error`: switching it recompiles.
    pretend_failure: bool,
}

impl CompileKey {
    /// What differs from `previous`, in words.
    pub(super) fn describe_changes_since(&self, previous: Option<&CompileKey>) -> String {
        let Some(previous) = previous else {
            return "nothing compiled yet, or a recompile was asked for".to_owned();
        };
        let changes: Vec<&str> = [
            (
                self.topology_revision != previous.topology_revision,
                "the graph's topology",
            ),
            (self.payload_key != previous.payload_key, "a node's payload"),
            (
                self.preview_root != previous.preview_root,
                "the previewed node",
            ),
            (
                self.pretend_failure != previous.pretend_failure,
                "the fault.compile_error debug option",
            ),
        ]
        .into_iter()
        .filter_map(|(changed, what)| changed.then_some(what))
        .collect();
        changes.join(", ")
    }
}

/// What the editor gives a scene for each role it reads: the size it is
/// shown or exported at, `date`, taken from the wall clock once per frame,
/// and the frame of the preview's `clock` (`249-Role Parameters.md`).
pub(crate) fn role_values(
    render_size: ImageSize,
    date: DateValue,
    clock: Clock,
) -> impl Fn(&InheritedRole) -> Result<Value> {
    move |role| match role {
        InheritedRole::Clock(role) => Ok(clock.value_of(*role)),
        InheritedRole::RenderSize { .. } => Ok(Value::ImageSize(ImageSizeValue(render_size))),
        InheritedRole::CurrentDate => Ok(Value::Date(date.clone())),
        // TODO(Time) a call stepped at a fixed rate gives it, from the ticks
        // it runs (step 4b of the slots plan).
        InheritedRole::TickProgress => Err(unsupported_error!("the editor gives no {role} yet")),
    }
}
