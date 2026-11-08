use crate::graph::op_inputs::into_pin_type;
use crate::prelude::*;
use values::prelude::{EnumValueBridge, Value};

impl GpuContext<'_> {
    /// Resolve an image-category pin (`DtyImage` or `DtyDepth`) to a GPU texture.
    #[track_caller]
    pub fn resolve_image<T: PinType<Output = ImageData>>(
        &mut self,
        pin: &InputPin<T>,
    ) -> Result<PooledTexture> {
        self.resolve(pin)?
            .as_gpu_texture(&mut self.texture_context())
    }

    /// The key of what feeds a pin this pull: the producer's, or the source's
    /// value key. What a function passes on when it calls another with it.
    pub fn input_key(&self, from: OutputPinRef) -> Result<Key> {
        self.inputs
            .input_key(from, self.shared.variables, self.shared.render_size)
    }

    /// Resolve a typed pin to its Rust payload (`InputPin<DtyFloat>` yields a
    /// `FloatValue`, `InputPin<DtyBuffer>` the samples). A pin fed by the wrong
    /// type is a compiler bug, reported by `into_pin_type`.
    #[track_caller]
    pub fn resolve<T: PinType>(&self, pin: &InputPin<T>) -> Result<T::Output> {
        into_pin_type(pin, self.resolve_data(pin.from)?)
    }

    /// Resolve a typed pin to its payload by value, for an op that keeps or
    /// writes it: the operand's output itself when the pull handed it over
    /// to the op (`ExecutionPlan::hands_over`), a clone otherwise. An output
    /// is handed over only to the one pin reading it, so a pin is taken
    /// once, and not resolved after. A resource is written in place only
    /// through what this returns, and only when uniquely held
    /// (`ImageData::into_writable`).
    #[track_caller]
    pub fn take<T: PinType>(&mut self, pin: &InputPin<T>) -> Result<T::Output> {
        let data = match self.take_handed_over(pin.from)? {
            Some(data) => data,
            None => self.resolve_data(pin.from)?,
        };
        into_pin_type(pin, data)
    }

    fn take_handed_over(&mut self, from: OutputPinRef) -> Result<Option<Data>> {
        let OutputPinRef::Operation { op, output } = from else {
            return Ok(None);
        };
        let Some(position) = self.handed_over.iter().position(|(handed, _)| *handed == op) else {
            return Ok(None);
        };
        let (_, outputs) = self.handed_over.swap_remove(position);
        let data = match Arc::try_unwrap(outputs) {
            Ok(outputs) => outputs.outputs.into_iter().nth(output),
            Err(outputs) => outputs.outputs.get(output).cloned(),
        };
        data.with_internal_context(|| {
            format!("operation {op:?} has no output {output} (compiler bug)")
        })
        .map(Some)
    }

    /// Resolve a pin whose type is only known at construction (an
    /// `OutputPinRef` rather than an `InputPin<Dty*>`) to its current `Value`.
    /// A typed pin goes through `resolve` instead.
    pub fn resolve_value(&self, from: OutputPinRef) -> Result<Value> {
        match self.resolve_data(from)? {
            Data::Value(value) => Ok(value),
            other => Err(internal_error!(
                "value pin fed by non-value data {other:?} (compiler bug)"
            )),
        }
    }

    /// Resolves a count pin (a workgroup count, a vertex index, ...) to the
    /// `u32` the GPU takes. A negative or oversized value is a user error, and
    /// names the pin, since a count pin is otherwise indistinguishable from its
    /// siblings in the message.
    #[track_caller]
    pub fn resolve_count(&self, pin: &InputPin<DtyInt>, pin_name: &str) -> Result<u32> {
        let value = self.resolve(pin)?;
        u32::try_from(value.0).map_err(|_| {
            user_error!(
                "{pin_name} is {}, but a count must be between 0 and {}",
                value.0,
                u32::MAX
            )
            .fix(format!(
                "feed {pin_name} a value between 0 and {}",
                u32::MAX
            ))
        })
    }

    /// `None` for an absent pin - the caller supplies that pin's identity.
    #[track_caller]
    pub fn resolve_optional_count(
        &self,
        pin: &Option<InputPin<DtyInt>>,
        pin_name: &str,
    ) -> Result<Option<u32>> {
        // A `match`, not `map`: a closure would end the `#[track_caller]` chain.
        match pin {
            Some(pin) => self.resolve_count(pin, pin_name).map(Some),
            None => Ok(None),
        }
    }

    /// Resolve a registered Rust enum's pin (`InputPin<DtySamplerFilter>`) to
    /// that enum, by label. Not part of `resolve`: on top of the type check, a
    /// label that names no variant can fail.
    #[track_caller]
    pub fn resolve_enum<T: TypedValue + EnumValueBridge>(
        &self,
        pin: &InputPin<T::DataType>,
    ) -> Result<T> {
        let enum_value = self.resolve(&InputPin::<DtyEnum>::new(pin.from))?;
        T::resolve(&enum_value).context(T::NAME)
    }

    /// Resolve an untyped pin to its `Data`. A typed pin goes through `resolve`
    /// instead.
    pub fn resolve_data(&self, from: OutputPinRef) -> Result<Data> {
        if let OutputPinRef::Operation { op, output } = from
            && let Some((_, outputs)) = self.handed_over.iter().find(|(handed, _)| *handed == op)
        {
            return outputs.outputs.get(output).cloned().with_internal_context(|| {
                format!("operation {op:?} has no output {output} (compiler bug)")
            });
        }
        self.inputs
            .resolve_data(from, self.shared.variables, self.shared.render_size)
    }
}
