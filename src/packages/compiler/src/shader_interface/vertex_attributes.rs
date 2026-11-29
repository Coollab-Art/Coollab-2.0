//! Assembles a vertex stage's reflected `@location` inputs into the buffer
//! layouts a pipeline binds - the vertex-side sibling of `bind_group_layouts`.
//! The shader is the source of truth: a buffer is described by *which*
//! attributes it feeds, and the formats, offsets, stride and element count all
//! follow from their declared types.

use super::reflect::{VertexAttribute, reflect_vertex_attributes};
use runtime::gpu::shader_type::ShaderType;
use runtime::operations::prelude::VertexBufferLayoutDesc;
use runtime::operations::wgpu;
use slots::Encoding;
use utils::{Result, internal_error, list_by_similarity};

/// A vertex stage's `@location` inputs, in location order. Attributes are
/// addressed by index into this set, so a caller resolves names once
/// (`resolve`) and keeps the indices - which is why the type is crate-private:
/// every index method trusts its argument to have come from `resolve` on *this*
/// set, an invariant only a caller inside the crate is in a position to keep.
#[derive(Debug, Clone)]
pub(crate) struct VertexAttributes(Vec<VertexAttribute>);

impl VertexAttributes {
    pub fn reflect(module: &naga::Module) -> Result<Self> {
        Ok(Self(reflect_vertex_attributes(module)?))
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn name(&self, index: usize) -> &str {
        &self.0[index].name
    }

    /// Declares that the buffer feeding the attribute `name` holds it as
    /// `encoding`, which its reflected type cannot tell (a colour in a
    /// `vec4f`): a vertex fetch converts nothing, so its producer writes it
    /// so (`Self::encoding`). Errs when the shader declares the attribute as
    /// another type.
    pub fn declare(&mut self, name: &str, encoding: Encoding) -> Result<()> {
        let [index] = self.resolve(&[name])?[..] else {
            return Err(internal_error!("one name resolves to one attribute"));
        };
        let attribute = &mut self.0[index];
        let (declared, reflected) = (
            ShaderType::of(&encoding),
            ShaderType::of(&attribute.encoding),
        );
        if declared.is_none() || declared != reflected {
            return Err(internal_error!(
                "the '{name}' vertex attribute is declared a {declared:?}, but the shader reads a {reflected:?}"
            ));
        }
        attribute.encoding = encoding;
        Ok(())
    }

    /// What the buffer feeding the attribute `name` holds for it, as reflected
    /// or declared (`Self::declare`).
    pub fn encoding(&self, name: &str) -> Result<Encoding> {
        let [index] = self.resolve(&[name])?[..] else {
            return Err(internal_error!("one name resolves to one attribute"));
        };
        Ok(self.0[index].encoding)
    }

    /// Attribute names to indices into this set. Errs on an empty list, or a
    /// name the shader doesn't declare.
    pub fn resolve(&self, names: &[&str]) -> Result<Vec<usize>> {
        if names.is_empty() {
            return Err(internal_error!(
                "a vertex buffer must hold at least one attribute"
            ));
        }
        names
            .iter()
            .map(|name| {
                self.0
                    .iter()
                    .position(|declared| declared.name == *name)
                    .ok_or_else(|| {
                        internal_error!(
                            "the vertex shader declares no '{name}' input. It declares: {}",
                            list_by_similarity(
                                name,
                                self.0.iter().map(|declared| declared.name.as_str())
                            )
                        )
                    })
            })
            .collect()
    }

    /// The layout of one buffer holding `indices` tightly packed in the order
    /// given.
    ///
    /// Tight packing is legal even with a `vec3` in the mix: vertex buffers are
    /// **not** std140, where a `vec3` pads to 16. wgpu only requires the stride to
    /// be a multiple of `VERTEX_ALIGNMENT` (4) and each offset a multiple of
    /// `format.size().min(4)` - which is 4 for every `Float32xN`, since even
    /// `Float32x3`'s 12 bytes clamp to 4. So `vec3, vec2, vec3` packs at offsets
    /// 0, 12, 20 with stride 32, with no padding anywhere.
    pub fn buffer_layout(
        &self,
        indices: &[usize],
        step_mode: wgpu::VertexStepMode,
    ) -> Result<VertexBufferLayoutDesc> {
        let mut offset = 0;
        let mut attributes = Vec::new();
        for index in indices {
            let attribute = &self.0[*index];
            attributes.push(wgpu::VertexAttribute {
                offset,
                shader_location: attribute.shader_location,
                format: attribute.format()?,
            });
            offset += (attribute.components * std::mem::size_of::<f32>()) as wgpu::BufferAddress;
        }
        Ok(VertexBufferLayoutDesc {
            array_stride: offset,
            step_mode,
            attributes,
        })
    }

    /// How many vertices (or instances) `data` covers, from the floats each
    /// element contributes to `indices`. Errs when the two don't divide - the
    /// shader's declared attribute widths are the contract the buffer must
    /// meet, not a hint wgpu is free to pad out (`143-Geometry Pass Everywhere.md`).
    pub fn element_count(&self, indices: &[usize], data: &[f32]) -> Result<u32> {
        let floats_per_element: usize = indices.iter().map(|index| self.0[*index].components).sum();
        // Zero only for an empty `indices`, which `resolve` already rejects -
        // guarded anyway so the division below can never be by zero.
        debug_assert!(floats_per_element != 0);
        if floats_per_element == 0 || !data.len().is_multiple_of(floats_per_element) {
            return Err(internal_error!(
                "the '{}' vertex buffer holds {} floats, which its {floats_per_element} per element do not divide",
                self.names(indices),
                data.len()
            ));
        }
        Ok((data.len() / floats_per_element) as u32)
    }

    pub fn names(&self, indices: &[usize]) -> String {
        indices
            .iter()
            .map(|index| self.0[*index].name.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn attributes(wgsl: &str) -> VertexAttributes {
        VertexAttributes::reflect(&naga::front::wgsl::parse_str(wgsl).unwrap()).unwrap()
    }

    /// The packing rule the doc comment describes: a `vec3` takes 12 bytes, not
    /// the 16 std140 would pad it to.
    #[test]
    fn attributes_pack_tightly_without_vec3_padding() {
        let attributes = attributes(
            r"
@vertex
fn main(
    @location(0) position: vec3f,
    @location(1) uv: vec2f,
    @location(2) normal: vec3f,
) -> @builtin(position) vec4f {
    return vec4f(position + normal, uv.x);
}
",
        );
        let indices = attributes.resolve(&["position", "uv", "normal"]).unwrap();
        let layout = attributes
            .buffer_layout(&indices, wgpu::VertexStepMode::Vertex)
            .unwrap();
        assert_eq!(layout.array_stride, 32);
        assert_eq!(
            layout
                .attributes
                .iter()
                .map(|attribute| (
                    attribute.offset,
                    attribute.shader_location,
                    attribute.format
                ))
                .collect::<Vec<_>>(),
            vec![
                (0, 0, wgpu::VertexFormat::Float32x3),
                (12, 1, wgpu::VertexFormat::Float32x2),
                (20, 2, wgpu::VertexFormat::Float32x3),
            ]
        );
    }

    /// The buffer's slot order is the order the names were given, not the
    /// shader's location order.
    #[test]
    fn attributes_pack_in_the_order_given_not_location_order() {
        let attributes = attributes(
            r"
@vertex
fn main(@location(0) position: vec2f, @location(1) weight: f32) -> @builtin(position) vec4f {
    return vec4f(position, weight, 1.0);
}
",
        );
        let indices = attributes.resolve(&["weight", "position"]).unwrap();
        let layout = attributes
            .buffer_layout(&indices, wgpu::VertexStepMode::Instance)
            .unwrap();
        assert_eq!(layout.step_mode, wgpu::VertexStepMode::Instance);
        assert_eq!(layout.array_stride, 12);
        assert_eq!(
            layout
                .attributes
                .iter()
                .map(|attribute| (attribute.offset, attribute.shader_location))
                .collect::<Vec<_>>(),
            vec![(0, 1), (4, 0)]
        );
    }

    #[test]
    fn resolving_an_undeclared_or_empty_attribute_list_errors() {
        let attributes = attributes(
            r"
@vertex
fn main(@location(0) position: vec2f) -> @builtin(position) vec4f {
    return vec4f(position, 0.0, 1.0);
}
",
        );
        assert!(attributes.resolve(&["colour"]).is_err());
        assert!(attributes.resolve(&[]).is_err());
    }

    /// A colour is a `vec4f` to the shader: declared one, the attribute holds
    /// it; declared in a type the shader does not read, it errs.
    #[test]
    fn an_attribute_is_declared_only_as_an_encoding_of_its_type() {
        use slots::{AlphaEncoding, ColorRange, ColorSpace, ColorStorage, FloatWidth};
        let mut attributes = attributes(
            r"
@vertex
fn main(@location(0) position: vec2f, @location(1) color: vec4f) -> @builtin(position) vec4f {
    return vec4f(position, 0.0, 1.0) * color;
}
",
        );
        let color = Encoding::Color {
            storage: ColorStorage::float(FloatWidth::F32, ColorRange::InRange),
            space: ColorSpace::LinearSrgb,
            alpha: AlphaEncoding::Straight,
        };
        assert_eq!(
            attributes.encoding("color").unwrap(),
            Encoding::Vector4(FloatWidth::F32)
        );
        attributes.declare("color", color).unwrap();
        assert_eq!(attributes.encoding("color").unwrap(), color);
        assert!(attributes.declare("position", color).is_err());
    }

    #[test]
    fn element_count_divides_by_the_floats_the_attributes_declare() {
        let attributes = attributes(
            r"
@vertex
fn main(@location(0) position: vec2f, @location(1) color: vec4f) -> @builtin(position) vec4f {
    return vec4f(position, 0.0, 1.0) * color;
}
",
        );
        let indices = attributes.resolve(&["position", "color"]).unwrap();
        assert_eq!(attributes.element_count(&indices, &[0.0; 18]).unwrap(), 3);
        // 20 floats is not a multiple of the 6 an element holds.
        assert!(attributes.element_count(&indices, &[0.0; 20]).is_err());
    }
}
