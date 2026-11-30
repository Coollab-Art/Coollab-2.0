//! The WGSL declaring, to a part or a module about to be parsed, the items of the composed module
//! bound to names it uses - a function bound to an input, an item it imports - under those names:
//! a function as a stub (its signature, a body returning zero), a struct with its members, a
//! constant with its value, a variable with its type. Once the source is parsed, its copy maps
//! each stub onto the item it stands for (`copy.rs`), so only the stub's declaration matters.

use super::copy::Item;
use naga::common::wgsl::{TypeContext, address_space_str};
use naga::{Expression, Handle, Literal, Module, Scalar, ScalarKind, Type, TypeInner, UniqueArena};
use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::fmt::{self, Write};
use utils::{Result, internal_error, unsupported_error};

/// The declarations of `bound`'s items under their names, and the names bound by them beyond
/// `bound`: a struct its items name, declared under its composed name. `named` holds the structs
/// the source can already name, the prelude's.
pub(super) fn stubs_of(
    composed: &Module,
    bound: &[(String, Item)],
    named: HashMap<Handle<Type>, String>,
) -> Result<(String, Vec<(String, Item)>)> {
    let mut stubs = Stubs {
        composed,
        names: named,
        declared: Vec::new(),
        visited: HashSet::new(),
        declarations: Vec::new(),
    };
    for (name, item) in bound {
        let Item::Type(ty) = item else {
            continue;
        };
        let is_struct = matches!(composed.types[*ty].inner, TypeInner::Struct { .. });
        match stubs.names.get(ty) {
            Some(first) => {
                let alias = format!("alias {name} = {first};");
                stubs.declarations.push(alias);
            }
            None if is_struct => {
                stubs.names.insert(*ty, name.clone());
                stubs.declared.push(*ty);
            }
            // An alias, which naga keeps as a type of its name.
            None => {
                let alias = format!("alias {name} = {};", stubs.spelled(*ty));
                stubs.declarations.push(alias);
            }
        }
    }
    for (_, item) in bound {
        stubs.name_structs_of(*item);
    }
    let structs = std::mem::take(&mut stubs.declared);
    for ty in &structs {
        stubs.declare_struct(*ty)?;
    }
    for (name, item) in bound {
        stubs.declare(name, *item)?;
    }
    let bound_by_stubs = (structs.iter())
        .filter_map(|ty| Some((stubs.names.get(ty)?.clone(), Item::Type(*ty))))
        .filter(|stub| !bound.contains(stub))
        .collect();
    Ok((stubs.declarations.join("\n"), bound_by_stubs))
}

struct Stubs<'a> {
    composed: &'a Module,
    /// The name each struct is spelled with.
    names: HashMap<Handle<Type>, String>,
    /// The structs to declare, in order.
    declared: Vec<Handle<Type>>,
    visited: HashSet<Handle<Type>>,
    declarations: Vec<String>,
}

impl Stubs<'_> {
    /// Names every struct `item`'s declaration spells that has no name yet.
    fn name_structs_of(&mut self, item: Item) {
        let composed = self.composed;
        match item {
            Item::Type(ty) => self.name_structs_in(ty),
            Item::Constant(constant) => self.name_structs_in(composed.constants[constant].ty),
            Item::Override(item) => self.name_structs_in(composed.overrides[item].ty),
            Item::Global(global) => self.name_structs_in(composed.global_variables[global].ty),
            Item::Function(function) => {
                let function = &composed.functions[function];
                for argument in &function.arguments {
                    self.name_structs_in(argument.ty);
                }
                if let Some(result) = &function.result {
                    self.name_structs_in(result.ty);
                }
            }
        }
    }

    fn name_structs_in(&mut self, ty: Handle<Type>) {
        if !self.visited.insert(ty) {
            return;
        }
        let Type { name, inner } = &self.composed.types[ty];
        match inner {
            TypeInner::Struct { members, .. } => {
                if let Entry::Vacant(entry) = self.names.entry(ty) {
                    entry
                        .insert((name.clone()).unwrap_or_else(|| format!("struct_{}", ty.index())));
                    self.declared.push(ty);
                }
                for member in members {
                    self.name_structs_in(member.ty);
                }
            }
            TypeInner::Array { base, .. }
            | TypeInner::BindingArray { base, .. }
            | TypeInner::Pointer { base, .. } => self.name_structs_in(*base),
            TypeInner::Scalar(_)
            | TypeInner::Vector { .. }
            | TypeInner::Matrix { .. }
            | TypeInner::CooperativeMatrix { .. }
            | TypeInner::Atomic(_)
            | TypeInner::ValuePointer { .. }
            | TypeInner::Image { .. }
            | TypeInner::Sampler { .. }
            | TypeInner::AccelerationStructure { .. }
            | TypeInner::RayQuery { .. } => {}
        }
    }

    fn declare_struct(&mut self, ty: Handle<Type>) -> Result<()> {
        let TypeInner::Struct { members, .. } = &self.composed.types[ty].inner else {
            return Err(internal_error!(
                "declaring a stub of a type that is no struct"
            ));
        };
        let members = (members.iter().enumerate())
            .map(|(index, member)| {
                let name = (member.name.clone()).unwrap_or_else(|| format!("member_{index}"));
                format!("{name}: {}", self.spelled(member.ty))
            })
            .collect::<Vec<_>>()
            .join(", ");
        let name = self.spelled(ty);
        self.declarations
            .push(format!("struct {name} {{ {members} }}"));
        Ok(())
    }

    fn declare(&mut self, name: &str, item: Item) -> Result<()> {
        let composed = self.composed;
        let declaration = match item {
            // Declared with the structs.
            Item::Type(_) => return Ok(()),
            Item::Function(function) => {
                let function = &composed.functions[function];
                let arguments = (function.arguments.iter().enumerate())
                    .map(|(index, argument)| {
                        format!("argument_{index}: {}", self.spelled(argument.ty))
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                match &function.result {
                    Some(result) => {
                        let ty = self.spelled(result.ty);
                        format!("fn {name}({arguments}) -> {ty} {{ return {ty}(); }}")
                    }
                    None => format!("fn {name}({arguments}) {{}}"),
                }
            }
            // Its value, since naga folds a constant into the expressions using it.
            Item::Constant(constant) => {
                let value = self.value(composed.constants[constant].init)?;
                format!("const {name} = {value};")
            }
            Item::Global(global) => {
                let global = &composed.global_variables[global];
                let (Some(space), None) = address_space_str(global.space) else {
                    return Err(unsupported_error!(
                        "importing `{name}`, a variable of the {:?} address space",
                        global.space
                    ));
                };
                format!("var<{space}> {name}: {};", self.spelled(global.ty))
            }
            Item::Override(_) => {
                return Err(internal_error!(
                    "declaring a stub of the override `{name}`: a part or a module has none"
                ));
            }
        };
        self.declarations.push(declaration);
        Ok(())
    }

    /// The WGSL of a constant's value, which naga has evaluated.
    fn value(&self, expression: Handle<Expression>) -> Result<String> {
        let composed = self.composed;
        Ok(match &composed.global_expressions[expression] {
            Expression::Literal(literal) => literal_wgsl(*literal),
            Expression::ZeroValue(ty) => format!("{}()", self.constructor(*ty)),
            Expression::Compose { ty, components } => format!(
                "{}({})",
                self.constructor(*ty),
                (components.iter())
                    .map(|component| self.value(*component))
                    .collect::<Result<Vec<_>>>()?
                    .join(", ")
            ),
            Expression::Splat { size, value } => {
                format!("vec{}({})", *size as u8, self.value(*value)?)
            }
            Expression::Constant(constant) => self.value(composed.constants[*constant].init)?,
            expression => {
                return Err(unsupported_error!(
                    "importing a constant whose value is {expression:?}"
                ));
            }
        })
    }

    /// `ty` as a constructor: without its scalar when abstract, which WGSL cannot spell.
    fn constructor(&self, ty: Handle<Type>) -> String {
        match self.composed.types[ty].inner {
            TypeInner::Vector { size, scalar } if is_abstract(scalar) => {
                format!("vec{}", size as u8)
            }
            TypeInner::Matrix {
                columns,
                rows,
                scalar,
            } if is_abstract(scalar) => format!("mat{}x{}", columns as u8, rows as u8),
            TypeInner::Array { base, .. } if self.has_abstract_scalar(base) => "array".to_owned(),
            _ => self.spelled(ty),
        }
    }

    fn has_abstract_scalar(&self, ty: Handle<Type>) -> bool {
        match self.composed.types[ty].inner {
            TypeInner::Scalar(scalar)
            | TypeInner::Vector { scalar, .. }
            | TypeInner::Matrix { scalar, .. } => is_abstract(scalar),
            TypeInner::Array { base, .. } => self.has_abstract_scalar(base),
            _ => false,
        }
    }

    fn spelled(&self, ty: Handle<Type>) -> String {
        Spelling {
            types: &self.composed.types,
            names: &self.names,
        }
        .type_to_string(ty)
    }
}

fn is_abstract(scalar: Scalar) -> bool {
    matches!(
        scalar.kind,
        ScalarKind::AbstractInt | ScalarKind::AbstractFloat
    )
}

/// Exact: Rust writes the shortest decimal that reads back as the same float.
fn literal_wgsl(literal: Literal) -> String {
    match literal {
        Literal::F64(value) => format!("{value:?}lf"),
        Literal::F32(value) => format!("{value:?}f"),
        Literal::F16(value) => format!("{:?}h", f32::from(value)),
        Literal::U16(value) => format!("u16({value})"),
        Literal::I16(value) => format!("i16({value})"),
        Literal::U32(value) => format!("{value}u"),
        // Through a constructor: `-2147483648i` is the negation of a literal out of range.
        Literal::I32(value) => format!("i32({value})"),
        Literal::U64(value) => format!("{value}lu"),
        Literal::I64(value) => format!("i64({value})"),
        Literal::Bool(value) => value.to_string(),
        Literal::AbstractInt(value) => value.to_string(),
        Literal::AbstractFloat(value) => format!("{value:?}"),
    }
}

/// Spells a type as the source sees it: a struct by the name it is declared with.
struct Spelling<'a> {
    types: &'a UniqueArena<Type>,
    names: &'a HashMap<Handle<Type>, String>,
}

impl TypeContext for Spelling<'_> {
    fn lookup_type(&self, handle: Handle<Type>) -> &Type {
        &self.types[handle]
    }

    fn type_name(&self, handle: Handle<Type>) -> &str {
        self.names
            .get(&handle)
            .map_or("unnamed_struct", String::as_str)
    }

    fn write_override<W: Write>(&self, _: Handle<naga::Override>, out: &mut W) -> fmt::Result {
        // Parts and modules declare no override, so no array of theirs is sized by one.
        out.write_str("unsupported_override")
    }

    fn write_unnamed_struct<W: Write>(&self, _: &TypeInner, out: &mut W) -> fmt::Result {
        out.write_str("unnamed_struct")
    }
}
