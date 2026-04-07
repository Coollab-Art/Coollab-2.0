// See `Switcher Node Architecture.md`

use crate::prelude::*;
use crate::runtime_graph::RuntimeGraph;
use variables::prelude::*;

#[derive(Debug)]
pub struct RtnSwitcher {
    label: String,
    subgraphs: Vec<RuntimeGraph>,
    active_subgraph_variable_id: VariableId,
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
        })
    }

    fn active_subgraph_index(&self, variables: &dyn VariableStore) -> usize {
        let Some(NamedVariable {
            variable: Variable::Int(int_data, _),
            ..
        }) = variables.get(&self.active_subgraph_variable_id)
        else {
            // TODO log an error
            return 0;
        };

        // Wrap index if out of bounds
        let index = int_data.0.rem_euclid(self.subgraphs.len().max(1) as i32);
        index as usize
    }
}

impl RuntimeNode for RtnSwitcher {
    fn label(&self) -> &str {
        &self.label // TODO should store an Option<String>, and fallback to "Switcher" here. This avoids storing the "Switcher" string unnecessarily
    }

    fn preload(&mut self, image_library: &mut ImageLibrary) {
        for subgraph in &mut self.subgraphs {
            subgraph.preload(image_library);
        }
    }

    fn kind(&self) -> NodeKind {
        NodeKind::Gpu
    }

    fn version(&self, _ctx: &VersionContext) -> Result<NodeVersion> {
        // Always re-render the active subgraph for now.
        // TODO: optimize by hashing active_subgraph_index + active scene's output version. (NB: it's more complicated than that, we could replace the scene 3 with another scene. See Obsidian "Image Switcher" page)
        Ok(NodeVersion::AlwaysChanges)
    }

    fn execute(&mut self, ctx: &mut ExecutionContext) -> Result<RuntimeData> {
        if self.subgraphs.is_empty() {
            return Ok(RuntimeData::Image(
                ctx.image_library.get_flat_color(0., 0., 0., 0.),
            ));
        }

        let index = self.active_subgraph_index(ctx.variables);
        let subgraph = &mut self.subgraphs[index];

        subgraph.execute(&mut ctx.shared_context())?;

        subgraph
            .output_data()
            .ok_or_else(|| "Switcher subgraph has no output".into())
    }
}
