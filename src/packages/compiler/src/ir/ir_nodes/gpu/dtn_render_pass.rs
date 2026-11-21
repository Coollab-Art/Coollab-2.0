use crate::data_graph::{DataNode, TypedDataNode};
use crate::ir::ir_nodes::gpu::BindingSlot;
#[cfg(test)]
use crate::ir::ir_nodes::gpu::{TextureSampling, binding_slot};
use crate::ir::{IntoIrNode, IrGraph, IrNode};
#[cfg(test)]
use crate::pin::IntoOutputPin;
use crate::pin::{ConnectInto, InputPin, OutputPinSpec, OutputPins, connected_pin, same_as_pin};
use runtime::encoding_of_format;
use runtime::operations::prelude::*;
use runtime::operations::wgpu;
use slots::{ColorStorage, Encoding, MemberPath, RadianceUnit, Shape, SimpleType, SlotType};
use utils::{Result, internal_error, unsupported_error};

#[derive(Debug, Clone, DataNode)]
pub struct DtnRenderPass {
    pub label: Option<String>,
    pub pipeline: InputPin<DtyRenderPipeline>,
    /// Every resource the shader binds, each at its `@group(N) @binding(M)`.
    /// Order-independent. The pass builds its bind groups from them when it
    /// runs, on its pipeline's layouts; codegen errors unless they cover each
    /// layout exactly. An empty group simply has no binding.
    #[data_node(pin_in = "resource")]
    pub(crate) bindings: Vec<BindingSlot>,
    pub(crate) depth_stencil_attachment: Option<InputPin<DtyDepthStencilAttachment>>,
    /// Order-*dependent*, unlike `bindings`: slot N is the fragment shader's
    /// `@location(N)`, and must line up with the connected pipeline's Nth
    /// `color_targets` entry. This DataNode holds no shader to check that against -
    /// it only sees a `RenderPipeline` through a pin - so a caller assembling one
    /// by hand owns the correspondence. `DtnMeshPass` is the composite that
    /// reflects the fragment stage and resolves attachments by name, and it is
    /// what feeds these in location order. See `147-Color Attachments by Name.md`.
    ///
    /// Each attachment's name becomes the matching output pin's name.
    #[data_node(pin_in = "attachment")]
    pub(crate) color_attachments: Vec<ColorAttachmentSlot>,
    pub(crate) vertex_buffers: Vec<InputPin<DtyVertexBuffer>>,
    pub(crate) index_buffer: Option<InputPin<DtyIndexBuffer>>,
    /// The (inclusive) lower bound of the drawn range. Unset = 0.
    pub(crate) vertex_start: Option<InputPin<DtyInteger>>,
    /// The (exclusive) upper bound of the drawn range; with `vertex_start` unset
    /// or 0, this is the number of vertices (or indices) drawn. Absent means
    /// "everything the buffers hold", which each buffer answers for itself -
    /// the index count when indices are bound, else the count the per-vertex
    /// buffers agree on. Connect it for a sub-range or an animated one. An
    /// end only known on the GPU draws indirectly (`OpRenderPass`).
    pub(crate) vertex_end: Option<InputPin<DtyCount>>,
    pub(crate) instance_start: Option<InputPin<DtyInteger>>,
    pub(crate) instance_end: Option<InputPin<DtyCount>>,
}

/// A colour attachment a pass renders into, and the type of the image it
/// renders: what the pass outputs for it, its attachment's image.
#[derive(Debug, Clone)]
pub(crate) struct ColorAttachmentSlot {
    pub(crate) attachment: InputPin<DtyColorAttachment>,
    pub(crate) image_type: SimpleType,
}

/// The type of an image a pipeline renders into a `format` target: what
/// that format stores, a colour format's a `Color`, unless its pass declares
/// it holds `Radiance` (`radiance_image_type_of_format`).
pub(crate) fn image_type_of_format(format: wgpu::TextureFormat) -> Result<SimpleType> {
    Ok(SimpleType::storing(
        &encoding_of_format(format)?,
        Shape::Image,
    ))
}

/// The type of an image of `Radiance` a pipeline renders into a `format`
/// target, which its pass declares: a float colour format's. Errs on any
/// other format, which can't hold `Radiance`.
pub(crate) fn radiance_image_type_of_format(format: wgpu::TextureFormat) -> Result<SimpleType> {
    match encoding_of_format(format)? {
        Encoding::Color {
            storage: ColorStorage::Float { width, .. },
            alpha,
            ..
        } => Ok(SimpleType::storing(
            &Encoding::radiance(width, RadianceUnit::Relative, alpha),
            Shape::Image,
        )),
        _ => Err(internal_error!("a {format:?} target can't hold `Radiance`")),
    }
}

impl DtnRenderPass {
    pub fn new() -> Self {
        Self::default()
    }

    /// Bind `producer` at `location` for the shader to read, `name` being the
    /// shader's name for the binding: any producer of the kind the layout
    /// declares there (checked at codegen). Codegen errors on a location the
    /// pipeline's layout doesn't declare, or bound twice. A render pass writes
    /// no binding. For tests: a texture bound this way is never given a mip chain,
    /// which binding resolution (`BindGroupLayouts`) decides for a real pass.
    #[cfg(test)]
    pub(crate) fn add_read_binding(
        &mut self,
        name: impl Into<String>,
        location: BindingLocation,
        producer: impl IntoOutputPin,
    ) {
        self.bindings.push(binding_slot(
            name,
            location,
            BindingAccess::Read,
            TextureSampling::Ignored,
            None,
            producer,
        ));
    }

    /// Bind resolved `slots` (`BindGroupLayouts::resolve_group_bindings`).
    /// Errs on a binding the shader writes, which a render pass cannot.
    pub fn add_bindings(&mut self, slots: Vec<BindingSlot>) -> Result<()> {
        for slot in slots {
            if slot.access.is_write() {
                return Err(unsupported_error!(
                    "the shader writes the storage binding '{}', but a render pass cannot write a storage binding yet",
                    slot.name
                ));
            }
            self.bindings.push(slot);
        }
        Ok(())
    }

    /// Add a color attachment the pass renders into, an image of
    /// `image_type`. `name` also names the matching output pin, of that type
    /// (select it later with `output_pin_named(name)`). Returns `()` for a
    /// statically-typed producer, `Result` for a runtime-typed one (e.g.
    /// another pass's `output_pin_named(name)`).
    pub fn add_color_attachment<P: ConnectInto<DtyColorAttachment>>(
        &mut self,
        name: impl Into<String>,
        producer: P,
        image_type: SimpleType,
    ) -> P::Output {
        let (attachment, result) = connected_pin(name, producer);
        self.color_attachments.push(ColorAttachmentSlot {
            attachment,
            image_type,
        });
        result
    }

    /// Add a vertex buffer (auto-named `vertex_buffer_N`).
    pub fn add_vertex_buffer<P: ConnectInto<DtyVertexBuffer>>(&mut self, producer: P) -> P::Output {
        let (pin, result) = connected_pin(
            format!("vertex_buffer_{}", self.vertex_buffers.len()),
            producer,
        );
        self.vertex_buffers.push(pin);
        result
    }

    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        let mut pins: Vec<OutputPinSpec> = self
            .color_attachments
            .iter()
            // Each colour output is its attachment's image, rendered into.
            .map(|slot| {
                let name = &slot.attachment.name;
                OutputPinSpec::new(
                    name.clone(),
                    DataType::Slot(SlotType::Simple(slot.image_type.clone())),
                )
                .with_produces(vec![(MemberPath::root(), same_as_pin(name))])
            })
            .collect();
        if self.depth_stencil_attachment.is_some() {
            pins.push(OutputPinSpec::new("depth", DataType::DEPTH_IMAGE));
        }
        pins
    }
}

/// Multi-output: `add_node` hands back a `OutputPins`; select an output with
/// `output_pin_named(name)` (or `output_pin()` when there is exactly one).
/// See `125-Multi-Output Operations.md`.
impl IntoIrNode for DtnRenderPass {
    fn into_node(self) -> IrNode {
        IrNode::RenderPass(Box::new(self))
    }
}

impl TypedDataNode for DtnRenderPass {
    type Outputs = OutputPins;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        graph.add_atomic(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use slots::TypeKind;

    /// A float colour target may be declared to hold `Radiance`; an 8-bit
    /// one, or one of numbers, can't hold it.
    #[test]
    fn only_a_float_colour_target_holds_radiance() {
        let radiance = radiance_image_type_of_format(wgpu::TextureFormat::Rgba16Float).unwrap();
        assert_eq!(*radiance.kind(), TypeKind::Radiance);
        assert!(radiance_image_type_of_format(wgpu::TextureFormat::Rgba8Unorm).is_err());
        assert!(radiance_image_type_of_format(wgpu::TextureFormat::R16Float).is_err());
    }
}
