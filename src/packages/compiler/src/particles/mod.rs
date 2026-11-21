//! Particle systems: rules written as WGSL functions over one particle, reflected and analysed
//! here, the system compiler to come. The compiler never sees a rule file: a format reads one into
//! a [`ParticleRuleSource`].

mod generated;
mod reflect;
mod roles;
#[cfg(test)]
mod tests;

pub use reflect::{
    CustomAttribute, Field, ReflectedRule, Stage, StageKind, StageStruct, reflect_rule,
};
pub use roles::{AttributeType, Dimension, force_type, role_default_wgsl, role_type};

use slots::{InputSlot, SlotId};

/// A particle rule as its format read it.
#[derive(Clone, Debug)]
pub struct ParticleRuleSource {
    /// Its stage functions and helpers. Whatever lines it starts on are the lines naga's errors
    /// name, so a format pads it to the lines of its file.
    pub wgsl: String,
    /// The inputs its author declares, in order.
    pub inputs: Vec<InputSlot>,
    pub attributes: Vec<AttributeDeclaration>,
}

/// A custom attribute as its rule declares it: its type is that of the fields naming it.
#[derive(Clone, Debug, PartialEq)]
pub struct AttributeDeclaration {
    pub id: SlotId,
    /// Also a column of the system's output Table, `<instance>.<id>`.
    pub public: bool,
}
