//! One shader composed of WGSL parts written apart, whose names would collide: two rule instances
//! each declaring `struct In` and `fn force`. Each part is renamed apart in naga IR and imported
//! into one module; an entry point written against the final names ([`PartNames::of`]) then calls
//! them. Parts share a prelude, declared once in the shader.

mod import;
#[cfg(test)]
mod tests;

use import::{PreludeItems, import_part};
use naga::Module;
use naga::compact::KeepUnused;
use naga::valid::{Capabilities, ValidationFlags, Validator};
use std::collections::HashSet;
use utils::{Result, ResultExt, internal_error, user_error};

pub struct WgslComposer {
    prelude_wgsl: String,
    prelude: PreludeItems,
    composed: Module,
    part_count: usize,
}

impl WgslComposer {
    /// `prelude_wgsl` declares what parts share (structs, helpers, bindings), and names nothing
    /// [`PartNames::of`] would refuse, since the entry point names its items as written.
    pub fn new(prelude_wgsl: &str) -> Result<Self> {
        let prelude = naga::front::wgsl::parse_str(prelude_wgsl).map_err(|error| {
            internal_error!(
                "the prelude does not parse: {}",
                error.emit_to_string(prelude_wgsl)
            )
        })?;
        let items = PreludeItems::of(&prelude);
        if let Some(name) = items.names().find(|name| !is_kept_by_wgsl_writer(name)) {
            return Err(internal_error!(
                "the prelude's `{name}` would be renamed when the composed shader is written"
            ));
        }
        Ok(Self {
            prelude_wgsl: prelude_wgsl.to_owned(),
            prelude: items,
            composed: prelude,
            part_count: 0,
        })
    }

    /// A part may use the prelude's items, not another part's, and declares no binding and no
    /// entry point. Its errors name its own lines: the prelude is parsed after it.
    pub fn add_part(&mut self, part_wgsl: &str) -> Result<PartNames> {
        let source = format!("{part_wgsl}\n{}", self.prelude_wgsl);
        let part = naga::front::wgsl::parse_str(&source)
            .map_err(|error| user_error!("{}", error.emit_to_string(&source)))?;
        Validator::new(ValidationFlags::all(), Capabilities::all())
            .validate(&part)
            .map_err(|error| user_error!("{}", error.emit_to_string(&source)))?;
        if let Some(entry_point) = part.entry_points.first() {
            return Err(
                user_error!("the part declares the entry point `{}`", entry_point.name)
                    .fix("remove it: the shader's entry point is generated"),
            );
        }

        let prefix = format!("p{}_", self.part_count);
        self.part_count += 1;
        let own_names = import_part(&part, &mut self.composed, &self.prelude, &prefix)?;
        Ok(PartNames { prefix, own_names })
    }

    /// The composed shader's WGSL: the parts and the prelude, then `entry_wgsl`, without what
    /// nothing reachable from an entry point uses.
    pub fn finish(self, entry_wgsl: &str) -> Result<String> {
        let parts_wgsl = glsl_utils::naga_module_to_wgsl(&self.composed)
            .internal_context("writing the composed parts")?;
        let source = format!("{parts_wgsl}\n{entry_wgsl}");
        let mut module = naga::front::wgsl::parse_str(&source).map_err(|error| {
            internal_error!(
                "the composed shader does not parse: {}",
                error.emit_to_string(&source)
            )
        })?;
        naga::compact::compact(&mut module, KeepUnused::No);
        glsl_utils::naga_module_to_wgsl(&module).internal_context("writing the composed shader")
    }
}

/// The names a part's items take in the composed shader.
pub struct PartNames {
    prefix: String,
    own_names: HashSet<String>,
}

impl PartNames {
    /// The final name of the part's item `name`, for the entry point to call. An item the part
    /// does not declare, or one naga's writer would rename (a trailing digit, a `__`), is an
    /// internal error: the entry point is generated.
    pub fn of(&self, name: &str) -> Result<String> {
        if !self.own_names.contains(name) {
            return Err(internal_error!("the part declares no `{name}`"));
        }
        if !is_kept_by_wgsl_writer(name) {
            return Err(internal_error!(
                "`{name}` would be renamed when the composed shader is written"
            ));
        }
        Ok(format!("{}{name}", self.prefix))
    }
}

/// naga's WGSL writer keeps a name unless it ends with a digit or contains `__`; it is then
/// renamed consistently within the shader, but the entry point, written apart, can't follow.
fn is_kept_by_wgsl_writer(name: &str) -> bool {
    !name.ends_with(|character: char| character.is_ascii_digit()) && !name.contains("__")
}
