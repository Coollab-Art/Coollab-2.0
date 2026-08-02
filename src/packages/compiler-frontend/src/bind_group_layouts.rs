//! Assembles a shader's reflected bind-group layouts into IR nodes and tracks
//! their bind groups. Layout-driven, not shader-specific: it works off
//! `ir::BindGroupLayout` descs (produced by `glsl::reflect_bind_group_layouts`
//! or any other source), so it carries no GLSL/naga knowledge. See
//! `115-Bind Groups and Layouts as IR Nodes.md`.

use compiler_backend::ir::{
    self, IrnBindGroup, IrnBindGroupLayout, IrnGraph, IrnRenderPipeline, NodeRef, OutputPin,
    TypedAtConstruction,
};
use runtime::operations::prelude::{DtyBindGroup, DtyBindGroupLayout};
use utils::Result;

/// A shader's bind-group interface as added `IrnBindGroupLayout` nodes (one per
/// non-empty group index; an empty group has no layout node, no bind group, and
/// no pipeline link). The single source both the pipeline
/// (`add_to_pipeline`) and the bind groups (`build_bind_group`) draw from,
/// so a bind group and the pipeline linking against it share the *same* layout
/// node by identity. Tracks which groups got a bind group;
/// `verify_all_bind_groups_created` catches a non-empty group the frontend
/// forgot to fill.
/// See `115-Bind Groups and Layouts as IR Nodes.md`.
pub struct BindGroupLayouts {
    /// One slot per `@group(N)`; `None` for an empty group.
    layout_nodes: Vec<Option<NodeRef<DtyBindGroupLayout>>>,
    /// Parallel to `layout_nodes`; set by `build_bind_group`.
    built: Vec<bool>,
}

impl BindGroupLayouts {
    /// Add one `IrnBindGroupLayout` node per non-empty reflected layout (dense,
    /// group-index ordered; an empty layout yields a `None` slot) and return
    /// the tracker.
    pub fn add_to_graph(
        graph: &mut IrnGraph,
        layouts: Vec<ir::BindGroupLayout>,
        label_prefix: &str,
    ) -> Self {
        let layout_nodes: Vec<_> = layouts
            .into_iter()
            .enumerate()
            .map(|(group_index, layout)| {
                if layout.entries.is_empty() {
                    return None;
                }
                Some(graph.add_node(IrnBindGroupLayout {
                    label: Some(format!("{label_prefix} group {group_index} layout")),
                    layout,
                }))
            })
            .collect();
        Self {
            built: vec![false; layout_nodes.len()],
            layout_nodes,
        }
    }

    /// Connect every non-empty group's layout into the pipeline, at its group
    /// index (an empty group needs no link).
    pub fn connect_to_pipeline(&self, pipeline: &mut IrnRenderPipeline) {
        for (group_index, node) in self.layout_nodes.iter().enumerate() {
            if let Some(node) = node {
                pipeline.add_bind_group_layout(group_index as u32, node.output_pin());
            }
        }
    }

    /// Whether the shader declares any binding in this group.
    pub fn has_group(&self, group_index: u32) -> bool {
        matches!(self.layout_nodes.get(group_index as usize), Some(Some(_)))
    }

    /// Add the `IrnBindGroup` for one group index, on that group's shared layout
    /// node, returning the producer to feed `IrnRenderPass::add_bind_group`.
    /// Each entry is `(binding_name, producer)`; the `Vec`'s order is
    /// irrelevant - lowering matches each entry by name against the layout.
    /// Errs if the shader declares no binding in `group_index` (nothing to
    /// build a bind group for).
    pub fn build_bind_group(
        &mut self,
        graph: &mut IrnGraph,
        group_index: u32,
        label: Option<String>,
        entries: Vec<(String, OutputPin<TypedAtConstruction>)>,
    ) -> Result<OutputPin<DtyBindGroup>> {
        let Some(Some(layout_node)) = self.layout_nodes.get(group_index as usize) else {
            return Err(format!(
                "cannot build a bind group for group {group_index}: the shader declares no binding there"
            )
            .into());
        };
        self.built[group_index as usize] = true;
        let mut bind_group = IrnBindGroup::new();
        bind_group.label = label;
        bind_group.layout.connect(*layout_node);
        for (binding_name, producer) in entries {
            bind_group.add_entry(binding_name, producer);
        }
        Ok(graph.add_node(bind_group).output_pin())
    }

    /// Errs listing any non-empty group that never got a bind group - wgpu
    /// requires a bind group at every pipeline-layout slot holding a layout
    /// (`MissingBindGroup` at draw otherwise), and catching it here beats that
    /// device error at frame time. Empty groups (`None` slots) need nothing.
    pub fn verify_all_bind_groups_created(&self) -> Result<()> {
        let missing: Vec<String> = self
            .layout_nodes
            .iter()
            .zip(&self.built)
            .enumerate()
            .filter(|(_, (node, built))| node.is_some() && !**built)
            .map(|(group_index, _)| group_index.to_string())
            .collect();
        if missing.is_empty() {
            Ok(())
        } else {
            Err(format!(
                "the shader declares bind group(s) {} but no bind group was built for them",
                missing.join(", ")
            )
            .into())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use runtime::operations::wgpu;

    fn non_empty_layout() -> ir::BindGroupLayout {
        ir::BindGroupLayout {
            entries: vec![ir::BindGroupLayoutEntry {
                name: "x".to_owned(),
                entry: wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            }],
        }
    }

    /// Two non-empty groups (0 and 1); group 2 doesn't exist.
    fn two_groups(graph: &mut IrnGraph) -> BindGroupLayouts {
        BindGroupLayouts::add_to_graph(graph, vec![non_empty_layout(), non_empty_layout()], "test")
    }

    #[test]
    fn build_bind_group_for_an_undeclared_group_errors() {
        let mut graph = IrnGraph::new();
        let mut layouts = two_groups(&mut graph);
        assert!(
            layouts
                .build_bind_group(&mut graph, 2, None, vec![])
                .is_err()
        );
    }

    #[test]
    fn verify_errs_until_every_group_got_a_bind_group() {
        let mut graph = IrnGraph::new();
        let mut layouts = two_groups(&mut graph);
        assert!(layouts.verify_all_bind_groups_created().is_err());
        layouts
            .build_bind_group(&mut graph, 0, None, vec![])
            .unwrap();
        assert!(layouts.verify_all_bind_groups_created().is_err()); // group 1 still unbuilt
        layouts
            .build_bind_group(&mut graph, 1, None, vec![])
            .unwrap();
        assert!(layouts.verify_all_bind_groups_created().is_ok());
    }

    /// An empty group is a `None` hole: no layout node, `has_group` is false,
    /// building a bind group there errors, and verify needs nothing for it.
    #[test]
    fn empty_group_is_a_hole_needing_no_bind_group() {
        let mut graph = IrnGraph::new();
        // Gap layout: groups 0 and 2 have bindings, group 1 is empty.
        let mut layouts = BindGroupLayouts::add_to_graph(
            &mut graph,
            vec![
                non_empty_layout(),
                ir::BindGroupLayout::default(),
                non_empty_layout(),
            ],
            "test",
        );
        assert!(layouts.has_group(0));
        assert!(!layouts.has_group(1));
        assert!(layouts.has_group(2));
        {
            // The pipeline gets a layout pin at groups 0 and 2, none at the hole.
            let mut pipeline = IrnRenderPipeline::new();
            layouts.connect_to_pipeline(&mut pipeline);
            use compiler_backend::ir::IrNodeView;
            let pin_names: Vec<&str> = pipeline.input_pins().iter().map(|pin| pin.name()).collect();
            assert!(pin_names.contains(&"bind_group_layout_0"));
            assert!(!pin_names.contains(&"bind_group_layout_1"));
            assert!(pin_names.contains(&"bind_group_layout_2"));
        }
        assert!(
            layouts
                .build_bind_group(&mut graph, 1, None, vec![])
                .is_err()
        );
        layouts
            .build_bind_group(&mut graph, 0, None, vec![])
            .unwrap();
        layouts
            .build_bind_group(&mut graph, 2, None, vec![])
            .unwrap();
        assert!(layouts.verify_all_bind_groups_created().is_ok());
    }
}
