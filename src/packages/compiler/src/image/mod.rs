//! Composite DataNodes standing for an image-domain operation - loading an image
//! from disk, deriving a square render size, the Table of its pixels, two images' light
//! added - so a caller wires one DataNode instead of the several `ir_nodes` it expands into. None of
//! them survives expansion: they have no `IrNode` variant, which is what separates
//! this folder from `ir/ir_nodes/image/`. `flat_color` sits alongside them as free
//! functions rather than a DataNode, because most of what wants it is a gated
//! container's fallback body, which has to be a `DataGraph`; so does `placement`,
//! the WGSL of where an image sits in the 2D space, which shaders compose.

mod dtn_added_images;
mod dtn_image_pixels;
mod dtn_load_image;
mod dtn_square_render_size;
mod flat_color;
mod placement;
mod rendered_image;

pub use dtn_added_images::*;
pub use dtn_image_pixels::*;
pub use dtn_load_image::*;
pub use dtn_square_render_size::*;
pub use flat_color::*;
pub use placement::*;
pub use rendered_image::*;
