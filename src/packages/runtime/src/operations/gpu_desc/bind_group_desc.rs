use crate::operations::prelude::*;

#[derive(Debug, Clone)]
pub enum BindGroupEntryDesc {
    UniformBuffer(InputPin<data_type::UniformBuffer>),
    Texture2d(Texture2dDesc),
}

#[derive(Debug, Clone)]
pub struct BindGroupDesc {
    pub entries: Vec<BindGroupEntryDesc>,
}

#[derive(Debug, Clone)]
pub struct Texture2dDesc {
    pub source: InputPin<data_type::Image>,
    pub filter: wgpu::FilterMode,
    // TODO(RuntimeDesc) flags to tell which info we need to send in a UBO alongside? (width, height, aspect_ratio, inverse_aspect_ratio, color/alpha space??)
}

impl BindGroupDesc {
    /// The layout (binding shapes, in order) this bind group fits into - derived
    /// from the entries so the two can never drift out of sync. See
    /// `96-Bind Group Layout Derivation.md`.
    pub fn layout(&self) -> BindGroupLayoutDesc {
        BindGroupLayoutDesc {
            entries: self
                .entries
                .iter()
                .map(|entry| match entry {
                    BindGroupEntryDesc::UniformBuffer(_) => BindGroupLayoutEntryDesc::UniformBuffer,
                    BindGroupEntryDesc::Texture2d(_) => BindGroupLayoutEntryDesc::Texture2D,
                })
                .collect(),
        }
    }

    /// Feeds each entry's source `OutputPinRef` to `push` (in bind-group order),
    /// for the consumer's input enumeration.
    pub fn collect_inputs(&self, push: &mut impl FnMut(OutputPinRef)) {
        for entry in &self.entries {
            match entry {
                BindGroupEntryDesc::UniformBuffer(pin) => push(pin.from),
                BindGroupEntryDesc::Texture2d(desc) => push(desc.source.from),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_derives_in_entry_order() {
        let dummy = OutputPinRef::Source(SourceIndex(0));
        let desc = BindGroupDesc {
            entries: vec![
                BindGroupEntryDesc::UniformBuffer(InputPin::new(dummy)),
                BindGroupEntryDesc::Texture2d(Texture2dDesc {
                    source: InputPin::new(dummy),
                    filter: wgpu::FilterMode::Linear,
                }),
                BindGroupEntryDesc::Texture2d(Texture2dDesc {
                    source: InputPin::new(dummy),
                    filter: wgpu::FilterMode::Nearest,
                }),
            ],
        };
        let kinds: Vec<_> = desc
            .layout()
            .entries
            .iter()
            .map(|entry| match entry {
                BindGroupLayoutEntryDesc::UniformBuffer => "ubo",
                BindGroupLayoutEntryDesc::Texture2D => "tex",
            })
            .collect();
        assert_eq!(kinds, vec!["ubo", "tex", "tex"]);
    }
}
