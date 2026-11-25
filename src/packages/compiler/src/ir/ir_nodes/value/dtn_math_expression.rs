use crate::data_graph::DataNode;
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;

/// Evaluates a math expression to a single float. The expression refers to its
/// inputs by `{name}` placeholder (`floor({width}/2.0)`), and **the pins are
/// derived from it**: one per distinct name, named after it, in order of
/// appearance. Wire them with `input_pin(name)`.
///
/// It shares its placeholder syntax with `DtnTextTemplate`, so a user only ever
/// learns one. ISF authors write `$WIDTH` instead, which is the ISF format's
/// spelling; `DtnIsfRenderSizeExpression` translates on import.
#[derive(Debug, Clone, DataNode)]
pub struct DtnMathExpression {
    pub label: Option<String>,
    /// Raw expression, placeholders included. Not `pub`: the pins are derived
    /// from it, so it can only be set at construction.
    pub(crate) expression: String,
    pub(crate) named_inputs: Vec<InputPin<DtyNumber>>,
}

impl DtnMathExpression {
    pub fn new(expression: impl Into<String>) -> Self {
        let expression = expression.into();
        let named_inputs = names_used_in_template(&expression)
            .into_iter()
            .map(InputPin::new)
            .collect();
        Self {
            label: None,
            expression,
            named_inputs,
        }
    }
}

impl_ir_node!(DtnMathExpression => DtyNumber, MathExpression);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pin::InputPinGroup;

    #[test]
    fn a_pin_is_declared_per_name_before_anything_is_wired() {
        let node = DtnMathExpression::new("{WIDTH} * {scale}");
        let names: Vec<_> = node
            .input_pins()
            .iter()
            .map(|pin| pin.name().to_owned())
            .collect();
        assert_eq!(names, vec!["WIDTH", "scale"]);
    }
}
