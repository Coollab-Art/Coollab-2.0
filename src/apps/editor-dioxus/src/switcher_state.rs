// See `54-Switcher Node.md`

use compiler::gpu_helpers::compile_switcher;
use variables::prelude::*;

pub struct SwitcherState {
    pub scenes: Vec<SceneState>,
    /// Post-process layers applied on top of the entire switcher output.
    pub post_layers: Vec<LayerState>,
    pub active_subgraph_variable_id: VariableId,
    pub reset_time_on_scene_change_variable_id: VariableId,
}

pub struct SceneState {
    pub name: String,
    pub layers: Vec<LayerState>,
}

pub struct LayerState {
    pub name: String,
    /// Path used to compile this layer (e.g. "2D/Test ISF/coco_lasers.fs"), for project save/restore.
    pub node_path: String,
}

impl SwitcherState {
    pub fn new() -> Self {
        Self {
            scenes: Vec::new(),
            post_layers: Vec::new(),
            active_subgraph_variable_id: VariableId("/Switcher/active_scene".to_owned()),
            reset_time_on_scene_change_variable_id: VariableId(
                "/Switcher/reset_time_on_scene_change".to_owned(),
            ),
        }
    }

    /// Add a new scene with a single base layer.
    pub fn add_scene(&mut self, name: String, node_path: String) {
        self.scenes.push(SceneState {
            name: name.clone(),
            layers: vec![LayerState { name, node_path }],
        });
    }

    /// Add a post-process layer on top of an existing scene.
    pub fn add_layer_to_scene(&mut self, scene_index: usize, layer: LayerState) {
        if let Some(scene) = self.scenes.get_mut(scene_index) {
            scene.layers.push(layer);
        }
    }

    /// Add a post-process layer on top of the entire switcher output.
    pub fn add_post_layer(&mut self, layer: LayerState) {
        self.post_layers.push(layer);
    }

    pub fn remove_scene(&mut self, index: usize) {
        if index < self.scenes.len() {
            self.scenes.remove(index);
        }
    }

    pub fn remove_layer(&mut self, scene_index: usize, layer_index: usize) {
        if let Some(scene) = self.scenes.get_mut(scene_index) {
            if layer_index < scene.layers.len() {
                scene.layers.remove(layer_index);
            }
            // If removing the last layer, remove the scene
            if scene.layers.is_empty() {
                self.scenes.remove(scene_index);
            }
        }
    }

    pub fn remove_post_layer(&mut self, layer_index: usize) {
        if layer_index < self.post_layers.len() {
            self.post_layers.remove(layer_index);
        }
    }

    /// Build the compiler source description from the current UI state.
    fn switcher_source(&self) -> compile_switcher::SwitcherSource {
        compile_switcher::SwitcherSource {
            scenes: self
                .scenes
                .iter()
                .map(|scene| compile_switcher::Scene {
                    name: scene.name.clone(),
                    layers: scene
                        .layers
                        .iter()
                        .map(|layer| compile_switcher::Layer {
                            name: layer.name.clone(),
                            node_path: layer.node_path.clone(),
                        })
                        .collect(),
                })
                .collect(),
            post_layers: self
                .post_layers
                .iter()
                .map(|layer| compile_switcher::Layer {
                    name: layer.name.clone(),
                    node_path: layer.node_path.clone(),
                })
                .collect(),
            active_subgraph_variable_id: self.active_subgraph_variable_id.clone(),
            reset_time_on_scene_change_variable_id: self
                .reset_time_on_scene_change_variable_id
                .clone(),
        }
    }

    /// Build the Int variable that controls which subgraph is active.
    pub fn build_active_subgraph_variable(&self) -> NamedVariable {
        NamedVariable {
            name: "Active Scene".to_owned(),
            variable: ValueWithMetadata::Int(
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
        let nodes_base = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("res/Nodes");
        let compiled = compile_switcher::compile_switcher(&self.switcher_source(), &nodes_base)
            .map_err(|error| error.to_string())?;

        // Update Blackboard variables (fast), then release the lock before the slow
        // set_rt_function() call so the UI and render threads aren't blocked.
        // We snapshot it for preload (which resolves variable-driven inputs).
        // See `60-Lock Contention and Image Preloading.md`.
        let blackboard_snapshot = {
            let mut blackboard = blackboard.lock().unwrap_or_else(|e| e.into_inner());

            // Preserve system variables, clear the rest
            blackboard.clear_non_system_variables();

            // Register the system variables (Date, global_time_speed) on first build;
            // clear_non_system_variables() preserves them on later rebuilds.
            if blackboard
                .get(&VariableId("/Exposed/global_time_speed".to_owned()))
                .is_none()
            {
                runtime::register_system_variables(&mut *blackboard);
            }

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
                        variable: ValueWithMetadata::Bool(
                            BoolData(true),
                            BoolMetadata {
                                default: true,
                                identity: None,
                            },
                        ),
                    },
                );
            }

            // Register variables from compilation
            for (id, variable) in &compiled.variables {
                if blackboard.get(id).is_some() {
                    continue; // Shared variable or already registered
                }
                blackboard.register(id.clone(), variable.clone());
            }

            blackboard.clone()
        };

        let mut runtime = runtime.lock().unwrap_or_else(|e| e.into_inner());
        runtime
            .set_rt_function(&compiled.graph_desc, &blackboard_snapshot)
            .map_err(|e| e.to_string())
    }
}
