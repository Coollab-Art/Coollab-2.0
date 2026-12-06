//! Assembles a shader's reflected bind-group layouts into IrNodes, and
//! resolves the resources a pass binds against them. Layout-driven, not
//! shader-specific: it works off named `BindGroupLayout`s (produced by
//! `reflect_bind_group_layouts` or any other source), so it carries no
//! GLSL/naga knowledge. See `115-Bind Groups and Layouts as IR Nodes.md`.

use super::bind_group_layout::BindGroupLayout;
use super::{TextureReads, is_sampled_texture, sampled_storage};
use crate::hir_graph::GraphBuilder;
use crate::ir::{
    BindingSlot, HirBindGroupLayout, HirComputePipeline, HirRenderPipeline, binding_slot,
};
use crate::pin::{OutputPin, TypedAtConstruction};
use runtime::operations::prelude::{
    BindGroupLayoutDesc, BindingAccess, BindingLocation, DtyBindGroupLayout,
};
use slots::MemberPath;
use utils::{Result, internal_error, list_by_similarity};

/// A shader's bind-group interface as added `HirBindGroupLayout` nodes (one per
/// non-empty group index; an empty group has no layout IrNode, no binding, and
/// no pipeline link). The pipeline links them (`connect_to_render_pipeline` /
/// `connect_to_compute_pipeline`) and carries them to the pass, which builds
/// its bind groups on them from the resources `resolve_group_bindings` resolved.
/// See `226-Compute Pins and Pass-Built Bind Groups.md`, and
/// `149-Bind Group Slots on Pins.md` for why names resolve here.
pub struct BindGroupLayouts {
    /// One slot per `@group(N)`; `None` for an empty group.
    layout_nodes: Vec<Option<GroupLayout>>,
}

struct GroupLayout {
    layout: BindGroupLayout,
    node: OutputPin<DtyBindGroupLayout>,
}

impl BindGroupLayouts {
    /// Add one `HirBindGroupLayout` node per non-empty reflected layout (dense,
    /// group-index ordered; an empty layout yields a `None` slot).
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
                let node = graph.add_node(HirBindGroupLayout {
                    label: Some(format!("{label_prefix} group {group_index} layout")),
                    // The names stay behind in `layout`; the IrNode gets the
                    // runtime's name-free form.
                    layout: BindGroupLayoutDesc {
                        entries: layout.entries.iter().map(|entry| entry.entry).collect(),
                    },
                });
                Some(GroupLayout { layout, node })
            })
            .collect();
        Self { layout_nodes }
    }

    /// Connect every non-empty group's layout into the pipeline at its group
    /// index (an empty group needs no link).
    pub fn connect_to_render_pipeline(&self, pipeline: &mut HirRenderPipeline) {
        for (group_index, node) in self.layout_pins() {
            pipeline.add_bind_group_layout(group_index, node);
        }
    }

    /// The compute twin of `connect_to_render_pipeline`.
    pub fn connect_to_compute_pipeline(&self, pipeline: &mut HirComputePipeline) {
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

    /// The resources a pass binds in one group, each entry's shader-side name
    /// resolved to its binding number - the only place names exist; the IR
    /// carries numbers. Each entry is `(binding_name, producer)`; the `Vec`'s
    /// order is irrelevant. Errs if the shader declares no binding in
    /// `group_index`, no binding with an entry's name, or a binding no entry
    /// fills - the name-based twin of codegen's check, which can only say
    /// numbers. Each slot has the access its layout declares, so a binding
    /// the shader writes is an update: a caller that knows its content is
    /// dead marks it `Overwrite` itself. A sampled texture accepts what
    /// `texture_reads` declares for it, and errs when it declares nothing.
    pub fn resolve_group_bindings(
        &self,
        group_index: u32,
        entries: Vec<(String, OutputPin<TypedAtConstruction>)>,
        texture_reads: &TextureReads,
    ) -> Result<Vec<BindingSlot>> {
        let Some(Some(group_layout)) = self.layout_nodes.get(group_index as usize) else {
            return Err(internal_error!(
                "cannot bind resources in group {group_index}: the shader declares no binding there"
            ));
        };
        let declared = &group_layout.layout.entries;
        let mut bindings = Vec::with_capacity(entries.len());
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
            let access = BindingAccess::of(&layout_entry.entry.ty);
            let location = BindingLocation {
                group_index,
                binding_index: layout_entry.entry.binding,
            };
            let mut slot = binding_slot(
                binding_name,
                location,
                access,
                layout_entry.sampling.clone(),
                layout_entry.storage,
                producer,
            );
            slot.length_read = layout_entry.length_read;
            if is_sampled_texture(&layout_entry.entry.ty) {
                let accepts = texture_reads.of(&slot.name)?;
                slot.resource.accepts = vec![(
                    MemberPath::root(),
                    accepts.clone(),
                    sampled_storage(&layout_entry.entry.ty),
                )];
            }
            bindings.push(slot);
        }
        for layout_entry in declared {
            if !bindings
                .iter()
                .any(|binding| binding.location.binding_index == layout_entry.entry.binding)
            {
                // TODO(Error) An ISF or Shadertoy source that declares its own
                // uniform block (`uniform Name { ... };`) reaches this, and is
                // offered to report a bug: `strip_unknown_uniforms` zeroes a
                // bare uniform but leaves a block, which still needs a binding.
                // Neutralizing blocks too (its ignored test says how) makes
                // this unreachable from a user's shader.
                return Err(internal_error!(
                    "the shader declares binding '{}' in group {group_index} but no resource was supplied for it",
                    layout_entry.name
                ));
            }
        }
        Ok(bindings)
    }
}

#[cfg(test)]
mod tests {
    use super::super::bind_group_layout::BindGroupLayoutEntry;
    use super::*;
    use crate::hir_graph::HirGraph;
    use crate::ir::HirConstant;
    use crate::ir::TextureSampling;
    use crate::pin::InputPinGroup;
    use crate::pin::IntoOutputPin;
    use runtime::operations::wgpu;
    use slots::prelude::NumberValue;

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
                sampling: TextureSampling::Ignored,
                storage: None,
                length_read: false,
            }],
        }
    }

    /// An entry filling the `"x"` binding `non_empty_layout` declares.
    /// (`resolve_group_bindings` doesn't kind-check - codegen does - so any producer
    /// serves.)
    fn entry_x(graph: &mut HirGraph) -> (String, OutputPin<TypedAtConstruction>) {
        (
            "x".to_owned(),
            graph
                .add_node(HirConstant::new(NumberValue(0.0)))
                .into_output_pin(),
        )
    }

    /// Two non-empty groups (0 and 1); group 2 doesn't exist.
    fn two_groups(graph: &mut HirGraph) -> BindGroupLayouts {
        BindGroupLayouts::add_to_graph(graph, vec![non_empty_layout(), non_empty_layout()], "test")
    }

    #[test]
    fn bindings_of_an_undeclared_group_error() {
        let mut graph = HirGraph::new();
        let layouts = two_groups(&mut graph);
        assert!(
            layouts
                .resolve_group_bindings(2, vec![], &TextureReads::NONE)
                .is_err()
        );
    }

    /// Name resolution lives here: an entry name the group doesn't declare
    /// errors (listing the declared names), and a declared binding left without
    /// an entry errors too.
    #[test]
    fn resolve_group_bindings_resolve_entry_names_against_the_layout() {
        let mut graph = HirGraph::new();
        let layouts = two_groups(&mut graph);
        let (_, producer) = entry_x(&mut graph);
        assert!(
            layouts
                .resolve_group_bindings(0, vec![("typo".to_owned(), producer)], &TextureReads::NONE)
                .is_err()
        );
        // The shader declares "x" but no entry fills it.
        assert!(
            layouts
                .resolve_group_bindings(0, vec![], &TextureReads::NONE)
                .is_err()
        );
        let entry = entry_x(&mut graph);
        assert!(
            layouts
                .resolve_group_bindings(1, vec![entry], &TextureReads::NONE)
                .is_ok()
        );
    }

    /// An empty group is a `None` hole: no layout IrNode, `has_group` is false,
    /// and binding resources there errors.
    #[test]
    fn empty_group_is_a_hole_needing_no_bind_group() {
        let mut graph = HirGraph::new();
        // Gap layout: groups 0 and 2 have bindings, group 1 is empty.
        let layouts = BindGroupLayouts::add_to_graph(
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
            let mut pipeline = HirRenderPipeline::new();
            layouts.connect_to_render_pipeline(&mut pipeline);

            let pin_names: Vec<&str> = pipeline.input_pins().iter().map(|pin| pin.name()).collect();
            assert!(pin_names.contains(&"bind_group_layout_0"));
            assert!(!pin_names.contains(&"bind_group_layout_1"));
            assert!(pin_names.contains(&"bind_group_layout_2"));
        }
        assert!(
            layouts
                .resolve_group_bindings(1, vec![], &TextureReads::NONE)
                .is_err()
        );
    }
}
