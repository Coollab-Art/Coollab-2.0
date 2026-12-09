//! A shader's reflected bind-group interface, flattened into one
//! name-addressed pin per shader entry - a texture, a sampler, a storage
//! texture or buffer, or an individual field of a uniform-buffer - plus the
//! list of the bindings it *writes*, each of which is also an output of the
//! pass. Shared by the pass composites (`HirFullscreenPass`, `HirMeshPass`,
//! `HirAllInOneComputePass`) so a pass's pin surface is derived in exactly one
//! place; see `141-Geometry Pass Node.md`.

use super::BindGroupLayouts;
use super::bind_group_layout::BindGroupLayout;
use super::{
    TextureReads, is_sampled_texture, reflect_bind_group_layouts, reflect_ubo_layout_of_binding,
};
use crate::hir_graph::GraphBuilder;
use crate::image::image_data_type_storing;
use crate::ir::{BindingSlot, HirUniformBuffer, StorageContent, UboLayout, UniformProducers};
use crate::pin::{InputPin, IntoOutputPin, OutputPin, TypedAtConstruction};
use crate::uniform_field::{shader_type_of_stored, value_type_of};
use runtime::format_of_texture;
use runtime::gpu::shader_type::ShaderType;
use runtime::operations::prelude::{BindingAccess, DataType};
use runtime::operations::wgpu;
use slots::{Encoding, Role, SlotType, Stored, ValueType};
use std::collections::HashSet;
use utils::{OptionExt, Result, ResultExt, internal_error, unsupported_error, user_error};

/// The part of a reflected interface a pass HirNode keeps as config: which groups
/// exist and which of their bindings are uniform buffers. The pins themselves
/// live on the HirNode (the `HirNode` derive enumerates them by field type), and
/// are handed back to `add_to_graph` to be sorted to their destinations.
#[derive(Debug, Clone)]
pub(crate) struct ShaderInterface {
    /// Reflected across every given stage, group-index dense.
    bind_group_layouts: Vec<BindGroupLayout>,
    /// One per uniform-buffer binding; `add_to_graph` builds each into a
    /// `HirUniformBuffer` fed by that buffer's field pins.
    ubos: Vec<UboBinding>,
    /// The bindings the shader writes, in group/binding order: each also has
    /// an input pin, the version the pass consumes.
    written_bindings: Vec<WrittenBinding>,
    /// What each texture the shader samples reads, as its pass declared.
    texture_reads: TextureReads,
}

#[derive(Debug, Clone)]
struct UboBinding {
    group_index: u32,
    binding_name: String,
    layout: UboLayout,
}

/// A binding the shader writes, named like its pin and its output.
#[derive(Debug, Clone)]
pub(crate) struct WrittenBinding {
    pub name: String,
    pub kind: WrittenBindingKind,
    /// What its output holds: a buffer of what its pin takes, an image of
    /// the encoding its pass declares it holds (its pin takes any image).
    pub data_type: DataType,
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum WrittenBindingKind {
    /// Its content is kept where the shader does not write, but nothing is
    /// read: a composite can give it a fresh target storing as `stored`.
    WriteOnlyTexture {
        stored: Stored,
    },
    ReadWriteTexture,
    Buffer,
}

impl WrittenBindingKind {
    /// The kind of a binding the shader writes (`BindingAccess::of` says
    /// which), a storage texture storing as `stored`.
    fn of(ty: &wgpu::BindingType, stored: Option<Stored>) -> Result<Self> {
        match ty {
            wgpu::BindingType::StorageTexture {
                access: wgpu::StorageTextureAccess::WriteOnly,
                ..
            } => Ok(WrittenBindingKind::WriteOnlyTexture {
                stored: stored.internal_context("a written storage texture stores something")?,
            }),
            // An atomic texture is read and written in place, like a
            // `read_write` one.
            wgpu::BindingType::StorageTexture { .. } => Ok(WrittenBindingKind::ReadWriteTexture),
            wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { .. },
                ..
            } => Ok(WrittenBindingKind::Buffer),
            other => Err(internal_error!("a {other:?} binding is not written")),
        }
    }
}

/// The `DataType` of what a binding of type `ty` is fed, a storage buffer's
/// what its `storage` holds - a column of its elements' ValueType, or a count -
/// a texture any image: the one table that types a reflected pin and that
/// codegen checks a bound producer against.
pub(crate) fn data_type_of_binding(
    ty: &wgpu::BindingType,
    storage: Option<StorageContent>,
) -> Result<DataType> {
    match ty {
        wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            ..
        } => Ok(DataType::UNIFORM_BUFFER),
        wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { .. },
            ..
        } => match storage.internal_context("a storage buffer binding declares no content")? {
            StorageContent::Elements(element) => Ok(DataType::Slot(SlotType::column_holding(
                &element.encoding(),
            ))),
            StorageContent::Count => Ok(DataType::COUNT),
            StorageContent::PackedRows => Ok(DataType::PACKED_ROWS),
        },
        wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Depth,
            ..
        } => Ok(DataType::DEPTH_IMAGE),
        wgpu::BindingType::Texture { .. } | wgpu::BindingType::StorageTexture { .. } => {
            Ok(DataType::ANY_IMAGE)
        }
        wgpu::BindingType::Sampler(_) => Ok(DataType::SAMPLER),
        other => Err(unsupported_error!(
            "a binding of type {other:?} is not supported"
        )),
    }
}

impl ShaderInterface {
    /// Reflects `stages`' whole bind-group interface into named pins: one per
    /// texture binding (any image, or depth for `texture_depth_2d`), storage
    /// texture (any image), storage buffer (`Buffer` of what its array holds), sampler
    /// binding, and uniform-buffer *field* (typed by the reflected type). Errs
    /// on a duplicate input name - a UBO field shadowing a binding, or either
    /// shadowing one of `reserved_pin_names` (the pass HirNode's own pins) - which
    /// would make `input_pin` lookups ambiguous, or on what `texture_reads`
    /// declares for a texture the shader does not sample. `written_textures`
    /// gives the encoding of each storage texture the shader writes, by
    /// binding name, which its format cannot tell: errs on one it misses, one
    /// in a format its encoding doesn't admit, and one the shader doesn't
    /// write.
    pub(crate) fn reflect(
        stages: &[(&naga::Module, wgpu::ShaderStages)],
        reserved_pin_names: &[&str],
        texture_reads: TextureReads,
        written_textures: &[(&str, Encoding)],
    ) -> Result<(Self, Vec<InputPin<TypedAtConstruction>>)> {
        let bind_group_layouts = reflect_bind_group_layouts(stages)?;

        let mut inputs = Vec::new();
        let mut ubos = Vec::new();
        let mut written_bindings = Vec::new();
        for (group_index, layout) in bind_group_layouts.iter().enumerate() {
            let group_index = group_index as u32;
            for entry in &layout.entries {
                let data_type = data_type_of_binding(&entry.entry.ty, entry.storage)
                    .with_context(|| format!("the shader input '{}'", entry.name))?;
                if data_type == DataType::UNIFORM_BUFFER {
                    let ubo_layout = reflect_ubo_layout_across_stages(stages, &entry.name)?;
                    for field in &ubo_layout.fields {
                        inputs.push(field.value_pin());
                    }
                    ubos.push(UboBinding {
                        group_index,
                        binding_name: entry.name.clone(),
                        layout: ubo_layout,
                    });
                } else {
                    inputs.push(InputPin::new_typed(entry.name.clone(), data_type.clone()));
                }
                if BindingAccess::of(&entry.entry.ty).is_write() {
                    let stored = match entry.entry.ty {
                        wgpu::BindingType::StorageTexture { format, .. } => Some(
                            written_texture_stored(&entry.name, format, written_textures)?,
                        ),
                        _ => None,
                    };
                    written_bindings.push(WrittenBinding {
                        name: entry.name.clone(),
                        kind: WrittenBindingKind::of(&entry.entry.ty, stored)?,
                        data_type: match stored {
                            Some(stored) => DataType::Slot(SlotType::Leaf(
                                image_data_type_storing(&stored.encoding()),
                            )),
                            None => data_type,
                        },
                    });
                }
            }
        }

        verify_input_names_are_unique(&inputs, reserved_pin_names)?;
        if let Some((name, _)) = written_textures
            .iter()
            .find(|(name, _)| !(written_bindings.iter()).any(|written| written.name == *name))
        {
            return Err(internal_error!(
                "the encoding of '{name}' is declared, but it is no storage texture the shader writes"
            ));
        }
        let sampled: Vec<&str> = bind_group_layouts
            .iter()
            .flat_map(|layout| &layout.entries)
            .filter(|entry| is_sampled_texture(&entry.entry.ty))
            .map(|entry| entry.name.as_str())
            .collect();
        for name in &sampled {
            texture_reads.of(name)?;
        }
        texture_reads.verify_names(&sampled)?;

        Ok((
            Self {
                bind_group_layouts,
                ubos,
                written_bindings,
                texture_reads,
            },
            inputs,
        ))
    }

    /// Declares what the uniform field `name` takes and stores
    /// (`UboLayout::declare_field`), and gives its pin of `inputs`,
    /// not plugged yet, the type it takes.
    pub(crate) fn declare_ubo_field(
        &mut self,
        inputs: &mut [InputPin<TypedAtConstruction>],
        name: &str,
        taken_value_type: ValueType,
        encoding: Encoding,
        role: Option<Role>,
    ) -> Result<()> {
        let ubo = self
            .ubos
            .iter_mut()
            .find(|ubo| ubo.layout.fields.iter().any(|field| field.name == name))
            .with_internal_context(|| format!("no uniform block has a field '{name}'"))?;
        ubo.layout
            .declare_field(name, taken_value_type, encoding, role)?;
        *unplugged_pin(inputs, name)? =
            InputPin::new_typed(name, value_type_of(taken_value_type, encoding))
                .with_part_accepts(slots::AcceptedEncodings::of_cpu_value(taken_value_type));
        Ok(())
    }

    /// Declares that the storage array `name` holds elements of `element`, which its type alone
    /// cannot say (a colour in a `vec4<f32>`, in its space and alpha): a buffer in another
    /// encoding of its ValueType is bound converted into it (`BufferData::to_gpu_buffer`), and its
    /// pin of `inputs`, not plugged yet, takes a column of type `column`, of its ValueType. Errs
    /// when the array's type does not hold `element`, or its format doesn't admit it.
    pub(crate) fn declare_storage_element(
        &mut self,
        inputs: &mut [InputPin<TypedAtConstruction>],
        name: &str,
        element: Encoding,
        column: SlotType,
    ) -> Result<()> {
        let entry = (self.bind_group_layouts.iter_mut())
            .flat_map(|layout| layout.entries.iter_mut())
            .find(|entry| entry.name == name)
            .with_internal_context(|| format!("the shader has no binding '{name}'"))?;
        let Some(StorageContent::Elements(declared)) = entry.storage else {
            return Err(internal_error!("'{name}' is no storage array"));
        };
        // Declared again, its type is still what it was reflected as.
        let stored = declared.with_encoding(element)?;
        if shader_type_of_stored(&stored)? != shader_type_of_stored(&declared)? {
            return Err(internal_error!(
                "the storage array '{name}' of {declared:?} is declared to hold {element:?}"
            ));
        }
        if column.column_type().map(|column| *column.value_type()) != Some(element.value_type()) {
            return Err(internal_error!(
                "the storage array '{name}' of {element:?} takes a {column}"
            ));
        }
        entry.storage = Some(StorageContent::Elements(stored));
        let data_type = DataType::Slot(column);
        *unplugged_pin(inputs, name)? = InputPin::new_typed(name, data_type.clone());
        if let Some(written) =
            (self.written_bindings.iter_mut()).find(|written| written.name == name)
        {
            written.data_type = data_type;
        }
        Ok(())
    }

    /// Declares that the storage array `name`, an `array<u32>`, holds a Table's packed rows
    /// (`StorageContent::PackedRows`), which its type alone cannot tell from a column of integers:
    /// its pin of `inputs`, not plugged yet, then takes packed rows, and nothing else. Errs on
    /// another array.
    pub(crate) fn declare_packed_rows(
        &mut self,
        inputs: &mut [InputPin<TypedAtConstruction>],
        name: &str,
    ) -> Result<()> {
        let entry = (self.bind_group_layouts.iter_mut())
            .flat_map(|layout| layout.entries.iter_mut())
            .find(|entry| entry.name == name)
            .with_internal_context(|| format!("the shader has no binding '{name}'"))?;
        let Some(StorageContent::Elements(declared)) = entry.storage else {
            return Err(internal_error!("'{name}' is no storage array"));
        };
        if shader_type_of_stored(&declared)? != ShaderType::U32 {
            return Err(internal_error!(
                "the storage array '{name}' of {declared:?} is declared to hold packed rows, which are `u32` words"
            ));
        }
        entry.storage = Some(StorageContent::PackedRows);
        *unplugged_pin(inputs, name)? = InputPin::new_typed(name, DataType::PACKED_ROWS);
        Ok(())
    }

    /// The bindings the shader writes, in group/binding order.
    pub(crate) fn written_bindings(&self) -> &[WrittenBinding] {
        &self.written_bindings
    }

    /// Appends the interface's IrNodes into `graph`: a `HirUniformBuffer` per
    /// uniform block (each fed by its field pins' producers) and the layout
    /// IrNodes. Returns the layouts (to connect to the pipeline) and the
    /// resources to bind on the pass, in reflection order, each with the
    /// access its layout declares. Every pin in `inputs` must be connected:
    /// their producers are forwarded into the pass's bindings here, so they
    /// can't wait for codegen.
    pub(crate) fn add_to_graph(
        self,
        graph: &mut impl GraphBuilder,
        inputs: Vec<InputPin<TypedAtConstruction>>,
        label_prefix: &str,
    ) -> Result<(BindGroupLayouts, Vec<BindingSlot>)> {
        let (mut entries_per_group, producers_per_ubo) =
            sort_inputs_to_destinations(inputs, &self.bind_group_layouts, &self.ubos)?;

        for (ubo, producers) in self.ubos.into_iter().zip(producers_per_ubo) {
            let uniform_buffer = {
                let mut uniform_buffer = HirUniformBuffer::new(ubo.layout);
                uniform_buffer.label = Some(format!("{label_prefix} {}", ubo.binding_name));
                uniform_buffer.connect_uniforms(producers)?;
                graph.add_node(uniform_buffer)
            };
            entries_per_group[ubo.group_index as usize]
                .push((ubo.binding_name, uniform_buffer.into_output_pin()));
        }

        let layouts = BindGroupLayouts::add_to_graph(graph, self.bind_group_layouts, label_prefix);
        let mut bindings = Vec::new();
        for (group_index, entries) in entries_per_group.into_iter().enumerate() {
            if entries.is_empty() {
                // An empty group has no layout and binds nothing.
                continue;
            }
            bindings.extend(layouts.resolve_group_bindings(
                group_index as u32,
                entries,
                &self.texture_reads,
            )?);
        }

        Ok((layouts, bindings))
    }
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

/// What the written storage texture `name`, of `format`, stores: the encoding
/// `written_textures` declares of it, in its format. An internal error for a
/// texture whose encoding is undeclared, or doesn't admit its format.
fn written_texture_stored(
    name: &str,
    format: wgpu::TextureFormat,
    written_textures: &[(&str, Encoding)],
) -> Result<Stored> {
    let encoding = written_textures
        .iter()
        .find_map(|(declared, encoding)| (*declared == name).then_some(*encoding))
        .with_internal_context(|| {
            format!("the shader writes the storage texture '{name}', but its pass declares no encoding of it")
        })?;
    Stored::new(encoding, format_of_texture(format)?)
        .with_internal_context(|| format!("the storage texture '{name}'"))
}

type EntriesPerGroup = Vec<Vec<(String, OutputPin<TypedAtConstruction>)>>;

/// Where each shader-input pin's producer lands, derived by matching its name
/// against the reflected interface (`reflect` verified names are unique, so
/// the lookup is well-defined): a texture, sampler or storage pin's goes to
/// its group's bindings for the pass, a UBO field pin's to its buffer, one
/// list per `ubos` entry, in its order.
fn sort_inputs_to_destinations(
    inputs: Vec<InputPin<TypedAtConstruction>>,
    bind_group_layouts: &[BindGroupLayout],
    ubos: &[UboBinding],
) -> Result<(EntriesPerGroup, Vec<UniformProducers>)> {
    // The group whose layout declares `pin_name` as a binding of its own (not
    // a uniform buffer, whose pins are its fields).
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
                            && !matches!(
                                entry.entry.ty,
                                wgpu::BindingType::Buffer {
                                    ty: wgpu::BufferBindingType::Uniform,
                                    ..
                                }
                            )
                    })
                    .then_some(group_index as u32)
            })
    };

    let mut entries_per_group: EntriesPerGroup = vec![Vec::new(); bind_group_layouts.len()];
    let mut producers_per_ubo: Vec<UniformProducers> = vec![Vec::new(); ubos.len()];
    for pin in inputs {
        let destination = if let Some(group_index) = binding_group_of(&pin.name) {
            &mut entries_per_group[group_index as usize]
        } else if let Some(ubo_index) = ubos
            .iter()
            .position(|ubo| ubo.layout.fields.iter().any(|field| field.name == pin.name))
        {
            &mut producers_per_ubo[ubo_index]
        } else {
            // `reflect` built every pin from this same reflected interface.
            return Err(internal_error!(
                "pin '{}' matches no shader entry",
                pin.name
            ));
        };
        let producer = pin.require_producer()?;
        destination.push((pin.name, producer));
    }
    Ok((entries_per_group, producers_per_ubo))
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

/// The pin `name` of `inputs`, for a declaration to retype it: errs when it is already plugged,
/// its producer chosen for the type it had.
fn unplugged_pin<'a>(
    inputs: &'a mut [InputPin<TypedAtConstruction>],
    name: &str,
) -> Result<&'a mut InputPin<TypedAtConstruction>> {
    let pin = (inputs.iter_mut())
        .find(|pin| pin.name == name)
        .with_internal_context(|| format!("no pin '{name}'"))?;
    if pin.from.is_some() {
        return Err(internal_error!(
            "'{name}' is declared after its pin was plugged"
        ));
    }
    Ok(pin)
}
