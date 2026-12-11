//! The compiler's pin vocabulary, shared by every HirNode - IR atomic and composite
//! alike: the input pin and the object-safe `InputPinView` trait the editor
//! iterates over, the `OutputPin` producer handles, and the `OutputPins` /
//! `OutputPinSpec` output descriptions.
//!
//! Unlike the generated, thin `InputPin<T>` (just a concrete `from`), the
//! compiler's pin is "fat": it also carries the display name, description, its
//! default and the editing spec the editor needs. `codegen` validates that the pin
//! is plugged and erases this to the thin pin. One generic pin covers both
//! typings via `PinKind`: `InputPin<DtyNumber>` is statically typed,
//! `InputPin<TypedAtConstruction>` carries its `PinType` from creation - data,
//! or a ValueFunction, which no runtime pin ever is. A single
//! `connect` wires any producer (see `ConnectInto`): infallible `()` for a
//! statically-typed producer into a same-typed pin (a mismatch is a compile
//! error), `Result<()>` when a runtime-typed end forces a connect-time check.
//! No unchecked connect exists. Referenced as `pin::InputPin` where the generated
//! `InputPin<T>` is also in scope. See `87-Typed Operation Pins.md`,
//! `116-Ir Prefix and Pin Type Naming.md`, `117-Typed Producers.md`, and
//! `119-Unified Pin Connect.md`.

use crate::gpu_helpers::{encoding_read_as, reads_images_of};
use crate::hir_graph::HirNode;
use crate::ir::ValueFunctionType;
use derivative::Derivative;
pub use runtime::operations::prelude::StaticPinKind;
use runtime::operations::prelude::{
    DataType, DeclaresEncoding, DtyAnyImage, DtyColorImage, DtyCount, DtyInteger, DtyNumberImage,
    DtyRadianceImage, NoEncodingChoice, StaticValueType, WithDataType,
};
use slots::prelude::Value;
use slots::{
    AcceptedEncodings, CodeEncoding, EditingSpec, Encoding, Form, GridShape, Held, InheritedRole,
    LeafAcceptance, LeafProduction, LeafType, MemberPath, Plug, PlugEnd, PlugTo, ProducedEncoding,
    ResolutionSource, ResolvedConversion, Role, SlotId, SlotType, StorageFormats,
    StorageRequirement, Stored, SubtypeReading, ValueType, ValueTypeStep, plug,
};
use std::fmt;
use utils::{Error, OptionExt, Result, internal_error, list_by_similarity, user_error};

/// What a pin of a HirNode or an IrNode carries: data, which the runtime holds, or a
/// ValueFunction, code its consumer splices into its own shader as it expands - so none is left
/// once expanded (`verify_value_functions_stay_in_their_unit`), and none reaches the runtime. See
/// `307-ValueFunctions in the Compiler.md`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum PinType {
    Data(DataType),
    ValueFunction(ValueFunctionType),
}

/// How a producer is wired into a pin it may feed ([`PinType::connection_into`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Connection {
    /// Read as it is, nothing converted on the wire.
    AsIs,
    /// Converted on the way: by an op `insert_conversions` inserts, in the shader composing a
    /// ValueFunction, or baked into the ImageData the pin reads.
    Converted,
}

impl PinType {
    /// The connection rule: how a producer of `self` may be wired into a pin of `expected`, if
    /// it may. Data into data as it is (`DataType::connects_as_is`), or as the compiler converts
    /// it by itself, where no wire chose how (a graph built by hand, a uniform field): a
    /// single value of a subtype (`is_implicit_value_conversion`), an ImageData of `Radiance` into
    /// one reading a `Color` (`is_radiance_image_into_color_image`), an integer into a count
    /// (`is_integer_into_count`). A single value into a ValueFunction likewise, as a single value
    /// of its ValueType, which its consumer calls as a constant function. A ValueFunction into
    /// one of a supertype as it is, into one it reaches drawn (`is_drawn`: a shape as a colour)
    /// converted in the shader composing them; and into an ImageData, which the graph holding the
    /// reader bakes it into (`insert_bakes`, [`baked_value_type`]), never into other data.
    /// A number into a length is no connection: it takes a conversion its wire chooses
    /// (`convert_with`, `convert_function_with`).
    pub fn connection_into(&self, expected: &PinType) -> Option<Connection> {
        match (self, expected) {
            (PinType::Data(produced), PinType::Data(expected)) => {
                data_connection_into(produced, expected)
            }
            (PinType::Data(produced), PinType::ValueFunction(expected)) => {
                data_connection_into(produced, &value_called_as(expected)).or_else(|| {
                    (is_stored_read_as_function(produced, expected)
                        || is_value_held_as(produced, expected))
                    .then_some(Connection::Converted)
                })
            }
            (PinType::ValueFunction(produced), PinType::ValueFunction(expected)) => {
                let (produced, expected) = (produced.leaf_type(), expected.leaf_type());
                if produced.is_subtype_of(&expected) {
                    Some(Connection::AsIs)
                } else {
                    is_drawn(&produced, &expected).then_some(Connection::Converted)
                }
            }
            (PinType::ValueFunction(produced), PinType::Data(expected)) => {
                baked_value_type(produced, expected).map(|_| Connection::Converted)
            }
        }
    }

    /// Whether a producer of `self` is wired into a pin of `expected` as it is, nothing
    /// converted (`PinType::connection_into`).
    pub fn connects_as_is(&self, expected: &PinType) -> bool {
        self.connection_into(expected) == Some(Connection::AsIs)
    }

    /// Its data type; a ValueFunction is our bug where data is expected.
    pub fn into_data_type(self) -> Result<DataType> {
        match self {
            PinType::Data(data_type) => Ok(data_type),
            PinType::ValueFunction(function) => Err(not_data(&function)),
        }
    }

    /// [`Self::into_data_type`], borrowed.
    pub fn data(&self) -> Result<&DataType> {
        match self {
            PinType::Data(data_type) => Ok(data_type),
            PinType::ValueFunction(function) => Err(not_data(function)),
        }
    }

    /// `None` for a ValueFunction.
    pub fn as_data(&self) -> Option<&DataType> {
        match self {
            PinType::Data(data_type) => Some(data_type),
            PinType::ValueFunction(_) => None,
        }
    }

    /// `None` for a ValueFunction, plumbing and any image (`DataType::as_slot`); see
    /// [`Self::slot_type`] for what a ValueFunction computes.
    pub fn as_data_slot(&self) -> Option<&SlotType> {
        self.as_data().and_then(DataType::as_slot)
    }

    /// What a slot of it holds: its data's slot type, or the leaf a ValueFunction computes - a
    /// shape is a `SignedDistance` image, as a wire between two UiNodes types it. `None` for
    /// plumbing and any image.
    pub fn slot_type(&self) -> Option<SlotType> {
        match self {
            PinType::Data(data_type) => data_type.as_slot().cloned(),
            PinType::ValueFunction(function) => Some(SlotType::Leaf(function.leaf_type())),
        }
    }

    /// The data of a single value of it, which a pin of it is edited as: its data, or a
    /// ValueFunction's single value, which a uniform holds. `None` for a function of anything.
    pub fn single_value_data(&self) -> Option<DataType> {
        match self {
            PinType::Data(data_type) => Some(data_type.clone()),
            PinType::ValueFunction(function) => {
                (function.form == Form::Value).then(|| value_called_as(function))
            }
        }
    }

    /// `DataType::parts_with_encoding_choice`; none of a ValueFunction, whose values convert in
    /// its consumer's code, not on a wire.
    pub fn parts_with_encoding_choice(&self) -> Vec<MemberPath> {
        match self {
            PinType::Data(data_type) => data_type.parts_with_encoding_choice(),
            PinType::ValueFunction(_) => Vec::new(),
        }
    }
}

fn not_data(function: &ValueFunctionType) -> Error {
    internal_error!(
        "a {} where data is expected",
        PinType::ValueFunction(function.clone())
    )
}

/// The single value a ValueFunction of `function` is called as a constant function of.
fn value_called_as(function: &ValueFunctionType) -> DataType {
    DataType::Slot(SlotType::Leaf(function.encoding.leaf_type(Form::Value)))
}

/// Whether `produced` is a single value of a ValueType a shader holds as what `expected` computes
/// (`Encoding::of_shader_value`: an Enum as its option's number), which the uniform field it is
/// read through converts (`UboField::taken_value_type`).
fn is_value_held_as(produced: &DataType, expected: &ValueFunctionType) -> bool {
    let Some(SlotType::Leaf(leaf)) = produced.as_slot() else {
        return false;
    };
    *leaf.form() == Form::Value
        && Encoding::of_shader_value(*leaf.value_type()).map(CodeEncoding::Fixed)
            == Some(expected.encoding)
}

/// Whether `produced` is stored data a function of `expected` reads at its argument, through a
/// texture its consumer binds (`Called::Sample`): data of its form - an ImageData for a function of
/// one 2D position, a row of texels for one of one float (`GridShape`) - and of its ValueType,
/// or of any colour for one of a colour, of what a texture of floats gives.
fn is_stored_read_as_function(produced: &DataType, expected: &ValueFunctionType) -> bool {
    if !expected
        .encoding
        .possible_encodings()
        .iter()
        .all(reads_images_of)
    {
        return false;
    }
    let expected = expected.leaf_type();
    let Some(grid) = GridShape::of_function(expected.form()) else {
        return false;
    };
    match produced.as_slot().and_then(SlotType::as_leaf) {
        Some(stored) if stored.form().is_same_as(expected.form()) => {
            let (from, to) = (stored.value_type(), expected.value_type());
            from == to || (from.is_color() && to.is_color())
        }
        _ => {
            grid == GridShape::Texture2D
                && *produced == DataType::ANY_IMAGE
                && expected.value_type().is_color()
        }
    }
}

/// Whether `produced` reaches `expected` drawn: a shape read as a colour, the step `slots::plug`
/// offers between them without asking (`ValueTypeStep::Drawn`, for a function of a position
/// only).
fn is_drawn(produced: &LeafType, expected: &LeafType) -> bool {
    let (from, to) = (
        SlotType::Leaf(produced.clone()),
        SlotType::Leaf(expected.clone()),
    );
    matches!(
        plug(PlugEnd::new(&from), PlugTo::new(&to)),
        Plug::Allowed(offer) if offer.value_type_step() == Some(ValueTypeStep::Drawn)
    )
}

/// The ValueType of the ImageData a pin of `data_type` reads a ValueFunction of `function` baked
/// into ([`baked_function_type`]): the function's own, for a pin reading ImageData of it; a colour
/// for a shape, drawn, an opacity, white at that alpha, or a level, an opaque grey, into a pin
/// reading colours or any ImageData - a shape stored in an ImageData could only be drawn per texel,
/// and a level is what a colour input reads a number as; else its own, into a pin reading any
/// ImageData. A constant function fills the ImageData. A function of one float is stored keeping
/// its form, in a row of texels (`GridShape::Texture1D`): its own ValueType, into a pin reading
/// data of that form only. `None` where it is baked into nothing: a function of no grid, a pin of
/// ImageData of another ValueType or of other data. See `329-Functions Across Calls.md`.
pub(crate) fn baked_value_type(
    function: &ValueFunctionType,
    data_type: &DataType,
) -> Option<ValueType> {
    let computed = match function.form {
        Form::Value => ValueFunctionType {
            encoding: function.encoding,
            form: Form::FUNCTION_OF_A_POSITION_2D,
        }
        .leaf_type(),
        Form::Function { .. } | Form::List => function.leaf_type(),
    };
    match GridShape::of_function(computed.form())? {
        GridShape::Texture2D => {}
        GridShape::Texture1D => {
            let stored = data_type.as_slot()?.as_leaf()?;
            return (stored.form() == computed.form() && computed.is_subtype_of(stored))
                .then_some(*computed.value_type());
        }
    }
    let shown_as_colour = is_drawn(
        &computed,
        &LeafType::of(ValueType::Color, Form::FUNCTION_OF_A_POSITION_2D),
    ) || matches!(
        computed.value_type().subtype_reading(ValueType::Color),
        Some(SubtypeReading::WhiteAtAlpha | SubtypeReading::Grey)
    );
    let shown = if shown_as_colour {
        ValueType::Color
    } else {
        *computed.value_type()
    };
    match data_type {
        DataType::AnyImage { .. } => Some(shown),
        DataType::Slot(_) | DataType::Plumbing { .. } => {
            let image = image_data_leaf_type(data_type)?;
            if computed.value_type() == image.value_type() {
                // Its own ValueType, an opacity staying one.
                computed
                    .is_subtype_of(image)
                    .then_some(*computed.value_type())
            } else if shown.is_color() && shown.is_subtype_of(image.value_type()) {
                // Drawn, white at its alpha, or a colour of a narrower ValueType, which its
                // encoding tells.
                Some(shown)
            } else {
                // A shape drawn into the coverage of an ImageData of numbers.
                is_drawn(
                    &computed,
                    &LeafType::of(*image.value_type(), computed.form().clone()),
                )
                .then_some(*image.value_type())
            }
        }
    }
}

/// The function a ValueFunction of `function` is baked as for a pin of `reader`: of the ValueType
/// [`baked_value_type`] decides, in the encoding it reads `function`'s as (`encoding_read_as`).
/// An internal error where it is baked into none, which `PinType::connection_into` refuses.
pub(crate) fn baked_function_type(
    function: &ValueFunctionType,
    reader: &DataType,
) -> Result<ValueFunctionType> {
    let value_type = baked_value_type(function, reader).with_internal_context(|| {
        format!(
            "a {reader} reads images, which a {} bakes into none",
            function.pin_type()
        )
    })?;
    Ok(ValueFunctionType {
        encoding: encoding_read_as(&function.encoding, value_type)?,
        form: function.form.clone(),
    })
}

/// The data a ValueFunction of `function` is baked into for a pin of `reader`
/// ([`baked_function_type`]), keeping its form: an ImageData, or a row of texels for a function of
/// one float. A constant function fills an ImageData.
pub fn baked_data_type(function: &ValueFunctionType, reader: &DataType) -> Result<DataType> {
    let baked = baked_function_type(function, reader)?;
    let form = match baked.form {
        Form::Value => Form::FUNCTION_OF_A_POSITION_2D,
        form @ (Form::Function { .. } | Form::List) => form,
    };
    Ok(DataType::Slot(SlotType::Leaf(
        baked.encoding.leaf_type(form),
    )))
}

impl From<DataType> for PinType {
    fn from(data_type: DataType) -> Self {
        PinType::Data(data_type)
    }
}

/// For a user.
impl fmt::Display for PinType {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PinType::Data(data_type) => data_type.fmt(formatter),
            PinType::ValueFunction(function) => {
                write!(
                    formatter,
                    "function {}",
                    SlotType::Leaf(function.leaf_type())
                )
            }
        }
    }
}

/// The kind of typing a pin/producer carries: a `Dty*` marker (a `StaticPinKind`, its data type
/// known at Rust compile time, nothing stored) or `TypedAtConstruction` (its `PinType` fixed
/// when the pin is created, and stored). `Stored` is the per-pin payload that yields the type.
pub trait PinKind {
    type Stored: Clone + fmt::Debug + PartialEq + Eq + std::hash::Hash;
    fn pin_type_of(stored: &Self::Stored) -> PinType;
}

impl<K: StaticPinKind> PinKind for K {
    type Stored = ();
    fn pin_type_of(_: &()) -> PinType {
        PinType::Data(K::pin_data_type())
    }
}

/// Index of an IrNode in `IrGraph::nodes` (the editable IR; operations and sources
/// are not distinguished here - that is `codegen`'s job).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NodeIndex(pub usize);

/// Where an IR input pin gets its value: IrNode `node`, output `output`. The
/// internal edge address stored in a connected pin's `from` - never a producer
/// handle you connect (that is `OutputPin<K>`, which carries its data type). Its
/// generated counterpart is `runtime`'s `Operand`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct OutputPinAddress {
    pub node: NodeIndex,
    pub output: usize,
}

impl OutputPinAddress {
    /// The address of an IrNode's first (today: only) output.
    pub fn new(node: NodeIndex) -> Self {
        Self { node, output: 0 }
    }
}

/// `PinKind` marker for a pin/producer whose data type is fixed at construction
/// and carried at runtime (`InputPin<TypedAtConstruction>` /
/// `OutputPin<TypedAtConstruction>`). Deliberately a standalone marker, not a
/// `Dty*` variant: it asserts "no single static data type", the opposite of a
/// `Dty*` marker. See `119-Unified Pin Connect.md`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TypedAtConstruction;

impl PinKind for TypedAtConstruction {
    type Stored = PinType;
    fn pin_type_of(stored: &PinType) -> PinType {
        stored.clone()
    }
}

/// A producer's typed output handle in the editable IR - what `connect` accepts,
/// so every producer carries its type: statically via a `Dty*` marker
/// (`OutputPin<DtyNumber>`, nothing stored) or at runtime via
/// `TypedAtConstruction` (the `PinType` is stored). Erases to
/// `OutputPin<TypedAtConstruction>` via `IntoOutputPin` (always safe: it keeps
/// its type).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct OutputPin<K: PinKind> {
    pub address: OutputPinAddress,
    stored: K::Stored,
}

impl<K: PinKind> OutputPin<K> {
    pub fn pin_type(&self) -> PinType {
        K::pin_type_of(&self.stored)
    }
}

/// Only a marker an output can carry (`WithDataType`): no output is an image
/// of no ValueType (`DtyAnyImage`).
impl<K: StaticPinKind + WithDataType> OutputPin<K> {
    pub fn new(address: OutputPinAddress) -> Self {
        Self {
            address,
            stored: (),
        }
    }
}

impl OutputPin<TypedAtConstruction> {
    pub fn new_typed(address: OutputPinAddress, pin_type: impl Into<PinType>) -> Self {
        Self {
            address,
            stored: pin_type.into(),
        }
    }

    /// Recover a statically-typed producer from an erased one.
    /// Errs if the data type isn't `T`.
    pub fn try_typed<T: StaticPinKind + WithDataType>(&self) -> Result<OutputPin<T>> {
        if !self.pin_type().connects_as_is(&T::data_type().into()) {
            return Err(internal_error!(
                "cannot view a {} producer as {}",
                self.pin_type(),
                T::data_type()
            ));
        }
        Ok(OutputPin::new(self.address))
    }
}

/// An output pin whose data type is a compile-time fact - what the fields of a
/// `StaticOutputs` struct are made of. Lets the `StaticOutputs` derive work from
/// a whole field *type*, so it never parses inside the generics nor maps a
/// data-type identifier by string.
pub trait StaticOutputPin: Sized {
    fn data_type() -> DataType;
    fn at(address: OutputPinAddress) -> Self;
}

/// Every `Dty*` marker qualifies (each implements `WithDataType`);
/// `TypedAtConstruction` deliberately does not - it has no static data type.
impl<K: StaticPinKind + WithDataType> StaticOutputPin for OutputPin<K> {
    fn data_type() -> DataType {
        K::data_type()
    }
    fn at(address: OutputPinAddress) -> Self {
        OutputPin::new(address)
    }
}

/// Anything convertible into a runtime-typed `OutputPin<TypedAtConstruction>` -
/// the erased handle the *pin-less* APIs need (they have no pin to connect
/// into): `set_output` stores its address, `new_connected` builds a
/// producer-mirroring pin *from* it, and `PinConnector` / `dyn InputPinView`
/// feed the object-safe connect path. A dedicated trait rather than
/// `Into<OutputPin<TypedAtConstruction>>` because the erasing blanket `From`
/// impls would overlap (coherence) with the same-type ones. Implemented by both
/// `OutputPin` flavors, `OutputPin`, and `OutputPins`. See `117-Typed Producers.md`.
pub trait IntoOutputPin {
    fn into_output_pin(self) -> OutputPin<TypedAtConstruction>;
}

impl<K: PinKind> IntoOutputPin for OutputPin<K> {
    fn into_output_pin(self) -> OutputPin<TypedAtConstruction> {
        OutputPin::new_typed(self.address, self.pin_type())
    }
}

/// A producer that can be wired into an `InputPin<K>` - powers the single
/// `InputPin::connect`, the way `Into` powers `.into()`. `Output` reflects *how*
/// the connection is checked: `()` for a statically-typed producer into a pin of
/// the same static kind (a wrong type is a compile error, nothing to return),
/// `Result<()>` when a runtime-typed end forces a connect-time `PinType` check.
/// The three `OutputPin` impls are disjoint by pin kind (`StaticPinKind`
/// markers vs `TypedAtConstruction`), which is exactly why a *single*
/// `connect` can keep the static path infallible - see `119-Unified Pin Connect.md`.
pub trait ConnectInto<K: PinKind> {
    type Output;
    fn connect_into(self, pin: &mut InputPin<K>) -> Self::Output;
}

/// Statically-typed producer into a pin of the *same* static kind: infallible.
impl<K: StaticPinKind> ConnectInto<K> for OutputPin<K> {
    type Output = ();
    fn connect_into(self, pin: &mut InputPin<K>) {
        pin.from = Some(self.address);
    }
}

/// Any producer into a runtime-typed pin: checked at connect time.
impl<K: PinKind> ConnectInto<TypedAtConstruction> for OutputPin<K> {
    type Output = Result<()>;
    fn connect_into(self, pin: &mut InputPin<TypedAtConstruction>) -> Result<()> {
        connect_checked(pin, self.address, self.pin_type())
    }
}

/// An image of one ValueType into a pin reading any: infallible, as each ValueType's
/// image is one (`PinType::connection_into`).
macro_rules! connect_image_of_a_kind_into_any {
    ($($marker:ty),*) => { $(
        impl ConnectInto<DtyAnyImage> for OutputPin<$marker> {
            type Output = ();
            fn connect_into(self, pin: &mut InputPin<DtyAnyImage>) {
                pin.from = Some(self.address);
            }
        }
    )* };
}
connect_image_of_a_kind_into_any!(DtyColorImage, DtyRadianceImage, DtyNumberImage);

/// An integer into a count: infallible, converted by `insert_conversions`
/// (`is_integer_into_count`).
impl ConnectInto<DtyCount> for OutputPin<DtyInteger> {
    type Output = ();
    fn connect_into(self, pin: &mut InputPin<DtyCount>) {
        pin.from = Some(self.address);
    }
}

/// Runtime-typed producer into a static pin: checked at connect time.
impl<K: StaticPinKind> ConnectInto<K> for OutputPin<TypedAtConstruction> {
    type Output = Result<()>;
    fn connect_into(self, pin: &mut InputPin<K>) -> Result<()> {
        connect_checked(pin, self.address, self.pin_type())
    }
}

/// Collapses a `ConnectInto::Output` into a plain `Result`, for an `add_*`/`set_*`
/// that can fail for a reason of its own (a name to resolve against the shader, a
/// slot to claim) and would otherwise hand back `Result<Result<()>>`. A statically
/// typed producer's `()` is always `Ok`. An `add_*` with no failure of its own
/// still returns `P::Output`. See `147-Color Attachments by Name.md`.
pub trait IntoConnectResult {
    fn into_connect_result(self) -> Result<()>;
}

impl IntoConnectResult for () {
    fn into_connect_result(self) -> Result<()> {
        Ok(())
    }
}

impl IntoConnectResult for Result<()> {
    fn into_connect_result(self) -> Result<()> {
        self
    }
}

/// The shared connect-time `PinType` check behind every fallible `ConnectInto`
/// impl and the object-safe `InputPinView::connect`.
fn connect_checked<K: PinKind>(
    pin: &mut InputPin<K>,
    address: OutputPinAddress,
    producer_type: PinType,
) -> Result<()> {
    if producer_type.connection_into(&pin.pin_type()).is_none() {
        return Err(user_error!(
            "cannot connect a {} producer to the '{}' pin, which expects {}",
            producer_type,
            pin.name,
            pin.pin_type()
        ));
    }
    pin.from = Some(address);
    Ok(())
}

/// `PinType::connection_into` for data: as it is (`DataType::connects_as_is`: an image of any
/// ValueType but depth into a pin reading any), or through a conversion `insert_conversions`
/// inserts.
fn data_connection_into(produced: &DataType, expected: &DataType) -> Option<Connection> {
    if produced.connects_as_is(expected) {
        Some(Connection::AsIs)
    } else {
        (is_implicit_value_conversion(produced, expected)
            || is_radiance_image_into_color_image(produced, expected)
            || is_integer_into_count(produced, expected))
        .then_some(Connection::Converted)
    }
}

/// Whether `produced` is an integer going into a count, which
/// `insert_conversions` converts (`HirCountFromInteger`): a count known on
/// the CPU.
pub(crate) fn is_integer_into_count(produced: &DataType, expected: &DataType) -> bool {
    *produced == DataType::INTEGER && *expected == DataType::COUNT
}

/// Whether `produced` is an image of `Radiance` going into a pin reading
/// one of `Color`, as it is otherwise: its encoding conversion shows it as
/// a `Color` as the pin's reader declares (`AcceptedEncodings::radiance_to_color`),
/// as a wire's default reading does (`insert_conversions`).
fn is_radiance_image_into_color_image(produced: &DataType, expected: &DataType) -> bool {
    let (Some(SlotType::Leaf(from)), Some(SlotType::Leaf(to))) =
        (produced.as_slot(), expected.as_slot())
    else {
        return false;
    };
    from.is_function_of_a_position_2d()
        && *from.value_type() == ValueType::Radiance
        && *to.value_type() == ValueType::Color
        && LeafType::new(ValueType::Color, from.form().clone(), from.wrappers())
            .is_ok_and(|shown| DataType::Slot(SlotType::Leaf(shown)).connects_as_is(expected))
}

/// The type of what `producer` outputs, which a placement binds a generic
/// input wired to it to (`slots::Interface::placement`): its pin's type, an
/// image of the ValueType its HirNode declares, or what a ValueFunction computes.
pub fn produced_slot_type(producer: &OutputPin<TypedAtConstruction>) -> Option<SlotType> {
    producer.pin_type().slot_type()
}

/// The type of the ImageData `producer` outputs - a ValueFunction's, the one it is baked into
/// ([`baked_data_type`]) - which a HirNode passing it through outputs too: our bug for
/// anything else.
pub(crate) fn image_data_type_of(producer: &OutputPin<TypedAtConstruction>) -> Result<LeafType> {
    let pin_type = producer.pin_type();
    let data_type = match &pin_type {
        PinType::Data(data_type) => data_type.clone(),
        PinType::ValueFunction(function) => baked_data_type(function, &DataType::ANY_IMAGE)?,
    };
    (image_data_leaf_type(&data_type).cloned())
        .with_internal_context(|| format!("an image was expected, not a {pin_type}"))
}

/// The type of the ImageData `data_type` declares; `None` for anything else.
pub(crate) fn image_data_leaf_type(data_type: &DataType) -> Option<&LeafType> {
    match data_type.as_slot()? {
        SlotType::Leaf(leaf) if leaf.is_function_of_a_position_2d() => Some(leaf),
        SlotType::Leaf(_) | SlotType::Bundle { .. } => None,
    }
}

/// Whether a single value of `produced` reaches a pin of `expected` through a conversion the
/// runtime performs without a wire choosing it: the plan [`implicit_value_conversion`] gives.
pub(crate) fn is_implicit_value_conversion(produced: &DataType, expected: &DataType) -> bool {
    implicit_value_conversion(produced, expected).is_some()
}

/// The plan a single value of `produced` takes into a pin of `expected` that no wire chose, the
/// one a wire between them resolves by default (`slots::ResolvedConversion::implicit_between`):
/// a subtype's. What `insert_conversions` inserts an `OpConvert` of.
pub(crate) fn implicit_value_conversion(
    produced: &DataType,
    expected: &DataType,
) -> Option<ResolvedConversion> {
    let (from, to) = (produced.as_slot()?, expected.as_slot()?);
    (produced != expected)
        .then(|| ResolvedConversion::implicit_between(from, to))
        .flatten()
}

/// An editable input pin. `from` is `None` while unplugged mid-edit; `codegen`
/// turns a plugged pin into a thin generated `InputPin<T>` and errors on an
/// unplugged pin. `K` is a `Dty*` marker (compile-time wiring safety) or
/// `TypedAtConstruction` (the `PinType` is stored, checked at connect time).
#[derive(Derivative)]
#[derivative(Debug(bound = ""), Clone(bound = ""))]
pub struct InputPin<K: PinKind> {
    pub from: Option<OutputPinAddress>,
    /// Wiring identity: unique within the HirNode, what `input_pin(name)` looks up.
    pub name: String,
    /// Human-readable display text (e.g. an ISF `LABEL`); not necessarily unique.
    pub label: Option<String>,
    pub description: Option<String>,
    /// What it takes when nothing is wired into it, which a frontend plugs a
    /// read of the value store with; `None` for a pin only a wire feeds.
    pub default: Option<Value>,
    pub editing_spec: EditingSpec,
    /// What part it plays: left unplugged, its graph forwards it to its own
    /// parameter of that role (`HirGraph::add_node`).
    pub role: Option<Role>,
    /// The encodings each of its leaf parts accepts, best first, and the
    /// storage it requires where it reads stored data, by its path
    /// (`SlotType::leaves`): the pin itself, at the root, unless it is a
    /// Bundle. The compiler converts what arrives in another encoding, and
    /// bakes what arrives in another format, or a function. Every part of a ValueType with
    /// an encoding choice (`ValueType::has_encoding_choice`) is listed,
    /// `AcceptedEncodings::Any` where it takes whatever arrives: a static pin
    /// cannot be built without it (`new_accepting`), a runtime-typed one is
    /// checked when compiling (`verify_declared_encodings`). A part of
    /// another ValueType listed nowhere takes what arrives.
    pub accepts: Vec<LeafAcceptance>,
    stored: K::Stored,
}

impl<K: PinKind> InputPin<K> {
    pub fn pin_type(&self) -> PinType {
        K::pin_type_of(&self.stored)
    }

    /// Wire a producer into this pin. The return type reflects how the check
    /// happens: `()` for a statically-typed producer into a pin of the same
    /// static kind (a mismatch is a compile error), `Result<()>` when a
    /// runtime-typed end forces a connect-time `PinType` check. Accepts an
    /// `OutputPin<K>`, so `pin.connect(graph.add_node(node))` needs no
    /// conversion. A multi-output `OutputPins` does not coerce: select its
    /// output with `output_pin()` / `output_pin_named(name)` first. See
    /// `ConnectInto` and `119-Unified Pin Connect.md`.
    pub fn connect<P: ConnectInto<K>>(&mut self, producer: P) -> P::Output {
        producer.connect_into(self)
    }

    pub fn with_label(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub fn with_description(mut self, description: impl Into<String>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// Starting at `default`, which keeps the pin's editing spec.
    pub fn with_default(mut self, default: Value) -> Self {
        self.default = Some(default);
        self
    }

    pub fn with_editing_spec(mut self, editing_spec: EditingSpec) -> Self {
        self.editing_spec = editing_spec;
        self
    }

    pub fn with_role(mut self, role: Role) -> Self {
        self.role = Some(role);
        self
    }

    /// For a leaf pin, requiring no format.
    pub fn with_accepts(mut self, accepts: AcceptedEncodings) -> Self {
        self.accepts = vec![(MemberPath::root(), accepts, None)];
        self
    }

    /// For a leaf pin: how it reads stored data, beside the encodings it accepts - any, where it
    /// declares none yet.
    pub fn with_storage(mut self, storage: StorageRequirement) -> Self {
        match self.accepts.iter_mut().find(|(path, ..)| path.is_root()) {
            Some((_, _, required)) => *required = Some(storage),
            None => {
                (self.accepts).push((MemberPath::root(), AcceptedEncodings::Any, Some(storage)))
            }
        }
        self
    }

    /// Each of its parts of a ValueType with an encoding choice that declares
    /// nothing yet accepting `accepts`, as `OutputPinSpec::with_part_produces`
    /// does: a Bundle passing them through (a Table's rows kept, sorted,
    /// filtered) takes `AcceptedEncodings::Any`.
    pub fn with_part_accepts(mut self, accepts: AcceptedEncodings) -> Self {
        for path in self.pin_type().parts_with_encoding_choice() {
            if !self.accepts.iter().any(|(at, ..)| *at == path) {
                self.accepts.push((path, accepts.clone(), None));
            }
        }
        self
    }

    /// Whether the pin plays the inherited `role`.
    pub fn plays(&self, role: &InheritedRole) -> bool {
        // TODO(Slots) once a scene has several outputs, a render-size role
        // scoped to some of them (`for_outputs`) should match only a pin
        // scoped to the same outputs; equality matches nothing else.
        self.role.as_ref().and_then(Role::inherited) == Some(role)
    }

    /// The same pin with its type a value, every other field kept.
    pub fn erase(self) -> InputPin<TypedAtConstruction> {
        InputPin {
            stored: K::pin_type_of(&self.stored),
            from: self.from,
            name: self.name,
            label: self.label,
            description: self.description,
            default: self.default,
            editing_spec: self.editing_spec,
            role: self.role,
            accepts: self.accepts,
        }
    }
}

impl<K: StaticPinKind<Declaration = NoEncodingChoice>> InputPin<K> {
    /// A fresh unplugged statically-typed pin, carrying its ValueType's default
    /// (`StaticPinKind::editable_default`); call `.connect()` to wire it.
    /// Codegen errors if it is left unplugged. Operations build their pins (and
    /// own their names) in a `new()` constructor; see `89-Operation Pin Constructors.md`.
    /// Only for a ValueType without an encoding choice: a pin of another declares
    /// what it accepts (`new_accepting`).
    ///
    /// ```compile_fail
    /// use compiler::pin::InputPin;
    /// use runtime::operations::prelude::DtyColor;
    /// let _ = InputPin::<DtyColor>::new("color");
    /// ```
    pub fn new(name: impl Into<String>) -> Self {
        Self::unplugged(name, Vec::new())
    }
}

impl<K: StaticPinKind<Declaration = DeclaresEncoding>> InputPin<K> {
    /// `new`, for a ValueType whose encoding has a choice beyond its format
    /// (`ValueType::has_encoding_choice`): a leaf pin accepting `accepts`.
    pub fn new_accepting(name: impl Into<String>, accepts: AcceptedEncodings) -> Self {
        Self::unplugged(name, vec![(MemberPath::root(), accepts, None)])
    }
}

impl<K: StaticPinKind<Declaration = DeclaresEncoding> + StaticValueType> InputPin<K> {
    /// `new_accepting` what a CPU value of its ValueType holds
    /// (`AcceptedEncodings::of_cpu_value`): a CPU op's pin.
    pub fn new_accepting_cpu_value(name: impl Into<String>) -> Self {
        Self::new_accepting(name, AcceptedEncodings::of_cpu_value(K::KIND))
    }
}

impl<K: StaticPinKind> InputPin<K> {
    /// `new` for a pin generic over its ValueType, which may have an encoding
    /// choice: each of its parts of such a ValueType accepting `accepts`.
    pub fn new_accepting_parts(name: impl Into<String>, accepts: AcceptedEncodings) -> Self {
        Self::unplugged(name, Vec::new()).with_part_accepts(accepts)
    }

    fn unplugged(name: impl Into<String>, accepts: Vec<LeafAcceptance>) -> Self {
        let (default, editing_spec) = K::editable_default().unzip();
        Self {
            from: None,
            name: name.into(),
            label: None,
            description: None,
            default,
            editing_spec: editing_spec.unwrap_or_default(),
            role: None,
            accepts,
            stored: (),
        }
    }
}

/// Only for a marker an output can carry: a pin reading any image hands out
/// no producer of no ValueType.
impl<K: StaticPinKind + WithDataType> InputPin<K> {
    /// The producer wired into this pin, if any - the inverse of `connect`. Lets
    /// a holder of a pin forward its connection into an API that takes a
    /// producer (e.g. a composite HirNode handing its `color_attachment` pin's producer
    /// to `HirRenderPass::add_color_attachment`).
    pub fn producer(&self) -> Option<OutputPin<K>> {
        self.from.map(OutputPin::new)
    }

    /// `producer()` for a pin the HirNode cannot expand without. Prefer it over
    /// spelling the message by hand: the pin already knows its name, so a
    /// hand-written one is a copy that can drift from the field identifier the
    /// derive named it after. See `157-Shared Compiler Helpers.md`.
    pub fn require_producer(&self) -> Result<OutputPin<K>> {
        self.producer().ok_or_else(|| unplugged(&self.name))
    }
}

impl InputPin<TypedAtConstruction> {
    /// The producer wired into this pin, if any - the runtime-typed counterpart
    /// of the statically-typed `producer()` above.
    pub fn producer(&self) -> Option<OutputPin<TypedAtConstruction>> {
        self.from
            .map(|address| OutputPin::new_typed(address, self.pin_type()))
    }

    /// The runtime-typed counterpart of the statically-typed `require_producer`.
    pub fn require_producer(&self) -> Result<OutputPin<TypedAtConstruction>> {
        self.producer().ok_or_else(|| unplugged(&self.name))
    }

    /// A fresh unplugged pin whose type is fixed here, at creation, carrying
    /// that type's default; wire it with `connect` (checked at connect time).
    /// A part of a ValueType with an encoding choice declares what it accepts
    /// (`with_accepts`, `with_part_accepts`), which compiling checks
    /// (`verify_declared_encodings`).
    pub fn new_typed(name: impl Into<String>, pin_type: impl Into<PinType>) -> Self {
        let pin_type = pin_type.into();
        // None of a ValueFunction of anything.
        let (default, editing_spec) = (pin_type.single_value_data().as_ref())
            .and_then(DataType::editable_default)
            .unzip();
        Self {
            from: None,
            name: name.into(),
            label: None,
            description: None,
            default,
            editing_spec: editing_spec.unwrap_or_default(),
            role: None,
            accepts: Vec::new(),
            stored: pin_type,
        }
    }

    /// The same pin, typed `data_type`: what a binding a pass writes into
    /// outputs, which its format says rather than its producer.
    pub(crate) fn typed_as(self, data_type: DataType) -> Self {
        Self {
            stored: data_type.into(),
            ..self
        }
    }

    /// A pin typed by (and connected to) its producer - for pin lists that
    /// mirror whatever producers they are given (bind-group entries), where the
    /// pin has no independent expected type to check against - each of its
    /// parts of a ValueType with an encoding choice accepting `accepts`.
    pub fn new_connected(
        name: impl Into<String>,
        producer: impl IntoOutputPin,
        accepts: AcceptedEncodings,
    ) -> Self {
        let producer = producer.into_output_pin();
        let mut pin = Self::new_typed(name, producer.pin_type()).with_part_accepts(accepts);
        pin.from = Some(producer.address);
        pin
    }
}

/// An `Option` pin spells absence as `None`, so a pin that exists and is
/// unplugged is a forgotten connection rather than a default - a bug in the
/// code that built the HirNode, since a UI plugs every pin the user leaves alone.
/// See `guidelines/ir-architecture.md`.
fn unplugged(pin_name: &str) -> Error {
    internal_error!("the '{pin_name}' pin is unplugged - connect it before expanding the node")
}

/// A fresh pin named `name`, wired to `producer`. Returns the pin plus the
/// connect result (`()` for a static producer, `Result<()>` for a
/// runtime-typed one - see `ConnectInto`).
pub fn connected_pin<K, P>(name: impl Into<String>, producer: P) -> (InputPin<K>, P::Output)
where
    K: StaticPinKind<Declaration = NoEncodingChoice>,
    P: ConnectInto<K>,
{
    let mut pin = InputPin::new(name);
    let result = pin.connect(producer);
    (pin, result)
}

/// Input pins, whatever holds them:
/// - a HirNode, derived with `#[derive(HirNode)]`;
/// - a `#[hir_node(pin_group)]` field of one, an enum whose variants hold their own pins;
/// - a bare `Vec<InputPin>`, pins wired as a HirNode's with no HirNode to hold them.
pub trait InputPinGroup {
    fn input_pins(&self) -> Vec<&dyn InputPinView>;
    fn input_pins_mut(&mut self) -> Vec<&mut dyn InputPinView>;

    fn input_pin(&mut self, name: &str) -> Result<PinConnector<'_>> {
        Ok(PinConnector {
            pin: self.input_pin_view_mut(name)?,
        })
    }

    /// Whether it has a pin named `name`: what a shader reflected into pins binds.
    fn has_input_pin(&self, name: &str) -> bool {
        (self.input_pins().iter()).any(|pin| pin.name() == name)
    }

    /// The pin named `name`, erased, to read.
    fn input_pin_view(&self, name: &str) -> Result<&dyn InputPinView> {
        let pins = self.input_pins();
        let names: Vec<String> = pins.iter().map(|pin| pin.name().to_owned()).collect();
        match pins.into_iter().find(|pin| pin.name() == name) {
            Some(pin) => Ok(pin),
            None => Err(no_input_pin_named(name, &names)),
        }
    }

    /// The pin named `name`, erased: what [`Self::input_pin`] connects through.
    fn input_pin_view_mut(&mut self, name: &str) -> Result<&mut dyn InputPinView> {
        // Collected up front so the error can list them: `input_pins_mut`
        // borrows `self` mutably, so the names can't be gathered afterwards.
        let names: Vec<String> = self
            .input_pins()
            .iter()
            .map(|pin| pin.name().to_owned())
            .collect();
        let pin = self
            .input_pins_mut()
            .into_iter()
            .find(|pin| pin.name() == name);
        match pin {
            Some(pin) => Ok(pin),
            None => Err(no_input_pin_named(name, &names)),
        }
    }
}

/// The error for a HirNode of the pins `names` having none named `name`: our code picks the pin
/// names.
fn no_input_pin_named(name: &str, names: &[String]) -> Error {
    internal_error!(
        "no input pin named '{name}'. These pins are: {}",
        list_by_similarity(name, names.iter().map(String::as_str))
    )
}

impl<K: PinKind> InputPinGroup for Vec<InputPin<K>> {
    fn input_pins(&self) -> Vec<&dyn InputPinView> {
        (self.iter()).map(|pin| pin as &dyn InputPinView).collect()
    }

    fn input_pins_mut(&mut self) -> Vec<&mut dyn InputPinView> {
        (self.iter_mut())
            .map(|pin| pin as &mut dyn InputPinView)
            .collect()
    }
}

pub use ir_derive::InputPinGroup;

/// Object-safe view of an IR input pin, so the editor can iterate a HirNode's pins
/// uniformly (`Vec<&dyn InputPinView>` / `&mut`) regardless of their types.
/// Wire through the view with `connect` (the generic method on `dyn
/// InputPinView` below), checked like everywhere else - there is no unchecked setter.
pub trait InputPinView {
    fn name(&self) -> &str;
    /// Display text - falls back to `name` when no explicit label was set.
    fn label(&self) -> &str;
    fn description(&self) -> Option<&str>;
    fn pin_type(&self) -> PinType;
    fn default_value(&self) -> Option<&Value>;
    fn editing_spec(&self) -> &EditingSpec;
    fn role(&self) -> Option<&Role>;
    fn accepts(&self) -> &[LeafAcceptance];
    fn from(&self) -> Option<OutputPinAddress>;
    /// What it accepts at its root, a leaf pin's encodings; `None` where
    /// it declares nothing there (a Bundle's parts list theirs at their own
    /// paths).
    fn root_accepts(&self) -> Option<&AcceptedEncodings> {
        self.accepts()
            .iter()
            .find_map(|(path, accepts, _)| path.is_root().then_some(accepts))
    }
    /// The storage it requires at its root, where a leaf pin reads stored data.
    fn root_storage(&self) -> Option<&StorageRequirement> {
        self.accepts()
            .iter()
            .find_map(|(path, _, storage)| path.is_root().then_some(storage.as_ref())?)
    }
    /// The formats its root's storage requirement allows, where it has one.
    fn root_formats(&self) -> Option<&StorageFormats> {
        StorageRequirement::formats_of(self.root_storage())
    }
    /// Whether it plays an inherited role: its caller fills it.
    fn is_inherited(&self) -> bool {
        self.role().is_some_and(Role::is_inherited)
    }
    /// The object-safe connect primitive: a type-erased pin can only be checked
    /// at connect time. It takes the already-erased producer because object-safe
    /// methods can't be generic - prefer the generic `connect` below, which
    /// erases any producer for you and calls this.
    fn connect_dyn(&mut self, producer: OutputPin<TypedAtConstruction>) -> Result<()>;
    /// A function wired into it is baked at `resolution`, not at what its storage requirement
    /// says: what a wire chose (`slots::Conversion::resolution`). An internal error where it
    /// requires no storage at its root.
    fn bake_at(&mut self, resolution: ResolutionSource) -> Result<()>;
}

impl dyn InputPinView + '_ {
    /// Wire any producer into a type-erased pin - erases it via `IntoOutputPin`
    /// (a statically-typed `OutputPin<Dty_>` keeps its data type) and
    /// connect-checks. The `dyn` counterpart of `InputPin::connect`, so callers
    /// iterating `input_pins_mut()` write `pin.connect(producer)` with no manual
    /// `.into_output_pin()`.
    pub fn connect(&mut self, producer: impl IntoOutputPin) -> Result<()> {
        self.connect_dyn(producer.into_output_pin())
    }
}

impl<K: PinKind> InputPinView for InputPin<K> {
    fn name(&self) -> &str {
        &self.name
    }
    fn label(&self) -> &str {
        self.label.as_deref().unwrap_or(&self.name)
    }
    fn description(&self) -> Option<&str> {
        self.description.as_deref()
    }
    fn pin_type(&self) -> PinType {
        self.pin_type()
    }
    fn default_value(&self) -> Option<&Value> {
        self.default.as_ref()
    }
    fn editing_spec(&self) -> &EditingSpec {
        &self.editing_spec
    }
    fn role(&self) -> Option<&Role> {
        self.role.as_ref()
    }
    fn accepts(&self) -> &[LeafAcceptance] {
        &self.accepts
    }
    fn from(&self) -> Option<OutputPinAddress> {
        self.from
    }
    fn connect_dyn(&mut self, producer: OutputPin<TypedAtConstruction>) -> Result<()> {
        // Direct check (not the inherent `connect`, whose `ConnectInto<K>` bound
        // isn't provable for a fully generic `K`); same check either way.
        connect_checked(self, producer.address, producer.pin_type())
    }
    fn bake_at(&mut self, resolution: ResolutionSource) -> Result<()> {
        let storage = (self.accepts.iter_mut())
            .find_map(|(path, _, storage)| path.is_root().then_some(storage.as_mut())?)
            .with_internal_context(|| {
                format!(
                    "a bake's resolution chosen for '{}', which reads no stored data",
                    self.name
                )
            })?;
        storage.resolution = resolution;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hir_graph::HirNode;
    use runtime::operations::prelude::DtyNumber;

    /// The compiler converts a single value by itself only where `slots::plug` asks the user
    /// nothing, and as a wire would: every pair of ValueTypes it connects converted is one whose
    /// wire resolves by default the plan the compiler inserts (`ResolvedConversion::implicit_between`),
    /// so a hand-built graph or an importer gets no conversion a wire would not.
    #[test]
    fn the_compiler_converts_no_single_value_a_wire_would_not() {
        use slots::{Plug, PlugEnd, PlugTo, ResolvedConversion, plug};
        use strum::IntoEnumIterator;
        for from in ValueType::iter() {
            for to in ValueType::iter() {
                let (from_slot, to_slot) = (SlotType::single(from), SlotType::single(to));
                let produced = PinType::Data(DataType::Slot(from_slot.clone()));
                let expected = PinType::Data(DataType::Slot(to_slot.clone()));
                if produced.connection_into(&expected) != Some(Connection::Converted) {
                    continue;
                }
                let Plug::Allowed(offer) = plug(PlugEnd::new(&from_slot), PlugTo::new(&to_slot))
                else {
                    panic!("{from:?} into {to:?}: converted by the compiler, refused on a wire");
                };
                assert_eq!(
                    offer.resolved(&offer.default_choice()).ok(),
                    ResolvedConversion::implicit_between(&from_slot, &to_slot),
                    "{from:?} into {to:?}: converted by the compiler, chosen on a wire"
                );
            }
        }
    }

    /// `connect` accepts a matching producer and rejects a `DataType` mismatch.
    #[test]
    fn connect_checks_the_data_type() {
        let producer = OutputPin::new_typed(OutputPinAddress::new(NodeIndex(0)), DataType::NUMBER);

        let mut matching = InputPin::new_typed("a", DataType::NUMBER);
        assert!(matching.connect(producer.clone()).is_ok());
        assert_eq!(matching.from, Some(OutputPinAddress::new(NodeIndex(0))));

        let mut mismatching = InputPin::new_typed("b", DataType::COLOR_IMAGE);
        assert!(mismatching.connect(producer).is_err());
    }

    /// The connection rule's four cases: data into data, a ValueFunction into one of a supertype
    /// whatever its encoding, a single value into a ValueFunction of its ValueType - as it is, or
    /// converted from a subtype - and a ValueFunction into data only as an image it is baked into.
    #[test]
    fn connection_into_takes_data_functions_and_single_values_as_functions() {
        use slots::{AlphaEncoding, Encoding};
        let number = Encoding::Number;
        let color = |alpha| Encoding::linear_color(alpha);
        let function = |encoding: Encoding, form| {
            PinType::ValueFunction(ValueFunctionType {
                encoding: encoding.into(),
                form,
            })
        };
        let number_image = function(number, Form::FUNCTION_OF_A_POSITION_2D);
        let data = |data_type: DataType| PinType::Data(data_type);
        let (as_is, converted) = (Some(Connection::AsIs), Some(Connection::Converted));

        // A subtype of `Number`.
        let integer = data(DataType::INTEGER);

        assert_eq!(
            data(DataType::NUMBER).connection_into(&data(DataType::NUMBER)),
            as_is
        );
        assert_eq!(integer.connection_into(&data(DataType::NUMBER)), converted);
        assert_eq!(
            data(DataType::COLOR_IMAGE).connection_into(&data(DataType::NUMBER)),
            None
        );

        assert_eq!(number_image.connection_into(&number_image), as_is);
        assert_eq!(
            function(number, Form::Value).connection_into(&number_image),
            as_is
        );
        assert_eq!(
            number_image.connection_into(&function(number, Form::Value)),
            None
        );
        assert_eq!(
            function(
                color(AlphaEncoding::Straight),
                Form::FUNCTION_OF_A_POSITION_2D
            )
            .connection_into(&function(
                color(AlphaEncoding::Premultiplied),
                Form::FUNCTION_OF_A_POSITION_2D
            )),
            as_is
        );
        assert_eq!(
            function(
                color(AlphaEncoding::Premultiplied),
                Form::FUNCTION_OF_A_POSITION_2D
            )
            .connection_into(&number_image),
            None
        );

        assert_eq!(data(DataType::NUMBER).connection_into(&number_image), as_is);
        assert_eq!(integer.connection_into(&number_image), converted);
        assert_eq!(
            data(DataType::NUMBER_BUFFER).connection_into(&number_image),
            None
        );
        assert_eq!(
            data(DataType::NUMBER_IMAGE).connection_into(&number_image),
            converted
        );
        assert_eq!(
            data(DataType::NUMBER_IMAGE).connection_into(&function(number, Form::Value)),
            None
        );

        assert_eq!(
            number_image.connection_into(&data(DataType::NUMBER_IMAGE)),
            converted
        );
        assert_eq!(number_image.connection_into(&data(DataType::NUMBER)), None);
        assert_eq!(
            number_image.connection_into(&data(DataType::NUMBER_BUFFER)),
            None
        );
        assert_eq!(
            function(number, Form::Value).connection_into(&data(DataType::NUMBER)),
            None
        );
    }

    /// A shape reaches a colour or a number drawn, as a function or once baked into an image; a
    /// length, which would read its distance, not; a single distance, which no pixel spreads, is
    /// drawn into nothing.
    #[test]
    fn a_shape_is_converted_into_a_colour_or_a_number_drawn() {
        use slots::{AlphaEncoding, Encoding};
        let function = |encoding: Encoding, form| {
            PinType::ValueFunction(ValueFunctionType {
                encoding: encoding.into(),
                form,
            })
        };
        let distance = Encoding::SignedDistance;
        let color = Encoding::linear_color(AlphaEncoding::Premultiplied);
        let shape = function(distance, Form::FUNCTION_OF_A_POSITION_2D);
        let converted = Some(Connection::Converted);

        assert_eq!(
            shape.connection_into(&function(color, Form::FUNCTION_OF_A_POSITION_2D)),
            converted
        );
        assert_eq!(
            shape.connection_into(&PinType::Data(DataType::COLOR_IMAGE)),
            converted
        );
        assert_eq!(
            shape.connection_into(&PinType::Data(DataType::ANY_IMAGE)),
            converted
        );
        assert_eq!(
            shape.connection_into(&function(Encoding::Number, Form::FUNCTION_OF_A_POSITION_2D)),
            converted
        );
        assert_eq!(
            shape.connection_into(&function(Encoding::Length, Form::FUNCTION_OF_A_POSITION_2D)),
            None
        );
        assert_eq!(
            function(distance, Form::Value).connection_into(&function(color, Form::Value)),
            None
        );
    }

    /// A number reaches a length through no conversion the compiler inserts by itself, as data or
    /// as a function: it may be negative, which only an explicit conversion fits into the length's
    /// domain. A length reaches no number either.
    #[test]
    fn a_number_reaches_a_length_only_converted_explicitly() {
        use slots::Encoding;
        let function = |encoding: Encoding, form| {
            PinType::ValueFunction(ValueFunctionType {
                encoding: encoding.into(),
                form,
            })
        };
        let number = Encoding::Number;
        let length = Encoding::Length;
        for (from, to) in [
            (DataType::NUMBER, DataType::LENGTH),
            (DataType::INTEGER, DataType::LENGTH),
            (DataType::LENGTH, DataType::NUMBER),
        ] {
            assert_eq!(
                PinType::Data(from).connection_into(&PinType::Data(to)),
                None
            );
        }
        for form in [Form::Value, Form::FUNCTION_OF_A_POSITION_2D] {
            assert_eq!(
                function(number, form.clone()).connection_into(&function(length, form.clone())),
                None
            );
        }
        assert_eq!(
            function(length, Form::Value).connection_into(&function(number, Form::Value)),
            None
        );
    }

    /// A shape, or any image, is baked into what an image reader takes: drawn as a colour, into
    /// a reader of colours, of light, or of any image - a stored shape nothing could read; a
    /// constant function filling the image.
    #[test]
    fn a_bake_s_value_type_is_what_its_reader_reads() {
        use slots::{AlphaEncoding, Encoding};
        let function = |encoding: Encoding, form| ValueFunctionType {
            encoding: encoding.into(),
            form,
        };
        let shape = function(Encoding::SignedDistance, Form::FUNCTION_OF_A_POSITION_2D);
        for reader in [
            DataType::COLOR_IMAGE,
            DataType::RADIANCE_IMAGE,
            DataType::ANY_IMAGE,
        ] {
            assert_eq!(
                baked_value_type(&shape, &reader),
                Some(ValueType::Color),
                "{reader}"
            );
        }
        // A level is baked as the grey a colour input reads it as.
        let numbers = function(Encoding::Number, Form::FUNCTION_OF_A_POSITION_2D);
        assert_eq!(
            baked_value_type(&numbers, &DataType::COLOR_IMAGE),
            Some(ValueType::Color)
        );
        assert_eq!(baked_value_type(&numbers, &DataType::NUMBER), None);
        let red = function(
            Encoding::linear_color(AlphaEncoding::Premultiplied),
            Form::Value,
        );
        assert_eq!(
            baked_value_type(&red, &DataType::ANY_IMAGE),
            Some(ValueType::Color)
        );
    }

    /// Opacities are baked as white at their alpha into a reader of colours, and stay opacities
    /// for a reader of opacities.
    #[test]
    fn opacities_are_baked_as_colours_only_where_no_opacity_is_read() {
        use slots::{Encoding, LeafType};
        let opacities = ValueFunctionType {
            encoding: Encoding::Opacity.into(),
            form: Form::FUNCTION_OF_A_POSITION_2D,
        };
        assert_eq!(
            baked_value_type(&opacities, &DataType::COLOR_IMAGE),
            Some(ValueType::Color)
        );
        let opacity_image = DataType::Slot(SlotType::Leaf(LeafType::of(
            ValueType::Opacity,
            Form::FUNCTION_OF_A_POSITION_2D,
        )));
        assert_eq!(
            baked_value_type(&opacities, &opacity_image),
            Some(ValueType::Opacity)
        );
    }

    /// A ValueFunction input taking a single value is edited as one, from its leaf's default; one
    /// taking a function of a position has nothing to edit.
    #[test]
    fn a_function_input_of_a_single_value_has_an_editable_default() {
        use slots::Encoding;
        let number = |form| {
            InputPin::new_typed(
                "radius",
                PinType::ValueFunction(ValueFunctionType {
                    encoding: Encoding::Number.into(),
                    form,
                }),
            )
        };
        assert!(matches!(
            number(Form::Value).default,
            Some(Value::Number(_))
        ));
        assert!(number(Form::FUNCTION_OF_A_POSITION_2D).default.is_none());
    }

    /// A part that already declares what it accepts keeps it: a generic
    /// contract's listed members stay as listed (`argument_pin`).
    #[test]
    fn part_accepts_fill_only_what_declares_nothing() {
        let declared = AcceptedEncodings::of_cpu_value(slots::ValueType::Color);
        let pin = InputPin::new_typed("a", DataType::COLOR_IMAGE)
            .with_accepts(declared.clone())
            .with_part_accepts(AcceptedEncodings::Any);
        assert_eq!(pin.accepts, vec![(MemberPath::root(), declared, None)]);
    }

    /// A pin reading any image (`DtyAnyImage`) takes an image of any ValueType but
    /// depth, never a missing one; an image of `Radiance` connects into a
    /// pin of `Color`, which shows it as one as its reader declares, but not
    /// one of another ValueType; a pin of `Radiance` takes a `Color`, never a
    /// normal map.
    #[test]
    fn any_image_connects_into_a_pin_reading_any_and_radiance_into_color() {
        use slots::ValueType;
        let image_of = |value_type| {
            DataType::Slot(SlotType::Leaf(
                LeafType::function_of_a_position_2d(value_type).with_alpha(),
            ))
        };
        let address = OutputPinAddress::new(NodeIndex(0));
        let connects = |pin_type: DataType, produced: DataType| {
            InputPin::new_typed("a", pin_type)
                .connect(OutputPin::new_typed(address, produced))
                .is_ok()
        };

        for value_type in [ValueType::Color, ValueType::Radiance, ValueType::Vector4] {
            assert!(
                connects(DataType::ANY_IMAGE, image_of(value_type)),
                "{value_type:?}"
            );
        }
        assert!(!connects(DataType::ANY_IMAGE, DataType::DEPTH_IMAGE));
        assert!(!connects(
            DataType::ANY_IMAGE,
            DataType::COLOR_IMAGE.optional()
        ));
        assert!(connects(DataType::COLOR_IMAGE, DataType::RADIANCE_IMAGE));
        assert!(!connects(
            DataType::COLOR_IMAGE,
            image_of(ValueType::Vector4)
        ));
        assert!(!connects(
            DataType::COLOR_IMAGE,
            DataType::Slot(SlotType::Leaf(LeafType::single(ValueType::Radiance)))
        ));
        assert!(connects(DataType::RADIANCE_IMAGE, DataType::COLOR_IMAGE));
        assert!(!connects(
            DataType::RADIANCE_IMAGE,
            image_of(ValueType::Vector4)
        ));
        assert!(!connects(DataType::RADIANCE_IMAGE, DataType::ANY_IMAGE));
    }

    /// A static producer erases into a dynamic connect, keeping its data type.
    #[test]
    fn static_producer_erases_and_is_checked() {
        use runtime::operations::prelude::DtyNumber;
        let producer = OutputPin::<DtyNumber>::new(OutputPinAddress::new(NodeIndex(3)));
        let mut pin = InputPin::new_typed("a", DataType::NUMBER);
        assert!(pin.connect(producer).is_ok());
        assert_eq!(pin.from, Some(OutputPinAddress::new(NodeIndex(3))));
    }

    /// A registered Rust enum's pin carries its full dropdown from construction
    /// (options from `EnumValueBridge::variants()`, first variant as default) -
    /// unlike a bare `DataType::ENUM` pin, which carries no default (the
    /// options are unknowable from the data type alone).
    #[test]
    fn registered_enum_pin_carries_its_dropdown() {
        use runtime::operations::prelude::{DtyResizePlacement, ResizePlacement};
        use slots::prelude::EnumValueBridge;

        let pin = InputPin::<DtyResizePlacement>::new("placement");
        assert_eq!(
            pin.editing_spec.options().len(),
            ResizePlacement::variants().len()
        );
        let Some(Value::Enum(default)) = &pin.default else {
            panic!("expected a default on a registered enum pin");
        };
        assert_eq!(default.as_str(), Some("Fit"));

        assert!(
            InputPin::new_typed("mode", DataType::ENUM)
                .default
                .is_none()
        );
    }

    /// One of each pin shape, so the derive's handling of all three is observable.
    #[derive(Debug, HirNode)]
    struct HirPinShapes {
        plain: InputPin<DtyNumber>,
        optional: Option<InputPin<DtyNumber>>,
        many: Vec<InputPin<DtyNumber>>,
    }

    impl HirPinShapes {
        fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
            Vec::new()
        }
    }

    /// What lets a HirNode reflecting a shader hand `DECLARED_PIN_NAMES` to the
    /// reflection as its reserved-name list: it holds the pins named after a field
    /// and *only* those. A `Vec` pin's names come from data the shader supplies, so
    /// reserving one would reject an input that legitimately bears that name; an
    /// optional pin is still field-named, so omitting it would let a shader input
    /// shadow the pin.
    #[test]
    fn declared_pin_names_holds_the_field_named_pins_and_not_the_data_named_ones() {
        assert_eq!(HirPinShapes::DECLARED_PIN_NAMES, ["plain", "optional"]);
    }

    /// `_with_pins!` supplies every field-named pin, so a constructor only writes
    /// the fields the derive can't know - a `Vec` pin's contents included.
    #[test]
    fn with_pins_supplies_the_plain_and_optional_pins() {
        let node = hir_pin_shapes_with_pins!({ many: Vec::new() });
        assert_eq!(node.plain.name, "plain");
        assert!(node.optional.is_none());
    }
}

/// A producer's output, for the editor to enumerate; the type lets the UI
/// color/validate the pin.
#[derive(Debug, Clone)]
pub struct OutputPinSpec {
    pub name: String,
    pub pin_type: PinType,
    /// The encoding each of its leaf parts produces, by its path
    /// (`SlotType::leaves`): with its format where it fixes stored data
    /// (`ProducedEncoding::Fixed` of a `Held::Stored`). A part of a
    /// ValueType with an encoding choice is listed,
    /// `ProducedEncoding::AtRuntime` when only the data knows it
    /// (`verify_declared_encodings`).
    pub produces: Vec<LeafProduction>,
}

impl OutputPinSpec {
    pub fn new(name: impl Into<String>, pin_type: impl Into<PinType>) -> Self {
        Self {
            name: name.into(),
            pin_type: pin_type.into(),
            produces: Vec::new(),
        }
    }

    pub fn with_produces(self, produces: Vec<LeafProduction>) -> Self {
        Self { produces, ..self }
    }

    /// For a leaf output.
    pub fn producing(self, encoding: ProducedEncoding) -> Self {
        self.with_produces(vec![(MemberPath::root(), encoding)])
    }

    /// For a leaf output storing data as `stored`.
    pub fn storing(self, stored: Stored) -> Self {
        self.holding(Held::Stored(stored))
    }

    /// For a leaf output of data held as `held`.
    pub fn holding(self, held: Held) -> Self {
        self.producing(ProducedEncoding::Fixed(held))
    }

    /// Each of its parts of a ValueType with an encoding choice that declares
    /// nothing yet produced as `produces` says of its type.
    pub fn with_part_produces(mut self, produces: impl Fn(&LeafType) -> ProducedEncoding) -> Self {
        let Some(slot_type) = self.pin_type.as_data_slot() else {
            return self;
        };
        for (path, part) in slot_type.leaves() {
            let declared = self.produces.iter().any(|(at, _)| *at == path);
            if part.value_type().has_encoding_choice() && !declared {
                self.produces.push((path, produces(&part)));
            }
        }
        self
    }

    /// Each of its parts held as `held` gives of its type; produced at runtime where `held`
    /// gives nothing.
    pub fn with_part_held(self, held: impl Fn(&LeafType) -> Option<Held>) -> Self {
        self.with_part_produces(|part| {
            held(part).map_or(ProducedEncoding::AtRuntime, ProducedEncoding::Fixed)
        })
    }

    /// Each of its parts a CPU value, in the encoding a value holds it in
    /// (`ProducedEncoding::of_cpu_value`).
    pub fn producing_cpu_values(self) -> Self {
        self.with_part_produces(|part| ProducedEncoding::of_cpu_value(*part.value_type()))
    }
}

/// What an output produces when it is what its input pin `name` received:
/// known at runtime only for a pin no slot id names.
pub(crate) fn same_as_pin(name: &str) -> ProducedEncoding {
    SlotId::new(name).map_or(ProducedEncoding::AtRuntime, ProducedEncoding::SameAs)
}

/// What an output produces when it is the encoding its input pin `name`
/// holds as its value: known at runtime only for a pin no slot id names.
pub(crate) fn named_by_pin(name: &str) -> ProducedEncoding {
    SlotId::new(name).map_or(ProducedEncoding::AtRuntime, ProducedEncoding::NamedBy)
}

/// A HirNode's outputs as a named producer set - what inserting a HirNode whose
/// output set is only known at build time hands back (a render pass, one image
/// per color attachment added; a graph; a composite whose outputs depend on its
/// input data). Address-free by construction: each entry is already a producer,
/// so it serves a multi-output *composite* - whose outputs sit at unrelated
/// addresses after expansion - as well as a multi-output atomic.
/// See `122-NodeHandle No Implicit Coercion.md` and, for the accessor names,
/// `137-Graph Builders as Nodes.md`.
#[derive(Debug, Clone, Default)]
pub struct OutputPins(Vec<(String, OutputPin<TypedAtConstruction>)>);

impl OutputPins {
    /// The outputs of a just-inserted HirNode, in declaration order.
    pub fn of_node(node: NodeIndex, added: &dyn HirNode) -> Self {
        Self::at_node(node, &added.output_pin_specs())
    }

    /// One producer per declared output, addressed at `node`.
    pub fn at_node(node: NodeIndex, specs: &[OutputPinSpec]) -> Self {
        Self(
            specs
                .iter()
                .enumerate()
                .map(|(output, spec)| {
                    (
                        spec.name.clone(),
                        OutputPin::new_typed(
                            OutputPinAddress { node, output },
                            spec.pin_type.clone(),
                        ),
                    )
                })
                .collect(),
        )
    }

    pub fn new(outputs: Vec<(String, OutputPin<TypedAtConstruction>)>) -> Self {
        Self(outputs)
    }

    /// The HirNode's one output pin. A HirNode exposing several must select one by
    /// name (`output_pin_named`); this errs unless there is exactly one.
    pub fn output_pin(&self) -> Result<OutputPin<TypedAtConstruction>> {
        match self.0.as_slice() {
            [(_, producer)] => Ok(producer.clone()),
            outputs => Err(internal_error!(
                "output_pin() needs exactly one output but the node has {}; select one with output_pin_named(name)",
                outputs.len()
            )),
        }
    }

    /// The output pin named `name`. Errs if there is none.
    pub fn output_pin_named(&self, name: &str) -> Result<OutputPin<TypedAtConstruction>> {
        self.0
            .iter()
            .find(|(output_name, _)| output_name == name)
            .map(|(_, producer)| producer.clone())
            .ok_or_else(|| {
                internal_error!(
                    "no output named '{name}'. These outputs are: {}",
                    list_by_similarity(
                        name,
                        self.0.iter().map(|(output_name, _)| output_name.as_str())
                    )
                )
            })
    }

    /// The output at slot `index` (the order `output_pin_specs()` declares).
    pub fn at(&self, index: usize) -> Result<OutputPin<TypedAtConstruction>> {
        self.0
            .get(index)
            .map(|(_, producer)| producer.clone())
            .ok_or_else(|| {
                internal_error!(
                    "output slot {index} is out of range ({} outputs)",
                    self.0.len()
                )
            })
    }

    /// Each output's name and producer, in declaration order.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &OutputPin<TypedAtConstruction>)> {
        self.0
            .iter()
            .map(|(name, producer)| (name.as_str(), producer))
    }

    /// Names and types, for checking against a HirNode's declared `output_pin_specs()`.
    pub fn specs(&self) -> Vec<OutputPinSpec> {
        self.0
            .iter()
            .map(|(name, producer)| OutputPinSpec::new(name.clone(), producer.pin_type()))
            .collect()
    }
}

/// A located input pin, handed out by `InputPinGroup::input_pin` for fluent
/// by-name wiring: `node.input_pin("x")?.connect(producer)`. The dynamic
/// mirror of a fixed-arity HirNode's typed pin field - always a valid pin
/// (existence is checked at lookup), so only the connect-time type check can
/// fail. See `106-Compile Functions Return IrNode.md`.
pub struct PinConnector<'a> {
    pub(crate) pin: &'a mut dyn InputPinView,
}

impl PinConnector<'_> {
    pub fn pin_type(&self) -> PinType {
        self.pin.pin_type()
    }

    pub fn connect(self, producer: impl IntoOutputPin) -> Result<()> {
        self.pin.connect(producer)
    }

    /// See [`InputPinView::bake_at`].
    pub fn bake_at(&mut self, resolution: ResolutionSource) -> Result<()> {
        self.pin.bake_at(resolution)
    }
}
