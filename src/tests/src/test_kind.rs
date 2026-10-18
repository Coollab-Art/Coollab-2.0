use crate::Result;
use crate::test_definition::TestDef;
use strum::{Display, EnumIter, EnumString, IntoEnumIterator};
use utils::user_error;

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
}

impl Kind {
    pub fn tests(self) -> Result<Vec<TestDef>> {
        match self {
            Kind::Isf => crate::isf_tests::tests(),
            Kind::Shadertoy => crate::shadertoy_tests::tests(),
            Kind::Model => crate::model_tests::tests(),
            Kind::Graph => crate::graph_tests::tests(),
        }
    }

    /// Parse a `--kind` CLI argument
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
