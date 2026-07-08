//! Typed pins plus the IR and lowered index/reference types. An `InputPin<T>`
//! references one `OutputPin<T>` (same data type `T`), so mis-wiring - e.g.
//! plugging an image into a value pin - is a Rust compile error. Fine-grained
//! `Value` kinds (Float vs Path) are still checked at resolution time, not here.
//! The IR addresses producers by `IrPinRef` (a `NodeIndex`, no op/source
//! distinction); `lower` classifies each node into the `OpSequenceDesc`'s
//! operation/source `OutputPinRef`. See `85-IrGraph and OpList.md` and
//! `91-IrNode Unification.md`.

use std::marker::PhantomData;

/// Index of a node in `IrnGraph::nodes` (the editable IR; operations and sources
/// are not distinguished here - that is `lower`'s job).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NodeIndex(pub usize);

/// Where an IR input pin gets its value: node `node`, output `output`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct IrPinRef {
    pub node: NodeIndex,
    pub output: usize,
}

impl IrPinRef {
    /// A reference to a node's first (today: only) output.
    pub fn new(node: NodeIndex) -> Self {
        Self { node, output: 0 }
    }
}

/// Index of an operation in `OpSequenceDesc::operations` (topological order).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct OpIndex(pub usize);

/// Index of a source in `OpSequenceDesc::sources` (an unordered pool).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SourceIndex(pub usize);

/// Where a lowered input pin gets its value: a cached operation output (which
/// creates a toposort edge + is gathered), or a source resolved on reference (no
/// edge). The lowered counterpart of `IrPinRef`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OutputPinRef {
    Operation { op: OpIndex, output: usize },
    Source(SourceIndex),
}

/// Pin data-type markers + their runtime `DataType` view. The phantom data type
/// on `InputPin`/`OutputPin` gives compile-time wiring safety; the value-kind
/// markers (`Float`, `Path`, `Enum`, ...) are generated from
/// `for_each_value_variant!` so they stay in sync with `Value`. The non-value
/// data types (`Image`, `UniformBuffer`, ...) are spelled out.
macro_rules! define_pin_data_types {
    ($($variant:ident => $value:ty, $meta:ty;)*) => {
        pub mod dtype {
            // Data types that are not CPU `Value`s.
            #[derive(Debug, Clone, Copy)] pub struct Image;
            #[derive(Debug, Clone, Copy)] pub struct UniformBuffer;
            #[derive(Debug, Clone, Copy)] pub struct Buffer;
            #[derive(Debug, Clone, Copy)] pub struct MultiChannelBuffer;
            #[derive(Debug, Clone, Copy)] pub struct Shader;
            #[derive(Debug, Clone, Copy)] pub struct RenderPipeline;
            #[derive(Debug, Clone, Copy)] pub struct IndexBuffer;
            #[derive(Debug, Clone, Copy)] pub struct VertexBuffer;
            #[derive(Debug, Clone, Copy)] pub struct VertexBufferLayout;
            // One marker per `Value` kind.
            $( #[derive(Debug, Clone, Copy)] pub struct $variant; )*
        }

        /// Runtime (non-phantom) view of a pin's data type, for the editor/UI
        /// and connection validation.
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum DataType {
            Image,
            UniformBuffer,
            Buffer,
            MultiChannelBuffer,
            Shader,
            RenderPipeline,
            IndexBuffer,
            VertexBuffer,
            VertexBufferLayout,
            $( $variant, )*
        }

        /// Maps a phantom data-type marker to its runtime `DataType`.
        pub trait WithDataType {
            const DATA_TYPE: DataType;
        }
        impl WithDataType for dtype::Image { const DATA_TYPE: DataType = DataType::Image; }
        impl WithDataType for dtype::UniformBuffer { const DATA_TYPE: DataType = DataType::UniformBuffer; }
        impl WithDataType for dtype::Buffer { const DATA_TYPE: DataType = DataType::Buffer; }
        impl WithDataType for dtype::MultiChannelBuffer { const DATA_TYPE: DataType = DataType::MultiChannelBuffer; }
        impl WithDataType for dtype::Shader { const DATA_TYPE: DataType = DataType::Shader; }
        impl WithDataType for dtype::RenderPipeline { const DATA_TYPE: DataType = DataType::RenderPipeline; }
        impl WithDataType for dtype::IndexBuffer { const DATA_TYPE: DataType = DataType::IndexBuffer; }
        impl WithDataType for dtype::VertexBuffer { const DATA_TYPE: DataType = DataType::VertexBuffer; }
        impl WithDataType for dtype::VertexBufferLayout { const DATA_TYPE: DataType = DataType::VertexBufferLayout; }
        $( impl WithDataType for dtype::$variant { const DATA_TYPE: DataType = DataType::$variant; } )*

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

/// A producer's typed output handle in the editable IR, used by the typed
/// connect API to enforce that an `OutputPin<T>` only feeds an `IrInputPin<T>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct OutputPin<T> {
    pub from: IrPinRef,
    data_type: PhantomData<T>,
}

impl<T> OutputPin<T> {
    pub fn new(from: IrPinRef) -> Self {
        Self {
            from,
            data_type: PhantomData,
        }
    }
}

impl<T> From<OutputPin<T>> for IrPinRef {
    fn from(pin: OutputPin<T>) -> Self {
        pin.from
    }
}
