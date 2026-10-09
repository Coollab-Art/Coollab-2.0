/// Index of an operation in `RtFunctionDesc::operations` (topological order).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct OpIndex(pub usize);

/// Index of a source in `RtFunctionDesc::sources` (an unordered pool).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SourceIndex(pub usize);

/// Where a generated input pin gets its value: a cached operation output (which
/// creates a toposort edge + is gathered), or a source resolved on reference (no
/// edge). The generated counterpart of compiler's `OutputPinAddress`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OutputPinRef {
    Operation { op: OpIndex, output: usize },
    Source(SourceIndex),
}

/// The kind of typing an IR pin/producer carries: a `Dty*` marker (data type
/// known at Rust compile time, nothing stored) or `TypedAtConstruction` (data
/// type fixed when the pin is created, stored as a `DataType`). `Stored` is the
/// per-pin payload that yields the data type: `()` for a `Dty*` marker (it
/// comes from `WithDataType::DATA_TYPE`), `DataType` for `TypedAtConstruction`.
pub trait PinKind {
    type Stored: Copy + std::fmt::Debug + PartialEq + Eq + std::hash::Hash;
    fn data_type_of(stored: &Self::Stored) -> DataType;
    /// The metadata a fresh pin of this kind carries before any explicit
    /// `with_metadata`: a registered Rust enum's marker builds its real dropdown
    /// (`EnumValueBridge::dropdown_metadata`), other value kinds use their
    /// metadata type's defaults, non-value kinds (Image, Buffer, ...) carry
    /// `None`. See `133-ISF Inputs as Boundary Ports.md`.
    fn default_metadata(stored: &Self::Stored) -> Option<values::prelude::ValueMetadata>;
}

/// `WithDataType` + `PinKind` for one static `Dty*` marker. Per marker, not a
/// blanket `impl<T: WithDataType> PinKind for T`, which would coherence-conflict
/// with the `TypedAtConstruction` impl.
macro_rules! impl_static_pin_kind {
    ($($marker:ident),* $(,)?) => { pastey::paste! { $(
        impl WithDataType for [<Dty $marker>] { const DATA_TYPE: DataType = DataType::$marker; }
        impl PinKind for [<Dty $marker>] {
            type Stored = ();
            fn data_type_of(_: &()) -> DataType { DataType::$marker }
            fn default_metadata(_: &()) -> Option<values::prelude::ValueMetadata> {
                DataType::$marker.default_metadata()
            }
        }
    )* } };
}

/// One `DataType::default_metadata` match arm. Split out so the `Enum` variant
/// (matched by its literal identifier) can opt out: a dropdown's options are its
/// domain and there is no meaningful `EnumMetadata::default()`.
macro_rules! value_kind_default_metadata {
    (Enum, $meta:ty) => {
        None
    };
    ($variant:ident, $meta:ty) => {
        Some(ValueMetadata::$variant(<$meta>::default()))
    };
}

/// Pin data-type markers + their runtime `DataType` view. The phantom data type
/// on `InputPin`/`OutputPin` gives compile-time wiring safety. Markers are
/// free-standing `Dty`-prefixed structs rather than a module named `dtype`, so
/// a registered Rust enum's marker (`DtyResizePlacement`) can be emitted at the
/// enum's own definition site by `#[derive(EnumDataType)]` - a module could
/// not be reopened from there. The value-kind markers (`DtyFloat`, `DtyPath`,
/// `DtyEnum`, ...) are generated from `for_each_value_variant!` so they stay
/// in sync with `Value`; the non-value data types (`DtyImage`,
/// `DtyUniformBuffer`, ...) are spelled out. Each marker implements `PinKind`
/// here (per marker, not blanket over `WithDataType`, which would
/// coherence-conflict with the `TypedAtConstruction` impl). See
/// `124-Typed Enum Pins.md`.
macro_rules! define_pin_data_types {
    ($($variant:ident => $value:ty, $meta:ty;)*) => {
        // Data types that are not CPU `Value`s.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)] pub struct DtyImage;
        // A depth texture. Distinct from `DtyImage` because it can't be sampled
        // as a filterable-float image (needs `texture_depth_2d`) - typing it
        // turns a wgpu validation crash into a connect-time error. Runtime still
        // carries it as `Data::Image` (the format distinguishes it). See
        // `127-Depth Texture Type.md`.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)] pub struct DtyDepth;
        // The raw contents of a file. Deliberately not a `Value` kind: a `Value`
        // is serialized into project files and hashed every frame, which a
        // multi-megabyte blob has no business being.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)] pub struct DtyBytes;
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)] pub struct DtyUniformBuffer;
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)] pub struct DtyBuffer;
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)] pub struct DtyMultiChannelBuffer;
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)] pub struct DtyShader;
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)] pub struct DtyRenderPipeline;
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)] pub struct DtyComputePipeline;
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)] pub struct DtyBindGroupLayout;
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)] pub struct DtyBindGroup;
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)] pub struct DtySampler;
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)] pub struct DtyIndexBuffer;
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)] pub struct DtyVertexBuffer;
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)] pub struct DtyColorAttachment;
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)] pub struct DtyDepthStencilAttachment;
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)] pub struct DtyFontSystem;
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)] pub struct DtyTextLayout;
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)] pub struct DtyGlyphInfoMap;
        // One marker per `Value` kind.
        pastey::paste! {
            $( #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)] pub struct [<Dty $variant>]; )*
        }

        /// Runtime (non-phantom) view of a pin's data type, for the editor/UI
        /// and connection validation.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum DataType {
            Image,
            Depth,
            Bytes,
            UniformBuffer,
            Buffer,
            MultiChannelBuffer,
            Shader,
            RenderPipeline,
            ComputePipeline,
            BindGroupLayout,
            BindGroup,
            Sampler,
            IndexBuffer,
            VertexBuffer,
            ColorAttachment,
            DepthStencilAttachment,
            FontSystem,
            TextLayout,
            GlyphInfoMap,
            $( $variant, )*
        }

        /// Maps a phantom data-type marker to its runtime `DataType`.
        pub trait WithDataType: Send + Sync {
            const DATA_TYPE: DataType;
        }

        impl_static_pin_kind!(Image, Depth, Bytes, UniformBuffer, Buffer, MultiChannelBuffer, Shader, RenderPipeline, ComputePipeline, BindGroupLayout, BindGroup, Sampler, IndexBuffer, VertexBuffer, ColorAttachment, DepthStencilAttachment, FontSystem, TextLayout, GlyphInfoMap);
        $( impl_static_pin_kind!($variant); )*

        impl DataType {
            /// The data type of a concrete `Value`, for typing `Constant` source nodes.
            pub fn of_value(value: &values::prelude::Value) -> DataType {
                match value {
                    $( values::prelude::Value::$variant(..) => DataType::$variant, )*
                }
            }

            /// The metadata to use for a pin of this type when none was supplied.
            /// `None` for the non-value data types (Image, Buffer, BindGroup, ...),
            /// which no `Value` - and therefore no variable - can ever drive, and
            /// for `Enum`, whose options (its domain) are unknowable from the bare
            /// `DataType` - only a registered Rust enum's `Dty*` marker knows them
            /// (`PinKind::default_metadata`). See `133-ISF Inputs as Boundary Ports.md`.
            pub fn default_metadata(self) -> Option<values::prelude::ValueMetadata> {
                use values::prelude::*;
                match self {
                    $( DataType::$variant => value_kind_default_metadata!($variant, $meta), )*
                    // Every non-value data type, present and future, is not value-drivable.
                    _ => None,
                }
            }
        }
    };
}
values::for_each_value_variant!(define_pin_data_types);
