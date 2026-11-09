//! A pass's bindings and a pipeline's layouts, checked against each other
//! here rather than as a wgpu validation error when the pass runs.

use super::*;
use runtime::operations::wgpu;
use utils::ResultExt;

impl Codegen<'_> {
    /// The pass's bindings, verified to cover its pipeline's layouts exactly,
    /// kind and access included. In the order the pass lists them. See
    /// `226-Compute Pins and Pass-Built Bind Groups.md` and
    /// `121-Render Pass Bind Group Indices.md`.
    pub(super) fn codegen_bindings(
        &mut self,
        pipeline: OutputPinRef,
        slots: &[BindingSlot],
    ) -> Result<Vec<Binding>> {
        // Resolve every pin up front: the layout lookups below borrow
        // `self.out`, which `resolve_pin` mutates.
        let mut resolved = Vec::with_capacity(slots.len());
        for slot in slots {
            resolved.push(self.resolve_pin(&slot.resource)?);
        }
        let declared = self.declared_bindings(pipeline)?;
        let types = declared_types_of_slots(&declared, slots)?;
        for ((slot, from), ty) in slots.iter().zip(&resolved).zip(&types) {
            self.verify_storage_usage(ty, *from, &slot.name)?;
        }
        slots
            .iter()
            .zip(resolved)
            .zip(types)
            .map(|((slot, from), ty)| {
                Ok(Binding {
                    location: slot.location,
                    resource: binding_resource(ty, slot.access, slot.resource.data_type(), from)
                        .with_context(|| format!("binding '{}'", slot.name))?,
                })
            })
            .collect()
    }

    /// A storage texture fed straight by an `UninitializedImage` needs it to
    /// have the `STORAGE_BINDING` usage: without it, the runtime silently
    /// copies the image into one that has it, every run. A producer further
    /// away is not checked.
    fn verify_storage_usage(
        &self,
        ty: &wgpu::BindingType,
        from: OutputPinRef,
        name: &str,
    ) -> Result<()> {
        let wgpu::BindingType::StorageTexture { .. } = ty else {
            return Ok(());
        };
        let OutputPinRef::Operation { op, .. } = from else {
            return Ok(());
        };
        if let Some(Operation::UninitializedImage(image)) = self.out.operations.get(op.0)
            && !image
                .extra_usage
                .contains(wgpu::TextureUsages::STORAGE_BINDING)
        {
            return Err(internal_error!(
                "the storage texture '{name}' is fed by an uninitialized image without the STORAGE_BINDING usage, which the runtime would copy into one that has it every run"
            ));
        }
        Ok(())
    }

    /// Every binding the layouts `pipeline` links declare, with its type.
    fn declared_bindings(
        &self,
        pipeline: OutputPinRef,
    ) -> Result<Vec<(BindingLocation, wgpu::BindingType)>> {
        let mut declared = Vec::new();
        for (group_index, layout) in self.pipeline_layouts(pipeline)?.into_iter().enumerate() {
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
        pipeline: OutputPinRef,
    ) -> Result<Vec<Option<InputPin<DtyBindGroupLayout>>>> {
        let OutputPinRef::Operation { op, .. } = pipeline else {
            return Err(internal_error!(
                "a pass's 'pipeline' pin must be fed by a pipeline"
            ));
        };
        match self.out.operations.get(op.0) {
            Some(Operation::RenderPipeline(pipeline)) => Ok(pipeline.bind_group_layouts.clone()),
            Some(Operation::ComputePipeline(pipeline)) => Ok(pipeline.bind_group_layouts.clone()),
            _ => Err(internal_error!(
                "a pass's 'pipeline' pin must be fed by a pipeline"
            )),
        }
    }

    /// The entries of the layout a pipeline's layout pin reads.
    fn layout_entries(&self, layout: OutputPinRef) -> Result<Vec<wgpu::BindGroupLayoutEntry>> {
        let OutputPinRef::Operation { op, .. } = layout else {
            return Err(internal_error!(
                "a pipeline's layout pins must be fed by BindGroupLayouts"
            ));
        };
        let Some(Operation::BindGroupLayout(layout_op)) = self.out.operations.get(op.0) else {
            return Err(internal_error!(
                "a pipeline's layout pins must be fed by BindGroupLayouts"
            ));
        };
        Ok(layout_op.layout.entries.clone())
    }

    /// A pipeline op's layout array is positional (index = `@group(N)`, a wgpu
    /// requirement; `None` is an empty group), rebuilt here from the node's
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
fn declared_types_of_slots<'a>(
    declared: &'a [(BindingLocation, wgpu::BindingType)],
    slots: &[BindingSlot],
) -> Result<Vec<&'a wgpu::BindingType>> {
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
        types.push(ty);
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

/// The `BindingResource` for a producer of `data_type` bound at a layout
/// entry of type `ty`. Errs when the kinds or the access disagree.
fn binding_resource(
    ty: &wgpu::BindingType,
    access: BindingAccess,
    data_type: DataType,
    from: OutputPinRef,
) -> Result<BindingResource> {
    let declared_access = BindingAccess::of(ty);
    if access.is_write() != declared_access.is_write() {
        return Err(internal_error!(
            "the pass binds it as {access:?}, but the shader declares it {declared_access:?}"
        ));
    }
    Ok(match (ty, data_type) {
        (
            wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                ..
            },
            DataType::UniformBuffer,
        ) => BindingResource::UniformBuffer(InputPin::new(from)),
        (
            wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { .. },
                ..
            },
            DataType::StorageBuffer,
        ) => {
            // The backstop for a hand-built slot: `DtnComputePass`'s own
            // methods cannot express it.
            if access == BindingAccess::Write(WriteMode::Overwrite) {
                return Err(internal_error!(
                    "a storage buffer cannot be overwritten: WGSL has no write-only storage buffer, so its content may be read"
                ));
            }
            BindingResource::StorageBuffer {
                buffer: InputPin::new(from),
                access,
            }
        }
        (
            wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Depth,
                ..
            },
            DataType::Depth,
        ) => BindingResource::DepthTexture(InputPin::new(from)),
        // Any non-depth texture binding takes a color `Image` producer; the
        // guard keeps a color image out of a depth binding (and the arm above
        // keeps depth out of a color binding). See `127-Depth Texture Type.md`.
        (wgpu::BindingType::Texture { sample_type, .. }, DataType::Image)
            if *sample_type != wgpu::TextureSampleType::Depth =>
        {
            BindingResource::Texture(InputPin::new(from))
        }
        (wgpu::BindingType::StorageTexture { format, .. }, DataType::Image) => {
            BindingResource::StorageTexture {
                image: InputPin::new(from),
                format: *format,
                access,
            }
        }
        (wgpu::BindingType::Sampler(_), DataType::Sampler) => {
            BindingResource::Sampler(InputPin::new(from))
        }
        (ty, data_type) => {
            return Err(internal_error!(
                "kind mismatch: the layout wants {ty:?}, got a {data_type:?} producer"
            ));
        }
    })
}
