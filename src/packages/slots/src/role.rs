use crate::{Shape, SlotId, SlotType, TypeKind};
use serde::{Deserialize, Serialize};

/// What part a slot plays: it decides who fills it and which archetype its
/// scene has. A type never implies a role: a deadline and the current time
/// are both a `TimePoint`.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum Role {
    CurrentTime,
    FrameDelta,
    FrameIndex,
    FrameRate,
    /// Fires on the frame after a seek or a loop.
    TimeJump,
    CurrentDate,
    /// The size its caller asks `for_outputs` to render at. An empty
    /// `for_outputs` means the scene's only image output.
    RenderSize {
        for_outputs: Vec<SlotId>,
    },
    /// How far between two ticks the frame falls, for a scene stepped at a
    /// fixed rate to interpolate.
    TickProgress,
    Seed,
    /// Where the effect applies; absent means everywhere.
    Mask,
    /// How much the node applies its own effect: 0 gives back its input.
    Intensity,
    RequestExit,
    Finished,
    SurfaceNormal,
    MotionVectors,
    Archetype(ArchetypePart),
}

/// Whether every slot of a role in a subtree, left unplugged, gets the same
/// value: inherited ones are filled from the level above, local ones are
/// each node's own.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RoleScope {
    Inherited,
    Local,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum ArchetypePart {
    GeneratorOutput,
    ModifierInput,
    ModifierOutput,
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
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Archetype {
    Generator,
    Modifier,
    Analyzer,
    Sink,
    Transition,
    Blend,
}

/// Whether a slot is one of the inputs or one of the outputs.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Side {
    Input,
    Output,
}

impl Role {
    pub fn scope(&self) -> RoleScope {
        match self {
            Role::CurrentTime
            | Role::FrameDelta
            | Role::FrameIndex
            | Role::FrameRate
            | Role::TimeJump
            | Role::CurrentDate
            | Role::RenderSize { .. }
            | Role::TickProgress => RoleScope::Inherited,
            Role::Seed
            | Role::Mask
            | Role::Intensity
            | Role::RequestExit
            | Role::Finished
            | Role::SurfaceNormal
            | Role::MotionVectors
            | Role::Archetype(_) => RoleScope::Local,
        }
    }

    /// What a slot added to play an inherited role is called: `None` for a
    /// local role, which a slot plays among others.
    pub fn inherited_slot_id(&self) -> Option<&'static str> {
        match self {
            Role::CurrentTime => Some("current_time"),
            Role::FrameDelta => Some("frame_delta"),
            Role::FrameIndex => Some("frame_index"),
            Role::FrameRate => Some("frame_rate"),
            Role::TimeJump => Some("time_jump"),
            Role::CurrentDate => Some("current_date"),
            Role::RenderSize { .. } => Some("render_size"),
            Role::TickProgress => Some("tick_progress"),
            Role::Seed
            | Role::Mask
            | Role::Intensity
            | Role::RequestExit
            | Role::Finished
            | Role::SurfaceNormal
            | Role::MotionVectors
            | Role::Archetype(_) => None,
        }
    }

    /// What an inherited role's value is, which its caller passes; `None`
    /// for a local role, whose type varies per slot.
    pub fn inherited_type(&self) -> Option<SlotType> {
        let single = |kind| Some(SlotType::single(kind));
        match self {
            Role::CurrentTime => single(TypeKind::TimePoint),
            Role::FrameDelta => single(TypeKind::Duration),
            Role::FrameIndex => single(TypeKind::Integer),
            Role::FrameRate => single(TypeKind::Frequency),
            Role::TimeJump => single(TypeKind::Event),
            Role::CurrentDate => single(TypeKind::Date),
            Role::RenderSize { .. } => single(TypeKind::ImageSize),
            Role::TickProgress => single(TypeKind::Normalized),
            Role::Seed
            | Role::Mask
            | Role::Intensity
            | Role::RequestExit
            | Role::Finished
            | Role::SurfaceNormal
            | Role::MotionVectors
            | Role::Archetype(_) => None,
        }
    }

    /// The side a slot of this role must be on; `None` when either fits.
    pub fn side(&self) -> Option<Side> {
        match self {
            Role::CurrentTime
            | Role::FrameDelta
            | Role::FrameIndex
            | Role::FrameRate
            | Role::TimeJump
            | Role::CurrentDate
            | Role::RenderSize { .. }
            | Role::TickProgress
            | Role::Seed
            | Role::Mask
            | Role::Intensity
            | Role::RequestExit => Some(Side::Input),
            Role::Finished => Some(Side::Output),
            Role::SurfaceNormal | Role::MotionVectors => None,
            Role::Archetype(part) => Some(part.side()),
        }
    }

    /// Whether a slot of `slot_type` may play this role. An archetype part
    /// takes any type: a transition between Numbers is a transition.
    pub fn accepts(&self, slot_type: &SlotType) -> bool {
        if let Role::Archetype(_) = self {
            return true;
        }
        let Some(simple) = slot_type.as_simple() else {
            return false;
        };
        let single = |kind: TypeKind| simple.shape() == Shape::Single && *simple.kind() == kind;
        match self {
            Role::CurrentTime => single(TypeKind::TimePoint),
            Role::FrameDelta => single(TypeKind::Duration),
            Role::FrameIndex | Role::Seed => single(TypeKind::Integer),
            Role::FrameRate => single(TypeKind::Frequency),
            Role::TimeJump | Role::RequestExit | Role::Finished => single(TypeKind::Event),
            Role::CurrentDate => single(TypeKind::Date),
            Role::RenderSize { .. } => single(TypeKind::ImageSize),
            Role::TickProgress | Role::Intensity => single(TypeKind::Normalized),
            Role::Mask => {
                simple.shape() == Shape::Image
                    && *simple.kind() == TypeKind::Normalized
                    && simple.wrappers().optional
            }
            Role::SurfaceNormal => *simple.kind() == TypeKind::Direction3D,
            Role::MotionVectors => *simple.kind() == TypeKind::Displacement2D,
            Role::Archetype(_) => true,
        }
    }
}

impl ArchetypePart {
    pub fn side(self) -> Side {
        match self {
            ArchetypePart::ModifierInput
            | ArchetypePart::AnalyzerInput
            | ArchetypePart::SinkInput
            | ArchetypePart::TransitionFrom
            | ArchetypePart::TransitionTo
            | ArchetypePart::TransitionProgress
            | ArchetypePart::BlendOver
            | ArchetypePart::BlendUnder => Side::Input,
            ArchetypePart::GeneratorOutput
            | ArchetypePart::ModifierOutput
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

    /// The archetype whose parts are all among `parts`, the most specific
    /// first: a scene with a transition's four parts is a transition, not a
    /// generator for having an output.
    pub fn of(parts: &[ArchetypePart]) -> Option<Archetype> {
        [
            Archetype::Transition,
            Archetype::Blend,
            Archetype::Modifier,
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
    fn a_role_constrains_its_type_but_an_archetype_part_does_not() {
        let time = SlotType::single(TypeKind::TimePoint);
        assert!(Role::CurrentTime.accepts(&time));
        assert!(!Role::FrameDelta.accepts(&time));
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
