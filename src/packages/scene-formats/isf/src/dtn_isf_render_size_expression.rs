use compiler::data_graph::*;
use compiler::ir::*;
use compiler::pin::*;
use runtime::operations::prelude::*;
use utils::OptionExt;
use utils::Result;

/// An ISF pass's output size: a `WIDTH`/`HEIGHT` expression pair evaluated to an
/// `ImageSize`.
/// - `$WIDTH`/`$HEIGHT` always mean the ambient render size, never a declared
///   INPUT that happens to carry one of those names;
/// - a dimension with no expression *is* the corresponding render-size dimension.
///
/// See `140-Render Size Expression as Generic Nodes.md`.
#[derive(Debug, Clone, DataNode)]
pub struct DtnIsfRenderSizeExpression {
    pub label: Option<String>,
    width: Option<DimensionExpression>,
    height: Option<DimensionExpression>,
    /// One pin per `$name` the expressions reference, `$WIDTH`/`$HEIGHT` aside,
    /// derived from those expressions in `new` and named after the `$name`.
    named_inputs: Vec<InputPin<DtyFloat>>,
}

/// One dimension's expression, translated out of the ISF spelling once at
/// construction. Both the pin derivation and the expansion read it, so neither
/// re-runs the translation nor re-parses the placeholders.
#[derive(Debug, Clone)]
struct DimensionExpression {
    template: String,
    /// Every `{name}` the template references, `WIDTH`/`HEIGHT` included.
    names: Vec<String>,
}

impl DimensionExpression {
    fn new(isf_expression: &str) -> Self {
        let template = isf_expression_as_template(isf_expression);
        let names = names_used_in_template(&template);
        Self { template, names }
    }
}

impl DtnIsfRenderSizeExpression {
    /// `None` for a dimension means "use the render size's own".
    pub fn new(width: Option<String>, height: Option<String>) -> Self {
        let width = width.as_deref().map(DimensionExpression::new);
        let height = height.as_deref().map(DimensionExpression::new);

        let mut names: Vec<String> = Vec::new();
        for expression in [&width, &height].into_iter().flatten() {
            for name in &expression.names {
                // `$WIDTH`/`$HEIGHT` get no pin: they are the ambient render
                // size, so no INPUT can supply them.
                if render_size_dimension(name).is_none() && !names.contains(name) {
                    names.push(name.clone());
                }
            }
        }
        Self {
            label: None,
            width,
            height,
            named_inputs: names.into_iter().map(InputPin::new).collect(),
        }
    }

    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("size", DataType::ImageSize)]
    }
}

impl TypedDataNode for DtnIsfRenderSizeExpression {
    type Outputs = Result<OutputPin<DtyImageSize>>;

    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        let mut render_size = RenderSizeComponents::new();
        let mut dimension = |graph: &mut IrGraph,
                             expression: &Option<DimensionExpression>,
                             dimension: Dimension|
         -> Result<OutputPin<DtyInt>> {
            let Some(expression) = expression else {
                return Ok(render_size.pixels(graph, dimension));
            };
            let evaluated = {
                let mut math = DtnMathExpression::new(&expression.template);
                for name in &expression.names {
                    let producer = match render_size_dimension(name) {
                        Some(dimension) => render_size.as_float(graph, dimension)?,
                        None => {
                            let pin = self
                                .named_inputs
                                .iter()
                                .find(|pin| &pin.name == name)
                                .with_context(|| format!("no input named '${name}'"))?;
                            pin.require_producer()?
                        }
                    };
                    math.input_pin(name)?.connect(producer)?;
                }
                graph.add_node(math)
            };
            let mut rounded = DtnConvertFloatToInt::new(RoundingMode::Round); // Round, to match the official implementation
            rounded.float.connect(evaluated);
            Ok(graph.add_node(rounded))
        };

        let width = dimension(graph, &self.width, Dimension::Width)?;
        let height = dimension(graph, &self.height, Dimension::Height)?;

        let mut size = DtnImageSizeFromComponents::new();
        size.label = self.label;
        size.width.connect(width);
        size.height.connect(height);
        Ok(graph.add_node(size))
    }
}

/// Which dimension of the render size an expression or a pass size reads.
#[derive(Debug, Clone, Copy)]
enum Dimension {
    Width,
    Height,
}

/// The ambient render size split into numbers, each node added on first use so a
/// pass that reads neither dimension doesn't carry them, and a dimension used by
/// both a `$WIDTH` and the composer doesn't get two converts.
#[derive(Default)]
struct RenderSizeComponents {
    width: ComponentNodes,
    height: ComponentNodes,
}

#[derive(Default)]
struct ComponentNodes {
    pixels: Option<OutputPin<DtyInt>>,
    as_float: Option<OutputPin<DtyFloat>>,
}

impl RenderSizeComponents {
    fn new() -> Self {
        Self::default()
    }

    /// The dimension as a pixel count, which is what an `ImageSize` is made of.
    fn pixels(&mut self, graph: &mut IrGraph, dimension: Dimension) -> OutputPin<DtyInt> {
        if let Some(pixels) = self.nodes(dimension).pixels {
            return pixels;
        }
        let split = {
            let mut split = DtnSplitImageSize::new();
            split.size.connect(graph.add_node(DtnRenderSize));
            graph.add_node(split)
        };
        self.width.pixels = Some(split.width);
        self.height.pixels = Some(split.height);
        match dimension {
            Dimension::Width => split.width,
            Dimension::Height => split.height,
        }
    }

    /// The same dimension for an expression to do arithmetic on, through the
    /// explicit `Int -> Float` convert a `DtnMathExpression` pin requires.
    fn as_float(
        &mut self,
        graph: &mut IrGraph,
        dimension: Dimension,
    ) -> Result<OutputPin<DtyFloat>> {
        if let Some(cached) = self.nodes(dimension).as_float {
            return Ok(cached);
        }
        let pixels = self.pixels(graph, dimension);
        let as_float = {
            let mut convert = DtnConvertTo::<DtyFloat>::new_from(DataType::Int);
            convert.input.connect(pixels)?;
            graph.add_node(convert)
        };
        self.nodes(dimension).as_float = Some(as_float);
        Ok(as_float)
    }

    fn nodes(&mut self, dimension: Dimension) -> &mut ComponentNodes {
        match dimension {
            Dimension::Width => &mut self.width,
            Dimension::Height => &mut self.height,
        }
    }
}

fn render_size_dimension(name: &str) -> Option<Dimension> {
    match name {
        "WIDTH" => Some(Dimension::Width),
        "HEIGHT" => Some(Dimension::Height),
        _ => None,
    }
}

/// The same expression written in our own placeholder syntax: `$name` becomes
/// `{name}`, and a brace already in the text is doubled so it stays literal. The
/// `$` spelling is the ISF format's, not ours, so it is translated here at the
/// import boundary and appears nowhere past it. A name runs to the first
/// character that can't be part of an identifier.
fn isf_expression_as_template(expression: &str) -> String {
    let mut template = String::new();
    let mut characters = expression.chars().peekable();
    while let Some(character) = characters.next() {
        match character {
            '{' | '}' => {
                template.push(character);
                template.push(character);
            }
            '$' => {
                let mut name = String::new();
                while let Some(&next) = characters.peek() {
                    if next.is_alphanumeric() || next == '_' {
                        name.push(next);
                        characters.next();
                    } else {
                        break;
                    }
                }
                match name.is_empty() {
                    // A lone `$` references nothing; leave it in place for the
                    // expression parser to reject with the author's own text.
                    true => template.push('$'),
                    false => template.push_str(&format!("{{{name}}}")),
                }
            }
            _ => template.push(character),
        }
    }
    template
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pin_names(node: &DtnIsfRenderSizeExpression) -> Vec<String> {
        node.input_pins()
            .iter()
            .map(|pin| pin.name().to_owned())
            .collect()
    }

    /// The pins exist before anything is wired, which is what lets the editor
    /// show them and the variables plugger offer them.
    #[test]
    fn a_pin_is_declared_per_referenced_input() {
        let node = DtnIsfRenderSizeExpression::new(
            Some("$WIDTH * $scale".to_owned()),
            Some("$HEIGHT / $scale + $offset".to_owned()),
        );
        assert_eq!(pin_names(&node), vec!["scale", "offset"]);
    }

    /// `$WIDTH` means the render size even when an INPUT is named `WIDTH`, so it
    /// gets no pin and nothing can feed it.
    #[test]
    fn an_input_named_width_does_not_shadow_the_render_size() {
        let node = DtnIsfRenderSizeExpression::new(Some("$WIDTH/2".to_owned()), None);
        assert!(pin_names(&node).is_empty());
        assert!(IrGraph::new().add_node(node).is_ok());
    }

    #[test]
    fn an_isf_expression_is_translated_into_our_placeholder_syntax() {
        assert_eq!(
            isf_expression_as_template("floor($WIDTH/$scale)"),
            "floor({WIDTH}/{scale})"
        );
        assert_eq!(isf_expression_as_template("max(1.0, 2.0)"), "max(1.0, 2.0)");
        // A brace an author somehow wrote stays literal rather than becoming a
        // placeholder we then fail to parse.
        assert_eq!(isf_expression_as_template("{$a}"), "{{{a}}}");
    }

    #[test]
    fn an_unwired_named_input_is_an_error() {
        let node = DtnIsfRenderSizeExpression::new(Some("$WIDTH * $scale".to_owned()), None);
        assert_eq!(pin_names(&node), vec!["scale"]);
        assert!(IrGraph::new().add_node(node).is_err());
    }
}
