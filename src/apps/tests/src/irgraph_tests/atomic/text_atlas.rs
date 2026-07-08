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
                StringValue("abcdefghijklmnopqrstuvwxyz\nABCDEFGHIJKLMNOPQRSTUVWXYZ\n1234567890\n !@#$%^&*()_+-=[]{};':\",./<>?|😶‍🌫️💸⚙️".to_string()),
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
                FloatValue(48.0),
                FloatMetadata::default(),
            ),
        },
    );
    let size_node = graph.add_node(IrnVariable::<dtype::Float>::new(size_id));

    // Pipeline
    let load_font = graph.add_node(IrnLoadFont::default());

    let mut shape_text = IrnShapeText::default();
    shape_text.input_pins.font_system.connect(load_font);
    shape_text.input_pins.text.connect(text_node);
    shape_text.input_pins.size.connect(size_node);
    let shape_text_node = graph.add_node(shape_text);

    let mut gen_atlas = IrnGenerateGlyphAtlas::default();
    gen_atlas.input_pins.font_system.connect(load_font);
    gen_atlas.input_pins.layout.connect(shape_text_node);
    let gen_atlas_node = graph.add_node(gen_atlas);

    let mut extract_atlas = IrnExtractGlyphAtlasImage::default();
    extract_atlas.input_pins.atlas.connect(gen_atlas_node);
    let extract_atlas_node = graph.add_node(extract_atlas);

    // Set output to the extracted image
    graph.set_output(extract_atlas_node);
    
    Ok(ctx.finish(graph))
}
