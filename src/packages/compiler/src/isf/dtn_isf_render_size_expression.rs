use crate::data_graph::*;
use crate::ir::*;
use crate::pin::*;
use runtime::operations::prelude::*;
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
    width: Option<String>,
    height: Option<String>,
    /// One pin per `$name` the expressions reference, `$WIDTH`/`$HEIGHT` aside,
    /// derived from those expressions in `new` and named after the `$name`.
    named_inputs: Vec<InputPin<DtyFloat>>,
}

impl DtnIsfRenderSizeExpression {
    /// `None` for a dimension means "use the render size's own".
    pub fn new(width: Option<String>, height: Option<String>) -> Self {
        let mut names: Vec<String> = Vec::new();
        for expression in [&width, &height].into_iter().flatten() {
            for name in names_used_in_expression(expression) {
                // `$WIDTH`/`$HEIGHT` get no pin: they are the ambient render
                // size, so no INPUT can supply them.
                if render_size_component(&name).is_none() && !names.contains(&name) {
                    names.push(name);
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

    /// Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("size", DataType::ImageSize)]
    }
}

impl TypedDataNode for DtnIsfRenderSizeExpression {
    type Outputs = Result<OutputPin<DtyImageSize>>;

    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        let mut render_size = RenderSizeComponents::new();
        let mut dimension = |graph: &mut IrGraph,
                             expression: &Option<String>,
                             component: ImageSizeComponent|
         -> Result<OutputPin<DtyUint>> {
            let Some(expression) = expression else {
                return Ok(render_size.pixels(graph, component));
            };
            let evaluated = {
                let mut math = DtnMathExpression::new(expression);
                for name in names_used_in_expression(expression) {
                    let producer = match render_size_component(&name) {
                        Some(component) => render_size.as_float(graph, component)?,
                        None => {
                            let pin = self
                                .named_inputs
                                .iter()
                                .find(|pin| pin.name == name)
                                .ok_or_else(|| format!("no input named '${name}'"))?;
                            pin.producer().ok_or_else(|| {
                                format!(
                                    "the '{name}' pin is unplugged - connect it before expand_into"
                                )
                            })?
                        }
                    };
                    math.input_pin(&name)?.connect(producer)?;
                }
                graph.add_node(math)
            };
            let mut rounded = DtnConvertFloatToUint::new(RoundingMode::Round); // Round, to match the official implementation
            rounded.float.connect(evaluated);
            Ok(graph.add_node(rounded))
        };

        let width = dimension(graph, &self.width, ImageSizeComponent::Width)?;
        let height = dimension(graph, &self.height, ImageSizeComponent::Height)?;

        let mut size = DtnImageSizeFromComponents::new();
        size.label = self.label;
        size.width.connect(width);
        size.height.connect(height);
        Ok(graph.add_node(size))
    }
}

/// The ambient render size split into numbers, each node added on first use so a
/// pass that reads only one dimension doesn't carry the other, and a dimension
/// used by both a `$WIDTH` and the composer doesn't get two extractors.
#[derive(Default)]
struct RenderSizeComponents {
    size: Option<OutputPin<DtyImageSize>>,
    width: ComponentNodes,
    height: ComponentNodes,
}

#[derive(Default)]
struct ComponentNodes {
    pixels: Option<OutputPin<DtyUint>>,
    as_float: Option<OutputPin<DtyFloat>>,
}

impl RenderSizeComponents {
    fn new() -> Self {
        Self::default()
    }

    /// The dimension as a pixel count, which is what an `ImageSize` is made of.
    fn pixels(&mut self, graph: &mut IrGraph, component: ImageSizeComponent) -> OutputPin<DtyUint> {
        let size = *self
            .size
            .get_or_insert_with(|| graph.add_node(DtnRenderSize));
        let cached = self.nodes(component);
        *cached.pixels.get_or_insert_with(|| {
            let mut extract = DtnImageSizeComponent::new(component);
            extract.size.connect(size);
            graph.add_node(extract)
        })
    }

    /// The same dimension for an expression to do arithmetic on, through the
    /// explicit `Uint -> Float` convert a `DtnMathExpression` pin requires.
    fn as_float(
        &mut self,
        graph: &mut IrGraph,
        component: ImageSizeComponent,
    ) -> Result<OutputPin<DtyFloat>> {
        if let Some(cached) = self.nodes(component).as_float {
            return Ok(cached);
        }
        let pixels = self.pixels(graph, component);
        let as_float = {
            let mut convert = DtnConvertTo::<DtyFloat>::new_from(DataType::Uint);
            convert.input.connect(pixels)?;
            graph.add_node(convert)
        };
        self.nodes(component).as_float = Some(as_float);
        Ok(as_float)
    }

    fn nodes(&mut self, component: ImageSizeComponent) -> &mut ComponentNodes {
        match component {
            ImageSizeComponent::Width => &mut self.width,
            ImageSizeComponent::Height => &mut self.height,
        }
    }
}

fn render_size_component(name: &str) -> Option<ImageSizeComponent> {
    match name {
        "WIDTH" => Some(ImageSizeComponent::Width),
        "HEIGHT" => Some(ImageSizeComponent::Height),
        _ => None,
    }
}

/// Every `$name` the expression refers to, deduplicated, in order of appearance.
fn names_used_in_expression(expression: &str) -> Vec<String> {
    let mut names = Vec::new();
    let mut chars = expression.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '$' {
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
    fn an_unwired_named_input_is_an_error() {
        let node = DtnIsfRenderSizeExpression::new(Some("$WIDTH * $scale".to_owned()), None);
        assert_eq!(pin_names(&node), vec!["scale"]);
        assert!(IrGraph::new().add_node(node).is_err());
    }
}
