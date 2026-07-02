//! The editable IR input pin and the object-safe `InputPinView` trait the editor
//! iterates over. Unlike the lowered, thin `InputPin<T>` (just a concrete
//! `from`), the IR pin is "fat": it also carries the display name, description,
//! and the value-editing metadata the editor needs. `lower` validates that the
//! pin is plugged and erases this to the thin pin. The trait is named
//! `InputPinView` (not `InputPin`) to avoid clashing with the lowered thin
//! `InputPin<T>`. See `87-Typed Operation Pins.md`.

use runtime::operations::prelude::{DataType, IrPinRef, OutputPin, WithDataType};
use std::marker::PhantomData;
use values::prelude::ValueMetadata;

/// An editable input pin. `from` is `None` while unplugged mid-edit; `lower`
/// turns a plugged pin into a thin `InputPin<T>` and errors on an unplugged pin.
/// The data type `T` is one of the `dtype::*` markers and gives compile-time
/// wiring safety at construction.
#[derive(Debug, Clone)]
pub struct IrInputPin<T> {
    pub from: Option<IrPinRef>,
    pub name: String,
    pub description: Option<String>,
    pub metadata: Option<ValueMetadata>,
    data_type: PhantomData<T>,
}

impl<T> IrInputPin<T> {
    /// A fresh unplugged pin (no description/metadata); call `.connect*()` to
    /// wire it. Lowering errors if it is left unplugged. Operations build their
    /// pins (and own their names) in a `new()` constructor; see
    /// `89-Operation Pin Constructors.md`.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            from: None,
            name: name.into(),
            description: None,
            metadata: None,
            data_type: PhantomData,
        }
    }

    /// Plug this pin into a producer of the same data type (compile-time checked).
    /// Accepts an `OutputPin<T>` or a single-output `NodeRef<T>` (which coerces to
    /// `OutputPin<T>`), so `pin.connect(graph.add_node(node))` needs no `.output_pin()`.
    pub fn connect(&mut self, producer: impl Into<OutputPin<T>>) {
        self.from = Some(producer.into().from);
    }

    /// Plug this pin into a producer by raw reference, bypassing the data-type
    /// check. For the compiler paths that juggle `IrPinRef`s dynamically
    /// (ISF bind groups, the linker); prefer `connect` where the data type is
    /// known statically. Accepts an `OutputPin<T>` too (any data type), so a typed
    /// producer flows in without an explicit `.into()`.
    pub fn connect_raw(&mut self, producer: impl Into<IrPinRef>) {
        self.from = Some(producer.into());
    }

    pub fn described(mut self, description: impl Into<String>) -> Self {
        self.description = Some(description.into());
        self
    }

    pub fn with_metadata(mut self, metadata: ValueMetadata) -> Self {
        self.metadata = Some(metadata);
        self
    }
}

/// A type-erased value input pin: like `IrInputPin<T>` but carrying its data type
/// at runtime, for a variable-arity list of heterogeneously-typed value pins (a
/// uniform buffer's fields, whose types are only known dynamically). Wire it via
/// `InputPinView::set_from`. Chosen over `Box<dyn InputPinView>` (which trips an
/// object-lifetime variance error in `input_pins_mut`); see
/// `95-Uniform Buffer Pins and Backend Layout.md`.
#[derive(Debug, Clone)]
pub struct ErasedValuePin {
    pub from: Option<IrPinRef>,
    pub name: String,
    pub description: Option<String>,
    pub metadata: Option<ValueMetadata>,
    pub data_type: DataType,
}

impl ErasedValuePin {
    pub fn new(name: impl Into<String>, data_type: DataType) -> Self {
        Self {
            from: None,
            name: name.into(),
            description: None,
            metadata: None,
            data_type,
        }
    }
}

impl InputPinView for ErasedValuePin {
    fn name(&self) -> &str {
        &self.name
    }
    fn description(&self) -> Option<&str> {
        self.description.as_deref()
    }
    fn data_type(&self) -> DataType {
        self.data_type
    }
    fn metadata(&self) -> Option<&ValueMetadata> {
        self.metadata.as_ref()
    }
    fn from(&self) -> Option<IrPinRef> {
        self.from
    }
    fn set_from(&mut self, from: Option<IrPinRef>) {
        self.from = from;
    }
}

/// A graph's named, typed boundary input. Declared on the inner `IrnGraph`
/// (`name` + `data_type`); `from` is the external producer the parent wires when
/// the graph is used as a node (parent-index-space, resolved by `lower` in the
/// parent's context). This is the Input/Output unification: a boundary input is
/// an input pin from outside and (via `IrnGraphInput`) a producer from inside.
#[derive(Debug, Clone)]
pub struct BoundaryPort {
    pub name: String,
    pub data_type: DataType,
    pub from: Option<IrPinRef>,
}

impl BoundaryPort {
    pub fn new(name: impl Into<String>, data_type: DataType) -> Self {
        Self {
            name: name.into(),
            data_type,
            from: None,
        }
    }
}

impl InputPinView for BoundaryPort {
    fn name(&self) -> &str {
        &self.name
    }
    fn description(&self) -> Option<&str> {
        None
    }
    fn data_type(&self) -> DataType {
        self.data_type
    }
    fn metadata(&self) -> Option<&ValueMetadata> {
        None
    }
    fn from(&self) -> Option<IrPinRef> {
        self.from
    }
    fn set_from(&mut self, from: Option<IrPinRef>) {
        self.from = from;
    }
}

/// Object-safe view of an IR input pin, so the editor can iterate a node's pins
/// uniformly (`Vec<&dyn InputPinView>` / `&mut`) regardless of their data types.
pub trait InputPinView {
    fn name(&self) -> &str;
    fn description(&self) -> Option<&str>;
    fn data_type(&self) -> DataType;
    fn metadata(&self) -> Option<&ValueMetadata>;
    fn from(&self) -> Option<IrPinRef>;
    fn set_from(&mut self, from: Option<IrPinRef>);
}

impl<T: WithDataType> InputPinView for IrInputPin<T> {
    fn name(&self) -> &str {
        &self.name
    }
    fn description(&self) -> Option<&str> {
        self.description.as_deref()
    }
    fn data_type(&self) -> DataType {
        T::DATA_TYPE
    }
    fn metadata(&self) -> Option<&ValueMetadata> {
        self.metadata.as_ref()
    }
    fn from(&self) -> Option<IrPinRef> {
        self.from
    }
    fn set_from(&mut self, from: Option<IrPinRef>) {
        self.from = from;
    }
}
