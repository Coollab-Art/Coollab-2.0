//! A ValueFunction, code its consumer splices into its own shader. Like `bundle`, it mirrors no
//! `runtime` operation: it exists only until its consumer expands, and nothing lowers it.

mod converted;
mod hir_sample_image;
mod hir_value_function;
mod rows;
#[cfg(test)]
mod tests;
mod unit_boundary;

pub(crate) use converted::CONVERTED_INPUT;
pub use hir_sample_image::HirSampleImage;
pub(crate) use hir_sample_image::{grid_of, premultiplied, reads_images_of, sample_body_wgsl};
pub use hir_value_function::*;
pub use rows::RowLayout;
pub(crate) use unit_boundary::verify_value_functions_stay_in_their_unit;
