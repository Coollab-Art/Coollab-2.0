use crate::prelude::{NumberValue, Value};
use crate::{
    AcceptedEncodings, AlphaEncoding, BundleContract, Dimension, Encoding, Form, Held,
    InputSlotContract, LeafType, Member, OutputSlotContract, SimulationRole, SlotId, SlotType,
    Stored, Table, TimeEncodingUnit, ValueType, ValueTypeFamily, parse_one_of,
};
use derivative::Derivative;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::fmt;
use std::time::Duration;
use strum::IntoEnumIterator;
use utils::{Error, ImageSize, Result, user_error};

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
    /// What an output's function is to a simulation, which calls it where its step calls the role.
    Simulation(SimulationRole),
    /// An input playing it reads, while nothing is wired into it, the shape of the particles the
    /// renderer drawing it draws: an Enum of a particle shape's options (`disk`, `square`),
    /// carried by the Table it draws. It is for a function a renderer draws its particles as,
    /// placed there by default - the Particle Shape a Sprites draws by default, so its drawing
    /// follows the shape its particles collide as.
    ParticleShape,
}

/// The canonical parts of an element, which HirNodes find a Table's columns by.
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
    /// Its size: the dimension's vector of its full sides, the box it fits in, which a disk
    /// fills as an ellipse when its sides differ.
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
/// after it and has its type. Filled is not hidden: its slot is still a pin of
/// the UiNode placing its scene, drawn dimmed, on Auto until a wire overrides
/// it (`guidelines/editor.md`).
#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum InheritedRole {
    /// A part of the clock its caller runs it on.
    Clock(ClockRole),
    CurrentDate,
    /// The size its caller asks `for_outputs` to render at. An empty
    /// `for_outputs` means the scene's only image output, or, on a scene with
    /// no image output, the size its caller renders at.
    RenderSize {
        for_outputs: Vec<SlotId>,
    },
    /// The width of the size its caller renders at over its height. Derived from the render size
    /// ([`Self::derived_from`]) wherever a call gives its callee one, so the two never disagree.
    RenderAspectRatio,
    /// How far between two ticks the frame falls, for a scene stepped at a
    /// fixed rate to interpolate.
    TickProgress,
    /// How its caller asks its image output to be encoded, at each render:
    /// the preview, an 8-bit PNG and an HDR export each ask their own.
    OutputStorage,
    /// Which placement of the scene this is, among every placement of it: a
    /// value its caller derives from the UiNodes placing the calls that led
    /// to it, from the entry's (`runtime::CallPath::placement`), so two
    /// placements of one scene, which share one function, tell themselves
    /// apart by it - a particle scene's random draws. Stable across
    /// recompiles and sessions while those UiNodes stay.
    Placement,
    /// The arguments its caller shows a root computing a function of one number over, from the
    /// left edge of its image to the right, as `(start, end)`: a plot's, a ramp's. Given at each
    /// render, so panning one recompiles nothing.
    ViewedArguments,
    /// The values its caller shows a root plotting a function of one number over, from the bottom
    /// edge of its image to the top, as `(bottom, top)`.
    ViewedValues,
    /// What its caller hears, the last `history` of it at least: a channel Table, a
    /// `Buffer<Number>` column per speaker (left and right, a mono source feeding both), then
    /// the sample rate ([`audio_table`]). The one role whose readers ask for different values:
    /// where two meet, one parameter plays it, holding the longer history ([`Self::merged_with`]).
    Audio {
        history: Duration,
    },
}

/// The parts of a clock, which every driver answers alike from the clock it
/// holds.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize, strum::EnumIter)]
pub enum ClockRole {
    CurrentTime,
    /// How far time moved since the last frame: 0 on the first, while
    /// paused, and on a jump. A simulation passes its stages the duration of
    /// the step calling them instead: a substep's when it substeps, 0 while
    /// seeding.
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

/// Written by its name, `modifier.input`, as a file declares it ([`ArchetypePart::from_name`]).
#[derive(
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    Debug,
    Serialize,
    Deserialize,
    strum::EnumIter,
    strum::Display,
    strum::EnumString,
)]
pub enum ArchetypePart {
    #[strum(serialize = "generator.output")]
    GeneratorOutput,
    /// Its aliases are the parts it took over: a renderer's and an analyzer's ([`RENAMED_PARTS`]).
    #[strum(serialize = "modifier.input")]
    #[serde(alias = "RendererInput", alias = "AnalyzerInput")]
    ModifierInput,
    #[strum(serialize = "modifier.output")]
    #[serde(alias = "RendererOutput")]
    ModifierOutput,
    #[strum(serialize = "sink.input")]
    SinkInput,
    #[strum(serialize = "transition.from")]
    TransitionFrom,
    #[strum(serialize = "transition.to")]
    TransitionTo,
    #[strum(serialize = "transition.progress")]
    TransitionProgress,
    #[strum(serialize = "transition.output")]
    TransitionOutput,
    #[strum(serialize = "blend.over")]
    BlendOver,
    #[strum(serialize = "blend.under")]
    BlendUnder,
    #[strum(serialize = "blend.output")]
    BlendOutput,
    /// How much of its over a blend lays over its under: a part a blend may play, which none
    /// needs ([`Archetype::parts`]), what a Switcher's layer shows as its opacity.
    #[strum(serialize = "blend.opacity")]
    BlendOpacity,
}

/// What a scene is, derived from the archetype parts its slots play, never
/// stored: a transition is any scene that has all four transition parts.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, strum::EnumIter)]
pub enum Archetype {
    Generator,
    /// Takes a subject and gives a result, of any types: whether it renders its subject (a shape
    /// into its coverage, particles into sprites) or analyzes it follows from those types, never
    /// declared, so that it cannot contradict them
    /// (`358-Renderer and Analyzer Folded into Modifier.md`).
    Modifier,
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
    /// The archetype part it is, which makes its slot one of its scene's main pins.
    pub fn archetype_part(&self) -> Option<ArchetypePart> {
        match self {
            Role::Archetype(part) => Some(*part),
            _ => None,
        }
    }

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
            | Role::Channel(_)
            | Role::Simulation(_)
            | Role::ParticleShape => None,
        }
    }

    /// The side a slot of this role must be on; `None` when either fits.
    pub fn side(&self) -> Option<Side> {
        match self {
            Role::Inherited(_)
            | Role::Seed
            | Role::Mask
            | Role::Intensity
            | Role::RequestExit
            | Role::ParticleShape => Some(Side::Input),
            Role::Finished | Role::Simulation(_) => Some(Side::Output),
            Role::SurfaceNormal | Role::MotionVectors | Role::Element(_) | Role::Channel(_) => None,
            Role::Archetype(part) => Some(part.side()),
        }
    }

    /// It and `other` as one parameter playing both plays them: two values of one inherited
    /// role merged ([`InheritedRole::merged_with`]), equal roles as they are, `None` when they
    /// are two roles.
    pub fn merged_with(&self, other: &Role) -> Option<Role> {
        match (self, other) {
            (Role::Inherited(role), Role::Inherited(other)) if role.is_same_role_as(other) => {
                Some(Role::Inherited(role.merged_with(other)))
            }
            _ => (self == other).then(|| self.clone()),
        }
    }

    /// Whether a slot of `slot_type` may play this role. An archetype part
    /// takes any type: a transition between Numbers is a transition. So does
    /// an element part: a Table column or an Entity's member alike. A role
    /// passing a Table, the audio, takes only its Table.
    pub fn accepts(&self, slot_type: &SlotType) -> bool {
        let single = |value_type: ValueType| slot_type.single_value_type() == Some(&value_type);
        let leaf_is =
            |predicate: &dyn Fn(&LeafType) -> bool| slot_type.as_leaf().is_some_and(predicate);
        match self {
            Role::Inherited(role) => match role.slot_type() {
                SlotType::Leaf(expected) => single(*expected.value_type()),
                expected => *slot_type == expected,
            },
            Role::Seed => single(ValueType::Integer),
            Role::RequestExit | Role::Finished => single(ValueType::Event),
            Role::Intensity => single(ValueType::Percentage),
            Role::Mask => leaf_is(&|leaf| {
                leaf.is_function_of_a_position_2d()
                    && *leaf.value_type() == ValueType::Percentage
                    && leaf.wrappers().optional
            }),
            Role::SurfaceNormal => leaf_is(&|leaf| *leaf.value_type() == ValueType::Direction3D),
            Role::MotionVectors => leaf_is(&|leaf| *leaf.value_type() == ValueType::Displacement2D),
            Role::ParticleShape => single(ValueType::Enum),
            Role::Channel(_) => leaf_is(&|leaf| {
                matches!(leaf.form(), Form::List | Form::Value)
                    && *leaf.value_type() == ValueType::Number
            }),
            Role::Archetype(_) | Role::Element(_) | Role::Simulation(_) => true,
        }
    }
}

impl InheritedRole {
    /// The size its caller renders at.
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
            InheritedRole::RenderAspectRatio => SlotId::normalized_from("render_aspect_ratio"),
            InheritedRole::TickProgress => SlotId::normalized_from("tick_progress"),
            InheritedRole::OutputStorage => SlotId::normalized_from("output_storage"),
            InheritedRole::Placement => SlotId::normalized_from("placement"),
            InheritedRole::ViewedArguments => SlotId::normalized_from("viewed_arguments"),
            InheritedRole::ViewedValues => SlotId::normalized_from("viewed_values"),
            InheritedRole::Audio { .. } => SlotId::normalized_from("audio"),
        }
    }

    /// What the user reads it as: "Time", "Render Size".
    pub fn label(&self) -> &'static str {
        match self {
            InheritedRole::Clock(role) => role.label(),
            InheritedRole::CurrentDate => "Date",
            InheritedRole::RenderSize { .. } => "Render Size",
            InheritedRole::RenderAspectRatio => "Render Aspect Ratio",
            InheritedRole::TickProgress => "Tick Progress",
            InheritedRole::OutputStorage => "Output Storage",
            InheritedRole::Placement => "Placement",
            InheritedRole::ViewedArguments => "Viewed Arguments",
            InheritedRole::ViewedValues => "Viewed Values",
            InheritedRole::Audio { .. } => "Audio",
        }
    }

    /// The type of the value its caller passes.
    pub fn slot_type(&self) -> SlotType {
        match self.driver_value() {
            DriverValue::Single(value_type, _) => SlotType::single(value_type),
            DriverValue::AudioTable => audio_table().slot_type(),
        }
    }

    /// The contract of an input playing it, accepting what a driver gives: a value in the
    /// encoding a CPU value holds, or for a Table, each of its members so.
    pub fn input_contract(&self) -> InputSlotContract {
        let contract = match self.driver_value() {
            DriverValue::Single(value_type, encoding) => InputSlotContract::new(
                self.slot_id(),
                LeafType::single(value_type),
                AcceptedEncodings::only(encoding),
            ),
            DriverValue::AudioTable => {
                InputSlotContract::bundle(self.slot_id(), audio_table_input_contract())
            }
        };
        contract.with_role(Role::Inherited(self.clone()))
    }

    /// The contract of an output named `id` giving what a driver gives for it.
    pub fn output_contract(&self, id: SlotId) -> OutputSlotContract {
        match self.driver_value() {
            DriverValue::Single(value_type, encoding) => {
                OutputSlotContract::holding(id, LeafType::single(value_type), Held::Value(encoding))
            }
            DriverValue::AudioTable => {
                OutputSlotContract::bundle(id, audio_table_output_contract())
            }
        }
    }

    /// Whether it and `other` are one role, which one parameter plays: equal, but for the
    /// history two `Audio` readers ask, which [`Self::merged_with`] reconciles.
    pub fn is_same_role_as(&self, other: &InheritedRole) -> bool {
        match (self, other) {
            (InheritedRole::Audio { .. }, InheritedRole::Audio { .. }) => true,
            _ => self == other,
        }
    }

    /// It and `other`, one role ([`Self::is_same_role_as`]), as the one parameter playing both
    /// gives it: the longer history of two `Audio`s, else itself.
    pub fn merged_with(&self, other: &InheritedRole) -> InheritedRole {
        match (self, other) {
            (InheritedRole::Audio { history }, InheritedRole::Audio { history: other }) => {
                InheritedRole::Audio {
                    history: (*history).max(*other),
                }
            }
            _ => self.clone(),
        }
    }

    /// The role its value is computed from, wherever a call gives its callee that role and not
    /// this one: the render size, for its aspect ratio.
    pub fn derived_from(&self) -> Option<InheritedRole> {
        match self {
            InheritedRole::RenderAspectRatio => Some(InheritedRole::render_size()),
            InheritedRole::Clock(_)
            | InheritedRole::CurrentDate
            | InheritedRole::RenderSize { .. }
            | InheritedRole::TickProgress
            | InheritedRole::OutputStorage
            | InheritedRole::Placement
            | InheritedRole::ViewedArguments
            | InheritedRole::ViewedValues
            | InheritedRole::Audio { .. } => None,
        }
    }

    /// What a driver gives for it.
    fn driver_value(&self) -> DriverValue {
        let single = DriverValue::Single;
        match self {
            InheritedRole::Clock(role) => single(role.value_type(), role.driver_encoding()),
            InheritedRole::CurrentDate => single(ValueType::Date, Encoding::Date),
            InheritedRole::RenderSize { .. } => single(ValueType::ImageSize, Encoding::ImageSize),
            InheritedRole::RenderAspectRatio => single(ValueType::Number, Encoding::Number),
            InheritedRole::TickProgress => single(ValueType::Percentage, Encoding::Percentage),
            InheritedRole::OutputStorage => single(ValueType::ImageStorage, Encoding::ImageStorage),
            InheritedRole::Placement => single(ValueType::Integer, Encoding::Integer),
            InheritedRole::ViewedArguments | InheritedRole::ViewedValues => {
                single(ValueType::Vector2, Encoding::Vector2)
            }
            InheritedRole::Audio { .. } => DriverValue::AudioTable,
        }
    }
}

/// What a driver gives for an inherited role.
enum DriverValue {
    /// A single value, in the encoding a CPU value of it holds (`Format::of_cpu_value`).
    Single(ValueType, Encoding),
    /// The Table of [`audio_table`].
    AudioTable,
}

/// Adds `role` to `roles`, or merges it into the value of that role `roles` holds already
/// ([`InheritedRole::merged_with`]), so `roles` holds each role once.
pub fn add_inherited_role(roles: &mut Vec<InheritedRole>, role: InheritedRole) {
    match roles.iter_mut().find(|known| known.is_same_role_as(&role)) {
        Some(known) => *known = known.merged_with(&role),
        None => roles.push(role),
    }
}

/// What plays [`InheritedRole::RenderAspectRatio`] where the render size is `render_size`.
pub fn render_aspect_ratio(render_size: ImageSize) -> Value {
    let (width, height) = (render_size.width(), render_size.height());
    Value::Number(NumberValue(f64::from(width) / f64::from(height)))
}

/// The channels of the audio its caller passes (`InheritedRole::Audio`), in order: a source of
/// another layout is laid onto them by its driver (`laid_on_audio_channels`).
pub const AUDIO_CHANNELS: [ChannelRole; 2] = [ChannelRole::Left, ChannelRole::Right];

/// The channels of a source of any layout - a device, a file - laid on [`AUDIO_CHANNELS`]: a mono
/// source feeds both, a source of more channels its first ones, a source of none is silence.
pub fn laid_on_audio_channels(mut channels: Vec<Vec<f32>>) -> [Vec<f32>; AUDIO_CHANNELS.len()] {
    channels.truncate(AUDIO_CHANNELS.len());
    match <[Vec<f32>; AUDIO_CHANNELS.len()]>::try_from(channels) {
        Ok(channels) => channels,
        Err(mut mono_or_none) => {
            let mono = mono_or_none.pop().unwrap_or_default();
            [mono.clone(), mono]
        }
    }
}

/// The sample rate audio claims where nothing set one - silence, a stand-in device: the rate
/// audio devices commonly run at.
pub const SILENT_SAMPLE_RATE_IN_HERTZ: u32 = 48_000;

/// How many samples `duration` spans at `sample_rate_in_hertz`, rounded to the nearest: none at
/// a rate that is not a positive number. What a reader of the audio role reads, and what its
/// driver keeps to give it, so the two never differ by a sample.
pub fn audio_sample_count(duration: Duration, sample_rate_in_hertz: f64) -> usize {
    let count = (duration.as_secs_f64() * sample_rate_in_hertz).round();
    if count.is_finite() && count > 0.0 {
        count as usize
    } else {
        0
    }
}

/// The id of the audio Table's sample rate, which applies to its whole Table.
pub fn audio_sample_rate_id() -> SlotId {
    SlotId::normalized_from("sample_rate")
}

/// The Table of audio `InheritedRole::Audio` passes: a `Buffer<Number>` column per channel of
/// [`AUDIO_CHANNELS`], playing its role, then the sample rate, a `Frequency` for the whole Table.
pub fn audio_table() -> Table {
    let columns = AUDIO_CHANNELS
        .iter()
        .map(|channel| Member {
            id: channel.slot_id(),
            slot_type: SlotType::column_of(ValueType::Number),
            role: Some(Role::Channel(*channel)),
        })
        .collect();
    let sample_rate = Member {
        id: audio_sample_rate_id(),
        slot_type: SlotType::single(ValueType::Frequency),
        role: None,
    };
    #[expect(
        clippy::expect_used,
        reason = "distinct buffer columns and a single value always make a Table"
    )]
    Table::new(columns, vec![sample_rate]).expect("the audio Table is a Table")
}

/// [`audio_table`] as an input accepting what a driver gives: its numbers and its sample rate
/// each in the encoding a CPU value holds.
fn audio_table_input_contract() -> BundleContract<InputSlotContract> {
    let columns = AUDIO_CHANNELS.iter().map(|channel| {
        InputSlotContract::new(
            channel.slot_id(),
            LeafType::list(ValueType::Number),
            AcceptedEncodings::only(Encoding::Number),
        )
        .with_role(Role::Channel(*channel))
    });
    let sample_rate = InputSlotContract::new(
        audio_sample_rate_id(),
        LeafType::single(ValueType::Frequency),
        AcceptedEncodings::only(Encoding::Frequency),
    );
    #[expect(
        clippy::expect_used,
        reason = "the audio Table's members always make a Bundle"
    )]
    BundleContract::new(columns.chain([sample_rate]).collect(), true)
        .expect("the audio Table's members make a Bundle")
}

/// [`audio_table`] as an output giving what a driver gives: its numbers in `F32`.
fn audio_table_output_contract() -> BundleContract<OutputSlotContract> {
    let columns = AUDIO_CHANNELS.iter().map(|channel| {
        OutputSlotContract::column(
            channel.slot_id(),
            LeafType::list(ValueType::Number),
            Stored::NUMBER_F32,
            None,
        )
        .with_role(Role::Channel(*channel))
    });
    let sample_rate = OutputSlotContract::holding(
        audio_sample_rate_id(),
        LeafType::single(ValueType::Frequency),
        Held::Value(Encoding::Frequency),
    );
    #[expect(
        clippy::expect_used,
        reason = "the audio Table's members always make a Bundle"
    )]
    BundleContract::new(columns.chain([sample_rate]).collect(), true)
        .expect("the audio Table's members make a Bundle")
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

    pub fn value_type(self) -> ValueType {
        match self {
            ClockRole::CurrentTime => ValueType::TimePoint,
            ClockRole::FrameDelta => ValueType::Duration,
            ClockRole::FrameIndex | ClockRole::StepIndex => ValueType::Integer,
            ClockRole::FrameRate => ValueType::Frequency,
            ClockRole::TimeJump => ValueType::Event,
        }
    }

    pub fn driver_encoding(self) -> Encoding {
        match self {
            ClockRole::CurrentTime => Encoding::TimePoint {
                unit: TimeEncodingUnit::Nanoseconds,
            },
            ClockRole::FrameDelta => Encoding::Duration {
                unit: TimeEncodingUnit::Nanoseconds,
            },
            ClockRole::FrameIndex | ClockRole::StepIndex => Encoding::Integer,
            ClockRole::FrameRate => Encoding::Frequency,
            ClockRole::TimeJump => Encoding::Event,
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
            Role::Simulation(role) => write!(formatter, "simulation.{role}"),
            Role::ParticleShape => formatter.write_str("particle_shape"),
        }
    }
}

/// A particle's colour as its system stores it: in linear light, where colours blend and add up,
/// its alpha straight, overshooting 1 to hold light brighter than white.
const PARTICLE_COLOR_ENCODING: Encoding = Encoding::linear_color(AlphaEncoding::Straight);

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

    /// The role whose [`Self::slot_id`] is `name`, British spellings and usual abbreviations
    /// included (`colour`, `pos`).
    pub fn from_name(name: &str) -> Option<Self> {
        let name = match name {
            "colour" => "color",
            "pos" => "position",
            name => name,
        };
        ElementRole::iter().find(|role| role.slot_id().as_str() == name)
    }

    /// The encoding an element stores it in, in `dimension`: a particle system's, never its first
    /// writer's, each rule converting into the one it declares (`305-Every Encoding Declared.md`).
    pub fn stored_encoding(self, dimension: Dimension) -> Encoding {
        match self {
            ElementRole::Position | ElementRole::Velocity | ElementRole::Size => {
                ValueTypeFamily::Vector.shader_encoding(dimension)
            }
            ElementRole::Rotation => ValueTypeFamily::Rotation.shader_encoding(dimension),
            ElementRole::Color => PARTICLE_COLOR_ENCODING,
            ElementRole::Opacity => Encoding::Opacity,
            ElementRole::Age | ElementRole::Lifetime => Encoding::Duration {
                unit: TimeEncodingUnit::Seconds,
            },
            ElementRole::Id => Encoding::Integer,
        }
    }

    /// The encoding a column of `value_type` playing it is read in, in `dimension`
    /// ([`Encoding::column_read_encoding`] of its [`Self::stored_encoding`]): `None` for a column
    /// that cannot play it.
    pub fn column_read_encoding(
        self,
        value_type: ValueType,
        dimension: Dimension,
    ) -> Option<Encoding> {
        self.stored_encoding(dimension)
            .column_read_encoding(value_type)
    }

    /// Whether a column of `value_type` can play it, in a dimension at least.
    pub fn can_be_played_by(self, value_type: ValueType) -> bool {
        Dimension::iter()
            .any(|dimension| self.column_read_encoding(value_type, dimension).is_some())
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

impl ArchetypePart {
    /// Whether it is what an effect works on: a modifier's input, a blend's over and under, a
    /// transition's from and to - never a parameter, as a transition's progress is, nor an output,
    /// nor a sink's input, which sends out only what is wired into it, never a function standing
    /// in for it.
    pub fn is_subject(self) -> bool {
        match self {
            ArchetypePart::ModifierInput
            | ArchetypePart::BlendOver
            | ArchetypePart::BlendUnder
            | ArchetypePart::TransitionFrom
            | ArchetypePart::TransitionTo => true,
            ArchetypePart::SinkInput
            | ArchetypePart::TransitionProgress
            | ArchetypePart::BlendOpacity
            | ArchetypePart::GeneratorOutput
            | ArchetypePart::ModifierOutput
            | ArchetypePart::TransitionOutput
            | ArchetypePart::BlendOutput => false,
        }
    }

    /// The part a file writes `name`, its [`fmt::Display`] (`modifier.input`) or one of its
    /// [`RENAMED_PARTS`] (`renderer.input`).
    pub fn from_name(name: &str) -> Result<Self> {
        match renamed_part(name) {
            Some((_, part)) => Ok(part),
            None => parse_one_of(name, "archetype part"),
        }
    }

    /// What the user reads it as: "Transition: From".
    pub fn label(self) -> &'static str {
        match self {
            ArchetypePart::GeneratorOutput => "Generator: Output",
            ArchetypePart::ModifierInput => "Modifier: Input",
            ArchetypePart::ModifierOutput => "Modifier: Output",
            ArchetypePart::SinkInput => "Sink: Input",
            ArchetypePart::TransitionFrom => "Transition: From",
            ArchetypePart::TransitionTo => "Transition: To",
            ArchetypePart::TransitionProgress => "Transition: Progress",
            ArchetypePart::TransitionOutput => "Transition: Output",
            ArchetypePart::BlendOver => "Blend: Over",
            ArchetypePart::BlendUnder => "Blend: Under",
            ArchetypePart::BlendOutput => "Blend: Output",
            ArchetypePart::BlendOpacity => "Blend: Opacity",
        }
    }

    /// What a pin playing it reads where its slot declares no label: nothing for a scene's one
    /// main input or output, which its arrow already says; the pair's word where two main pins
    /// must be told apart ("Over", "From").
    pub fn default_pin_label(self) -> Option<&'static str> {
        match self {
            ArchetypePart::GeneratorOutput
            | ArchetypePart::ModifierInput
            | ArchetypePart::ModifierOutput
            | ArchetypePart::SinkInput
            | ArchetypePart::TransitionOutput
            | ArchetypePart::BlendOutput => None,
            ArchetypePart::TransitionFrom => Some("From"),
            ArchetypePart::TransitionTo => Some("To"),
            ArchetypePart::TransitionProgress => Some("Progress"),
            ArchetypePart::BlendOver => Some("Over"),
            ArchetypePart::BlendUnder => Some("Under"),
            ArchetypePart::BlendOpacity => Some("Opacity"),
        }
    }

    /// What names a slot playing it in words where it declares no label: its
    /// [`Self::default_pin_label`], else "Input" or "Output".
    pub fn name_in_words(self) -> &'static str {
        self.default_pin_label().unwrap_or(match self.side() {
            Side::Input => "Input",
            Side::Output => "Output",
        })
    }

    pub fn side(self) -> Side {
        match self {
            ArchetypePart::ModifierInput
            | ArchetypePart::SinkInput
            | ArchetypePart::TransitionFrom
            | ArchetypePart::TransitionTo
            | ArchetypePart::TransitionProgress
            | ArchetypePart::BlendOver
            | ArchetypePart::BlendUnder
            | ArchetypePart::BlendOpacity => Side::Input,
            ArchetypePart::GeneratorOutput
            | ArchetypePart::ModifierOutput
            | ArchetypePart::TransitionOutput
            | ArchetypePart::BlendOutput => Side::Output,
        }
    }
}

/// The names parts were written by before renderers and analyzers became modifiers, each read
/// forever as the part it became, with a warning ([`renamed_part_warning`]). See
/// `358-Renderer and Analyzer Folded into Modifier.md`.
pub const RENAMED_PARTS: [(&str, ArchetypePart); 3] = [
    ("renderer.input", ArchetypePart::ModifierInput),
    ("renderer.output", ArchetypePart::ModifierOutput),
    ("analyzer.input", ArchetypePart::ModifierInput),
];

/// Attached to the warning on a role written by an old name ([`renamed_part_warning`]), which a
/// project's older copy of a shipped entry may carry: updating it from the library fixes it, not
/// renaming it.
#[derive(Debug)]
pub struct OldPartName;

/// Attached to the refusal of a scene whose slots play no whole archetype, which a project's
/// older copy of a shipped entry written before an archetype was required may be: updating it
/// from the library fixes it.
#[derive(Debug)]
pub struct NoArchetype;

/// The old name `name` is, among [`RENAMED_PARTS`], and the part it is read as.
fn renamed_part(name: &str) -> Option<(&'static str, ArchetypePart)> {
    RENAMED_PARTS
        .into_iter()
        .find(|(old_name, _)| *old_name == name)
}

/// The warning on a file writing `old_name`, one of [`RENAMED_PARTS`], for `part`: its fix renames
/// it.
pub fn renamed_part_warning(old_name: &str, part: ArchetypePart) -> Error {
    user_error!("the role `{old_name}` is an old name of `{part}`")
        .fix(format!("rename the role `{old_name}` -> `{part}`"))
        .attach(OldPartName)
}

/// An [`ArchetypePart`] of one side, `$side`, written by its name as a file declares it: an
/// input's part never an output's, and back. It remembers an old name it was written by
/// ([`RENAMED_PARTS`]), for its file to warn of it - the same part whichever name it was written
/// by.
macro_rules! sided_part {
    ($(#[$doc:meta])* $name:ident, $side:expr) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, Derivative, Serialize, Deserialize)]
        #[derivative(PartialEq, Eq, Hash)]
        #[serde(try_from = "String", into = "String")]
        pub struct $name {
            part: ArchetypePart,
            /// The old name it was written by, if one.
            #[derivative(PartialEq = "ignore", Hash = "ignore")]
            renamed_from: Option<&'static str>,
        }

        impl $name {
            pub fn part(self) -> ArchetypePart {
                self.part
            }

            /// The warning that it was written by an old name ([`renamed_part_warning`]); `None`
            /// when it was written by its own.
            pub fn renamed_warning(self) -> Option<Error> {
                (self.renamed_from).map(|old_name| renamed_part_warning(old_name, self.part))
            }
        }

        impl TryFrom<ArchetypePart> for $name {
            type Error = Error;
            fn try_from(part: ArchetypePart) -> Result<Self> {
                let side: Side = $side;
                if part.side() == side {
                    return Ok(Self {
                        part,
                        renamed_from: None,
                    });
                }
                Err(
                    user_error!("an {side} plays `{part}`, an {}'s part", part.side())
                        .fix(format!("give it the part of an {side}, or none")),
                )
            }
        }

        impl TryFrom<String> for $name {
            type Error = Error;
            fn try_from(name: String) -> Result<Self> {
                let sided = Self::try_from(ArchetypePart::from_name(&name)?)?;
                Ok(Self {
                    renamed_from: renamed_part(&name).map(|(old_name, _)| old_name),
                    ..sided
                })
            }
        }

        impl From<$name> for String {
            fn from(part: $name) -> Self {
                part.part.to_string()
            }
        }
    };
}

sided_part!(
    /// An [`ArchetypePart`] an input plays, written by its name, `modifier.input`.
    InputPart,
    Side::Input
);
sided_part!(
    /// An [`ArchetypePart`] an output plays, written by its name, `modifier.output`.
    OutputPart,
    Side::Output
);

impl Archetype {
    /// What the user reads it as: "Blend".
    pub fn label(self) -> &'static str {
        match self {
            Archetype::Generator => "Generator",
            Archetype::Modifier => "Modifier",
            Archetype::Sink => "Sink",
            Archetype::Transition => "Transition",
            Archetype::Blend => "Blend",
        }
    }

    /// The parts a scene needs, all of them, to be of this archetype.
    pub fn parts(self) -> &'static [ArchetypePart] {
        match self {
            Archetype::Generator => &[ArchetypePart::GeneratorOutput],
            Archetype::Modifier => &[ArchetypePart::ModifierInput, ArchetypePart::ModifierOutput],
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
    /// sink).
    pub fn output_part(self) -> Option<ArchetypePart> {
        (self.parts().iter().copied()).find(|part| part.side() == Side::Output)
    }

    /// Whether it works on something wired into it ([`ArchetypePart::is_subject`]): a modifier,
    /// a transition or a blend - never a generator or a sink.
    pub fn is_effect(self) -> bool {
        self.parts().iter().any(|part| part.is_subject())
    }

    /// The archetype whose parts are all among `parts`, the most specific
    /// first: a scene with a transition's four parts is a transition, not a
    /// generator for having an output.
    pub fn of(parts: &[ArchetypePart]) -> Option<Archetype> {
        [
            Archetype::Transition,
            Archetype::Blend,
            Archetype::Modifier,
            Archetype::Generator,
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
        AcceptedEncodings, Encoding, InputSlot, InputSlotContract, Interface, LeafType, OutputSlot,
        OutputSlotContract, ProducedEncoding, SlotId, ValueType,
    };

    /// An interface whose inputs play `parts` in that order, plus the
    /// output playing `output`.
    fn playing(parts: &[ArchetypePart], output: ArchetypePart) -> Interface {
        let number = || LeafType::single(ValueType::Number);
        let input = |index: usize, part: ArchetypePart| {
            let mut contract = InputSlotContract::new(
                SlotId::new(format!("input_{index}")).unwrap(),
                number(),
                AcceptedEncodings::only(Encoding::Number),
            );
            contract.role = Some(Role::Archetype(part));
            InputSlot::new(contract)
        };
        let mut output_contract = OutputSlotContract::new(
            SlotId::new("output").unwrap(),
            number(),
            ProducedEncoding::AtRuntime,
        );
        output_contract.role = Some(Role::Archetype(output));
        Interface {
            inputs: (parts.iter().enumerate())
                .map(|(index, part)| input(index, *part))
                .collect(),
            outputs: vec![OutputSlot::new(output_contract)],
        }
    }

    /// A slot made to play a role takes the type its caller passes for it, a Table's included.
    #[test]
    fn a_role_s_contracts_take_the_role_s_type() {
        let audio = InheritedRole::Audio {
            history: Duration::from_millis(100),
        };
        for role in [InheritedRole::render_size(), audio] {
            assert_eq!(role.input_contract().slot_type(), role.slot_type());
            let id = SlotId::new("output").unwrap();
            assert_eq!(role.output_contract(id).slot_type(), role.slot_type());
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

    /// A Brick written before renderers and analyzers became modifiers keeps loading, warned.
    #[test]
    fn an_old_part_name_reads_as_the_modifier_s_with_a_warning() {
        let input = InputPart::try_from("renderer.input".to_owned()).unwrap();
        assert_eq!(input.part(), ArchetypePart::ModifierInput);
        let warning = input.renamed_warning().unwrap();
        assert!(
            warning
                .fixes()
                .iter()
                .any(|fix| fix.contains("modifier.input"))
        );
        let output = OutputPart::try_from("renderer.output".to_owned()).unwrap();
        assert_eq!(output.part(), ArchetypePart::ModifierOutput);
        assert!(output.renamed_warning().is_some());
        let current = InputPart::try_from("modifier.input".to_owned()).unwrap();
        assert!(current.renamed_warning().is_none());
        // The same part, whichever name it was written by.
        assert_eq!(input, current);
        assert!(OutputPart::try_from("renderer.input".to_owned()).is_err());
    }

    /// A Table's colours play `color` as they are, and its numbers an opacity, but not a colour.
    #[test]
    fn a_column_plays_a_role_of_its_kind_or_a_number_one() {
        let two = Dimension::Two;
        let read = |role: ElementRole, value_type| role.column_read_encoding(value_type, two);
        assert_eq!(
            read(ElementRole::Color, ValueType::Color),
            Some(PARTICLE_COLOR_ENCODING)
        );
        assert_eq!(
            read(ElementRole::Opacity, ValueType::Number),
            Some(Encoding::Number)
        );
        assert_eq!(read(ElementRole::Color, ValueType::Vector4), None);
        assert_eq!(read(ElementRole::Color, ValueType::Number), None);
    }

    /// A column can play a role it plays in one dimension at least: a Vector2 a position (in
    /// 2D), a Vector3 too (in 3D), a word none.
    #[test]
    fn a_column_can_play_a_role_it_plays_in_either_dimension() {
        assert!(ElementRole::Position.can_be_played_by(ValueType::Vector2));
        assert!(ElementRole::Position.can_be_played_by(ValueType::Vector3));
        assert!(!ElementRole::Position.can_be_played_by(ValueType::Vector4));
        assert!(!ElementRole::Opacity.can_be_played_by(ValueType::Color));
        assert!(!ElementRole::iter().any(|role| role.can_be_played_by(ValueType::Text)));
    }

    #[test]
    fn a_role_constrains_its_type_but_an_archetype_part_does_not() {
        let time = SlotType::single(ValueType::TimePoint);
        assert!(Role::Inherited(InheritedRole::Clock(ClockRole::CurrentTime)).accepts(&time));
        assert!(!Role::Inherited(InheritedRole::Clock(ClockRole::FrameDelta)).accepts(&time));
        let text = SlotType::single(ValueType::Text);
        assert!(Role::Archetype(ArchetypePart::TransitionFrom).accepts(&text));
        let mask = SlotType::function_of_a_position_2d(ValueType::Percentage);
        assert!(
            !Role::Mask.accepts(&mask),
            "a mask must be optional: absent means everywhere"
        );
        assert!(Role::Mask.accepts(&mask.optional()));
    }

    /// A mono source feeds both channels; a source of more channels its first two.
    #[test]
    fn a_source_s_channels_are_laid_on_left_and_right() {
        let mono = laid_on_audio_channels(vec![vec![1.0, 2.0]]);
        assert_eq!(mono, [vec![1.0, 2.0], vec![1.0, 2.0]]);
        let four = laid_on_audio_channels((1..=4).map(|channel| vec![channel as f32]).collect());
        assert_eq!(four, [vec![1.0], vec![2.0]]);
    }
}
