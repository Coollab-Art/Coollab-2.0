use slots::prelude::Value;
use slots::{EditingSpec, Encoding, Form, GridShape, LeafType, MemberPath, SlotType, ValueType};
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

/// A pin's typing known at Rust compile time: a `Dty*` marker, which stores
/// nothing.
pub trait StaticPinKind {
    /// What a pin of this kind reads, which is what an output of it holds
    /// (`WithDataType::data_type`) but for `DtyAnyImage`, which no output
    /// holds.
    fn pin_data_type() -> DataType;
    /// The default a fresh pin of this kind starts at, and how it is
    /// edited, before any explicit `with_default`: a registered Rust enum's
    /// marker gives its first variant and its dropdown
    /// (`EnumValueBridge::editing_spec`), other ValueTypes their ValueType's
    /// default (`DataType::default_value`), non-value kinds (Image, Buffer,
    /// ...) `None`. See `133-ISF Inputs as Boundary Ports.md`.
    fn editable_default() -> Option<(Value, EditingSpec)>;
    /// Whether a pin of this kind declares the encoding it accepts or
    /// produces: `DeclaresEncoding` for a ValueType whose encoding has a choice
    /// (`ValueType::has_encoding_choice`), its image's included,
    /// `NoEncodingChoice` for the others. What lets a static pin of such a
    /// ValueType not be built without its declaration.
    type Declaration: 'static;
}

/// A ValueType whose encoding has no choice, which a reader takes as it
/// arrives (`StaticPinKind::Declaration`).
pub struct NoEncodingChoice;

/// A ValueType whose encoding has a choice: a pin of it declares the encoding
/// it accepts or produces (`StaticPinKind::Declaration`).
pub struct DeclaresEncoding;

/// `WithDataType` + `StaticPinKind` for one static `Dty*` marker, each naming
/// its own `Declaration`.
macro_rules! impl_static_pin_kind {
    ($($marker:ident),* $(,)?) => { pastey::paste! { $(
        impl WithDataType for [<Dty $marker>] { fn data_type() -> DataType { DataType::[<$marker:snake:upper>] } }
        impl StaticPinKind for [<Dty $marker>] {
            type Declaration = declaration_of!($marker);
            fn pin_data_type() -> DataType { DataType::[<$marker:snake:upper>] }
            fn editable_default() -> Option<(Value, EditingSpec)> {
                DataType::[<$marker:snake:upper>].editable_default()
            }
        }
    )* } };
}

/// What a pin of a static marker declares of its encoding
/// (`StaticPinKind::Declaration`): the ValueTypes `ValueType::has_encoding_choice`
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
        NoEncodingChoice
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
        NoEncodingChoice
    };
    (Integer) => {
        NoEncodingChoice
    };
    (Enum) => {
        NoEncodingChoice
    };
    (Bool) => {
        NoEncodingChoice
    };
    (Event) => {
        NoEncodingChoice
    };
    (Vector2) => {
        NoEncodingChoice
    };
    (Vector3) => {
        NoEncodingChoice
    };
    (Vector4) => {
        NoEncodingChoice
    };
    (Rotation3D) => {
        NoEncodingChoice
    };
    (IntVector2) => {
        NoEncodingChoice
    };
    (IntVector3) => {
        NoEncodingChoice
    };
    (IntVector4) => {
        NoEncodingChoice
    };
    (Matrix3) => {
        NoEncodingChoice
    };
    (Matrix4) => {
        NoEncodingChoice
    };
    (Date) => {
        NoEncodingChoice
    };
    (Text) => {
        NoEncodingChoice
    };
    (RichText) => {
        NoEncodingChoice
    };
    (Path) => {
        NoEncodingChoice
    };
    (ImageSize) => {
        NoEncodingChoice
    };
    (ImageStorage) => {
        NoEncodingChoice
    };
    (Depth) => {
        NoEncodingChoice
    };
    (Direction2D) => {
        NoEncodingChoice
    };
    (Displacement2D) => {
        NoEncodingChoice
    };
    (Displacement3D) => {
        NoEncodingChoice
    };
    (Frequency) => {
        NoEncodingChoice
    };
    (Length) => {
        NoEncodingChoice
    };
    (SignedDistance) => {
        NoEncodingChoice
    };
    (Percentage) => {
        NoEncodingChoice
    };
    (Position2D) => {
        NoEncodingChoice
    };
    (RelativeDepth) => {
        NoEncodingChoice
    };
    (SignedPercentage) => {
        NoEncodingChoice
    };
    (Opacity) => {
        NoEncodingChoice
    };
    (Size2D) => {
        NoEncodingChoice
    };
    (NumberImage) => {
        NoEncodingChoice
    };
    (DepthImage) => {
        NoEncodingChoice
    };
    (Bytes) => {
        NoEncodingChoice
    };
    (UniformBuffer) => {
        NoEncodingChoice
    };
    (Shader) => {
        NoEncodingChoice
    };
    (RenderPipeline) => {
        NoEncodingChoice
    };
    (ComputePipeline) => {
        NoEncodingChoice
    };
    (BindGroupLayout) => {
        NoEncodingChoice
    };
    (Sampler) => {
        NoEncodingChoice
    };
    (IndexBuffer) => {
        NoEncodingChoice
    };
    (VertexBuffer) => {
        NoEncodingChoice
    };
    (ColorAttachment) => {
        NoEncodingChoice
    };
    (DepthStencilAttachment) => {
        NoEncodingChoice
    };
    (FontSystem) => {
        NoEncodingChoice
    };
    (TextLayout) => {
        NoEncodingChoice
    };
    (GlyphInfoMap) => {
        NoEncodingChoice
    };
    (Count) => {
        NoEncodingChoice
    };
    (PackedRows) => {
        NoEncodingChoice
    };
}

/// The `DataType` of one ValueType: a slot of that ValueType, a colour's with
/// alpha, which a `ColorValue` and a `RadianceValue` hold (their `ENCODING`).
// TODO(Color) a slot without alpha, of values or of images, plugs nothing
// with alpha but into a reader declaring `AlphaRemoval::Drop` (an `OpConvert`
// whose alpha step drops it), or a value without alpha of its own.
macro_rules! value_type_data_type {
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
/// `DtyUniformBuffer`, ...) are spelled out. Each marker implements
/// `StaticPinKind` here, per marker, each naming its own `Declaration`. See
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
        // A Table's rows packed into one buffer of 32-bit words by a layout of
        // the compiler's, which only the accessors that layout generates read
        // (`OpPackRows`): never a column, so nothing reads its words as
        // integers.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)] pub struct DtyPackedRows;
        // A rectangle of the scene frame (`slots::Region2D`): what a bake covers, computed each
        // frame. No ValueType: nothing edits it, a shader reads its corners.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)] pub struct DtyRegion2D;
        // One marker per ValueType.
        pastey::paste! {
            $( #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)] pub struct [<Dty $variant>]; )*
        }

        /// Runtime (non-phantom) view of a pin's data type, for the editor/UI
        /// and connection validation: a slot type, plumbing that never meets
        /// a user (a shader, a pipeline) and so has no role, encoding or editing
        /// hint, or what a pin reading an image of any ValueType takes. Only
        /// data: code passed between HirNodes is the compiler's (its
        /// `PinType`). See `248-Scenes Declare Slots.md`.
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
            PackedRows,
            Region2D,
        }

        impl DataType {
            /// What a `DtyAnyImage` pin is typed.
            pub const ANY_IMAGE: DataType = DataType::AnyImage { optional: false };
            /// An ImageData of `Color`s with alpha, typed as the function of a `Position2D` its texels are sampled as.
            pub const COLOR_IMAGE: DataType = DataType::Slot(SlotType::Leaf(LeafType::IMAGE));
            /// An ImageData of `Radiance` with alpha.
            pub const RADIANCE_IMAGE: DataType = DataType::Slot(SlotType::RADIANCE_IMAGE);
            /// An ImageData of numbers, one per pixel.
            pub const NUMBER_IMAGE: DataType = DataType::Slot(SlotType::function_of_a_position_2d(ValueType::Number));
            pub const DEPTH_IMAGE: DataType = DataType::Slot(SlotType::function_of_a_position_2d(ValueType::Depth));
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
            pub const PACKED_ROWS: DataType = DataType::plumbing(Plumbing::PackedRows);
            pub const REGION_2D: DataType = DataType::plumbing(Plumbing::Region2D);
            pastey::paste! {
                $( pub const [<$variant:snake:upper>]: DataType = value_type_data_type!($variant); )*
            }

            pub const fn plumbing(kind: Plumbing) -> DataType {
                DataType::Plumbing { kind, optional: false }
            }

            /// A column of `value_type` (`SlotType::column_of`).
            pub const fn column_of(value_type: ValueType) -> DataType {
                DataType::Slot(SlotType::column_of(value_type))
            }

            /// Whether a producer of `self` feeds a pin of `target` with
            /// nothing to convert (`SlotType::connects_as_is`): into a pin
            /// reading any image, any texture of any ValueType but depth - an
            /// image, a row a function of one float is stored in - missing
            /// only where the pin takes a missing one.
            pub fn connects_as_is(&self, target: &DataType) -> bool {
                match (self, target) {
                    (DataType::Slot(produced), DataType::Slot(expected)) => {
                        produced.connects_as_is(expected)
                    }
                    (DataType::Slot(SlotType::Leaf(produced)), DataType::AnyImage { optional }) => {
                        GridShape::of_function(produced.form()).is_some()
                            && *produced.value_type() != ValueType::Depth
                            && produced.wrappers().optional == *optional
                    }
                    _ => self == target,
                }
            }

            pub fn is_image(&self) -> bool {
                match self {
                    DataType::Slot(slot_type) => slot_type.is_function_of_a_position_2d(),
                    DataType::AnyImage { .. } => true,
                    DataType::Plumbing { .. } => false,
                }
            }

            /// How the texels of data held in a texture lie: an image's on a
            /// 2D grid, a function of one float's stored in a row of them -
            /// stored data keeping its function's form (`slots::GridShape`).
            /// `None` for anything else.
            pub fn texture_grid(&self) -> Option<GridShape> {
                match self {
                    DataType::Slot(SlotType::Leaf(leaf)) => GridShape::of_function(leaf.form()),
                    DataType::AnyImage { .. } => Some(GridShape::Texture2D),
                    DataType::Slot(SlotType::Bundle { .. })
                    | DataType::Plumbing { .. } => None,
                }
            }

            /// Held in a texture ([`Self::texture_grid`]).
            pub fn is_texture(&self) -> bool {
                self.texture_grid().is_some()
            }

            /// `None` for plumbing, and for any image.
            pub fn as_slot(&self) -> Option<&SlotType> {
                match self {
                    DataType::Slot(slot_type) => Some(slot_type),
                    DataType::Plumbing { .. } | DataType::AnyImage { .. } => None,
                }
            }

            /// How many parameters, arguments or operands it is once
            /// flattened: one per leaf part (`SlotType::leaves`), so a
            /// Bundle counts its parts, and anything else counts one.
            pub fn part_count(&self) -> usize {
                match self {
                    DataType::Slot(slot_type) => slot_type.leaf_count(),
                    DataType::Plumbing { .. } | DataType::AnyImage { .. } => 1,
                }
            }

            /// What may be missing, of this type (`DtyOption`).
            pub fn optional(self) -> DataType {
                match self {
                    DataType::Slot(slot_type) => DataType::Slot(slot_type.optional()),
                    DataType::Plumbing { kind, .. } => DataType::Plumbing { kind, optional: true },
                    DataType::AnyImage { .. } => DataType::AnyImage { optional: true },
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

        impl_static_pin_kind!(ColorImage, RadianceImage, NumberImage, DepthImage, Bytes, UniformBuffer, Shader, RenderPipeline, ComputePipeline, BindGroupLayout, Sampler, IndexBuffer, VertexBuffer, ColorAttachment, DepthStencilAttachment, FontSystem, TextLayout, GlyphInfoMap, Count, PackedRows);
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
                    $( slots::prelude::Value::$variant(..) => value_type_data_type!($variant), )*
                }
            }

            /// What a pin of this type starts at when nothing says otherwise
            /// (`Value::default_of_value_type`). `None` for the non-value data types
            /// (Image, Buffer, Sampler, ...), which no `Value` - and therefore
            /// no entry of the value store - can ever drive, and for `Enum`,
            /// whose options are unknowable from the bare `DataType` - only a
            /// registered Rust enum's `Dty*` marker knows them
            /// (`StaticPinKind::editable_default`). See `133-ISF Inputs as Boundary Ports.md`.
            pub fn default_value(&self) -> Option<Value> {
                let held = self.of_the_values_it_holds();
                $(
                    if held == value_type_data_type!($variant) {
                        return Value::default_of_value_type(ValueType::$variant);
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
/// written once, in `into_pin_payload`, instead of in every operation.
pub trait PinPayload {
    type Output;
    /// `Err` hands the mismatched `Data` back, for the error message: boxed,
    /// since only a compiler bug takes that path.
    fn from_data(data: crate::graph::Data) -> Result<Self::Output, Box<crate::graph::Data>>;
}

/// `PinPayload` for every ValueType marker: its output is the variant's payload
/// (`DtyNumber` yields a `NumberValue`).
macro_rules! impl_value_pin_type {
    ($($variant:ident => $value:ty;)*) => { pastey::paste! {
        const _: () = {
            use crate::graph::Data;
            use slots::prelude::*;
            $(
                impl PinPayload for [<Dty $variant>] {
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

/// `PinPayload` for the non-value markers, each naming the `Data` variant it reads.
macro_rules! impl_data_pin_type {
    ($($marker:ident => $variant:ident, $output:ty;)*) => { pastey::paste! { $(
        impl PinPayload for [<Dty $marker>] {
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
    PackedRows => Buffer, crate::buffer_data::BufferData;
    Region2D => Region2D, slots::Region2D;
}

// By hand: `impl_static_pin_kind!` names its constant from the marker, which a digit followed by a
// capital spells otherwise.
impl WithDataType for DtyRegion2D {
    fn data_type() -> DataType {
        DataType::REGION_2D
    }
}

impl StaticPinKind for DtyRegion2D {
    type Declaration = NoEncodingChoice;
    fn pin_data_type() -> DataType {
        DataType::REGION_2D
    }
    fn editable_default() -> Option<(Value, EditingSpec)> {
        None
    }
}

/// `StaticPinKind` without `WithDataType`: a pin reads an image of any
/// ValueType, but nothing outputs one of no ValueType.
impl StaticPinKind for DtyAnyImage {
    /// It may be fed a colour.
    type Declaration = DeclaresEncoding;
    fn pin_data_type() -> DataType {
        DataType::ANY_IMAGE
    }
    fn editable_default() -> Option<(Value, EditingSpec)> {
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

impl<Inner: WithDataType + StaticPinKind> StaticPinKind for DtyOption<Inner> {
    type Declaration = Inner::Declaration;
    fn pin_data_type() -> DataType {
        Self::data_type()
    }
    fn editable_default() -> Option<(Value, EditingSpec)> {
        None
    }
}

impl<Inner: PinPayload> PinPayload for DtyOption<Inner> {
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

impl<Element: StaticValueType + StaticPinKind> StaticPinKind for DtyBuffer<Element> {
    type Declaration = Element::Declaration;
    fn pin_data_type() -> DataType {
        Self::data_type()
    }
    fn editable_default() -> Option<(Value, EditingSpec)> {
        None
    }
}

impl<Element: StaticValueType> PinPayload for DtyBuffer<Element> {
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

impl PinPayload for DtyAnyBuffer {
    type Output = crate::buffer_data::BufferData;
    fn from_data(data: crate::graph::Data) -> Result<Self::Output, Box<crate::graph::Data>> {
        match data {
            crate::graph::Data::Buffer(buffer) => Ok(buffer),
            other => Err(Box::new(other)),
        }
    }
}

impl DataType {
    /// Whether `value` is exactly of this type: no subtype, no conversion -
    /// but a colour value, which always has an alpha, is one of an opaque
    /// colour too, its alpha unused. What a store entry and a pin both ask of
    /// a value set on them.
    pub fn holds(&self, value: &Value) -> bool {
        DataType::of_value(value) == self.of_the_values_it_holds()
    }

    /// The type of the `Value`s it holds: itself, with alpha for an opaque
    /// colour's.
    fn of_the_values_it_holds(&self) -> DataType {
        match self {
            DataType::Slot(SlotType::Leaf(leaf))
                if *leaf.form() == Form::Value
                    && matches!(leaf.value_type(), ValueType::Color | ValueType::Radiance) =>
            {
                DataType::Slot(SlotType::Leaf(leaf.clone().with_alpha()))
            }
            other => other.clone(),
        }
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
            DataType::Plumbing { .. } => Vec::new(),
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
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use slots::{Bundle, Member, SlotId};
    use std::any::TypeId;

    /// A ValueType's marker declares its encoding exactly where its ValueType
    /// has a choice of meaning beyond its format, which `declaration_of!` lists by hand.
    #[test]
    fn every_value_marker_declares_as_its_kind_says() {
        macro_rules! verify_each {
            ($($variant:ident => $value:ty;)*) => { pastey::paste! { $(
                assert_eq!(
                    TypeId::of::<<[<Dty $variant>] as StaticPinKind>::Declaration>()
                        == TypeId::of::<DeclaresEncoding>(),
                    ValueType::$variant.has_encoding_choice(),
                    stringify!($variant)
                );
            )* } };
        }
        slots::for_each_value_variant!(verify_each);
    }

    /// An opaque colour's input is set, and seeded, with a colour value
    /// (report 2026-12-14-bcceffb9's log: Tint Shadows and Highlights placed).
    #[test]
    fn an_opaque_colour_holds_a_colour_value_and_starts_at_one() {
        let opaque = DataType::Slot(SlotType::single(ValueType::Color));
        let colour = Value::default_of_value_type(ValueType::Color).unwrap();
        assert!(opaque.holds(&colour));
        assert!(opaque.default_value().is_some());
        let number = Value::default_of_value_type(ValueType::Number).unwrap();
        assert!(!opaque.holds(&number));
        assert!(!DataType::Slot(SlotType::single(ValueType::Number)).holds(&colour));
    }

    /// A Table's columns share one length; a Bundle of loose buffers makes
    /// no such promise, so it does not connect where a Table is asked.
    #[test]
    fn a_bundle_connects_where_a_shared_extent_is_asked_only_if_it_shares_one() {
        let column = || {
            vec![Member {
                id: SlotId::new("a").unwrap(),
                slot_type: DataType::NUMBER_BUFFER.as_slot().unwrap().clone(),
                role: None,
            }]
        };
        let table = DataType::Slot(slots::Table::new(column(), vec![]).unwrap().slot_type());
        let loose = DataType::Slot(SlotType::bundle(Bundle::new(column(), false).unwrap()));
        assert!(!loose.connects_as_is(&table));
        assert!(table.connects_as_is(&loose));
    }
}
