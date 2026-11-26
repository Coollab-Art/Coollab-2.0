//! One shader composed of WGSL parts written apart, whose names would collide: two parts each
//! declaring `struct In` and `fn force`. Each part is renamed apart in naga IR and imported into
//! one module; an entry point, written against the names the shader is written with
//! ([`WrittenNames`]), then calls them. Parts share a prelude, declared once in the shader. See
//! `273-WGSL Composer.md`.

mod import;
#[cfg(test)]
mod tests;

use glsl_utils::{naga_module_to_wgsl, validator};
use import::{Item, PreludeItems, import_part};
use naga::compact::{KeepUnused, compact};
use naga::front::wgsl::parse_str;
use naga::keywords::wgsl::{BUILTIN_IDENTIFIER_SET, RESERVED_SET};
use naga::proc::{CaseInsensitiveKeywordSet, NameKey, Namer};
use naga::valid::ModuleInfo;
use naga::{FastHashMap, Module, TypeInner};
use std::collections::HashMap;
use utils::{OptionExt, Result, ResultExt, internal_error, user_error};

pub struct WgslComposer {
    prelude_wgsl: String,
    prelude_items: PreludeItems,
    composed: Module,
    part_count: usize,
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
        })
    }

    /// A part may use the prelude's items, not another part's, and declares no binding, override
    /// or entry point: the shader's interface is the prelude's and the entry point's. Its errors
    /// name its own lines: the prelude is parsed after it.
    pub fn add_part(&mut self, part_wgsl: &str) -> Result<PartNames> {
        let source = format!("{part_wgsl}\n{}", self.prelude_wgsl);
        let (part, _) = parse_validated_wgsl(&source, "the part")?;
        verify_declares_no_interface(&part, &self.prelude_items)?;

        let prefix = format!("p{}_", self.part_count);
        self.part_count += 1;
        let items = import_part(&part, &mut self.composed, &self.prelude_items, &prefix)?;
        Ok(PartNames { items })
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
pub struct PartNames {
    items: HashMap<String, Item>,
}

impl PartNames {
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

/// `source` parsed and validated: its errors are user errors, naga's report showing `source`'s
/// lines. The gate every WGSL module passes before reaching wgpu, whose own naga would panic on
/// some of what [`validator`] refuses.
pub(crate) fn parse_validated_wgsl(source: &str, what: &str) -> Result<(Module, ModuleInfo)> {
    let does_not_compile = |report: String| user_error!("{what} does not compile:\n{report}");
    let module =
        parse_str(source).map_err(|error| does_not_compile(error.emit_to_string(source)))?;
    let info = validator()
        .validate(&module)
        .map_err(|error| does_not_compile(error.emit_to_string(source)))?;
    Ok((module, info))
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
