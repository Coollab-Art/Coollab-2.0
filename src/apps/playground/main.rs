// // use naga::common::wgsl;
// // use naga::valid::{Capabilities, ValidationFlags, Validator};

// use naga::back::wgsl::WriterFlags;

// fn main() {
//     let wgsl_source = "
//     fn from_XYZ(xyz: vec3f) -> vec3f
//     {
//     let x: f32 = 2;
//     abs(x);
//     return xyz * mat3x3f(
//         3.2406, -1.5372, -0.4986,
//         -0.9689, 1.8758, 0.0415,
//         0.0557, -0.2040, 1.0570,
//         );
//         }
//         const bob = 3.1;
//         fn to_XYZ(rgb: vec3f) -> vec3f
//         {
//         return rgb * mat3x3f(
//            helper( 0.4124 + bob), 0.3576, 0.1805,
//             0.2126, 0.7152, 0.0722,
//             0.0193, 0.1192, 0.9505,
//             );
//             }
//             fn helper(x: f32) ->f32{
//             return x;
//             }
// ";

//     // Parse the source into a Module.
//     let mut module: naga::Module = naga::front::wgsl::parse_str(wgsl_source).unwrap();
//     for (_handle, function) in module.functions.iter_mut() {
//         if let Some(name) = &function.name {
//             function.name = Some(format!("{}_hello", name));
//         }
//     }

//     println!("{:#?}", module.functions);

//     // Take the first function handle
//     let mut iter = module.functions.iter();
//     iter.next();
//     iter.next();
//     let (first_handle, first_function) = iter.next().unwrap();
//     drop(iter);
//     // Create a temporary module with only this function
//     module = naga::Module {
//         functions: {
//             let mut map = naga::Arena::default();
//             // map.append(first_function, first_function.)
//             map.append(first_function.clone(), naga::Span::new(0, 1));
//             map
//         },
//         ..module
//     };

//     // Validate the module.
//     // Validation can be made less restrictive by changing the ValidationFlags.
//     let module_info: naga::valid::ModuleInfo = naga::valid::Validator::new(
//         naga::valid::ValidationFlags::all(),
//         naga::valid::Capabilities::all(),
//     )
//     .subgroup_stages(naga::valid::ShaderStages::all())
//     .subgroup_operations(naga::valid::SubgroupOperationSet::all())
//     .validate(&module)
//     .unwrap();

//     // println!("{:#?}", module.functions);

//     let mut out = String::new();
//     naga::back::wgsl::Writer::new(&mut out, WriterFlags::empty()).write(&module, &module_info);
//     println!("{out}");
// }

//
//
//

// use nokhwa::pixel_format::RgbFormat;
// use nokhwa::utils::*;
// use nokhwa::*;

// fn main() {
//     // first camera in system
//     let index = CameraIndex::Index(0);
//     // request the absolute highest resolution CameraFormat that can be decoded to RGB.
//     let requested =
//         RequestedFormat::new::<RgbFormat>(RequestedFormatType::AbsoluteHighestFrameRate);
//     // make the camera
//     let mut camera = Camera::new(index, requested).unwrap();

//     // get a frame
//     loop {
//         if let Ok(frame) = camera.frame() {
//             println!("Captured Single Frame of {}", frame.buffer().len());
//             // decode into an ImageBuffer
//             let decoded = frame.decode_image::<RgbFormat>().unwrap();
//             println!("Decoded Frame of {}", decoded.len());
//         } else {
//             println!("none");
//         }
//     }
// }

//
//
//

// use nokhwa::query;

// // TODO(Playground) move to playground
// // Use human_name as the id, and if it's not found fallback to whatever camera is available

// pub fn test() {
//     // nokhwa::nokhwa_initialize(on_complete);
//     // Query all available camera devices
//     loop {
//         println!("{:?}", nokhwa::query(nokhwa::native_api_backend().unwrap()));
//     }
//     // let cameras = query(nokhwa::utils::Query::default()).expect("Failed to query cameras");

//     // for (index, camera_info) in cameras.iter().enumerate() {
//     //     println!("Camera {}:", index);
//     //     println!("  Index: {}", camera_info.index());
//     //     println!("  Name:  {}", camera_info.human_name());
//     //     println!();
//     // }
// }
