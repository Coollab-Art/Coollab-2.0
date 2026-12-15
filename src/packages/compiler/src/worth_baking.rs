//! Whether a function read where composition happens is read through a bake ([`worth_baking`]):
//! the one rule every composition site asks (`Calls::call`, the particle kernels, the texture
//! reads), weighing a static cost of the function and its reads per point, never baking where the
//! reader reads finer than the bake's texels. A site baking it reads the function through a
//! `HirStored` that `insert_bakes` then places like any bake. Why a static cost, and why Auto
//! trades detail only where code reads a texture: `336-Bakes Worth Their Cost.md`.

use crate::gpu_helpers::ImageFilter;
use runtime::AuthoredId;
use serde::{Deserialize, Serialize};
use std::fmt;

/// What one read of a sampled image costs - a bake, or any image read as a function - in the units
/// of `shader_interface`'s cost: one texel read through a hardware sampler, or four mixed by hand,
/// and the frame arithmetic placing them.
// The hardware read measured as `shader_interface/cost.rs`'s `TRANSCENDENTAL_COST` was: the loop
// of 64 rounds of transcendentals read baked adds 0.216 ms a tap from 1 to 25 taps, and 0.235 ms
// from 1 to 81 - at that measurement's 1.655 us an instruction, 131 to 142 instructions, 115 to
// 126 once the reader's own 16 a tap are taken out: 120, the texel read (`TEXTURE_READ_COST`)
// and the code placing it.
// TODO(Compiler) the read filtered by hand is not measured yet: three hardware reads, as the
// provisional weights had it, until an `_extras_bake_cost` source reads a bake by hand.
pub(crate) fn sampled_read_cost(filter: ImageFilter) -> f64 {
    const HARDWARE: f64 = 120.;
    match filter {
        ImageFilter::Hardware => HARDWARE,
        ImageFilter::ByHand => 3. * HARDWARE,
    }
}

/// How a UiNode's output is read where something composes it: the user's trade of the image
/// against speed, where [`worth_baking`]'s estimate is wrong.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BakeSetting {
    /// Baked where reading it baked is estimated cheaper and loses no detail - but where code reads
    /// it as a texture, baked at the render size whatever draws it.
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
    pub(crate) evaluations_per_point: f64,
    /// What one evaluation of the function costs, what it reads decided first (`function_cost`).
    pub(crate) cost: f64,
    /// What one read of its bake costs instead ([`sampled_read_cost`]).
    pub(crate) baked_read_cost: f64,
    /// How many texels its bake has per point its reader evaluates: 1 for a bake over the
    /// reader's grid, more for one over the frame grown as far as it is read from its points.
    pub(crate) texels_per_point: f64,
    /// How a bake would change the image beyond its resolution, where it would: `Auto` never bakes
    /// it for cost there.
    pub(crate) loss: Option<BakeLoss>,
    /// Whether it needs the fragment stage its reader does not have: only a bake can read it.
    pub(crate) needs_fragment_stage: bool,
    pub(crate) setting: BakeSetting,
}

/// Whether a function is read baked ([`Self::baked`]), as why.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum BakeDecision {
    /// Its reader cannot run it: baked whatever the setting says.
    NeedsFragmentStage,
    /// Baked: evaluating it once per texel and reading the bake costs less.
    Cheaper {
        evaluations_per_point: f64,
        cost: f64,
    },
    /// Composed: reading a bake would cost more than running it at each read.
    Costlier {
        evaluations_per_point: f64,
        cost: f64,
    },
    /// Composed: cheaper baked, but the bake would change the image beyond its resolution.
    WouldLose {
        evaluations_per_point: f64,
        cost: f64,
        loss: BakeLoss,
    },
    /// As the UiNode's switch says.
    Set(BakeOverride),
}

/// A bake switch set away from `Auto`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BakeOverride {
    Always,
    Never,
}

impl BakeDecision {
    pub fn baked(&self) -> bool {
        match self {
            Self::NeedsFragmentStage | Self::Cheaper { .. } | Self::Set(BakeOverride::Always) => {
                true
            }
            Self::Costlier { .. } | Self::WouldLose { .. } | Self::Set(BakeOverride::Never) => {
                false
            }
        }
    }
}

/// How reading a function baked would change the image beyond its resolution.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BakeLoss {
    /// Its reader reads it finer than the bake's texels, or nobody knows how fine: blurry where
    /// the function stays sharp.
    Detail,
    /// A function of a number, whose row covers its arguments from 0 to 1, read at arguments
    /// nobody knows lie there (a curve of a time in seconds): clamped to the row's edge.
    Range,
}

/// A decision [`worth_baking`] made where a composition read a function, as compiling records it
/// for whoever shows why a function is read baked (a UiNode's Inspector, a debug view).
#[derive(Clone, Debug, PartialEq)]
pub struct RecordedBake {
    /// The UiNode whose output the function is - the outermost of the scene compiled - where a
    /// UiNode placed it.
    pub ui_node: Option<AuthoredId>,
    pub function_label: String,
    /// How many times it is read per point its outermost reader evaluates.
    pub evaluations_per_point: f64,
    /// What one evaluation of it costs, in `shader_interface`'s units (`function_cost`).
    pub cost: f64,
    pub decision: BakeDecision,
}

/// Every [`RecordedBake`] of a compile, those of the scenes it places included, each once.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BakeDecisions(Vec<RecordedBake>);

impl BakeDecisions {
    pub fn all(&self) -> &[RecordedBake] {
        &self.0
    }

    /// Those of the function `ui_node` outputs, or of the functions inside the scene it places.
    pub fn of_ui_node(&self, ui_node: AuthoredId) -> impl Iterator<Item = &RecordedBake> {
        (self.0.iter()).filter(move |bake| bake.ui_node == Some(ui_node))
    }

    pub(crate) fn record(&mut self, bake: RecordedBake) {
        if !self.0.contains(&bake) {
            self.0.push(bake);
        }
    }

    /// Adds `inside`'s, those of the scene the UiNode `placed_by` places, each then that UiNode's:
    /// the one its scene's functions are seen through. Placed by no UiNode, each keeps its own.
    pub(crate) fn extend_placed_by(
        &mut self,
        inside: &BakeDecisions,
        placed_by: Option<AuthoredId>,
    ) {
        for bake in &inside.0 {
            self.record(RecordedBake {
                ui_node: placed_by.or(bake.ui_node),
                ..bake.clone()
            });
        }
    }
}

/// For a user.
impl fmt::Display for BakeSetting {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Auto => "Auto",
            Self::Always => "Always",
            Self::Never => "Never",
        })
    }
}

/// For a user.
impl fmt::Display for BakeOverride {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Always => "Always",
            Self::Never => "Never",
        })
    }
}

impl fmt::Display for BakeDecision {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let outcome = if self.baked() { "baked" } else { "composed" };
        match *self {
            Self::NeedsFragmentStage => {
                write!(formatter, "needs the fragment stage: {outcome}")
            }
            Self::Cheaper {
                evaluations_per_point,
                cost,
            }
            | Self::Costlier {
                evaluations_per_point,
                cost,
            } => {
                write!(
                    formatter,
                    "read {evaluations_per_point}x per point, cost {cost:.0}: {outcome}"
                )
            }
            Self::WouldLose {
                evaluations_per_point,
                cost,
                loss,
            } => {
                let loss = match loss {
                    BakeLoss::Detail => "read finer than a bake's pixels",
                    BakeLoss::Range => "read outside the arguments a bake's row covers",
                };
                write!(
                    formatter,
                    "read {evaluations_per_point}x per point, cost {cost:.0}, {loss}: {outcome}"
                )
            }
            Self::Set(setting) => write!(formatter, "set to {setting}: {outcome}"),
        }
    }
}

/// Whether reading the function `question` describes through a bake is worth it: required where
/// it needs the fragment stage; else as the setting says, `Auto` baking where evaluating it once
/// per texel of its bake, plus reading the bake at every read, costs less than evaluating it at
/// every read - per point, `texels x cost + reads x baked read < reads x cost` - and never where
/// the bake would change the image beyond its resolution ([`BakeLoss`]): Auto only trades speed,
/// never the image. Deterministic, so the same graph renders the same.
pub(crate) fn worth_baking(question: &BakeQuestion) -> BakeDecision {
    if question.needs_fragment_stage {
        return BakeDecision::NeedsFragmentStage;
    }
    let BakeQuestion {
        evaluations_per_point,
        cost,
        baked_read_cost,
        texels_per_point,
        ..
    } = *question;
    match question.setting {
        BakeSetting::Always => return BakeDecision::Set(BakeOverride::Always),
        BakeSetting::Never => return BakeDecision::Set(BakeOverride::Never),
        BakeSetting::Auto => {}
    }
    // Per point of the reader: the bake evaluates the function once per texel.
    let cheaper = texels_per_point * cost + evaluations_per_point * baked_read_cost
        < evaluations_per_point * cost;
    match (cheaper, question.loss) {
        (true, None) => BakeDecision::Cheaper {
            evaluations_per_point,
            cost,
        },
        (true, Some(loss)) => BakeDecision::WouldLose {
            evaluations_per_point,
            cost,
            loss,
        },
        (false, _) => BakeDecision::Costlier {
            evaluations_per_point,
            cost,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn question(evaluations_per_point: f64, cost: f64) -> BakeQuestion {
        BakeQuestion {
            evaluations_per_point,
            cost,
            baked_read_cost: sampled_read_cost(ImageFilter::ByHand),
            texels_per_point: 1.,
            loss: None,
            needs_fragment_stage: false,
            setting: BakeSetting::Auto,
        }
    }

    #[test]
    fn a_cheap_function_read_at_nine_taps_is_composed() {
        assert!(!worth_baking(&question(9., 10.)).baked());
    }

    #[test]
    fn a_heavy_function_read_at_nine_taps_is_baked() {
        let decision = worth_baking(&question(9., 1000.));
        assert!(decision.baked());
        assert!(matches!(decision, BakeDecision::Cheaper { .. }));
    }

    /// Read twice per point, a heavy function is cheaper baked over its reader's grid, but not
    /// over a frame grown to twice the texels: each texel evaluates it once.
    #[test]
    fn a_bake_s_texels_beyond_its_reader_s_points_count() {
        assert!(worth_baking(&question(2., 1000.)).baked());
        let grown = BakeQuestion {
            texels_per_point: 2.,
            ..question(2., 1000.)
        };
        assert!(!worth_baking(&grown).baked());
    }

    #[test]
    fn a_heavy_function_read_once_is_composed() {
        assert!(!worth_baking(&question(1., 1000.)).baked());
    }

    #[test]
    fn a_heavy_function_read_finer_than_its_bake_is_composed() {
        let decision = worth_baking(&BakeQuestion {
            loss: Some(BakeLoss::Detail),
            ..question(9., 1000.)
        });
        assert!(!decision.baked());
        assert!(matches!(decision, BakeDecision::WouldLose { .. }));
    }

    /// A curve of a time in seconds, its row covering 0..1, would be clamped baked.
    #[test]
    fn a_heavy_function_of_a_number_read_outside_its_row_is_baked_only_when_set_to() {
        let question = BakeQuestion {
            loss: Some(BakeLoss::Range),
            ..question(9., 1000.)
        };
        assert!(!worth_baking(&question).baked());
        let always = BakeQuestion {
            setting: BakeSetting::Always,
            ..question
        };
        assert!(worth_baking(&always).baked());
    }

    #[test]
    fn a_function_needing_the_fragment_stage_is_baked_whatever_its_setting() {
        for setting in [BakeSetting::Auto, BakeSetting::Always, BakeSetting::Never] {
            let decision = worth_baking(&BakeQuestion {
                needs_fragment_stage: true,
                setting,
                ..question(1., 1.)
            });
            assert_eq!(decision, BakeDecision::NeedsFragmentStage);
            assert!(decision.baked());
        }
    }

    /// A scene's decisions are seen through the UiNode placing it; one recorded twice, once.
    #[test]
    fn decisions_inside_a_placed_scene_are_its_ui_node_s() {
        let (inner, placing) = (AuthoredId::new(0, 1), AuthoredId::new(0, 2));
        let mut inside = BakeDecisions::default();
        for _ in 0..2 {
            inside.record(RecordedBake {
                ui_node: Some(inner),
                function_label: "noise".to_owned(),
                evaluations_per_point: 9.,
                cost: 1000.,
                decision: worth_baking(&question(9., 1000.)),
            });
        }
        let mut placed = BakeDecisions::default();
        placed.extend_placed_by(&inside, Some(placing));
        assert_eq!(placed.of_ui_node(placing).count(), 1);
        assert_eq!(placed.of_ui_node(inner).count(), 0);
    }

    #[test]
    fn the_setting_overrides_the_estimate() {
        let always = worth_baking(&BakeQuestion {
            setting: BakeSetting::Always,
            ..question(1., 1.)
        });
        assert!(always.baked());
        let never = worth_baking(&BakeQuestion {
            setting: BakeSetting::Never,
            ..question(9., 1000.)
        });
        assert!(!never.baked());
    }
}
