//! What a GLSL importer (ISF, Shadertoy) declares in the uniform block it
//! emits, and the builtins they share: each names them its own way (`TIME`,
//! `iTime`), but declares them here, each read from the role parameter of
//! its unit playing its role.

use crate::RoleProducers;
use crate::convert_to_if_needed;
use crate::ir::{IrGraph, UboLayout, UniformProducers};
use crate::pin::{IntoOutputPin, OutputPin, TypedAtConstruction};
use crate::uniform_field::{authoring_data_type_of, glsl_type_of};
use slots::{ClockRole, Encoding, FloatWidth, InheritedRole, IntWidth, Role, TimeEncoding};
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
    /// them. A frame index wraps past an `i32`, by its role.
    fn encoding(self) -> Encoding {
        match self {
            BuiltinUniform::Time => Encoding::TimePoint(TimeEncoding::Seconds(FloatWidth::F32)),
            BuiltinUniform::TimeDelta => Encoding::Duration(TimeEncoding::Seconds(FloatWidth::F32)),
            BuiltinUniform::FrameRate => Encoding::Frequency(FloatWidth::F32),
            BuiltinUniform::FrameIndex => Encoding::Integer(IntWidth::I32),
            BuiltinUniform::Date => Encoding::Vector4(FloatWidth::F32),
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

/// The fields of a uniform block, as GLSL declarations, and what each holds.
#[derive(Default)]
pub struct GlslUniformBlock {
    /// One `{type} {name};` line per field.
    pub declarations: String,
    pub fields: Vec<GlslUniformField>,
}

/// A field of a uniform block: what it holds, as the code declaring it
/// encodes it, and the producer feeding it.
pub struct GlslUniformField {
    pub name: String,
    pub encoding: Encoding,
    pub role: Option<Role>,
    pub producer: OutputPin<TypedAtConstruction>,
}

impl GlslUniformBlock {
    pub fn new() -> Self {
        Self::default()
    }

    /// Declares the field `name` and records `producer` feeding it, through an
    /// explicit `DtnConvertTo` when its type is not the authoring type
    /// `encoding` is fed by (a date feeding a `vec4`).
    pub fn add_field(
        &mut self,
        graph: &mut IrGraph,
        encoding: Encoding,
        name: &str,
        producer: impl IntoOutputPin,
    ) -> Result<()> {
        self.add_field_playing(graph, encoding, None, name, producer)
    }

    /// [`Self::add_field`], for a value playing `role`.
    fn add_field_playing(
        &mut self,
        graph: &mut IrGraph,
        encoding: Encoding,
        role: Option<Role>,
        name: &str,
        producer: impl IntoOutputPin,
    ) -> Result<()> {
        self.declarations += &format!("{} {name};\n", glsl_type_of(encoding)?);
        let producer = convert_to_if_needed(graph, producer, authoring_data_type_of(encoding))?;
        self.fields.push(GlslUniformField {
            name: name.to_owned(),
            encoding,
            role,
            producer,
        });
        Ok(())
    }

    /// The producer of each field, its encoding declared in `layout`, the
    /// block as reflected from the shader (`UboLayout::declare_field`).
    pub fn into_producers_declared_in(self, layout: &mut UboLayout) -> Result<UniformProducers> {
        self.fields
            .into_iter()
            .map(|field| {
                layout.declare_field(&field.name, field.encoding, field.role)?;
                Ok((field.name, field.producer))
            })
            .collect()
    }

    /// A field for each of `builtins`, named as the format names it, that
    /// is among the `variables_read` by the shader
    /// (`glsl_utils::unshadowed_variables_read`): only those, since a field
    /// fed by the time re-renders the shader every frame. `roles` plays the
    /// roles they read (`builtin_roles_read`).
    pub fn add_builtins(
        &mut self,
        graph: &mut IrGraph,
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
            self.add_field_playing(graph, builtin.encoding(), Some(Role::Inherited(role)), name, producer)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::DtnParameterDyn;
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
                let parameter = DtnParameterDyn::new(index, DataType::Slot(role.slot_type()));
                let producer = graph.add_node(parameter);
                roles.with(role, producer)
            });
        let mut block = GlslUniformBlock::new();
        block
            .add_builtins(&mut graph, &variables_read, ISF_NAMES, &roles)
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
