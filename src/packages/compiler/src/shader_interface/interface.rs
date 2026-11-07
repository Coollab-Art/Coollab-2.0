//! A shader's reflected bind-group interface, flattened into one
//! name-addressed pin per shader entry it reads - a texture, a sampler, or an
//! individual field of a uniform-buffer - plus the storage textures it *writes*,
//! which get no pin because the pass allocates them
//! (`154-Compute Storage Outputs.md`).
//! Shared by the pass composites (`DtnFullscreenPass`,
//! `DtnMeshPass`, `DtnAllInOneComputePass`) so a pass's pin surface is
//! derived in exactly one place; see `141-Geometry Pass Node.md`.

use super::BindGroupLayouts;
use super::bind_group_layout::BindGroupLayout;
use super::{reflect_bind_group_layouts, reflect_ubo_layout_of_binding};
use crate::data_graph::GraphBuilder;
use crate::ir::{DtnUniformBuffer, UboLayout};
use crate::pin::{InputPin, IntoOutputPin, OutputPin, TypedAtConstruction};
use runtime::operations::prelude::{DataType, DtyBindGroup};
use runtime::operations::wgpu;
use std::collections::{HashMap, HashSet};
use utils::{Result, internal_error, unsupported_error, user_error};

/// The part of a reflected interface a pass node keeps as config: which groups
/// exist and which of their bindings are uniform buffers. The pins themselves
/// live on the node (the `DataNode` derive enumerates them by field type), and
/// are handed back to `add_to_graph` to be sorted to their destinations.
#[derive(Debug, Clone)]
pub(crate) struct ShaderInterface {
    /// Reflected across every given stage, group-index dense.
    bind_group_layouts: Vec<BindGroupLayout>,
    /// One per uniform-buffer binding; `add_to_graph` builds each into a
    /// `DtnUniformBuffer` holding that buffer's field pins.
    ubos: Vec<UboBinding>,
    /// One per storage-texture binding. These get no input pin: the pass
    /// *allocates* what it writes, so they are outputs (see `StorageOutputSlot`).
    storage_textures: Vec<StorageTextureBinding>,
}

#[derive(Debug, Clone)]
struct UboBinding {
    group_index: u32,
    binding_name: String,
    layout: UboLayout,
}

#[derive(Debug, Clone)]
pub(crate) struct StorageTextureBinding {
    pub group_index: u32,
    pub binding: u32,
    pub name: String,
    pub format: wgpu::TextureFormat,
}

impl ShaderInterface {
    /// Reflects `stages`' whole bind-group interface into named pins: one per
    /// texture binding (`DtyImage`, or depth for `texture_depth_2d`), sampler
    /// binding, and uniform-buffer *field* (typed by the reflected type). Errs
    /// on a duplicate input name - a UBO field shadowing a binding, or either
    /// shadowing one of `reserved_pin_names` (the pass node's own pins) - which
    /// would make `input_pin` lookups ambiguous.
    pub(crate) fn reflect(
        stages: &[(&naga::Module, wgpu::ShaderStages)],
        reserved_pin_names: &[&str],
    ) -> Result<(Self, Vec<InputPin<TypedAtConstruction>>)> {
        let bind_group_layouts = reflect_bind_group_layouts(stages)?;

        let mut inputs = Vec::new();
        let mut ubos = Vec::new();
        let mut storage_textures = Vec::new();
        for (group_index, layout) in bind_group_layouts.iter().enumerate() {
            let group_index = group_index as u32;
            for entry in &layout.entries {
                match entry.entry.ty {
                    wgpu::BindingType::Buffer { .. } => {
                        let ubo_layout = reflect_ubo_layout_across_stages(stages, &entry.name)?;
                        for field in &ubo_layout.fields {
                            inputs.push(InputPin::new_typed(
                                field.name.clone(),
                                field.shader_type.authoring_data_type(),
                            ));
                        }
                        ubos.push(UboBinding {
                            group_index,
                            binding_name: entry.name.clone(),
                            layout: ubo_layout,
                        });
                    }
                    wgpu::BindingType::Texture { sample_type, .. } => {
                        let data_type = match sample_type {
                            wgpu::TextureSampleType::Depth => DataType::Depth,
                            _ => DataType::Image,
                        };
                        inputs.push(InputPin::new_typed(entry.name.clone(), data_type));
                    }
                    wgpu::BindingType::Sampler(_) => {
                        inputs.push(InputPin::new_typed(entry.name.clone(), DataType::Sampler));
                    }
                    wgpu::BindingType::StorageTexture { format, .. } => {
                        storage_textures.push(StorageTextureBinding {
                            group_index,
                            binding: entry.entry.binding,
                            name: entry.name.clone(),
                            format,
                        });
                    }
                    ref other => {
                        return Err(unsupported_error!(
                            "the shader input '{}' has a binding type we do not support: {other:?}",
                            entry.name
                        ));
                    }
                }
            }
        }

        verify_input_names_are_unique(&inputs, reserved_pin_names)?;
        verify_storage_groups_are_pure(&bind_group_layouts, &storage_textures)?;

        Ok((
            Self {
                bind_group_layouts,
                ubos,
                storage_textures,
            },
            inputs,
        ))
    }

    /// The storage textures the shader writes through, in group/binding order -
    /// the pass's outputs, since it allocates them.
    pub(crate) fn storage_textures(&self) -> &[StorageTextureBinding] {
        &self.storage_textures
    }

    /// Appends the interface's IR nodes into `graph`: a `DtnUniformBuffer` per
    /// uniform block (each `inputs` field pin moves into its buffer), the shared
    /// layout nodes, and one bind group per non-empty group *except* the groups
    /// holding storage textures, which the pass builds itself. Returns the
    /// layouts (to connect to the pipeline), the `(group index, bind group)`
    /// pairs to add to the pass, and the storage textures it must allocate.
    /// Every pin in `inputs` must be connected: their producers are forwarded
    /// into the bind groups here, so they can't wait for codegen.
    #[expect(
        clippy::type_complexity,
        reason = "the tuple spells the pass's three wiring steps; an alias would hide them"
    )]
    pub(crate) fn add_to_graph(
        self,
        graph: &mut impl GraphBuilder,
        inputs: Vec<InputPin<TypedAtConstruction>>,
        label_prefix: &str,
    ) -> Result<(
        BindGroupLayouts,
        Vec<(u32, OutputPin<DtyBindGroup>)>,
        Vec<StorageTextureBinding>,
    )> {
        let (mut entries_per_group, mut ubo_field_pins) =
            sort_inputs_to_destinations(inputs, &self.bind_group_layouts, &self.ubos)?;

        for ubo in self.ubos {
            let field_pins = ubo_field_pins
                .remove(&(ubo.group_index, ubo.binding_name.clone()))
                .unwrap_or_default();
            let uniform_buffer = {
                let mut uniform_buffer = DtnUniformBuffer::new(ubo.layout);
                uniform_buffer.label = Some(format!("{label_prefix} {}", ubo.binding_name));
                // These pins were built from the same reflected layout, in
                // field order - move them in wholesale, connections included.
                uniform_buffer.uniforms = field_pins;
                graph.add_node(uniform_buffer)
            };
            entries_per_group[ubo.group_index as usize]
                .push((ubo.binding_name, uniform_buffer.into_output_pin()));
        }

        let mut layouts =
            BindGroupLayouts::add_to_graph(graph, self.bind_group_layouts, label_prefix);
        for storage_texture in &self.storage_textures {
            layouts.delegate_group_to_caller(storage_texture.group_index);
        }
        let mut bind_groups = Vec::new();
        for (group_index, entries) in entries_per_group.into_iter().enumerate() {
            if entries.is_empty() {
                // An empty group has no layout node and needs no bind group; a
                // storage group has no entries here either, and is the pass's.
                continue;
            }
            bind_groups.push(layouts.build_bind_group(
                graph,
                group_index as u32,
                Some(format!("{label_prefix} bind group {group_index}")),
                entries,
            )?);
        }
        layouts.verify_all_bind_groups_created()?;

        Ok((layouts, bind_groups, self.storage_textures))
    }
}

/// A group holding a storage texture is built by the pass (it owns the
/// textures), so it cannot also hold bindings the pass knows nothing about.
/// Mixed groups are a later relaxation; today the shader author splits them.
fn verify_storage_groups_are_pure(
    bind_group_layouts: &[BindGroupLayout],
    storage_textures: &[StorageTextureBinding],
) -> Result<()> {
    for storage_texture in storage_textures {
        let entries = &bind_group_layouts[storage_texture.group_index as usize].entries;
        if let Some(offender) = entries
            .iter()
            .find(|entry| !matches!(entry.entry.ty, wgpu::BindingType::StorageTexture { .. }))
        {
            return Err(user_error!(
                "@group({}) holds the storage texture '{}' alongside '{}', but a group with storage textures may hold nothing else, since the pass builds it",
                storage_texture.group_index,
                storage_texture.name,
                offender.name
            )
            .fix(format!("move '{}' to another @group", offender.name)));
        }
    }
    Ok(())
}

/// The block may be declared in any stage (a camera block in the vertex shader,
/// a material block in the fragment one), and `reflect_bind_group_layouts`
/// already proved some stage declares it - so try each and report the first
/// stage's complaint if none does.
fn reflect_ubo_layout_across_stages(
    stages: &[(&naga::Module, wgpu::ShaderStages)],
    binding_name: &str,
) -> Result<UboLayout> {
    let mut first_error = None;
    for (module, _) in stages {
        match reflect_ubo_layout_of_binding(module, binding_name) {
            Ok(layout) => return Ok(layout),
            Err(error) => first_error = first_error.or(Some(error)),
        }
    }
    Err(first_error
        .unwrap_or_else(|| internal_error!("uniform binding '{binding_name}' not found")))
}

/// Where each shader-input pin lands, derived by matching its name against the
/// reflected interface (`reflect` verified names are unique, so the lookup is
/// well-defined): a texture/sampler pin's producer goes straight into its
/// group's bind-group entries, while a UBO field pin is handed back whole, to
/// move into its buffer node.
type EntriesPerGroup = Vec<Vec<(String, OutputPin<TypedAtConstruction>)>>;
type UboFieldPins = HashMap<(u32, String), Vec<InputPin<TypedAtConstruction>>>;

fn sort_inputs_to_destinations(
    inputs: Vec<InputPin<TypedAtConstruction>>,
    bind_group_layouts: &[BindGroupLayout],
    ubos: &[UboBinding],
) -> Result<(EntriesPerGroup, UboFieldPins)> {
    // The group whose layout declares `pin_name` as a non-buffer binding.
    let binding_group_of = |pin_name: &str| -> Option<u32> {
        bind_group_layouts
            .iter()
            .enumerate()
            .find_map(|(group_index, layout)| {
                layout
                    .entries
                    .iter()
                    .any(|entry| {
                        entry.name == pin_name
                            && !matches!(entry.entry.ty, wgpu::BindingType::Buffer { .. })
                    })
                    .then_some(group_index as u32)
            })
    };

    let mut entries_per_group: EntriesPerGroup = vec![Vec::new(); bind_group_layouts.len()];
    let mut ubo_field_pins = UboFieldPins::new();
    for pin in inputs {
        if let Some(group_index) = binding_group_of(&pin.name) {
            let producer = pin.require_producer()?;
            entries_per_group[group_index as usize].push((pin.name, producer));
        } else if let Some(ubo) = ubos
            .iter()
            .find(|ubo| ubo.layout.fields.iter().any(|field| field.name == pin.name))
        {
            ubo_field_pins
                .entry((ubo.group_index, ubo.binding_name.clone()))
                .or_default()
                .push(pin);
        } else {
            // `reflect` built every pin from this same reflected interface.
            return Err(internal_error!(
                "pin '{}' matches no shader entry",
                pin.name
            ));
        }
    }
    Ok((entries_per_group, ubo_field_pins))
}

/// Binding names are shader globals (unique), but UBO *field* names live in a
/// separate namespace - a global `t_diffuse` and a struct member
/// `Params.t_diffuse` are both legal WGSL and would collide once flattened, so
/// one would silently shadow the other in `input_pin` lookups.
fn verify_input_names_are_unique(
    inputs: &[InputPin<TypedAtConstruction>],
    reserved_pin_names: &[&str],
) -> Result<()> {
    let mut seen: HashSet<&str> = reserved_pin_names.iter().copied().collect();
    for pin in inputs {
        if !seen.insert(pin.name.as_str()) {
            return Err(user_error!(
                "duplicate shader input name '{}' (a uniform field colliding with a binding, or with a built-in pin name)",
                pin.name
            )
            .fix(format!("rename '{}' in the shader", pin.name)));
        }
    }
    Ok(())
}
