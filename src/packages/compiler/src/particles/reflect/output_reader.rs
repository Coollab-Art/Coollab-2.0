use super::reflected::{Field, Stage, StageMember, StageOutput, StageParameter};
use crate::particles::{
    DeclaredAttribute, Dimension, RuleOutput, attribute_encoding_of, attribute_wgsl_type,
    force_encoding, role_code_encoding,
};
use crate::shader_interface::shader_layout_of;
use crate::wgsl_composer::{PartNames, line_of};
use naga::common::wgsl::TypeContext;
use naga::{AddressSpace, Function, Handle, Module, Scalar, Statement, Type, TypeInner};
use slots::{
    ClockRole, DeclaredEncoding, Encoding, Returns, RoleMember, SimulationRole, SimulationValue,
    ValueRole,
};
use std::collections::HashSet;
use utils::{OptionExt, Result, ResultExt, internal_error, user_error};

/// Reads the functions of a rule's outputs in the module composing it.
pub(super) struct OutputReader<'a> {
    pub(super) module: &'a Module,
    pub(super) part: &'a PartNames,
    /// The part's WGSL, its code's lines first.
    pub(super) text: &'a str,
    pub(super) dimension: Dimension,
    pub(super) attributes: &'a [DeclaredAttribute],
}

impl<'a> OutputReader<'a> {
    /// The function computing `output`, and its line.
    pub(super) fn function(
        &self,
        output: &RuleOutput,
    ) -> Result<(Handle<Function>, &'a Function, usize)> {
        let id = &output.id;
        let handle = self
            .part
            .find_function(id.as_str())
            .ok_or_else(|| {
                user_error!("the code declares no `fn {id}`, the output `{id}`'s").fix(format!(
                    "declare the function computing it as `fn {id}`, or give the output the `id` of its function"
                ))
            })?
            .handle();
        let line = line_of(self.module.functions.get_span(handle), self.text).unwrap_or(0);
        Ok((handle, &self.module.functions[handle], line))
    }

    /// The stage `output` is, its function `function` at `line` verified against what it declares,
    /// `sum_type` the struct its rule's `interact` returns.
    pub(super) fn stage(
        &self,
        output: &RuleOutput,
        function: &Function,
        line: usize,
        sum_type: Option<Handle<Type>>,
    ) -> Result<Stage> {
        let id = &output.id;
        let parameters = self.parameters(output, function, line, sum_type)?;
        let result = function.result.as_ref().map(|result| result.ty);
        let returns_scalar = |scalar: Scalar, what: &str| -> Result<()> {
            match result {
                Some(ty) if self.module.types[ty].inner == TypeInner::Scalar(scalar) => Ok(()),
                _ => Err(user_error!("line {line}: `fn {id}` does not return {what}")
                    .fix(format!("return {what}"))),
            }
        };
        let output_written = match output.role {
            SimulationRole::EmitCount => {
                returns_scalar(Scalar::U32, "a `u32`, the count")?;
                None
            }
            SimulationRole::Ended | SimulationRole::Kill => {
                returns_scalar(Scalar::BOOL, "a `bool`, the verdict")?;
                None
            }
            // Its struct is read as the neighbours' sum.
            SimulationRole::Interact => None,
            SimulationRole::Spawn
            | SimulationRole::Init
            | SimulationRole::Force
            | SimulationRole::Constraint
            | SimulationRole::Evolve => {
                let result = result.ok_or_else(|| {
                    user_error!("line {line}: `fn {id}` returns nothing")
                        .fix("return what its output declares")
                })?;
                Some(self.output(output, result, line)?)
            }
        };
        let constant_writes = (output_written.as_ref())
            .map(|written| constant_writes(self.module, function, written))
            .unwrap_or_default();
        Ok(Stage {
            kind: output.role,
            function_name: id.to_string(),
            parameters,
            output: output_written,
            reads: HashSet::new(),
            constant_writes,
        })
    }

    /// What `output`'s function `function` at `line` takes, verified against what it declares,
    /// `sum_type` the struct its rule's `interact` returns.
    fn parameters(
        &self,
        output: &RuleOutput,
        function: &Function,
        line: usize,
        sum_type: Option<Handle<Type>>,
    ) -> Result<Vec<StageParameter>> {
        let id = &output.id;
        let declared = &output.function.parameters;
        let found: Vec<&str> = (function.arguments.iter())
            .map(|argument| {
                (argument.name.as_deref())
                    .and_then(|name| self.part.written_name_of(name))
                    .unwrap_or_default()
            })
            .collect();
        let named: Vec<&str> = declared
            .iter()
            .map(|parameter| parameter.id.as_str())
            .collect();
        if found != named {
            let undeclared = found.iter().find(|name| !named.contains(name));
            let error = user_error!(
                "line {line}: `fn {id}` takes ({}), but its output declares the parameters ({})",
                found.join(", "),
                named.join(", ")
            );
            return Err(match undeclared {
                Some(&"rng") => {
                    error.fix("declare its random state among its parameters, playing `rng`")
                }
                Some(name) => error.fix(format!(
                    "declare `{name}` in its `parameters`, by its role, or remove it from the function"
                )),
                None => error.fix("take the declared parameters, in the declared order"),
            });
        }
        let mut parameters = Vec::new();
        for (parameter, argument) in declared.iter().zip(&function.arguments) {
            let name = parameter.id.as_str();
            let in_parameter = || format!("line {line}: in the parameter `{name}`");
            let read = match (&parameter.role, parameter.of) {
                (ValueRole::Simulation(SimulationValue::Rng), _) => {
                    let is_state = matches!(
                        self.module.types[argument.ty].inner,
                        TypeInner::Pointer { base, space: AddressSpace::Function }
                            if self.module.types[base].inner == TypeInner::Scalar(Scalar::U32)
                    );
                    if !is_state {
                        return Err(user_error!(
                            "it is a `{}`",
                            self.module.types.type_to_string(argument.ty)
                        )
                        .fix("make it a `ptr<function, u32>`, which the random functions take"))
                        .with_context(in_parameter);
                    }
                    StageParameter::Rng
                }
                (ValueRole::Clock(ClockRole::FrameDelta), _) => {
                    self.verify_scalar(argument.ty, Scalar::F32, "an `f32`, in seconds")
                        .with_context(in_parameter)?;
                    StageParameter::StepDuration
                }
                (ValueRole::Simulation(SimulationValue::ParticleShape), _) => {
                    self.verify_scalar(argument.ty, Scalar::U32, "a `u32`")
                        .with_context(in_parameter)?;
                    StageParameter::ParticleShape
                }
                (ValueRole::Simulation(SimulationValue::Interact), _) => {
                    if Some(argument.ty) != sum_type {
                        return Err(user_error!("it is not what the `interact` output returns")
                            .fix("make it the struct `interact` returns"))
                        .with_context(in_parameter);
                    }
                    StageParameter::NeighborSum
                }
                (role, whose) => {
                    let field = Field::of_role(role)
                        .internal_context("a role of no field")
                        .with_context(in_parameter)?;
                    self.verify_type(argument.ty, &field, &parameter.encoding)
                        .with_context(in_parameter)?;
                    StageParameter::Field {
                        field,
                        of: whose,
                        encoding: parameter.encoding,
                    }
                }
            };
            parameters.push(read);
        }
        Ok(parameters)
    }

    /// What `output` writes, its function returning `result` at `line`: its one member's value,
    /// or a struct of a member per declared one, named after it.
    fn output(
        &self,
        output: &RuleOutput,
        result: Handle<Type>,
        line: usize,
    ) -> Result<StageOutput> {
        let member = |declared: &RoleMember| -> Result<StageMember> {
            Ok(StageMember {
                field: Field::of_role(&declared.role)
                    .internal_context("a role written of no field")?,
                name: declared.id.to_string(),
                compose: declared.compose,
                encoding: declared.encoding,
            })
        };
        let returned = output.function.returned_members(output.role);
        let one = match &output.function.returns {
            Returns::Implied | Returns::One(_) => true,
            Returns::Members(_) => false,
        };
        if one {
            let [declared] = &*returned else {
                return Err(internal_error!(
                    "one member returned, not {}",
                    returned.len()
                ));
            };
            let written = member(declared)?;
            self.verify_type(result, &written.field, &written.encoding)
                .with_context(|| format!("line {line}: in what `fn {}` returns", output.id))?;
            return Ok(StageOutput {
                struct_name: None,
                members: vec![written],
            });
        }
        let (Some(struct_name), TypeInner::Struct { members, .. }) = (
            self.part.written_type_name(result),
            &self.module.types[result].inner,
        ) else {
            return Err(user_error!(
                "line {line}: `fn {}` returns no struct of its own, while its output declares several members",
                output.id
            )
            .fix("return a struct of a member per declared one, named after it"));
        };
        let mut written = Vec::new();
        for found in members {
            let name = found.name.as_deref().unwrap_or_default();
            let declared = (returned.iter())
                .find(|declared| declared.id.as_str() == name)
                .ok_or_else(|| {
                    user_error!(
                        "line {line}: the struct `{struct_name}` has a member `{name}`, which the output does not declare"
                    )
                    .fix("declare it among its returned `members`, by its role, or remove it")
                })?;
            let declared = member(declared)?;
            self.verify_type(found.ty, &declared.field, &declared.encoding)
                .with_context(|| {
                    format!("line {line}: in the member `{name}` of `{struct_name}`")
                })?;
            written.push(declared);
        }
        if let Some(missing) = (returned.iter()).find(|declared| {
            !written
                .iter()
                .any(|member| member.name == declared.id.as_str())
        }) {
            return Err(user_error!(
                "line {line}: the struct `{struct_name}` has no member `{}`, which the output declares",
                missing.id
            )
            .fix("add it to the struct"));
        }
        Ok(StageOutput {
            struct_name: Some(struct_name.to_owned()),
            members: written,
        })
    }

    /// Errs when `ty` is not of `scalar`, `what` a WGSL type of it.
    fn verify_scalar(&self, ty: Handle<Type>, scalar: Scalar, what: &str) -> Result<()> {
        if self.module.types[ty].inner == TypeInner::Scalar(scalar) {
            return Ok(());
        }
        Err(
            user_error!("it is a `{}`", self.module.types.type_to_string(ty))
                .fix(format!("make it {what}")),
        )
    }

    /// Errs when `ty` does not hold `field` as its code reads it, `declared` beside it.
    fn verify_type(
        &self,
        ty: Handle<Type>,
        field: &Field,
        declared: &DeclaredEncoding,
    ) -> Result<()> {
        let expected = code_encoding(field, declared, self.dimension, self.attributes)?;
        let found = attribute_encoding_of(&self.module.types[ty].inner);
        if found.is_some() && found == shader_layout_of(&expected) {
            Ok(())
        } else {
            Err(
                user_error!("it is a `{}`", self.module.types.type_to_string(ty))
                    .fix(format!("make it a `{}`", attribute_wgsl_type(expected)?)),
            )
        }
    }
}

/// The encoding a rule's code reads or writes `field` in, in `dimension`, as `declared`, what its
/// parameter or member declares beside it, says: a role's own unless it has a choice
/// (`role_code_encoding`), a custom attribute's of `attributes`.
fn code_encoding(
    field: &Field,
    declared: &DeclaredEncoding,
    dimension: Dimension,
    attributes: &[DeclaredAttribute],
) -> Result<Encoding> {
    let undeclared = |encoding: Encoding| {
        if *declared == DeclaredEncoding::default() {
            Ok(encoding)
        } else {
            Err(user_error!(
                "`{}` declares a `space`, an `alpha` or a `unit`, which it has no choice of",
                field.name()
            )
            .fix("remove them"))
        }
    };
    match field {
        Field::Role(role) => role_code_encoding(*role, dimension, declared),
        Field::Force => undeclared(force_encoding(dimension)),
        Field::Derived(derived) => undeclared(derived.encoding(dimension)),
        Field::SizePart(part) => undeclared(part.encoding(dimension)),
        Field::Custom(id) => {
            let attribute = (attributes.iter())
                .find(|attribute| attribute.id == *id)
                .with_internal_context(|| format!("the attribute `{id}`"))?;
            undeclared(attribute.encoding(dimension)?)
        }
    }
}

/// The numbers `function`'s only `return` gives `output`'s members, each with its field: the
/// value returned, or the struct's members composed.
fn constant_writes(
    module: &Module,
    function: &Function,
    output: &StageOutput,
) -> Vec<(Field, f64)> {
    let returns: Vec<Handle<naga::Expression>> = (function.body.iter())
        .filter_map(|statement| match statement {
            Statement::Return { value } => *value,
            _ => None,
        })
        .collect();
    let ([value], true) = (returns.as_slice(), function.body.iter().all(is_flat)) else {
        return Vec::new();
    };
    let literal = |expression: Handle<naga::Expression>| match function.expressions[expression] {
        naga::Expression::Literal(naga::Literal::F32(number)) => Some(f64::from(number)),
        naga::Expression::Literal(naga::Literal::AbstractFloat(number)) => Some(number),
        _ => None,
    };
    if output.struct_name.is_none() {
        let [member] = output.members.as_slice() else {
            return Vec::new();
        };
        return literal(*value)
            .map(|number| vec![(member.field.clone(), number)])
            .unwrap_or_default();
    }
    let naga::Expression::Compose { components, ty } = &function.expressions[*value] else {
        return Vec::new();
    };
    let TypeInner::Struct { members, .. } = &module.types[*ty].inner else {
        return Vec::new();
    };
    (members.iter().zip(components))
        .filter_map(|(member, component)| {
            let field = output
                .members
                .iter()
                .find(|declared| Some(declared.name.as_str()) == member.name.as_deref())?;
            Some((field.field.clone(), literal(*component)?))
        })
        .collect()
}

/// A statement holding no other: a body made of them runs straight through.
fn is_flat(statement: &Statement) -> bool {
    !matches!(
        statement,
        Statement::Block(_)
            | Statement::If { .. }
            | Statement::Switch { .. }
            | Statement::Loop { .. }
    )
}
