// See `Switcher Node Architecture.md`

use runtime_desc::prelude::*;
use variables::prelude::*;

pub struct SwitcherState {
    pub scenes: Vec<SceneState>,
    pub active_subgraph_variable_id: VariableId,
    pub reset_time_on_scene_change_variable_id: VariableId,
}

pub struct SceneState {
    pub name: String,
    /// Path used to compile this scene (e.g. "2D/Test ISF/coco_lasers"), for project save/restore.
    pub node_path: String,
    pub graph_desc: RuntimeGraphDesc,
    /// Variables declared by this scene's subgraph (for Blackboard registration).
    pub variables: Vec<(VariableId, NamedVariable)>,
}

impl SwitcherState {
    pub fn new() -> Self {
        Self {
            scenes: Vec::new(),
            active_subgraph_variable_id: VariableId("/Switcher/active_scene".to_owned()),
            reset_time_on_scene_change_variable_id: VariableId(
                "/Switcher/reset_time_on_scene_change".to_owned(),
            ),
        }
    }

    pub fn add_scene(&mut self, name: String, node_path: String, graph_desc: RuntimeGraphDesc, variables: Vec<(VariableId, NamedVariable)>) {
        self.scenes.push(SceneState {
            name,
            node_path,
            graph_desc,
            variables,
        });
    }

    pub fn remove_scene(&mut self, index: usize) {
        if index < self.scenes.len() {
            self.scenes.remove(index);
        }
    }

    /// Build the top-level RuntimeGraphDesc containing a single Switcher node.
    pub fn build_runtime_graph_desc(&self) -> RuntimeGraphDesc {
        let mut graph_desc = RuntimeGraphDesc::default();

        let subgraphs: Vec<RuntimeGraphDesc> = self
            .scenes
            .iter()
            .map(|scene| scene.graph_desc.clone())
            .collect();

        let variables_per_subgraph: Vec<Vec<VariableId>> = self
            .scenes
            .iter()
            .map(|scene| scene.variables.iter().map(|(id, _)| id.clone()).collect())
            .collect();

        let switcher_desc = RtnSwitcherDesc {
            label: Some("Switcher".to_owned()),
            subgraphs,
            active_subgraph_variable_id: self.active_subgraph_variable_id.clone(),
            variables_per_subgraph,
            reset_time_on_scene_change_variable_id: self
                .reset_time_on_scene_change_variable_id
                .clone(),
        };

        let switcher_node_id = graph_desc.add_node(RuntimeNodeDesc::Switcher(switcher_desc));
        graph_desc.set_output_node_index(switcher_node_id);
        graph_desc
    }

    /// Build the Int variable that controls which subgraph is active.
    pub fn build_active_subgraph_variable(&self) -> NamedVariable {
        NamedVariable {
            name: "Active Scene".to_owned(),
            variable: Variable::Int(
                IntData(0),
                IntMetadata {
                    default: 0,
                    min: Some(0),
                    max: Some(self.scenes.len().saturating_sub(1) as i32),
                    steps: Some(1),
                },
            ),
        }
    }

    /// Register all variables in the blackboard and set the runtime graph.
    pub fn apply_to_runtime(
        &self,
        runtime: &std::sync::Arc<std::sync::Mutex<runtime::Runtime>>,
        blackboard: &std::sync::Arc<std::sync::Mutex<Blackboard>>,
    ) -> Result<(), String> {
        let graph_desc = self.build_runtime_graph_desc();

        // Update Blackboard variables (fast), then release the lock before the slow
        // set_runtime_graph() call so the UI and render threads aren't blocked.
        // See `Lock Contention and Image Preloading.md`.
        {
            let mut blackboard = blackboard.lock().unwrap_or_else(|e| e.into_inner());

            // Preserve system variables, clear the rest
            blackboard.clear_non_system_variables();

            // Register active subgraph variable
            let active_var = self.build_active_subgraph_variable();
            if blackboard.get(&self.active_subgraph_variable_id).is_none() {
                blackboard.register(self.active_subgraph_variable_id.clone(), active_var);
            }

            // Register reset_time_on_scene_change variable
            if blackboard
                .get(&self.reset_time_on_scene_change_variable_id)
                .is_none()
            {
                blackboard.register(
                    self.reset_time_on_scene_change_variable_id.clone(),
                    NamedVariable {
                        name: "Reset Time on Scene Change".to_owned(),
                        variable: Variable::Bool(
                            BoolData(true),
                            BoolMetadata {
                                default: true,
                                identity: None,
                            },
                        ),
                    },
                );
            }

            // Register variables from all scenes
            for scene in &self.scenes {
                for (id, variable) in &scene.variables {
                    if blackboard.get(id).is_some() {
                        continue; // Shared variable or already registered
                    }
                    blackboard.register(id.clone(), variable.clone());
                }
            }
        }

        let mut runtime = runtime.lock().unwrap_or_else(|e| e.into_inner());
        runtime
            .set_runtime_graph(&graph_desc)
            .map_err(|e| e.to_string())
    }
}
