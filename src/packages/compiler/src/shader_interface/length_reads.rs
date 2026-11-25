//! Which storage arrays a shader reads the `arrayLength` of: an empty buffer is bound over one
//! element's room, since WGSL has no empty array, so such a shader would count one element.

use naga::Handle;
use naga::ir::Expression;
use std::collections::BTreeSet;

/// The globals whose `arrayLength` some function of `module` reads. A length read through a
/// pointer it can't trace to a global - passed down to a function - stands for every global, so
/// an empty buffer is never bound where its length is read.
pub(crate) fn globals_whose_length_is_read(
    module: &naga::Module,
) -> BTreeSet<Handle<naga::GlobalVariable>> {
    let functions = (module.functions.iter().map(|(_, function)| function))
        .chain(module.entry_points.iter().map(|entry| &entry.function));
    let mut read = BTreeSet::new();
    for function in functions {
        for (_, expression) in function.expressions.iter() {
            let Expression::ArrayLength(array) = expression else {
                continue;
            };
            match global_of(function, *array) {
                Some(global) => {
                    read.insert(global);
                }
                None => {
                    return module
                        .global_variables
                        .iter()
                        .map(|(handle, _)| handle)
                        .collect();
                }
            }
        }
    }
    read
}

/// The global `pointer` points into: itself, or the global an access into it starts from.
fn global_of(
    function: &naga::Function,
    mut pointer: Handle<Expression>,
) -> Option<Handle<naga::GlobalVariable>> {
    loop {
        match function.expressions[pointer] {
            Expression::GlobalVariable(global) => return Some(global),
            Expression::Access { base, .. } | Expression::AccessIndex { base, .. } => {
                pointer = base;
            }
            _ => return None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read_by(wgsl: &str) -> Vec<String> {
        let module = naga::front::wgsl::parse_str(wgsl).unwrap();
        globals_whose_length_is_read(&module)
            .into_iter()
            .map(|global| module.global_variables[global].name.clone().unwrap())
            .collect()
    }

    /// Read in a helper function too, and only for the arrays it is read of.
    #[test]
    fn the_arrays_whose_length_is_read_are_found() {
        let read = read_by(
            r"
@group(0) @binding(0) var<storage, read> counted: array<f32>;
@group(0) @binding(1) var<storage, read> indexed: array<f32>;
@group(0) @binding(2) var<storage, read_write> written: array<f32>;

fn length_of_written() -> u32 { return arrayLength(&written); }

@compute @workgroup_size(1)
fn main() {
    written[0] = indexed[0] + f32(arrayLength(&counted) + length_of_written());
}
",
        );
        assert_eq!(read, ["counted", "written"]);
    }
}
