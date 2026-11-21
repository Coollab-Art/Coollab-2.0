//! One shader composed of WGSL parts written apart, whose names would collide: two parts each
//! declaring `struct In` and `fn force`. Each part is renamed apart in naga IR and imported into
//! one module; an entry point, written against the names the shader is written with
//! ([`WrittenNames`]), then calls them. Parts share a prelude, declared once in the shader. See
//! `273-WGSL Composer.md`.

mod import;
#[cfg(test)]
mod tests;

pub use import::Item;
use import::{PreludeItems, import_part};
use naga::compact::{KeepUnused, compact};
use naga::front::wgsl::parse_str;
use naga::keywords::wgsl::{BUILTIN_IDENTIFIER_SET, RESERVED_SET};
use naga::proc::{CaseInsensitiveKeywordSet, NameKey, Namer};
use naga::{FastHashMap, Module, TypeInner};
use std::collections::HashMap;
use utils::{OptionExt, Result, ResultExt, internal_error, user_error};

use glsl_utils::{naga_module_to_wgsl, validator};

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
        if parse_str(&format!("fn before_the_prelude() {{}}\n{prelude_wgsl}")).is_err() {
            return Err(internal_error!(
                "the prelude declares a directive, which no part could come before"
            ));
        }
        let prelude_items = PreludeItems::of(&composed);
        if let Some(name) = prelude_items.names().find(|name| is_part_prefixed(name)) {
            return Err(internal_error!(
                "the prelude's `{name}` could collide with a part's renamed item"
            ));
        }
        Ok(Self {
            prelude_wgsl: prelude_wgsl.to_owned(),
            prelude_items,
            composed,
            part_count: 0,
        })
    }

    /// A part may use the prelude's items, not another part's, and declares no binding, override
    /// or entry point: the shader's interface is the prelude's and the entry point's. Its errors
    /// name its own lines: the prelude is parsed after it.
    pub fn add_part(&mut self, part_wgsl: &str) -> Result<PartNames> {
        let source = format!("{part_wgsl}\n{}", self.prelude_wgsl);
        let part = parse_str(&source).map_err(|error| {
            user_error!(
                "the part does not compile:\n{}",
                error.emit_to_string(&source)
            )
        })?;
        validator().validate(&part).map_err(|error| {
            user_error!(
                "the part does not compile:\n{}",
                error.emit_to_string(&source)
            )
        })?;
        verify_declares_no_interface(&part, &self.prelude_items)?;

        let prefix = format!("p{}_", self.part_count);
        self.part_count += 1;
        let items = import_part(&part, &mut self.composed, &self.prelude_items, &prefix)?;
        Ok(PartNames { items })
    }

    /// The composed shader's WGSL: the parts and the prelude, then the entry point `entry` writes
    /// against the names they are written with, compacted (items no entry point reaches are
    /// dropped).
    pub fn finish(self, entry: impl FnOnce(&WrittenNames) -> Result<String>) -> Result<String> {
        let parts_wgsl =
            naga_module_to_wgsl(&self.composed).internal_context("writing the composed parts")?;
        let entry_wgsl = entry(&WrittenNames::of(&self.composed, &self.prelude_items))?;
        let source = format!("{parts_wgsl}\n{entry_wgsl}");
        let mut module = parse_str(&source).map_err(|error| {
            internal_error!(
                "the composed shader does not parse: {}",
                error.emit_to_string(&source)
            )
        })?;
        compact(&mut module, KeepUnused::No);
        let composed_wgsl =
            naga_module_to_wgsl(&module).internal_context("writing the composed shader")?;
        verify_bindings_keep_their_names(&module, &composed_wgsl)?;
        Ok(composed_wgsl)
    }
}

/// A part's own items, by the name the part wrote.
pub struct PartNames {
    items: HashMap<String, Item>,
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
        // The arguments naga's WGSL writer resets its namer with (`back/wgsl/writer.rs`), so the
        // names are the ones it writes. A drift fails `finish`, where the entry is parsed.
        let mut names = FastHashMap::default();
        Namer::default().reset(
            module,
            &RESERVED_SET,
            &BUILTIN_IDENTIFIER_SET,
            CaseInsensitiveKeywordSet::empty(),
            &["__", "_naga"],
            &mut names,
        );
        Self {
            module,
            prelude_items,
            names,
        }
    }

    /// The written name of the item `name` the part declares.
    pub fn part_item(&self, part: &PartNames, name: &str) -> Result<&str> {
        let item = part
            .items
            .get(name)
            .with_internal_context(|| format!("the part declares no `{name}`"))?;
        self.item(*item)
    }

    pub fn prelude_item(&self, name: &str) -> Result<&str> {
        let item = self
            .prelude_items
            .item(name)
            .with_internal_context(|| format!("the prelude declares no `{name}`"))?;
        self.item(item)
    }

    /// The written name of the member `member` of the struct `struct_name` the part declares.
    pub fn part_member(&self, part: &PartNames, struct_name: &str, member: &str) -> Result<&str> {
        let item = part
            .items
            .get(struct_name)
            .with_internal_context(|| format!("the part declares no `{struct_name}`"))?;
        self.member(*item, struct_name, member)
    }

    pub fn prelude_member(&self, struct_name: &str, member: &str) -> Result<&str> {
        let item = self
            .prelude_items
            .item(struct_name)
            .with_internal_context(|| format!("the prelude declares no `{struct_name}`"))?;
        self.member(item, struct_name, member)
    }

    fn item(&self, item: Item) -> Result<&str> {
        self.written(item.name_key())
    }

    fn member(&self, item: Item, struct_name: &str, member: &str) -> Result<&str> {
        let Item::Type(ty) = item else {
            return Err(internal_error!("`{struct_name}` is not a struct"));
        };
        let TypeInner::Struct { members, .. } = &self.module.types[ty].inner else {
            return Err(internal_error!("`{struct_name}` is not a struct"));
        };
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

/// A binding is a pass's pin, named after it: naga's writer renaming one (a function's argument
/// or local took its name first) would rename the pin.
fn verify_bindings_keep_their_names(module: &Module, composed_wgsl: &str) -> Result<()> {
    let written = parse_str(composed_wgsl).internal_context("reading the composed shader back")?;
    for (_, global) in module.global_variables.iter() {
        let (Some(_), Some(name)) = (&global.binding, &global.name) else {
            continue;
        };
        let kept = written
            .global_variables
            .iter()
            .any(|(_, written)| written.name.as_ref() == Some(name));
        if !kept {
            return Err(internal_error!(
                "the binding `{name}` was renamed when the composed shader was written"
            ));
        }
    }
    Ok(())
}

/// The prefix parts are renamed with, `p<index>_`.
fn is_part_prefixed(name: &str) -> bool {
    name.strip_prefix('p')
        .and_then(|rest| rest.split_once('_'))
        .is_some_and(|(index, _)| {
            !index.is_empty() && index.chars().all(|character| character.is_ascii_digit())
        })
}
