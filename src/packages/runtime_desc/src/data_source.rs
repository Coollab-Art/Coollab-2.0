use crate::resource_id::ResourceIndex;
use crate::runtime_node_id::RuntimeNodeIndex;
use values::prelude::Value;
use variables::prelude::VariableId;

/// Where a node input gets its value from, after lowering.
#[derive(Debug, Clone)]
pub enum DataSource {
    Constant(Value),
    Variable(VariableId),
    NodeOutput(RuntimeNodeIndex),
    PingPongRead {
        resource_index: ResourceIndex,
    },
    // TODO(Runtime) replace with an explicit `FlatColorTexture` Operation (Color -> flat Image)
    // once the `Operation` trait lands (chunk C of `85-IrGraph and OpList.md`). It stays inline for
    // now to avoid writing an old-style RuntimeNode that chunk C would rewrite; most uses are the
    // magenta unwired-pin fallbacks, which chunk B's IR step removes anyway.
    FlatColor {
        r: f32,
        g: f32,
        b: f32,
        a: f32,
    },
    /// A sub-graph pin awaiting its parent-supplied source. The linker rewrites
    /// every one (to `NodeOutput` or `FlatColor`) before the runtime sees the
    /// graph. Removed in chunk B's IR step, which replaces pin wiring entirely.
    InputPin {
        pin_index: usize,
    },
}

impl DataSource {
    pub fn rgba(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self::FlatColor { r, g, b, a }
    }

    /// Pushes the upstream node this source reads, if any, into `deps`. Only
    /// `NodeOutput` references a node; the other variants resolve from ambient
    /// state (literal, blackboard) or graph-owned resources.
    pub fn collect_node_we_depend_on(&self, deps: &mut Vec<RuntimeNodeIndex>) {
        match self {
            DataSource::NodeOutput(index) => deps.push(*index),
            DataSource::Constant(_)
            | DataSource::Variable(_)
            | DataSource::PingPongRead { .. }
            | DataSource::FlatColor { .. }
            | DataSource::InputPin { .. } => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use values::prelude::{PathValue, Value};

    #[test]
    fn only_node_output_contributes_a_dependency() {
        let mut deps = Vec::new();
        DataSource::NodeOutput(RuntimeNodeIndex(7)).collect_node_we_depend_on(&mut deps);
        DataSource::Constant(Value::Path(PathValue::new("x.png")))
            .collect_node_we_depend_on(&mut deps);
        DataSource::Variable(variables::prelude::VariableId("v".to_owned()))
            .collect_node_we_depend_on(&mut deps);
        DataSource::PingPongRead {
            resource_index: ResourceIndex(0),
        }
        .collect_node_we_depend_on(&mut deps);
        DataSource::rgba(1.0, 0.0, 1.0, 1.0).collect_node_we_depend_on(&mut deps);
        DataSource::InputPin { pin_index: 0 }.collect_node_we_depend_on(&mut deps);

        assert_eq!(deps, vec![RuntimeNodeIndex(7)]);
    }
}
