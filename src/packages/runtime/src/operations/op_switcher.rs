// See `54-Switcher Node.md`

use crate::graph::RtFunction;
use crate::prelude::*;
use values::prelude::*;
use variables::prelude::*;

/// See `54-Switcher Node.md`. Each scene is an alternative sub-sequence; only the
/// active one runs.
#[derive(Debug, Clone)]
pub struct OpSwitcherDesc {
    pub label: Option<String>,
    pub scenes: Vec<RtFunctionDesc>,
    pub active_subgraph_variable_id: VariableId,
    /// Bool variable controlling whether Time/FrameIndex reset on scene change.
    pub reset_time_on_scene_change_variable_id: VariableId,
}

impl OpSwitcherDesc {
    /// No input pins - a control-flow node that reads its selector variable
    /// ambiently and mutates per-scene variables in `on_before_frame` (impure;
    /// see `version()`).
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        vec![]
    }
}

/// Runtime materialization of `OpSwitcherDesc`. Owns one `RtFunction` per
/// scene and forwards execution to whichever subgraph is currently selected
/// via the active-subgraph variable. Resets Time/FrameIndex on scene change.
#[derive(Debug)]
pub struct OpSwitcher {
    label: String,
    subgraphs: Vec<RtFunction>,
    active_subgraph_variable_id: VariableId,
    /// Each scene's own variables, so a scene change can reset its
    /// Time/FrameIndex. Derived from the scene descs - a compilation unit
    /// declares its variables, so nobody has to keep a parallel list in sync.
    variables_per_subgraph: Vec<Vec<VariableId>>,
    reset_time_on_scene_change_variable_id: VariableId,
    previous_active_index: Option<usize>,
}

impl OpSwitcher {
    pub fn new(wgpu: &WgpuContext, desc: &OpSwitcherDesc) -> Result<Self> {
        let mut subgraphs = Vec::with_capacity(desc.scenes.len());
        for scene_desc in &desc.scenes {
            subgraphs.push(RtFunction::new(wgpu, scene_desc)?);
        }
        Ok(Self {
            label: desc.label.clone().unwrap_or_else(|| "Switcher".to_owned()),
            subgraphs,
            active_subgraph_variable_id: desc.active_subgraph_variable_id.clone(),
            variables_per_subgraph: desc
                .scenes
                .iter()
                .map(|scene| {
                    scene
                        .all_variables()
                        .into_iter()
                        .map(|(id, _)| id.clone())
                        .collect()
                })
                .collect(),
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
                ValueWithMetadata::Time(value, _) => {
                    value.reset();
                }
                ValueWithMetadata::FrameIndex(value, _) => {
                    value.reset();
                }
                _ => {}
            }
        }
    }
}

impl Operation for OpSwitcher {
    fn label(&self) -> &str {
        &self.label // TODO(Switcher) should store an Option<String>, and fallback to "Switcher" here. This avoids storing the "Switcher" string unnecessarily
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

    fn kind(&self) -> OpKind {
        OpKind::Gpu
    }

    fn version(&self, _ctx: &ResolveContext) -> Result<OpVersion> {
        // Always re-render the active subgraph for now.
        // TODO(Switcher): optimize by hashing active_subgraph_index + active scene's output version. (NB: it's more complicated than that, we could replace the scene 3 with another scene. See Obsidian "Image Switcher" page) (cf same todo in op_subgraph)
        Ok(OpVersion::AlwaysChanges)
    }

    fn execute(&mut self, ctx: &mut GpuContext) -> Result<Vec<Data>> {
        if self.subgraphs.is_empty() {
            // A switcher with nothing to switch between still owes its consumer an
            // image, so it makes a transparent one - which needs a size, and a
            // graph producing a value has none.
            let render_size = ctx
                .render_size
                .ok_or("An empty switcher has no scene to take a size from, and this graph produces a value rather than an image, so it has no render size either. Give the switcher a scene.")?;
            return Ok(vec![Data::Image(ctx.flat_colors.get(
                0.,
                0.,
                0.,
                0.,
                render_size,
            ))]);
        }

        let index = self.active_subgraph_index(ctx.variables);
        let subgraph = &mut self.subgraphs[index];

        // Switcher's scene subgraphs are generators (no parent inputs).
        subgraph.execute(&[], &mut ctx.shared_context())?;

        let data = subgraph
            .output_data()
            .ok_or("Switcher subgraph has no output")?;
        Ok(vec![data])
    }
}
