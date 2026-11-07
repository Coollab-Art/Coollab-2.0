use super::{TemplateSegment, parse_template};
use crate::prelude::*;
use values::prelude::*;

/// Assembles text from literal parts and `{name}` placeholders. It makes no
/// formatting decision of its own - every input is already text, produced by the
/// conversion node that owns that type's formatting options (`OpFloatToText`).
/// See `98-Pure Operations and Derived Versioning.md`.
#[derive(Debug, Clone, Hash)]
pub struct OpTextTemplateDesc {
    pub label: Option<String>,
    /// Raw template, placeholders included (e.g. `"{width} x {height} px"`).
    pub template: String,
    /// One entry per distinct `{name}` the template references.
    pub named_inputs: Vec<TextTemplateInput>,
}

/// A `{name}` referenced in a template, fed by a pin.
#[derive(Debug, Clone, Hash)]
pub struct TextTemplateInput {
    /// Name used in the template (e.g. "width" from `{width}`).
    pub name_in_template: String,
    pub pin: InputPin<DtyString>,
}

impl OpTextTemplateDesc {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        self.named_inputs
            .iter()
            .map(|input| input.pin.from)
            .collect()
    }
}

/// A parsed template segment with its placeholder already matched to the input
/// that feeds it, so `execute` only concatenates.
#[derive(Debug)]
enum ResolvedSegment {
    Literal(String),
    /// Index into `desc.named_inputs`.
    Placeholder(usize),
}

pub type OpTextTemplate = OpTextTemplateDesc;

impl OpTextTemplateDesc {
    /// The template parsed and matched to its inputs. This is also where a
    /// malformed template is reported: the node derives no pins from one, so
    /// nothing before this point had a reason to complain. Done when the op
    /// runs, which is when an input changed - a few microseconds next to the
    /// shaping and meshing the text goes through.
    fn segments(&self) -> Result<Vec<ResolvedSegment>> {
        let desc = self;
        parse_template(&desc.template)?
            .into_iter()
            .map(|segment| match segment {
                TemplateSegment::Literal(literal) => Ok(ResolvedSegment::Literal(literal)),
                TemplateSegment::Placeholder(name) => desc
                    .named_inputs
                    .iter()
                    .position(|input| input.name_in_template == name)
                    .map(ResolvedSegment::Placeholder)
                    .with_internal_context(|| {
                        format!(
                            "template references \"{{{name}}}\" but has no such input (compiler bug: the pins are derived from the template)"
                        )
                    }),
            })
            .collect()
    }
}

impl Operation for OpTextTemplate {
    fn label(&self) -> &str {
        self.label.as_deref().unwrap_or("Text Template")
    }

    fn execute(&self, ctx: &mut GpuContext) -> Result<Vec<Data>> {
        let mut text = String::new();
        for segment in self.segments()? {
            match segment {
                ResolvedSegment::Literal(literal) => text.push_str(&literal),
                ResolvedSegment::Placeholder(index) => {
                    let input = &self.named_inputs[index];
                    text.push_str(&ctx.resolve(&input.pin)?.0);
                }
            }
        }
        Ok(vec![Data::Value(Value::String(StringValue(text)))])
    }
}
