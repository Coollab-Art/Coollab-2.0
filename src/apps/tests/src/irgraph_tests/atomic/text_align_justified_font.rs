use crate::Result;
use compiler_backend::ir::*;
use runtime::operations::prelude::*;
use values::prelude::*;
use variables::prelude::*;

pub fn test() -> Result<Ir> {
    let mut graph = IrnGraph::default();
    let mut ctx = IrConstructionCtx::default();

    // Setup Text input
    let text_id = VariableId("text".to_owned());
    ctx.register_variable(
        text_id.clone(),
        NamedVariable {
            name: "text".to_owned(),
            value: ValueWithMetadata::String(
                StringValue("This is a justified text block rendered with a custom font.\nWhen text is justified, the spacing between words is stretched so that each line exactly fills the maximum width of the layout (800 pixels here). This gives the paragraph clean, straight edges on both the left and the right sides, just like in a printed newspaper or a book.".to_string()),
                StringMetadata::default(),
            ),
        },
    );
    let text_node = graph.add_node(IrnVariable::<dtype::String>::new(text_id));

    // Setup Size input
    let size_id = VariableId("size".to_owned());
    ctx.register_variable(
        size_id.clone(),
        NamedVariable {
            name: "size".to_owned(),
            value: ValueWithMetadata::Float(
                FloatValue(5.0),
                FloatMetadata::default(),
            ),
        },
    );
    let size_node = graph.add_node(IrnVariable::<dtype::Float>::new(size_id));

    // Setup Font Path input (using the custom font requested by the user)
    let font_path_id = VariableId("font_path".to_owned());
    ctx.register_variable(
        font_path_id.clone(),
        NamedVariable {
            name: "font_path".to_owned(),
            value: ValueWithMetadata::Path(
                PathValue::new(r"C:\Users\Guillaume Tritsch\AppData\Local\Microsoft\Windows\Fonts\Boldonse-Regular.ttf"),
                PathMetadata::default(),
            ),
        },
    );
    let font_path_node = graph.add_node(IrnVariable::<dtype::Path>::new(font_path_id));

    // Setup Line Height Multiplier input
    let lh_mult_id = VariableId("line_height_multiplier".to_owned());
    ctx.register_variable(
        lh_mult_id.clone(),
        NamedVariable {
            name: "line_height_multiplier".to_owned(),
            value: ValueWithMetadata::Float(
                FloatValue(1.2),
                FloatMetadata::default(),
            ),
        },
    );
    let lh_mult_node = graph.add_node(IrnVariable::<dtype::Float>::new(lh_mult_id));

    // Setup Letter Spacing input
    let letter_spacing_id = VariableId("letter_spacing".to_owned());
    ctx.register_variable(
        letter_spacing_id.clone(),
        NamedVariable {
            name: "letter_spacing".to_owned(),
            value: ValueWithMetadata::Float(
                FloatValue(0.0),
                FloatMetadata::default(),
            ),
        },
    );
    let letter_spacing_node = graph.add_node(IrnVariable::<dtype::Float>::new(letter_spacing_id));

    // Setup Alignment input
    let alignment_id = VariableId("alignment".to_owned());
    ctx.register_variable(
        alignment_id.clone(),
        NamedVariable {
            name: "alignment".to_owned(),
            value: TextAlign::Justified.into(),
        },
    );
    let alignment_node = graph.add_node(IrnVariable::<dtype::Enum>::new(alignment_id));

    // Setup Max Width input (0 = unbounded)
    let max_width_id = VariableId("max_width".to_owned());
    ctx.register_variable(
        max_width_id.clone(),
        NamedVariable {
            name: "max_width".to_owned(),
            value: ValueWithMetadata::Float(
                FloatValue(800.0),
                FloatMetadata::default(),
            ),
        },
    );
    let max_width_node = graph.add_node(IrnVariable::<dtype::Float>::new(max_width_id));

    
    // Setup Color input
    let color_id = VariableId("color".to_owned());
    ctx.register_variable(
        color_id.clone(),
        NamedVariable {
            name: "color".to_owned(),
            value: ValueWithMetadata::Color(
                ColorValue { r: 1.0, g: 1.0, b: 1.0, a: 1.0 },
                ColorMetadata::default(),
            ),
        },
    );
    let color_node = graph.add_node(IrnVariable::<dtype::Color>::new(color_id));

    // Unit input
    let unit_id = VariableId("unit".to_owned());
    ctx.register_variable(
        unit_id.clone(),
        NamedVariable {
            name: "unit".to_owned(),
            value: ValueWithMetadata::String(
                StringValue("vh".to_string()),
                StringMetadata::default(),
            ),
        },
    );
    let unit_node = graph.add_node(IrnVariable::<dtype::String>::new(unit_id));

// Pipeline
    let mut load_font = IrnLoadFont::default();
    load_font.input_pins.path.connect(font_path_node);
    let load_font_node = graph.add_node(load_font);

    
    let mut to_rich_text = IrnPlainTextToRichText::default();
    to_rich_text.input_pins.text.connect(text_node);
    to_rich_text.input_pins.font_unit.connect(unit_node);
    to_rich_text.input_pins.font_size.connect(size_node);
    to_rich_text.input_pins.color.connect(color_node);
    let to_rich_text_node = graph.add_node(to_rich_text);

    let mut shape_text = IrnShapeText::default();
    shape_text.input_pins.font_system.connect(load_font_node);
    shape_text.input_pins.text.connect(to_rich_text_node);
    shape_text.input_pins.line_height_multiplier.connect(lh_mult_node);
    shape_text.input_pins.letter_spacing.connect(letter_spacing_node);
    shape_text.input_pins.letter_spacing_unit.connect(unit_node);
    shape_text.input_pins.max_width_unit.connect(unit_node);
    shape_text.input_pins.alignment.connect(alignment_node);
    shape_text.input_pins.max_width.connect(max_width_node);
    let shape_text_node = graph.add_node(shape_text);

    let mut gen_atlas = IrnGenerateGlyphAtlas::default();
    gen_atlas.input_pins.font_system.connect(load_font_node);
    gen_atlas.input_pins.layout.connect(shape_text_node);
    let gen_atlas_node = graph.add_node(gen_atlas);

    let mut render_text = IrnRenderText::default();
    render_text.input_pins.layout.connect(shape_text_node);
    render_text.input_pins.atlas.connect(gen_atlas_node);
    let render_text_node = graph.add_node(render_text);

    // Set output
    graph.set_output(render_text_node);
    
    Ok(ctx.finish(graph))
}
