use crate::FRAME_WGSL;
use crate::gpu_helpers::{
    HirAllInOneComputePass, TextureReads, UniformFields, enum_position_constants_wgsl,
    enum_position_pin,
};
use crate::hir_graph::{DataOutputNode, GraphBuilder, HirNode, TypedHirNode};
use crate::ir::luminance_wgsl;
use crate::ir::*;
use crate::pin::{InputPin, OutputPin, OutputPinSpec, TypedAtConstruction};
use runtime::operations::prelude::*;
use slots::prelude::{IntegerValue, NumberValue, Value};
use slots::{
    AcceptedEncodings, AlphaEncoding, Bundle, BundleContract, ElementRole, Encoding,
    EnumValueBridge, Form, InheritedRole, LeafType, Member, OutputSlotContract, ResolutionSource,
    ResolvedConversion, Role, Rounding, SampleType, SlotId, SlotType, StorageFormats,
    StorageRequirement, Stored, Table, WireReading,
};
use utils::{OptionExt, Result};

/// The input of [`HirImagePixels`] a function wired into its `image` is baked at the size of.
const RESOLUTION: &str = "resolution";

/// Which pixels of an image [`HirImagePixels`] keeps, each above its threshold.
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

/// The Table of an ImageData's pixels, or of the one an ImageFunction is baked into: a row per
/// pixel it keeps (`keep_by`, above `threshold`), every `stride`th of each row and of each column,
/// in reading order - left to right, top to bottom. Its `position` is the pixel's centre within the
/// region of the scene frame the ImageData spans (`HirReadImageSpan`), where a function reading
/// it finds that pixel; its `color` the pixel's, linear, its alpha straight - the components a
/// particle's colour holds. A Table of particles, a point cloud.
///
/// Made on the GPU, its rows counted there: a kernel counts each row's kept pixels, another
/// writes each row's from where the rows above end. The order is fixed, so a particle born of a
/// row draws the same random numbers on every run (`284-Image Inputs and Image Pixels.md`).
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirImagePixels {
    pub label: Option<String>,
    pub image: InputPin<TypedAtConstruction>,
    pub keep_by: InputPin<DtyKeepPixelsBy>,
    pub threshold: InputPin<DtyNumber>,
    /// A stride below 1 counts as 1.
    pub stride: InputPin<DtyInteger>,
    /// The size a function wired into `image` is baked at (`Self::image_storage`). It plays the
    /// render size, which its graph plugs into it while nothing else is (`HirGraph::add_node`), as
    /// every ImageFunction is baked at by default, so the same picture made as a file or as a
    /// function gives the same Table. An ImageData keeps its own.
    pub resolution: InputPin<DtyImageSize>,
    /// What it gives (`Self::table`).
    table: Table,
}

/// Each column of the Table it gives, in order: the role it plays, what it holds, and the write
/// kernel's binding of it.
const COLUMNS: [(ElementRole, Stored, &str); 2] = [
    (ElementRole::Position, Stored::VECTOR2_F32, "positions"),
    (
        ElementRole::Color,
        Stored::shader_color(AlphaEncoding::Straight),
        "colors",
    ),
];

impl HirImagePixels {
    /// Every pixel with any opacity.
    pub const DEFAULT_THRESHOLD: NumberValue = NumberValue(0.0);
    pub const DEFAULT_STRIDE: IntegerValue = IntegerValue(1);
    pub fn new() -> Result<Self> {
        let mut resolution = InputPin::new(RESOLUTION);
        // Unplugged means the render size, which no value stands for.
        resolution.default = None;
        resolution.role = Some(Role::Inherited(InheritedRole::render_size()));
        Ok(Self {
            label: None,
            image: InputPin::new_typed("image", DataType::COLOR_IMAGE),
            keep_by: InputPin::new("keep_by"),
            threshold: InputPin::new("threshold")
                .with_default(Value::Number(Self::DEFAULT_THRESHOLD)),
            stride: InputPin::new("stride").with_default(Value::Integer(Self::DEFAULT_STRIDE)),
            resolution,
            table: Self::table()?,
        })
    }

    /// The encoding it reads its image in, which is also what its `color` column holds: linear,
    /// straight alpha (`284-Image Inputs and Image Pixels.md`).
    pub fn image_accepts() -> AcceptedEncodings {
        AcceptedEncodings::only(Encoding::linear_color(AlphaEncoding::Straight))
    }

    /// How what is wired into its `image` is stored: a texture its kernels load, an ImageFunction
    /// baked for it straight at its `resolution`, never resampled; an image file's ImageData keeps
    /// its own size.
    pub fn image_storage() -> Result<StorageRequirement> {
        Ok(StorageRequirement::new(
            StorageFormats::Sampled(SampleType::Float { filterable: true }),
            ResolutionSource::FromInput(SlotId::new(RESOLUTION)?),
        ))
    }

    /// The Table it gives: `position`, `color`, each playing its role.
    pub fn table() -> Result<Table> {
        let columns = (COLUMNS.iter())
            .map(|(role, stored, _)| {
                Member::playing(*role, SlotType::column_holding(&stored.encoding()))
            })
            .collect();
        Table::new(columns, vec![])
    }

    /// The contract of the Table it gives, each column in the encoding its kernel writes.
    pub fn output_contract() -> Result<OutputSlotContract> {
        let columns = (COLUMNS.iter())
            .map(|(role, stored, _)| {
                OutputSlotContract::column(
                    role.slot_id(),
                    LeafType::holding(&stored.encoding(), Form::List),
                    *stored,
                    None,
                )
                .with_role(Role::Element(*role))
            })
            .collect();
        Ok(OutputSlotContract::bundle(
            SlotId::new("pixels")?,
            BundleContract::new(columns, true)?,
        ))
    }

    // Feeds `HirNode::output_pin_specs`, which `#[derive(HirNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("pixels", self.data_type())]
    }
}

impl DataOutputNode for HirImagePixels {
    fn data_type(&self) -> DataType {
        DataType::Slot(self.table.slot_type())
    }
}

impl TypedHirNode for HirImagePixels {
    type Outputs = Result<OutputPin<TypedAtConstruction>>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        let label = self.label.as_deref().unwrap_or("image pixels").to_owned();
        let image = {
            let mut image = HirStored::new(
                DataType::COLOR_IMAGE,
                Self::image_accepts(),
                Self::image_storage()?,
            )?;
            image.image.connect(self.image.require_producer()?)?;
            image.connect_resolution(self.resolution.require_producer()?)?;
            graph.add_node(image)
        };
        let stride = self.stride.require_producer()?;
        let size = {
            let mut size = HirSplitImageSize::new();
            size.size
                .connect(graph.add_node(HirImageSize::new(image.clone())));
            graph.add_node(size)
        };
        // Computed on the CPU from the image's size, since they size the buffers and the
        // dispatches.
        let mut cpu_count = |expression: &str,
                             inputs: &[(&str, OutputPin<DtyInteger>)]|
         -> Result<OutputPin<DtyInteger>> {
            let number = {
                let mut number = HirMathExpression::new(expression);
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
            let mut whole = HirConvertTo::<DtyInteger>::new_from(DataType::NUMBER);
            whole.conversion =
                ResolvedConversion::of_reading(WireReading::NumberToInteger(Rounding::Ceil));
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
        let keep_by_position =
            enum_position_pin::<KeepPixelsBy>(graph, self.keep_by.require_producer()?)?;
        let threshold = self.threshold.require_producer()?;
        // The region the ImageData spans, each pixel placed within it.
        let corners = {
            let span = {
                let mut span = HirReadImageSpan::new();
                span.image.connect(image.clone())?;
                graph.add_node_with_outputs(span)
            };
            let mut corners = HirRegionCorners::new();
            corners.region.connect(span.region);
            graph.add_node_with_outputs(corners)
        };
        let reads = || TextureReads::ByName(vec![("image".to_owned(), Self::image_accepts())]);
        let connect_shared_inputs = |pass: &mut HirAllInOneComputePass| -> Result<()> {
            pass.invocation_count_x.connect(rows);
            pass.input_pin("image")?.connect(image.clone())?;
            pass.input_pin("keep_by")?.connect(keep_by_position)?;
            pass.input_pin("threshold")?.connect(threshold)?;
            pass.input_pin("stride")?.connect(stride)?;
            pass.input_pin("columns")?.connect(columns)?;
            pass.input_pin("rows")?.connect(rows)?;
            pass.input_pin("region_min")?.connect(corners.min)?;
            pass.input_pin("region_max")?.connect(corners.max)
        };
        let row_counts = {
            let zeroed = HirZeroedBuffer::new(Stored::INTEGER_U32, BufferLengthSlot::count(rows))?;
            let zeroed = graph.add_node(zeroed);
            let mut pass = HirAllInOneComputePass::new(&count_wgsl(), reads(), &[])?;
            pass.label = Some(format!("{label} counted"));
            connect_shared_inputs(&mut pass)?;
            pass.input_pin("row_counts")?.connect(zeroed)?;
            graph.add_node(pass)?.output_pin_named("row_counts")?
        };
        let written = {
            let mut pass = HirAllInOneComputePass::new(&write_wgsl(), reads(), &[])?;
            pass.label = Some(format!("{label} written"));
            connect_shared_inputs(&mut pass)?;
            pass.input_pin("row_counts")?.connect(row_counts)?;
            for (_, stored, binding) in COLUMNS {
                // Sized to the capacity; only the first `pixel_count` rows are written.
                let zeroed = HirZeroedBuffer::new(stored, BufferLengthSlot::count(capacity))?;
                pass.declare_storage_element(binding, stored.encoding())?;
                pass.input_pin(binding)?.connect(graph.add_node(zeroed))?;
                pass.buffer_counted_by(binding, PIXEL_COUNT_BINDING)?;
            }
            pass.input_pin(PIXEL_COUNT_BINDING)?
                .connect(graph.add_node(HirConstant::new(IntegerValue(0))))?;
            graph.add_node(pass)?
        };
        let mut pixels = HirBundle::new(Bundle::clone(&self.table));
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

/// What both kernels declare: the image, the parameters - which pixels are kept, the grid of
/// `columns` by `rows` pixels the stride leaves, and the corners of the region the image spans -
/// and the test of a pixel. One invocation per row of the grid.
// TODO(Image) an invocation handles a whole row of the grid, and the write kernel's sums the
// counts of every row above it: O(rows^2). For an image large enough to animate, one invocation
// per pixel instead, the counts summed by a two-level scan keeping the reading order.
fn shared_wgsl() -> String {
    // `KEEP_BY_ALPHA` and the others, numbered as `keep_by`'s conversion numbers them.
    let options = enum_position_constants_wgsl::<KeepPixelsBy>("KEEP_BY");
    format!(
        r"@group(0) @binding(0) var image: texture_2d<f32>;
struct Parameters {{
    keep_by: i32,
    threshold: f32,
    stride: i32,
    columns: i32,
    rows: i32,
    region_min: vec2<f32>,
    region_max: vec2<f32>,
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
        // `default` only because WGSL requires one: `keep_by` is always one of the options.
        case KEEP_BY_ALL, default {{
            return true;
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
    format!(
        r"{shared}
{FRAME_WGSL}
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
        let uv = (vec2<f32>(texel) + 0.5) / size;
        positions[out_row] = scene_from_uv_in_region(uv, parameters.region_min, parameters.region_max);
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
        let image = graph.add_node(HirParameterDyn::new(0, DataType::COLOR_IMAGE));
        let mut pixels = HirImagePixels::new().unwrap();
        pixels.image.connect(image).unwrap();
        pixels
            .keep_by
            .connect(graph.add_node(HirConstant::new(KeepPixelsBy::Brightness)));
        pixels
            .threshold
            .connect(graph.add_node(HirConstant::new(HirImagePixels::DEFAULT_THRESHOLD)));
        pixels
            .stride
            .connect(graph.add_node(HirConstant::new(HirImagePixels::DEFAULT_STRIDE)));
        pixels.resolution.connect(graph.render_size());
        let pixels = graph.add_node(pixels).unwrap();
        graph.set_output(pixels);
        assert!(codegen_blocking(&graph).is_ok());
    }
}
