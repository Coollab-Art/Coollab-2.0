use naga::front::{glsl, wgsl};

fn main() {
    let source = r#"
    out vec4 gl_FragColor;
    layout(set = 0, binding = 0) uniform texture2D isf_textures[5];
layout(set = 0, binding = 1) uniform sampler   isf_samplers[5];
            void main(){
            gl_FragColor = vec4(1,1,1,1);
            }
            "#;

    let module = glsl::Frontend::default()
        .parse(
            &glsl::Options {
                stage: naga::ShaderStage::Fragment,
                defines: Default::default(),
            },
            source,
        )
        .expect("GLSL parse failed");

    //     let source = r#"

    // const inputImage: i32 = 0;

    // fn IMG_NORM_PIXEL(texname: i32, uv: vec2f)
    // {
    // }

    // fn main(){
    // let isf_FragNormCoord = vec2f(0, 0);
    // IMG_NORM_PIXEL(inputImage, isf_FragNormCoord);
    // }
    //     "#;
    //     let module = wgsl::parse_str(source);

    println!("{module:#?}");
}
