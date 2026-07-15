use std::marker::PhantomData;
use values::prelude::EnumValueBridge;

/// Index of an operation in `OpSequenceDesc::operations` (topological order).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct OpIndex(pub usize);

/// Index of a source in `OpSequenceDesc::sources` (an unordered pool).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SourceIndex(pub usize);

/// Where a lowered input pin gets its value: a cached operation output (which
/// creates a toposort edge + is gathered), or a source resolved on reference (no
/// edge). The lowered counterpart of compiler-backend's `OutputPinAddress`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OutputPinRef {
    Operation { op: OpIndex, output: usize },
    Source(SourceIndex),
}

/// The kind of typing an IR pin/producer carries: a `dtype::*` marker (data type
/// known at Rust compile time, nothing stored) or `TypedAtConstruction` (data
/// type fixed when the pin is created, stored as a `DataType`). `Stored` is the
/// per-pin payload that yields the data type: `()` for a `dtype` marker (it
/// comes from `WithDataType::DATA_TYPE`), `DataType` for `TypedAtConstruction`.
pub trait PinKind {
    type Stored: Copy + std::fmt::Debug + PartialEq + Eq + std::hash::Hash;
    fn data_type_of(stored: &Self::Stored) -> DataType;
}

/// `WithDataType` + `PinKind` for one static `dtype` marker. Per marker, not a
/// blanket `impl<T: WithDataType> PinKind for T`, which would coherence-conflict
/// with the `TypedAtConstruction` impl.
macro_rules! impl_static_pin_kind {
    // `Enum` is the generic `dtype::Enum<E>`; its impls are hand-written below.
    (Enum) => {};
    ($($marker:ident),* $(,)?) => { $(
        impl WithDataType for dtype::$marker { const DATA_TYPE: DataType = DataType::$marker; }
        impl PinKind for dtype::$marker {
            type Stored = ();
            fn data_type_of(_: &()) -> DataType { DataType::$marker }
        }
    )* };
}

/// One nullary marker struct for a `Value` kind - except `Enum`, which is
/// generic over its concrete Rust enum and hand-written in `dtype` directly.
macro_rules! define_value_kind_marker {
    (Enum) => {};
    ($variant:ident) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)] pub struct $variant;
    };
}

/// Pin data-type markers + their runtime `DataType` view. The phantom data type
/// on `InputPin`/`OutputPin` gives compile-time wiring safety; the value-kind
/// markers (`Float`, `Path`, ...) are generated from `for_each_value_variant!`
/// so they stay in sync with `Value` - except `Enum`, which is generic over its
/// concrete Rust enum (`dtype::Enum<ResizePlacement>`) and hand-written. The
/// non-value data types (`Image`, `UniformBuffer`, ...) are spelled out. Each
/// marker implements `PinKind` here (per marker, not blanket over
/// `WithDataType`, which would coherence-conflict with the
/// `TypedAtConstruction` impl).
macro_rules! define_pin_data_types {
    ($($variant:ident => $value:ty, $meta:ty;)*) => {
        pub mod dtype {
            // Data types that are not CPU `Value`s.
            #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)] pub struct Image;
            #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)] pub struct UniformBuffer;
            #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)] pub struct Buffer;
            #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)] pub struct MultiChannelBuffer;
            #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)] pub struct Shader;
            #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)] pub struct RenderPipeline;
            #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)] pub struct BindGroupLayout;
            #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)] pub struct BindGroup;
            // One marker per `Value` kind (`Enum` is generic, hand-written below).
            $( define_value_kind_marker!($variant); )*

            /// The one generic marker: an `Enum` pin names its concrete Rust
            /// enum (`dtype::Enum<ResizePlacement>`), so wiring the wrong enum
            /// into a statically-typed pin is a compile error and
            /// `resolve_enum` needs no per-call-site pin description. Derives
            /// use empty bounds (via `derivative`) so the marker stays
            /// `Copy`/`Hash`/... regardless of `E`. See `124-Typed Enum Pins.md`.
            #[derive(derivative::Derivative)]
            #[derivative(
                Debug(bound = ""),
                Clone(bound = ""),
                Copy(bound = ""),
                PartialEq(bound = ""),
                Eq(bound = ""),
                Hash(bound = "")
            )]
            pub struct Enum<E>(::std::marker::PhantomData<E>);
        }

        /// Runtime (non-phantom) view of a pin's data type, for the editor/UI
        /// and connection validation.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum DataType {
            Image,
            UniformBuffer,
            Buffer,
            MultiChannelBuffer,
            Shader,
            RenderPipeline,
            BindGroupLayout,
            BindGroup,
            $( $variant, )*
        }

        /// Maps a phantom data-type marker to its runtime `DataType`.
        pub trait WithDataType {
            const DATA_TYPE: DataType;
        }

        impl_static_pin_kind!(Image, UniformBuffer, Buffer, MultiChannelBuffer, Shader, RenderPipeline, BindGroupLayout, BindGroup);
        $( impl_static_pin_kind!($variant); )*

        impl DataType {
            /// The data type of a concrete `Value`, for typing `Constant` source nodes.
            pub fn of_value(value: &values::prelude::Value) -> DataType {
                match value {
                    $( values::prelude::Value::$variant(..) => DataType::$variant, )*
                }
            }
        }
    };
}
values::for_each_value_variant!(define_pin_data_types);

/// `WithDataType` + `PinKind` for the generic `Enum` marker: every concrete
/// Rust enum maps to the same runtime `DataType::Enum` - only the compile-time
/// marker knows which enum it is (the editor/UI view stays erased).
impl<E: EnumValueBridge> WithDataType for dtype::Enum<E> {
    const DATA_TYPE: DataType = DataType::Enum;
}
impl<E: EnumValueBridge> PinKind for dtype::Enum<E> {
    type Stored = ();
    fn data_type_of(_: &()) -> DataType {
        DataType::Enum
    }
}

/// A consumer's typed input. In the lowered `OpSequenceDesc` it is always
/// plugged (`from` is concrete); the editable IR uses its own optional pin type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct InputPin<T> {
    pub from: OutputPinRef,
    data_type: PhantomData<T>,
}

impl<T> InputPin<T> {
    pub fn new(from: OutputPinRef) -> Self {
        Self {
            from,
            data_type: PhantomData,
        }
    }
}
