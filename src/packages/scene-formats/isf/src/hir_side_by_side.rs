use crate::{IsfLevels, IsfSource};
use compiler::hir_graph::{ErasedHirNode, HirNode, TypedHirNode};
use compiler::ir::UpdateRate;
use compiler::ir::{HirCall, IrGraph};
use compiler::pin::{ConnectInto, InputPin, InputPinGroup, OutputPin, OutputPinSpec};
use compiler::{BoundSlots, Callee, RoleProducers, connect_role_inputs};
use runtime::operations::prelude::{DataType, DtyColorImage, DtyImageSize};
use scene_format::SceneFormat;
use slots::{AcceptedEncodings, BoundTypes, InheritedRole};
use std::collections::BTreeMap;
use utils::{Error, Result};

/// A debug/test helper that puts images side-by-side in the given order (left
/// to right), one equal-width strip each.
#[derive(Debug, Clone, HirNode)]
pub struct HirSideBySide {
    pub label: Option<String>,
    images: Vec<InputPin<DtyColorImage>>,
    /// What its compositing pass renders at.
    #[hir_node(inherited_role = InheritedRole::render_size())]
    pub render_size: InputPin<DtyImageSize>,
}

impl HirSideBySide {
    pub fn new() -> Self {
        Self::default()
    }

    /// Append an image strip (ordered left to right), connected to `producer`.
    /// Returns the pin's connect result: `()` for a statically-typed image
    /// producer, `Result<()>` for a runtime-typed one.
    pub fn add_image<P: ConnectInto<DtyColorImage>>(&mut self, producer: P) -> P::Output {
        // The ISF it calls declares what it reads.
        let mut pin = InputPin::new_accepting(
            format!("image_{}", self.images.len()),
            AcceptedEncodings::Any,
        );
        let result = producer.connect_into(&mut pin);
        self.images.push(pin);
        result
    }
}

impl HirSideBySide {
    // Feeds `HirNode::output_pin_specs`, which `#[derive(HirNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("image", DataType::COLOR_IMAGE)]
    }
}

impl TypedHirNode for HirSideBySide {
    type Outputs = Result<OutputPin<DtyColorImage>>;
    /// Appends a call of the compositing pass, an ISF generated for this
    /// many images and compiled with the graph, returning the combined image.
    /// All image pins must be connected (`add_image` connects on the spot).
    // TODO(Compiler) reimplement over `HirFullscreenPass` with N WGSL texture
    // bindings, and move it back to `compiler`'s `gpu_helpers`: generating ISF
    // is the only reason this debug helper lives in the `isf` crate
    // (`214-Scene Formats.md`), and it makes every test using it depend on an
    // ISF compile it is not testing.
    fn expand_into(self, graph: &mut IrGraph) -> Result<OutputPin<DtyColorImage>> {
        let image_count = self.images.len();
        debug_assert!(image_count >= 2, "HirSideBySide needs at least two images");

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

        let isf = IsfSource {
            fragment,
            vertex: None,
            files: BTreeMap::new(),
            levels: IsfLevels::Picked,
        };
        let (interface, warnings) = isf.interface()?;
        if !warnings.is_empty() {
            return Err(Error::with_children(
                "the side-by-side shader we generate loads with warnings",
                warnings,
            )
            .internal_context("generating the side-by-side shader"));
        }
        let callee = Callee::new("the side-by-side shader", None, move |task| {
            let isf = isf.clone();
            Box::pin(async move {
                let (graph, warnings) = isf
                    .build_graph("side_by_side", &BoundSlots::default(), task)
                    .await?;
                let graph: Box<dyn ErasedHirNode> = Box::new(graph);
                Ok((graph, warnings))
            })
        });
        let label = self.label.unwrap_or_else(|| "side_by_side".to_owned());
        let mut call = HirCall::new(
            label,
            &interface,
            &BoundTypes::default(),
            callee,
            UpdateRate::EveryFrame,
        )?;
        for image in &self.images {
            call.input_pin(&image.name)?
                .connect(image.require_producer()?)?;
        }
        let roles = RoleProducers::new().with(
            InheritedRole::render_size(),
            self.render_size.require_producer()?,
        );
        connect_role_inputs(&mut call, |role| roles.producer_of(role))?;
        graph.add_node(call)?.output_pin()?.try_typed()
    }
}
