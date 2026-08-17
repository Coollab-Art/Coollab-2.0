use super::{TemplateSegment, parse_template};
use crate::prelude::*;
use values::prelude::*;

/// Assembles text from literal parts and `{name}` placeholders. It makes no
/// formatting decision of its own - every input is already text, produced by the
/// conversion node that owns that type's formatting options (`OpFloatToText`).
/// See `98-Pure Operations and Derived Versioning.md`.
#[derive(Debug, Clone)]
pub struct OpTextTemplateDesc {
    pub label: Option<String>,
    /// Raw template, placeholders included (e.g. `"{width} x {height} px"`).
    pub template: String,
    /// One entry per distinct `{name}` the template references.
    pub named_inputs: Vec<TextTemplateInput>,
}

/// A `{name}` referenced in a template, fed by a pin.
#[derive(Debug, Clone)]
pub struct TextTemplateInput {
    /// Name used in the template (e.g. "width" from `{width}`).
    pub name_in_template: String,
    pub from: OutputPinRef,
}

impl OpTextTemplateDesc {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        self.named_inputs.iter().map(|input| input.from).collect()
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

#[derive(Debug)]
pub struct OpTextTemplate {
    desc: OpTextTemplateDesc,
    /// `desc.template` parsed and matched to its inputs once here rather than
    /// every frame. This is also where a malformed template is reported: the node
    /// derives no pins from one, so nothing before this point had a reason to
    /// complain.
    segments: Vec<ResolvedSegment>,
}

impl OpTextTemplate {
    pub fn new(desc: &OpTextTemplateDesc) -> Result<Self> {
        let segments = parse_template(&desc.template)?
            .into_iter()
            .map(|segment| match segment {
                TemplateSegment::Literal(literal) => Ok(ResolvedSegment::Literal(literal)),
                TemplateSegment::Placeholder(name) => desc
                    .named_inputs
                    .iter()
                    .position(|input| input.name_in_template == name)
                    .map(ResolvedSegment::Placeholder)
                    .ok_or_else(|| {
                        format!(
                            "template references \"{{{name}}}\" but has no such input (compiler bug: the pins are derived from the template)"
                        )
                        .into()
                    }),
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(Self {
            desc: desc.clone(),
            segments,
        })
    }
}

impl Operation for OpTextTemplate {
    fn label(&self) -> &str {
        self.desc.label.as_deref().unwrap_or("Text Template")
    }

    fn execute(&mut self, ctx: &mut GpuContext) -> Result<Vec<Data>> {
        let mut text = String::new();
        for segment in &self.segments {
            match segment {
                ResolvedSegment::Literal(literal) => text.push_str(literal),
                ResolvedSegment::Placeholder(index) => {
                    let input = &self.desc.named_inputs[*index];
                    let value = ctx.resolve_value(input.from)?;
                    let Value::String(string) = &value else {
                        return Err(format!(
                            "template input \"{{{}}}\" fed a {:?} (compiler bug: the pin is String-typed)",
                            input.name_in_template,
                            DataType::of_value(&value)
                        )
                        .into());
                    };
                    text.push_str(&string.0);
                }
            }
        }
        Ok(vec![Data::Value(Value::String(StringValue(text)))])
    }

    fn kind(&self) -> OpKind {
        OpKind::Cpu
    }

    fn version(&self, ctx: &ResolveContext) -> Result<OpVersion> {
        ctx.version_from_inputs(&self.desc.inputs())
    }
}
