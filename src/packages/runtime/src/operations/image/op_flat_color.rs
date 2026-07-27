use crate::prelude::*;
use values::prelude::Value;

#[derive(Debug, Clone)]
pub struct OpFlatColorDesc {
    pub label: Option<String>,
    pub color: InputPin<DtyColor>,
    pub size: InputPin<DtyImageSize>,
}

impl OpFlatColorDesc {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        vec![self.color.from, self.size.from]
    }
}

/// The runtime op has no state beyond its desc, so it *is* the desc. Stateful
/// ops instead embed the desc as a field. See `91-IrNode Unification.md`.
pub type OpFlatColor = OpFlatColorDesc;

impl Operation for OpFlatColorDesc {
    fn label(&self) -> &str {
        self.label.as_deref().unwrap_or("FlatColor")
    }

    fn execute(&mut self, ctx: &mut GpuContext) -> Result<Vec<Data>> {
        let value = ctx.resolve_value(self.color.from)?;
        let Value::Color(color) = value else {
            return Err(format!(
                "FlatColor color pin fed by non-Color value {value:?} (compiler bug)"
            )
            .into());
        };
        let size = {
            let value = ctx.resolve_value(self.size.from)?;
            let Value::ImageSize(size) = value else {
                return Err(format!(
                    "FlatColor size pin fed by non-ImageSize value {value:?} (compiler bug)"
                )
                .into());
            };
            size.0
        };
        Ok(vec![Data::Image(
            ctx.image_library
                .get_flat_color(color.r, color.g, color.b, color.a, size),
        )])
    }

    fn kind(&self) -> OpKind {
        OpKind::Cpu
    }

    fn version(&self, ctx: &ResolveContext) -> Result<OpVersion> {
        ctx.version_from_inputs(&self.inputs())
    }
}
