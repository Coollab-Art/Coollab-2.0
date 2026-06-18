use crate::prelude::*;
use values::prelude::Value;

#[derive(Debug, Clone)]
pub struct OpFlatColorDesc {
    pub label: Option<String>,
    pub color: InputPin<data_type::Color>,
}

impl OpFlatColorDesc {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        vec![self.color.from]
    }
}

/// The runtime op has no state beyond its desc, so it *is* the desc. Stateful
/// ops instead embed the desc as a field. See `91-IrNode Unification.md`.
pub type OpFlatColor = OpFlatColorDesc;

impl Operation for OpFlatColorDesc {
    fn label(&self) -> &str {
        self.label.as_deref().unwrap_or("FlatColor")
    }

    fn execute(&mut self, ctx: &mut GpuContext) -> Result<Data> {
        let value = ctx.resolve_value(self.color.from)?;
        let Value::Color(color) = value else {
            return Err(format!(
                "FlatColor color pin fed by non-Color value {value:?} (compiler bug)"
            )
            .into());
        };
        Ok(Data::Image(
            ctx.image_library
                .get_flat_color(color.r, color.g, color.b, color.a),
        ))
    }

    fn kind(&self) -> OpKind {
        OpKind::Cpu
    }

    fn version(&self, ctx: &ResolveContext) -> Result<OpVersion> {
        ctx.version_from_inputs(&self.inputs())
    }
}
