use crate::{
    BoolWidth, EditingSpec, Encoding, EnumValueBridge, FloatWidth, IntWidth, NormalizedWidth,
    Shape, SimpleType, SlotId, SlotType, TimeEncoding, TypeKind,
};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::fmt;
use strum::IntoEnumIterator;

/// What part a slot plays: it decides who fills it and which archetype its
/// scene has. A type never implies a role: a deadline and the current time
/// are both a `TimePoint`.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum Role {
    Inherited(InheritedRole),
    Seed,
    /// Where the effect applies; absent means everywhere.
    Mask,
    /// How much the scene applies its own effect: 0 gives back its input.
    Intensity,
    RequestExit,
    Finished,
    SurfaceNormal,
    MotionVectors,
    Archetype(ArchetypePart),
    /// The part a member plays in each row of a Table, or in an Entity.
    Element(ElementRole),
    /// The speaker a column of an audio Table feeds, or what is computed
    /// per column (a channel's volume).
    Channel(ChannelRole),
}

/// The canonical parts of an element, which DataNodes find a Table's columns by.
#[derive(
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Debug,
    Serialize,
    Deserialize,
    strum::EnumIter,
)]
pub enum ElementRole {
    /// The element's own position, never one it points at.
    Position,
    Rotation,
    Color,
    Velocity,
    Age,
    /// How long it lives; its age over its lifetime is derived, never stored.
    Lifetime,
    /// Its size: the dimension's vector of its full sides, the box it fits in - an ellipse for a
    /// disc whose sides differ.
    Size,
    /// A multiplier on top of its colour's alpha.
    Opacity,
    /// Survives births and deaths, where an index would shift.
    Id,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum ChannelRole {
    Left,
    Right,
    Center,
    LowFrequencyEffects,
    SurroundLeft,
    SurroundRight,
    /// An interface's channel with no speaker layout, counted from 0.
    Numbered(u16),
}

/// A role every slot of which, left unplugged in a subtree, gets the same
/// value, filled from the level above. A slot added to play it is named
/// after it and has its type.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum InheritedRole {
    /// A part of the clock its caller runs it on.
    Clock(ClockRole),
    CurrentDate,
    /// The size its caller asks `for_outputs` to render at. An empty
    /// `for_outputs` means the scene's only image output.
    RenderSize {
        for_outputs: Vec<SlotId>,
    },
    /// How far between two ticks the frame falls, for a scene stepped at a
    /// fixed rate to interpolate.
    TickProgress,
    /// How its caller asks its image output to be encoded, at each render:
    /// the preview, an 8-bit PNG and an HDR export each ask their own.
    OutputEncoding,
    /// Which placement of the scene this is, among every placement of it: a
    /// value its caller derives from the UiNodes placing the calls that led
    /// to it, from the entry's (`runtime::CallPath::placement`), so two
    /// placements of one scene, which share one function, tell themselves
    /// apart by it - a particle scene's random draws. Stable across
    /// recompiles and sessions while those UiNodes stay.
    Placement,
    /// The shape its particles have for the physics, a disk or a box, which a
    /// renderer draws by default: its particle scene's, a disk outside any.
    ParticleShape,
}

/// The shape every particle of a particle system has for its physics, its
/// `size` the sides of the box it fits in: what plays
/// [`InheritedRole::ParticleShape`]. A renderer draws it by default, and may
/// draw another shape. The matching `DtyParticleShape` pin marker is
/// hand-written in `runtime`: `EnumDataType` emits `::runtime::` paths, and
/// `slots` cannot depend on `runtime`.
#[derive(
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    Debug,
    Default,
    Serialize,
    Deserialize,
    EnumValueBridge,
    strum::EnumIter,
    schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum ParticleShape {
    /// The ellipse its `size` bounds; a disk for its physics, of its largest
    /// side.
    #[default]
    Disk,
    /// The rectangle, or box, of sides its `size`.
    Box,
}

/// The parts of a clock, which every driver answers alike from the clock it
/// holds.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize, strum::EnumIter)]
pub enum ClockRole {
    CurrentTime,
    /// How far time moved since the last frame: 0 on the first, while
    /// paused, and on a jump.
    FrameDelta,
    FrameIndex,
    /// How many steps the scene took before this one, on its call's clock:
    /// every frame, substep and tick counts one. Never repeats, unlike
    /// `FrameIndex`, which a scrub back or a fixed rate's jump repeats: only
    /// a restart counts from 0 again. What a value unique to each step
    /// derives from (a random seed).
    StepIndex,
    /// The frames per second its driver runs at, not one over the delta: it
    /// stays while paused.
    FrameRate,
    /// Fires on the frame after a seek or a loop.
    TimeJump,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum ArchetypePart {
    GeneratorOutput,
    ModifierInput,
    ModifierOutput,
    /// What a renderer makes visible: something that isn't an image.
    RendererInput,
    /// The image a renderer draws its input as.
    RendererOutput,
    AnalyzerInput,
    SinkInput,
    TransitionFrom,
    TransitionTo,
    TransitionProgress,
    TransitionOutput,
    BlendOver,
    BlendUnder,
    BlendOutput,
}

/// What a scene is, derived from the archetype parts its slots play, never
/// stored: a transition is any scene that has all four transition parts.
/// The parts are declared, never derived from comparing types
/// (`281-Renderer Archetype.md`).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Archetype {
    Generator,
    /// Gives back the type it takes, so modifiers chain.
    Modifier,
    /// Takes something that isn't an image and gives an image: makes it
    /// visible (particles drawn as sprites). The mirror of an analyzer.
    Renderer,
    Analyzer,
    Sink,
    Transition,
    Blend,
}

/// Whether a slot is one of the inputs or one of the outputs.
#[derive(
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Debug,
    Serialize,
    Deserialize,
    schemars::JsonSchema,
    strum::Display,
    strum::EnumString,
    strum::EnumIter,
)]
#[serde(rename_all = "snake_case")]
#[strum(serialize_all = "snake_case")]
pub enum Side {
    Input,
    Output,
}

impl Role {
    pub fn is_inherited(&self) -> bool {
        self.inherited().is_some()
    }

    pub fn inherited(&self) -> Option<&InheritedRole> {
        match self {
            Role::Inherited(role) => Some(role),
            Role::Seed
            | Role::Mask
            | Role::Intensity
            | Role::RequestExit
            | Role::Finished
            | Role::SurfaceNormal
            | Role::MotionVectors
            | Role::Archetype(_)
            | Role::Element(_)
            | Role::Channel(_) => None,
        }
    }

    /// The side a slot of this role must be on; `None` when either fits.
    pub fn side(&self) -> Option<Side> {
        match self {
            Role::Inherited(_) | Role::Seed | Role::Mask | Role::Intensity | Role::RequestExit => {
                Some(Side::Input)
            }
            Role::Finished => Some(Side::Output),
            Role::SurfaceNormal | Role::MotionVectors | Role::Element(_) | Role::Channel(_) => None,
            Role::Archetype(part) => Some(part.side()),
        }
    }

    /// Whether a slot of `slot_type` may play this role. An archetype part
    /// takes any type: a transition between Numbers is a transition. So does
    /// an element part: a Table column or an Entity's member alike.
    pub fn accepts(&self, slot_type: &SlotType) -> bool {
        if let Role::Archetype(_) | Role::Element(_) = self {
            return true;
        }
        let Some(simple) = slot_type.as_simple() else {
            return false;
        };
        let single = |kind: TypeKind| simple.shape() == Shape::Single && *simple.kind() == kind;
        match self {
            Role::Inherited(role) => role
                .slot_type()
                .as_simple()
                .is_some_and(|expected| single(*expected.kind())),
            Role::Seed => single(TypeKind::Integer),
            Role::RequestExit | Role::Finished => single(TypeKind::Event),
            Role::Intensity => single(TypeKind::Normalized),
            Role::Mask => {
                simple.shape() == Shape::Image
                    && *simple.kind() == TypeKind::Normalized
                    && simple.wrappers().optional
            }
            Role::SurfaceNormal => *simple.kind() == TypeKind::Direction3D,
            Role::MotionVectors => *simple.kind() == TypeKind::Displacement2D,
            Role::Channel(_) => {
                matches!(simple.shape(), Shape::Buffer | Shape::Single)
                    && *simple.kind() == TypeKind::Number
            }
            Role::Archetype(_) | Role::Element(_) => true,
        }
    }
}

impl InheritedRole {
    /// The render size of a scene's only image output.
    pub fn render_size() -> Self {
        InheritedRole::RenderSize {
            for_outputs: Vec::new(),
        }
    }

    /// What a slot added to play this role is called.
    pub fn slot_id(&self) -> SlotId {
        match self {
            InheritedRole::Clock(role) => role.slot_id(),
            InheritedRole::CurrentDate => SlotId::normalized_from("current_date"),
            InheritedRole::RenderSize { .. } => SlotId::normalized_from("render_size"),
            InheritedRole::TickProgress => SlotId::normalized_from("tick_progress"),
            InheritedRole::OutputEncoding => SlotId::normalized_from("output_encoding"),
            InheritedRole::Placement => SlotId::normalized_from("placement"),
            InheritedRole::ParticleShape => SlotId::normalized_from("particle_shape"),
        }
    }

    /// What the user reads it as: "Time", "Render Size".
    pub fn label(&self) -> &'static str {
        match self {
            InheritedRole::Clock(role) => role.label(),
            InheritedRole::CurrentDate => "Date",
            InheritedRole::RenderSize { .. } => "Render Size",
            InheritedRole::TickProgress => "Tick Progress",
            InheritedRole::OutputEncoding => "Output Encoding",
            InheritedRole::Placement => "Placement",
            InheritedRole::ParticleShape => "Particle Shape",
        }
    }

    /// The type of the value its caller passes.
    pub fn slot_type(&self) -> SlotType {
        SlotType::Simple(self.simple_type())
    }

    pub fn simple_type(&self) -> SimpleType {
        SimpleType::single(match self {
            InheritedRole::Clock(role) => role.type_kind(),
            InheritedRole::CurrentDate => TypeKind::Date,
            InheritedRole::RenderSize { .. } => TypeKind::ImageSize,
            InheritedRole::TickProgress => TypeKind::Normalized,
            InheritedRole::OutputEncoding => TypeKind::ImageEncoding,
            InheritedRole::Placement => TypeKind::Integer,
            InheritedRole::ParticleShape => TypeKind::Enum,
        })
    }

    /// How a slot added to play it is edited: the dropdown of an Enum's
    /// options, nothing to say otherwise.
    pub fn editing_spec(&self) -> EditingSpec {
        match self {
            InheritedRole::ParticleShape => ParticleShape::editing_spec(),
            InheritedRole::Clock(_)
            | InheritedRole::CurrentDate
            | InheritedRole::RenderSize { .. }
            | InheritedRole::TickProgress
            | InheritedRole::OutputEncoding
            | InheritedRole::Placement => EditingSpec::default(),
        }
    }

    /// The 64-bit form a driver gives its value in.
    pub fn driver_encoding(&self) -> Encoding {
        match self {
            InheritedRole::Clock(role) => role.driver_encoding(),
            InheritedRole::CurrentDate => Encoding::Date,
            InheritedRole::RenderSize { .. } => Encoding::ImageSize(IntWidth::I64),
            InheritedRole::TickProgress => Encoding::Normalized(NormalizedWidth::F64),
            InheritedRole::OutputEncoding => Encoding::ImageEncoding,
            InheritedRole::Placement => Encoding::Integer(IntWidth::I64),
            InheritedRole::ParticleShape => Encoding::Enum,
        }
    }
}

impl ChannelRole {
    /// The id of a member playing it.
    pub fn slot_id(self) -> SlotId {
        let name: Cow<'static, str> = match self {
            ChannelRole::Left => "left".into(),
            ChannelRole::Right => "right".into(),
            ChannelRole::Center => "center".into(),
            ChannelRole::LowFrequencyEffects => "low_frequency_effects".into(),
            ChannelRole::SurroundLeft => "surround_left".into(),
            ChannelRole::SurroundRight => "surround_right".into(),
            ChannelRole::Numbered(index) => format!("channel_{index}").into(),
        };
        SlotId::normalized_from(&name)
    }
}

impl ClockRole {
    /// What a slot added to play it is called.
    pub fn slot_id(self) -> SlotId {
        SlotId::normalized_from(match self {
            ClockRole::CurrentTime => "current_time",
            ClockRole::FrameDelta => "frame_delta",
            ClockRole::FrameIndex => "frame_index",
            ClockRole::StepIndex => "step_index",
            ClockRole::FrameRate => "frame_rate",
            ClockRole::TimeJump => "time_jump",
        })
    }

    /// What the user reads it as: "Time", "Frame Delta".
    pub fn label(self) -> &'static str {
        match self {
            ClockRole::CurrentTime => "Time",
            ClockRole::FrameDelta => "Frame Delta",
            ClockRole::FrameIndex => "Frame Index",
            ClockRole::StepIndex => "Step Index",
            ClockRole::FrameRate => "Frame Rate",
            ClockRole::TimeJump => "Time Jump",
        }
    }

    pub fn type_kind(self) -> TypeKind {
        match self {
            ClockRole::CurrentTime => TypeKind::TimePoint,
            ClockRole::FrameDelta => TypeKind::Duration,
            ClockRole::FrameIndex | ClockRole::StepIndex => TypeKind::Integer,
            ClockRole::FrameRate => TypeKind::Frequency,
            ClockRole::TimeJump => TypeKind::Event,
        }
    }

    pub fn driver_encoding(self) -> Encoding {
        match self {
            ClockRole::CurrentTime => Encoding::TimePoint(TimeEncoding::NanosecondsI64),
            ClockRole::FrameDelta => Encoding::Duration(TimeEncoding::NanosecondsI64),
            ClockRole::FrameIndex | ClockRole::StepIndex => Encoding::Integer(IntWidth::I64),
            ClockRole::FrameRate => Encoding::Frequency(FloatWidth::F64),
            ClockRole::TimeJump => Encoding::Event(BoolWidth::Native),
        }
    }
}

impl fmt::Display for InheritedRole {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}", self.slot_id())
    }
}

impl fmt::Display for Role {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Role::Inherited(role) => role.fmt(formatter),
            Role::Seed => formatter.write_str("seed"),
            Role::Mask => formatter.write_str("mask"),
            Role::Intensity => formatter.write_str("intensity"),
            Role::RequestExit => formatter.write_str("request_exit"),
            Role::Finished => formatter.write_str("finished"),
            Role::SurfaceNormal => formatter.write_str("surface_normal"),
            Role::MotionVectors => formatter.write_str("motion_vectors"),
            Role::Archetype(part) => part.fmt(formatter),
            Role::Element(part) => write!(formatter, "element.{}", part.slot_id()),
            Role::Channel(channel) => write!(formatter, "channel.{}", channel.slot_id()),
        }
    }
}

impl ElementRole {
    /// What a member playing it is called when nothing else names it.
    pub fn slot_id(self) -> SlotId {
        SlotId::normalized_from(match self {
            ElementRole::Position => "position",
            ElementRole::Rotation => "rotation",
            ElementRole::Color => "color",
            ElementRole::Velocity => "velocity",
            ElementRole::Age => "age",
            ElementRole::Lifetime => "lifetime",
            ElementRole::Size => "size",
            ElementRole::Opacity => "opacity",
            ElementRole::Id => "element_id",
        })
    }

    /// The role whose [`Self::slot_id`] is `name`.
    pub fn named(name: &str) -> Option<Self> {
        ElementRole::iter().find(|role| role.slot_id().as_str() == name)
    }

    /// What the user reads it as: "Color", "Element Id".
    pub fn label(self) -> &'static str {
        match self {
            ElementRole::Position => "Position",
            ElementRole::Rotation => "Rotation",
            ElementRole::Color => "Color",
            ElementRole::Velocity => "Velocity",
            ElementRole::Age => "Age",
            ElementRole::Lifetime => "Lifetime",
            ElementRole::Size => "Size",
            ElementRole::Opacity => "Opacity",
            ElementRole::Id => "Element Id",
        }
    }
}

impl fmt::Display for ArchetypePart {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            ArchetypePart::GeneratorOutput => "generator.output",
            ArchetypePart::ModifierInput => "modifier.input",
            ArchetypePart::ModifierOutput => "modifier.output",
            ArchetypePart::RendererInput => "renderer.input",
            ArchetypePart::RendererOutput => "renderer.output",
            ArchetypePart::AnalyzerInput => "analyzer.input",
            ArchetypePart::SinkInput => "sink.input",
            ArchetypePart::TransitionFrom => "transition.from",
            ArchetypePart::TransitionTo => "transition.to",
            ArchetypePart::TransitionProgress => "transition.progress",
            ArchetypePart::TransitionOutput => "transition.output",
            ArchetypePart::BlendOver => "blend.over",
            ArchetypePart::BlendUnder => "blend.under",
            ArchetypePart::BlendOutput => "blend.output",
        })
    }
}

impl ArchetypePart {
    /// What the user reads it as: "Transition: From".
    pub fn label(self) -> &'static str {
        match self {
            ArchetypePart::GeneratorOutput => "Generator: Output",
            ArchetypePart::ModifierInput => "Modifier: Input",
            ArchetypePart::ModifierOutput => "Modifier: Output",
            ArchetypePart::RendererInput => "Renderer: Input",
            ArchetypePart::RendererOutput => "Renderer: Output",
            ArchetypePart::AnalyzerInput => "Analyzer: Input",
            ArchetypePart::SinkInput => "Sink: Input",
            ArchetypePart::TransitionFrom => "Transition: From",
            ArchetypePart::TransitionTo => "Transition: To",
            ArchetypePart::TransitionProgress => "Transition: Progress",
            ArchetypePart::TransitionOutput => "Transition: Output",
            ArchetypePart::BlendOver => "Blend: Over",
            ArchetypePart::BlendUnder => "Blend: Under",
            ArchetypePart::BlendOutput => "Blend: Output",
        }
    }

    pub fn side(self) -> Side {
        match self {
            ArchetypePart::ModifierInput
            | ArchetypePart::RendererInput
            | ArchetypePart::AnalyzerInput
            | ArchetypePart::SinkInput
            | ArchetypePart::TransitionFrom
            | ArchetypePart::TransitionTo
            | ArchetypePart::TransitionProgress
            | ArchetypePart::BlendOver
            | ArchetypePart::BlendUnder => Side::Input,
            ArchetypePart::GeneratorOutput
            | ArchetypePart::ModifierOutput
            | ArchetypePart::RendererOutput
            | ArchetypePart::TransitionOutput
            | ArchetypePart::BlendOutput => Side::Output,
        }
    }
}

impl Archetype {
    /// The parts a scene needs, all of them, to be of this archetype.
    pub fn parts(self) -> &'static [ArchetypePart] {
        match self {
            Archetype::Generator => &[ArchetypePart::GeneratorOutput],
            Archetype::Modifier => &[ArchetypePart::ModifierInput, ArchetypePart::ModifierOutput],
            Archetype::Renderer => &[ArchetypePart::RendererInput, ArchetypePart::RendererOutput],
            Archetype::Analyzer => &[ArchetypePart::AnalyzerInput],
            Archetype::Sink => &[ArchetypePart::SinkInput],
            Archetype::Transition => &[
                ArchetypePart::TransitionFrom,
                ArchetypePart::TransitionTo,
                ArchetypePart::TransitionProgress,
                ArchetypePart::TransitionOutput,
            ],
            Archetype::Blend => &[
                ArchetypePart::BlendOver,
                ArchetypePart::BlendUnder,
                ArchetypePart::BlendOutput,
            ],
        }
    }

    /// The part its output plays; `None` for an archetype with no output (a
    /// sink, an analyzer).
    pub fn output_part(self) -> Option<ArchetypePart> {
        (self.parts().iter().copied()).find(|part| part.side() == Side::Output)
    }

    /// The archetype whose parts are all among `parts`, the most specific
    /// first: a scene with a transition's four parts is a transition, not a
    /// generator for having an output.
    pub fn of(parts: &[ArchetypePart]) -> Option<Archetype> {
        [
            Archetype::Transition,
            Archetype::Blend,
            Archetype::Modifier,
            Archetype::Renderer,
            Archetype::Generator,
            Archetype::Analyzer,
            Archetype::Sink,
        ]
        .into_iter()
        .find(|archetype| archetype.parts().iter().all(|part| parts.contains(part)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Accepts, Encoding, FloatWidth, InputSlot, InputSlotContract, Interface, OutputSlot,
        OutputSlotContract, Produces, SimpleType, SlotId, TypeKind,
    };

    /// An interface whose inputs play `parts` in that order, plus the
    /// output playing `output`.
    fn playing(parts: &[ArchetypePart], output: ArchetypePart) -> Interface {
        let number = || SimpleType::single(TypeKind::Number);
        let input = |index: usize, part: ArchetypePart| {
            let mut contract = InputSlotContract::new(
                SlotId::new(format!("input_{index}")).unwrap(),
                number(),
                Accepts::only(Encoding::Number(FloatWidth::F64)),
            );
            contract.role = Some(Role::Archetype(part));
            InputSlot::new(contract)
        };
        let mut output_contract = OutputSlotContract::new(
            SlotId::new("output").unwrap(),
            number(),
            Produces::AtRuntime,
        );
        output_contract.role = Some(Role::Archetype(output));
        Interface {
            inputs: (parts.iter().enumerate())
                .map(|(index, part)| input(index, *part))
                .collect(),
            outputs: vec![OutputSlot::new(output_contract)],
            functions: Vec::new(),
        }
    }

    /// A transition's main inputs are From then To, whatever their order,
    /// never its progress; a blend's Over then Under.
    #[test]
    fn main_inputs_come_in_the_archetype_s_order() {
        let transition = playing(
            &[
                ArchetypePart::TransitionProgress,
                ArchetypePart::TransitionTo,
                ArchetypePart::TransitionFrom,
            ],
            ArchetypePart::TransitionOutput,
        );
        let roles = |interface: &Interface| -> Vec<Option<Role>> {
            (interface.main_inputs().into_iter())
                .map(|input| input.contract.role.clone())
                .collect()
        };
        assert_eq!(
            roles(&transition),
            [
                Some(Role::Archetype(ArchetypePart::TransitionFrom)),
                Some(Role::Archetype(ArchetypePart::TransitionTo)),
            ]
        );
        assert_eq!(transition.main_outputs().len(), 1);
        let blend = playing(
            &[ArchetypePart::BlendUnder, ArchetypePart::BlendOver],
            ArchetypePart::BlendOutput,
        );
        assert_eq!(
            roles(&blend),
            [
                Some(Role::Archetype(ArchetypePart::BlendOver)),
                Some(Role::Archetype(ArchetypePart::BlendUnder)),
            ]
        );
    }

    #[test]
    fn a_transition_needs_all_four_parts() {
        let three = [
            ArchetypePart::TransitionFrom,
            ArchetypePart::TransitionTo,
            ArchetypePart::TransitionOutput,
        ];
        assert_eq!(Archetype::of(&three), None);
        let four = [
            ArchetypePart::TransitionFrom,
            ArchetypePart::TransitionTo,
            ArchetypePart::TransitionProgress,
            ArchetypePart::TransitionOutput,
        ];
        assert_eq!(Archetype::of(&four), Some(Archetype::Transition));
    }

    #[test]
    fn the_most_specific_archetype_wins() {
        let modifier = [
            ArchetypePart::ModifierInput,
            ArchetypePart::ModifierOutput,
            ArchetypePart::GeneratorOutput,
        ];
        assert_eq!(Archetype::of(&modifier), Some(Archetype::Modifier));
    }

    #[test]
    fn renderer_parts_win_over_a_generator_output_and_need_both_halves() {
        let renderer = [ArchetypePart::RendererInput, ArchetypePart::RendererOutput];
        assert_eq!(Archetype::of(&renderer), Some(Archetype::Renderer));
        let with_a_generator_output = [
            ArchetypePart::RendererInput,
            ArchetypePart::RendererOutput,
            ArchetypePart::GeneratorOutput,
        ];
        assert_eq!(
            Archetype::of(&with_a_generator_output),
            Some(Archetype::Renderer)
        );
        let half = [ArchetypePart::RendererInput, ArchetypePart::ModifierOutput];
        assert_eq!(Archetype::of(&half), None);
    }

    #[test]
    fn a_role_constrains_its_type_but_an_archetype_part_does_not() {
        let time = SlotType::single(TypeKind::TimePoint);
        assert!(Role::Inherited(InheritedRole::Clock(ClockRole::CurrentTime)).accepts(&time));
        assert!(!Role::Inherited(InheritedRole::Clock(ClockRole::FrameDelta)).accepts(&time));
        let text = SlotType::single(TypeKind::Text);
        assert!(Role::Archetype(ArchetypePart::TransitionFrom).accepts(&text));
        let mask = SlotType::image(TypeKind::Normalized);
        assert!(
            !Role::Mask.accepts(&mask),
            "a mask must be optional: absent means everywhere"
        );
        assert!(Role::Mask.accepts(&mask.optional()));
    }
}
