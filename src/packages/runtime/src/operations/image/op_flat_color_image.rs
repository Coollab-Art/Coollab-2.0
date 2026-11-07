use crate::prelude::*;

#[derive(Debug, Clone, Hash)]
pub struct OpFlatColorImageDesc {
    pub label: Option<String>,
    pub color: InputPin<DtyColor>,
    pub size: InputPin<DtyImageSize>,
}

impl OpFlatColorImageDesc {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        vec![self.color.from, self.size.from]
    }
}

pub type OpFlatColorImage = OpFlatColorImageDesc;

impl Operation for OpFlatColorImageDesc {
    fn label(&self) -> &str {
        self.label.as_deref().unwrap_or("FlatColorImage")
    }

    fn execute(&mut self, ctx: &mut GpuContext) -> Result<Vec<Data>> {
        let color = ctx.resolve(&self.color)?;
        let size = ctx.resolve(&self.size)?.0;
        Ok(vec![Data::Image(ImageData::flat_color(
            ctx.output_key(0),
            color.r,
            color.g,
            color.b,
            color.a,
            size,
        ))])
    }
}
