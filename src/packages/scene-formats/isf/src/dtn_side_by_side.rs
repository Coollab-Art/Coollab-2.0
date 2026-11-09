use crate::IsfSource;
use crate::compile::add_isf_nodes;
use crate::parse_isf;
use compiler::data_graph::{DataNode, TypedDataNode};
use compiler::ir::IrGraph;
use compiler::pin::{ConnectInto, InputPin, IntoOutputPin, OutputPin, OutputPinSpec};
use runtime::operations::prelude::{DataType, DtyImage};
use std::collections::{BTreeMap, HashMap};
use utils::{Error, Result};

/// A debug/test helper that puts images side-by-side in the given order (left
/// to right), one equal-width strip each.
#[derive(Debug, Clone, Default, DataNode)]
pub struct DtnSideBySide {
    pub label: Option<String>,
    images: Vec<InputPin<DtyImage>>,
}

impl DtnSideBySide {
    pub fn new() -> Self {
        Self::default()
    }

    /// Append an image strip (ordered left to right), connected to `producer`.
    /// Returns the pin's connect result: `()` for a statically-typed image
    /// producer, `Result<()>` for a runtime-typed one.
    pub fn add_image<P: ConnectInto<DtyImage>>(&mut self, producer: P) -> P::Output {
        let mut pin = InputPin::new(format!("image_{}", self.images.len()));
        let result = producer.connect_into(&mut pin);
        self.images.push(pin);
        result
    }
}

impl DtnSideBySide {
    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("image", DataType::Image)]
    }
}

impl TypedDataNode for DtnSideBySide {
    type Outputs = Result<OutputPin<DtyImage>>;
    /// Appends the compositing pass into `graph`, returning the combined image.
    /// All image pins must be connected (`add_image` connects on the spot).
    // TODO(Compiler) reimplement over `DtnFullscreenPass` with N WGSL texture
    // bindings, and move it back to `compiler`'s `gpu_helpers`: generating ISF
    // is the only reason this debug helper lives in the `isf` crate
    // (`214-Scene Formats.md`).
    fn expand_into(self, graph: &mut IrGraph) -> Result<OutputPin<DtyImage>> {
        let image_count = self.images.len();
        debug_assert!(image_count >= 2, "DtnSideBySide needs at least two images");

        let inputs = (0..image_count)
            .map(|i| format!(r#"    {{ "NAME": "image_{i}", "TYPE": "image" }}"#))
            .collect::<Vec<_>>()
            .join(",\n");

        let branches = (0..image_count)
            .map(|i| {
                let keyword = if i == 0 { "if" } else { "else if" };
                format!(
                    "    {keyword} (strip == {i}) {{ gl_FragColor = IMG_NORM_PIXEL(image_{i}, sample_uv); }}\n"
                )
            })
            .collect::<String>();

        let fragment = format!(
            r#"/*{{
"INPUTS": [
{inputs}
]
}}*/
void main() {{
    float n = {image_count}.0;
    vec2 uv = isf_FragNormCoord;
    int strip = int(uv.x * n);
    vec2 sample_uv = vec2(uv.x * n - float(strip), uv.y);
    gl_FragColor = vec4(0.0);
{branches}}}
"#
        );

        let source = IsfSource {
            fragment,
            vertex: None,
            files: BTreeMap::new(),
        };
        let isf = parse_isf(&source.fragment)?;
        if !isf.warnings.is_empty() {
            return Err(Error::with_children(
                "the side-by-side shader we generate loads with warnings",
                isf.warnings.clone(),
            )
            .internal_context("generating the side-by-side shader"));
        }
        // Inlined, not called: it is generated for these images only.
        let input_producers = self
            .images
            .iter()
            .map(|image| {
                Ok((
                    image.name.clone(),
                    image.require_producer()?.into_output_pin(),
                ))
            })
            .collect::<Result<HashMap<_, _>>>()?;
        // Single pass: nothing compiles degraded.
        let (image, _) = add_isf_nodes(graph, &isf, &source, "side_by_side", &input_producers)?;
        Ok(image)
    }
}
