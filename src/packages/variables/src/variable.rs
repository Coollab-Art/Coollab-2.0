// See `Variable System Refactor.md`
use crate::var_bool::*;
use crate::var_color::*;
use crate::var_enum::*;
use crate::var_event::*;
use crate::var_float::*;
use crate::var_int::*;
use crate::var_vec2::*;
use crate::var_vec4::*;
use serde::{Deserialize, Serialize};
use std::hash::Hasher;

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct Variable {
    pub name: String,
    pub data: VariableData,
    pub metadata: VariableMetadata,
}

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
}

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
}

impl VariableData {
    pub fn hash_data(&self, hasher: &mut dyn Hasher) {
        match self {
            Self::Float(d) => hasher.write(bytemuck::bytes_of(&d.0)),
            Self::Int(d) => hasher.write(bytemuck::bytes_of(&d.0)),
            Self::Enum(d) => hasher.write(bytemuck::bytes_of(&d.as_int())),
            Self::Bool(d) => hasher.write_u8(d.0 as u8),
            Self::Event(d) => hasher.write_u8(d.triggered() as u8),
            Self::Vec2(d) => hasher.write(bytemuck::bytes_of(&d.0)),
            Self::Vec4(d) => hasher.write(bytemuck::bytes_of(&d.0)),
            Self::Color(d) => hasher.write(bytemuck::bytes_of(d)),
        }
    }
}
