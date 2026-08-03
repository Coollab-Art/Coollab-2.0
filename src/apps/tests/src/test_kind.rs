use crate::Result;
use crate::test_definition::TestDef;
use strum::{Display, EnumIter, EnumString, IntoEnumIterator};

#[derive(Clone, Copy, PartialEq, Eq, Debug, EnumIter, EnumString, Display)]
pub enum Kind {
    #[strum(serialize = "isf")]
    Isf,
    #[strum(serialize = "shadertoy")]
    Shadertoy,
    #[strum(serialize = "models")]
    Models,
    #[strum(serialize = "irgraph")]
    IrnGraph,
}

impl Kind {
    pub fn tests(self) -> Result<Vec<TestDef>> {
        match self {
            Kind::Isf => Ok(crate::isf_tests::tests()),
            Kind::Shadertoy => Ok(crate::shadertoy_tests::tests()),
            Kind::Models => Ok(crate::models_tests::tests()),
            Kind::IrnGraph => crate::irgraph_tests::tests(),
        }
    }

    /// Parse a `--kind` CLI argument
    pub fn from_arg(arg: &str) -> Result<Self> {
        arg.parse().map_err(|_| {
            format!(
                "unknown test kind '{arg}'. Use one of: {}",
                Self::accepted_args()
            )
            .into()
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
