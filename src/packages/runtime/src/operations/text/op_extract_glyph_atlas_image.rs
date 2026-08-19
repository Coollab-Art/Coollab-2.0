use crate::prelude::*;

/// Debug/test tap: the raw atlas bitmap as an image.
// TODO(Text) Phase 2: delete this op and give `GenerateGlyphAtlas` two outputs
// (image + glyph infos) instead.
#[derive(Debug, Clone)]
pub struct OpExtractGlyphAtlasImageDesc {
    pub label: Option<String>,
    pub atlas: InputPin<DtyGlyphAtlas>,
}

impl OpExtractGlyphAtlasImageDesc {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        vec![self.atlas.from]
    }
}

pub type OpExtractGlyphAtlasImage = OpExtractGlyphAtlasImageDesc;

impl Operation for OpExtractGlyphAtlasImageDesc {
    fn label(&self) -> &str {
        self.label.as_deref().unwrap_or("Extract Glyph Atlas Image")
    }

    fn execute(&mut self, ctx: &mut GpuContext) -> Result<Vec<Data>> {
        let atlas = ctx.resolve_glyph_atlas(self.atlas.from)?;
        Ok(vec![Data::Image(atlas.image.clone())])
    }

    fn kind(&self) -> OpKind {
        OpKind::Cpu
    }

    fn version(&self, ctx: &ResolveContext) -> Result<OpVersion> {
        ctx.version_from_inputs(&self.inputs())
    }
}
