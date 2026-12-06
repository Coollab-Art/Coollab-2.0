use crate::graph::pin_resolver::into_pin_payload;
use crate::prelude::*;
use slots::prelude::{EnumValueBridge, Value};

impl GpuContext<'_> {
    /// Resolve an image-category pin (`DtyAnyImage` or `DtyDepthImage`) to a GPU texture.
    #[track_caller]
    pub fn resolve_image<T: PinPayload<Output = ImageData>>(
        &mut self,
        pin: &InputPin<T>,
    ) -> Result<PooledTexture> {
        self.resolve(pin)?.to_gpu_texture(&mut self.frame_context())
    }

    /// The key of what feeds a pin this pull: the producer's, or the source's
    /// value key. What a function passes on when it calls another with it.
    pub fn input_key(&self, from: Operand) -> Result<Key> {
        self.inputs.input_key(from)
    }

    /// What feeds a pin, with its key (`input_key`): an argument to pass on,
    /// or a value to keep. Reads a handed-over operand too, which has left
    /// `PinResolver`.
    pub fn resolve_keyed(&self, from: Operand) -> Result<KeyedData> {
        Ok(KeyedData {
            key: self.input_key(from)?,
            data: self.resolve_data(from)?,
        })
    }

    /// Resolve a typed pin to its Rust payload (`InputPin<DtyNumber>` yields a
    /// `NumberValue`, `InputPin<DtyBuffer<DtyNumber>>` a `BufferData`). A pin fed by the wrong
    /// type is a compiler bug, reported by `into_pin_payload`.
    #[track_caller]
    pub fn resolve<T: PinPayload>(&self, pin: &InputPin<T>) -> Result<T::Output> {
        into_pin_payload(pin, self.resolve_data(pin.from)?)
    }

    /// By value, for an op that writes the payload in place. Take a pin at
    /// most once, and don't resolve it afterwards. The output itself when the
    /// op is its last reader and reads it on this pin alone, a clone
    /// otherwise; only the former can be uniquely held, and is unless an
    /// earlier reader kept a reference (`ImageData::into_writable`).
    #[track_caller]
    pub fn take<T: PinPayload>(&mut self, pin: &InputPin<T>) -> Result<T::Output> {
        let data = match self.handed_over_slot(pin.from) {
            Some(slot) => slot.take().with_internal_context(|| {
                format!(
                    "the pin reading {:?} was taken twice: an op takes a pin at most once",
                    pin.from
                )
            })?,
            None => self.resolve_data(pin.from)?,
        };
        into_pin_payload(pin, data)
    }

    /// What the pull handed over to the op for the pin reading `from`: the
    /// output itself, `None` once taken.
    fn handed_over_slot(&mut self, from: Operand) -> Option<&mut Option<Data>> {
        let index = self.handed_over_index(from)?;
        self.handed_over.get_mut(index).map(|(_, slot)| slot)
    }

    /// Where the pin reading `from` is among the handed-over operands.
    fn handed_over_index(&self, from: Operand) -> Option<usize> {
        handed_over_index(&self.handed_over, from)
    }

    /// Resolve a pin whose type is only known at construction (an
    /// `Operand` rather than an `InputPin<Dty*>`) to its current `Value`.
    /// A typed pin goes through `resolve` instead.
    pub fn resolve_value(&self, from: Operand) -> Result<Value> {
        match self.resolve_data(from)? {
            Data::Value(value) => Ok(value),
            other => Err(internal_error!(
                "value pin fed by non-value data {other:?} (compiler bug)"
            )),
        }
    }

    /// Resolves an integer pin the GPU takes as a `u32` (a draw's first
    /// vertex or instance, a count) to it. A negative or oversized value is a
    /// user error, and names the pin, since a pin is otherwise
    /// indistinguishable from its siblings in the message.
    #[track_caller]
    #[expect(
        clippy::map_err_ignore,
        reason = "a TryFromIntError says only that the number did not fit, which ours says with it"
    )]
    pub fn resolve_u32(&self, pin: &InputPin<DtyInteger>, pin_name: &str) -> Result<u32> {
        let value = self.resolve(pin)?;
        u32::try_from(value.0).map_err(|_| {
            user_error!(
                "{pin_name} is {}, but it must be between 0 and {}",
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
    pub fn resolve_optional_u32(
        &self,
        pin: &Option<InputPin<DtyInteger>>,
        pin_name: &str,
    ) -> Result<Option<u32>> {
        // A `match`, not `map`: a closure would end the `#[track_caller]` chain.
        match pin {
            Some(pin) => self.resolve_u32(pin, pin_name).map(Some),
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

    /// Resolve a pin to its `Data`, its type unchecked: what `resolve` builds
    /// on. An op calls it only for an untyped pin.
    pub fn resolve_data(&self, from: Operand) -> Result<Data> {
        resolve_data(&self.inputs, &self.handed_over, from)
    }
}

/// What feeds `from`, read from `inputs` or, for an operand `handed_over` to
/// the op, which has left the transients, from there.
pub(super) fn resolve_data(
    inputs: &PinResolver<'_>,
    handed_over: &[((OpIndex, usize), Option<Data>)],
    from: Operand,
) -> Result<Data> {
    match handed_over_index(handed_over, from).and_then(|index| handed_over.get(index)) {
        Some((_, slot)) => slot.clone().with_internal_context(|| {
            format!("the pin reading {from:?} was resolved after being taken")
        }),
        None => inputs.resolve_data(from),
    }
}

/// Where the pin reading `from` is among the `handed_over` operands.
fn handed_over_index(
    handed_over: &[((OpIndex, usize), Option<Data>)],
    from: Operand,
) -> Option<usize> {
    let Operand::Op { op, output } = from else {
        return None;
    };
    handed_over
        .iter()
        .position(|(handed, _)| *handed == (op, output))
}
