//! Writing a preview out - a `.png` for one image, a `.gif` for an animation.

use crate::render::Preview;
use image::codecs::gif::{GifEncoder, Repeat};
use image::{Delay, Frame};
use std::fs::File;
use std::io::BufWriter;
use std::path::Path;
use std::time::Duration;
use utils::Result;

/// Writes `preview` to `path`, whose extension has to match what it holds: a
/// still is a `.png`, an animation a `.gif`, or - given a path with no extension
/// at all - a directory of numbered frames, for handing to a video encoder.
/// Rejecting a mismatch rather than silently picking is what stops a caller from
/// ending up with a `.gif` holding one frame.
pub fn save(preview: &Preview, path: &Path, fps: u32) -> Result<()> {
    let extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();

    if let Some(folder) = path
        .parent()
        .filter(|folder| !folder.as_os_str().is_empty())
    {
        std::fs::create_dir_all(folder)
            .map_err(|e| format!("Failed to create '{}': {e}", folder.display()))?;
    }

    match preview {
        Preview::Still(image) => {
            if extension != "png" {
                return Err(format!(
                    "this effect holds still, so its preview is one image - name the output '.png', not '.{extension}'"
                )
                .into());
            }
            image
                .save(path)
                .map_err(|e| format!("Failed to write '{}': {e}", path.display()))?;
        }
        Preview::Animation(frames) => match extension.as_str() {
            "gif" => write_gif(frames, path, fps)?,
            "" => write_frames(frames, path)?,
            _ => {
                return Err(format!(
                    "this effect moves, so its preview is an animation - name the output '.gif', or drop the extension to get a folder of frames, not '.{extension}'"
                )
                .into());
            }
        },
    }
    Ok(())
}

/// Numbered so they sort in playback order, which is what an encoder reading a
/// glob expects. Left-padded to a fixed width for the same reason.
fn write_frames(frames: &[image::RgbaImage], folder: &Path) -> Result<()> {
    std::fs::create_dir_all(folder)
        .map_err(|e| format!("Failed to create '{}': {e}", folder.display()))?;
    let digits = frames.len().saturating_sub(1).to_string().len().max(3);
    for (index, frame) in frames.iter().enumerate() {
        let path = folder.join(format!("frame{index:0digits$}.png"));
        frame
            .save(&path)
            .map_err(|e| format!("Failed to write '{}': {e}", path.display()))?;
    }
    Ok(())
}

fn write_gif(frames: &[image::RgbaImage], path: &Path, fps: u32) -> Result<()> {
    let file =
        File::create(path).map_err(|e| format!("Failed to create '{}': {e}", path.display()))?;
    let mut encoder = GifEncoder::new(BufWriter::new(file));
    encoder
        .set_repeat(Repeat::Infinite)
        .map_err(|e| format!("Failed to set the gif to loop: {e}"))?;

    let delay = Delay::from_saturating_duration(Duration::from_secs_f64(1.0 / fps.max(1) as f64));
    for frame in frames {
        encoder
            .encode_frame(Frame::from_parts(frame.clone(), 0, 0, delay))
            .map_err(|e| format!("Failed to write a frame to '{}': {e}", path.display()))?;
    }
    Ok(())
}
