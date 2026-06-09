// See `54-Switcher Node.md`

use crate::prelude::*;
use crate::graph::RuntimeGraph;
use values::prelude::*;
use variables::prelude::*;

/// Runtime materialization of `RtnSwitcherDesc`. Owns one `RuntimeGraph` per
/// scene and forwards execution to whichever subgraph is currently selected
/// via the active-subgraph variable. Resets Time/FrameIndex on scene change.
#[derive(Debug)]
pub struct RtnSwitcher {
    label: String,
    subgraphs: Vec<RuntimeGraph>,
    active_subgraph_variable_id: VariableId,
    variables_per_subgraph: Vec<Vec<VariableId>>,
    reset_time_on_scene_change_variable_id: VariableId,
    previous_active_index: Option<usize>,
}

impl RtnSwitcher {
    pub fn new(wgpu: &WgpuContext, desc: &RtnSwitcherDesc) -> Result<Self> {
        let mut subgraphs = Vec::with_capacity(desc.subgraphs.len());
        for subgraph_desc in &desc.subgraphs {
            subgraphs.push(RuntimeGraph::new(wgpu, subgraph_desc)?);
        }
        Ok(Self {
            label: desc.label.clone().unwrap_or_else(|| "Switcher".to_owned()),
            subgraphs,
            active_subgraph_variable_id: desc.active_subgraph_variable_id.clone(),
            variables_per_subgraph: desc.variables_per_subgraph.clone(),
            reset_time_on_scene_change_variable_id: desc
                .reset_time_on_scene_change_variable_id
                .clone(),
            previous_active_index: None,
        })
    }

    fn active_subgraph_index(&self, variables: &dyn VariableStore) -> usize {
        let Some(NamedVariable {
            value: ValueWithMetadata::Int(int_data, _),
            ..
        }) = variables.get(&self.active_subgraph_variable_id)
        else {
            // TODO(Switcher) log an error
            return 0;
        };

        // Wrap index if out of bounds
        let index = int_data.0.rem_euclid(self.subgraphs.len().max(1) as i32);
        index as usize
    }

    fn should_reset_time_on_scene_change(&self, variables: &dyn VariableStore) -> bool {
        matches!(
            variables.get(&self.reset_time_on_scene_change_variable_id),
            Some(NamedVariable {
                value: ValueWithMetadata::Bool(BoolValue(true), _),
                ..
            })
        )
    }

    fn reset_subgraph_variables(&self, subgraph_index: usize, variables: &mut dyn VariableStore) {
        let Some(var_ids) = self.variables_per_subgraph.get(subgraph_index) else {
            return;
        };
        for var_id in var_ids {
            let Some(named_variable) = variables.get_mut(var_id) else {
                continue;
            };
            match &mut named_variable.value {
                ValueWithMetadata::Time(data, _) => {
                    data.reset();
                }
                ValueWithMetadata::FrameIndex(data, _) => {
                    data.reset();
                }
                _ => {}
            }
        }
    }
}

impl RuntimeNode for RtnSwitcher {
    fn label(&self) -> &str {
        &self.label // TODO(Switcher) should store an Option<String>, and fallback to "Switcher" here. This avoids storing the "Switcher" string unnecessarily
    }

    fn preload(&mut self, image_library: &mut ImageLibrary) {
        for subgraph in &mut self.subgraphs {
            subgraph.preload(image_library);
        }
    }

    fn on_before_frame(&mut self, variables: &mut dyn VariableStore) {
        let current_index = self.active_subgraph_index(variables);
        let scene_changed = self.previous_active_index != Some(current_index);

        if scene_changed && self.should_reset_time_on_scene_change(variables) {
            self.reset_subgraph_variables(current_index, variables);
        }

        self.previous_active_index = Some(current_index);

        // Recursively init the active subgraph (for nested Switchers)
        if let Some(subgraph) = self.subgraphs.get_mut(current_index) {
            subgraph.on_before_frame(variables);
        }
    }

    fn kind(&self) -> NodeKind {
        NodeKind::Gpu
    }

    fn version(
        &self,
        _inputs: &[&VersionedData],
        _ctx: &VersionContext,
    ) -> Result<NodeVersion> {
        // Always re-render the active subgraph for now.
        // TODO(Switcher): optimize by hashing active_subgraph_index + active scene's output version. (NB: it's more complicated than that, we could replace the scene 3 with another scene. See Obsidian "Image Switcher" page) (cf same todo in rtn_subgraph)
        Ok(NodeVersion::AlwaysChanges)
    }

    fn execute(
        &mut self,
        _inputs: &[&VersionedData],
        ctx: &mut ExecutionContext,
    ) -> Result<Data> {
        if self.subgraphs.is_empty() {
            return Ok(Data::Image(
                ctx.image_library.get_flat_color(0., 0., 0., 0.),
            ));
        }

        let index = self.active_subgraph_index(ctx.variables);
        let subgraph = &mut self.subgraphs[index];

        // Switcher's scene subgraphs are generators (no parent inputs).
        subgraph.execute(&[], &mut ctx.shared_context())?;

        subgraph
            .output_data()
            .ok_or_else(|| "Switcher subgraph has no output".into())
    }
}
