use super::position_of_texel_wgsl;
use crate::data_graph::{DataNode, DynOutputNode, TypedDataNode};
use crate::gpu_helpers::{DtnAllInOneComputePass, TextureReads};
use crate::ir::*;
use crate::pin::{InputPin, OutputPin, OutputPinSpec, TypedAtConstruction};
use runtime::gpu::texel_conversion::luminance_wgsl;
use runtime::operations::prelude::*;
use slots::prelude::{IntegerValue, NumberValue, Value};
use slots::{
    Accepts, AlphaEncoding, BoundConversion, Bundle, BundleContract, ElementRole, Encoding,
    EnumValueBridge, FloatWidth, IntWidth, Member, OutputSlotContract, Produces, Role, Rounding,
    Shape, SimpleType, SlotId, SlotType, Table, WireReading, linear_float_image_encoding,
};
use utils::{OptionExt, Result};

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
/// at the image's bottom to 1 at its top, `x` as far as its aspect ratio takes it
/// (`position_of_texel_wgsl`); its `color` the pixel's, linear, its alpha straight - the
/// components a particle's colour holds. A Table of particles, a point cloud.
///
/// Made on the GPU, its rows counted there: a kernel counts each row's kept pixels, another
/// writes each row's from where the rows above end. The order is fixed, so a particle born of a
/// row draws the same random numbers on every run (`284-Image Inputs and Image Pixels.md`).
// TODO(Particles) `color` a Color column, once the colour role holds one rather than a Vector4.
#[derive(Debug, Clone, DataNode)]
#[data_node(no_default)]
pub struct DtnImagePixels {
    pub label: Option<String>,
    pub image: InputPin<TypedAtConstruction>,
    /// Must carry its option's index, as a dropdown's value does: a label-only value (a
    /// `DtnConstant` of a [`KeepPixelsBy`]) reaches the shader as no option and keeps no pixel.
    pub keep_by: InputPin<DtyKeepPixelsBy>,
    pub threshold: InputPin<DtyNumber>,
    /// A stride below 1 counts as 1.
    pub stride: InputPin<DtyInteger>,
    /// What it gives (`Self::table`).
    table: Table,
}

/// Each column of the Table it gives, in order: the role it plays, what it holds, and the write
/// kernel's binding of it.
const COLUMNS: [(ElementRole, Encoding, &str); 2] = [
    (
        ElementRole::Position,
        Encoding::Vector2(FloatWidth::F32),
        "positions",
    ),
    (
        ElementRole::Color,
        Encoding::Vector4(FloatWidth::F32),
        "colors",
    ),
];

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

    /// The encoding it reads its image in, which is also what its `color` column holds: linear,
    /// straight alpha, f32 (`284-Image Inputs and Image Pixels.md`).
    pub fn image_accepts() -> Accepts {
        Accepts::only(linear_float_image_encoding(AlphaEncoding::Straight))
    }

    /// The Table it gives: `position`, `color`, each playing its role.
    pub fn table() -> Result<Table> {
        let columns = (COLUMNS.iter())
            .map(|(role, encoding, _)| Member {
                id: role.slot_id(),
                slot_type: SlotType::column_of(encoding.kind()),
                role: Some(Role::Element(*role)),
            })
            .collect();
        Table::new(columns, vec![])
    }

    /// The contract of the Table it gives, each column in the encoding its kernel writes.
    pub fn output_contract() -> Result<OutputSlotContract> {
        let columns = (COLUMNS.iter())
            .map(|(role, encoding, _)| {
                OutputSlotContract::column(
                    role.slot_id(),
                    SimpleType::shaped(encoding.kind(), Shape::Buffer),
                    Produces::Fixed(*encoding),
                )
                .with_role(Role::Element(*role))
            })
            .collect();
        Ok(OutputSlotContract::bundle(
            SlotId::new("pixels")?,
            BundleContract::new(columns, true)?,
        ))
    }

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
        // Computed on the CPU from the image's size, since they size the buffers and the
        // dispatches.
        let mut cpu_count = |expression: &str,
                             inputs: &[(&str, OutputPin<DtyInteger>)]|
         -> Result<OutputPin<DtyInteger>> {
            let number = {
                let mut number = DtnMathExpression::new(expression);
                let names: Vec<String> = (number.named_inputs.iter())
                    .map(|pin| pin.name.clone())
                    .collect();
                for name in names {
                    let (_, producer) = (inputs.iter())
                        .find(|(input, _)| *input == name)
                        .with_internal_context(|| {
                            format!("nothing feeds `{name}` of {expression}")
                        })?;
                    number.input_pin(&name)?.connect(*producer)?;
                }
                graph.add_node(number)
            };
            let mut whole = DtnConvertTo::<DtyInteger>::new_from(DataType::NUMBER);
            whole.conversion =
                BoundConversion::of_reading(WireReading::NumberToInteger(Rounding::Ceil));
            whole.input.connect(number)?;
            Ok(graph.add_node(whole))
        };
        // The grid of pixels the stride leaves, which both kernels walk.
        let columns = cpu_count(
            "ceil({width} / max({stride}, 1))",
            &[("width", size.width), ("stride", stride)],
        )?;
        let rows = cpu_count(
            "ceil({height} / max({stride}, 1))",
            &[("height", size.height), ("stride", stride)],
        )?;
        let capacity = cpu_count(
            "{columns} * {rows}",
            &[("columns", columns), ("rows", rows)],
        )?;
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
            pass.input_pin("stride")?.connect(stride)?;
            pass.input_pin("columns")?.connect(columns)?;
            pass.input_pin("rows")?.connect(rows)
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
            for (_, encoding, binding) in COLUMNS {
                // Sized to the capacity; only the first `pixel_count` rows are written.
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
        for (role, _, binding) in COLUMNS {
            pixels
                .input_pin(role.slot_id().as_str())?
                .connect(written.output_pin_named(binding)?)?;
        }
        Ok(graph.add_node(pixels))
    }
}

/// The write kernel's count of the pixels it wrote.
const PIXEL_COUNT_BINDING: &str = "pixel_count";

/// What both kernels declare: the image, the parameters - which pixels are kept, and the grid of
/// `columns` by `rows` pixels the stride leaves - and the test of a pixel. One invocation per row
/// of the grid.
// TODO(Image) an invocation handles a whole row of the grid, and the write kernel's sums the
// counts of every row above it: O(rows^2). For an image large enough to animate, one invocation
// per pixel instead, the counts summed by a two-level scan keeping the reading order.
fn shared_wgsl() -> String {
    let options: String = (KeepPixelsBy::variants().iter().enumerate())
        .map(|(index, option)| {
            format!(
                "const KEEP_BY_{} = {index}i;\n",
                option.label().to_uppercase()
            )
        })
        .collect();
    format!(
        r"@group(0) @binding(0) var image: texture_2d<f32>;
struct Parameters {{
    keep_by: i32,
    threshold: f32,
    stride: i32,
    columns: i32,
    rows: i32,
}}
@group(0) @binding(1) var<uniform> parameters: Parameters;
{options}{luminance}
fn texel_at(column: u32, row: u32) -> vec2<u32> {{
    return vec2<u32>(column, row) * u32(max(parameters.stride, 1));
}}

fn is_kept(color: vec4<f32>) -> bool {{
    switch parameters.keep_by {{
        case KEEP_BY_ALPHA {{
            return color.a > parameters.threshold;
        }}
        // What it shows over black.
        case KEEP_BY_BRIGHTNESS {{
            return luminance(color.rgb) * color.a > parameters.threshold;
        }}
        case KEEP_BY_ALL {{
            return true;
        }}
        // No option: an Enum value without its index (`DtnImagePixels::keep_by`).
        default {{
            return false;
        }}
    }}
}}
",
        luminance = luminance_wgsl()
    )
}

fn count_wgsl() -> String {
    format!(
        r"{shared}
@group(0) @binding(2) var<storage, read_write> row_counts: array<u32>;

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3u) {{
    let row = id.x;
    if row >= u32(parameters.rows) {{
        return;
    }}
    var count = 0u;
    for (var column = 0u; column < u32(parameters.columns); column++) {{
        if is_kept(textureLoad(image, texel_at(column, row), 0)) {{
            count += 1u;
        }}
    }}
    row_counts[row] = count;
}}
",
        shared = shared_wgsl()
    )
}

fn write_wgsl() -> String {
    let position = position_of_texel_wgsl("centre", "size");
    format!(
        r"{shared}
@group(0) @binding(2) var<storage, read> row_counts: array<u32>;
@group(0) @binding(3) var<storage, read_write> positions: array<vec2<f32>>;
@group(0) @binding(4) var<storage, read_write> colors: array<vec4<f32>>;
@group(0) @binding(5) var<storage, read_write> {PIXEL_COUNT_BINDING}: atomic<u32>;

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3u) {{
    let row = id.x;
    if row >= u32(parameters.rows) {{
        return;
    }}
    var out_row = 0u;
    for (var above = 0u; above < row; above++) {{
        out_row += row_counts[above];
    }}
    let size = vec2<f32>(textureDimensions(image));
    for (var column = 0u; column < u32(parameters.columns); column++) {{
        let texel = texel_at(column, row);
        let color = textureLoad(image, texel, 0);
        if !is_kept(color) {{
            continue;
        }}
        let centre = vec2<f32>(texel) + 0.5;
        positions[out_row] = {position};
        colors[out_row] = color;
        out_row += 1u;
    }}
    atomicAdd(&{PIXEL_COUNT_BINDING}, row_counts[row]);
}}
",
        shared = shared_wgsl()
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
