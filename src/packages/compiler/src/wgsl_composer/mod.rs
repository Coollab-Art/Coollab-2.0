//! One shader composed of WGSL parts written apart, whose names would collide: two parts each
//! declaring `struct In` and `fn force`. Each part is renamed apart in naga IR and imported into
//! one module; an entry point, written against the names the shader is written with
//! ([`WrittenNames`]), then calls them. Parts share a prelude, declared once in the shader, and a
//! part may call the functions of parts added before it, each bound under a name of its choosing:
//! one part per set of bindings, so a part bound to two different functions is two copies
//! (monomorphization, since WGSL passes no function). A part, and a module, imports items of
//! modules at its top (`imports.rs`), each module added once per shader whatever imports it. A
//! part written against the dimension - a Brick naming `Position` - is added in one, which
//! declares it the aliases of the ValueType families (`family_aliases_wgsl`) and resolves its
//! imports in it, so the modules it imports are added in it too. See `273-WGSL Composer.md`.

mod copy;
mod imports;
mod modules;
mod stubs;
#[cfg(test)]
mod tests;

use crate::parse_wgsl::parse_validated_wgsl;
use crate::uniform_field::wgsl_type_of;
use copy::{Item, MemberNames, PreludeItems, copy_items};
use imports::read_imports;
pub use imports::{ModulePath, imported_modules};
use modules::Modules;
#[cfg(any(test, feature = "test-support"))]
pub use modules::StaticModules;
pub use modules::{
    ANY_BINDING_FILE, CodeEnvironment, GenericBindings, ModuleResolver, ModuleVariant,
    ResolvedModule, SharedModuleResolver, module_file_read_by,
};
use naga::common::wgsl::TypeContext;
use naga::compact::{KeepUnused, compact};
use naga::front::wgsl::parse_str;
use naga::keywords::wgsl::{BUILTIN_IDENTIFIER_SET, RESERVED_SET};
use naga::proc::{CaseInsensitiveKeywordSet, NameKey, Namer};
use naga::{FastHashMap, Function, Handle, Module, TypeInner};
use shader_utils::naga_module_to_wgsl;
use slots::{Dimension, GenericBound, LeafType, ValueTypeFamily, working_shader_encoding};
use std::collections::HashMap;
use strum::IntoEnumIterator;
use stubs::stubs_of;
use utils::{OptionExt, Result, ResultExt, first_duplicate, internal_error, user_error};

pub struct WgslComposer {
    prelude_wgsl: String,
    prelude_items: PreludeItems,
    composed: Module,
    part_count: usize,
    /// The parts added: the same part with the same bindings is added once.
    added: HashMap<PartKey, PartNames>,
    modules: Modules,
}

/// What makes two parts one: its WGSL, its bindings and the items bound to the names it uses but
/// does not declare (the functions bound to it, the items it imports).
#[derive(Clone, PartialEq, Eq, Hash)]
struct PartKey {
    wgsl: String,
    bindings: GenericBindings,
    bound: Vec<(String, Item)>,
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
            modules: Modules::default(),
        })
    }

    /// A part may use the prelude's items, name each item of `bound_items` - a function, a
    /// constant - under its name there, which it does not declare, and import items of the modules `environment` resolves,
    /// at its top. It declares no binding, override or entry point: the shader's interface is the
    /// prelude's and the entry point's. Its errors name its own lines: its imports are blanked and
    /// the prelude is parsed after it. In `environment`'s dimension, it may name the ValueType
    /// families (`family_aliases_wgsl`), and its imports resolve in it.
    ///
    /// The same WGSL with the same `bound_functions` and imports resolving to the same modules is
    /// the part added before, unless it declares a global variable of its own, which each copy
    /// holds apart. A part calls only parts added before it, so no call cycle can be built. Its
    /// generic parameters are named as WGSL types, as `environment` binds them (`aliases_wgsl`).
    pub fn add_part(
        &mut self,
        part_wgsl: &str,
        bound_items: &[(&str, PartItem)],
        environment: &CodeEnvironment,
    ) -> Result<PartNames> {
        let (modules, bindings) = (&environment.modules, &environment.bindings);
        if let Some(name) = first_duplicate(bound_items.iter().map(|(name, _)| name)) {
            return Err(internal_error!(
                "two functions bound to `{name}` in one part"
            ));
        }
        let (body, imports) = read_imports(part_wgsl)?;
        let taken = |name: &str| {
            self.prelude_items.item(name).is_some()
                || bound_items.iter().any(|(bound, _)| *bound == name)
        };
        if let Some(import) = imports.iter().find(|import| taken(&import.name)) {
            return Err(user_error!(
                "line {}: an import named `{}`, which the shader already declares",
                import.line,
                import.name
            )
            .fix(format!(
                "import it under another name: `{} as other_name`",
                import.item
            )));
        }
        let mut bound: Vec<(String, Item)> = (bound_items.iter())
            .map(|(name, PartItem(item))| ((*name).to_owned(), *item))
            .collect();
        bound.extend(self.resolve_imports(&imports, modules, bindings, &mut Vec::new())?);
        let key = PartKey {
            wgsl: part_wgsl.to_owned(),
            bindings: bindings.clone(),
            bound,
        };
        if let Some(names) = self.added.get(&key) {
            return Ok(names.clone());
        }

        let prelude_structs = (self.prelude_items.iter())
            .filter_map(|(name, item)| match item {
                Item::Type(ty) => Some((ty, name.clone())),
                Item::Constant(_) | Item::Override(_) | Item::Global(_) | Item::Function(_) => None,
            })
            .collect();
        let (stubs, bound_by_stubs) = stubs_of(&self.composed, &key.bound, prelude_structs)?;
        // The aliases, the prelude and the stubs come after the part, so it keeps its own line
        // numbers.
        let aliases = aliases_wgsl(bindings)?;
        let source = format!("{body}\n{aliases}{}\n{stubs}", self.prelude_wgsl);
        let (part, _) = parse_validated_wgsl(&source, "the part")?;
        verify_declares_no_interface(&part, "the part", self.prelude_items.items())?;

        let bound: HashMap<String, Item> = (self.prelude_items.items().clone().into_iter())
            .chain(key.bound.iter().cloned())
            .chain(bound_by_stubs)
            .collect();
        let prefix = format!("p{}_", self.part_count);
        self.part_count += 1;
        let items = copy_items(
            &part,
            &mut self.composed,
            &bound,
            &prefix,
            MemberNames::Kept,
        )?;
        let names = PartNames { items, prefix };
        let holds_state = (names.items.values()).any(|item| matches!(item, Item::Global(_)));
        if !holds_state {
            self.added.insert(key, names.clone());
        }
        Ok(names)
    }

    /// The module composed so far: the prelude and the parts, each part's items named apart.
    pub(crate) fn module(&self) -> &Module {
        &self.composed
    }

    /// The names and WGSL types of `function`'s arguments and the WGSL type of its result, as
    /// `part`, the part declaring it, wrote them, and the 1-based line it is declared on in its
    /// WGSL, `part_wgsl`, when known. An internal error on an argument its copy did not name.
    pub fn signature(
        &self,
        PartFunction(function): PartFunction,
        part: &PartNames,
        part_wgsl: &str,
    ) -> Result<FunctionSignature> {
        let types = &self.composed.types;
        let declared = &self.composed.functions[function];
        let line = line_of(self.composed.functions.get_span(function), part_wgsl);
        let arguments = (declared.arguments.iter())
            .map(|argument| {
                let name = (argument.name.as_deref())
                    .and_then(|name| part.written_name_of(name))
                    .internal_context("a copied argument not named after its part's")?;
                Ok(SignatureArgument {
                    name: name.to_owned(),
                    wgsl_type: types.type_to_string(argument.ty),
                })
            })
            .collect::<Result<_>>()?;
        Ok(FunctionSignature {
            arguments,
            result: (declared.result.as_ref()).map(|result| types.type_to_string(result.ty)),
            line,
        })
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
                let struct_name = names.get(&NameKey::Type(handle))?.clone();
                let name = names.get(&NameKey::StructMember(handle, index))?.clone();
                Some((
                    declared,
                    WrittenMember {
                        struct_name,
                        index,
                        name,
                    },
                ))
            })
            .collect();
        Ok(ComposedShader {
            wgsl: naga_module_to_wgsl(&module).internal_context("writing the composed shader")?,
            names: ShaderNames { bindings, members },
        })
    }
}

/// The WGSL naming, as `bindings` binds them, each ValueType family ([`family_aliases_wgsl`]) in
/// its dimension, and each generic parameter: `alias T = f32;` for a `T` bound to a `Number`, the
/// WGSL type of its ValueType in the encoding a shader works on it in
/// (`slots::working_shader_encoding`, a colour linear and premultiplied).
pub(crate) fn aliases_wgsl(bindings: &GenericBindings) -> Result<String> {
    let mut aliases =
        (bindings.dimension.map(family_aliases_wgsl).transpose()?).unwrap_or_default();
    for (name, value_type) in &bindings.parameters {
        let leaf =
            GenericBound::Interpolable.bound_leaf(&LeafType::single(*value_type), *value_type)?;
        let wgsl_type = wgsl_type_of(&working_shader_encoding(&leaf)?)?;
        aliases += &format!("alias {name} = {wgsl_type};\n");
    }
    Ok(aliases)
}

/// The WGSL declaring each ValueType family (`slots::ValueTypeFamily`) an alias of the WGSL type
/// its member in `dimension` is held as in a shader: `alias Position = vec2<f32>;` in 2D. Code
/// written against the dimension names them; naga resolves them, so they declare no item
/// (`317-Dimension Generic.md`).
pub fn family_aliases_wgsl(dimension: Dimension) -> Result<String> {
    (ValueTypeFamily::iter())
        .map(|family| {
            let wgsl_type = wgsl_type_of(&family.shader_encoding(dimension))?;
            Ok(format!("alias {family} = {wgsl_type};\n"))
        })
        .collect()
}

/// A composed shader's WGSL, and the names it gives the prelude's bindings and structs' members,
/// which a pass dispatching it names its pins by: naga's writer renames some (a trailing digit, a
/// builtin's name), so they are read from it, never predicted (`273-WGSL Composer.md`).
pub struct ComposedShader {
    pub wgsl: String,
    names: ShaderNames,
}

/// The names a shader gives the prelude's bindings and structs' members, which a pass dispatching
/// it names its pins by.
#[derive(Clone, Debug)]
pub struct ShaderNames {
    /// By the name the prelude declares each with; those compacted away are left out.
    bindings: HashMap<String, String>,
    /// By the prelude's names of the struct and the member.
    members: HashMap<(String, String), WrittenMember>,
}

#[derive(Clone, Debug)]
struct WrittenMember {
    struct_name: String,
    index: u32,
    name: String,
}

impl ComposedShader {
    /// The name the shader gives the prelude's binding `name`: an error once compacted away.
    pub fn binding(&self, name: &str) -> Result<&str> {
        self.names.binding(name)
    }

    /// The name the shader gives the member `member` of the prelude's struct `struct_name`.
    pub fn member(&self, struct_name: &str, member: &str) -> Result<&str> {
        self.names.member(struct_name, member)
    }

    pub fn names(&self) -> &ShaderNames {
        &self.names
    }

    /// Copies its items into `target`, a module of foreign code calling them, each named
    /// `<prefix><name>`, its bindings moved to the group `group`, numbered from `first_binding`
    /// on: a shader composed apart, linked into code that does not know it.
    pub(crate) fn link_into(
        &self,
        target: &mut Module,
        prefix: &str,
        group: u32,
        first_binding: u32,
    ) -> Result<LinkedShader> {
        let module = parse_str(&self.wgsl).map_err(|error| {
            internal_error!(
                "the composed shader does not parse again: {}",
                error.emit_to_string(&self.wgsl)
            )
        })?;
        let items = copy_items(
            &module,
            target,
            &HashMap::new(),
            prefix,
            MemberNames::Prefixed,
        )?;
        let mut copied: Vec<Handle<naga::GlobalVariable>> = (items.values())
            .filter_map(|item| match item {
                Item::Global(handle) => Some(*handle),
                Item::Type(_) | Item::Constant(_) | Item::Override(_) | Item::Function(_) => None,
            })
            .collect();
        // The order is arbitrary: only the numbers being apart matters.
        copied.sort_by_key(|handle| handle.index());
        let mut next_binding = first_binding;
        for handle in copied {
            if let Some(binding) = &mut target.global_variables[handle].binding {
                *binding = naga::ResourceBinding {
                    group,
                    binding: next_binding,
                };
                next_binding += 1;
            }
        }
        Ok(LinkedShader {
            prefix: prefix.to_owned(),
            items,
            binding_count: next_binding - first_binding,
            names: self.names.clone(),
        })
    }
}

/// `foreign`, a whole shader written apart - an ISF's, a Shadertoy's - with every call of a stub
/// it declares made a call of a function of a shader composed apart: each of `composed` with the
/// functions it implements, as (the stub's name, the function's name in it). Each composed shader
/// is linked first ([`ComposedShader::link_into`]), its bindings moved to `group`, which
/// `foreign` must leave free, so every function `foreign` calls is declared before it, as naga
/// requires; `foreign`'s own items and entry points keep their names. A stub `foreign` does not
/// declare is skipped: its code no longer calls it.
pub(crate) fn link_foreign_shader(
    foreign: &Module,
    composed: &[(&ComposedShader, Vec<(String, String)>)],
    group: u32,
) -> Result<(Module, Vec<LinkedShader>)> {
    let mut linked_module = Module::default();
    let mut linked = Vec::with_capacity(composed.len());
    let mut bound = HashMap::new();
    let mut next_binding = 0;
    for (index, (shader, implemented)) in composed.iter().enumerate() {
        let shader = shader.link_into(
            &mut linked_module,
            &format!("composed{index}_"),
            group,
            next_binding,
        )?;
        next_binding += shader.binding_count();
        for (stub, function) in implemented {
            bound.insert(stub.clone(), Item::Function(shader.function(function)?));
        }
        linked.push(shader);
    }
    copy::copy_shader(foreign, &mut linked_module, &bound, "")?;
    Ok((linked_module, linked))
}

/// A [`ComposedShader`] linked into foreign code ([`ComposedShader::link_into`]).
pub(crate) struct LinkedShader {
    prefix: String,
    /// By the name the composed shader wrote each with.
    items: HashMap<String, Item>,
    binding_count: u32,
    /// As the composed shader named them.
    names: ShaderNames,
}

impl LinkedShader {
    /// Its function the composed shader wrote `name`.
    pub(crate) fn function(&self, name: &str) -> Result<Handle<Function>> {
        match self.items.get(name) {
            Some(Item::Function(function)) => Ok(*function),
            _ => Err(internal_error!(
                "the linked shader declares no function `{name}`"
            )),
        }
    }

    pub(crate) fn binding_count(&self) -> u32 {
        self.binding_count
    }

    /// The names `module`, the module it was linked into, is written with give the prelude's
    /// bindings and members.
    pub(crate) fn names_in(&self, module: &Module) -> ShaderNames {
        let names = names_written(module);
        let prefixed = |name: &str| format!("{}{name}", self.prefix);
        let bindings = (self.names.bindings.iter())
            .filter_map(|(declared, composed)| {
                let (handle, _) = (module.global_variables.iter()).find(|(_, global)| {
                    global.name.as_deref() == Some(prefixed(composed).as_str())
                })?;
                Some((
                    declared.clone(),
                    names.get(&NameKey::GlobalVariable(handle))?.clone(),
                ))
            })
            .collect();
        let members = (self.names.members.iter())
            .filter_map(|(declared, member)| {
                let (handle, _) = (module.types.iter()).find(|(_, ty)| {
                    ty.name.as_deref() == Some(prefixed(&member.struct_name).as_str())
                })?;
                Some((
                    declared.clone(),
                    WrittenMember {
                        struct_name: names.get(&NameKey::Type(handle))?.clone(),
                        index: member.index,
                        name: names
                            .get(&NameKey::StructMember(handle, member.index))?
                            .clone(),
                    },
                ))
            })
            .collect();
        ShaderNames { bindings, members }
    }
}

impl ShaderNames {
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
        .map(|member| member.name.as_str())
        .with_internal_context(|| {
            format!("the composed shader has no member `{member}` of `{struct_name}`")
        })
    }
}

/// A part's own items, by the name the part wrote.
#[derive(Clone, Debug)]
pub struct PartNames {
    items: HashMap<String, Item>,
    /// What copying it prefixed every name it declares with.
    prefix: String,
}

/// What [`WgslComposer::signature`] reads of a function.
pub struct FunctionSignature {
    pub arguments: Vec<SignatureArgument>,
    pub result: Option<String>,
    pub line: Option<usize>,
}

/// An argument of a function, as [`WgslComposer::signature`] reads it.
pub struct SignatureArgument {
    /// As its part wrote it.
    pub name: String,
    /// `vec2<f32>`, as naga writes it.
    pub wgsl_type: String,
}

/// A function of a part already added, which a later part may call
/// ([`WgslComposer::add_part`]).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct PartFunction(Handle<Function>);

impl PartFunction {
    /// The function in the module composed ([`WgslComposer::module`]).
    pub(crate) fn handle(self) -> Handle<Function> {
        self.0
    }
}

/// An item of a part already added which a later part may name ([`WgslComposer::add_part`]): a
/// function, or a constant.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct PartItem(Item);

impl From<PartFunction> for PartItem {
    fn from(PartFunction(function): PartFunction) -> Self {
        Self(Item::Function(function))
    }
}

/// The 1-based line `span` starts on in `part_wgsl`, the code a part was given as; `None` for a
/// span naga does not know.
pub(crate) fn line_of(span: naga::Span, part_wgsl: &str) -> Option<usize> {
    (span.to_range())
        .and_then(|range| part_wgsl.get(..range.start))
        .map(|before| before.matches('\n').count() + 1)
}

impl PartNames {
    /// The name the part wrote, which its copy gives `copied` - an argument's, a local's.
    pub(crate) fn written_name_of<'a>(&self, copied: &'a str) -> Option<&'a str> {
        copied.strip_prefix(&self.prefix)
    }

    /// The name the part wrote the type `ty` under; `None` for a type it does not declare (a
    /// `vec2f`).
    pub(crate) fn written_type_name(&self, ty: Handle<naga::Type>) -> Option<&str> {
        self.items.iter().find_map(|(name, item)| match item {
            Item::Type(declared) if *declared == ty => Some(name.as_str()),
            Item::Type(_)
            | Item::Constant(_)
            | Item::Override(_)
            | Item::Global(_)
            | Item::Function(_) => None,
        })
    }

    pub fn function(&self, name: &str) -> Result<PartFunction> {
        match self.item(name)? {
            Item::Function(function) => Ok(PartFunction(function)),
            Item::Type(_) | Item::Constant(_) | Item::Override(_) | Item::Global(_) => {
                Err(internal_error!("the part's `{name}` is not a function"))
            }
        }
    }

    /// Its function or constant `name`, which a later part may name ([`PartItem`]).
    pub fn bindable_item(&self, name: &str) -> Result<PartItem> {
        match self.item(name)? {
            item @ (Item::Function(_) | Item::Constant(_)) => Ok(PartItem(item)),
            Item::Type(_) | Item::Override(_) | Item::Global(_) => Err(internal_error!(
                "the part's `{name}` is neither a function nor a constant"
            )),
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

/// `parsed`, the source of `what` parsed with what `bound` names, declares no part of the
/// shader's interface of its own.
fn verify_declares_no_interface(
    parsed: &Module,
    what: &str,
    bound: &HashMap<String, Item>,
) -> Result<()> {
    if let Some(entry_point) = parsed.entry_points.first() {
        return Err(
            user_error!("{what} declares the entry point `{}`", entry_point.name)
                .fix("remove it: the shader's entry point is generated"),
        );
    }
    let own_binding = parsed.global_variables.iter().find_map(|(_, global)| {
        let name = global.name.as_deref()?;
        (global.binding.is_some() && !bound.contains_key(name)).then_some(name)
    });
    if let Some(name) = own_binding {
        return Err(user_error!("{what} declares the binding `{name}`")
            .fix("declare no `@group` or `@binding`: the shader's bindings are generated"));
    }
    let own_override = parsed.overrides.iter().find_map(|(_, item)| {
        let name = item.name.as_deref()?;
        (!bound.contains_key(name)).then_some(name)
    });
    if let Some(name) = own_override {
        return Err(user_error!("{what} declares the override `{name}`")
            .fix("make it a `const`: the shader's overrides are generated"));
    }
    if parsed.diagnostic_filter_leaf.is_some() {
        return Err(
            user_error!("{what} declares a module-wide `diagnostic` directive")
                .fix("put it on the function it is for, as an attribute"),
        );
    }
    Ok(())
}
