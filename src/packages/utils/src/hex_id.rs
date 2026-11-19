/// A 64-bit id written as its 16 hex digits: a JSON number, or a Loro one,
/// can't hold every 64-bit value. Generates the newtype, its `from_raw`, its
/// `Display` and the `FromStr` inverting it, its serde as that string, and its
/// JSON schema. The calling crate depends on `serde` and `schemars`.
#[macro_export]
macro_rules! hex_id {
    ($(#[$doc:meta])* $name:ident, $what:literal) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name(u64);

        impl $name {
            /// From the bits its maker drew.
            pub const fn from_raw(raw: u64) -> Self {
                Self(raw)
            }

            /// Its bits: what another id derived from it is made from.
            pub const fn raw(self) -> u64 {
                self.0
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                write!(formatter, "{:016x}", self.0)
            }
        }

        /// The inverse of `Display`, which is how a document keys them.
        impl std::str::FromStr for $name {
            type Err = $crate::Error;

            fn from_str(text: &str) -> $crate::Result<Self> {
                $crate::ResultExt::with_internal_context(u64::from_str_radix(text, 16).map(Self), || {
                    format!(concat!("'{}' is not a ", $what, " id"), text)
                })
            }
        }

        impl serde::Serialize for $name {
            fn serialize<S: serde::Serializer>(
                &self,
                serializer: S,
            ) -> std::result::Result<S::Ok, S::Error> {
                serializer.collect_str(self)
            }
        }

        impl<'de> serde::Deserialize<'de> for $name {
            fn deserialize<D: serde::Deserializer<'de>>(
                deserializer: D,
            ) -> std::result::Result<Self, D::Error> {
                let text = <String as serde::Deserialize>::deserialize(deserializer)?;
                text.parse().map_err(serde::de::Error::custom)
            }
        }

        impl schemars::JsonSchema for $name {
            fn schema_name() -> std::borrow::Cow<'static, str> {
                stringify!($name).into()
            }

            fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
                <String as schemars::JsonSchema>::json_schema(generator)
            }
        }
    };
}
