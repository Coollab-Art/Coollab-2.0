use crate::graph::loaded_module::OpDecision;
use crate::prelude::*;
use values::prelude::{ImageSizeValue, Value, hash_value};
use variables::prelude::{NamedVariable, VariableId, VariableStore};

/// What an operation reads while it executes: the outputs of the ops before
/// it (this pull's transients, the function's roots, the store's published
/// entries the pull found under its keys), the function's source pool, and the
/// arguments the function was called with (`GraphInput` sources). An
/// operation resolves its own typed pins against this via `GpuContext::resolve_*`.
#[derive(Clone, Copy)]
pub struct PinResolver<'a> {
    pub(crate) transients: &'a HashMap<OpIndex, TransientOutputs>,
    pub(crate) root_outputs: &'a [Option<Arc<KeyedOutputs>>],
    /// What the pull decided of each op: its key, what it found of it.
    pub(crate) ops: &'a [OpDecision],
    pub(crate) sources: &'a [Source],
    pub(crate) constant_keys: &'a [Option<Key>],
    pub(crate) arguments: CallArguments<'a>,
    /// What a `Source::Variable` reads this pull.
    pub(crate) variables: &'a dyn VariableStore,
    /// What a `Source::RenderSize` reads this pull.
    pub(crate) render_size: Option<ImageSize>,
}

/// What a function is called with, as its `GraphInput` sources read it.
#[derive(Clone, Copy)]
pub(crate) enum CallArguments<'a> {
    /// The call is made: its arguments.
    Passed(&'a [KeyedData]),
    /// The key pass predicts the call before it is made: only the
    /// arguments' keys are known.
    Predicted(&'a [Key]),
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

    fn source(&self, index: SourceIndex) -> Result<&Source> {
        self.sources
            .get(index.0)
            .with_internal_context(|| format!("source {index:?} out of range"))
    }

    pub fn argument(&self, slot: usize) -> Result<&Data> {
        match self.arguments {
            CallArguments::Passed(arguments) => arguments
                .get(slot)
                .map(|argument| &argument.data)
                .with_internal_context(|| format!("graph input slot {slot} not supplied")),
            CallArguments::Predicted(_) => Err(internal_error!(
                "graph input slot {slot} read while the key pass predicts the call, which knows only its arguments' keys"
            )),
        }
    }

    pub fn argument_key(&self, slot: usize) -> Result<Key> {
        match self.arguments {
            CallArguments::Passed(arguments) => arguments.get(slot).map(|argument| argument.key),
            CallArguments::Predicted(keys) => keys.get(slot).copied(),
        }
        .with_internal_context(|| format!("graph input slot {slot} not supplied"))
    }

    /// The key of what feeds a pin this pull: the producing op's, or the
    /// source's, which is its value's - a constant and a variable holding the
    /// same value key the same, which is what lets a cache serve both.
    pub fn input_key(&self, from: OutputPinRef) -> Result<Key> {
        match from {
            OutputPinRef::Operation { op, .. } => self
                .ops
                .get(op.0)
                .and_then(|pulled| pulled.status.key())
                .with_internal_context(|| {
                    format!("operation {op:?} has no key (operand order invariant violated)")
                }),
            OutputPinRef::Source(index) => match self.source(index)? {
                Source::Constant(_) => self
                    .constant_keys
                    .get(index.0)
                    .copied()
                    .flatten()
                    .internal_context("a constant source has no key"),
                Source::Variable(id) => variable_key(self.variables, id),
                Source::RenderSize => render_size_key(self.render_size),
                Source::GraphInput { slot, .. } => self.argument_key(*slot),
                // TODO(Runtime) Date source not produced yet.
                source @ Source::Date => Err(internal_error!(
                    "pin fed by source {source:?} (compiler bug)"
                )),
            },
        }
    }

    /// What feeds a pin, with its key (`input_key`).
    pub fn resolve_keyed(&self, from: OutputPinRef) -> Result<KeyedData> {
        Ok(KeyedData {
            key: self.input_key(from)?,
            data: self.resolve_data(from)?,
        })
    }

    /// Resolve a pin to its current `Data`: a producing op's output, a
    /// constant, a variable's current value, the render size, or a value this
    /// unit was called with. Needs no GPU state. Prefer `resolve`, or
    /// `GpuContext::resolve` in an op, which also check the pin's type.
    pub fn resolve_data(&self, from: OutputPinRef) -> Result<Data> {
        match from {
            OutputPinRef::Operation { op, output } => self.operation_output(op, output),
            OutputPinRef::Source(index) => match self.source(index)? {
                Source::Constant(value) => Ok(Data::Value(value.clone())),
                Source::Variable(id) => {
                    Ok(Data::Value(variable(self.variables, id)?.value.to_value()))
                }
                Source::RenderSize => Ok(Data::Value(Value::ImageSize(ImageSizeValue(
                    render_size_of_image_graph(self.render_size)?,
                )))),
                // A value this unit was called with - a transition's progress,
                // say. The caller supplies it per invocation.
                Source::GraphInput { slot, .. } => Ok(self.argument(*slot)?.clone()),
                // TODO(Runtime) Date source not produced yet.
                source @ Source::Date => Err(internal_error!(
                    "pin fed by source {source:?} (compiler bug)"
                )),
            },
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
    ops: &'a [OpDecision],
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

/// The key of the render size, as a `Source::RenderSize` reads it.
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
        let pin = InputPin::<DtyFloat>::new(OutputPinRef::Source(SourceIndex(0)));
        let error = into_pin_type(&pin, Data::Buffer(Arc::new(Vec::new()))).unwrap_err();
        assert!(error.to_string().contains("op_inputs.rs"), "{error}");
    }
}
