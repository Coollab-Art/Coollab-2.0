// See `54-Switcher Node.md` and `180-Switcher Selector and Transitions.md`

use crate::Callee;
use crate::data_graph::{DataNode, DynOutputNode, ErasedDataNode, TypedDataNode};
use crate::ir::{DtnConstant, DtnFlatColorImage, IntoIrNode, IrGraph, IrNode};
use crate::pin::{InputPin, IntoOutputPin, OutputPin, OutputPinSpec, TypedAtConstruction};
use crate::roles::{forwarded_role_inputs, role_input};
use runtime::operations::prelude::*;
use slots::EditingSpec;
use slots::prelude::{ColorValue, NumberValue, Value};
use slots::{ClockRole, InheritedRole};
use utils::{OptionExt, Result, unsupported_error};

/// See `54-Switcher Node.md`. Each scene is an alternative sub-sequence (a
/// self-contained generator DataNode); only the active one runs - except during a
/// transition, when the outgoing and incoming scenes both run and the
/// transition blends them.
#[derive(Debug, Clone, DataNode)]
#[data_node(no_default)]
pub struct DtnSwitcher {
    pub label: Option<String>,
    /// Which scene to show, wrapped into range. A pin rather than an ambient
    /// variable so the graph can drive it (a MIDI UiNode, an expression over
    /// time); left unwired, the frontend plugs a read of the value store's
    /// entry that a scene card, the inspector or OSC writes.
    pub active_scene: InputPin<DtyInteger>,
    /// In seconds. Exists only while a transition does - see `set_transition`.
    #[data_node(no_setter)]
    transition_duration: Option<InputPin<DtyNumber>>,
    /// One scene per switchable branch - each a unit of its own, compiled on
    /// its own (`add_scene`).
    scenes: Vec<Callee>,
    /// What its scenes output, images of a colour kind (one outputting
    /// nothing is refused when it compiles).
    scene_types: Vec<DataType>,
    transition: Option<Callee>,
    /// What its transition outputs, while it has one.
    transition_type: Option<DataType>,
    /// The images its transition blends, as it declares its first
    /// parameter, while it has one.
    transition_reads: Option<DataType>,
    /// Its pins of the roles it reads: the render size its fallback fills
    /// while it has no scene, the current time a transition's progress is
    /// measured against while it has one, then the roles its scenes and
    /// transition read, which it forwards.
    role_inputs: Vec<InputPin<TypedAtConstruction>>,
}

impl Default for DtnSwitcher {
    fn default() -> Self {
        Self {
            label: None,
            active_scene: InputPin::new("active_scene"),
            transition_duration: None,
            scenes: vec![],
            scene_types: vec![],
            transition: None,
            transition_type: None,
            transition_reads: None,
            role_inputs: vec![role_input(&InheritedRole::render_size())],
        }
    }
}

impl DtnSwitcher {
    pub fn new() -> Self {
        Self::default()
    }

    /// Appends a switchable branch: a generator, no parameters and one image
    /// of a colour kind out.
    pub fn add_scene(&mut self, scene: Box<dyn ErasedDataNode>) {
        self.scene_types.extend(first_output_type(scene.as_ref()));
        self.scenes.push(Callee::body(
            "a switcher's scene",
            scene,
            Vec::new(),
            vec![DataType::RADIANCE_IMAGE],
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
        for input in forwarded_role_inputs(self.callees()) {
            if !wanted.iter().any(|known| known.role == input.role) {
                wanted.push(input);
            }
        }
        let mut previous = std::mem::take(&mut self.role_inputs);
        self.role_inputs = wanted
            .into_iter()
            .map(
                |input| match previous.iter().position(|known| known.role == input.role) {
                    Some(position) => previous.swap_remove(position),
                    None => input,
                },
            )
            .collect();
    }

    pub fn scenes(&self) -> &[Callee] {
        &self.scenes
    }

    /// Its scenes, then its transition.
    pub(crate) fn callees(&self) -> Vec<&Callee> {
        self.scenes.iter().chain(&self.transition).collect()
    }

    /// The crossfade to run on a switch, its own compilation unit: the outgoing
    /// image, the incoming image (each of the colour kind its scenes give)
    /// and a 0..1 progress in, one image of a colour kind out. `None` cuts.
    ///
    /// The two pins it needs - the current time to measure progress against,
    /// and how long a switch takes - come and go with it, because they mean
    /// nothing without one and a pin that must be fed and then ignored is a
    /// pin the caller wires for nothing. The time is a role pin, which its
    /// graph forwards; wire the duration by name (`input_pin("transition_duration")`),
    /// as with any pin a DataNode builds rather than declares.
    pub fn set_transition(&mut self, transition: Option<Box<dyn ErasedDataNode>>) {
        self.transition_duration = transition.is_some().then(|| {
            // Its own default rather than a number's, whose zero would make
            // every switch an instant cut and the transition dead on arrival
            // for anyone who just picks one.
            InputPin::new("transition_duration")
                .with_description("In seconds")
                .with_default(Value::Number(NumberValue(0.5)))
                .with_editing_spec(EditingSpec::of_soft_range(0.0, 10.0))
        });
        self.transition_type = transition.as_deref().and_then(first_output_type);
        self.transition_reads = transition.as_deref().and_then(|transition| {
            let first = transition.input_pins().first()?.data_type();
            first.is_image().then_some(first)
        });
        self.transition = transition.map(|transition| {
            let blended = self
                .transition_reads
                .clone()
                .unwrap_or(DataType::RADIANCE_IMAGE);
            Callee::body(
                "a switcher's transition",
                transition,
                vec![blended.clone(), blended, DataType::NUMBER],
                vec![DataType::RADIANCE_IMAGE],
            )
        });
        self.update_role_inputs();
    }

    /// The crossfade and the pins that exist only alongside it. `None` for a
    /// cut - and then neither pin is in the DataNode's pin surface either.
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

impl DtnSwitcher {
    /// Errs on scenes and a transition giving images of both colour kinds,
    /// and on a transition blending images of another kind than its scenes
    /// give: what it switches is shown as one kind, which each image must
    /// hold, as it is.
    // TODO(Switcher) convert a `Color` scene into `Radiance` beside scenes
    // of `Radiance`, once the switcher is redesigned.
    fn verify_kinds(&self) -> Result<()> {
        let is_color = |data_type: &DataType| data_type.plugs_into(&DataType::COLOR_IMAGE);
        let shows_colors = is_color(&self.data_type());
        if !shows_colors
            && let Some(color) = self
                .scene_types
                .iter()
                .chain(&self.transition_type)
                .find(|output| is_color(output))
        {
            return Err(unsupported_error!(
                "switching between images of `Radiance` and of {color:?}"
            ));
        }
        match &self.transition_reads {
            Some(reads) if is_color(reads) != shows_colors => Err(unsupported_error!(
                "a transition blending {reads:?}, between scenes showing {:?}",
                self.data_type()
            )),
            Some(_) | None => Ok(()),
        }
    }
}

/// What `node` outputs first, if anything: what a switcher's callee outputs,
/// which its signature checks when compiling it.
fn first_output_type(node: &dyn ErasedDataNode) -> Option<DataType> {
    node.output_pin_specs()
        .into_iter()
        .next()
        .map(|spec| spec.data_type)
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
impl IntoIrNode for DtnSwitcher {
    fn into_node(self) -> IrNode {
        IrNode::Switcher(Box::new(self))
    }
}

/// `Color` when every scene and its transition output it - the transparent
/// fallback, without a scene - `Radiance` otherwise.
impl DynOutputNode for DtnSwitcher {
    fn data_type(&self) -> DataType {
        let shows_only_colors = self
            .scene_types
            .iter()
            .chain(&self.transition_type)
            .all(|output| output.plugs_into(&DataType::COLOR_IMAGE));
        match shows_only_colors {
            true => DataType::COLOR_IMAGE,
            false => DataType::RADIANCE_IMAGE,
        }
    }
}

impl TypedDataNode for DtnSwitcher {
    type Outputs = Result<OutputPin<TypedAtConstruction>>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        self.verify_kinds()?;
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
        let mut transparent = DtnFlatColorImage::new();
        transparent.label = self.label;
        transparent
            .color
            .connect(graph.add_node(DtnConstant::new(ColorValue::TRANSPARENT)));
        transparent.size.connect(render_size);
        Ok(graph.add_node(transparent).into_output_pin())
    }
}

impl DtnSwitcher {
    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("output", self.data_type())]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data_graph::DataGraph;
    use crate::image::flat_color_initial;
    use crate::pin::{NodeIndex, OutputPinAddress};

    fn pin_names(switcher: &DtnSwitcher) -> Vec<&str> {
        switcher.input_pins().iter().map(|pin| pin.name()).collect()
    }

    /// The pin set is derived from the config, not declared: a clock and a
    /// duration mean nothing without a transition, and a pin that must be fed
    /// and then ignored is a pin the caller wires for nothing.
    #[test]
    fn the_transition_pins_exist_exactly_while_a_transition_does() {
        let mut switcher = DtnSwitcher::new();
        assert_eq!(pin_names(&switcher), ["active_scene", "render_size"]);

        switcher.set_transition(Some(Box::new(DataGraph::new())));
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
        let mut switcher = DtnSwitcher::new();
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
        let mut reading_nothing = DataGraph::new();
        let image = reading_nothing.add_node(DtnConstant::new(ColorValue::TRANSPARENT));
        reading_nothing.set_output(image);
        let mut switcher = DtnSwitcher::new();
        switcher.add_scene(Box::new(reading_nothing));
        assert!(!pin_names(&switcher).contains(&"render_size"));
    }
}
