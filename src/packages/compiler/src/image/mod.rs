//! Composite HirNodes standing for an image-domain operation - loading an image
//! from disk, deriving a square render size, the Table of its pixels, two images' light
//! added - so a caller wires one HirNode instead of the several `ir_nodes` it expands into. None of
//! them survives expansion: they have no `IrNode` variant, which is what separates
//! this folder from `ir/ir_nodes/image/`. `flat_color` sits alongside them as free
//! functions rather than a HirNode, because most of what wants it is a gated
//! container's fallback body, which has to be a `HirGraph`; so does `placement`,
//! the WGSL of where an image sits in the 2D space, which shaders compose.

mod flat_color;
mod hir_added_images;
mod hir_image_pixels;
mod hir_load_image;
mod hir_reference_frame_size;
mod hir_square_render_size;
mod placement;
mod rendered_image;

pub use flat_color::*;
pub use hir_added_images::*;
pub use hir_image_pixels::*;
pub use hir_load_image::*;
pub use hir_reference_frame_size::*;
pub use hir_square_render_size::*;
pub use placement::*;
pub use rendered_image::*;
