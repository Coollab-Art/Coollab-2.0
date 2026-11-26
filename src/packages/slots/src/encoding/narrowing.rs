use crate::{ClockRole, InheritedRole, Role};
use utils::Clamped;

/// What the compiler does where it narrows a value's integer width: the user
/// never picks it, since encodings are invisible to them.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Narrowing {
    /// A counter keeps working: it wraps into the non-negative range, so
    /// `frame_index % n` goes on (a negative `%` is undefined in GLSL).
    Wrap,
    /// The high half mixed into the low one, so distinct seeds stay distinct.
    Fold,
    /// The nearest representable value.
    Clamp,
}

impl Narrowing {
    /// How narrowing an integer to 32 bits treats a value that doesn't fit,
    /// decided by the role its slot plays.
    pub fn for_role(role: Option<&Role>) -> Narrowing {
        match role {
            Some(Role::Inherited(InheritedRole::Clock(
                ClockRole::FrameIndex | ClockRole::StepIndex,
            ))) => Narrowing::Wrap,
            Some(Role::Seed | Role::Inherited(InheritedRole::Placement)) => Narrowing::Fold,
            _ => Narrowing::Clamp,
        }
    }

    pub fn to_i32(self, value: i64) -> i32 {
        match self {
            #[expect(clippy::cast_possible_truncation, reason = "wrapped into range first")]
            Narrowing::Wrap => value.rem_euclid(1 << 31) as i32,
            #[expect(
                clippy::cast_possible_truncation,
                reason = "the high half is mixed in first"
            )]
            Narrowing::Fold => (value ^ (value >> 32)) as i32,
            #[expect(clippy::cast_possible_truncation, reason = "clamped into range first")]
            Narrowing::Clamp => value.clamped(i64::from(i32::MIN), i64::from(i32::MAX)) as i32,
        }
    }

    pub fn to_u32(self, value: i64) -> u32 {
        match self {
            #[expect(clippy::cast_possible_truncation, reason = "wrapped into range first")]
            Narrowing::Wrap => value.rem_euclid(1 << 32) as u32,
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "the high half is mixed in first"
            )]
            Narrowing::Fold => (value ^ (value >> 32)) as u32,
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "clamped into range first"
            )]
            Narrowing::Clamp => value.clamped(0, i64::from(u32::MAX)) as u32,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A counter wraps, a seed folds, the rest clamps.
    #[test]
    fn narrowing_depends_on_the_role() {
        assert_eq!(
            Narrowing::for_role(Some(&Role::Inherited(InheritedRole::Clock(
                ClockRole::FrameIndex
            )))),
            Narrowing::Wrap
        );
        assert_eq!(Narrowing::for_role(Some(&Role::Seed)), Narrowing::Fold);
    }

    /// A frame index wraps, so `% n` goes on; distinct seeds differing only
    /// in their high half stay distinct; anything else clamps.
    #[test]
    fn narrowing_keeps_what_each_role_needs() {
        let past_i32 = i64::from(i32::MAX) + 3;
        assert_eq!(Narrowing::Wrap.to_i32(past_i32), 2);
        assert_eq!(Narrowing::Clamp.to_i32(past_i32), i32::MAX);
        assert_eq!(Narrowing::Clamp.to_i32(-past_i32), i32::MIN);
        assert_eq!(Narrowing::Clamp.to_u32(-1), 0);
        assert_ne!(
            Narrowing::Fold.to_i32(1),
            Narrowing::Fold.to_i32(1 + (1 << 32))
        );
        assert_eq!(Narrowing::Fold.to_i32(12), 12);
        assert_eq!(
            Narrowing::for_role(Some(&Role::Intensity)),
            Narrowing::Clamp
        );
        assert_eq!(Narrowing::for_role(None), Narrowing::Clamp);
    }
}
