//! How a mapping reads a MIDI control change: a knob's position, or an endless encoder's step,
//! the direction hidden in the value by its firmware's convention. Nothing in one message tells
//! them apart, so the reading is detected from the first messages of the control, and goes on
//! being detected after learn until it is sure (`355-Controller Mappings.md`).

use crate::ControlKind;
use serde::{Deserialize, Serialize};

/// How a mapping reads its control's control changes, and who said so.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Reading {
    pub mode: ReadingMode,
    pub set_by: SetBy,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
pub enum ReadingMode {
    /// Each value is a position along the control's travel: a knob, a fader.
    Absolute,
    /// Each value is a step, in this convention: an endless encoder.
    Relative(RelativeEncoding),
}

/// How an endless encoder writes a step into a control change's 7 bits.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
pub enum RelativeEncoding {
    /// 1 is +1, 127 is -1.
    TwosComplement,
    /// 65 is +1, 63 is -1.
    BinaryOffset,
    /// 1 is +1, 65 is -1.
    SignMagnitude,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
pub enum SetBy {
    /// Read from the control's messages: revised as more of them come while not `settled`.
    Detected { settled: bool },
    /// Picked by the user: never revised.
    Chosen,
}

/// The most detents one message of an encoder is taken to step by, turned fast: a value
/// reading as a larger step in a convention is not one of its.
const MAX_DETENTS: i64 = 16;

const ENCODINGS: [RelativeEncoding; 3] = [
    RelativeEncoding::TwosComplement,
    RelativeEncoding::BinaryOffset,
    RelativeEncoding::SignMagnitude,
];

impl Reading {
    /// The reading of a control mapped before any of its messages is heard: absolute, and,
    /// for a control change, still to be detected from its messages. Any other control is read
    /// as it says, for good.
    pub fn unheard(kind: ControlKind) -> Self {
        Self {
            mode: ReadingMode::Absolute,
            set_by: SetBy::Detected {
                settled: !matches!(kind, ControlKind::ControlChange(_)),
            },
        }
    }

    /// Whether more messages may still revise it.
    pub fn is_detecting(self) -> bool {
        self.set_by == SetBy::Detected { settled: false }
    }

    /// What `evidence` makes of a reading still detected: `None` when it stays as it is.
    /// Revisions only go towards more evidence: a relative reading only narrows its convention,
    /// never turns absolute, so an accelerating encoder's climbing steps keep it relative.
    pub(crate) fn revised(self, evidence: &Evidence) -> Option<Reading> {
        if !self.is_detecting() {
            return None;
        }
        let (mode, settled) = match self.mode {
            ReadingMode::Absolute => evidence.detected()?,
            ReadingMode::Relative(was) => {
                let candidates = evidence.candidates();
                let narrowed: Vec<RelativeEncoding> = (was.possible_when_picked().iter())
                    .copied()
                    .filter(|encoding| candidates.contains(encoding))
                    .collect();
                let [encoding] = narrowed[..] else {
                    return None;
                };
                // A pick told from its other side by the value now heard has seen both.
                let told_apart = encoding != was;
                let settled = told_apart || evidence.has_both_directions(encoding);
                (ReadingMode::Relative(encoding), settled)
            }
        };
        let revised = Reading {
            mode,
            set_by: SetBy::Detected { settled },
        };
        (revised != self).then_some(revised)
    }
}

impl RelativeEncoding {
    /// The step `value` says, in detents, negative for the other way.
    pub fn detents(self, value: u8) -> i64 {
        let value = i64::from(value);
        match self {
            RelativeEncoding::TwosComplement if value < 64 => value,
            RelativeEncoding::TwosComplement => value - 128,
            RelativeEncoding::BinaryOffset => value - 64,
            RelativeEncoding::SignMagnitude if value < 64 => value,
            RelativeEncoding::SignMagnitude => 64 - value,
        }
    }

    /// Whether `value` is a step this convention's encoder sends.
    fn reads_as_a_step(self, value: u8) -> bool {
        let detents = self.detents(value);
        detents != 0 && detents.abs() <= MAX_DETENTS
    }

    /// The conventions a reading of this one may have been picked for, one way only: 1s pick
    /// two's complement over sign-magnitude, 65s binary offset over sign-magnitude.
    fn possible_when_picked(self) -> &'static [RelativeEncoding] {
        match self {
            RelativeEncoding::TwosComplement => &[
                RelativeEncoding::TwosComplement,
                RelativeEncoding::SignMagnitude,
            ],
            RelativeEncoding::BinaryOffset => &[
                RelativeEncoding::BinaryOffset,
                RelativeEncoding::SignMagnitude,
            ],
            RelativeEncoding::SignMagnitude => &[RelativeEncoding::SignMagnitude],
        }
    }
}

/// What the messages of one control change said so far.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Evidence {
    /// Each value heard, one bit per value.
    seen: u128,
    /// The last two values heard, the last one last.
    last_two: [Option<u8>; 2],
    count: usize,
    /// One value twice in a row: a knob never sends it, it only sends when it moves.
    repeated: bool,
    /// Three values in a row climbing, or falling: a knob turned.
    monotonic: bool,
}

impl Evidence {
    pub(crate) fn heard(&mut self, value: u8) {
        let value = value.min(127);
        let [before, last] = self.last_two;
        if last == Some(value) {
            self.repeated = true;
        }
        if let (Some(before), Some(last)) = (before, last)
            && ((before < last && last < value) || (before > last && last > value))
        {
            self.monotonic = true;
        }
        self.seen |= 1 << value;
        self.last_two = [last, Some(value)];
        self.count += 1;
    }

    pub(crate) fn count(&self) -> usize {
        self.count
    }

    /// The reading the values heard point to, and whether they are enough to be sure: `None`
    /// before any, or for repeats no convention reads. Repeats read as relative; three values
    /// climbing or falling, or a value no encoder sends, as absolute; values going back and
    /// forth around one convention's zero as relative; anything else, a single message
    /// included, as absolute, until more come.
    pub(crate) fn detected(&self) -> Option<(ReadingMode, bool)> {
        if self.count == 0 {
            return None;
        }
        let candidates = self.candidates();
        if self.repeated {
            let encoding = picked(&candidates)?;
            return Some((
                ReadingMode::Relative(encoding),
                self.has_both_directions(encoding),
            ));
        }
        if self.monotonic || self.has_a_value_no_encoder_sends() {
            return Some((ReadingMode::Absolute, true));
        }
        if let Some(&encoding) =
            (candidates.iter()).find(|&&encoding| self.has_both_directions(encoding))
        {
            return Some((ReadingMode::Relative(encoding), true));
        }
        Some((ReadingMode::Absolute, false))
    }

    /// The conventions reading every value heard as a step.
    fn candidates(&self) -> Vec<RelativeEncoding> {
        ENCODINGS
            .into_iter()
            .filter(|encoding| self.values().all(|value| encoding.reads_as_a_step(value)))
            .collect()
    }

    fn has_both_directions(&self, encoding: RelativeEncoding) -> bool {
        let mut detents = self.values().map(|value| encoding.detents(value));
        let (mut up, mut down) = (false, false);
        for detents in &mut detents {
            up |= detents > 0;
            down |= detents < 0;
        }
        up && down
    }

    fn has_a_value_no_encoder_sends(&self) -> bool {
        self.values().any(|value| {
            ENCODINGS
                .iter()
                .all(|encoding| !encoding.reads_as_a_step(value))
        })
    }

    fn values(&self) -> impl Iterator<Item = u8> + '_ {
        (0..=127u8).filter(|value| self.seen & (1 << value) != 0)
    }
}

/// The convention one-way values point to among `candidates`: two's complement over
/// sign-magnitude for 1s, binary offset over sign-magnitude for 65s, sign-magnitude being the
/// rarest.
fn picked(candidates: &[RelativeEncoding]) -> Option<RelativeEncoding> {
    [
        RelativeEncoding::TwosComplement,
        RelativeEncoding::BinaryOffset,
        RelativeEncoding::SignMagnitude,
    ]
    .into_iter()
    .find(|encoding| candidates.contains(encoding))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn evidence(values: &[u8]) -> Evidence {
        let mut evidence = Evidence::default();
        for &value in values {
            evidence.heard(value);
        }
        evidence
    }

    fn detected(values: &[u8]) -> Option<(ReadingMode, bool)> {
        evidence(values).detected()
    }

    fn relative(encoding: RelativeEncoding) -> ReadingMode {
        ReadingMode::Relative(encoding)
    }

    fn detecting(mode: ReadingMode) -> Reading {
        Reading {
            mode,
            set_by: SetBy::Detected { settled: false },
        }
    }

    #[test]
    fn each_convention_reads_both_ways() {
        use RelativeEncoding::*;
        for (encoding, up, down) in [
            (TwosComplement, 1, 127),
            (BinaryOffset, 65, 63),
            (SignMagnitude, 1, 65),
        ] {
            assert_eq!(encoding.detents(up), 1, "{encoding:?}");
            assert_eq!(encoding.detents(down), -1, "{encoding:?}");
        }
        assert_eq!(TwosComplement.detents(125), -3);
        assert_eq!(BinaryOffset.detents(67), 3);
        assert_eq!(SignMagnitude.detents(67), -3);
    }

    #[test]
    fn a_knobs_climbing_values_read_as_absolute() {
        assert_eq!(detected(&[40, 41, 42]), Some((ReadingMode::Absolute, true)));
        assert_eq!(detected(&[3, 2, 1]), Some((ReadingMode::Absolute, true)));
    }

    #[test]
    fn repeated_values_read_as_relative_in_their_convention() {
        use RelativeEncoding::*;
        assert_eq!(
            detected(&[127, 127, 127]),
            Some((relative(TwosComplement), false))
        );
        assert_eq!(
            detected(&[63, 63, 63]),
            Some((relative(BinaryOffset), false))
        );
    }

    /// Turned one way only, 1 and 65 are each two conventions': the commoner is picked.
    #[test]
    fn one_way_ambiguous_values_pick_the_commoner_convention() {
        use RelativeEncoding::*;
        assert_eq!(
            detected(&[1, 1, 1]),
            Some((relative(TwosComplement), false))
        );
        assert_eq!(
            detected(&[65, 65, 65]),
            Some((relative(BinaryOffset), false))
        );
    }

    #[test]
    fn both_directions_tell_the_conventions_apart() {
        use RelativeEncoding::*;
        assert_eq!(detected(&[1, 127]), Some((relative(TwosComplement), true)));
        assert_eq!(detected(&[65, 63]), Some((relative(BinaryOffset), true)));
        assert_eq!(detected(&[1, 65]), Some((relative(SignMagnitude), true)));
    }

    #[test]
    fn an_accelerating_encoder_still_reads_as_relative() {
        use RelativeEncoding::*;
        assert_eq!(
            detected(&[65, 66, 66]),
            Some((relative(BinaryOffset), false))
        );
        assert_eq!(
            detected(&[1, 2, 3, 3]),
            Some((relative(TwosComplement), false))
        );
    }

    #[test]
    fn a_single_message_reads_as_absolute_until_more_come() {
        assert_eq!(detected(&[1]), Some((ReadingMode::Absolute, false)));
        assert_eq!(detected(&[]), None);
    }

    #[test]
    fn a_value_no_encoder_sends_reads_as_absolute() {
        assert_eq!(detected(&[64]), Some((ReadingMode::Absolute, true)));
        assert_eq!(detected(&[30, 31]), Some((ReadingMode::Absolute, true)));
    }

    #[test]
    fn an_ambiguous_pick_is_told_apart_by_its_other_side() {
        use RelativeEncoding::*;
        let reading = detecting(relative(TwosComplement));
        assert_eq!(
            reading.revised(&evidence(&[1, 1, 1, 65])),
            Some(Reading {
                mode: relative(SignMagnitude),
                set_by: SetBy::Detected { settled: true },
            })
        );
        // Heard in another session than its learn: the pick itself says which side was seen.
        assert_eq!(
            reading.revised(&evidence(&[65])),
            Some(Reading {
                mode: relative(SignMagnitude),
                set_by: SetBy::Detected { settled: true },
            })
        );
    }

    #[test]
    fn a_pick_seen_both_ways_settles() {
        use RelativeEncoding::*;
        let reading = detecting(relative(BinaryOffset));
        assert_eq!(
            reading.revised(&evidence(&[65, 65, 63])),
            Some(Reading {
                mode: relative(BinaryOffset),
                set_by: SetBy::Detected { settled: true },
            })
        );
    }

    #[test]
    fn an_absolute_read_from_one_message_is_revised_by_repeats() {
        let reading = detecting(ReadingMode::Absolute);
        assert_eq!(reading.revised(&evidence(&[1])), None);
        assert_eq!(
            reading.revised(&evidence(&[1, 1])),
            Some(detecting(relative(RelativeEncoding::TwosComplement)))
        );
    }

    #[test]
    fn an_accelerating_encoder_is_never_revised_to_absolute() {
        let reading = detecting(relative(RelativeEncoding::BinaryOffset));
        assert_eq!(reading.revised(&evidence(&[65, 65, 66, 67, 68])), None);
    }

    #[test]
    fn a_settled_or_chosen_reading_is_never_revised() {
        let repeats = evidence(&[1, 1, 1]);
        for set_by in [SetBy::Detected { settled: true }, SetBy::Chosen] {
            let reading = Reading {
                mode: ReadingMode::Absolute,
                set_by,
            };
            assert_eq!(reading.revised(&repeats), None);
        }
    }
}
