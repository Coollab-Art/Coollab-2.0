use crate::BakeSetting;
use crate::gpu_helpers::FunctionCode;
use crate::hir_graph::{DynOutputNode, HirNode, TypedHirNode};
use crate::ir::{IntoIrNode, IrGraph, IrNode};
use crate::pin::{InputPin, OutputPin, OutputPinSpec, PinType, TypedAtConstruction};
use runtime::AuthoredId;
use utils::{Result, internal_error};

/// A function whose code crossed a call - wired into a scene, or returned by one - and the data its
/// code reads, its captures, each a pin: what composing it reads in place of the HirNodes it was
/// composed from (`FunctionShader::of` splices its code). See `functions crossing calls` in
/// `compiler/src/lib.rs`.
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirCapturedFunction {
    pub label: Option<String>,
    /// The UiNode that placed the call returning it, for a function a call returned: what the
    /// cost of composing it is attributed to (`IrGraph::placing_for`).
    pub(crate) returned_by: Option<AuthoredId>,
    /// Whether a composition reading it reads it baked (`worth_baking`): the switch of the UiNode
    /// it comes from, whichever way it crossed.
    pub(crate) bake_setting: BakeSetting,
    code: FunctionCode,
    /// One per leaf of `code`, in its order, typed as what fed it where it was composed.
    pub(crate) captures: Vec<InputPin<TypedAtConstruction>>,
}

impl HirCapturedFunction {
    /// `code`, each capture an unplugged pin, `capture_<index>`.
    pub(crate) fn new(code: FunctionCode) -> Self {
        let captures = (code
            .capture_types()
            .iter()
            .zip(code.capture_accepts())
            .enumerate())
        .map(|(index, (pin_type, accepts))| {
            InputPin::new_typed(format!("capture_{index}"), pin_type.clone())
                .with_part_accepts(accepts)
        })
        .collect();
        Self {
            label: None,
            returned_by: None,
            bake_setting: BakeSetting::default(),
            code,
            captures,
        }
    }

    pub(crate) fn code(&self) -> &FunctionCode {
        &self.code
    }

    /// Plugs each capture with what `producers` gives at its index.
    pub(crate) fn connect_captures(
        &mut self,
        producers: impl IntoIterator<Item = OutputPin<TypedAtConstruction>>,
    ) -> Result<()> {
        let producers: Vec<_> = producers.into_iter().collect();
        if producers.len() != self.captures.len() {
            return Err(internal_error!(
                "a function of {} captures is given {} producers",
                self.captures.len(),
                producers.len()
            ));
        }
        for (pin, producer) in self.captures.iter_mut().zip(producers) {
            pin.connect(producer)?;
        }
        Ok(())
    }

    // Feeds `HirNode::output_pin_specs`, which `#[derive(HirNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("output", self.pin_type())]
    }
}

impl DynOutputNode for HirCapturedFunction {
    fn pin_type(&self) -> PinType {
        self.code.read_type().pin_type()
    }
}

impl TypedHirNode for HirCapturedFunction {
    type Outputs = OutputPin<TypedAtConstruction>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        graph.add_atomic(self)
    }
}

impl IntoIrNode for HirCapturedFunction {
    fn into_node(self) -> IrNode {
        IrNode::CapturedFunction(Box::new(self))
    }
}
