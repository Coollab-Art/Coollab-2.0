use compiler::hir_graph::*;
use compiler::ir::*;
use compiler::pin::*;
use runtime::operations::prelude::*;
use slots::{InheritedRole, ResolvedConversion, Rounding, WireReading};
use utils::OptionExt;
use utils::Result;

/// An ISF pass's output size: a `WIDTH`/`HEIGHT` expression pair evaluated to an
/// `ImageSize`.
/// - `$WIDTH`/`$HEIGHT` always mean the ambient render size, never a declared
///   INPUT that happens to carry one of those names;
/// - a dimension with no expression *is* the corresponding render-size dimension.
///
/// See `140-Render Size Expression as Generic Nodes.md`.
#[derive(Debug, Clone, HirNode)]
pub struct HirIsfRenderSizeExpression {
    pub label: Option<String>,
    width: Option<DimensionExpression>,
    height: Option<DimensionExpression>,
    /// One pin per `$name` the expressions reference, `$WIDTH`/`$HEIGHT` aside,
    /// derived from those expressions in `new` and named after the `$name`.
    named_inputs: Vec<InputPin<DtyNumber>>,
    /// What `$WIDTH`/`$HEIGHT` and a dimension with no expression read.
    #[hir_node(inherited_role = InheritedRole::render_size())]
    pub render_size: InputPin<DtyImageSize>,
}

/// The INPUTS a `WIDTH`/`HEIGHT` expression pair reads, each once, in order: a `None` dimension
/// reads none.
pub(crate) fn inputs_read_by(width: Option<&str>, height: Option<&str>) -> Vec<String> {
    let expressions: Vec<DimensionExpression> = [width, height]
        .into_iter()
        .flatten()
        .map(DimensionExpression::new)
        .collect();
    named_inputs_of(&expressions)
}

/// Each `$name` `expressions` reference, once, in order, but `$WIDTH`/`$HEIGHT`: the ambient render
/// size, which no INPUT can supply.
fn named_inputs_of<'a>(
    expressions: impl IntoIterator<Item = &'a DimensionExpression>,
) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for expression in expressions {
        for name in &expression.names {
            if render_size_dimension(name).is_none() && !names.contains(name) {
                names.push(name.clone());
            }
        }
    }
    names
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

impl HirIsfRenderSizeExpression {
    /// `None` for a dimension means "use the render size's own".
    pub fn new(width: Option<&str>, height: Option<&str>) -> Self {
        let width = width.map(DimensionExpression::new);
        let height = height.map(DimensionExpression::new);
        let names = named_inputs_of([&width, &height].into_iter().flatten());
        hir_isf_render_size_expression_with_pins!({
            label: None,
            width,
            height,
            named_inputs: names.into_iter().map(InputPin::new).collect(),
        })
    }

    /// The pins named after a `$name` the expressions reference.
    pub fn named_inputs(&self) -> impl Iterator<Item = &str> {
        self.named_inputs.iter().map(|pin| pin.name.as_str())
    }

    // Feeds `HirNode::output_pin_specs`, which `#[derive(HirNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("size", DataType::IMAGE_SIZE)]
    }
}

impl TypedHirNode for HirIsfRenderSizeExpression {
    type Outputs = Result<OutputPin<DtyImageSize>>;

    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        let mut render_size = RenderSizeComponents::new(self.render_size.require_producer()?);
        let mut dimension = |graph: &mut IrGraph,
                             expression: &Option<DimensionExpression>,
                             dimension: Dimension|
         -> Result<OutputPin<DtyInteger>> {
            let Some(expression) = expression else {
                return Ok(render_size.pixels(graph, dimension));
            };
            let evaluated = {
                let mut math = HirMathExpression::new(&expression.template);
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
            let mut rounded = HirConvertTo::<DtyInteger>::new_from(DataType::NUMBER);
            // Round, to match the official implementation.
            rounded.conversion =
                ResolvedConversion::of_reading(WireReading::NumberToInteger(Rounding::Round));
            rounded.input.connect(evaluated)?;
            Ok(graph.add_node(rounded))
        };

        let width = dimension(graph, &self.width, Dimension::Width)?;
        let height = dimension(graph, &self.height, Dimension::Height)?;

        let mut size = HirImageSizeFromComponents::new();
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

/// The render size split into numbers, each HirNode added on first use so a
/// pass that reads neither dimension doesn't carry them, and a dimension used by
/// both a `$WIDTH` and the composer doesn't get two converts.
struct RenderSizeComponents {
    render_size: OutputPin<DtyImageSize>,
    width: ComponentNodes,
    height: ComponentNodes,
}

#[derive(Default)]
struct ComponentNodes {
    pixels: Option<OutputPin<DtyInteger>>,
    as_float: Option<OutputPin<DtyNumber>>,
}

impl RenderSizeComponents {
    fn new(render_size: OutputPin<DtyImageSize>) -> Self {
        Self {
            render_size,
            width: ComponentNodes::default(),
            height: ComponentNodes::default(),
        }
    }

    /// The dimension as a pixel count, which is what an `ImageSize` is made of.
    fn pixels(&mut self, graph: &mut IrGraph, dimension: Dimension) -> OutputPin<DtyInteger> {
        if let Some(pixels) = self.nodes(dimension).pixels {
            return pixels;
        }
        let split = {
            let mut split = HirSplitImageSize::new();
            split.size.connect(self.render_size);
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
    /// explicit `Int -> Float` convert a `HirMathExpression` pin requires.
    fn as_float(
        &mut self,
        graph: &mut IrGraph,
        dimension: Dimension,
    ) -> Result<OutputPin<DtyNumber>> {
        if let Some(cached) = self.nodes(dimension).as_float {
            return Ok(cached);
        }
        let pixels = self.pixels(graph, dimension);
        let as_float = {
            let mut convert = HirConvertTo::<DtyNumber>::new_from(DataType::INTEGER);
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
                if name.is_empty() {
                    // A lone `$` references nothing; leave it in place for the
                    // expression parser to reject with the author's own text.
                    template.push('$');
                } else {
                    template.push_str(&format!("{{{name}}}"));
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

    fn named_input_names(node: &HirIsfRenderSizeExpression) -> Vec<&str> {
        node.named_inputs().collect()
    }

    /// The `HirIsfRenderSizeExpression`, its render size wired, in a graph of its own.
    fn expand(mut node: HirIsfRenderSizeExpression) -> Result<OutputPin<DtyImageSize>> {
        let mut graph = IrGraph::new();
        let render_size = graph.add_node(HirParameterDyn::new(0, DataType::IMAGE_SIZE));
        node.render_size
            .connect(render_size.try_typed::<DtyImageSize>()?);
        graph.add_node(node)
    }

    /// The pins exist before anything is wired, which is what lets the editor
    /// show them and the stored-read plugger offer them.
    #[test]
    fn a_pin_is_declared_per_referenced_input() {
        let node = HirIsfRenderSizeExpression::new(
            Some("$WIDTH * $scale"),
            Some("$HEIGHT / $scale + $offset"),
        );
        assert_eq!(named_input_names(&node), vec!["scale", "offset"]);
    }

    /// `$WIDTH` means the render size even when an INPUT is named `WIDTH`, so it
    /// gets no pin and nothing can feed it.
    #[test]
    fn an_input_named_width_does_not_shadow_the_render_size() {
        let node = HirIsfRenderSizeExpression::new(Some("$WIDTH/2"), None);
        assert!(named_input_names(&node).is_empty());
        assert!(expand(node).is_ok());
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
        let node = HirIsfRenderSizeExpression::new(Some("$WIDTH * $scale"), None);
        assert_eq!(named_input_names(&node), vec!["scale"]);
        assert!(expand(node).is_err());
    }
}
