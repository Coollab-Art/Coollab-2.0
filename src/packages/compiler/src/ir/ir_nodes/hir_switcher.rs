// See `54-Switcher Node.md` and `180-Switcher Selector and Transitions.md`

use crate::Callee;
use crate::compile::{BodyOutput, BodySignature};
use crate::hir_graph::{DataOutputNode, ErasedHirNode, HirNode, TypedHirNode};
use crate::ir::{HirConstant, HirFlatColorImage, IntoIrNode, IrGraph, IrNode};
use crate::pin::{InputPin, IntoOutputPin, OutputPin, OutputPinSpec, TypedAtConstruction};
use crate::roles::{forwarded_role_inputs, role_input};
use runtime::operations::prelude::*;
use slots::EditingSpec;
use slots::prelude::{ColorValue, NumberValue, Value};
use slots::{AcceptedEncodings, AlphaEncoding, ClockRole, ColorAccepts, InheritedRole, Role};
use utils::{OptionExt, Result};

/// See `54-Switcher Node.md`. Each scene is an alternative sub-sequence (a
/// self-contained generator HirNode); only the active one runs - except during a
/// transition, when the outgoing and incoming scenes both run and the
/// transition blends them. It shows a `Color`, as every UiNode combining
/// images does: a scene giving `Radiance` is shown as a `Color` reader shows
/// it, in its own unit (`compile_body`).
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirSwitcher {
    pub label: Option<String>,
    /// Which scene to show, wrapped into range. A pin rather than an ambient
    /// variable so the graph can drive it (a MIDI UiNode, an expression over
    /// time); left unwired, the frontend plugs a read of the value store's
    /// entry that a scene card, the inspector or OSC writes.
    pub active_scene: InputPin<DtyInteger>,
    /// In seconds. Exists only while a transition does - see `set_transition`.
    #[hir_node(no_setter)]
    transition_duration: Option<InputPin<DtyNumber>>,
    /// One scene per switchable branch - each a unit of its own, compiled on
    /// its own (`add_scene`).
    #[hir_node(callees)]
    scenes: Vec<Callee>,
    #[hir_node(callees)]
    transition: Option<Callee>,
    /// Its pins of the roles it reads: the render size its fallback fills
    /// while it has no scene, the current time a transition's progress is
    /// measured against while it has one, then the roles its scenes and
    /// transition read, which it forwards.
    role_inputs: Vec<InputPin<TypedAtConstruction>>,
}

impl Default for HirSwitcher {
    fn default() -> Self {
        Self {
            label: None,
            active_scene: InputPin::new("active_scene"),
            transition_duration: None,
            scenes: vec![],
            transition: None,
            role_inputs: vec![role_input(&InheritedRole::render_size())],
        }
    }
}

impl HirSwitcher {
    pub fn new() -> Self {
        Self::default()
    }

    /// Appends a switchable branch: a generator, no parameters and one image
    /// of a colour ValueType out, read as a `Color`.
    pub fn add_scene(&mut self, scene: Box<dyn ErasedHirNode>) {
        self.scenes.push(Callee::body(
            "a switcher's scene",
            scene,
            BodySignature {
                parameters: Vec::new(),
                outputs: vec![shown_as_a_color()],
            },
        ));
        self.update_role_inputs();
    }

    /// Its pins of the roles it reads: the render size while it has no
    /// scene, the current time while it has a transition, then its
    /// callees'.
    pub(crate) fn role_inputs(&self) -> &[InputPin<TypedAtConstruction>] {
        &self.role_inputs
    }

    /// Rebuilds its role pins from its callees, keeping the pin of a role it
    /// already had, and what is plugged into it.
    fn update_role_inputs(&mut self) {
        let mut wanted = Vec::new();
        if self.scenes.is_empty() {
            wanted.push(role_input(&InheritedRole::render_size()));
        }
        if self.transition.is_some() {
            wanted.push(role_input(&InheritedRole::Clock(ClockRole::CurrentTime)));
        }
        for input in forwarded_role_inputs(self.bodies()) {
            if !wanted.iter().any(|known| known.role == input.role) {
                wanted.push(input);
            }
        }
        let mut previous = std::mem::take(&mut self.role_inputs);
        self.role_inputs = wanted
            .into_iter()
            .map(|input| {
                match (previous.iter()).position(|known| {
                    (input.role.as_ref().and_then(Role::inherited))
                        .is_some_and(|role| known.plays(role))
                }) {
                    // Kept with what is plugged into it, playing the role as now wanted: the
                    // audio's merged window may have grown.
                    Some(position) => {
                        let mut known = previous.swap_remove(position);
                        known.role = input.role;
                        known
                    }
                    None => input,
                }
            })
            .collect();
    }

    pub fn scenes(&self) -> &[Callee] {
        &self.scenes
    }

    /// Its scenes, then its transition.
    pub(crate) fn bodies(&self) -> Vec<&Callee> {
        self.scenes.iter().chain(&self.transition).collect()
    }

    /// The crossfade to run on a switch, its own compilation unit: the outgoing
    /// and the incoming `Color` images and a 0..1 progress in, one image of a
    /// colour ValueType out, read as a `Color`. `None` cuts.
    ///
    /// The two pins it needs - the current time to measure progress against,
    /// and how long a switch takes - come and go with it, because they mean
    /// nothing without one and a pin that must be fed and then ignored is a
    /// pin the caller wires for nothing. The time is a role pin, which its
    /// graph forwards; wire the duration by name (`input_pin("transition_duration")`),
    /// as with any pin a HirNode builds rather than declares.
    pub fn set_transition(&mut self, transition: Option<Box<dyn ErasedHirNode>>) {
        self.transition_duration = transition.is_some().then(|| {
            // Its own default rather than a number's, whose zero would make
            // every switch an instant cut and the transition dead on arrival
            // for anyone who just picks one.
            InputPin::new("transition_duration")
                .with_description("In seconds")
                .with_default(Value::Number(NumberValue(0.5)))
                .with_editing_spec(EditingSpec::of_soft_range(0.0, 10.0))
        });
        self.transition = transition.map(|transition| {
            Callee::body(
                "a switcher's transition",
                transition,
                BodySignature {
                    parameters: vec![
                        DataType::COLOR_IMAGE.into(),
                        DataType::COLOR_IMAGE.into(),
                        DataType::NUMBER.into(),
                    ],
                    outputs: vec![shown_as_a_color()],
                },
            )
        });
        self.update_role_inputs();
    }

    /// The crossfade and the pins that exist only alongside it. `None` for a
    /// cut - and then neither pin is in the HirNode's pin surface either.
    pub fn transition(&self) -> Result<Option<SwitcherTransition<'_>>> {
        let Some(transition) = &self.transition else {
            return Ok(None);
        };
        let current_time = InheritedRole::Clock(ClockRole::CurrentTime);
        let current_time = self
            .role_inputs
            .iter()
            .find(|input| input.plays(&current_time))
            .internal_context("a switcher with a transition has a current time pin")?;
        let duration = self
            .transition_duration
            .as_ref()
            .internal_context("a switcher with a transition has a duration pin")?;
        Ok(Some(SwitcherTransition {
            body: transition,
            current_time,
            duration,
        }))
    }
}

/// A `Color` image read back from a scene or a transition: a `Color` as it
/// is, `Radiance` shown as a `Color` reader shows it, its alpha premultiplied
/// where a conversion writes one.
fn shown_as_a_color() -> BodyOutput {
    BodyOutput {
        data_type: DataType::COLOR_IMAGE,
        accepts: Some(AcceptedEncodings::Color(ColorAccepts::every_color(
            AlphaEncoding::Premultiplied,
        ))),
    }
}

/// A switcher's crossfade: what it runs, the current time its progress is
/// measured against (typed after its role, `role_input`), and how long it
/// lasts.
pub struct SwitcherTransition<'a> {
    pub body: &'a Callee,
    pub current_time: &'a InputPin<TypedAtConstruction>,
    pub duration: &'a InputPin<DtyNumber>,
}

// Boxed: the pins plus the held scenes and transition make it the largest
// variant by far.
impl IntoIrNode for HirSwitcher {
    fn into_node(self) -> IrNode {
        IrNode::Switcher(Box::new(self))
    }
}

impl DataOutputNode for HirSwitcher {
    fn data_type(&self) -> DataType {
        DataType::COLOR_IMAGE
    }
}

impl TypedHirNode for HirSwitcher {
    type Outputs = Result<OutputPin<TypedAtConstruction>>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        if !self.scenes.is_empty() {
            return Ok(graph.add_atomic(self));
        }
        // Nothing to switch between, yet the consumer is owed an image: a
        // transparent one of the render size.
        let render_size = self
            .role_inputs
            .iter()
            .find(|input| input.plays(&InheritedRole::render_size()))
            .internal_context("a switcher has a render size pin")?
            .require_producer()?
            .try_typed::<DtyImageSize>()?;
        let mut transparent = HirFlatColorImage::new();
        transparent.label = self.label;
        transparent
            .color
            .connect(graph.add_node(HirConstant::new(ColorValue::TRANSPARENT)));
        transparent.size.connect(render_size);
        Ok(graph.add_node(transparent).into_output_pin())
    }
}

impl HirSwitcher {
    // Feeds `HirNode::output_pin_specs`, which `#[derive(HirNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        // The scene it shows, or the transition between two.
        vec![
            OutputPinSpec::new("output", self.data_type())
                .with_part_produces(|_| slots::ProducedEncoding::AtRuntime),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hir_graph::HirGraph;
    use crate::image::flat_color_initial;
    use crate::pin::InputPinGroup;
    use crate::pin::{NodeIndex, OutputPinAddress};

    fn pin_names(switcher: &HirSwitcher) -> Vec<&str> {
        switcher.input_pins().iter().map(|pin| pin.name()).collect()
    }

    /// The pin set is derived from the config, not declared: a clock and a
    /// duration mean nothing without a transition, and a pin that must be fed
    /// and then ignored is a pin the caller wires for nothing.
    #[test]
    fn the_transition_pins_exist_exactly_while_a_transition_does() {
        let mut switcher = HirSwitcher::new();
        assert_eq!(pin_names(&switcher), ["active_scene", "render_size"]);

        switcher.set_transition(Some(Box::new(HirGraph::new())));
        assert_eq!(
            pin_names(&switcher),
            [
                "active_scene",
                "transition_duration",
                "render_size",
                "current_time"
            ]
        );

        switcher.set_transition(None);
        assert_eq!(pin_names(&switcher), ["active_scene", "render_size"]);
        assert!(switcher.transition().unwrap().is_none());
    }

    /// Adding a callee keeps the pin of a role it already read, and what is
    /// plugged into it; the render size its fallback read goes with the
    /// fallback when no scene reads it.
    #[test]
    fn a_role_pin_survives_adding_a_callee_with_its_connection() {
        let render_size = OutputPin::<TypedAtConstruction>::new_typed(
            OutputPinAddress::new(NodeIndex(0)),
            DataType::IMAGE_SIZE,
        );
        let mut switcher = HirSwitcher::new();
        switcher.add_scene(Box::new(flat_color_initial(ColorValue::TRANSPARENT)));
        switcher
            .input_pin("render_size")
            .unwrap()
            .connect(render_size)
            .unwrap();
        switcher.add_scene(Box::new(flat_color_initial(ColorValue::TRANSPARENT)));
        assert!(
            switcher
                .input_pins()
                .iter()
                .any(|pin| pin.name() == "render_size" && pin.from().is_some())
        );

        // Only its pins matter here, not what it outputs.
        let mut reading_nothing = HirGraph::new();
        let image = reading_nothing.add_node(HirConstant::new(ColorValue::TRANSPARENT));
        reading_nothing.set_output(image);
        let mut switcher = HirSwitcher::new();
        switcher.add_scene(Box::new(reading_nothing));
        assert!(!pin_names(&switcher).contains(&"render_size"));
    }
}
