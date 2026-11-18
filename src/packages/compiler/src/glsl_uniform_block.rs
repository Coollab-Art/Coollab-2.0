//! What a GLSL importer (ISF, Shadertoy) declares in the uniform block it
//! emits, and the builtins they share: each names them its own way (`TIME`,
//! `iTime`), but declares them here, so the scenes sharing an id scope share
//! their variables whichever format they are.

use crate::convert_to_if_needed;
use crate::ir::{DtnConvertTimeToFloat, DtnVariable, IrGraph, UniformProducers};
use crate::pin::{IntoOutputPin, OutputPin};
use crate::uniform_field::{authoring_data_type_of, glsl_type_of};
use runtime::operations::prelude::*;
use slots::prelude::*;
use slots::{Encoding, FloatWidth, IntWidth};
use utils::{OptionExt, Result, blank_comments, contains_keyword};
use variables::prelude::*;

/// A builtin a shader reads, whatever its format calls it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuiltinUniform {
    Time,
    TimeDelta,
    FrameRate,
    FrameIndex,
    Date,
}

/// The fields of a uniform block, as GLSL declarations, and the producer
/// feeding each.
#[derive(Default)]
pub struct GlslUniformBlock {
    /// One `{type} {name};` line per field.
    pub declarations: String,
    pub producers: UniformProducers,
}

impl GlslUniformBlock {
    pub fn new() -> Self {
        Self::default()
    }

    /// Declares the field `name` and records `producer` feeding it, through an
    /// explicit `DtnConvertTo` when its type is not the authoring type
    /// `encoding` is fed by (a `FrameIndex` feeding an `int`).
    pub fn add_field(
        &mut self,
        graph: &mut IrGraph,
        encoding: Encoding,
        name: &str,
        producer: impl IntoOutputPin,
    ) -> Result<()> {
        self.declarations += &format!("{} {name};\n", glsl_type_of(encoding)?);
        let producer = convert_to_if_needed(graph, producer, authoring_data_type_of(encoding))?;
        self.producers.push((name.to_owned(), producer));
        Ok(())
    }

    /// A field for each of `builtins`, named as the format names it, that
    /// `code` reads (`reads_builtin`): only those, since a field fed by the
    /// time re-renders the shader every frame. `id_scope` scopes the
    /// variables they read. `current_date` must be `Some` when `code` reads
    /// a date builtin.
    pub fn add_builtins(
        &mut self,
        graph: &mut IrGraph,
        code: &str,
        builtins: &[(BuiltinUniform, &str)],
        id_scope: &str,
        current_date: Option<OutputPin<DtyDate>>,
    ) -> Result<()> {
        // Made on first need, and shared by every field derived from it.
        let mut time: Option<OutputPin<DtyTime>> = None;
        for &(builtin, name) in builtins {
            if !reads_builtin(code, name) {
                continue;
            }
            let mut time_component = |graph: &mut IrGraph, component: TimeComponent| {
                let time = *time.get_or_insert_with(|| time_variable(graph, id_scope));
                let mut convert = DtnConvertTimeToFloat::new(component, TimeUnit::Seconds);
                convert.time.connect(time);
                graph.add_node(convert).into_output_pin()
            };
            let (encoding, producer) = match builtin {
                BuiltinUniform::Time => (
                    Encoding::Number(FloatWidth::F32),
                    time_component(graph, TimeComponent::Time),
                ),
                BuiltinUniform::TimeDelta => (
                    Encoding::Number(FloatWidth::F32),
                    time_component(graph, TimeComponent::DeltaTime),
                ),
                // TODO(Time) FrameRate is parked as a stopgap TimeComponent; a
                // focused Time pass should give it its own derived-value node.
                BuiltinUniform::FrameRate => (
                    Encoding::Number(FloatWidth::F32),
                    time_component(graph, TimeComponent::FrameRate),
                ),
                BuiltinUniform::FrameIndex => (
                    Encoding::Integer(IntWidth::I32),
                    frame_index_variable(graph, id_scope).into_output_pin(),
                ),
                BuiltinUniform::Date => (
                    Encoding::Vector4(FloatWidth::F32),
                    current_date
                        .with_internal_context(|| {
                            format!("the code reads {name}, but its unit declares no current date")
                        })?
                        .into_output_pin(),
                ),
            };
            self.add_field(graph, encoding, name, producer)?;
        }
        Ok(())
    }
}

/// Whether `code` reads the builtin `name`, comments aside, as
/// `add_builtins` detects it.
pub fn reads_builtin(code: &str, name: &str) -> bool {
    contains_keyword(&blank_comments(code), name)
}

fn time_variable(graph: &mut IrGraph, id_scope: &str) -> OutputPin<DtyTime> {
    graph.add_node(DtnVariable::<DtyTime>::new(
        VariableId::stable("Time", id_scope, "TIME"),
        NamedVariable {
            name: "Time".to_owned(),
            value: ValueWithMetadata::Time(TimeValue::ZERO, TimeMetadata::default()),
        },
    ))
}

fn frame_index_variable(graph: &mut IrGraph, id_scope: &str) -> OutputPin<DtyFrameIndex> {
    graph.add_node(DtnVariable::<DtyFrameIndex>::new(
        VariableId::stable("FrameIndex", id_scope, "FRAMEINDEX"),
        NamedVariable {
            name: "Frame Index".to_owned(),
            value: ValueWithMetadata::FrameIndex(
                FrameIndexValue::ZERO,
                FrameIndexMetadata::default(),
            ),
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ISF_NAMES: &[(BuiltinUniform, &str)] = &[
        (BuiltinUniform::Time, "TIME"),
        (BuiltinUniform::TimeDelta, "TIMEDELTA"),
        (BuiltinUniform::FrameIndex, "FRAMEINDEX"),
    ];

    fn fields_read_by(code: &str) -> Vec<String> {
        let mut block = GlslUniformBlock::new();
        block
            .add_builtins(&mut IrGraph::new(), code, ISF_NAMES, "scope", None)
            .unwrap();
        block.producers.into_iter().map(|(name, _)| name).collect()
    }

    /// A builtin whose name contains another's declares only itself: a
    /// field fed by the time re-renders the shader every frame.
    #[test]
    fn only_the_builtins_the_code_reads_get_a_field() {
        assert_eq!(fields_read_by("float x = TIMEDELTA;"), ["TIMEDELTA"]);
        assert_eq!(
            fields_read_by("float x = TIME + TIMEDELTA;"),
            ["TIME", "TIMEDELTA"]
        );
        assert!(fields_read_by("void main() {}").is_empty());
    }

    /// A builtin named only in a comment is not read: the interface scan
    /// declaring a role must agree with the block reading it.
    #[test]
    fn a_builtin_named_in_a_comment_is_not_read() {
        assert!(fields_read_by("// TIME").is_empty());
        assert!(fields_read_by("/* TIME */ void main() {}").is_empty());
        assert!(!reads_builtin("float x; // DATE", "DATE"));
        assert!(reads_builtin("vec4 d = DATE; // now", "DATE"));
    }
}
