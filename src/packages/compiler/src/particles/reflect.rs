//! What a rule's WGSL declares: its stage functions, recognized by name, each reading the fields
//! of its input struct and writing those of its output struct, under the closed convention - a
//! field is a role, `force`, or one of the rule's custom attributes.

use super::generated::generated_wgsl;
use super::{
    AttributeDeclaration, AttributeType, Dimension, ParticleRuleSource, force_type, role_type,
};
use glsl_utils::validator;
use naga::front::wgsl::parse_str;
use naga::{Handle, Module, Scalar, Span, Type, TypeInner};
use slots::prelude::{BoolValue, Value};
use slots::{
    Accepts, BoolWidth, EditingSpec, ElementRole, Encoding, InputSlot, InputSlotContract,
    SimpleType, SlotId, TypeKind,
};
use std::collections::HashMap;
use strum::IntoEnumIterator;
use utils::{
    OptionExt, Result, ResultExt, capitalized, first_duplicate, internal_error, user_error,
};

/// A rule's stages, which the system compiler runs at their place in a tick.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, strum::EnumIter)]
pub enum StageKind {
    /// How many particles a spawner creates this tick: `fn emit_count() -> u32`.
    EmitCount,
    Spawn,
    Init,
    Force,
    Constrain,
    Evolve,
    /// Whether a particle dies: `fn kill(p: KillIn) -> bool`.
    Kill,
}

impl StageKind {
    pub fn function_name(self) -> &'static str {
        match self {
            StageKind::EmitCount => "emit_count",
            StageKind::Spawn => "spawn",
            StageKind::Init => "init",
            StageKind::Force => "force",
            StageKind::Constrain => "constrain",
            StageKind::Evolve => "evolve",
            StageKind::Kill => "kill",
        }
    }

    fn of_function(name: &str) -> Option<Self> {
        StageKind::iter().find(|kind| kind.function_name() == name)
    }
}

/// What a stage reads or writes of a particle.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum Field {
    Role(ElementRole),
    /// Summed over the rules' `force` stages, then integrated.
    Force,
    /// One of the rule's own attributes.
    Custom(SlotId),
}

/// A stage's input or output struct, by the name its rule gave it (the entry point names it).
#[derive(Clone, PartialEq, Debug)]
pub struct StageStruct {
    pub name: String,
    pub fields: Vec<Field>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Stage {
    pub kind: StageKind,
    /// What it reads; `None` for a stage taking no argument.
    pub input: Option<StageStruct>,
    /// What it writes; `None` for `emit_count` and `kill`, which return a count and a verdict.
    pub output: Option<StageStruct>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct CustomAttribute {
    pub id: SlotId,
    pub public: bool,
    /// Its type in each dimension the rule supports: a `Vec` differs between them.
    pub types: Vec<(Dimension, AttributeType)>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct ReflectedRule {
    pub stages: Vec<Stage>,
    /// Its authored inputs, then a `drive_<role>` toggle per role it writes.
    pub inputs: Vec<InputSlot>,
    pub attributes: Vec<CustomAttribute>,
    /// The dimensions its WGSL compiles and type-checks in, at least one.
    pub dimensions: Vec<Dimension>,
}

impl ReflectedRule {
    pub fn stage(&self, kind: StageKind) -> Option<&Stage> {
        self.stages.iter().find(|stage| stage.kind == kind)
    }
}

/// Errors name the lines of `source.wgsl`; a rule supporting neither dimension gets the 3D
/// attempt's.
pub fn reflect_rule(source: &ParticleRuleSource) -> Result<ReflectedRule> {
    verify_declarations(source)?;
    let mut supported = Vec::new();
    let mut last_error = None;
    for dimension in Dimension::ALL {
        match reflect_in(source, dimension) {
            Ok(reflection) => supported.push((dimension, reflection)),
            Err(error) => last_error = Some(error),
        }
    }
    let Some((_, first)) = supported.first() else {
        return Err(last_error.unwrap_or_else(|| internal_error!("no dimension was tried")));
    };
    let stages = first.stages.clone();
    let attributes = source
        .attributes
        .iter()
        .map(|declaration| custom_attribute(declaration, &supported))
        .collect::<Result<_>>()?;
    let mut inputs = source.inputs.clone();
    inputs.extend(drive_toggles(&stages));
    Ok(ReflectedRule {
        stages,
        inputs,
        attributes,
        dimensions: supported.iter().map(|(dimension, _)| *dimension).collect(),
    })
}

fn verify_declarations(source: &ParticleRuleSource) -> Result<()> {
    let ids = source.attributes.iter().map(|attribute| &attribute.id);
    if let Some(duplicate) = first_duplicate(ids) {
        return Err(user_error!("two attributes have the id `{duplicate}`"));
    }
    for attribute in &source.attributes {
        let id = attribute.id.as_str();
        if role_named(id).is_some() || id == "force" {
            return Err(user_error!("the attribute `{id}` is named like a role")
                .fix("rename it: a role's field already means that role"));
        }
    }
    for input in &source.inputs {
        let id = input.contract.id.as_str();
        if StageKind::of_function(id).is_some() {
            return Err(user_error!("the input `{id}` is named like a stage")
                .fix("rename it: its generated function would clash with the stage's"));
        }
    }
    Ok(())
}

/// What one dimension's attempt found.
struct Reflection {
    stages: Vec<Stage>,
    attribute_types: HashMap<SlotId, AttributeType>,
}

fn reflect_in(source: &ParticleRuleSource, dimension: Dimension) -> Result<Reflection> {
    let text = format!(
        "{}\n{}",
        source.wgsl,
        generated_wgsl(dimension, &source.inputs)?
    );
    let does_not_compile = |report: String| user_error!("the rule does not compile:\n{report}");
    let module = parse_str(&text).map_err(|error| does_not_compile(error.emit_to_string(&text)))?;
    validator()
        .validate(&module)
        .map_err(|error| does_not_compile(error.emit_to_string(&text)))?;

    let mut reader = StructReader {
        module: &module,
        text: &text,
        dimension,
        attributes: &source.attributes,
        attribute_types: HashMap::new(),
    };
    let mut stages = Vec::new();
    for (handle, function) in module.functions.iter() {
        let Some(kind) = function.name.as_deref().and_then(StageKind::of_function) else {
            continue;
        };
        let line = reader.line(module.functions.get_span(handle));
        stages.push(reader.stage(kind, function, line)?);
    }
    stages.sort_by_key(|stage| stage.kind);
    Ok(Reflection {
        stages,
        attribute_types: reader.attribute_types,
    })
}

struct StructReader<'a> {
    module: &'a Module,
    text: &'a str,
    dimension: Dimension,
    attributes: &'a [AttributeDeclaration],
    attribute_types: HashMap<SlotId, AttributeType>,
}

#[derive(Clone, Copy, PartialEq)]
enum Side {
    Input,
    Output,
}

impl StructReader<'_> {
    fn stage(&mut self, kind: StageKind, function: &naga::Function, line: usize) -> Result<Stage> {
        let name = kind.function_name();
        let wrong_signature =
            |expected: &str| user_error!("line {line}: the stage `{name}` must be `{expected}`");
        let argument = match function.arguments.as_slice() {
            [] => None,
            [argument] => Some(argument.ty),
            _ => return Err(wrong_signature(&expected_signature(kind))),
        };
        let result = function.result.as_ref().map(|result| result.ty);
        let returns = |scalar: Scalar| {
            result.is_some_and(|ty| self.module.types[ty].inner == TypeInner::Scalar(scalar))
        };
        let (input, output) = match kind {
            StageKind::EmitCount => {
                if argument.is_some() || !returns(Scalar::U32) {
                    return Err(wrong_signature(&expected_signature(kind)));
                }
                (None, None)
            }
            StageKind::Kill => {
                let (Some(argument), true) = (argument, returns(Scalar::BOOL)) else {
                    return Err(wrong_signature(&expected_signature(kind)));
                };
                (
                    Some(self.stage_struct(argument, kind, Side::Input, line)?),
                    None,
                )
            }
            StageKind::Spawn
            | StageKind::Init
            | StageKind::Force
            | StageKind::Constrain
            | StageKind::Evolve => {
                let Some(result) = result else {
                    return Err(wrong_signature(&expected_signature(kind)));
                };
                let input = (argument)
                    .map(|argument| self.stage_struct(argument, kind, Side::Input, line))
                    .transpose()?;
                (
                    input,
                    Some(self.stage_struct(result, kind, Side::Output, line)?),
                )
            }
        };
        Ok(Stage {
            kind,
            input,
            output,
        })
    }

    fn stage_struct(
        &mut self,
        ty: Handle<Type>,
        kind: StageKind,
        side: Side,
        function_line: usize,
    ) -> Result<StageStruct> {
        let Type { name, inner } = &self.module.types[ty];
        let (Some(name), TypeInner::Struct { members, .. }) = (name, inner) else {
            return Err(user_error!(
                "line {function_line}: the stage `{}` must take and return structs",
                kind.function_name()
            )
            .fix(expected_signature(kind)));
        };
        let line = self.line(self.module.types.get_span(ty));
        let fields = members
            .iter()
            .map(|member| {
                let field_name =
                    (member.name.as_deref()).internal_context("a WGSL struct member has a name")?;
                self.field(field_name, member.ty, kind, side)
                    .with_context(|| {
                        format!("line {line}: in the field `{field_name}` of `{name}`")
                    })
            })
            .collect::<Result<_>>()?;
        Ok(StageStruct {
            name: name.clone(),
            fields,
        })
    }

    fn field(
        &mut self,
        name: &str,
        ty: Handle<Type>,
        kind: StageKind,
        side: Side,
    ) -> Result<Field> {
        let found = AttributeType::of(&self.module.types[ty].inner);
        let expect = |expected: AttributeType| match found == Some(expected) {
            true => Ok(()),
            false => Err(user_error!("it must be a `{}`", expected.wgsl())),
        };
        if let Some(role) = role_named(name) {
            expect(role_type(role, self.dimension))?;
            return Ok(Field::Role(role));
        }
        if name == "force" {
            if (kind, side) != (StageKind::Force, Side::Output) {
                return Err(user_error!("only the stage `force` writes `force`")
                    .fix("forces are summed over the rules, then integrated: read `velocity`"));
            }
            expect(force_type(self.dimension))?;
            return Ok(Field::Force);
        }
        let Some(attribute) = self
            .attributes
            .iter()
            .find(|attribute| attribute.id.as_str() == name)
        else {
            return Err(
                user_error!("it is neither a role nor one of the rule's attributes")
                    .fix("declare it in the rule's `attributes`, or correct its spelling"),
            );
        };
        let found = found.ok_or_else(|| {
            user_error!("an attribute is an `f32`, an `i32`, a `u32` or a vector of `f32`")
        })?;
        match self.attribute_types.insert(attribute.id.clone(), found) {
            Some(earlier) if earlier != found => Err(user_error!(
                "it is a `{}` here and a `{}` elsewhere",
                found.wgsl(),
                earlier.wgsl()
            )),
            Some(_) | None => Ok(Field::Custom(attribute.id.clone())),
        }
    }

    fn line(&self, span: Span) -> usize {
        span.location(self.text).line_number as usize
    }
}

fn expected_signature(kind: StageKind) -> String {
    let name = kind.function_name();
    match kind {
        StageKind::EmitCount => "fn emit_count() -> u32".to_owned(),
        StageKind::Kill => "fn kill(p: KillIn) -> bool".to_owned(),
        StageKind::Spawn
        | StageKind::Init
        | StageKind::Force
        | StageKind::Constrain
        | StageKind::Evolve => format!("fn {name}(p: <input struct>) -> <output struct>"),
    }
}

fn role_named(name: &str) -> Option<ElementRole> {
    ElementRole::iter().find(|role| role.slot_id().as_str() == name)
}

/// `declaration`'s type in each supported dimension: a `Vec` in one is a `Vec` in the other.
fn custom_attribute(
    declaration: &AttributeDeclaration,
    supported: &[(Dimension, Reflection)],
) -> Result<CustomAttribute> {
    let types = supported
        .iter()
        .filter_map(|(dimension, reflection)| {
            Some((
                *dimension,
                *reflection.attribute_types.get(&declaration.id)?,
            ))
        })
        .collect::<Vec<_>>();
    if types.is_empty() {
        return Err(user_error!(
            "the attribute `{}` is no field of any stage",
            declaration.id
        )
        .fix("read or write it in a stage, or remove it"));
    }
    Ok(CustomAttribute {
        id: declaration.id.clone(),
        public: declaration.public,
        types,
    })
}

/// A `drive_<role>` toggle per role a stage writes, in the roles' order: a compile-time Bool,
/// on by default.
fn drive_toggles(stages: &[Stage]) -> Vec<InputSlot> {
    let written = |role: ElementRole| {
        stages.iter().any(|stage| {
            (stage.output.as_ref()).is_some_and(|output| output.fields.contains(&Field::Role(role)))
        })
    };
    ElementRole::iter()
        .filter(|role| written(*role))
        .map(|role| {
            let id = SlotId::normalized_from(&format!("drive_{}", role.slot_id()));
            let mut contract = InputSlotContract::new(
                id,
                SimpleType::single(TypeKind::Bool),
                Accepts::only(Encoding::Bool(BoolWidth::Native)),
            );
            contract.compile_time = true;
            let mut toggle = InputSlot::new(contract)
                .with_default(Value::Bool(BoolValue(true)), EditingSpec::default());
            toggle.label = Some(format!("Drive {}", capitalized(role.slot_id().as_str())));
            toggle
        })
        .collect()
}
