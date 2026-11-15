//! Assembles a shader's reflected bind-group layouts into IR nodes, and
//! resolves the resources a pass binds against them. Layout-driven, not
//! shader-specific: it works off named `BindGroupLayout`s (produced by
//! `reflect_bind_group_layouts` or any other source), so it carries no
//! GLSL/naga knowledge. See `115-Bind Groups and Layouts as IR Nodes.md`.

use super::bind_group_layout::{BindGroupLayout, BindGroupLayoutEntry};
use crate::data_graph::GraphBuilder;
use crate::ir::{
    BindingSlot, DtnBindGroupLayout, DtnComputePipeline, DtnRenderPipeline, IrGraph, IrNode,
    TextureSampling, binding_slot,
};
use crate::pin::{OutputPin, OutputPinAddress, TypedAtConstruction};
use runtime::operations::wgpu;
use runtime::operations::prelude::{
    BindGroupLayoutDesc, BindingAccess, BindingLocation, DtyBindGroupLayout, MipmapMode,
};
use std::collections::HashMap;
use utils::{Result, internal_error, list_by_similarity};
use values::prelude::{EnumValueBridge, Value};

/// The resources a pass binds in some of its groups: each group's index and
/// its `(binding_name, producer)` entries.
pub type GroupEntries = Vec<(u32, Vec<(String, OutputPin<TypedAtConstruction>)>)>;

/// A shader's bind-group interface as added `DtnBindGroupLayout` nodes (one per
/// non-empty group index; an empty group has no layout node, no binding, and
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
    /// Add one `DtnBindGroupLayout` node per non-empty reflected layout (dense,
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
        Self { layout_nodes }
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

    /// The resources a pass binds in `groups`, each entry's shader-side name
    /// resolved to its binding number - the only place names exist; the IR
    /// carries numbers. The entries' order is irrelevant. Errs if the shader
    /// declares no binding in a group, no binding with an entry's name, or a
    /// binding no entry fills - the name-based twin of codegen's check, which
    /// can only say numbers. Each slot has the access its layout declares, so
    /// a binding the shader writes is an update: a caller that knows its
    /// content is dead marks it `Overwrite` itself. Each slot says how its
    /// texture is sampled, reading its sampler's mode off `graph`.
    pub fn resolve_bindings(
        &self,
        graph: &IrGraph,
        groups: GroupEntries,
    ) -> Result<Vec<BindingSlot>> {
        // A texture's samplers may be bound in another group.
        let producers_by_name: HashMap<String, OutputPinAddress> = groups
            .iter()
            .flat_map(|(_, entries)| entries)
            .map(|(name, producer)| (name.clone(), producer.address))
            .collect();
        let mut bindings = Vec::new();
        for (group_index, entries) in groups {
            bindings.extend(self.resolve_group_bindings(
                graph,
                group_index,
                entries,
                &producers_by_name,
            )?);
        }
        Ok(bindings)
    }

    fn resolve_group_bindings(
        &self,
        graph: &IrGraph,
        group_index: u32,
        entries: Vec<(String, OutputPin<TypedAtConstruction>)>,
        producers_by_name: &HashMap<String, OutputPinAddress>,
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
            let sampling = match layout_entry.entry.ty {
                wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Depth,
                    ..
                } => TextureSampling::None,
                wgpu::BindingType::Texture { .. } => {
                    if reads_mips(graph, layout_entry, producers_by_name) {
                        TextureSampling::AboveLevelZero
                    } else {
                        TextureSampling::LevelZero
                    }
                }
                _ => TextureSampling::None,
            };
            bindings.push(binding_slot(
                binding_name,
                location,
                access,
                sampling,
                producer,
            ));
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

/// Whether the shader samples `entry` above level 0 through a sampler that
/// lets it: one whose mode isn't the constant `Off`. A sampler the given
/// entries don't bind, or whose mode is computed, counts as letting it:
/// never too few levels.
fn reads_mips(
    graph: &IrGraph,
    entry: &BindGroupLayoutEntry,
    producers_by_name: &HashMap<String, OutputPinAddress>,
) -> bool {
    entry.reads_mips_through.iter().any(|sampler| {
        producers_by_name
            .get(sampler)
            .is_none_or(|sampler| constant_mipmap_mode(graph, *sampler) != Some(MipmapMode::Off))
    })
}

/// The mode of the sampler `sampler` points at, when a constant sets it.
fn constant_mipmap_mode(graph: &IrGraph, sampler: OutputPinAddress) -> Option<MipmapMode> {
    let IrNode::Sampler(sampler) = graph.nodes.get(sampler.node.0)? else {
        return None;
    };
    let mode = sampler.mipmap_mode.producer()?;
    let IrNode::Constant(constant) = graph.nodes.get(mode.address.node.0)? else {
        return None;
    };
    let Value::Enum(value) = &constant.value else {
        return None;
    };
    MipmapMode::resolve(value).ok()
}

#[cfg(test)]
mod tests {
    use super::super::bind_group_layout::BindGroupLayoutEntry;
    use super::*;
    use crate::ir::IrGraph;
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
                reads_mips_through: Vec::new(),
            }],
        }
    }

    /// An entry filling the `"x"` binding `non_empty_layout` declares.
    /// (`resolve_bindings` doesn't kind-check - codegen does - so any producer
    /// serves.)
    fn entry_x(graph: &mut IrGraph) -> (String, OutputPin<TypedAtConstruction>) {
        (
            "x".to_owned(),
            graph
                .add_node(DtnConstant::new(FloatValue(0.0)))
                .into_output_pin(),
        )
    }

    /// Two non-empty groups (0 and 1); group 2 doesn't exist.
    fn two_groups(graph: &mut IrGraph) -> BindGroupLayouts {
        BindGroupLayouts::add_to_graph(graph, vec![non_empty_layout(), non_empty_layout()], "test")
    }

    #[test]
    fn bindings_of_an_undeclared_group_error() {
        let mut graph = IrGraph::new();
        let layouts = two_groups(&mut graph);
        assert!(layouts.resolve_bindings(&graph, vec![(2, vec![])]).is_err());
    }

    /// Name resolution lives here: an entry name the group doesn't declare
    /// errors (listing the declared names), and a declared binding left without
    /// an entry errors too.
    #[test]
    fn resolve_bindings_resolve_entry_names_against_the_layout() {
        let mut graph = IrGraph::new();
        let layouts = two_groups(&mut graph);
        let (_, producer) = entry_x(&mut graph);
        assert!(
            layouts
                .resolve_bindings(&graph, vec![(0, vec![("typo".to_owned(), producer)])])
                .is_err()
        );
        // The shader declares "x" but no entry fills it.
        assert!(layouts.resolve_bindings(&graph, vec![(0, vec![])]).is_err());
        let entry = entry_x(&mut graph);
        assert!(layouts.resolve_bindings(&graph, vec![(1, vec![entry])]).is_ok());
    }

    /// An empty group is a `None` hole: no layout node, `has_group` is false,
    /// and binding resources there errors.
    #[test]
    fn empty_group_is_a_hole_needing_no_bind_group() {
        let mut graph = IrGraph::new();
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
            let mut pipeline = DtnRenderPipeline::new();
            layouts.connect_to_render_pipeline(&mut pipeline);
            use crate::data_graph::DataNode;
            let pin_names: Vec<&str> = pipeline.input_pins().iter().map(|pin| pin.name()).collect();
            assert!(pin_names.contains(&"bind_group_layout_0"));
            assert!(!pin_names.contains(&"bind_group_layout_1"));
            assert!(pin_names.contains(&"bind_group_layout_2"));
        }
        assert!(layouts.resolve_bindings(&graph, vec![(1, vec![])]).is_err());
    }
}
