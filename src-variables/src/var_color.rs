// #[derive(serde::Deserialize, serde::Serialize, Clone, Debug)]
// struct Color {
//     sRGB: String, // TODO use a vec4 (and specify alpha space?)
// }
// #[typetag::serde]
// impl VariableContent for Color {
//     fn debug(&self) -> String {
//         format!("Color: sRGB({})", self.sRGB)
//     }
// }

// // sRGB, range [0, 1], straight alpha
// #[derive(Serialize, Deserialize, Clone)]
// pub struct ColorAndAlpha {
//     pub r: f32,
//     pub g: f32,
//     pub b: f32,
//     pub a: f32,
// }
