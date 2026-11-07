use crate::graph::key_pass::source_key;
use crate::prelude::*;
use values::prelude::{ImageSizeValue, Value};
use variables::prelude::VariableStore;

/// What an operation reads while it executes: the cached outputs and this
/// pull's keys of the ops before it, the function's source pool, and the
/// arguments the function was called with (`GraphInput` sources). An
/// operation resolves its own typed pins against this via `GpuContext::resolve_*`.
#[derive(Clone, Copy)]
pub struct OpInputs<'a> {
    pub(crate) caches: &'a [Option<Arc<KeyedOutputs>>],
    pub(crate) keys: &'a [Option<Key>],
    pub(crate) sources: &'a [Source],
    pub(crate) constant_keys: &'a [Option<Key>],
    pub(crate) arguments: &'a [KeyedData],
}

impl<'a> OpInputs<'a> {
    /// One specific output of a producing operation.
    pub fn operation_output(&self, op: OpIndex, output: usize) -> Result<&Data> {
        let outputs = self.operation_outputs(op)?;
        outputs.outputs.get(output).with_internal_context(|| {
            format!(
                "operation {op:?} has {} outputs but output {output} was requested (compiler bug)",
                outputs.outputs.len()
            )
        })
    }

    fn operation_outputs(&self, op: OpIndex) -> Result<&KeyedOutputs> {
        self.caches
            .get(op.0)
            .and_then(Option::as_ref)
            .map(Arc::as_ref)
            .with_internal_context(|| {
                format!("operation {op:?} has no cached output (operand order invariant violated)")
            })
    }

    pub fn source(&self, index: SourceIndex) -> Result<Source> {
        self.sources
            .get(index.0)
            .cloned()
            .with_internal_context(|| format!("source {index:?} out of range"))
    }

    pub fn argument(&self, slot: usize) -> Result<&KeyedData> {
        self.arguments
            .get(slot)
            .with_internal_context(|| format!("graph input slot {slot} not supplied"))
    }

    /// The key of what feeds a pin this pull: the producing op's, or the
    /// source's value key.
    pub fn key_of(
        &self,
        from: OutputPinRef,
        variables: &dyn VariableStore,
        render_size: Option<ImageSize>,
    ) -> Result<Key> {
        match from {
            OutputPinRef::Operation { op, .. } => self
                .keys
                .get(op.0)
                .copied()
                .flatten()
                .with_internal_context(|| {
                    format!("operation {op:?} has no key (operand order invariant violated)")
                }),
            OutputPinRef::Source(index) => source_key(
                &self.source(index)?,
                self.constant_keys.get(index.0).copied().flatten(),
                variables,
                render_size,
                self.arguments,
            ),
        }
    }

    /// Resolve a pin to its current `Data`: a producing op's output, a
    /// constant, a variable's current value, the render size, or a value this
    /// unit was called with. Needs only `variables` and the render size, no GPU
    /// state. Prefer `resolve`, which also checks the pin's type.
    pub fn resolve_data(
        &self,
        from: OutputPinRef,
        variables: &dyn VariableStore,
        render_size: Option<ImageSize>,
    ) -> Result<Data> {
        match from {
            OutputPinRef::Operation { op, output } => {
                Ok(self.operation_output(op, output)?.clone())
            }
            OutputPinRef::Source(index) => match self.source(index)? {
                Source::Constant(value) => Ok(Data::Value(value)),
                Source::Variable(id) => variables
                    .get(&id)
                    .map(|named| Data::Value(named.value.to_value()))
                    .with_context(|| format!("value pin's variable '{id}' not found")),
                // See `97-ImageSize Value and Conversions.md`.
                Source::RenderSize => {
                    let render_size = render_size
                        .context("this graph reads the render size, but it produces a value rather than an image, so it has no render size")
                        .fix("output an image, or drop the render-size node")?;
                    Ok(Data::Value(Value::ImageSize(ImageSizeValue(render_size))))
                }
                // A value this unit was called with - a transition's progress,
                // say. The caller supplies it per invocation.
                Source::GraphInput { slot } => Ok(self.argument(slot)?.data.clone()),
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
    pub fn resolve<T: PinType>(
        &self,
        pin: &InputPin<T>,
        variables: &dyn VariableStore,
        render_size: Option<ImageSize>,
    ) -> Result<T::Output> {
        into_pin_type(pin, self.resolve_data(pin.from, variables, render_size)?)
    }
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
            T::DATA_TYPE,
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
