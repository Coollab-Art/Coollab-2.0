//! A fragment stage's reflected `@location` outputs, as the color attachments a
//! pass must feed - the fragment-side sibling of `vertex_attributes`. The shader
//! is the source of truth: a caller names the output it is targeting and the
//! slot follows from the shader's declared location, so declaration order at the
//! call site stops mattering. See `147-Color Attachments by Name.md`.

use super::reflect::{FragmentOutput, reflect_fragment_outputs};
use utils::{Result, list_by_similarity};

/// A fragment stage's `@location` outputs, in location order. Outputs are
/// addressed by index into this set, so a caller resolves a name once
/// (`resolve`) and keeps the index - which is why the type is crate-private:
/// every index method trusts its argument to have come from `resolve` on *this*
/// set, an invariant only a caller inside the crate is in a position to keep.
#[derive(Debug, Clone)]
pub(crate) struct ColorOutputs(Vec<FragmentOutput>);

impl ColorOutputs {
    pub fn reflect(module: &naga::Module) -> Result<Self> {
        Ok(Self(reflect_fragment_outputs(module)?))
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// The index of the output `name` refers to.
    ///
    /// A single *unnamed* output accepts any name: the language gives it none to
    /// match against, and with one slot there is no ordering to get wrong, so the
    /// caller's name is a free label for the resulting output pin. See
    /// `147-Color Attachments by Name.md` for why that hybrid is sound.
    pub fn resolve(&self, name: &str) -> Result<usize> {
        match self.0.as_slice() {
            [] => Err(
                "the fragment shader declares no color output, so this pass has no color target to feed - it can only render depth"
                    .into(),
            ),
            [FragmentOutput { name: None, .. }] => Ok(0),
            outputs => outputs
                .iter()
                .position(|output| output.name.as_deref() == Some(name))
                .ok_or_else(|| {
                    format!(
                        "the fragment shader declares no '{name}' output. It declares: {}",
                        list_by_similarity(name, self.declared_names())
                    )
                    .into()
                }),
        }
    }

    pub fn location(&self, index: usize) -> u32 {
        self.0[index].location
    }

    /// The shader's name for the output, or `None` for an unnamed one - the
    /// caller's label stands in there.
    pub fn name(&self, index: usize) -> Option<&str> {
        self.0[index].name.as_deref()
    }

    fn declared_names(&self) -> impl Iterator<Item = &str> {
        self.0.iter().filter_map(|output| output.name.as_deref())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn outputs(wgsl: &str) -> ColorOutputs {
        ColorOutputs::reflect(&naga::front::wgsl::parse_str(wgsl).unwrap()).unwrap()
    }

    const GBUFFER: &str = r"
struct GBufferOutput {
    @location(1) normal: vec4f,
    @location(0) albedo: vec4f,
};
@fragment
fn main() -> GBufferOutput {
    var out: GBufferOutput;
    out.albedo = vec4f(1.0);
    out.normal = vec4f(0.0);
    return out;
}
";

    /// A struct's members are reflected in location order, not declaration order.
    #[test]
    fn struct_members_resolve_to_their_declared_location() {
        let outputs = outputs(GBUFFER);
        assert_eq!(outputs.len(), 2);
        let albedo = outputs.resolve("albedo").unwrap();
        let normal = outputs.resolve("normal").unwrap();
        assert_eq!(outputs.location(albedo), 0);
        assert_eq!(outputs.location(normal), 1);
    }

    #[test]
    fn an_unknown_name_errors_and_lists_the_declared_ones() {
        let error = outputs(GBUFFER).resolve("albedo_metallic").unwrap_err();
        let message = error.to_string();
        assert!(message.contains("albedo"));
        assert!(message.contains("normal"));
    }

    /// An inline result has no name to match, so any label reaches it.
    #[test]
    fn a_single_unnamed_output_accepts_any_name() {
        let outputs = outputs(
            r"
@fragment
fn main() -> @location(0) vec4f {
    return vec4f(1.0);
}
",
        );
        assert_eq!(outputs.resolve("color").unwrap(), 0);
        assert_eq!(outputs.resolve("out").unwrap(), 0);
        assert_eq!(outputs.name(0), None);
    }

    /// A depth-only shader writes no color, and says so rather than reporting an
    /// unknown name.
    #[test]
    fn a_shader_with_no_output_errors_on_any_name() {
        let outputs = outputs(
            r"
@fragment
fn main() {}
",
        );
        assert_eq!(outputs.len(), 0);
        assert!(outputs.resolve("color").is_err());
    }

    /// `@builtin(frag_depth)` is not a color attachment.
    #[test]
    fn a_builtin_output_is_not_a_color_target() {
        let outputs = outputs(
            r"
struct Out {
    @location(0) color: vec4f,
    @builtin(frag_depth) depth: f32,
};
@fragment
fn main() -> Out {
    var out: Out;
    out.color = vec4f(1.0);
    out.depth = 0.5;
    return out;
}
",
        );
        assert_eq!(outputs.len(), 1);
        assert_eq!(outputs.name(0), Some("color"));
    }
}
