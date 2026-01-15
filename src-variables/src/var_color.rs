// use super::*;

// #[derive(Serialize, Deserialize, Clone, Debug)]
// pub struct Color {
//     pub data: ColorData,
//     pub metadata: ColorMetadata,
// }

// #[derive(Serialize, Deserialize, Clone, Debug)]
// #[repr(C)]
// pub enum ColorData{
//     sRGB_StraightA{}
// };

// #[derive(Serialize, Deserialize, Clone, Debug)]
// pub struct ColorMetadata {
//     pub default: ColorData,
//     pub identity: Option<ColorData>,
// }

// impl Default for FloatMetadata {
//     fn default() -> Self {
//         Self {
//             default: 0.0,
//             min: 0.0,
//             max: 1.0,
//             steps: None,
//         }
//     }
// }

// #[typetag::serde]
// impl VariableContent for Float {
//     fn as_bytes(&self) -> &[u8] {
//         bytemuck::bytes_of(&self.data.0)
//     }

//     fn glsl_type_as_string(&self) -> &'static str {
//         "float"
//     }

//     fn eval_uniform_in_glsl(&self, name: &str) -> String {
//         name.to_string()
//     }
// }

// // #[derive(serde::Deserialize, serde::Serialize, Clone, Debug)]
// // struct Color {
// //     sRGB: String, // TODO use a vec4 (and specify alpha space?)
// // }
// // #[typetag::serde]
// // impl VariableContent for Color {
// //     fn debug(&self) -> String {
// //         format!("Color: sRGB({})", self.sRGB)
// //     }
// // }

// // // sRGB, range [0, 1], straight alpha
// // #[derive(Serialize, Deserialize, Clone)]
// // pub struct ColorAndAlpha {
// //     pub r: f32,
// //     pub g: f32,
// //     pub b: f32,
// //     pub a: f32,
// // }
