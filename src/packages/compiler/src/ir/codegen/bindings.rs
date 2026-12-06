//! A pass's bindings and a pipeline's layouts, checked against each other
//! here rather than as a wgpu validation error when the pass runs.

use super::*;
use crate::ir::StorageContent;
use crate::pin::PinType;
use crate::shader_interface::data_type_of_binding;
use runtime::operations::wgpu;
use slots::Stored;
use utils::ResultExt;

impl Codegen<'_> {
    /// The pass's bindings, verified to cover its pipeline's layouts exactly,
    /// kind and access included. In the order the pass lists them. See
    /// `226-Compute Pins and Pass-Built Bind Groups.md` and
    /// `121-Render Pass Bind Group Indices.md`.
    pub(super) fn codegen_bindings(
        &mut self,
        pipeline: Operand,
        slots: &[BindingSlot],
    ) -> Result<Vec<Binding>> {
        // Resolve every pin up front: the layout lookups below borrow
        // `self.out`, which `resolve_pin` mutates.
        let resolved = slots
            .iter()
            .map(|slot| self.resolve_pin(&slot.resource))
            .collect::<Result<Vec<_>>>()?;
        let types = declared_types_of_slots(&self.declared_bindings(pipeline)?, slots)?;
        slots
            .iter()
            .zip(resolved)
            .zip(types)
            .map(|((slot, from), ty)| {
                if let wgpu::BindingType::StorageTexture { .. } = ty {
                    self.grant_storage_usage(from);
                }
                Ok(Binding {
                    location: slot.location,
                    resource: binding_resource(&ty, slot, from)
                        .with_context(|| format!("binding '{}'", slot.name))?,
                })
            })
            .collect()
    }

    /// A storage texture written into an `UninitializedImage` needs it to
    /// have the `STORAGE_BINDING` usage, which it gets here, from the binding
    /// it feeds. A producer further away is not reached: the runtime then
    /// copies its image into one that has the usage, every run.
    fn grant_storage_usage(&mut self, from: Operand) {
        let Operand::Op { op, .. } = from else {
            return;
        };
        if let Some(Operation::UninitializedImage(image)) = self.out.code.operations.get_mut(op.0) {
            image.extra_usage |= wgpu::TextureUsages::STORAGE_BINDING;
        }
    }

    /// Every binding the layouts `pipeline` links declare, with its type.
    fn declared_bindings(
        &self,
        pipeline: Operand,
    ) -> Result<Vec<(BindingLocation, wgpu::BindingType)>> {
        let mut declared = Vec::new();
        for (group_index, layout) in self.pipeline_layouts(pipeline)?.iter().enumerate() {
            let Some(layout) = layout else { continue };
            for layout_entry in self.layout_entries(layout.from)? {
                let location = BindingLocation {
                    group_index: group_index as u32,
                    binding_index: layout_entry.binding,
                };
                declared.push((location, layout_entry.ty));
            }
        }
        Ok(declared)
    }

    /// The layouts the pipeline feeding a pass links, positional (index =
    /// `@group(N)`, `None` an empty group).
    fn pipeline_layouts(
        &self,
        pipeline: Operand,
    ) -> Result<&[Option<InputPin<DtyBindGroupLayout>>]> {
        match self.operation_feeding(pipeline) {
            Some(Operation::RenderPipeline(pipeline)) => Ok(&pipeline.bind_group_layouts),
            Some(Operation::ComputePipeline(pipeline)) => Ok(&pipeline.bind_group_layouts),
            _ => Err(internal_error!(
                "a pass's 'pipeline' pin must be fed by a pipeline"
            )),
        }
    }

    /// The entries of the layout a pipeline's layout pin reads.
    fn layout_entries(&self, layout: Operand) -> Result<&[wgpu::BindGroupLayoutEntry]> {
        let Some(Operation::BindGroupLayout(layout_op)) = self.operation_feeding(layout) else {
            return Err(internal_error!(
                "a pipeline's layout pins must be fed by BindGroupLayouts"
            ));
        };
        Ok(&layout_op.layout.entries)
    }

    /// The operation already generated that `pin` reads, `None` for a source.
    fn operation_feeding(&self, pin: Operand) -> Option<&Operation> {
        let Operand::Op { op, .. } = pin else {
            return None;
        };
        self.out.code.operations.get(op.0)
    }

    /// A pipeline op's layout array is positional (index = `@group(N)`, a wgpu
    /// requirement; `None` is an empty group), rebuilt here from the IrNode's
    /// order-independent slot pairs. Shared by both pipeline kinds.
    /// See `130-Node Construction API.md`.
    pub(super) fn codegen_pipeline_layouts(
        &mut self,
        slots: &[BindGroupLayoutSlot],
    ) -> Result<Vec<Option<InputPin<DtyBindGroupLayout>>>> {
        let mut layouts = Vec::new();
        for slot in slots {
            let index = slot.group_index as usize;
            if index >= layouts.len() {
                layouts.resize(index + 1, None);
            }
            if layouts[index].is_some() {
                return Err(internal_error!(
                    "the pipeline links two bind group layouts at group {}",
                    slot.group_index
                ));
            }
            layouts[index] = Some(self.lower_pin(&slot.layout)?);
        }
        Ok(layouts)
    }
}

/// The type declared at each slot's location, in the slots' order. Errs
/// unless `slots` bind every `declared` location exactly once and nothing
/// else.
fn declared_types_of_slots(
    declared: &[(BindingLocation, wgpu::BindingType)],
    slots: &[BindingSlot],
) -> Result<Vec<wgpu::BindingType>> {
    let mut types = Vec::with_capacity(slots.len());
    for (index, slot) in slots.iter().enumerate() {
        let BindingLocation {
            group_index,
            binding_index,
        } = slot.location;
        if slots[..index]
            .iter()
            .any(|earlier| earlier.location == slot.location)
        {
            return Err(internal_error!(
                "the pass binds '{}' at group {group_index}, binding {binding_index}, which it already binds",
                slot.name
            ));
        }
        let Some((_, ty)) = declared
            .iter()
            .find(|(location, _)| *location == slot.location)
        else {
            return Err(internal_error!(
                "the pass binds '{}' at group {group_index}, binding {binding_index}, where its pipeline's layouts declare no binding",
                slot.name
            ));
        };
        types.push(*ty);
    }
    if let Some((location, _)) = declared
        .iter()
        .find(|(location, _)| !slots.iter().any(|slot| slot.location == *location))
    {
        return Err(internal_error!(
            "the pipeline's layout declares group {}, binding {}, but the pass binds nothing there",
            location.group_index,
            location.binding_index
        ));
    }
    Ok(types)
}

/// The `BindingResource` for `slot`'s producer, read through `from`, bound
/// at a layout entry of type `ty`. Errs when the kinds or the access
/// disagree.
fn binding_resource(
    ty: &wgpu::BindingType,
    slot: &BindingSlot,
    from: Operand,
) -> Result<BindingResource> {
    let access = slot.access;
    let pin_type = slot.resource.pin_type();
    let data_type = pin_type.data()?;
    let declared_access = BindingAccess::of(ty);
    if access.is_write() != declared_access.is_write() {
        return Err(internal_error!(
            "the pass binds it as {access:?}, but the shader declares it {declared_access:?}"
        ));
    }
    // A depth texture takes a `Depth` producer and any other texture an
    // image of any ValueType: see `127-Depth Texture Type.md`.
    let declared_data_type = data_type_of_binding(ty, slot.storage)?;
    // A column of colours with alpha or without: bound converted into what the shader declares
    // (`BufferData::to_gpu_buffer`), an alpha of 1 gained.
    let column_value_type = |data_type: &DataType| match data_type {
        DataType::Slot(slot_type) => slot_type.column_type().map(|column| *column.value_type()),
        DataType::Plumbing { .. } | DataType::AnyImage { .. } => None,
    };
    let same_column = column_value_type(data_type).is_some_and(|value_type| value_type.is_color())
        && column_value_type(data_type) == column_value_type(&declared_data_type);
    if !same_column
        && pin_type
            .connection_into(&PinType::Data(declared_data_type.clone()))
            .is_none()
    {
        return Err(internal_error!(
            "kind mismatch: the layout wants {ty:?}, fed by a {declared_data_type} producer, got a {data_type} producer"
        ));
    }
    Ok(match ty {
        wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            ..
        } => BindingResource::UniformBuffer(InputPin::new(from)),
        wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { .. },
            ..
        } => {
            // A slot can carry any access (`binding_slot`), so this is the
            // one guard against it.
            if access == BindingAccess::Write(WriteMode::Overwrite) {
                return Err(internal_error!(
                    "a storage buffer cannot be overwritten: WGSL has no write-only storage buffer, so its content may be read"
                ));
            }
            // The ValueType is checked above; a column of it in any encoding the
            // runtime binds converted to `element` (`BufferData::to_gpu_buffer`).
            match slot
                .storage
                .internal_context("a storage buffer binding declares no content")?
            {
                StorageContent::Elements(element) => BindingResource::StorageBuffer {
                    buffer: InputPin::new(from),
                    element,
                    access,
                    counted_by: slot.counted_by,
                    length_read: slot.length_read,
                },
                StorageContent::Count => BindingResource::Count {
                    count: InputPin::new(from),
                    access,
                    bounded_by: slot.bounded_by,
                },
                // Bound as the words `OpPackRows` writes them.
                StorageContent::PackedRows => BindingResource::StorageBuffer {
                    buffer: InputPin::new(from),
                    element: Stored::INTEGER_U32,
                    access,
                    counted_by: slot.counted_by,
                    length_read: slot.length_read,
                },
            }
        }
        wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Depth,
            ..
        } => BindingResource::DepthTexture(InputPin::new(from)),
        wgpu::BindingType::Texture { .. } => BindingResource::Texture(InputPin::new(from)),
        wgpu::BindingType::StorageTexture { format, .. } => BindingResource::StorageTexture {
            image: InputPin::new(from),
            format: *format,
            access,
        },
        wgpu::BindingType::Sampler(_) => BindingResource::Sampler(InputPin::new(from)),
        // `data_type_of_binding` refused every other binding type.
        other => {
            return Err(internal_error!(
                "a binding of type {other:?} has no resource"
            ));
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{TextureSampling, binding_slot};
    use crate::pin::{NodeIndex, OutputPin, OutputPinAddress};
    use runtime::operations::prelude::{BindingLocation, DataType};
    use slots::{Encoding, SlotType};

    /// Whether a read-only storage array holding `storage` binds a producer of `fed`.
    fn binds(storage: StorageContent, fed: DataType) -> bool {
        let read_only_storage = wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only: true },
            has_dynamic_offset: false,
            min_binding_size: None,
        };
        let producer = OutputPin::new_typed(
            OutputPinAddress {
                node: NodeIndex(0),
                output: 0,
            },
            fed,
        );
        let slot = binding_slot(
            "rows",
            BindingLocation {
                group_index: 0,
                binding_index: 0,
            },
            BindingAccess::Read,
            TextureSampling::Ignored,
            Some(storage),
            producer,
        );
        binding_resource(&read_only_storage, &slot, Operand::Parameter(0)).is_ok()
    }

    /// Packed rows bind only where the shader's `array<u32>` is declared to hold them: never read
    /// as a column of integers, nor a column of integers read as them.
    #[test]
    fn packed_rows_bind_only_where_declared() {
        let integers = || DataType::Slot(SlotType::column_holding(&Encoding::Integer));
        let words = StorageContent::Elements(Stored::INTEGER_U32);
        assert!(binds(StorageContent::PackedRows, DataType::PACKED_ROWS));
        assert!(!binds(StorageContent::PackedRows, integers()));
        assert!(!binds(words, DataType::PACKED_ROWS));
        assert!(binds(words, integers()));
    }
}
