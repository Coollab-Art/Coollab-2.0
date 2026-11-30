use slots::prelude::Value;
use slots::{EditingSpec, Encoding, Form, LeafType, MemberPath, SlotType, ValueType};
use std::fmt;

/// Index of an operation in `DataFunction::operations` (topological order).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct OpIndex(pub usize);

/// Index of a constant in `DataFunction::constants`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ConstantIndex(pub usize);

/// Index of a read in `DataFunction::stored_reads`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct StoredReadIndex(pub usize);

/// Everything a pin of an op can read: the output of an op before it, or a
/// value that enters the function from elsewhere, resolved on reference and
/// never executed. The generated counterpart of compiler's
/// `OutputPinAddress`. See `85-IrGraph and OpList.md` and
/// `248-Scenes Declare Slots.md`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Operand {
    Op {
        op: OpIndex,
        output: usize,
    },
    /// A value baked into the function.
    Constant(ConstantIndex),
    /// What the caller passes at this position (`DataFunction::parameters`):
    /// for the entry function, what the driver gives for the parameter's
    /// role, the render size among them.
    Parameter(usize),
    /// The current value of an entry of the simulation's value store
    /// (`DataFunction::stored_reads`).
    Stored(StoredReadIndex),
}

impl Operand {
    /// The op it is an output of; `None` for what enters from elsewhere.
    pub fn op(&self) -> Option<OpIndex> {
        match self {
            Operand::Op { op, .. } => Some(*op),
            Operand::Constant(_) | Operand::Parameter(_) | Operand::Stored(_) => None,
        }
    }
}

/// The kind of typing an IR pin/producer carries: a `Dty*` marker (data type
/// known at Rust compile time, nothing stored) or `TypedAtConstruction` (data
/// type fixed when the pin is created, stored as a `DataType`). `Stored` is the
/// per-pin payload that yields the data type: `()` for a `Dty*` marker (it
/// comes from `WithDataType::data_type`), `DataType` for `TypedAtConstruction`.
pub trait PinKind {
    type Stored: Clone + std::fmt::Debug + PartialEq + Eq + std::hash::Hash;
    fn data_type_of(stored: &Self::Stored) -> DataType;
    /// The default a fresh pin of this kind starts at, and how it is
    /// edited, before any explicit `with_default`: a registered Rust enum's
    /// marker gives its first variant and its dropdown
    /// (`EnumValueBridge::editing_spec`), other ValueTypes their ValueType's
    /// default (`DataType::default_value`), non-value kinds (Image, Buffer,
    /// ...) `None`. See `133-ISF Inputs as Boundary Ports.md`.
    fn editable_default(stored: &Self::Stored) -> Option<(Value, EditingSpec)>;
    /// Whether a pin of this kind declares the encoding it accepts or
    /// produces: `DeclaresEncoding` for a ValueType whose encoding has a choice
    /// beyond its width (`ValueType::has_encoding_choice`), its image's
    /// included, `WidthOnly` for the others, `DeclaredAtConstruction` when
    /// the data type is a runtime fact. What lets a static pin of such a
    /// ValueType not be built without its declaration.
    type Declaration: 'static;
}

/// A ValueType whose encoding is only its width, which a reader takes as it
/// arrives (`PinKind::Declaration`).
pub struct WidthOnly;

/// A ValueType whose encoding has a choice beyond its width: a pin of it
/// declares the encoding it accepts or produces (`PinKind::Declaration`).
pub struct DeclaresEncoding;

/// A data type known only once the pin is built, whose declaration is
/// checked when compiling (`PinKind::Declaration`).
pub struct DeclaredAtConstruction;

/// `WithDataType` + `PinKind` for one static `Dty*` marker. Per marker, not a
/// blanket `impl<T: WithDataType> PinKind for T`, which would coherence-conflict
/// with the `TypedAtConstruction` impl.
macro_rules! impl_static_pin_kind {
    ($($marker:ident),* $(,)?) => { pastey::paste! { $(
        impl WithDataType for [<Dty $marker>] { fn data_type() -> DataType { DataType::[<$marker:snake:upper>] } }
        impl PinKind for [<Dty $marker>] {
            type Stored = ();
            type Declaration = declaration_of!($marker);
            fn data_type_of(_: &()) -> DataType { DataType::[<$marker:snake:upper>] }
            fn editable_default(_: &()) -> Option<(Value, EditingSpec)> {
                DataType::[<$marker:snake:upper>].editable_default()
            }
        }
    )* } };
}

/// What a pin of a static marker declares of its encoding
/// (`PinKind::Declaration`): the ValueTypes `ValueType::has_encoding_choice`
/// names, and their images. Every marker listed, so a new one names its
/// own; checked against `has_encoding_choice` per ValueType by
/// `every_value_marker_declares_as_its_kind_says`.
macro_rules! declaration_of {
    (Color) => {
        DeclaresEncoding
    };
    (Angle) => {
        DeclaresEncoding
    };
    (Direction3D) => {
        DeclaresEncoding
    };
    (Duration) => {
        DeclaresEncoding
    };
    (Position3D) => {
        DeclaresEncoding
    };
    (Radiance) => {
        DeclaresEncoding
    };
    (Rotation2D) => {
        DeclaresEncoding
    };
    (TimePoint) => {
        DeclaresEncoding
    };
    (ColorImage) => {
        DeclaresEncoding
    };
    (RadianceImage) => {
        DeclaresEncoding
    };
    (Number) => {
        WidthOnly
    };
    (Integer) => {
        WidthOnly
    };
    (Enum) => {
        WidthOnly
    };
    (Bool) => {
        WidthOnly
    };
    (Event) => {
        WidthOnly
    };
    (Vector2) => {
        WidthOnly
    };
    (Vector3) => {
        WidthOnly
    };
    (Vector4) => {
        WidthOnly
    };
    (IntVector2) => {
        WidthOnly
    };
    (IntVector3) => {
        WidthOnly
    };
    (IntVector4) => {
        WidthOnly
    };
    (Matrix3) => {
        WidthOnly
    };
    (Matrix4) => {
        WidthOnly
    };
    (Date) => {
        WidthOnly
    };
    (Text) => {
        WidthOnly
    };
    (RichText) => {
        WidthOnly
    };
    (Path) => {
        WidthOnly
    };
    (ImageSize) => {
        WidthOnly
    };
    (ImageEncoding) => {
        WidthOnly
    };
    (Depth) => {
        WidthOnly
    };
    (Direction2D) => {
        WidthOnly
    };
    (Displacement2D) => {
        WidthOnly
    };
    (Frequency) => {
        WidthOnly
    };
    (Length) => {
        WidthOnly
    };
    (Normalized) => {
        WidthOnly
    };
    (Position2D) => {
        WidthOnly
    };
    (RelativeDepth) => {
        WidthOnly
    };
    (SignedNormalized) => {
        WidthOnly
    };
    (Size2D) => {
        WidthOnly
    };
    (NumberImage) => {
        WidthOnly
    };
    (DepthImage) => {
        WidthOnly
    };
    (Bytes) => {
        WidthOnly
    };
    (UniformBuffer) => {
        WidthOnly
    };
    (Shader) => {
        WidthOnly
    };
    (RenderPipeline) => {
        WidthOnly
    };
    (ComputePipeline) => {
        WidthOnly
    };
    (BindGroupLayout) => {
        WidthOnly
    };
    (Sampler) => {
        WidthOnly
    };
    (IndexBuffer) => {
        WidthOnly
    };
    (VertexBuffer) => {
        WidthOnly
    };
    (ColorAttachment) => {
        WidthOnly
    };
    (DepthStencilAttachment) => {
        WidthOnly
    };
    (FontSystem) => {
        WidthOnly
    };
    (TextLayout) => {
        WidthOnly
    };
    (GlyphInfoMap) => {
        WidthOnly
    };
    (Count) => {
        WidthOnly
    };
}

/// The `DataType` of one ValueType: a slot of that ValueType, a colour's with
/// alpha, which a `ColorValue` and a `RadianceValue` hold (their `ENCODING`).
// TODO(Color) a slot without alpha, of values or of images, plugs nothing
// with alpha until a wire drops it (an `OpConvert` whose alpha step is
// `AlphaRemoval::Drop`), or a value without alpha of its own.
macro_rules! value_kind_data_type {
    (Color) => {
        DataType::Slot(SlotType::Leaf(LeafType::of_with_alpha(
            ValueType::Color,
            Form::Value,
        )))
    };
    (Radiance) => {
        DataType::Slot(SlotType::Leaf(LeafType::of_with_alpha(
            ValueType::Radiance,
            Form::Value,
        )))
    };
    ($variant:ident) => {
        DataType::Slot(SlotType::single(ValueType::$variant))
    };
}

/// Pin data-type markers + their runtime `DataType` view. The phantom data type
/// on `InputPin`/`OutputPin` gives compile-time wiring safety. Markers are
/// free-standing `Dty`-prefixed structs rather than a module named `dtype`, so
/// a registered Rust enum's marker (`DtyResizePlacement`) can be emitted at the
/// enum's own definition site by `#[derive(EnumDataType)]` - a module could
/// not be reopened from there. The ValueType markers (`DtyNumber`, `DtyPath`,
/// `DtyEnum`, ...) are generated from `for_each_value_variant!` so they stay
/// in sync with `Value`; the non-value data types (`DtyColorImage`,
/// `DtyUniformBuffer`, ...) are spelled out. Each marker implements `PinKind`
/// here (per marker, not blanket over `WithDataType`, which would
/// coherence-conflict with the `TypedAtConstruction` impl). See
/// `124-Typed Enum Pins.md`.
macro_rules! define_pin_data_types {
    ($($variant:ident => $value:ty;)*) => {
        // Data types that are not CPU `Value`s.
        // An image of any ValueType but depth: only an input's type, a HirNode
        // reading whatever image arrives (a resize, a conversion, an image
        // size). It has no `WithDataType`, so no output can be typed with it:
        // what outputs an image declares its ValueType (`DtyColorImage`, ...).
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)] pub struct DtyAnyImage;
        // Images of one ValueType, what a producer declares it outputs.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)] pub struct DtyColorImage;
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)] pub struct DtyRadianceImage;
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)] pub struct DtyNumberImage;
        // A depth texture. Distinct from `DtyAnyImage` because it can't be sampled
        // as a filterable-float image (needs `texture_depth_2d`) - typing it
        // turns a wgpu validation crash into a connect-time error. Runtime still
        // carries it as `Data::Image` (the format distinguishes it). See
        // `127-Depth Texture Type.md`.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)] pub struct DtyDepthImage;
        // The raw contents of a file. Deliberately not a ValueType: a `Value`
        // is serialized into project files and hashed every frame, which a
        // multi-megabyte blob has no business being.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)] pub struct DtyBytes;
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)] pub struct DtyUniformBuffer;
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)] pub struct DtyShader;
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)] pub struct DtyRenderPipeline;
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)] pub struct DtyComputePipeline;
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)] pub struct DtyBindGroupLayout;
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)] pub struct DtySampler;
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)] pub struct DtyIndexBuffer;
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)] pub struct DtyVertexBuffer;
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)] pub struct DtyColorAttachment;
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)] pub struct DtyDepthStencilAttachment;
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)] pub struct DtyFontSystem;
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)] pub struct DtyTextLayout;
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)] pub struct DtyGlyphInfoMap;
        // How many of something there are, known on the CPU or only on the
        // GPU (`CountData`): what a pass dispatches or draws. An `Integer`
        // converts into one, never the reverse but through a readback.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)] pub struct DtyCount;
        // One marker per ValueType.
        pastey::paste! {
            $( #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)] pub struct [<Dty $variant>]; )*
        }

        /// Runtime (non-phantom) view of a pin's data type, for the editor/UI
        /// and connection validation: a slot type, plumbing that never meets
        /// a user (a shader, a pipeline) and so has no role, encoding or editing
        /// hint, what a pin reading an image of any ValueType takes, or code
        /// computing a value (a ValueFunction). See `248-Scenes Declare Slots.md`.
        #[derive(Debug, Clone, PartialEq, Eq, Hash)]
        pub enum DataType {
            Slot(SlotType),
            Plumbing { kind: Plumbing, optional: bool },
            /// An image of any ValueType but depth (`DtyAnyImage`): only an input's
            /// type, a HirNode reading whatever image arrives - a resize, a
            /// conversion, an attachment, a texture binding. No slot type, so
            /// an image of one ValueType is never typed as it: a pin of `Radiance`
            /// takes no normal map.
            AnyImage { optional: bool },
            /// Code computing a value of this type, which its consumer's shader
            /// calls: its consumer splices it in when expanding, so it exists
            /// only between HirNodes - no operation's pin has it, and it lowers
            /// to nothing (`compiler`'s `HirValueFunction`,
            /// `307-ValueFunctions in the Compiler.md`).
            ValueFunction(LeafType),
        }

        /// The data types that are not slot types.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum Plumbing {
            Bytes,
            UniformBuffer,
            Shader,
            RenderPipeline,
            ComputePipeline,
            BindGroupLayout,
            Sampler,
            IndexBuffer,
            VertexBuffer,
            ColorAttachment,
            DepthStencilAttachment,
            FontSystem,
            TextLayout,
            GlyphInfoMap,
            Count,
        }

        impl DataType {
            /// What a `DtyAnyImage` pin is typed.
            pub const ANY_IMAGE: DataType = DataType::AnyImage { optional: false };
            /// `Color` with alpha.
            pub const COLOR_IMAGE: DataType = DataType::Slot(SlotType::Leaf(LeafType::COLOR_IMAGE));
            /// `Radiance` with alpha.
            pub const RADIANCE_IMAGE: DataType = DataType::Slot(SlotType::RADIANCE_IMAGE);
            /// Numbers, one per pixel.
            pub const NUMBER_IMAGE: DataType = DataType::Slot(SlotType::image(ValueType::Number));
            pub const DEPTH_IMAGE: DataType = DataType::Slot(SlotType::image(ValueType::Depth));
            /// A buffer of numbers: a column of an audio Table.
            pub const NUMBER_BUFFER: DataType = DataType::column_of(ValueType::Number);
            pub const BYTES: DataType = DataType::plumbing(Plumbing::Bytes);
            pub const UNIFORM_BUFFER: DataType = DataType::plumbing(Plumbing::UniformBuffer);
            pub const SHADER: DataType = DataType::plumbing(Plumbing::Shader);
            pub const RENDER_PIPELINE: DataType = DataType::plumbing(Plumbing::RenderPipeline);
            pub const COMPUTE_PIPELINE: DataType = DataType::plumbing(Plumbing::ComputePipeline);
            pub const BIND_GROUP_LAYOUT: DataType = DataType::plumbing(Plumbing::BindGroupLayout);
            pub const SAMPLER: DataType = DataType::plumbing(Plumbing::Sampler);
            pub const INDEX_BUFFER: DataType = DataType::plumbing(Plumbing::IndexBuffer);
            pub const VERTEX_BUFFER: DataType = DataType::plumbing(Plumbing::VertexBuffer);
            pub const COLOR_ATTACHMENT: DataType = DataType::plumbing(Plumbing::ColorAttachment);
            pub const DEPTH_STENCIL_ATTACHMENT: DataType =
                DataType::plumbing(Plumbing::DepthStencilAttachment);
            pub const FONT_SYSTEM: DataType = DataType::plumbing(Plumbing::FontSystem);
            pub const TEXT_LAYOUT: DataType = DataType::plumbing(Plumbing::TextLayout);
            pub const GLYPH_INFO_MAP: DataType = DataType::plumbing(Plumbing::GlyphInfoMap);
            pub const COUNT: DataType = DataType::plumbing(Plumbing::Count);
            pastey::paste! {
                $( pub const [<$variant:snake:upper>]: DataType = value_kind_data_type!($variant); )*
            }

            pub const fn plumbing(kind: Plumbing) -> DataType {
                DataType::Plumbing { kind, optional: false }
            }

            /// A column of `kind` (`SlotType::column_of`).
            pub const fn column_of(kind: ValueType) -> DataType {
                DataType::Slot(SlotType::column_of(kind))
            }

            /// Whether a producer of `self` feeds a pin of `target` with
            /// nothing to convert (`SlotType::plugs_as_is`): into a pin
            /// reading any image, an image of any ValueType but depth, missing
            /// only where the pin takes a missing one; into a ValueFunction
            /// pin, a ValueFunction of a subtype, or a single value of one,
            /// which its consumer calls as a constant function.
            pub fn plugs_into(&self, target: &DataType) -> bool {
                match (self, target) {
                    (DataType::Slot(produced), DataType::Slot(expected)) => {
                        produced.plugs_as_is(expected)
                    }
                    (DataType::Slot(SlotType::Leaf(produced)), DataType::AnyImage { optional }) => {
                        produced.is_image()
                            && *produced.value_type() != ValueType::Depth
                            && produced.wrappers().optional == *optional
                    }
                    (DataType::ValueFunction(produced), DataType::ValueFunction(expected)) => {
                        produced.is_subtype_of(expected)
                    }
                    // Its consumer calls a constant function of it.
                    (DataType::Slot(SlotType::Leaf(produced)), DataType::ValueFunction(expected)) => {
                        matches!(produced.form(), Form::Value) && produced.is_subtype_of(expected)
                    }
                    _ => self == target,
                }
            }

            pub fn is_image(&self) -> bool {
                match self {
                    DataType::Slot(slot_type) => slot_type.is_image(),
                    DataType::AnyImage { .. } => true,
                    DataType::Plumbing { .. } | DataType::ValueFunction(_) => false,
                }
            }

            /// A ValueFunction of one `Position2D`: an image once baked.
            pub fn is_function_image(&self) -> bool {
                matches!(self, DataType::ValueFunction(function_type) if function_type.is_image())
            }

            /// `None` for plumbing, and for any image.
            pub fn as_slot(&self) -> Option<&SlotType> {
                match self {
                    DataType::Slot(slot_type) => Some(slot_type),
                    DataType::Plumbing { .. }
                    | DataType::AnyImage { .. }
                    | DataType::ValueFunction(_) => None,
                }
            }

            /// How many parameters, arguments or operands it is once
            /// flattened: one per leaf part (`SlotType::leaves`), so a
            /// Bundle counts its parts, a ValueFunction none, and anything
            /// else counts one.
            pub fn part_count(&self) -> usize {
                match self {
                    DataType::Slot(slot_type) => slot_type.leaf_count(),
                    DataType::ValueFunction(_) => 0,
                    DataType::Plumbing { .. } | DataType::AnyImage { .. } => 1,
                }
            }

            /// What may be missing, of this type (`DtyOption`).
            pub fn optional(self) -> DataType {
                match self {
                    DataType::Slot(slot_type) => DataType::Slot(slot_type.optional()),
                    DataType::Plumbing { kind, .. } => DataType::Plumbing { kind, optional: true },
                    DataType::AnyImage { .. } => DataType::AnyImage { optional: true },
                    DataType::ValueFunction(leaf) => DataType::ValueFunction(leaf.optional()),
                }
            }
        }

        /// Maps a phantom data-type marker to its runtime `DataType`: what an
        /// output can be typed with. `DtyAnyImage` has none, so every image
        /// output declares its ValueType:
        ///
        /// ```compile_fail
        /// fn typed_output<T: runtime::operations::prelude::WithDataType>() {}
        /// typed_output::<runtime::operations::prelude::DtyAnyImage>();
        /// ```
        pub trait WithDataType: Send + Sync {
            fn data_type() -> DataType;
        }

        impl_static_pin_kind!(ColorImage, RadianceImage, NumberImage, DepthImage, Bytes, UniformBuffer, Shader, RenderPipeline, ComputePipeline, BindGroupLayout, Sampler, IndexBuffer, VertexBuffer, ColorAttachment, DepthStencilAttachment, FontSystem, TextLayout, GlyphInfoMap, Count);
        $( impl_static_pin_kind!($variant); )*

        /// A ValueType marker: what a `DtyBuffer` holds.
        pub trait StaticValueType: Send + Sync {
            const KIND: ValueType;
        }
        pastey::paste! {
            $( impl StaticValueType for [<Dty $variant>] { const KIND: ValueType = ValueType::$variant; } )*
        }

        impl DataType {
            /// The data type of a concrete `Value`, for typing `Constant` sources.
            pub fn of_value(value: &slots::prelude::Value) -> DataType {
                match value {
                    $( slots::prelude::Value::$variant(..) => value_kind_data_type!($variant), )*
                }
            }

            /// What a pin of this type starts at when nothing says otherwise
            /// (`Value::default_of_kind`). `None` for the non-value data types
            /// (Image, Buffer, Sampler, ...), which no `Value` - and therefore
            /// no entry of the value store - can ever drive, and for `Enum`,
            /// whose options are unknowable from the bare `DataType` - only a
            /// registered Rust enum's `Dty*` marker knows them
            /// (`PinKind::editable_default`). See `133-ISF Inputs as Boundary Ports.md`.
            pub fn default_value(&self) -> Option<Value> {
                $(
                    if *self == value_kind_data_type!($variant) {
                        return Value::default_of_kind(ValueType::$variant);
                    }
                )*
                // Every non-value data type, present and future, is not value-drivable.
                None
            }

            /// [`Self::default_value`], edited by a spec with no hint.
            pub fn editable_default(&self) -> Option<(Value, EditingSpec)> {
                Some((self.default_value()?, EditingSpec::default()))
            }
        }
    };
}
slots::for_each_value_variant!(define_pin_data_types);

/// What resolving an `InputPin<Self>` yields: the Rust payload of the one `Data`
/// variant a pin of this type can carry. Lets `GpuContext::resolve` hand back
/// a typed value, so the "pin fed by the wrong type" compiler-bug error is
/// written once, in `into_pin_type`, instead of in every operation.
pub trait PinType {
    type Output;
    /// `Err` hands the mismatched `Data` back, for the error message: boxed,
    /// since only a compiler bug takes that path.
    fn from_data(data: crate::graph::Data) -> Result<Self::Output, Box<crate::graph::Data>>;
}

/// `PinType` for every ValueType marker: its output is the variant's payload
/// (`DtyNumber` yields a `NumberValue`).
macro_rules! impl_value_pin_type {
    ($($variant:ident => $value:ty;)*) => { pastey::paste! {
        const _: () = {
            use crate::graph::Data;
            use slots::prelude::*;
            $(
                impl PinType for [<Dty $variant>] {
                    type Output = $value;
                    fn from_data(data: Data) -> Result<$value, Box<Data>> {
                        match data {
                            Data::Value(Value::$variant(value)) => Ok(value),
                            other => Err(Box::new(other)),
                        }
                    }
                }
            )*
        };
    } };
}
slots::for_each_value_variant!(impl_value_pin_type);

/// `PinType` for the non-value markers, each naming the `Data` variant it reads.
macro_rules! impl_data_pin_type {
    ($($marker:ident => $variant:ident, $output:ty;)*) => { pastey::paste! { $(
        impl PinType for [<Dty $marker>] {
            type Output = $output;
            fn from_data(data: crate::graph::Data) -> Result<$output, Box<crate::graph::Data>> {
                match data {
                    crate::graph::Data::$variant(payload) => Ok(payload),
                    other => Err(Box::new(other)),
                }
            }
        }
    )* } };
}
impl_data_pin_type! {
    AnyImage => Image, crate::image_data::ImageData;
    ColorImage => Image, crate::image_data::ImageData;
    RadianceImage => Image, crate::image_data::ImageData;
    NumberImage => Image, crate::image_data::ImageData;
    // A depth texture travels as `Data::Image` too - see `DtyDepthImage`.
    DepthImage => Image, crate::image_data::ImageData;
    Bytes => Bytes, crate::graph::BytesData;
    UniformBuffer => UniformBuffer, crate::graph::UniformBufferData;
    Shader => Shader, std::sync::Arc<crate::graph::CompiledShader>;
    RenderPipeline => RenderPipeline, std::sync::Arc<crate::graph::RenderPipelineData>;
    ComputePipeline => ComputePipeline, std::sync::Arc<crate::graph::ComputePipelineData>;
    BindGroupLayout => BindGroupLayout, crate::graph::BindGroupLayoutData;
    Sampler => Sampler, wgpu::Sampler;
    IndexBuffer => IndexBuffer, crate::index_buffer_data::IndexBufferData;
    VertexBuffer => VertexBuffer, crate::vertex_buffer_data::VertexBufferData;
    ColorAttachment => ColorAttachment, crate::graph::ColorAttachmentData;
    DepthStencilAttachment => DepthStencilAttachment, crate::graph::DepthStencilAttachmentData;
    FontSystem => FontSystem, std::sync::Arc<std::sync::Mutex<cosmic_text::FontSystem>>;
    TextLayout => TextLayout, std::sync::Arc<crate::text_data::TextLayoutData>;
    GlyphInfoMap => GlyphInfoMap, std::sync::Arc<crate::text_data::GlyphInfoMap>;
    Count => Count, crate::count_data::CountData;
}

/// `PinKind` without `WithDataType`: a pin reads an image of any ValueType, but
/// nothing outputs one of no ValueType.
impl PinKind for DtyAnyImage {
    type Stored = ();
    /// It may be fed a colour.
    type Declaration = DeclaresEncoding;
    fn data_type_of(_: &()) -> DataType {
        DataType::ANY_IMAGE
    }
    fn editable_default(_: &()) -> Option<(Value, EditingSpec)> {
        None
    }
}

/// A value that may be missing - a file not picked yet - of `Inner`'s type.
/// What `None` does is decided by an `OpMatchOption`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DtyOption<Inner>(std::marker::PhantomData<Inner>);

impl<Inner: WithDataType> WithDataType for DtyOption<Inner> {
    fn data_type() -> DataType {
        Inner::data_type().optional()
    }
}

impl<Inner: WithDataType + PinKind> PinKind for DtyOption<Inner> {
    type Stored = ();
    type Declaration = Inner::Declaration;
    fn data_type_of(_: &()) -> DataType {
        Self::data_type()
    }
    fn editable_default(_: &()) -> Option<(Value, EditingSpec)> {
        None
    }
}

impl<Inner: PinType> PinType for DtyOption<Inner> {
    type Output = Option<Inner::Output>;
    fn from_data(data: crate::graph::Data) -> Result<Self::Output, Box<crate::graph::Data>> {
        use crate::graph::Data;
        match data {
            Data::Option(None) => Ok(None),
            Data::Option(Some(inner)) => Inner::from_data(*inner)
                .map(Some)
                .map_err(|inner| Box::new(Data::Option(Some(inner)))),
            other => Err(Box::new(other)),
        }
    }
}

/// A buffer of values of `Element`'s ValueType (`DtyBuffer<DtyNumber>`), stored
/// in whichever encoding its producer gives: the ValueType is the type's, checked
/// when wiring, the encoding the data's (`BufferData`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DtyBuffer<Element>(std::marker::PhantomData<Element>);

impl<Element: StaticValueType> WithDataType for DtyBuffer<Element> {
    /// Of the values of its ValueType, a colour's with alpha.
    fn data_type() -> DataType {
        DataType::Slot(SlotType::Leaf(
            match Encoding::of_cpu_value(Element::KIND) {
                Some(held) => LeafType::holding(&held, Form::List),
                // A length's, whose value holds no encoding yet.
                None => LeafType::list(Element::KIND),
            },
        ))
    }
}

impl<Element: StaticValueType + PinKind> PinKind for DtyBuffer<Element> {
    type Stored = ();
    type Declaration = Element::Declaration;
    fn data_type_of(_: &()) -> DataType {
        Self::data_type()
    }
    fn editable_default(_: &()) -> Option<(Value, EditingSpec)> {
        None
    }
}

impl<Element: StaticValueType> PinType for DtyBuffer<Element> {
    type Output = crate::buffer_data::BufferData;
    fn from_data(data: crate::graph::Data) -> Result<Self::Output, Box<crate::graph::Data>> {
        match data {
            crate::graph::Data::Buffer(buffer) => Ok(buffer),
            other => Err(Box::new(other)),
        }
    }
}

/// A buffer of any encoding: whoever reads it checks the encoding it needs.
/// No graph pin has this type: a graph pin's buffer has a known element.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DtyAnyBuffer;

impl PinType for DtyAnyBuffer {
    type Output = crate::buffer_data::BufferData;
    fn from_data(data: crate::graph::Data) -> Result<Self::Output, Box<crate::graph::Data>> {
        match data {
            crate::graph::Data::Buffer(buffer) => Ok(buffer),
            other => Err(Box::new(other)),
        }
    }
}

impl DataType {
    /// Whether `value` is exactly of this type: no subtype, no conversion.
    /// What a store entry and a pin both ask of a value set on them.
    pub fn holds(&self, value: &Value) -> bool {
        DataType::of_value(value) == *self
    }

    /// The paths of its parts of a ValueType with an encoding choice
    /// (`ValueType::has_encoding_choice`), which a pin of it declares what it
    /// accepts and an output what it produces of - what a static marker's
    /// `DeclaresEncoding` says of its type: an image of any ValueType, which may
    /// be a colour, is one.
    pub fn parts_with_encoding_choice(&self) -> Vec<MemberPath> {
        match self {
            DataType::Slot(slot_type) => (slot_type.leaves().into_iter())
                .filter(|(_, leaf)| leaf.value_type().has_encoding_choice())
                .map(|(path, _)| path)
                .collect(),
            DataType::AnyImage { .. } => vec![MemberPath::root()],
            // What it computes converts in its consumer's code, not on a wire.
            DataType::Plumbing { .. } | DataType::ValueFunction(_) => Vec::new(),
        }
    }
}

/// For a user: the slot type, or the plumbing kind.
impl fmt::Display for DataType {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DataType::Slot(slot_type) => slot_type.fmt(formatter),
            DataType::Plumbing { kind, optional } => {
                if *optional {
                    write!(formatter, "optional {kind:?}")
                } else {
                    write!(formatter, "{kind:?}")
                }
            }
            DataType::AnyImage { optional: false } => write!(formatter, "any image"),
            DataType::AnyImage { optional: true } => write!(formatter, "optional any image"),
            DataType::ValueFunction(leaf) => {
                write!(formatter, "function {}", SlotType::Leaf(leaf.clone()))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use slots::{Bundle, Member, SlotId};
    use std::any::TypeId;

    /// A ValueType's marker declares its encoding exactly where its ValueType
    /// has a choice beyond its width, which `declaration_of!` lists by hand.
    #[test]
    fn every_value_marker_declares_as_its_kind_says() {
        macro_rules! verify_each {
            ($($variant:ident => $value:ty;)*) => { pastey::paste! { $(
                assert_eq!(
                    TypeId::of::<<[<Dty $variant>] as PinKind>::Declaration>()
                        == TypeId::of::<DeclaresEncoding>(),
                    ValueType::$variant.has_encoding_choice(),
                    stringify!($variant)
                );
            )* } };
        }
        slots::for_each_value_variant!(verify_each);
    }

    /// A Table's columns share one length; a Bundle of loose buffers makes
    /// no such promise, so it does not plug where a Table is asked.
    #[test]
    fn a_bundle_plugs_where_a_shared_extent_is_asked_only_if_it_shares_one() {
        let column = || {
            vec![Member {
                id: SlotId::new("a").unwrap(),
                slot_type: DataType::NUMBER_BUFFER.as_slot().unwrap().clone(),
                role: None,
            }]
        };
        let table = DataType::Slot(slots::Table::new(column(), vec![]).unwrap().slot_type());
        let loose = DataType::Slot(SlotType::bundle(Bundle::new(column(), false).unwrap()));
        assert!(!loose.plugs_into(&table));
        assert!(table.plugs_into(&loose));
    }
}
