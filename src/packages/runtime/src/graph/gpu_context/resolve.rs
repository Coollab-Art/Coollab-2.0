use crate::gpu::texture_pool::PooledTexture;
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

    /// The producer's `ImageData` plus that producer op's output version - what
    /// `OpFrameHistoryWrite` needs to capture a frame, and why it can't use
    /// `resolve_image`:
    /// - It needs the `ImageData`, not the `PooledTexture` `resolve_image` yields
    ///   (that's for binding). The ring stores the `ImageData` and hands it back as
    ///   `Data::Image`, and retaining it is what keeps the pooled texture alive
    ///   across frames (Arc-backed, no blit).
    /// - It needs the producer's output version to tag the stored frame, so
    ///   `OpFrameHistoryRead::version()` can tell distinct frames apart. The typed
    ///   `resolve_*` helpers throw that version away; here we ask `OpInputs` for
    ///   both at once.
    ///
    /// Only an operation output or subgraph `GraphInput` can feed an image pin.
    #[track_caller]
    pub fn resolve_image_with_version(&self, pin: &InputPin<DtyImage>) -> Result<(ImageData, u64)> {
        let (data, version) = match pin.from {
            OutputPinRef::Operation { op, output } => {
                self.inputs.operation_output_with_version(op, output)?
            }
            OutputPinRef::Source(index) => match self.inputs.source(index)? {
                Source::GraphInput { slot } => {
                    let versioned = self.inputs.graph_input(slot)?;
                    (&versioned.data, versioned.version)
                }
                other => {
                    return Err(internal_error!(
                        "frame-history image pin fed by source {other:?} (compiler bug)"
                    ));
                }
            },
        };
        Ok((into_pin_type(pin, data.clone())?, version))
    }

    /// Resolve a typed pin to its Rust payload (`InputPin<DtyFloat>` yields a
    /// `FloatValue`, `InputPin<DtyBuffer>` the samples). A pin fed by the wrong
    /// type is a compiler bug, reported by `OpInputs::resolve`.
    #[track_caller]
    pub fn resolve<T: PinType>(&self, pin: &InputPin<T>) -> Result<T::Output> {
        self.inputs.resolve(pin, self.variables, self.render_size)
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
        self.inputs
            .resolve_data(from, self.variables, self.render_size)
    }
}
