//! Keeping the preview in step with the document: recompiling when what the
//! compiled function depends on changes, and rendering one frame of it.
//!
//! The compile runs as a task on the Cpu lane, so an edit never stalls the UI
//! thread: the frame that sees the change starts it, and the frame that sees
//! it done swaps the function in. In between the last good frame stays up,
//! with a spinner once the wait is long enough to notice.

use super::EditorState;
use crate::command::PreviewSource;
use crate::debug_options::FAULT_COMPILE;
use crate::document::{NodeId, input_id};
use crate::errors::{Location, StatusKey};
use crate::nodes_library::{NodeFileChange, apply_node_file_changes};
use crate::preview::Preview;
use crate::preview_png::GraphPng;
use compiler::data_graph::DataGraph;
use compiler_frontend::ui_graph::{AtNode, build_data_graph};
use egui_noodle::InPin;
use runtime::operations::prelude::{DataType, RtFunctionDesc};
use runtime::{Runtime, register_system_variables};
use std::collections::BTreeMap;
use std::time::Duration;
use tasks::{
    Family, InPerform, KeyPolicy, Lane, OnQuit, Task, TaskContext, TaskEnd, TaskHandle, TaskKey,
    UserCancel, Visibility, WhenUnwanted,
};
use utils::{Error, Result, user_error};
use variables::prelude::{Blackboard, VariableStore};

/// The node a build error points at, if it points at one: `AtNode` is only
/// attached by `build_data_graph`, so any other error answers `None`.
fn node_location(error: &Error, node_ids: &[NodeId]) -> Option<Location> {
    let at = error.find::<AtNode>()?;
    node_ids.get(at.0.0).map(|id| Location::Node(*id))
}

/// The preview's compile in flight.
pub(super) struct Compiling {
    handle: TaskHandle<RtFunctionDesc>,
}

impl Compiling {
    /// For the spinner, which waits a moment before showing.
    pub fn age(&self) -> Duration {
        self.handle.age()
    }
}

/// Compiles the preview's graph. One at a time: a newer edit supersedes a
/// compile still running, since its result would be stale on arrival.
struct PreviewCompile {
    graph: DataGraph,
}

impl std::fmt::Debug for PreviewCompile {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Not the graph itself: the monitor wants a line, not every shader.
        formatter
            .debug_struct("PreviewCompile")
            .field("nodes", &self.graph.nodes().len())
            .finish()
    }
}

impl Task for PreviewCompile {
    type Output = RtFunctionDesc;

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

    /// One sync chunk: the body already runs on the Cpu lane.
    async fn run(self, _task: TaskContext) -> Result<RtFunctionDesc> {
        compiler::compile(Box::new(self.graph))
    }
}

impl EditorState {
    /// Start compiling what the user authored, superseding a compile still
    /// running. The runtime keeps the function it has until the new one
    /// lands, so the preview goes on showing the last good frame meanwhile.
    /// A graph that cannot even be built is the `Compile` status, pointed at
    /// its node when the error knows one.
    pub(super) fn start_compile(&mut self) {
        let Some(root) = self.node_graph.preview_root(&self.document) else {
            // Nothing selected to preview; a compile in flight is dropped,
            // and nothing is wrong with a graph that is not compiled.
            self.compiling = None;
            self.errors.clear_status(&StatusKey::Compile);
            return;
        };
        let (ui_graph, node_ids) = match self.document.to_ui_graph(root) {
            Ok(built) => built,
            Err(error) => return self.fail_to_start_compile(error, None),
        };
        if FAULT_COMPILE.is_on() {
            let error = user_error!("a pretend compile error, from the Debug menu")
                .fix("turn off Fault: Compile error in the Debug menu");
            return self.fail_to_start_compile(error, Some(Location::Node(root)));
        }
        let started = build_data_graph(&ui_graph, &self.nodes_lib)
            .and_then(|graph| self.tasks.spawn(PreviewCompile { graph }));
        match started {
            Ok(handle) => self.compiling = Some(Compiling { handle }),
            Err(error) => {
                let location = node_location(&error, &node_ids);
                self.fail_to_start_compile(error, location);
            }
        }
    }

    fn fail_to_start_compile(&mut self, error: Error, location: Option<Location>) {
        // A compile of an earlier edit, still in flight, would land after
        // this and clear the error of the graph as it is now.
        self.compiling = None;
        self.errors.set_status(StatusKey::Compile, error, location);
    }

    /// Hands a finished compile to the runtime, and records how it went as
    /// the `Compile` status: a compile that lands clears it. Nothing happens
    /// while none has finished.
    pub(super) fn apply_finished_compile(&mut self) {
        let Some(Compiling { handle }) = self
            .compiling
            .take_if(|compiling| compiling.handle.is_finished())
        else {
            return;
        };
        let Some(end) = handle.try_take_end() else {
            // Finished says the output is there (`try_take_end`).
            self.errors.set_status(
                StatusKey::Compile,
                utils::internal_error!("a finished compile has no outcome"),
                None,
            );
            return;
        };
        match end {
            TaskEnd::Done(desc) => {
                let applied = self.apply_compiled(&desc);
                self.errors.set_status_from(StatusKey::Compile, applied);
            }
            // Cancelled from the monitor: the preview stays as it is until
            // the next edit. A superseded compile never gets here, since its
            // handle was replaced unread.
            TaskEnd::Cancelled => {}
            // TODO(Compiler) a codegen error names the shader, not the node:
            // pointing at the node needs provenance through expand.
            TaskEnd::Failed(error) => self.errors.set_status(StatusKey::Compile, error, None),
        }
    }

    fn apply_compiled(&mut self, desc: &RtFunctionDesc) -> Result<()> {
        self.runtime.set_rt_function(desc)?;

        // Seed the blackboard from the freshly declared variables. The desc is
        // not kept: from here the runtime owns the function and the blackboard
        // owns the variables, whose values the document then provides.
        let mut blackboard = Blackboard::default();
        register_system_variables(&mut blackboard);
        for (id, variable) in desc.all_variables() {
            blackboard.register(id.clone(), variable.clone());
        }
        self.blackboard = blackboard;
        self.project_authored_values();
        Ok(())
    }

    /// Fills the variables the graph reads its unwired value pins through
    /// from the document: the value the user set on the pin, or its default.
    /// The document is the only source, so an undo, a redo and a card click
    /// all reach the preview the same way. Run every frame - cheap at our
    /// graph sizes - until the document's change events can drive it
    /// (`210-Authored and Live Values.md`).
    ///
    /// A value that no longer fits its pin - its shader changed the pin's type
    /// since - is reported on the node, and the pin keeps its default.
    fn project_authored_values(&mut self) {
        let mut misfits = BTreeMap::new();
        let nodes = self
            .document
            .scenes()
            .flat_map(|(_, scene)| scene.graph().nodes().map(move |node| (scene.graph(), node)));
        for (graph, (id, node)) in nodes {
            for pin in node.payload.input_pins() {
                let Some(metadata) = pin.metadata() else {
                    continue; // Only a wire can feed it.
                };
                let input = input_id(pin.name());
                if graph.sources_of(InPin { node: id, input }).next().is_some() {
                    continue; // The wire drives it.
                }
                // Not compiled - upstream of nothing the preview shows.
                let Some(variable) = self
                    .blackboard
                    .get_mut(&node.payload.unwired_pin_variable(id, pin))
                else {
                    continue;
                };
                // A variable id names the pin, not its type: one compiled
                // before the pin changed type waits for the compile already
                // under way, which declares it anew.
                if DataType::of_value(&variable.value.to_value()) != pin.data_type() {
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

        let cleared: Vec<StatusKey> = self
            .errors
            .statuses()
            .filter_map(|(key, _)| match key {
                StatusKey::PinValue(node) if !misfits.contains_key(node) => Some(key.clone()),
                _ => None,
            })
            .collect();
        for key in cleared {
            self.errors.clear_status(&key);
        }
        for (node, error) in misfits {
            self.errors
                .set_status(StatusKey::PinValue(node), error, Some(Location::Node(node)));
        }
    }

    /// Render one frame of the graph and bind it into egui.
    pub(super) fn render_preview(&mut self) -> Result<()> {
        let Some(render_size) = self.preview_size else {
            return Ok(()); // The Preview tab hasn't been laid out yet.
        };
        self.project_authored_values();
        self.runtime.update_variables(&mut self.blackboard)?;
        let image = self.runtime.render(&self.blackboard, render_size)?;
        let texture = self.runtime.as_gpu_texture(&image)?;
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());

        match &mut self.preview {
            // Re-point the id we already handed egui, so ids don't pile up one
            // per frame.
            Some(preview) => {
                self.egui_renderer.update_egui_texture_from_wgpu_texture(
                    &self.device,
                    &view,
                    wgpu::FilterMode::Linear,
                    preview.texture_id,
                );
                preview.image = image;
            }
            None => {
                let texture_id = self.egui_renderer.register_native_texture(
                    &self.device,
                    &view,
                    wgpu::FilterMode::Linear,
                );
                self.preview = Some(Preview { image, texture_id });
            }
        }
        Ok(())
    }

    /// Applies the node files read and parsed since the last time, added,
    /// changed or removed on disk, and records whether the folder could be
    /// watched as the `NodeFolder` status. What `ReloadNodeFiles` does on the
    /// Main lane, once the slow part is done.
    pub fn apply_node_file_changes(
        &mut self,
        changes: Vec<NodeFileChange>,
        watch_failure: Option<Error>,
    ) {
        self.errors
            .set_status_from(StatusKey::NodeFolder, watch_failure.map_or(Ok(()), Err));
        if changes.is_empty() {
            return;
        }
        // A file that loads with warnings keeps them as its status, as one
        // that does not load keeps its error.
        for change in &changes {
            let (id, problem) = match change {
                NodeFileChange::Upsert {
                    definition,
                    warnings,
                } => (
                    &definition.id,
                    Error::merged(
                        format!("the node '{}' loaded with warnings", definition.id.name),
                        warnings.clone(),
                    ),
                ),
                NodeFileChange::Remove(id) => (id, None),
                NodeFileChange::Invalid { id, error } => (id, Some(error.clone())),
            };
            let key = StatusKey::NodeFile(id.clone());
            match problem {
                Some(problem) => self.errors.set_status(key, problem, None),
                None => self.errors.clear_status(&key),
            }
        }
        // An edited shader may have dropped an input some wire was plugged
        // into, or brought one back. It reaches the preview through the
        // library revision in the compile key.
        if apply_node_file_changes(&mut self.nodes_lib, changes)
            && let Err(error) = self.document.reconcile_with_library(&self.nodes_lib)
        {
            self.errors.report(error, None);
        }
    }

    /// Everything the compiled function depends on. Moving a node is not in
    /// it, so a drag does not recompile.
    pub(super) fn compile_key(&self) -> CompileKey {
        CompileKey {
            topology_revision: self.document.topology_key(),
            payload_key: self.document.compilation_payload_key(),
            preview_root: self.node_graph.preview_root(&self.document),
            library_revision: self.nodes_lib.revision(),
            pretend_failure: FAULT_COMPILE.is_on(),
        }
    }
}

/// The preview as `preview.screenshot` reads it: frames read back from
/// the GPU and PNG-encoded by a task.
pub(super) struct RuntimePreview<'a> {
    pub runtime: &'a mut Runtime,
    pub blackboard: &'a Blackboard,
    pub preview: Option<&'a Preview>,
}

impl PreviewSource for RuntimePreview<'_> {
    fn has_preview(&self) -> bool {
        self.preview.is_some()
    }

    fn last_frame(&mut self) -> Result<GraphPng> {
        let Some(preview) = self.preview else {
            return Err(user_error!("nothing has been rendered yet"));
        };
        Ok(GraphPng::LastFrame(
            self.runtime.submit_image_readback(&preview.image)?,
        ))
    }

    fn blackboard(&self) -> Blackboard {
        self.blackboard.clone()
    }
}

/// What the runtime's function was compiled from - see `EditorState::compile_key`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct CompileKey {
    topology_revision: u64,
    /// A switcher's scenes and transition live in its payload, so they change
    /// what compiles just as a wire does.
    payload_key: u64,
    preview_root: Option<NodeId>,
    library_revision: u64,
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
                self.library_revision != previous.library_revision,
                "the nodes library",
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
