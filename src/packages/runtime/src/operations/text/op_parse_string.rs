use crate::prelude::*;
use values::prelude::{StringValue, Value};

#[derive(Debug, Clone)]
pub struct OpParseStringDesc {
    pub label: Option<String>,
    pub data: InputPin<DtyBytes>,
}

impl OpParseStringDesc {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        vec![self.data.from]
    }
}

pub type OpParseString = OpParseStringDesc;

impl Operation for OpParseString {
    fn label(&self) -> &str {
        self.label.as_deref().unwrap_or("Parse String")
    }

    fn execute(&mut self, ctx: &mut GpuContext) -> Result<Vec<Data>> {
        let bytes = ctx.resolve_bytes(self.data.from)?;
        let string = String::from_utf8(bytes.to_vec())
            .map_err(|e| format!("ParseString failed to parse bytes as UTF-8: {e}"))?;
        Ok(vec![Data::Value(Value::String(StringValue(string)))])
    }

    fn kind(&self) -> OpKind {
        OpKind::Cpu
    }

    fn version(&self, ctx: &ResolveContext) -> Result<OpVersion> {
        ctx.version_from_inputs(&self.inputs())
    }
}
