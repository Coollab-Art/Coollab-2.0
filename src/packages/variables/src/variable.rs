// See `53-Variable System Refactor.md` and `58-MIDI Controller.md`
use crate::var_bool::*;
use crate::var_color::*;
use crate::var_date::*;
use crate::var_enum::*;
use crate::var_event::*;
use crate::var_float::*;
use crate::var_frame_index::*;
use crate::var_int::*;
use crate::var_path::*;
use crate::var_string::*;
use crate::var_time::*;
use crate::var_vec2::*;
use crate::var_vec4::*;
use serde::{Deserialize, Serialize};
use std::hash::Hasher;

/// Pairs data and metadata by construction -- impossible to mismatch types.
#[derive(Serialize, Deserialize, Debug, Clone)]
pub enum Variable {
    Float(FloatData, FloatMetadata),
    Int(IntData, IntMetadata),
    Enum(EnumData, EnumMetadata),
    Bool(BoolData, BoolMetadata),
    Event(EventData, EventMetadata),
    Vec2(Vec2Data, Vec2Metadata),
    Vec4(Vec4Data, Vec4Metadata),
    Color(ColorData, ColorMetadata),
    Date(DateData, DateMetadata),
    Time(TimeData, TimeMetadata),
    FrameIndex(FrameIndexData, FrameIndexMetadata),
    String(StringData, StringMetadata),
    Path(PathData, PathMetadata),
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct NamedVariable {
    pub name: String,
    pub variable: Variable,
}

/// Just the data part, without metadata. Used where metadata isn't needed
/// (e.g. MidiAction::SetValue, InternalVariables, test overrides).
#[derive(Serialize, Deserialize, Debug, Clone)]
pub enum VariableData {
    Float(FloatData),
    Int(IntData),
    Enum(EnumData),
    Bool(BoolData),
    Event(EventData),
    Vec2(Vec2Data),
    Vec4(Vec4Data),
    Color(ColorData),
    Date(DateData),
    Time(TimeData),
    FrameIndex(FrameIndexData),
    String(StringData),
    Path(PathData),
}

/// Just the metadata part, without data.
#[derive(Serialize, Deserialize, Debug, Clone)]
pub enum VariableMetadata {
    Float(FloatMetadata),
    Int(IntMetadata),
    Enum(EnumMetadata),
    Bool(BoolMetadata),
    Event(EventMetadata),
    Vec2(Vec2Metadata),
    Vec4(Vec4Metadata),
    Color(ColorMetadata),
    Date(DateMetadata),
    Time(TimeMetadata),
    FrameIndex(FrameIndexMetadata),
    String(StringMetadata),
    Path(PathMetadata),
}

/// Borrowed view of just the data part of a Variable.
pub enum VariableDataRef<'a> {
    Float(&'a FloatData),
    Int(&'a IntData),
    Enum(&'a EnumData),
    Bool(&'a BoolData),
    Event(&'a EventData),
    Vec2(&'a Vec2Data),
    Vec4(&'a Vec4Data),
    Color(&'a ColorData),
    Date(&'a DateData),
    Time(&'a TimeData),
    FrameIndex(&'a FrameIndexData),
    String(&'a StringData),
    Path(&'a PathData),
}

impl VariableDataRef<'_> {
    /// Does NOT work for Enum (asserts) — use `Variable::hash_data` instead, which has the metadata
    /// needed to hash the underlying int value.
    pub fn hash_data(&self, hasher: &mut dyn Hasher) {
        // TODO(Variables) remove this method and only keep Variable::hash_data(), to avoid accidentally calling this on Enum without metadata. Blocked by internal variables using VariableData directly.
        match self {
            Self::Float(data) => hasher.write(bytemuck::bytes_of(&data.0)),
            Self::Int(data) => hasher.write(bytemuck::bytes_of(&data.0)),
            Self::Enum(_) => {
                debug_assert!(
                    false,
                    "Use Variable::hash_data() instead, which has access to metadata"
                );
            }
            Self::Bool(data) => hasher.write_u8(data.0 as u8),
            Self::Event(data) => hasher.write_u8(data.triggered() as u8),
            Self::Vec2(data) => hasher.write(bytemuck::bytes_of(&data.0)),
            Self::Vec4(data) => hasher.write(bytemuck::bytes_of(&data.0)),
            Self::Color(data) => hasher.write(bytemuck::bytes_of(*data)),
            Self::Date(data) => hasher.write(bytemuck::bytes_of(&data.0)),
            Self::Time(data) => hasher.write(bytemuck::bytes_of(&data.time_in_nanoseconds_i64())),
            Self::FrameIndex(data) => hasher.write(bytemuck::bytes_of(&data.frame_index())),
            Self::String(data) => hasher.write(data.0.as_bytes()),
            Self::Path(data) => hasher.write(data.raw().to_string_lossy().as_bytes()),
        }
    }
}

impl<'a> From<&'a VariableData> for VariableDataRef<'a> {
    fn from(data: &'a VariableData) -> Self {
        match data {
            VariableData::Float(data) => VariableDataRef::Float(data),
            VariableData::Int(data) => VariableDataRef::Int(data),
            VariableData::Enum(data) => VariableDataRef::Enum(data),
            VariableData::Bool(data) => VariableDataRef::Bool(data),
            VariableData::Event(data) => VariableDataRef::Event(data),
            VariableData::Vec2(data) => VariableDataRef::Vec2(data),
            VariableData::Vec4(data) => VariableDataRef::Vec4(data),
            VariableData::Color(data) => VariableDataRef::Color(data),
            VariableData::Date(data) => VariableDataRef::Date(data),
            VariableData::Time(data) => VariableDataRef::Time(data),
            VariableData::FrameIndex(data) => VariableDataRef::FrameIndex(data),
            VariableData::String(data) => VariableDataRef::String(data),
            VariableData::Path(data) => VariableDataRef::Path(data),
        }
    }
}

/// Mutable borrowed view of just the data part of a Variable.
pub enum VariableDataMutRef<'a> {
    Float(&'a mut FloatData),
    Int(&'a mut IntData),
    Enum(&'a mut EnumData),
    Bool(&'a mut BoolData),
    Event(&'a mut EventData),
    Vec2(&'a mut Vec2Data),
    Vec4(&'a mut Vec4Data),
    Color(&'a mut ColorData),
    Date(&'a mut DateData),
    Time(&'a mut TimeData),
    FrameIndex(&'a mut FrameIndexData),
    String(&'a mut StringData),
    Path(&'a mut PathData),
}

impl<'a> From<VariableDataMutRef<'a>> for VariableDataRef<'a> {
    fn from(data: VariableDataMutRef<'a>) -> Self {
        match data {
            VariableDataMutRef::Float(data) => VariableDataRef::Float(data),
            VariableDataMutRef::Int(data) => VariableDataRef::Int(data),
            VariableDataMutRef::Enum(data) => VariableDataRef::Enum(data),
            VariableDataMutRef::Bool(data) => VariableDataRef::Bool(data),
            VariableDataMutRef::Event(data) => VariableDataRef::Event(data),
            VariableDataMutRef::Vec2(data) => VariableDataRef::Vec2(data),
            VariableDataMutRef::Vec4(data) => VariableDataRef::Vec4(data),
            VariableDataMutRef::Color(data) => VariableDataRef::Color(data),
            VariableDataMutRef::Date(data) => VariableDataRef::Date(data),
            VariableDataMutRef::Time(data) => VariableDataRef::Time(data),
            VariableDataMutRef::FrameIndex(data) => VariableDataRef::FrameIndex(data),
            VariableDataMutRef::String(data) => VariableDataRef::String(data),
            VariableDataMutRef::Path(data) => VariableDataRef::Path(data),
        }
    }
}

impl<'a> From<&'a mut VariableData> for VariableDataMutRef<'a> {
    fn from(data: &'a mut VariableData) -> Self {
        match data {
            VariableData::Float(data) => VariableDataMutRef::Float(data),
            VariableData::Int(data) => VariableDataMutRef::Int(data),
            VariableData::Enum(data) => VariableDataMutRef::Enum(data),
            VariableData::Bool(data) => VariableDataMutRef::Bool(data),
            VariableData::Event(data) => VariableDataMutRef::Event(data),
            VariableData::Vec2(data) => VariableDataMutRef::Vec2(data),
            VariableData::Vec4(data) => VariableDataMutRef::Vec4(data),
            VariableData::Color(data) => VariableDataMutRef::Color(data),
            VariableData::Date(data) => VariableDataMutRef::Date(data),
            VariableData::Time(data) => VariableDataMutRef::Time(data),
            VariableData::FrameIndex(data) => VariableDataMutRef::FrameIndex(data),
            VariableData::String(data) => VariableDataMutRef::String(data),
            VariableData::Path(data) => VariableDataMutRef::Path(data),
        }
    }
}

impl Variable {
    pub fn data(&self) -> VariableDataRef<'_> {
        match self {
            Self::Float(data, _) => VariableDataRef::Float(data),
            Self::Int(data, _) => VariableDataRef::Int(data),
            Self::Enum(data, _) => VariableDataRef::Enum(data),
            Self::Bool(data, _) => VariableDataRef::Bool(data),
            Self::Event(data, _) => VariableDataRef::Event(data),
            Self::Vec2(data, _) => VariableDataRef::Vec2(data),
            Self::Vec4(data, _) => VariableDataRef::Vec4(data),
            Self::Color(data, _) => VariableDataRef::Color(data),
            Self::Date(data, _) => VariableDataRef::Date(data),
            Self::Time(data, _) => VariableDataRef::Time(data),
            Self::FrameIndex(data, _) => VariableDataRef::FrameIndex(data),
            Self::String(data, _) => VariableDataRef::String(data),
            Self::Path(data, _) => VariableDataRef::Path(data),
        }
    }

    /// Keeps the existing metadata intact.
    pub fn set_data(&mut self, new_data: &VariableData) {
        match (self, new_data) {
            (Self::Float(data, _), VariableData::Float(new)) => *data = new.clone(),
            (Self::Int(data, _), VariableData::Int(new)) => *data = new.clone(),
            (Self::Enum(data, _), VariableData::Enum(new)) => *data = new.clone(),
            (Self::Bool(data, _), VariableData::Bool(new)) => *data = new.clone(),
            (Self::Event(data, _), VariableData::Event(new)) => *data = new.clone(),
            (Self::Vec2(data, _), VariableData::Vec2(new)) => *data = new.clone(),
            (Self::Vec4(data, _), VariableData::Vec4(new)) => *data = new.clone(),
            (Self::Color(data, _), VariableData::Color(new)) => *data = *new,
            (Self::Date(data, _), VariableData::Date(new)) => *data = new.clone(),
            (Self::Time(data, _), VariableData::Time(new)) => *data = new.clone(),
            (Self::FrameIndex(data, _), VariableData::FrameIndex(new)) => *data = new.clone(),
            (Self::String(data, _), VariableData::String(new)) => *data = new.clone(),
            (Self::Path(data, _), VariableData::Path(new)) => *data = new.clone(),
            _ => {
                debug_assert!(
                    false,
                    "Mismatched Variable and VariableData variants in set_data()"
                );
            }
        }
    }

    pub fn data_mut(&mut self) -> VariableDataMutRef<'_> {
        match self {
            Self::Float(data, _) => VariableDataMutRef::Float(data),
            Self::Int(data, _) => VariableDataMutRef::Int(data),
            Self::Enum(data, _) => VariableDataMutRef::Enum(data),
            Self::Bool(data, _) => VariableDataMutRef::Bool(data),
            Self::Event(data, _) => VariableDataMutRef::Event(data),
            Self::Vec2(data, _) => VariableDataMutRef::Vec2(data),
            Self::Vec4(data, _) => VariableDataMutRef::Vec4(data),
            Self::Color(data, _) => VariableDataMutRef::Color(data),
            Self::Date(data, _) => VariableDataMutRef::Date(data),
            Self::Time(data, _) => VariableDataMutRef::Time(data),
            Self::FrameIndex(data, _) => VariableDataMutRef::FrameIndex(data),
            Self::String(data, _) => VariableDataMutRef::String(data),
            Self::Path(data, _) => VariableDataMutRef::Path(data),
        }
    }

    /// Feed the variable's value (not metadata) into `hasher` for cache
    /// invalidation in `RuntimeNode::version()`. Must be used in preference to
    /// `VariableData::hash_data` whenever metadata is available, because Enum
    /// hashing needs the metadata to resolve the index to its underlying int.
    pub fn hash_data(&self, hasher: &mut dyn Hasher) {
        match self {
            Self::Enum(data, meta) => hasher.write(bytemuck::bytes_of(&data.as_int(meta))),
            other => other.data().hash_data(hasher),
        }
    }
}

impl VariableData {
    /// Does NOT work for Enum (asserts) — use `Variable::hash_data` instead, which has the metadata
    /// needed to hash the underlying int value.
    pub fn hash_data(&self, hasher: &mut dyn Hasher) {
        VariableDataRef::from(self).hash_data(hasher);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::hash::DefaultHasher;

    /// The Enum variant of `hash_data` is the only one that's NOT just
    /// "hash the raw bytes" — it must hash the *underlying int* (via metadata),
    /// not the selection index. Otherwise editing an enum's value list
    /// wouldn't invalidate cached node outputs. The other variants are
    /// covered by the rule that `match` is exhaustive and each arm forwards
    /// to `bytes_of(...)`.
    #[test]
    fn enum_hash_uses_underlying_int_not_index() {
        fn hash(variable: &Variable) -> u64 {
            let mut hasher = DefaultHasher::new();
            variable.hash_data(&mut hasher);
            hasher.finish()
        }
        let meta_a = EnumMetadata {
            default: 0,
            identity: None,
            values: vec![EnumValue {
                as_int: 10,
                as_string: "ten".to_owned(),
            }],
        };
        let meta_b = EnumMetadata {
            default: 0,
            identity: None,
            values: vec![EnumValue {
                as_int: 999,
                as_string: "ten".to_owned(),
            }],
        };
        let a = Variable::Enum(EnumData::new(0), meta_a);
        let b = Variable::Enum(EnumData::new(0), meta_b);
        assert_ne!(hash(&a), hash(&b));
    }

    /// String variables must participate in cache invalidation: a different
    /// value must hash differently (otherwise a node reading a String variable
    /// would serve stale output when the string changes).
    #[test]
    fn string_hash_changes_with_value() {
        fn hash(variable: &Variable) -> u64 {
            let mut hasher = DefaultHasher::new();
            variable.hash_data(&mut hasher);
            hasher.finish()
        }
        let a = Variable::String(StringData("a/b.png".to_owned()), StringMetadata::default());
        let b = Variable::String(StringData("a/c.png".to_owned()), StringMetadata::default());
        assert_ne!(hash(&a), hash(&b));
    }
}
