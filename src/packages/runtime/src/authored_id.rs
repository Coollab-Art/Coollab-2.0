use utils::{Error, OptionExt, Result};

/// Identifies what the user authored in a scene (a UiNode, a scene placement) for as long as
/// its document exists, across saves and across peers: `site` is drawn at random once per session, `counter` counts
/// up within it, so two sessions - or two people - can never make the same
/// id. Never recycled. Made by the app (the editor's `AuthoredIdMinter`, or
/// derived from another's, [`AuthoredId::derived`]), never by the runtime or the
/// compiler, which only carry it. See
/// `196-Node and Wire Identity.md` in `egui-noodle` for why identity is the
/// application's. Serialized as its text (`Display`): a document stores a
/// number as a float, which a 64-bit `site` does not survive.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
#[serde(try_from = "String", into = "String")]
pub struct AuthoredId {
    site: u64,
    counter: u64,
}

impl AuthoredId {
    /// The `counter`th id of the session `site`: for the app's minter, which
    /// draws `site` at random, and for tests.
    pub fn new(site: u64, counter: u64) -> Self {
        Self { site, counter }
    }

    /// The id of what this UiNode makes for `key`, derived from both rather than minted, so two
    /// peers making it each make the same one (a placement nested in one of its inputs, or held
    /// in a wire into it).
    /// It keeps its site; its counter is a stable hash of both, so a minted id is unlikely to
    /// collide with it.
    pub fn derived(self, key: &str) -> Self {
        Self {
            site: self.site,
            counter: utils::stable_hash_two_strings(&self.counter.to_string(), key),
        }
    }
}

/// An [`AuthoredId`] typed by what it identifies ([`authored_id_type!`](crate::authored_id_type!)): what mints one of any
/// kind.
pub trait TypedAuthoredId: Copy {
    /// Builds one from an [`AuthoredId`] the caller knows is of this kind: one the compiler
    /// carried back, or a fresh one of a minter.
    fn from_authored(id: AuthoredId) -> Self;
}

/// Declares `$name`, an [`AuthoredId`] typed by what it identifies (a canvas UiNode, a scene
/// placement), so two kinds cannot be mixed up: written, read and serialized as the
/// [`AuthoredId`] it wraps, so typing an id changes no text a document stores. No conversion
/// leads from one kind to another: an id is read as the [`AuthoredId`] the runtime and the
/// compiler carry (`as_authored`), and typed again only by what knows what it identifies
/// (`from_authored`).
#[macro_export]
macro_rules! authored_id_type {
    ($(#[$doc:meta])* $name:ident) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name($crate::AuthoredId);

        impl $name {
            /// As [`AuthoredId::new`]($crate::AuthoredId::new).
            pub fn new(site: u64, counter: u64) -> Self {
                Self($crate::AuthoredId::new(site, counter))
            }

            /// As [`AuthoredId::derived`]($crate::AuthoredId::derived).
            pub fn derived(self, key: &str) -> Self {
                Self(self.0.derived(key))
            }

            /// The id the runtime and the compiler carry: what a call site, an error or a value
            /// is keyed by.
            pub fn as_authored(self) -> $crate::AuthoredId {
                self.0
            }

            /// As [`TypedAuthoredId::from_authored`]($crate::TypedAuthoredId::from_authored),
            /// callable without importing the trait, which only generic code (a minter) needs.
            pub fn from_authored(id: $crate::AuthoredId) -> Self {
                Self(id)
            }
        }

        impl $crate::TypedAuthoredId for $name {
            fn from_authored(id: $crate::AuthoredId) -> Self {
                Self(id)
            }
        }

        impl ::std::fmt::Display for $name {
            fn fmt(&self, formatter: &mut ::std::fmt::Formatter<'_>) -> ::std::fmt::Result {
                self.0.fmt(formatter)
            }
        }

        impl ::std::str::FromStr for $name {
            type Err = $crate::utils::Error;

            fn from_str(text: &str) -> $crate::utils::Result<Self> {
                text.parse().map(Self)
            }
        }

        impl $crate::serde::Serialize for $name {
            fn serialize<S: $crate::serde::Serializer>(
                &self,
                serializer: S,
            ) -> ::std::result::Result<S::Ok, S::Error> {
                $crate::serde::Serialize::serialize(&self.0, serializer)
            }
        }

        impl<'de> $crate::serde::Deserialize<'de> for $name {
            fn deserialize<D: $crate::serde::Deserializer<'de>>(
                deserializer: D,
            ) -> ::std::result::Result<Self, D::Error> {
                <$crate::AuthoredId as $crate::serde::Deserialize<'de>>::deserialize(deserializer)
                    .map(Self)
            }
        }

        impl $crate::schemars::JsonSchema for $name {
            fn inline_schema() -> bool {
                <$crate::AuthoredId as $crate::schemars::JsonSchema>::inline_schema()
            }

            fn schema_name() -> ::std::borrow::Cow<'static, str> {
                <$crate::AuthoredId as $crate::schemars::JsonSchema>::schema_name()
            }

            fn schema_id() -> ::std::borrow::Cow<'static, str> {
                <$crate::AuthoredId as $crate::schemars::JsonSchema>::schema_id()
            }

            fn json_schema(
                generator: &mut $crate::schemars::SchemaGenerator,
            ) -> $crate::schemars::Schema {
                <$crate::AuthoredId as $crate::schemars::JsonSchema>::json_schema(generator)
            }
        }
    };
}

/// A UiNode placed through the UiNodes placing the scenes inlined into the one compiled, the
/// outermost first: what tells apart two placements of one scene across recompiles - a call's
/// site, a particle system's member (a rule, a population, a Table spawner or a renderer). A
/// UiNode of the scene compiled is a path of itself alone.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct UiNodePath {
    /// The UiNodes placing the scenes leading to `own`'s, the outermost first.
    enclosing: Vec<AuthoredId>,
    own: AuthoredId,
}

impl UiNodePath {
    /// The path of `own`, a UiNode of the scene compiled.
    pub fn of_ui_node(own: AuthoredId) -> Self {
        Self {
            enclosing: Vec::new(),
            own,
        }
    }

    /// The path of `own`, a UiNode of the scene the UiNodes `enclosing` place, the outermost
    /// first.
    pub fn inside(enclosing: &[AuthoredId], own: AuthoredId) -> Self {
        Self {
            enclosing: enclosing.to_vec(),
            own,
        }
    }

    /// The UiNode of the scene compiled: `own`, or the outermost placing it. What its errors and
    /// costs are located on.
    pub fn outermost(&self) -> AuthoredId {
        self.enclosing.first().copied().unwrap_or(self.own)
    }

    /// The innermost UiNode: the one placing what it identifies.
    pub fn own(&self) -> AuthoredId {
        self.own
    }

    /// The UiNodes placing the scenes leading to [`Self::own`]'s, the outermost first.
    pub fn enclosing(&self) -> &[AuthoredId] {
        &self.enclosing
    }

    /// Its UiNodes, the outermost first, [`Self::own`] last: what encloses a UiNode of the scene
    /// `own` places.
    pub fn ui_nodes(&self) -> Vec<AuthoredId> {
        let mut ui_nodes = self.enclosing.clone();
        ui_nodes.push(self.own);
        ui_nodes
    }

    /// A hash of its text, stable across runs and versions (`utils::stable_hash`): what a value
    /// telling it apart on the GPU derives from.
    pub fn stable_hash(&self) -> u64 {
        utils::stable_hash(&self.to_string())
    }
}

/// Its UiNodes' ids, the outermost first, separated by `/`: a UiNode of the scene compiled alone
/// is its own id. Stored hashed (`stable_hash`, and a call's state's placement), so changing it
/// loses what a saved project or a running simulation keeps under it.
impl std::fmt::Display for UiNodePath {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for node in &self.enclosing {
            write!(formatter, "{node}/")?;
        }
        write!(formatter, "{}", self.own)
    }
}

/// `error`, attached to `node`, the UiNode it concerns, if there is one: what
/// a UI points at.
pub fn attached_to_ui_node(error: Error, node: Option<AuthoredId>) -> Error {
    match node {
        Some(node) => error.attach(node),
        None => error,
    }
}

/// How a document keys its UiNodes: `site` in hex, then `counter`.
impl std::fmt::Display for AuthoredId {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{:x}:{}", self.site, self.counter)
    }
}

/// The inverse of `Display`.
impl std::str::FromStr for AuthoredId {
    type Err = Error;

    fn from_str(text: &str) -> Result<Self> {
        let parsed = text.split_once(':').and_then(|(site, counter)| {
            Some(Self {
                site: u64::from_str_radix(site, 16).ok()?,
                counter: counter.parse().ok()?,
            })
        });
        parsed.with_internal_context(|| format!("'{text}' is not a UiNode id"))
    }
}

impl TryFrom<String> for AuthoredId {
    type Error = Error;

    fn try_from(text: String) -> Result<Self> {
        text.parse()
    }
}

impl From<AuthoredId> for String {
    fn from(id: AuthoredId) -> String {
        id.to_string()
    }
}

impl schemars::JsonSchema for AuthoredId {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "AuthoredId".into()
    }

    fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        <String as schemars::JsonSchema>::json_schema(generator)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The text form a saved document keys its UiNodes by: it must keep
    /// reading, and write back the same.
    #[test]
    fn a_saved_id_reads_back_as_it_was_written() {
        let id: AuthoredId = "1f:3".parse().unwrap();
        assert_eq!(id, AuthoredId::new(0x1f, 3));
        assert_eq!(id.to_string(), "1f:3");
    }

    /// Serialized as the text a document keys it by: a number would be stored as a float,
    /// which a 64-bit `site` does not survive.
    #[test]
    fn an_id_serializes_as_its_text_and_back() {
        let id = AuthoredId::new(u64::MAX, 3);
        let json = serde_json::to_string(&id).unwrap();
        assert_eq!(json, format!("\"{id}\""));
        assert_eq!(serde_json::from_str::<AuthoredId>(&json).unwrap(), id);
    }

    #[test]
    fn text_that_is_no_id_is_an_error() {
        for text in ["", "1f", "zz:3", "1f:-3", "1f:3:4"] {
            assert!(text.parse::<AuthoredId>().is_err(), "{text}");
        }
    }
}
