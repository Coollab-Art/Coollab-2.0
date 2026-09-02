use crate::Result;
use compiler_backend::ir::*;
use runtime::operations::prelude::*;
use values::prelude::*;
use variables::prelude::*;

pub fn test() -> Result<Ir> {
    let mut graph = IrnGraph::default();
    let mut ctx = IrConstructionCtx::default();

    // 1. Text input
    let text_id = VariableId("text".to_owned());
    ctx.register_variable(
        text_id.clone(),
        NamedVariable {
            name: "text".to_owned(),
            value: ValueWithMetadata::String(
                StringValue("Falling & Spinning!".to_string()),
                StringMetadata::default(),
            ),
        },
    );
    let text_node = graph.add_node(IrnVariable::<dtype::String>::new(text_id));

    // Size input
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

    // Duration input
    let duration_id = VariableId("duration".to_owned());
    ctx.register_variable(
        duration_id.clone(),
        NamedVariable {
            name: "duration".to_owned(),
            value: ValueWithMetadata::Float(
                FloatValue(1.0),
                FloatMetadata::default(),
            ),
        },
    );
    let duration_node = graph.add_node(IrnVariable::<dtype::Float>::new(duration_id));

    // Delay per char input
    let delay_id = VariableId("delay_per_char".to_owned());
    ctx.register_variable(
        delay_id.clone(),
        NamedVariable {
            name: "delay_per_char".to_owned(),
            value: ValueWithMetadata::Float(
                FloatValue(0.1),
                FloatMetadata::default(),
            ),
        },
    );
    let delay_node = graph.add_node(IrnVariable::<dtype::Float>::new(delay_id));

    // Rotation distance input
    let distance_id = VariableId("rotation_distance".to_owned());
    ctx.register_variable(
        distance_id.clone(),
        NamedVariable {
            name: "rotation_distance".to_owned(),
            value: ValueWithMetadata::Float(
                FloatValue(360.0),
                FloatMetadata::default(),
            ),
        },
    );
    let distance_node = graph.add_node(IrnVariable::<dtype::Float>::new(distance_id));

    // Fall distance input
    let fall_dist_id = VariableId("fall_distance".to_owned());
    ctx.register_variable(
        fall_dist_id.clone(),
        NamedVariable {
            name: "fall_distance".to_owned(),
            value: ValueWithMetadata::Float(
                FloatValue(20.0), // 20 units above
                FloatMetadata::default(),
            ),
        },
    );
    let fall_dist_node = graph.add_node(IrnVariable::<dtype::Float>::new(fall_dist_id));

    let lh_mult_id = VariableId("line_height_multiplier".to_owned());
    ctx.register_variable(
        lh_mult_id.clone(),
        NamedVariable {
            name: "line_height_multiplier".to_owned(),
            value: ValueWithMetadata::Float(FloatValue(1.0), FloatMetadata::default()),
        },
    );
    let lh_mult_node = graph.add_node(IrnVariable::<dtype::Float>::new(lh_mult_id));

    let letter_spacing_id = VariableId("letter_spacing".to_owned());
    ctx.register_variable(
        letter_spacing_id.clone(),
        NamedVariable {
            name: "letter_spacing".to_owned(),
            value: ValueWithMetadata::Float(FloatValue(0.0), FloatMetadata::default()),
        },
    );
    let letter_spacing_node = graph.add_node(IrnVariable::<dtype::Float>::new(letter_spacing_id));

    let alignment_id = VariableId("alignment".to_owned());
    ctx.register_variable(
        alignment_id.clone(),
        NamedVariable {
            name: "alignment".to_owned(),
            value: TextAlign::Left.into(),
        },
    );
    let alignment_node = graph.add_node(IrnVariable::<dtype::Enum>::new(alignment_id));

    let max_width_id = VariableId("max_width".to_owned());
    ctx.register_variable(
        max_width_id.clone(),
        NamedVariable {
            name: "max_width".to_owned(),
            value: ValueWithMetadata::Float(FloatValue(0.0), FloatMetadata::default()),
        },
    );
    let max_width_node = graph.add_node(IrnVariable::<dtype::Float>::new(max_width_id));

    // Color input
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

    let mut to_rich_text = IrnPlainTextToRichText::default();
    to_rich_text.input_pins.text.connect(text_node);
    to_rich_text.input_pins.font_size.connect(size_node);
    to_rich_text.input_pins.font_unit.connect(unit_node);
    to_rich_text.input_pins.color.connect(color_node);
    let to_rich_text_node = graph.add_node(to_rich_text);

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

    // TIME
    let time_var_id = VariableId("time".to_owned());
    ctx.register_variable(
        time_var_id.clone(),
        NamedVariable {
            name: "time".to_owned(),
            value: ValueWithMetadata::Time(TimeValue::ZERO, TimeMetadata::default()),
        },
    );
    let time_node = graph.add_node(IrnTime::new(time_var_id, TimeField::Time));

    // 1st Animation: AnimateTextFall
    let mut animate_fall = ir_nodes::irn_animate_text_fall::IrnAnimateTextFall::default();
    animate_fall.input_pins.text.connect(to_rich_text_node);
    animate_fall.input_pins.time.connect(time_node);
    animate_fall.input_pins.delay_per_char.connect(delay_node);
    animate_fall.input_pins.fall_distance.connect(fall_dist_node);
    let animate_fall_node = graph.add_node(animate_fall);

    // 2nd Animation: AnimateTextRotate
    let mut animate_rotate = ir_nodes::irn_animate_text_rotate::IrnAnimateTextRotate::default();
    animate_rotate.input_pins.text.connect(animate_fall_node); // Chain output of fall
    animate_rotate.input_pins.time.connect(time_node);
    animate_rotate.input_pins.duration.connect(duration_node);
    animate_rotate.input_pins.delay_per_char.connect(delay_node);
    animate_rotate.input_pins.rotation_distance.connect(distance_node);
    let animate_rotate_node = graph.add_node(animate_rotate);

    // Shape Text
    let mut shape_text = IrnShapeText::default();
    shape_text.input_pins.text.connect(animate_rotate_node);
    let mut load_font1 = IrnLoadFont::default();
    load_font1.input_pins.path.connect(font_path_node);
    shape_text.input_pins.font_system.connect(graph.add_node(load_font1));
    shape_text.input_pins.line_height_multiplier.connect(lh_mult_node);
    shape_text.input_pins.letter_spacing.connect(letter_spacing_node);
    shape_text.input_pins.letter_spacing_unit.connect(unit_node);
    shape_text.input_pins.max_width_unit.connect(unit_node);
    shape_text.input_pins.alignment.connect(alignment_node);
    shape_text.input_pins.max_width.connect(max_width_node);
    let shape_text_node = graph.add_node(shape_text);

    // Generate Atlas
    let mut gen_atlas = IrnGenerateGlyphAtlas::default();
    let mut load_font2 = IrnLoadFont::default();
    load_font2.input_pins.path.connect(font_path_node);
    gen_atlas.input_pins.font_system.connect(graph.add_node(load_font2));
    gen_atlas.input_pins.layout.connect(shape_text_node);
    let gen_atlas_node = graph.add_node(gen_atlas);

    // Render Text
    let mut render_text = IrnRenderText::default();
    render_text.input_pins.layout.connect(shape_text_node);
    render_text.input_pins.atlas.connect(gen_atlas_node);
    let render_text_node = graph.add_node(render_text);

    graph.set_output(render_text_node);

    Ok(ctx.finish(graph))
}
