use crate::data_graph::DataNode;
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;

/// Evaluates a math expression to a single float. The expression refers to its
/// inputs by name with a `$` prefix (`floor($width/2.0)`), and **the pins are
/// derived from it**: one per distinct `$name`, named after that name, in order
/// of appearance. Wire them with `input_pin(name)`.
#[derive(Debug, Clone, DataNode)]
pub struct DtnMathExpression {
    pub label: Option<String>,
    /// Raw expression, `$`-prefixed names included. Not `pub`: the pins are
    /// derived from it, so it can only be set at construction.
    pub(crate) expression: String,
    pub(crate) named_inputs: Vec<InputPin<DtyFloat>>,
}

impl DtnMathExpression {
    pub fn new(expression: impl Into<String>) -> Self {
        let expression = expression.into();
        let named_inputs = names_used_in_expression(&expression)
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

/// Every `$name` an expression refers to, deduplicated, in order of appearance.
/// A name runs to the first character that can't be part of an identifier.
pub fn names_used_in_expression(expression: &str) -> Vec<String> {
    let mut names = Vec::new();
    let mut chars = expression.chars().peekable();
    while let Some(character) = chars.next() {
        if character != '$' {
            continue;
        }
        let mut name = String::new();
        while let Some(&next) = chars.peek() {
            if next.is_alphanumeric() || next == '_' {
                name.push(next);
                chars.next();
            } else {
                break;
            }
        }
        if !name.is_empty() && !names.contains(&name) {
            names.push(name);
        }
    }
    names
}

impl_ir_node!(DtnMathExpression => Float, MathExpression);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_extracted_in_order_and_deduplicated() {
        assert_eq!(names_used_in_expression("$WIDTH/2"), vec!["WIDTH"]);
        assert_eq!(
            names_used_in_expression("floor($WIDTH/$scale)"),
            vec!["WIDTH", "scale"]
        );
        assert_eq!(
            names_used_in_expression("$scale * $scale + $offset"),
            vec!["scale", "offset"]
        );
        assert!(names_used_in_expression("floor(1.0 + 2.0)").is_empty());
    }

    #[test]
    fn a_pin_is_declared_per_name_before_anything_is_wired() {
        let node = DtnMathExpression::new("$WIDTH * $scale");
        let names: Vec<_> = node
            .input_pins()
            .iter()
            .map(|pin| pin.name().to_owned())
            .collect();
        assert_eq!(names, vec!["WIDTH", "scale"]);
    }
}
