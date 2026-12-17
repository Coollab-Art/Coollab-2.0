// See `54-Switcher Node.md` and `180-Switcher Selector and Transitions.md`

use crate::Callee;
use crate::compile::{BodyOutput, BodySignature};
use crate::hir_graph::{DataOutputNode, ErasedHirNode, HirNode, HoldsCallees, TypedHirNode};
use crate::image::flat_color_initial;
use crate::ir::{ForwardsRoles, IntoIrNode, IrGraph, IrNode};
use crate::pin::{InputPin, OutputPin, OutputPinSpec, TypedAtConstruction};
use crate::roles::{forwarded_role_inputs, role_input};
use runtime::operations::prelude::*;
use runtime::{AuthoredId, Key, UiNodePath};
use slots::prelude::{ColorValue, DurationValue, Value};
use slots::{AcceptedEncodings, AlphaEncoding, ClockRole, ColorAccepts, InheritedRole, Role};
use slots::{Domain, EditingSpec};
use std::time::Duration;
use utils::{OptionExt, Result, internal_error};

/// One layer of a Switcher (`OpSwitcher`): it shows the clip in the column its selection names,
/// each clip a scene of its own running on a clock of its own, and crossfades through its
/// transition on a switch. It shows a `Color`, as every UiNode combining images does: a clip
/// giving `Radiance` is shown as a `Color` reader shows it, in its own unit (`compile_body`).
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirSwitcher {
    pub label: Option<String>,
    /// The layer placing it, what its state and its clips' are kept under across recompiles
    /// (`OpSwitcher::call_site`).
    pub call_site: Option<UiNodePath>,
    /// The option naming the column whose clip to show, by its label (`SwitcherColumn::label`):
    /// one naming no column shows nothing, one naming an empty cell keeps what it shows.
    pub selection: InputPin<DtyEnum>,
    /// Exists only while a transition does - see `set_transition`.
    #[hir_node(no_setter)]
    transition_duration: Option<InputPin<DtyDuration>>,
    #[hir_node(callees)]
    clips: Vec<SwitcherClip>,
    columns: Vec<SwitcherColumn>,
    #[hir_node(callees)]
    transition: Option<Callee>,
    /// What it shows while it shows no clip: a transparent image of the render size.
    #[hir_node(callees)]
    transparent_fill: Callee,
    /// Its pins of the roles it reads: the clock it derives its clips' clocks from, then the
    /// roles its clips, transition and `transparent_fill` read, which it forwards.
    role_inputs: Vec<InputPin<TypedAtConstruction>>,
}

/// How long a transition lasts until the user says otherwise.
const DEFAULT_TRANSITION_DURATION: Duration = Duration::from_millis(200);

/// What a transition's duration starts as, the range its control spans, in seconds as a
/// duration's numbers are, and the values it takes. Its own default rather than a duration's,
/// whose zero would make every switch an instant cut and the transition dead on arrival for
/// anyone who just picks one. Never negative, which would mean nothing: what reads a value brings
/// it into the domain, so `OpSwitcher` never receives one.
pub fn transition_duration_default() -> (Value, EditingSpec, Domain) {
    (
        Value::Duration(DurationValue::from_duration(DEFAULT_TRANSITION_DURATION)),
        EditingSpec::of_soft_range(0.0, 10.0),
        Domain::NON_NEGATIVE,
    )
}

/// One clip of a switcher (`runtime`'s `Clip`).
#[derive(Debug, Clone)]
pub struct SwitcherClip {
    /// What its call is kept under, unique among its switcher's clips: its clock and its scene's
    /// state follow it as clips are added, removed or moved.
    pub key: Key,
    /// A unit of its own, compiled on its own (`HirSwitcher::add_clip`).
    pub scene: Callee,
    pub while_hidden: WhileHidden,
}

impl HoldsCallees for SwitcherClip {
    fn add_callees(&self, callees: &mut Vec<Callee>) {
        self.scene.add_callees(callees);
    }
}

/// The parts of the clock a switcher reads to derive its clips' clocks from, each a role pin
/// it always has.
const RECEIVED_CLOCK: [ClockRole; 4] = [
    ClockRole::CurrentTime,
    ClockRole::FrameDelta,
    ClockRole::FrameRate,
    ClockRole::TimeJump,
];

impl Default for HirSwitcher {
    fn default() -> Self {
        let mut switcher = Self {
            label: None,
            call_site: None,
            selection: InputPin::new("selection"),
            transition_duration: None,
            clips: Vec::new(),
            columns: Vec::new(),
            transition: None,
            transparent_fill: Callee::body(
                "what a switcher shows while it shows no clip",
                Box::new(flat_color_initial(ColorValue::TRANSPARENT)),
                BodySignature {
                    parameters: Vec::new(),
                    outputs: vec![shown_as_a_color()],
                },
            ),
            role_inputs: Vec::new(),
        };
        switcher.update_role_inputs();
        switcher
    }
}

impl HirSwitcher {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds an empty column after the others, `id` what its being shown is kept under across
    /// recompiles (`SwitcherColumn::id`), selected by the option labelled `label`. No two
    /// columns share an id or a label.
    pub fn add_column(&mut self, id: AuthoredId, label: String) -> Result<()> {
        if let Some(known) =
            (self.columns.iter()).find(|known| known.id == id || known.label == label)
        {
            return Err(internal_error!(
                "two columns of a switcher share the id {id} or the label '{label}', as {} does",
                known.id
            ));
        }
        self.columns.push(SwitcherColumn {
            id,
            label,
            clip: None,
        });
        Ok(())
    }

    /// Puts a clip in the cell of the column `column`, a generator: no parameters and one image
    /// of a colour ValueType out, read as a `Color`, its call kept under `key`. A column holds
    /// one clip at most, and no two clips share a key.
    pub fn add_clip(
        &mut self,
        column: AuthoredId,
        key: Key,
        while_hidden: WhileHidden,
        scene: Box<dyn ErasedHirNode>,
    ) -> Result<()> {
        if self.clips.iter().any(|clip| clip.key == key) {
            return Err(internal_error!(
                "two clips of a switcher share the key {key:?}"
            ));
        }
        let clip = self.clips.len();
        let column = (self.columns.iter_mut())
            .find(|known| known.id == column)
            .with_internal_context(|| format!("a switcher has no column {column}"))?;
        if column.clip.is_some() {
            return Err(internal_error!(
                "a switcher's column {} already holds a clip",
                column.id
            ));
        }
        column.clip = Some(clip);
        self.clips.push(SwitcherClip {
            key,
            scene: Callee::body(
                "a switcher's clip",
                scene,
                BodySignature {
                    parameters: Vec::new(),
                    outputs: vec![shown_as_a_color()],
                },
            ),
            while_hidden,
        });
        self.update_role_inputs();
        Ok(())
    }

    /// The pin of the clock role `role`, which it always has.
    pub(crate) fn clock_input(&self, role: ClockRole) -> Result<&InputPin<TypedAtConstruction>> {
        self.role_inputs
            .iter()
            .find(|input| input.plays(&InheritedRole::Clock(role)))
            .with_internal_context(|| format!("a switcher has a pin of the clock's {role:?}"))
    }

    /// Rebuilds its role pins from its callees, keeping the pin of a role it already had, and
    /// what is plugged into it.
    fn update_role_inputs(&mut self) {
        let mut wanted: Vec<_> = RECEIVED_CLOCK
            .iter()
            .map(|role| role_input(&InheritedRole::Clock(*role)))
            .collect();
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

    pub fn clips(&self) -> &[SwitcherClip] {
        &self.clips
    }

    pub fn columns(&self) -> &[SwitcherColumn] {
        &self.columns
    }

    pub(crate) fn transparent_fill(&self) -> &Callee {
        &self.transparent_fill
    }

    /// The crossfade to run on a switch, its own compilation unit: the outgoing and the incoming
    /// `Color` images and a 0..1 progress in, one image of a colour ValueType out, read as a
    /// `Color`. `None` cuts.
    ///
    /// How long a switch takes is a pin that comes and goes with it, because it means nothing
    /// without one and a pin that must be fed and then ignored is a pin the caller wires for
    /// nothing; wire it by name (`input_pin("transition_duration")`), as with any pin a HirNode
    /// builds rather than declares.
    pub fn set_transition(&mut self, transition: Option<Box<dyn ErasedHirNode>>) {
        self.transition_duration = transition.is_some().then(|| {
            // A pin holds no domain: the value fed to it is in it already.
            let (default, editing_spec, _) = transition_duration_default();
            InputPin::new_accepting_cpu_value("transition_duration")
                .with_default(default)
                .with_editing_spec(editing_spec)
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

    /// The crossfade and how long it lasts. `None` for a cut - and then its duration pin is not
    /// in the HirNode's pin surface either.
    pub fn transition(&self) -> Result<Option<SwitcherTransition<'_>>> {
        let Some(transition) = &self.transition else {
            return Ok(None);
        };
        let duration = self
            .transition_duration
            .as_ref()
            .internal_context("a switcher with a transition has a duration pin")?;
        Ok(Some(SwitcherTransition {
            body: transition,
            duration,
        }))
    }
}

/// A `Color` image read back from a clip or a transition: a `Color` as it is, `Radiance` shown
/// as a `Color` reader shows it, its alpha premultiplied where a conversion writes one.
fn shown_as_a_color() -> BodyOutput {
    BodyOutput {
        data_type: DataType::COLOR_IMAGE,
        accepts: Some(AcceptedEncodings::Color(ColorAccepts::every_color(
            AlphaEncoding::Premultiplied,
        ))),
    }
}

/// A switcher's crossfade: what it runs, and how long it lasts.
pub struct SwitcherTransition<'a> {
    pub body: &'a Callee,
    pub duration: &'a InputPin<DtyDuration>,
}

// Boxed: the pins plus the held clips and transition make it the largest variant by far.
impl IntoIrNode for HirSwitcher {
    fn into_node(self) -> IrNode {
        IrNode::Switcher(Box::new(self))
    }
}

/// Its role inputs are its clock's, then its bodies'.
impl ForwardsRoles for HirSwitcher {
    fn role_inputs(&self) -> &[InputPin<TypedAtConstruction>] {
        &self.role_inputs
    }

    fn role_inputs_mut(&mut self) -> &mut Vec<InputPin<TypedAtConstruction>> {
        &mut self.role_inputs
    }

    /// Its clips, then its transition, then `transparent_fill`.
    fn bodies(&self) -> Vec<&Callee> {
        (self.clips.iter().map(|clip| &clip.scene))
            .chain(&self.transition)
            .chain(std::iter::once(&self.transparent_fill))
            .collect()
    }
}

impl DataOutputNode for HirSwitcher {
    fn data_type(&self) -> DataType {
        DataType::COLOR_IMAGE
    }
}

impl TypedHirNode for HirSwitcher {
    type Outputs = OutputPin<TypedAtConstruction>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        graph.add_atomic(self)
    }
}

impl HirSwitcher {
    // Feeds `HirNode::output_pin_specs`, which `#[derive(HirNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        // The clip it shows, or the transition between two.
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
    use crate::pin::InputPinGroup;
    use crate::pin::{NodeIndex, OutputPinAddress};

    fn pin_names(switcher: &HirSwitcher) -> Vec<&str> {
        switcher.input_pins().iter().map(|pin| pin.name()).collect()
    }

    /// The duration is derived from the config, not declared: it means nothing without a
    /// transition, and a pin that must be fed and then ignored is a pin the caller wires for
    /// nothing.
    #[test]
    fn the_duration_pin_exists_exactly_while_a_transition_does() {
        let mut switcher = HirSwitcher::new();
        assert!(!pin_names(&switcher).contains(&"transition_duration"));
        switcher.set_transition(Some(Box::new(HirGraph::new())));
        assert!(pin_names(&switcher).contains(&"transition_duration"));
        switcher.set_transition(None);
        assert!(!pin_names(&switcher).contains(&"transition_duration"));
        assert!(switcher.transition().unwrap().is_none());
    }

    /// Adding a clip keeps the pin of a role it already read, and what is plugged into it.
    #[test]
    fn a_role_pin_survives_adding_a_clip_with_its_connection() {
        let render_size = OutputPin::<TypedAtConstruction>::new_typed(
            OutputPinAddress::new(NodeIndex(0)),
            DataType::IMAGE_SIZE,
        );
        let mut switcher = HirSwitcher::new();
        switcher.add_column(column(0), label(0)).unwrap();
        switcher
            .input_pin("render_size")
            .unwrap()
            .connect(render_size)
            .unwrap();
        (switcher.add_clip(
            column(0),
            Key::of(&0),
            WhileHidden::Resume,
            Box::new(flat_color_initial(ColorValue::TRANSPARENT)),
        ))
        .unwrap();
        assert!(
            switcher
                .input_pins()
                .iter()
                .any(|pin| pin.name() == "render_size" && pin.from().is_some())
        );
    }

    /// The id of the column `counter`.
    fn column(counter: u64) -> AuthoredId {
        AuthoredId::new(3, counter)
    }

    /// The label selecting the column `counter`.
    fn label(counter: u64) -> String {
        format!("column {counter}")
    }

    /// A switcher of the columns 0 and 1.
    fn two_columns() -> HirSwitcher {
        let mut switcher = HirSwitcher::new();
        for counter in 0..2 {
            switcher
                .add_column(column(counter), label(counter))
                .unwrap();
        }
        switcher
    }

    fn clip() -> Box<dyn ErasedHirNode> {
        Box::new(flat_color_initial(ColorValue::TRANSPARENT))
    }

    #[test]
    fn a_column_holds_one_clip_at_most() {
        let mut switcher = two_columns();
        (switcher.add_clip(column(1), Key::of(&2), WhileHidden::Resume, clip())).unwrap();
        assert!((switcher.add_clip(column(1), Key::of(&3), WhileHidden::Resume, clip())).is_err());
    }

    #[test]
    fn no_two_clips_share_a_key() {
        let mut switcher = two_columns();
        (switcher.add_clip(column(0), Key::of(&0), WhileHidden::Resume, clip())).unwrap();
        assert!((switcher.add_clip(column(1), Key::of(&0), WhileHidden::Resume, clip())).is_err());
    }

    #[test]
    fn a_clip_goes_in_a_column_it_has() {
        let mut switcher = two_columns();
        assert!((switcher.add_clip(column(2), Key::of(&0), WhileHidden::Resume, clip())).is_err());
    }

    #[test]
    fn no_two_columns_share_an_id_or_a_label() {
        assert!(two_columns().add_column(column(1), label(2)).is_err());
        assert!(two_columns().add_column(column(2), label(1)).is_err());
    }
}
