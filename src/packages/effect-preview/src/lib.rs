//! Renders an effect to something you can look at: one picture if it holds
//! still, an animation if it moves. Ask [`animates`] which it is, then
//! [`render_preview`] and [`save`]. The only thing that makes a preview move is
//! the clock, advanced by a fixed timestep so previews are reproducible.
//! See `169-Effect Previews.md`.

mod detect;
mod render;
mod save;

pub use detect::animates;
pub use render::{Preview, PreviewKind, render_preview};
pub use save::save;

/// The default frame rate, used for both the clock and playback - see
/// [`render_preview`], which takes the rate rather than assuming one. 24 reads as
/// motion without spending frames on a preview nobody studies closely.
pub const DEFAULT_FPS: u32 = 24;
