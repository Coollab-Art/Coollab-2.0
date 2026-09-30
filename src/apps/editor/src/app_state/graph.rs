//! Keeping the preview in step with the document: recompiling when what the
//! compiled function depends on changes, and rendering one frame of it.

use super::{AppState, encode_png};
use crate::command::PreviewSource;
use crate::document::{NodeId, input_id, instance_label};
use crate::nodes_library::nodes_lib_apply_events;
use crate::preview::Preview;
use compiler::variable_id_of_unwired_pin;
use compiler_frontend::nodeslib::switcher_definition_id;
use compiler_frontend::ui_graph::build_data_graph;
use egui_noodle::InPin;
use runtime::{Runtime, register_system_variables};
use utils::{ImageSize, Result};
use values::prelude::{IntValue, ValueWithMetadata};
use variables::prelude::{Blackboard, VariableStore};

/// The switcher pin the scene cards drive.
const ACTIVE_SCENE: &str = "active_scene";

impl AppState {
    /// Rebuild the executable graph from what the user authored, and hand it to
    /// the runtime. On failure the runtime keeps the function it already has,
    /// so the preview goes on showing the last good frame.
    pub(super) fn recompile(&mut self) -> Result<()> {
        let Some(root) = self.node_graph.preview_root(&self.document) else {
            return Ok(()); // Nothing selected to preview.
        };
        let ui_graph = self.document.to_ui_graph(root)?;
        let graph = build_data_graph(&ui_graph, &self.nodes_lib)?;
        let desc = compiler::compile(Box::new(graph))?;
        self.runtime.set_rt_function(&desc)?;

        // Seed the blackboard from the freshly declared variables. The desc is
        // not kept: from here the runtime owns the function and the blackboard
        // owns the variables.
        let mut blackboard = Blackboard::default();
        register_system_variables(&mut blackboard);
        for (id, variable) in desc.all_variables() {
            blackboard.register(id.clone(), variable.clone());
        }
        // Carry over what the user had already set, for every variable that
        // still exists. Only as stable as the ids are - two nodes swapping
        // labels would swap values - see [[Node Identity]].
        blackboard.restore_values_from(&self.blackboard);
        self.blackboard = blackboard;
        Ok(())
    }

    /// Push what the document says into the variables the graph reads it as.
    ///
    /// A switcher's live scene is authored on the node (a card the user clicks)
    /// but *read* through its `active_scene` pin, which the frontend plugs with
    /// a blackboard variable when the user wires nothing into it, so the two
    /// have to be kept in step. A pin the user *did* wire is the graph's to
    /// drive, and the cards stop steering it.
    ///
    // TODO(Variables) this exists only because variables are not part of the
    // document. Once they are, a card click edits the variable and there is
    // nothing to synchronise. See [[Variable]].
    fn push_authored_values_into_variables(&mut self) {
        for (id, node) in self.document.graph().nodes() {
            let Some(switcher) = node.payload.switcher() else {
                continue;
            };
            let pin = InPin {
                node: id,
                input: input_id(ACTIVE_SCENE),
            };
            if self.document.graph().sources_of(pin).next().is_some() {
                continue;
            }
            // The pin's *label* is what the id is derived from, so it is read
            // off the node rather than assumed to equal the pin's name.
            let Some(label) = node
                .payload
                .input_pins()
                .iter()
                .find(|pin| pin.name() == ACTIVE_SCENE)
                .map(|pin| pin.label().to_owned())
            else {
                continue;
            };
            let variable = variable_id_of_unwired_pin(
                &instance_label(&switcher_definition_id(), id),
                &label,
                ACTIVE_SCENE,
            );
            if let Some(named_variable) = self.blackboard.get_mut(&variable)
                && let ValueWithMetadata::Int(value, _) = &mut named_variable.value
            {
                *value = IntValue(switcher.active_index as i64);
            }
        }
    }

    /// Render one frame of the graph and bind it into egui.
    pub(super) fn render_preview(&mut self) -> Result<()> {
        let Some(render_size) = self.preview_size else {
            return Ok(()); // The Preview tab hasn't been laid out yet.
        };
        self.push_authored_values_into_variables();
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

    /// Pick up node files added, changed or removed on disk.
    // TODO(Editor) polls every frame. It belongs on a low-priority background
    // task once the Task system exists.
    pub(super) fn poll_node_files(&mut self) {
        if let Err(error) = self.node_watcher.poll() {
            tracing::error!("Node watcher poll failed: {error}");
            return;
        }
        let changed = nodes_lib_apply_events(&mut self.node_watcher, &mut self.nodes_lib);
        // An edited shader may have dropped an input some wire was plugged
        // into. It reaches the preview through the library revision in the
        // compile key.
        if changed {
            self.document.reconcile_with_library(&self.nodes_lib);
        }
    }

    /// Everything the compiled function depends on. Moving a node is not in
    /// it, so a drag does not recompile.
    pub(super) fn compile_key(&self) -> CompileKey {
        CompileKey {
            topology_revision: self.document.graph().topology_revision(),
            payload_key: self.document.compilation_payload_key(),
            preview_root: self.node_graph.preview_root(&self.document),
            library_revision: self.nodes_lib.revision(),
        }
    }
}

/// The preview as `preview.screenshot` reads it: frames read back from
/// the GPU and PNG-encoded.
pub(super) struct RuntimePreview<'a> {
    pub runtime: &'a mut Runtime,
    pub blackboard: &'a Blackboard,
    pub preview: Option<&'a Preview>,
}

impl PreviewSource for RuntimePreview<'_> {
    fn has_preview(&self) -> bool {
        self.preview.is_some()
    }

    fn last_frame_png(&mut self) -> Result<Vec<u8>> {
        let Some(preview) = self.preview else {
            return Err("nothing has been rendered yet".into());
        };
        encode_png(&self.runtime.to_cpu_image_rgba8(&preview.image)?)
    }

    /// Time is not stepped: the frame shows the same instant as the one the
    /// preview just rendered.
    fn render_png(&mut self, size: ImageSize) -> Result<Vec<u8>> {
        let image = self.runtime.render(self.blackboard, size)?;
        encode_png(&self.runtime.to_cpu_image_rgba8(&image)?)
    }
}

/// What the runtime's function was compiled from - see `AppState::compile_key`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct CompileKey {
    topology_revision: u64,
    /// A switcher's scenes and transition live in its payload, so they change
    /// what compiles just as a wire does.
    payload_key: u64,
    preview_root: Option<NodeId>,
    library_revision: u64,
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
        ]
        .into_iter()
        .filter_map(|(changed, what)| changed.then_some(what))
        .collect();
        changes.join(", ")
    }
}
