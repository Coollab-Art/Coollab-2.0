use crate::Stored;
use serde::{Deserialize, Serialize};

/// How an image is stored - its encoding and its format -, as a value: what a driver asks of a
/// root's output at each render (`InheritedRole::OutputEncoding`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ImageEncodingValue(#[schemars(with = "serde_json::Value")] pub Stored);
