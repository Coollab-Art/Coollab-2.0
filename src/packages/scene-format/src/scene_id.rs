use utils::{Error, Result, ResultExt};

/// Identifies a scene of a project, for as long as it exists. Drawn at random
/// when the scene is made, never derived from anything the user changes.
/// Written as its hex string: a JSON number, or a Loro one, can't hold every
/// 64-bit value. See `211-Scenes and Library Copies.md`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SceneId(u64);

impl SceneId {
    /// From the random bits its maker drew.
    pub const fn from_raw(raw: u64) -> Self {
        Self(raw)
    }
}

impl std::fmt::Display for SceneId {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{:016x}", self.0)
    }
}

/// The inverse of `Display`, which is how a document keys scenes.
impl std::str::FromStr for SceneId {
    type Err = Error;

    fn from_str(text: &str) -> Result<Self> {
        u64::from_str_radix(text, 16)
            .map(Self)
            .with_internal_context(|| format!("'{text}' is not a scene id"))
    }
}

impl serde::Serialize for SceneId {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> serde::Deserialize<'de> for SceneId {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        text.parse().map_err(serde::de::Error::custom)
    }
}

impl schemars::JsonSchema for SceneId {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "SceneId".into()
    }

    fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        String::json_schema(generator)
    }
}
