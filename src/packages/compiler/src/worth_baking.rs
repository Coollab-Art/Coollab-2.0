//! Whether a function read where composition happens is read through a bake ([`worth_baking`]):
//! the one rule every composition site asks, which reads the function through a `HirStored` that
//! `insert_bakes` then places like any bake.

use crate::gpu_helpers::ImageFilter;
use serde::{Deserialize, Serialize};
use std::fmt;

/// What a read of a function baked costs per read instead of the function, in the units of
/// `shader_interface`'s cost: one texel read through a hardware sampler, or four mixed by hand,
/// and the frame arithmetic placing them.
// TODO(Compiler) provisional, from instruction latencies, until the bench scenario `bake_cost`
// calibrates them.
pub(crate) fn baked_read_cost(filter: ImageFilter) -> f64 {
    match filter {
        ImageFilter::Hardware => 16.,
        ImageFilter::ByHand => 48.,
    }
}

/// How a UiNode's output is read where something composes it: the user's trade of the image
/// against speed, where [`worth_baking`]'s estimate is wrong.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default, Serialize, Deserialize)]
pub enum BakeSetting {
    /// Baked where reading it baked is estimated cheaper and loses no detail.
    #[default]
    Auto,
    /// Always read baked: may trade its detail for speed.
    Always,
    /// Never baked where nothing requires it: may only cost speed.
    Never,
}

/// What [`worth_baking`] weighs.
#[derive(Clone, Copy, Debug)]
pub(crate) struct BakeQuestion {
    /// How many times the function is read per point its outermost reader evaluates - each tap and
    /// each loop of every reader in between counted.
    pub(crate) reads: f64,
    /// What one evaluation of the function costs, what it reads decided first (`function_cost`).
    pub(crate) cost: f64,
    /// What one read of its bake costs instead ([`baked_read_cost`]).
    pub(crate) baked_read_cost: f64,
    /// Whether its reader reads it finer than the bake's texels, or nobody knows how fine: a bake
    /// would lose detail there.
    pub(crate) magnifies: bool,
    /// Whether it needs the fragment stage its reader does not have: only a bake can read it.
    pub(crate) needs_fragment_stage: bool,
    pub(crate) setting: BakeSetting,
}

impl BakeQuestion {
    /// A function read once per point, which `Auto` never bakes for cost: what a site deciding
    /// only whether a bake is required asks.
    pub(crate) fn composed_once() -> Self {
        Self {
            reads: 1.,
            cost: 0.,
            baked_read_cost: 0.,
            magnifies: true,
            needs_fragment_stage: false,
            setting: BakeSetting::Auto,
        }
    }
}

/// Whether a function is read baked, and why.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct BakeDecision {
    pub baked: bool,
    pub reason: BakeReason,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum BakeReason {
    /// Its reader cannot run it: baked whatever the setting says.
    NeedsFragmentStage,
    /// Baked: evaluating it once per texel and reading the bake costs less.
    Cheaper { reads: f64, cost: f64 },
    /// Composed: reading a bake would cost more than running it at each read.
    Dearer { reads: f64, cost: f64 },
    /// Composed: cheaper baked, but its reader reads finer than the bake's texels.
    WouldMagnify { reads: f64, cost: f64 },
    /// As the UiNode's switch says, `Always` or `Never`.
    Set(BakeSetting),
}

impl fmt::Display for BakeDecision {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let outcome = if self.baked { "baked" } else { "composed" };
        match self.reason {
            BakeReason::NeedsFragmentStage => {
                write!(formatter, "needs the fragment stage: {outcome}")
            }
            BakeReason::Cheaper { reads, cost } | BakeReason::Dearer { reads, cost } => {
                write!(
                    formatter,
                    "read {reads}x per point, cost {cost:.0}: {outcome}"
                )
            }
            BakeReason::WouldMagnify { reads, cost } => write!(
                formatter,
                "read {reads}x per point, cost {cost:.0}, read finer than a bake's pixels: {outcome}"
            ),
            BakeReason::Set(setting) => write!(formatter, "set to {setting:?}: {outcome}"),
        }
    }
}

/// Whether reading the function `question` describes through a bake is worth it: required where
/// it needs the fragment stage; else as the setting says, `Auto` baking where a bake at the
/// reader's resolution - evaluated once per point - plus reading it costs less than evaluating it
/// at every read, and never where its reader reads finer than the bake's texels: Auto only trades
/// speed, never the image. Deterministic, so the same graph renders the same.
pub(crate) fn worth_baking(question: &BakeQuestion) -> BakeDecision {
    let decided = |baked, reason| BakeDecision { baked, reason };
    if question.needs_fragment_stage {
        return decided(true, BakeReason::NeedsFragmentStage);
    }
    let BakeQuestion {
        reads,
        cost,
        baked_read_cost,
        ..
    } = *question;
    match question.setting {
        BakeSetting::Always => return decided(true, BakeReason::Set(BakeSetting::Always)),
        BakeSetting::Never => return decided(false, BakeReason::Set(BakeSetting::Never)),
        BakeSetting::Auto => {}
    }
    // Per point of the reader: the bake evaluates the function once per texel, as many texels as
    // the reader has points.
    let cheaper = cost + reads * baked_read_cost < reads * cost;
    match (cheaper, question.magnifies) {
        (true, false) => decided(true, BakeReason::Cheaper { reads, cost }),
        (true, true) => decided(false, BakeReason::WouldMagnify { reads, cost }),
        (false, _) => decided(false, BakeReason::Dearer { reads, cost }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn question(reads: f64, cost: f64) -> BakeQuestion {
        BakeQuestion {
            reads,
            cost,
            baked_read_cost: baked_read_cost(ImageFilter::ByHand),
            magnifies: false,
            needs_fragment_stage: false,
            setting: BakeSetting::Auto,
        }
    }

    #[test]
    fn a_cheap_function_read_at_nine_taps_is_composed() {
        assert!(!worth_baking(&question(9., 10.)).baked);
    }

    #[test]
    fn a_heavy_function_read_at_nine_taps_is_baked() {
        let decision = worth_baking(&question(9., 1000.));
        assert!(decision.baked);
        assert!(matches!(decision.reason, BakeReason::Cheaper { .. }));
    }

    #[test]
    fn a_heavy_function_read_once_is_composed() {
        assert!(!worth_baking(&question(1., 1000.)).baked);
    }

    #[test]
    fn a_heavy_function_read_by_a_magnifying_reader_is_composed() {
        let decision = worth_baking(&BakeQuestion {
            magnifies: true,
            ..question(9., 1000.)
        });
        assert!(!decision.baked);
        assert!(matches!(decision.reason, BakeReason::WouldMagnify { .. }));
    }

    #[test]
    fn a_function_needing_the_fragment_stage_is_baked_whatever_its_setting() {
        for setting in [BakeSetting::Auto, BakeSetting::Always, BakeSetting::Never] {
            let decision = worth_baking(&BakeQuestion {
                needs_fragment_stage: true,
                setting,
                ..question(1., 1.)
            });
            assert_eq!(decision.reason, BakeReason::NeedsFragmentStage);
            assert!(decision.baked);
        }
    }

    #[test]
    fn the_setting_overrides_the_estimate() {
        let always = worth_baking(&BakeQuestion {
            setting: BakeSetting::Always,
            ..question(1., 1.)
        });
        assert!(always.baked);
        let never = worth_baking(&BakeQuestion {
            setting: BakeSetting::Never,
            ..question(9., 1000.)
        });
        assert!(!never.baked);
    }
}
