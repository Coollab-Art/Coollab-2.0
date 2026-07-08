use crate::prelude::*;

#[derive(Debug, Clone)]
pub struct OpExtractGlyphAtlasImageDesc {
    pub label: Option<String>,
    pub atlas: InputPin<crate::prelude::Data>,
}

impl OpExtractGlyphAtlasImageDesc {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        vec![self.atlas.from]
    }
}

pub struct OpExtractGlyphAtlasImage {
    desc: OpExtractGlyphAtlasImageDesc,
}

impl std::fmt::Debug for OpExtractGlyphAtlasImage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OpExtractGlyphAtlasImage")
            .field("desc", &self.desc)
            .finish()
    }
}

impl OpExtractGlyphAtlasImage {
    pub fn new(desc: &OpExtractGlyphAtlasImageDesc) -> Self {
        Self {
            desc: desc.clone(),
        }
    }
}

impl Operation for OpExtractGlyphAtlasImage {
    fn label(&self) -> &str {
        self.desc.label.as_deref().unwrap_or("ExtractGlyphAtlasImage")
    }

    fn version(&self, ctx: &ResolveContext) -> Result<OpVersion> {
        ctx.version_from_inputs(&self.desc.inputs())
    }

    fn execute(&mut self, ctx: &mut GpuContext) -> Result<Data> {
        let atlas_data = ctx.resolve_data(self.desc.atlas.from)?;

        if let Data::GlyphAtlas(atlas) = atlas_data {
            Ok(Data::Image(atlas.image.clone()))
        } else {
            Err("OpExtractGlyphAtlasImage: Expected GlyphAtlas input".into())
        }
    }

    fn kind(&self) -> OpKind {
        OpKind::Cpu
    }
}
