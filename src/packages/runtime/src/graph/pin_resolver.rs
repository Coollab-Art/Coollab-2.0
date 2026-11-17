use crate::graph::loaded_module::OpDecision;
use crate::prelude::*;
use slots::prelude::{ImageSizeValue, Value, hash_value};
use variables::prelude::{NamedVariable, VariableId, VariableStore};

/// What an operation reads while it executes: the outputs of the ops before
/// it (this pull's transients, the function's roots, the store's published
/// entries the pull found under its keys), the function's constants and the
/// variables it reads, and the arguments it was called with (its
/// parameters). An operation resolves its own typed pins against this via
/// `GpuContext::resolve_*`.
#[derive(Clone, Copy)]
pub struct PinResolver<'a> {
    pub(crate) transients: &'a HashMap<OpIndex, TransientOutputs>,
    pub(crate) root_outputs: &'a [Option<Arc<KeyedOutputs>>],
    /// What the pull decided of each op: its key, what it found of it.
    pub(crate) ops: &'a [OpDecision<'a>],
    pub(crate) constants: &'a [Value],
    /// The key of each of `constants`.
    pub(crate) constant_keys: &'a [Key],
    pub(crate) variables_read: &'a [VariableId],
    /// What the function was called with, as its parameters read it.
    pub(crate) arguments: &'a [CallArgument],
    /// What an `Operand::Variable` reads this pull.
    pub(crate) variables: &'a dyn VariableStore,
    /// What an `Operand::RenderSize` reads this pull.
    pub(crate) render_size: Option<ImageSize>,
}

/// One argument of a call: its key, and its data once something needs it -
/// the call made, or an op deciding the call reading it
/// (`LoadedFunction::parameters_read_while_deciding`).
#[derive(Debug, Clone)]
pub(crate) struct CallArgument {
    pub key: Key,
    pub data: Option<Data>,
}

impl<'a> PinResolver<'a> {
    /// One specific output of a producing operation.
    pub fn operation_output(&self, op: OpIndex, output: usize) -> Result<Data> {
        if let Some(transient) = self.transients.get(&op) {
            return transient.output(op, output).cloned();
        }
        self.kept_outputs(op)?.output(op, output).cloned()
    }

    /// What degrades `op`'s outputs.
    pub(crate) fn operation_warnings(&self, op: OpIndex) -> Result<Vec<Error>> {
        if let Some(transient) = self.transients.get(&op) {
            return Ok(transient.warnings().to_vec());
        }
        Ok(self.kept_outputs(op)?.warnings.clone())
    }

    fn kept_outputs(&self, op: OpIndex) -> Result<&'a Arc<KeyedOutputs>> {
        kept_outputs(op, self.ops, self.root_outputs).with_internal_context(|| {
            format!("operation {op:?} has no output this pull (operand order invariant violated)")
        })
    }

    fn variable_read(&self, index: VariableIndex) -> Result<&VariableId> {
        self.variables_read
            .get(index.0)
            .with_internal_context(|| format!("variable {index:?} out of range"))
    }

    /// The argument the call passes for the parameter `parameter`.
    pub fn argument(&self, parameter: usize) -> Result<&Data> {
        self.arguments
            .get(parameter)
            .with_internal_context(|| format!("no argument for the parameter {parameter}"))?
            .data
            .as_ref()
            .with_internal_context(|| {
                format!("the parameter {parameter} is read while the call is decided, which knows only its key")
            })
    }

    pub fn argument_key(&self, parameter: usize) -> Result<Key> {
        self.arguments
            .get(parameter)
            .map(|argument| argument.key)
            .with_internal_context(|| format!("no argument for the parameter {parameter}"))
    }

    /// The key of what feeds a pin this pull: the producing op's, or that of
    /// the value entering, which is its value's - a constant and a variable
    /// holding the same value key the same, which is what lets a cache serve
    /// both.
    pub fn input_key(&self, from: Operand) -> Result<Key> {
        match from {
            Operand::Op { op, .. } => self
                .ops
                .get(op.0)
                .and_then(|pulled| pulled.status.key())
                .with_internal_context(|| {
                    format!("operation {op:?} has no key (operand order invariant violated)")
                }),
            Operand::Constant(index) => self
                .constant_keys
                .get(index.0)
                .copied()
                .with_internal_context(|| format!("constant {index:?} out of range")),
            Operand::Variable(index) => variable_key(self.variables, self.variable_read(index)?),
            Operand::RenderSize => render_size_key(self.render_size),
            Operand::Parameter(parameter) => self.argument_key(parameter),
        }
    }

    /// What feeds a pin, with its key (`input_key`).
    pub fn resolve_keyed(&self, from: Operand) -> Result<KeyedData> {
        Ok(KeyedData {
            key: self.input_key(from)?,
            data: self.resolve_data(from)?,
        })
    }

    /// Resolve a pin to its current `Data`: a producing op's output, a
    /// constant, a variable's current value, the render size, or a value this
    /// unit was called with. Needs no GPU state. Prefer `resolve`, or
    /// `GpuContext::resolve` in an op, which also check the pin's type.
    pub fn resolve_data(&self, from: Operand) -> Result<Data> {
        match from {
            Operand::Op { op, output } => self.operation_output(op, output),
            Operand::Constant(index) => self
                .constants
                .get(index.0)
                .map(|value| Data::Value(value.clone()))
                .with_internal_context(|| format!("constant {index:?} out of range")),
            Operand::Variable(index) => Ok(Data::Value(
                variable(self.variables, self.variable_read(index)?)?
                    .value
                    .to_value(),
            )),
            Operand::RenderSize => Ok(Data::Value(Value::ImageSize(ImageSizeValue(
                render_size_of_image_graph(self.render_size)?,
            )))),
            // A value this unit was called with - a transition's progress,
            // say. The caller supplies it per invocation.
            Operand::Parameter(parameter) => Ok(self.argument(parameter)?.clone()),
        }
    }

    /// Resolve a typed pin to its Rust payload. The compiler guarantees pin
    /// types, so a mismatch is a compiler bug; the executor's context adds the
    /// operation's label.
    #[track_caller]
    pub fn resolve<T: PinType>(&self, pin: &InputPin<T>) -> Result<T::Output> {
        into_pin_type(pin, self.resolve_data(pin.from)?)
    }
}

/// `op`'s outputs kept past this pull, under the key it has this pull: the
/// function's root's, or what the pull found in the store.
pub(crate) fn kept_outputs<'a>(
    op: OpIndex,
    ops: &'a [OpDecision<'_>],
    root_outputs: &'a [Option<Arc<KeyedOutputs>>],
) -> Option<&'a Arc<KeyedOutputs>> {
    let pulled = ops.get(op.0)?;
    let key = pulled.status.key()?;
    root_outputs
        .get(op.0)
        .and_then(Option::as_ref)
        .filter(|outputs| outputs.key == key)
        .or_else(|| pulled.found.as_ref().filter(|found| found.key == key))
}

/// The key of `id`'s current value.
pub(crate) fn variable_key(variables: &dyn VariableStore, id: &VariableId) -> Result<Key> {
    let mut hasher = KeyHasher::new();
    hash_value(variable(variables, id)?.value.value(), &mut hasher);
    Ok(hasher.finish_key())
}

/// The key of the render size, as an `Operand::RenderSize` reads it.
pub(crate) fn render_size_key(render_size: Option<ImageSize>) -> Result<Key> {
    Ok(Key::of(&Value::ImageSize(ImageSizeValue(
        render_size_of_image_graph(render_size)?,
    ))))
}

fn variable<'a>(variables: &'a dyn VariableStore, id: &VariableId) -> Result<&'a NamedVariable> {
    variables
        .get(id)
        .with_internal_context(|| format!("value pin's variable '{id}' not found"))
}

/// A graph producing a value rather than an image has no render size, so
/// reading one is an error rather than a made-up default. See
/// `97-ImageSize Value and Conversions.md` and `159-Text Snapshot Tests.md`.
fn render_size_of_image_graph(render_size: Option<ImageSize>) -> Result<ImageSize> {
    render_size
        .context("this graph reads the render size, but it produces a value rather than an image, so it has no render size")
        .fix("output an image, or drop the render-size node")
}

/// `data`, resolved for `pin`, as the pin type's payload. The one place a pin
/// fed by the wrong type is reported, with the line that resolved it: every
/// resolver on the way is `#[track_caller]`, so it names the op's own line,
/// and so the pin, even in a build without debug symbols.
#[track_caller]
pub(crate) fn into_pin_type<T: PinType>(pin: &InputPin<T>, data: Data) -> Result<T::Output> {
    let resolved_at = std::panic::Location::caller();
    match T::from_data(data) {
        Ok(output) => Ok(output),
        Err(data) => Err(internal_error!(
            "{:?} pin fed by {:?}, which holds {data:?}, resolved at {resolved_at} (compiler bug)",
            T::data_type(),
            pin.from
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The error names the line that resolved the pin: the only thing telling
    /// apart two pins of one type on the same op.
    #[test]
    fn a_pin_fed_by_the_wrong_type_names_where_it_was_resolved() {
        let pin = InputPin::<DtyNumber>::new(Operand::Parameter(0));
        let error = into_pin_type(&pin, Data::Buffer(Arc::new(Vec::new()))).unwrap_err();
        assert!(error.to_string().contains("pin_resolver.rs"), "{error}");
    }
}
