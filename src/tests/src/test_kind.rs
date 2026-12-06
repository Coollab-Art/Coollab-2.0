use crate::Result;
use crate::test_definition::TestDef;
use strum::{Display, EnumIter, EnumString, IntoEnumIterator};
use utils::user_error;

/// A kind of test. Its `serialize` string is a directory level twice over -
/// `src/<kind>_tests/` and `refs/<kind>/` - so renaming one orphans every
/// reference stored under the old name.
#[derive(Clone, Copy, PartialEq, Eq, Debug, EnumIter, EnumString, Display)]
pub enum Kind {
    #[strum(serialize = "isf")]
    Isf,
    #[strum(serialize = "shadertoy")]
    Shadertoy,
    #[strum(serialize = "model")]
    Model,
    #[strum(serialize = "graph")]
    Graph,
    #[strum(serialize = "coollab")]
    Coollab,
}

impl Kind {
    pub fn tests(self) -> Result<Vec<TestDef>> {
        match self {
            Kind::Isf => crate::isf_tests::tests(),
            Kind::Shadertoy => crate::shadertoy_tests::tests(),
            Kind::Model => crate::model_tests::tests(),
            Kind::Graph => crate::graph_tests::tests(),
            Kind::Coollab => crate::coollab_tests::tests(),
        }
    }

    /// Parse a `--kind` CLI argument
    #[expect(
        clippy::map_err_ignore,
        reason = "the parse error says only that no kind matched, which ours says with the kinds"
    )]
    pub fn from_arg(arg: &str) -> Result<Self> {
        arg.parse().map_err(|_| {
            user_error!(
                "unknown test kind '{arg}'. Use one of: {}",
                Self::accepted_args()
            )
        })
    }

    /// The `--kind` values, comma-joined and quoted ('isf', 'shadertoy', ...`)
    pub fn accepted_args() -> String {
        Kind::iter()
            .map(|kind| format!("'{kind}'"))
            .collect::<Vec<_>>()
            .join(", ")
    }
}
