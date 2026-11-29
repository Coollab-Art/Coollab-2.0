use crate::hir_graph::HirNode;
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;

/// Assembles text from literal parts and `{name}` placeholders, and **the pins
/// are derived from the template**: one per distinct `{name}`, named after it, in
/// order of appearance. Wire them with `input_pin(name)`.
///
/// Every input is already text - the HirNode makes no formatting decision of its
/// own. Feed a float through `HirFloatToText`, which owns that choice.
#[derive(Debug, Clone, HirNode)]
pub struct HirTextTemplate {
    pub label: Option<String>,
    /// Raw template, placeholders included. Not `pub`: the pins are derived from
    /// it, so it can only be set at construction.
    pub(crate) template: String,
    pub(crate) named_inputs: Vec<InputPin<DtyText>>,
}

impl HirTextTemplate {
    pub fn new(template: impl Into<String>) -> Self {
        let template = template.into();
        let named_inputs = names_used_in_template(&template)
            .into_iter()
            .map(InputPin::new)
            .collect();
        Self {
            label: None,
            template,
            named_inputs,
        }
    }
}

impl_ir_node!(HirTextTemplate => DtyText, TextTemplate);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pin::InputPinGroup;

    #[test]
    fn a_pin_is_declared_per_name_before_anything_is_wired() {
        let node = HirTextTemplate::new("{width} x {height} px");
        let names: Vec<_> = node
            .input_pins()
            .iter()
            .map(|pin| pin.name().to_owned())
            .collect();
        assert_eq!(names, vec!["width", "height"]);
    }

    #[test]
    fn a_name_used_twice_declares_one_pin() {
        let node = HirTextTemplate::new("{x}, {y}, {x}");
        assert_eq!(node.input_pins().len(), 2);
    }
}
