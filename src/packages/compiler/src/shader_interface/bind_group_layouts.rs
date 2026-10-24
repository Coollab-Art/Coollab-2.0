//! Assembles a shader's reflected bind-group layouts into IR nodes and tracks
//! their bind groups. Layout-driven, not shader-specific: it works off named
//! `BindGroupLayout`s (produced by `reflect_bind_group_layouts` or any other
//! source), so it carries no GLSL/naga knowledge. See
//! `115-Bind Groups and Layouts as IR Nodes.md`.

use super::bind_group_layout::BindGroupLayout;
use crate::data_graph::GraphBuilder;
use crate::ir::{DtnBindGroup, DtnBindGroupLayout, DtnComputePipeline, DtnRenderPipeline};
use crate::pin::{OutputPin, TypedAtConstruction};
use runtime::operations::prelude::{BindGroupLayoutDesc, DtyBindGroup, DtyBindGroupLayout};
use utils::{Result, internal_error, list_by_similarity};

/// A shader's bind-group interface as added `DtnBindGroupLayout` nodes (one per
/// non-empty group index; an empty group has no layout node, no bind group, and
/// no pipeline link). The single source both the pipeline
/// (`connect_to_render_pipeline` / `connect_to_compute_pipeline`) and the bind
/// groups (`build_bind_group`) draw from, so a bind group and the pipeline
/// linking against it share the *same* layout node by identity. Tracks which
/// groups got a bind group; `verify_all_bind_groups_created` catches a
/// non-empty group the frontend forgot to fill - including one handed off via
/// `delegate_group_to_caller`, which counts as satisfied.
/// See `115-Bind Groups and Layouts as IR Nodes.md`.
pub struct BindGroupLayouts {
    /// One slot per `@group(N)`; `None` for an empty group.
    layout_nodes: Vec<Option<GroupLayout>>,
    /// Parallel to `layout_nodes`; set by `build_bind_group`.
    built: Vec<bool>,
}

struct GroupLayout {
    layout: BindGroupLayout,
    node: OutputPin<DtyBindGroupLayout>,
}

impl BindGroupLayouts {
    /// Add one `DtnBindGroupLayout` node per non-empty reflected layout (dense,
    /// group-index ordered; an empty layout yields a `None` slot) and return
    /// the tracker.
    pub fn add_to_graph(
        graph: &mut impl GraphBuilder,
        layouts: Vec<BindGroupLayout>,
        label_prefix: &str,
    ) -> Self {
        let layout_nodes: Vec<_> = layouts
            .into_iter()
            .enumerate()
            .map(|(group_index, layout)| {
                if layout.entries.is_empty() {
                    return None;
                }
                let node = graph.add_node(DtnBindGroupLayout {
                    label: Some(format!("{label_prefix} group {group_index} layout")),
                    // The names stay behind in `layout`; the IR node gets the
                    // runtime's name-free form.
                    layout: BindGroupLayoutDesc {
                        entries: layout.entries.iter().map(|entry| entry.entry).collect(),
                    },
                });
                Some(GroupLayout { layout, node })
            })
            .collect();
        Self {
            built: vec![false; layout_nodes.len()],
            layout_nodes,
        }
    }

    /// Connect every non-empty group's layout into the pipeline at its group
    /// index (an empty group needs no link).
    pub fn connect_to_render_pipeline(&self, pipeline: &mut DtnRenderPipeline) {
        for (group_index, node) in self.layout_pins() {
            pipeline.add_bind_group_layout(group_index, node);
        }
    }

    /// The compute twin of `connect_to_render_pipeline`.
    pub fn connect_to_compute_pipeline(&self, pipeline: &mut DtnComputePipeline) {
        for (group_index, node) in self.layout_pins() {
            pipeline.add_bind_group_layout(group_index, node);
        }
    }

    fn layout_pins(&self) -> impl Iterator<Item = (u32, OutputPin<DtyBindGroupLayout>)> {
        self.layout_nodes
            .iter()
            .enumerate()
            .filter_map(|(group_index, slot)| {
                slot.as_ref()
                    .map(|group_layout| (group_index as u32, group_layout.node))
            })
    }

    /// Whether the shader declares any binding in this group.
    pub fn has_group(&self, group_index: u32) -> bool {
        matches!(self.layout_nodes.get(group_index as usize), Some(Some(_)))
    }

    /// Hand a group's layout node to a caller that builds that group's bind
    /// group itself - `DtnComputePass` does, for the groups holding the storage
    /// textures it allocates. Marks the group satisfied, so
    /// `verify_all_bind_groups_created` keeps meaning "nothing was forgotten".
    pub fn delegate_group_to_caller(
        &mut self,
        group_index: u32,
    ) -> Option<OutputPin<DtyBindGroupLayout>> {
        let slot = self.layout_nodes.get(group_index as usize)?.as_ref()?;
        self.built[group_index as usize] = true;
        Some(slot.node)
    }

    /// Add the `DtnBindGroup` for one group index, on that group's shared layout
    /// node, returning the `(group_index, producer)` pair
    /// `DtnRenderPass::add_bind_group` takes - so a caller states the index once.
    /// Each entry is `(binding_name, producer)`; the `Vec`'s order is
    /// irrelevant - this is where each shader-side name resolves to its binding
    /// number (the only place names exist; the IR carries numbers).
    /// Errs if the shader declares no binding in `group_index`, no binding with
    /// an entry's name, or a binding no entry fills.
    pub fn build_bind_group(
        &mut self,
        graph: &mut impl GraphBuilder,
        group_index: u32,
        label: Option<String>,
        entries: Vec<(String, OutputPin<TypedAtConstruction>)>,
    ) -> Result<(u32, OutputPin<DtyBindGroup>)> {
        let Some(Some(group_layout)) = self.layout_nodes.get(group_index as usize) else {
            return Err(internal_error!(
                "cannot build a bind group for group {group_index}: the shader declares no binding there"
            ));
        };
        self.built[group_index as usize] = true;
        let mut bind_group = DtnBindGroup::new();
        bind_group.label = label;
        bind_group.layout.connect(group_layout.node);
        let declared = &group_layout.layout.entries;
        for (binding_name, producer) in entries {
            let Some(layout_entry) = declared.iter().find(|entry| entry.name == binding_name)
            else {
                return Err(internal_error!(
                    "group {group_index} declares no binding named '{binding_name}'. It declares: {}",
                    list_by_similarity(
                        &binding_name,
                        declared.iter().map(|entry| entry.name.as_str())
                    )
                ));
            };
            bind_group.add_entry(layout_entry.entry.binding, binding_name, producer);
        }
        // Name-based twin of codegen's number-based coverage check, so the
        // frontend error can say which *binding name* went unfilled.
        for layout_entry in declared {
            if !bind_group
                .entries
                .iter()
                .any(|entry| entry.binding == layout_entry.entry.binding)
            {
                // TODO(Error) An ISF or Shadertoy source that declares its own
                // uniform block (`uniform Name { ... };`) reaches this, and is
                // offered to report a bug: `strip_unknown_uniforms` zeroes a
                // bare uniform but leaves a block, which still needs a binding.
                // Neutralizing blocks too (its ignored test says how) makes
                // this unreachable from a user's shader.
                return Err(internal_error!(
                    "the shader declares binding '{}' in group {group_index} but no entry was supplied for it",
                    layout_entry.name
                ));
            }
        }
        Ok((group_index, graph.add_node(bind_group)))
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
            Err(internal_error!(
                "the shader declares bind group(s) {} but no bind group was built for them",
                missing.join(", ")
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::bind_group_layout::BindGroupLayoutEntry;
    use super::*;
    use crate::data_graph::DataGraph;
    use crate::ir::DtnConstant;
    use crate::pin::IntoOutputPin;
    use runtime::operations::wgpu;
    use values::prelude::FloatValue;

    fn non_empty_layout() -> BindGroupLayout {
        BindGroupLayout {
            entries: vec![BindGroupLayoutEntry {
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

    /// An entry filling the `"x"` binding `non_empty_layout` declares.
    /// (`build_bind_group` doesn't kind-check - codegen does - so any producer
    /// serves.)
    fn entry_x(graph: &mut DataGraph) -> (String, OutputPin<TypedAtConstruction>) {
        (
            "x".to_owned(),
            graph
                .add_node(DtnConstant::new(FloatValue(0.0)))
                .into_output_pin(),
        )
    }

    /// Two non-empty groups (0 and 1); group 2 doesn't exist.
    fn two_groups(graph: &mut DataGraph) -> BindGroupLayouts {
        BindGroupLayouts::add_to_graph(graph, vec![non_empty_layout(), non_empty_layout()], "test")
    }

    #[test]
    fn build_bind_group_for_an_undeclared_group_errors() {
        let mut graph = DataGraph::new();
        let mut layouts = two_groups(&mut graph);
        assert!(
            layouts
                .build_bind_group(&mut graph, 2, None, vec![])
                .is_err()
        );
    }

    #[test]
    fn verify_errs_until_every_group_got_a_bind_group() {
        let mut graph = DataGraph::new();
        let mut layouts = two_groups(&mut graph);
        assert!(layouts.verify_all_bind_groups_created().is_err());
        let entry = entry_x(&mut graph);
        layouts
            .build_bind_group(&mut graph, 0, None, vec![entry])
            .unwrap();
        assert!(layouts.verify_all_bind_groups_created().is_err()); // group 1 still unbuilt
        let entry = entry_x(&mut graph);
        layouts
            .build_bind_group(&mut graph, 1, None, vec![entry])
            .unwrap();
        assert!(layouts.verify_all_bind_groups_created().is_ok());
    }

    /// Name resolution lives here: an entry name the group doesn't declare
    /// errors (listing the declared names), and a declared binding left without
    /// an entry errors too.
    #[test]
    fn build_bind_group_resolves_entry_names_against_the_layout() {
        let mut graph = DataGraph::new();
        let mut layouts = two_groups(&mut graph);
        let (_, producer) = entry_x(&mut graph);
        assert!(
            layouts
                .build_bind_group(&mut graph, 0, None, vec![("typo".to_owned(), producer)])
                .is_err()
        );
        // The shader declares "x" but no entry fills it.
        assert!(
            layouts
                .build_bind_group(&mut graph, 0, None, vec![])
                .is_err()
        );
    }

    /// An empty group is a `None` hole: no layout node, `has_group` is false,
    /// building a bind group there errors, and verify needs nothing for it.
    #[test]
    fn empty_group_is_a_hole_needing_no_bind_group() {
        let mut graph = DataGraph::new();
        // Gap layout: groups 0 and 2 have bindings, group 1 is empty.
        let mut layouts = BindGroupLayouts::add_to_graph(
            &mut graph,
            vec![
                non_empty_layout(),
                BindGroupLayout::default(),
                non_empty_layout(),
            ],
            "test",
        );
        assert!(layouts.has_group(0));
        assert!(!layouts.has_group(1));
        assert!(layouts.has_group(2));
        {
            // The pipeline gets a layout pin at groups 0 and 2 (pins named after
            // their group), none at the hole.
            let mut pipeline = DtnRenderPipeline::new();
            layouts.connect_to_render_pipeline(&mut pipeline);
            use crate::data_graph::DataNode;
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
        let entry = entry_x(&mut graph);
        layouts
            .build_bind_group(&mut graph, 0, None, vec![entry])
            .unwrap();
        let entry = entry_x(&mut graph);
        layouts
            .build_bind_group(&mut graph, 2, None, vec![entry])
            .unwrap();
        assert!(layouts.verify_all_bind_groups_created().is_ok());
    }
}
