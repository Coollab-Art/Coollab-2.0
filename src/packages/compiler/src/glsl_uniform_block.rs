//! What a GLSL importer (ISF, Shadertoy) declares in the uniform block it
//! emits, and the builtins they share: each names them its own way (`TIME`,
//! `iTime`), but declares them here, each read from the role parameter of
//! its unit playing its role.

use crate::RoleProducers;
use crate::ir::{UboLayout, UniformProducers};
use crate::pin::{IntoOutputPin, OutputPin, TypedAtConstruction};
use crate::uniform_field::glsl_type_of;
use slots::{
    ClockRole, Encoding, InheritedRole, Role, SlotType, Stored, TimeEncodingUnit, ValueType,
};
use std::collections::HashSet;
use utils::{OptionExt, Result};

/// A builtin a shader reads, whatever its format calls it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuiltinUniform {
    Time,
    TimeDelta,
    FrameRate,
    FrameIndex,
    Date,
}

impl BuiltinUniform {
    /// The inherited role its value plays, which the unit reading it declares
    /// a parameter of.
    pub fn role(self) -> InheritedRole {
        match self {
            BuiltinUniform::Time => InheritedRole::Clock(ClockRole::CurrentTime),
            BuiltinUniform::TimeDelta => InheritedRole::Clock(ClockRole::FrameDelta),
            BuiltinUniform::FrameRate => InheritedRole::Clock(ClockRole::FrameRate),
            BuiltinUniform::FrameIndex => InheritedRole::Clock(ClockRole::FrameIndex),
            BuiltinUniform::Date => InheritedRole::CurrentDate,
        }
    }

    /// The field it is declared as, times in seconds as GLSL formats read
    /// them.
    fn encoding(self) -> Encoding {
        match self {
            BuiltinUniform::Time => Encoding::TimePoint {
                unit: TimeEncodingUnit::Seconds,
            },
            BuiltinUniform::TimeDelta => Encoding::Duration {
                unit: TimeEncodingUnit::Seconds,
            },
            BuiltinUniform::FrameRate => Encoding::Frequency,
            BuiltinUniform::FrameIndex => Encoding::Integer,
            BuiltinUniform::Date => Encoding::Vector4,
        }
    }
}

/// The inherited roles the `builtins` among `variables_read` play, each once:
/// the role parameters a unit reading them declares, which `add_builtins`
/// then reads.
pub fn builtin_roles_read(
    variables_read: &HashSet<String>,
    builtins: &[(BuiltinUniform, &str)],
) -> Vec<InheritedRole> {
    let mut roles = Vec::new();
    for &(builtin, name) in builtins {
        let role = builtin.role();
        if variables_read.contains(name) && !roles.contains(&role) {
            roles.push(role);
        }
    }
    roles
}

/// The GLSL type a uniform field storing `encoding` is declared as.
pub fn glsl_type_of_encoding(encoding: Encoding) -> Result<&'static str> {
    glsl_type_of(&Stored::of_shader_encoding(encoding)?)
}

/// The fields of a uniform block, as GLSL declarations, and what each holds.
#[derive(Default, Clone)]
pub struct GlslUniformBlock {
    /// One `{type} {name};` line per field.
    pub declarations: String,
    pub fields: Vec<GlslUniformField>,
}

/// A field of a uniform block: the value it takes, what it stores, as the
/// code declaring it encodes it, and the producer feeding it.
#[derive(Clone)]
pub struct GlslUniformField {
    pub name: String,
    /// What `producer` makes, which the compiler converts to `encoding`'s
    /// ValueType when they differ (`UboField::taken_value_type`).
    pub taken_value_type: ValueType,
    pub encoding: Encoding,
    pub role: Option<Role>,
    pub producer: OutputPin<TypedAtConstruction>,
}

impl GlslUniformBlock {
    pub fn new() -> Self {
        Self::default()
    }

    /// Declares the field `name`, storing `encoding`, and records `producer`
    /// feeding it a value of its own ValueType: the compiler converts it to what
    /// the field stores when that is another ValueType (a date into a `vec4`, an
    /// enum into an `int`).
    pub fn add_field(
        &mut self,
        encoding: Encoding,
        name: &str,
        producer: impl IntoOutputPin,
        role: Option<Role>,
    ) -> Result<()> {
        let producer = producer.into_output_pin();
        let data_type = producer.pin_type();
        let taken_value_type = *data_type
            .as_data_slot()
            .and_then(SlotType::single_value_type)
            .with_internal_context(|| {
                format!(
                    "the uniform field '{name}' is fed a {data_type:?}, which is no single value"
                )
            })?;
        self.declarations += &format!("{} {name};\n", glsl_type_of_encoding(encoding)?);
        self.fields.push(GlslUniformField {
            name: name.to_owned(),
            taken_value_type,
            encoding,
            role,
            producer,
        });
        Ok(())
    }

    /// The producer of each field, what it takes and stores declared in
    /// `layout`, the block as reflected from the shader
    /// (`UboLayout::declare_field`).
    pub fn into_producers_declared_in(self, layout: &mut UboLayout) -> Result<UniformProducers> {
        self.fields
            .into_iter()
            .map(|field| {
                layout.declare_field(
                    &field.name,
                    field.taken_value_type,
                    field.encoding,
                    field.role,
                )?;
                Ok((field.name, field.producer))
            })
            .collect()
    }

    /// A field for each of `builtins`, named as the format names it, that
    /// is among the `variables_read` by the shader
    /// (`shader_utils::unshadowed_variables_read`): only those, since a field
    /// fed by the time re-renders the shader every frame. `roles` plays the
    /// roles they read (`builtin_roles_read`).
    pub fn add_builtins(
        &mut self,
        variables_read: &HashSet<String>,
        builtins: &[(BuiltinUniform, &str)],
        roles: &RoleProducers,
    ) -> Result<()> {
        for &(builtin, name) in builtins {
            if !variables_read.contains(name) {
                continue;
            }
            let role = builtin.role();
            let producer = roles.producer_of(&role).with_internal_context(|| {
                format!("the code reads {name}, but its unit declares no {role} parameter")
            })?;
            // Its role decides how an integer narrows into it: a frame
            // index wraps.
            self.add_field(
                builtin.encoding(),
                name,
                producer,
                Some(Role::Inherited(role)),
            )?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{HirParameterDyn, IrGraph};
    use runtime::operations::prelude::DataType;

    const ISF_NAMES: &[(BuiltinUniform, &str)] = &[
        (BuiltinUniform::Time, "TIME"),
        (BuiltinUniform::TimeDelta, "TIMEDELTA"),
        (BuiltinUniform::FrameIndex, "FRAMEINDEX"),
    ];

    fn fields_read_by(variables_read: &[&str]) -> Vec<String> {
        let variables_read = variables_read.iter().map(|&name| name.to_owned()).collect();
        let mut graph = IrGraph::new();
        let roles = builtin_roles_read(&variables_read, ISF_NAMES)
            .into_iter()
            .enumerate()
            .fold(RoleProducers::new(), |roles, (index, role)| {
                let parameter = HirParameterDyn::new(index, DataType::Slot(role.slot_type()));
                let producer = graph.add_node(parameter);
                roles.with(role, producer)
            });
        let mut block = GlslUniformBlock::new();
        block
            .add_builtins(&variables_read, ISF_NAMES, &roles)
            .unwrap();
        block.fields.into_iter().map(|field| field.name).collect()
    }

    /// A field fed by the time re-renders the shader every frame.
    #[test]
    fn only_the_builtins_the_shader_reads_get_a_field() {
        assert_eq!(fields_read_by(&["TIMEDELTA", "uv"]), ["TIMEDELTA"]);
        assert_eq!(
            fields_read_by(&["TIME", "TIMEDELTA"]),
            ["TIME", "TIMEDELTA"]
        );
        assert!(fields_read_by(&[]).is_empty());
    }
}
