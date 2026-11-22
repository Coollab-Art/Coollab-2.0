use crate::data_graph::{DataNode, DynOutputNode, TypedDataNode};
use crate::gpu_helpers::{DtnAllInOneComputePass, TextureReads};
use crate::ir::*;
use crate::pin::{InputPin, OutputPin, OutputPinSpec, TypedAtConstruction};
use runtime::operations::prelude::*;
use slots::prelude::{IntegerValue, NumberValue, Value};
use slots::{
    Accepts, AlphaEncoding, BoundConversion, Bundle, ElementRole, Encoding, EnumValueBridge,
    FloatWidth, IntWidth, Member, Role, Rounding, SlotType, Table, TypeKind, WireReading,
    linear_float_image_encoding,
};
use utils::Result;

/// Which pixels of an image [`DtnImagePixels`] keeps, each above its threshold.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, EnumValueBridge, EnumDataType)]
pub enum KeepPixelsBy {
    /// Those more opaque than the threshold.
    Alpha,
    /// Those brighter than the threshold, as they show over black: the luminance of their linear
    /// colour (Rec. 709), times their alpha.
    Brightness,
    /// Every pixel, whatever the threshold.
    All,
}

/// The Table of an image's pixels: a row per pixel it keeps (`keep_by`, above `threshold`),
/// every `stride`th of each row and of each column, in reading order - left to right, top to
/// bottom. Its `position` is the pixel's centre in the 2D DataNodes' space, `y` going up from -1
/// at the image's bottom to 1 at its top, `x` as far as its aspect ratio takes it; its `color`
/// the pixel's, linear, its alpha straight - the components a particle's colour holds. A Table
/// of particles, a point cloud.
///
/// Made on the GPU, its rows counted there: a kernel counts each row's kept pixels, another
/// writes each row's from where the rows above end. The order is fixed, so a particle born of a
/// row draws the same random numbers on every run.
// TODO(Particles) `color` a Color column, once the colour role holds one rather than a Vector4.
#[derive(Debug, Clone, DataNode)]
#[data_node(no_default)]
pub struct DtnImagePixels {
    pub label: Option<String>,
    pub image: InputPin<TypedAtConstruction>,
    /// An Enum value knowing its option's index, as a dropdown gives it: a label alone (a
    /// `DtnConstant` of a [`KeepPixelsBy`]) reaches the shader as no option, keeping every pixel.
    pub keep_by: InputPin<DtyKeepPixelsBy>,
    pub threshold: InputPin<DtyNumber>,
    /// Below 1, 1.
    pub stride: InputPin<DtyInteger>,
    /// What it gives (`Self::table`).
    table: Table,
}

impl DtnImagePixels {
    /// Every pixel with any opacity.
    pub const DEFAULT_THRESHOLD: NumberValue = NumberValue(0.0);
    pub const DEFAULT_STRIDE: IntegerValue = IntegerValue(1);

    pub fn new() -> Result<Self> {
        Ok(Self {
            label: None,
            image: InputPin::new_typed("image", DataType::COLOR_IMAGE),
            keep_by: InputPin::new("keep_by"),
            threshold: InputPin::new("threshold")
                .with_default(Value::Number(Self::DEFAULT_THRESHOLD)),
            stride: InputPin::new("stride").with_default(Value::Integer(Self::DEFAULT_STRIDE)),
            table: Self::table()?,
        })
    }

    /// What it reads its image as: the components it gives.
    pub fn image_accepts() -> Accepts {
        Accepts::only(linear_float_image_encoding(AlphaEncoding::Straight))
    }

    /// The Table it gives: `position`, `color`, each playing its role.
    pub fn table() -> Result<Table> {
        let column = |role: ElementRole, kind| Member {
            id: role.slot_id(),
            slot_type: SlotType::column_of(kind),
            role: Some(Role::Element(role)),
        };
        Table::new(
            vec![
                column(ElementRole::Position, TypeKind::Vector2),
                column(ElementRole::Color, TypeKind::Vector4),
            ],
            vec![],
        )
    }

    /// What its columns hold, in the Table's order.
    pub const COLUMN_ENCODINGS: [Encoding; 2] = [
        Encoding::Vector2(FloatWidth::F32),
        Encoding::Vector4(FloatWidth::F32),
    ];

    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("pixels", self.data_type())]
    }
}

impl DynOutputNode for DtnImagePixels {
    fn data_type(&self) -> DataType {
        DataType::Slot(self.table.slot_type())
    }
}

impl TypedDataNode for DtnImagePixels {
    type Outputs = Result<OutputPin<TypedAtConstruction>>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        let label = self.label.as_deref().unwrap_or("image pixels").to_owned();
        let image = self.image.require_producer()?;
        let stride = self.stride.require_producer()?;
        let size = {
            let mut size = DtnSplitImageSize::new();
            size.size
                .connect(graph.add_node(DtnImageSize::new(image.clone())));
            graph.add_node(size)
        };
        // Counted on the CPU, which sizes the buffers and the dispatches: the image's size is.
        let mut counted = |expression: &str| -> Result<OutputPin<DtyInteger>> {
            let number = {
                let mut number = DtnMathExpression::new(expression);
                for (name, value) in [("width", size.width), ("height", size.height)] {
                    if expression.contains(&format!("{{{name}}}")) {
                        number.input_pin(name)?.connect(value)?;
                    }
                }
                number.input_pin("stride")?.connect(stride)?;
                graph.add_node(number)
            };
            let mut whole = DtnConvertTo::<DtyInteger>::new_from(DataType::NUMBER);
            whole.conversion =
                BoundConversion::of_reading(WireReading::NumberToInteger(Rounding::Ceil));
            whole.input.connect(number)?;
            Ok(graph.add_node(whole))
        };
        let rows = counted("ceil({height} / max({stride}, 1))")?;
        let capacity =
            counted("ceil({width} / max({stride}, 1)) * ceil({height} / max({stride}, 1))")?;
        let keep_by = {
            let mut index = DtnConvertTo::<DtyInteger>::new_from(DataType::ENUM);
            index.input.connect(self.keep_by.require_producer()?)?;
            graph.add_node(index)
        };
        let threshold = self.threshold.require_producer()?;
        let reads = || TextureReads::ByName(vec![("image".to_owned(), Self::image_accepts())]);
        let connect_shared_inputs = |pass: &mut DtnAllInOneComputePass| -> Result<()> {
            pass.invocation_count_x.connect(rows);
            pass.input_pin("image")?.connect(image.clone())?;
            pass.input_pin("keep_by")?.connect(keep_by)?;
            pass.input_pin("threshold")?.connect(threshold)?;
            pass.input_pin("stride")?.connect(stride)
        };
        let row_counts = {
            let mut zeroed = DtnZeroedBuffer::new(Encoding::Integer(IntWidth::U32))?;
            zeroed.length.connect(rows);
            let zeroed = graph.add_node(zeroed);
            let mut pass = DtnAllInOneComputePass::new(&count_wgsl(), reads())?;
            pass.label = Some(format!("{label} counted"));
            connect_shared_inputs(&mut pass)?;
            pass.input_pin("row_counts")?.connect(zeroed)?;
            graph.add_node(pass)?.output_pin_named("row_counts")?
        };
        let written = {
            let mut pass = DtnAllInOneComputePass::new(&write_wgsl(), reads())?;
            pass.label = Some(format!("{label} written"));
            connect_shared_inputs(&mut pass)?;
            pass.input_pin("row_counts")?.connect(row_counts)?;
            // Written up to the count, which counts them.
            for (binding, encoding) in COLUMN_BINDINGS.iter().zip(Self::COLUMN_ENCODINGS) {
                let mut zeroed = DtnZeroedBuffer::new(encoding)?;
                zeroed.length.connect(capacity);
                pass.input_pin(binding)?.connect(graph.add_node(zeroed))?;
                pass.buffer_counted_by(binding, PIXEL_COUNT_BINDING)?;
            }
            pass.input_pin(PIXEL_COUNT_BINDING)?
                .connect(graph.add_node(DtnConstant::new(IntegerValue(0))))?;
            graph.add_node(pass)?
        };
        let mut pixels = DtnBundle::new(Bundle::clone(&self.table));
        pixels.label = self.label;
        for (member, binding) in self.table.members().iter().zip(COLUMN_BINDINGS) {
            pixels
                .input_pin(member.id.as_str())?
                .connect(written.output_pin_named(binding)?)?;
        }
        Ok(graph.add_node(pixels))
    }
}

/// The bindings of the write kernel's columns, in the Table's order.
const COLUMN_BINDINGS: [&str; 2] = ["positions", "colors"];
/// The write kernel's count of the pixels it wrote.
const PIXEL_COUNT_BINDING: &str = "pixel_count";

/// What both kernels declare: the image, the parameters, which pixels are kept, and how many
/// rows and columns of pixels the stride leaves. One invocation per row of those.
const COMMON_WGSL: &str = r"
@group(0) @binding(0) var image: texture_2d<f32>;
struct Parameters {
    keep_by: i32,
    threshold: f32,
    stride: i32,
}
@group(0) @binding(1) var<uniform> parameters: Parameters;

fn stride() -> u32 {
    return u32(max(parameters.stride, 1));
}

/// How many pixels the stride leaves along each axis.
fn grid_size() -> vec2<u32> {
    return (textureDimensions(image) + stride() - 1u) / stride();
}

fn is_kept(color: vec4<f32>) -> bool {
    switch parameters.keep_by {
        // Alpha.
        case 0 {
            return color.a > parameters.threshold;
        }
        // Brightness: what it shows over black.
        case 1 {
            return dot(color.rgb, vec3<f32>(0.2126, 0.7152, 0.0722)) * color.a > parameters.threshold;
        }
        // All.
        default {
            return true;
        }
    }
}
";

fn count_wgsl() -> String {
    format!(
        r"{COMMON_WGSL}
@group(0) @binding(2) var<storage, read_write> row_counts: array<u32>;

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3u) {{
    let grid = grid_size();
    let row = id.x;
    if row >= grid.y {{
        return;
    }}
    var count = 0u;
    for (var column = 0u; column < grid.x; column++) {{
        if is_kept(textureLoad(image, vec2<u32>(column, row) * stride(), 0)) {{
            count += 1u;
        }}
    }}
    row_counts[row] = count;
}}
"
    )
}

fn write_wgsl() -> String {
    format!(
        r"{COMMON_WGSL}
@group(0) @binding(2) var<storage, read> row_counts: array<u32>;
@group(0) @binding(3) var<storage, read_write> positions: array<vec2<f32>>;
@group(0) @binding(4) var<storage, read_write> colors: array<vec4<f32>>;
@group(0) @binding(5) var<storage, read_write> {PIXEL_COUNT_BINDING}: atomic<u32>;

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3u) {{
    let grid = grid_size();
    let row = id.x;
    if row >= grid.y {{
        return;
    }}
    var slot = 0u;
    for (var above = 0u; above < row; above++) {{
        slot += row_counts[above];
    }}
    let size = vec2<f32>(textureDimensions(image));
    for (var column = 0u; column < grid.x; column++) {{
        let texel = vec2<u32>(column, row) * stride();
        let color = textureLoad(image, texel, 0);
        if !is_kept(color) {{
            continue;
        }}
        // Its centre, from texels counting down from the top to y going up, its height spanning
        // 2 units.
        let centre = vec2<f32>(texel) + 0.5;
        positions[slot] = vec2<f32>(2.0 * centre.x - size.x, size.y - 2.0 * centre.y) / size.y;
        colors[slot] = color;
        slot += 1u;
    }}
    atomicAdd(&{PIXEL_COUNT_BINDING}, row_counts[row]);
}}
"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_utils::codegen_blocking;

    /// Both kernels validate, every pin of theirs wired, and the counts sizing them convert.
    #[test]
    fn the_pixels_of_an_image_codegen() {
        let mut graph = IrGraph::new();
        let image = graph.add_node(DtnParameterDyn::new(0, DataType::COLOR_IMAGE));
        let mut pixels = DtnImagePixels::new().unwrap();
        pixels.image.connect(image).unwrap();
        let keep_by = graph.add_node(DtnConstantDyn::new(KeepPixelsBy::default_value().unwrap()));
        pixels
            .keep_by
            .connect(keep_by.try_typed::<DtyKeepPixelsBy>().unwrap());
        pixels
            .threshold
            .connect(graph.add_node(DtnConstant::new(DtnImagePixels::DEFAULT_THRESHOLD)));
        pixels
            .stride
            .connect(graph.add_node(DtnConstant::new(DtnImagePixels::DEFAULT_STRIDE)));
        let pixels = graph.add_node(pixels).unwrap();
        graph.set_output(pixels);
        assert!(codegen_blocking(&graph).is_ok());
    }
}
