// #[derive(Serialize, Deserialize, Clone)]
// pub struct ColorStop {
//     pub position: f32,
//     pub color: ColorAndAlpha,
// }

// #[derive(Serialize, Deserialize, Clone)]
// pub struct ColorGradient {
//     pub stops: Vec<ColorStop>, // Always sorted by stop.position
// }

// impl Default for ColorGradient {
//     fn default() -> Self {
//         ColorGradient {
//             stops: vec![
//                 ColorStop {
//                     position: 0.0,
//                     color: ColorAndAlpha {
//                         r: 0.0,
//                         g: 0.0,
//                         b: 0.0,
//                         a: 1.0,
//                     },
//                 },
//                 ColorStop {
//                     position: 1.0,
//                     color: ColorAndAlpha {
//                         r: 1.0,
//                         g: 1.0,
//                         b: 1.0,
//                         a: 1.0,
//                     },
//                 },
//             ],
//         }
//     }
// }
