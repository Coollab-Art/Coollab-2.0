//! One shader composed of WGSL parts written apart, whose names would collide: two parts each
//! declaring `struct In` and `fn force`. Each part is renamed apart in naga IR and imported into
//! one module; an entry point, written against the names the shader is written with
//! ([`WrittenNames`]), then calls them. Parts share a prelude, declared once in the shader, and a
//! part may call the functions of parts added before it, each bound under a name of its choosing:
//! one part per set of bindings, so a part bound to two different functions is two copies
//! (monomorphization, since WGSL passes no function). See `273-WGSL Composer.md`.

mod import;
#[cfg(test)]
mod tests;

use crate::parse_wgsl::parse_validated_wgsl;
use import::{Item, PreludeItems, import_part};
use naga::common::wgsl::TypeContext;
use naga::compact::{KeepUnused, compact};
use naga::front::wgsl::parse_str;
use naga::keywords::wgsl::{BUILTIN_IDENTIFIER_SET, RESERVED_SET};
use naga::proc::{CaseInsensitiveKeywordSet, NameKey, Namer};
use naga::{FastHashMap, Function, Handle, Module, Type, TypeInner};
use shader_utils::naga_module_to_wgsl;
use std::collections::HashMap;
use utils::{
    OptionExt, Result, ResultExt, first_duplicate, internal_error, unsupported_error, user_error,
};

pub struct WgslComposer {
    prelude_wgsl: String,
    prelude_items: PreludeItems,
    composed: Module,
    part_count: usize,
    /// The parts added, by their WGSL and the functions bound to the names they call: the same
    /// part with the same bindings is added once.
    added: HashMap<(String, Vec<(String, PartFunction)>), PartNames>,
}

impl WgslComposer {
    /// `prelude_wgsl` declares what the parts share (structs, helpers, bindings), and no directive
    /// (`enable`, `diagnostic`): it is parsed after each part, where WGSL refuses one.
    pub fn new(prelude_wgsl: &str) -> Result<Self> {
        let composed = parse_str(prelude_wgsl).map_err(|error| {
            internal_error!(
                "the prelude does not parse: {}",
                error.emit_to_string(prelude_wgsl)
            )
        })?;
        // naga's module keeps no `enable` directive to look for.
        if parse_str(&format!("fn before_the_prelude() {{}}\n{prelude_wgsl}")).is_err() {
            return Err(internal_error!(
                "the prelude declares a directive, which no part could come before"
            ));
        }
        Ok(Self {
            prelude_wgsl: prelude_wgsl.to_owned(),
            prelude_items: PreludeItems::of(&composed),
            composed,
            part_count: 0,
            added: HashMap::new(),
        })
    }

    /// A part may use the prelude's items, and call each function of `bound_functions` under its
    /// name there, which it does not declare. It declares no binding, override or entry point: the shader's
    /// interface is the prelude's and the entry point's. Its errors name its own lines: the prelude
    /// is parsed after it.
    ///
    /// The same WGSL with the same `bound_functions` is the part added before, unless it declares a global
    /// variable of its own, which each copy holds apart. A part calls only parts added before it,
    /// so no call cycle can be built.
    pub fn add_part(
        &mut self,
        part_wgsl: &str,
        bound_functions: &[(&str, PartFunction)],
    ) -> Result<PartNames> {
        let key = (
            part_wgsl.to_owned(),
            (bound_functions.iter())
                .map(|(name, function)| ((*name).to_owned(), *function))
                .collect::<Vec<_>>(),
        );
        if let Some(names) = self.added.get(&key) {
            return Ok(names.clone());
        }
        if let Some(name) = first_duplicate(bound_functions.iter().map(|(name, _)| name)) {
            return Err(internal_error!(
                "two functions bound to `{name}` in one part"
            ));
        }
        let stubs = (bound_functions.iter())
            .map(|(name, function)| self.call_stub(name, *function))
            .collect::<Result<Vec<_>>>()?;
        // The prelude and the stubs come after the part, so it keeps its own line numbers.
        let source = format!("{part_wgsl}\n{}\n{}", self.prelude_wgsl, stubs.join("\n"));
        let (part, _) = parse_validated_wgsl(&source, "the part")?;
        verify_declares_no_interface(&part, &self.prelude_items)?;

        let prefix = format!("p{}_", self.part_count);
        self.part_count += 1;
        let items = import_part(
            &part,
            &mut self.composed,
            &self.prelude_items,
            &key.1,
            &prefix,
        )?;
        let names = PartNames { items };
        let holds_state = (names.items.values()).any(|item| matches!(item, Item::Global(_)));
        if !holds_state {
            self.added.insert(key, names.clone());
        }
        Ok(names)
    }

    /// A stub of `function` under `name`, which a part calling it is parsed with, then imported as
    /// a call of `function` itself: its body only returns its type's zero value.
    fn call_stub(&self, name: &str, PartFunction(function): PartFunction) -> Result<String> {
        let function = &self.composed.functions[function];
        let types = &self.composed.types;
        let spelled = |ty| {
            if self.is_nameable_in_a_part(ty) {
                Ok(types.type_to_string(ty))
            } else {
                Err(unsupported_error!(
                    "calling `{name}` from another part, its signature holding a part's own struct"
                ))
            }
        };
        let arguments = (function.arguments.iter().enumerate())
            .map(|(index, argument)| Ok(format!("argument_{index}: {}", spelled(argument.ty)?)))
            .collect::<Result<Vec<_>>>()?
            .join(", ");
        Ok(match &function.result {
            Some(result) => {
                let ty = spelled(result.ty)?;
                format!("fn {name}({arguments}) -> {ty} {{ return {ty}(); }}")
            }
            None => format!("fn {name}({arguments}) {{}}"),
        })
    }

    /// The WGSL types of `function`'s arguments and of its result, as a part would write them,
    /// and the 1-based line it is declared on in its part's WGSL, `part_wgsl`, when known.
    pub fn signature(
        &self,
        PartFunction(function): PartFunction,
        part_wgsl: &str,
    ) -> FunctionSignature {
        let types = &self.composed.types;
        let declared = &self.composed.functions[function];
        let line = (self.composed.functions.get_span(function).to_range())
            .and_then(|range| part_wgsl.get(..range.start))
            .map(|before| before.matches('\n').count() + 1);
        FunctionSignature {
            arguments: (declared.arguments.iter())
                .map(|argument| types.type_to_string(argument.ty))
                .collect(),
            result: (declared.result.as_ref()).map(|result| types.type_to_string(result.ty)),
            line,
        }
    }

    /// Whether `ty` is written alike in the composed module and in a part: no struct of a part's
    /// own, renamed in the composed one, which the part could not name.
    fn is_nameable_in_a_part(&self, ty: Handle<Type>) -> bool {
        let Type { name, inner } = &self.composed.types[ty];
        match inner {
            TypeInner::Struct { .. } => {
                (name.as_deref()).is_some_and(|name| self.prelude_items.item(name).is_some())
            }
            TypeInner::Array { base, .. }
            | TypeInner::BindingArray { base, .. }
            | TypeInner::Pointer { base, .. } => self.is_nameable_in_a_part(*base),
            TypeInner::Scalar(_)
            | TypeInner::Vector { .. }
            | TypeInner::Matrix { .. }
            | TypeInner::CooperativeMatrix { .. }
            | TypeInner::Atomic(_)
            | TypeInner::ValuePointer { .. }
            | TypeInner::Image { .. }
            | TypeInner::Sampler { .. }
            | TypeInner::AccelerationStructure { .. }
            | TypeInner::RayQuery { .. } => true,
        }
    }

    /// The composed shader: the parts and the prelude, then the entry point `entry` writes against
    /// the names they are written with, compacted (items no entry point reaches are dropped).
    pub fn finish(
        self,
        entry: impl FnOnce(&WrittenNames) -> Result<String>,
    ) -> Result<ComposedShader> {
        let parts_wgsl =
            naga_module_to_wgsl(&self.composed).internal_context("writing the composed parts")?;
        let written = WrittenNames::of(&self.composed, &self.prelude_items);
        let entry_wgsl = entry(&written)?;
        // The prelude's bindings and structs' members, by their prelude names, as the parts were
        // written: what the final module is searched by.
        let mut bindings = Vec::new();
        let mut members = Vec::new();
        for (name, item) in self.prelude_items.iter() {
            match item {
                Item::Global(handle)
                    if self.composed.global_variables[handle].binding.is_some() =>
                {
                    bindings.push((name.clone(), written.written(item.name_key())?.to_owned()));
                }
                Item::Type(handle) => {
                    let TypeInner::Struct {
                        members: declared, ..
                    } = &self.composed.types[handle].inner
                    else {
                        continue;
                    };
                    let struct_name = written.written(item.name_key())?;
                    for (index, member) in declared.iter().enumerate() {
                        let Some(member_name) = &member.name else {
                            continue;
                        };
                        let index = u32::try_from(index)
                            .internal_context("a struct of over 2^32 members")?;
                        members.push((
                            (name.clone(), member_name.clone()),
                            (struct_name.to_owned(), index),
                        ));
                    }
                }
                Item::Global(_) | Item::Constant(_) | Item::Override(_) | Item::Function(_) => {}
            }
        }
        let source = format!("{parts_wgsl}\n{entry_wgsl}");
        let mut module = parse_str(&source).map_err(|error| {
            internal_error!(
                "the composed shader does not parse: {}",
                error.emit_to_string(&source)
            )
        })?;
        compact(&mut module, KeepUnused::No);
        // Written again, a name may change once more (`x_1`, a name taken twice, ends in a digit):
        // the final writer's names are the shader's.
        let names = names_written(&module);
        let bindings = (bindings.into_iter())
            .filter_map(|(declared, parts_name)| {
                let (handle, _) = (module.global_variables.iter())
                    .find(|(_, global)| global.name.as_deref() == Some(parts_name.as_str()))?;
                Some((
                    declared,
                    names.get(&NameKey::GlobalVariable(handle))?.clone(),
                ))
            })
            .collect();
        let members = (members.into_iter())
            .filter_map(|(declared, (struct_name, index))| {
                let (handle, _) = (module.types.iter())
                    .find(|(_, ty)| ty.name.as_deref() == Some(struct_name.as_str()))?;
                Some((
                    declared,
                    names.get(&NameKey::StructMember(handle, index))?.clone(),
                ))
            })
            .collect();
        Ok(ComposedShader {
            wgsl: naga_module_to_wgsl(&module).internal_context("writing the composed shader")?,
            bindings,
            members,
        })
    }
}

/// A composed shader's WGSL, and the names it gives the prelude's bindings and structs' members,
/// which a pass dispatching it names its pins by: naga's writer renames some (a trailing digit, a
/// builtin's name), so they are read from it, never predicted (`273-WGSL Composer.md`).
pub struct ComposedShader {
    pub wgsl: String,
    /// By the name the prelude declares each with; those compacted away are left out.
    bindings: HashMap<String, String>,
    /// By the prelude's names of the struct and the member.
    members: HashMap<(String, String), String>,
}

impl ComposedShader {
    /// The name the shader gives the prelude's binding `name`: an error once compacted away.
    pub fn binding(&self, name: &str) -> Result<&str> {
        (self.bindings.get(name).map(String::as_str))
            .with_internal_context(|| format!("the composed shader binds no `{name}`"))
    }

    /// The name the shader gives the member `member` of the prelude's struct `struct_name`.
    pub fn member(&self, struct_name: &str, member: &str) -> Result<&str> {
        (self
            .members
            .get(&(struct_name.to_owned(), member.to_owned())))
        .map(String::as_str)
        .with_internal_context(|| {
            format!("the composed shader has no member `{member}` of `{struct_name}`")
        })
    }
}

/// A part's own items, by the name the part wrote.
#[derive(Clone)]
pub struct PartNames {
    items: HashMap<String, Item>,
}

/// What [`WgslComposer::signature`] reads of a function.
pub struct FunctionSignature {
    /// `vec2<f32>`, as naga writes it.
    pub arguments: Vec<String>,
    pub result: Option<String>,
    pub line: Option<usize>,
}

/// A function of a part already added, which a later part may call
/// ([`WgslComposer::add_part`]).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct PartFunction(Handle<Function>);

impl PartNames {
    pub fn function(&self, name: &str) -> Result<PartFunction> {
        match self.item(name)? {
            Item::Function(function) => Ok(PartFunction(function)),
            Item::Type(_) | Item::Constant(_) | Item::Override(_) | Item::Global(_) => {
                Err(internal_error!("the part's `{name}` is not a function"))
            }
        }
    }

    /// `None` when the part declares no function `name`.
    pub fn find_function(&self, name: &str) -> Option<PartFunction> {
        match self.items.get(name)? {
            Item::Function(function) => Some(PartFunction(*function)),
            Item::Type(_) | Item::Constant(_) | Item::Override(_) | Item::Global(_) => None,
        }
    }

    fn item(&self, name: &str) -> Result<Item> {
        (self.items.get(name).copied())
            .with_internal_context(|| format!("the part declares no `{name}`"))
    }
}

/// The names a composed module's items are written with: naga's writer renames some (a trailing
/// digit, a name taken twice), so an entry point written apart names them through this.
pub struct WrittenNames<'a> {
    module: &'a Module,
    prelude_items: &'a PreludeItems,
    names: FastHashMap<NameKey, String>,
}

impl<'a> WrittenNames<'a> {
    fn of(module: &'a Module, prelude_items: &'a PreludeItems) -> Self {
        Self {
            module,
            prelude_items,
            names: names_written(module),
        }
    }

    pub fn function(&self, PartFunction(function): PartFunction) -> Result<&str> {
        self.written(NameKey::Function(function))
    }

    pub fn part_item(&self, part: &PartNames, name: &str) -> Result<&str> {
        self.written(part.item(name)?.name_key())
    }

    pub fn prelude_item(&self, name: &str) -> Result<&str> {
        self.written(self.prelude_item_named(name)?.name_key())
    }

    /// The written name of the member `member` of the struct `struct_name` the part declares.
    pub fn part_member(&self, part: &PartNames, struct_name: &str, member: &str) -> Result<&str> {
        self.member(part.item(struct_name)?, struct_name, member)
    }

    pub fn prelude_member(&self, struct_name: &str, member: &str) -> Result<&str> {
        self.member(self.prelude_item_named(struct_name)?, struct_name, member)
    }

    fn prelude_item_named(&self, name: &str) -> Result<Item> {
        (self.prelude_items.item(name))
            .with_internal_context(|| format!("the prelude declares no `{name}`"))
    }

    fn member(&self, item: Item, struct_name: &str, member: &str) -> Result<&str> {
        let members = match item {
            Item::Type(ty) => match &self.module.types[ty].inner {
                TypeInner::Struct { members, .. } => Some((ty, members)),
                _ => None,
            },
            _ => None,
        };
        let (ty, members) =
            members.with_internal_context(|| format!("`{struct_name}` is not a struct"))?;
        let index = members
            .iter()
            .position(|candidate| candidate.name.as_deref() == Some(member))
            .with_internal_context(|| format!("`{struct_name}` has no member `{member}`"))?;
        let index = u32::try_from(index).internal_context("a struct of over 2^32 members")?;
        self.written(NameKey::StructMember(ty, index))
    }

    fn written(&self, key: NameKey) -> Result<&str> {
        self.names
            .get(&key)
            .map(String::as_str)
            .with_internal_context(|| format!("naga's namer named no {key:?}"))
    }
}

/// The names naga's WGSL writer writes `module`'s items with: its namer, reset with the arguments
/// the writer resets it with (`back/wgsl/writer.rs`). A drift fails `finish`, where the entry
/// point is parsed with the parts.
fn names_written(module: &Module) -> FastHashMap<NameKey, String> {
    let mut names = FastHashMap::default();
    Namer::default().reset(
        module,
        &RESERVED_SET,
        &BUILTIN_IDENTIFIER_SET,
        CaseInsensitiveKeywordSet::empty(),
        &["__", "_naga"],
        &mut names,
    );
    names
}

fn verify_declares_no_interface(part: &Module, prelude_items: &PreludeItems) -> Result<()> {
    if let Some(entry_point) = part.entry_points.first() {
        return Err(
            user_error!("the part declares the entry point `{}`", entry_point.name)
                .fix("remove it: the shader's entry point is generated"),
        );
    }
    let own_binding = part.global_variables.iter().find_map(|(_, global)| {
        let name = global.name.as_deref()?;
        (global.binding.is_some() && prelude_items.item(name).is_none()).then_some(name)
    });
    if let Some(name) = own_binding {
        return Err(user_error!("the part declares the binding `{name}`")
            .fix("declare no `@group` or `@binding`: the shader's bindings are generated"));
    }
    let own_override = part.overrides.iter().find_map(|(_, item)| {
        let name = item.name.as_deref()?;
        prelude_items.item(name).is_none().then_some(name)
    });
    if let Some(name) = own_override {
        return Err(user_error!("the part declares the override `{name}`")
            .fix("make it a `const`: the shader's overrides are generated"));
    }
    if part.diagnostic_filter_leaf.is_some() {
        return Err(
            user_error!("the part declares a module-wide `diagnostic` directive")
                .fix("put it on the function it is for, as an attribute"),
        );
    }
    Ok(())
}
