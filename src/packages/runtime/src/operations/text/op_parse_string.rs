use crate::prelude::*;
use values::prelude::{StringValue, Value};

#[derive(Debug, Clone, Hash)]
pub struct OpParseString {
    pub label: Option<String>,
    pub data: InputPin<DtyBytes>,
}

impl OpParseString {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        vec![self.data.from]
    }
}

impl Execute for OpParseString {
    fn label(&self) -> &str {
        self.label.as_deref().unwrap_or("Parse String")
    }

    fn execute(&self, ctx: &mut GpuContext) -> Result<OpOutput> {
        let bytes = ctx.resolve(&self.data)?.0;
        let string = String::from_utf8(bytes.to_vec())
            .context("ParseString failed to parse bytes as UTF-8")?;
        Ok(OpOutput::Ready(vec![Data::Value(Value::String(
            StringValue(string),
        ))]))
    }
}
