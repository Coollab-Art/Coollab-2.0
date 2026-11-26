//! Generates the test pattern images used by the `tests` crate, written into
//! `tests/test-images/test_pattern_{horizontal,vertical,small}.png`, and the
//! few pixels of `test_pixels.png`.
//!
//! See `80-Runtime Graph Snapshot Tests.md` for why the patterns are committed
//! PNGs rather than generated at test time.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "a dev-only tool: failing loudly and printing to the terminal is what it is for"
)]

use ab_glyph::{Font, FontRef, PxScale, ScaleFont, point};
use image::{Rgba, RgbaImage};
use std::path::Path;
use std::sync::LazyLock;
use utils::Clamped;

const WHITE: Rgba<u8> = Rgba([255, 255, 255, 255]);
const BLACK: Rgba<u8> = Rgba([0, 0, 0, 255]);
const DARK_GREY: Rgba<u8> = Rgba([26, 26, 26, 255]);
const GRID_GREY: Rgba<u8> = Rgba([60, 60, 60, 255]);
const RED: Rgba<u8> = Rgba([255, 0, 0, 255]);
const GREEN: Rgba<u8> = Rgba([0, 255, 0, 255]);
const BLUE: Rgba<u8> = Rgba([0, 0, 255, 255]);
const YELLOW: Rgba<u8> = Rgba([255, 255, 0, 255]);

/// Number of discrete blocks in the stepped gradient strips.
const GRADIENT_STEPS: u32 = 16;

/// The embedded font, parsed once on first use, kept in a static so the text
/// helpers don't have to thread it through every call.
static FONT: LazyLock<FontRef<'static>> = LazyLock::new(|| {
    FontRef::try_from_slice(include_bytes!("../res/fonts/RobotoMono-Regular.ttf"))
        .unwrap_or_else(|e| panic!("Embedded RobotoMono font failed to parse: {e}"))
});

fn main() {
    let crate_root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let test_images = crate_root.join("../test-images"); // The patterns are inputs for the `tests` crate, so they live in its `test-images/`.

    generate_and_save(&test_images, "test_pattern_horizontal.png", 1280, 720);
    generate_and_save(&test_images, "test_pattern_vertical.png", 720, 1280);
    generate_and_save(&test_images, "test_pattern_small.png", 64, 36);
    save(&test_images, "test_pixels.png", &pixels());
}

fn generate_and_save(dir: &Path, file_name: &str, width: u32, height: u32) {
    save(dir, file_name, &generate_pattern(width, height));
}

fn save(dir: &Path, file_name: &str, image: &RgbaImage) {
    let path = dir.join(file_name);
    image
        .save(&path)
        .unwrap_or_else(|e| panic!("Failed to save '{}': {e}", path.display()));
    println!("Wrote {}", path.display());
}

/// Eight pixels told apart by which of them each way of keeping pixels keeps
/// (`DtnImagePixels`): opaque white, red, yellow, green, blue and black, and
/// two transparent ones, black and white. Every channel 0 or 255, which every
/// GPU converts to exactly 0 or 1, so the CSVs a test writes of them compare
/// exactly.
fn pixels() -> RgbaImage {
    let mut image = RgbaImage::new(4, 2);
    for (x, y, color) in [
        (0, 0, WHITE),
        (1, 0, RED),
        (2, 0, YELLOW),
        (3, 0, Rgba([0, 0, 0, 0])),
        (0, 1, GREEN),
        (1, 1, BLUE),
        (2, 1, BLACK),
        (3, 1, Rgba([255, 255, 255, 0])),
    ] {
        image.put_pixel(x, y, color);
    }
    image
}

fn generate_pattern(width: u32, height: u32) -> RgbaImage {
    let mut img = RgbaImage::from_pixel(width, height, DARK_GREY);

    // Square grid: the cell size divides both dimensions exactly (a divisor of
    // their gcd) so cells stay square AND none gets cropped at the right/bottom
    // edge. A non-uniform resize is then immediately visible as rectangular
    // cells. Target ~width.min(height)/16 to keep the look across aspect ratios.
    {
        let cell = square_grid_cell(width, height, width.min(height) / 16);
        let mut grid_x = cell;
        while grid_x < width - 1 {
            draw_vline(&mut img, grid_x, 0, height, GRID_GREY);
            grid_x += cell;
        }
        let mut grid_y = cell;
        while grid_y < height - 1 {
            draw_hline(&mut img, 0, grid_y, width, GRID_GREY);
            grid_y += cell;
        }
    }

    // 1px white border, drawn after the grid so it stays a clean unbroken frame:
    // a pristine edge fiducial reads edge cropping / bleed better than one
    // notched by the grid lines crossing it.
    draw_hollow_rect(&mut img, 0, 0, width, height, WHITE);

    // Color blocks in the four corners
    let inset = 8;
    let block = width.min(height) / 8;
    fill_rect(&mut img, inset, inset, block, block, RED);
    fill_rect(&mut img, width - inset - block, inset, block, block, GREEN);
    fill_rect(&mut img, inset, height - inset - block, block, block, BLUE);
    fill_rect(&mut img, width - inset - block, height - inset - block, block, block, YELLOW);

    // Shared horizontal extent for every strip: between the left and right
    // column of corner blocks, so strips never cover them.
    let strip_x = inset + block + 12;
    let strip_w = width - 2 * (inset + block + 12);
    let strip_height = (block as f32 * 0.32).round() as u32;
    let gap = 4;
    let label_px = (width.min(height) as f32 / 26.0).round();

    // Top stack: colour gradient, continuous then stepped (banding shows up
    // against the smooth version directly above it).
    let mut y = inset + label_px as u32 + gap;
    draw_gradient_strip(&mut img, strip_x, y, strip_w, strip_height, None, hue_gradient);
    y += strip_height + gap;
    draw_gradient_strip(&mut img, strip_x, y, strip_w, strip_height, Some(GRADIENT_STEPS), hue_gradient);

    // Bottom stack, built upward from just above the BOTTOM label: greyscale
    // continuous, greyscale stepped, then the frequency burst at the bottom.
    let mut y = height - inset - label_px as u32 - gap;
    y -= strip_height;
    draw_frequency_burst(&mut img, strip_x, y, strip_w, strip_height);
    y -= gap + strip_height;
    draw_gradient_strip(&mut img, strip_x, y, strip_w, strip_height, Some(GRADIENT_STEPS), grey_gradient);
    y -= gap + strip_height;
    draw_gradient_strip(&mut img, strip_x, y, strip_w, strip_height, None, grey_gradient);

    // Central antialiased circle + crosshair: scaling distortion (non-uniform
    // aspect) turns the circle into an ellipse, easy to spot.
    let cx = width as f32 / 2.0;
    let cy = height as f32 / 2.0;
    let radius = (width.min(height) / 4) as f32;
    draw_aa_ring(&mut img, cx, cy, radius, 1.5, WHITE);

    let crosshair = (block / 3) as i32;
    let cx_i = cx as i32;
    let cy_i = cy as i32;
    draw_hline(&mut img, (cx_i - crosshair) as u32, cy_i as u32, crosshair as u32 * 2, WHITE);
    draw_vline(&mut img, cx_i as u32, (cy_i - crosshair) as u32, crosshair as u32 * 2, WHITE);

    // Asymmetric up-marker (filled triangle pointing up) - lets a reviewer
    // immediately tell if the pattern was flipped or rotated. Deliberately left
    // aliased (hard edges) as a counterpart to the antialiased circle, so the
    // pattern exercises both edge styles. Equilateral: height = width * sqrt(3)/2.
    let triangle_width = 34;
    let triangle_height = (triangle_width as f32 * 3.0_f32.sqrt() / 2.0).round() as i32;
    let triangle_y = cy_i - radius as i32 - 12 - triangle_height;
    draw_filled_triangle_up(&mut img, cx_i, triangle_y, triangle_width, triangle_height, WHITE);

    // Anchor text labels at the four edges so the orientation reads at a
    // glance even without the up-marker. White text against the dark grey
    // background.
    let label_center_y = cy - label_px / 2.0;
    draw_text_centered(&mut img, cx, inset as f32, "TOP", label_px, WHITE);
    draw_text_centered(&mut img, cx, height as f32 - inset as f32 - label_px, "BOTTOM", label_px, WHITE);
    draw_text(&mut img, inset as f32, label_center_y, "LEFT", label_px, WHITE);
    let right_text = "RIGHT";
    let right_x = width as f32 - inset as f32 - text_width(right_text, label_px);
    draw_text(&mut img, right_x, label_center_y, right_text, label_px, WHITE);

    // Resolution label, just below the circle.
    let resolution = format!("{width}x{height}");
    draw_text_centered(&mut img, cx, cy + radius + 12.0, &resolution, label_px, WHITE);

    img
}

/// Largest square cell that tiles both `width` and `height` exactly (a divisor
/// of their gcd), chosen as close as possible to `target_size`. Guarantees the
/// grid never ends on a cropped partial cell at the right/bottom edge.
fn square_grid_cell(width: u32, height: u32, target_size: u32) -> u32 {
    let gcd = greatest_common_divisor(width, height);
    (1..=gcd)
        .filter(|candidate| gcd.is_multiple_of(*candidate))
        .min_by_key(|candidate| candidate.abs_diff(target_size))
        .unwrap_or(target_size) // never taken: 1 always divides the gcd
}

fn greatest_common_divisor(a: u32, b: u32) -> u32 {
    if b == 0 {
        a
    } else {
        greatest_common_divisor(b, a % b)
    }
}

/// HSV-ish hue sweep at full saturation and value. Just enough for a smooth
/// color gradient strip; not a calibrated colorspace.
fn hue_gradient(t: f32) -> Rgba<u8> {
    let h = (t * 6.0).rem_euclid(6.0);
    let x = 1.0 - (h.rem_euclid(2.0) - 1.0).abs();
    let (r, g, b) = match h as u32 {
        0 => (1.0, x, 0.0),
        1 => (x, 1.0, 0.0),
        2 => (0.0, 1.0, x),
        3 => (0.0, x, 1.0),
        4 => (x, 0.0, 1.0),
        _ => (1.0, 0.0, x),
    };
    Rgba([(r * 255.0) as u8, (g * 255.0) as u8, (b * 255.0) as u8, 255])
}

fn grey_gradient(t: f32) -> Rgba<u8> {
    let v = (t * 255.0).round() as u8;
    Rgba([v, v, v, 255])
}

/// Draw a horizontal gradient strip. `steps` is `None` for a per-pixel
/// continuous ramp, or `Some(n)` to quantize into `n` constant-colour blocks
/// (so banding / posterization is easy to spot against the continuous one).
fn draw_gradient_strip(
    img: &mut RgbaImage,
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    steps: Option<u32>,
    color_at: impl Fn(f32) -> Rgba<u8>,
) {
    for column in 0..w {
        let t = match steps {
            None => column as f32 / (w.max(2) - 1) as f32,
            Some(n) => {
                let block = (column * n) / w;
                block as f32 / (n.max(2) - 1) as f32
            }
        };
        fill_rect(img, x + column, y, 1, h, color_at(t.clamped(0.0, 1.0)));
    }
}

/// Strip of vertical bars whose width shrinks left-to-right in discrete
/// groups. Bars alternate pure white and pure black.
fn draw_frequency_burst(img: &mut RgbaImage, x: u32, y: u32, w: u32, h: u32) {
    // Geometric (octave) progression: each group halves the bar width, i.e.
    // doubles the spatial frequency. Frequency ratios are what matter for
    // sampling / aliasing, so octaves probe the strip more usefully than a
    // linear width decrease, all the way down to the 1px Nyquist bars.
    let bar_widths = [16u32, 8, 4, 2, 1];
    let group_count = bar_widths.len() as u32;
    // Colours alternate *continuously* across the whole strip - the toggle is
    // never reset at a group boundary. If it were, the previous group's last
    // (clipped) bright bar would butt against the next group's opening bright
    // bar and the two would fuse into a rogue wider bar. The bar width for each
    // bar is picked from whichever group its left edge falls into.
    let mut bar_x = x;
    let mut draw_bright = true;
    while bar_x < x + w {
        let group = ((bar_x - x) * group_count / w).min(group_count - 1);
        let bar_width = bar_widths[group as usize];
        let color = if draw_bright { WHITE } else { BLACK };
        fill_rect(img, bar_x, y, bar_width.min(x + w - bar_x), h, color);
        bar_x += bar_width;
        draw_bright = !draw_bright;
    }
}

/// Antialiased circle outline. Coverage falls off over ~1px on each side of
/// the ring centerline (radius), blended onto whatever is already there.
fn draw_aa_ring(img: &mut RgbaImage, cx: f32, cy: f32, radius: f32, half_thickness: f32, color: Rgba<u8>) {
    let reach = (radius + half_thickness + 2.0).ceil() as i32;
    for y in (cy as i32 - reach)..=(cy as i32 + reach) {
        for x in (cx as i32 - reach)..=(cx as i32 + reach) {
            let dx = x as f32 + 0.5 - cx;
            let dy = y as f32 + 0.5 - cy;
            let distance = (dx * dx + dy * dy).sqrt();
            let coverage = (half_thickness + 0.5 - (distance - radius).abs()).clamped(0.0, 1.0);
            blend_pixel(img, x, y, color, coverage);
        }
    }
}

fn fill_rect(img: &mut RgbaImage, x: u32, y: u32, w: u32, h: u32, color: Rgba<u8>) {
    for dy in 0..h {
        for dx in 0..w {
            put_pixel_safe(img, (x + dx) as i32, (y + dy) as i32, color);
        }
    }
}

fn draw_hollow_rect(img: &mut RgbaImage, x: u32, y: u32, w: u32, h: u32, color: Rgba<u8>) {
    draw_hline(img, x, y, w, color);
    draw_hline(img, x, y + h - 1, w, color);
    draw_vline(img, x, y, h, color);
    draw_vline(img, x + w - 1, y, h, color);
}

fn draw_hline(img: &mut RgbaImage, x: u32, y: u32, w: u32, color: Rgba<u8>) {
    for dx in 0..w {
        put_pixel_safe(img, (x + dx) as i32, y as i32, color);
    }
}

fn draw_vline(img: &mut RgbaImage, x: u32, y: u32, h: u32, color: Rgba<u8>) {
    for dy in 0..h {
        put_pixel_safe(img, x as i32, (y + dy) as i32, color);
    }
}

fn draw_filled_triangle_up(img: &mut RgbaImage, cx: i32, top_y: i32, w: i32, h: i32, color: Rgba<u8>) {
    for row in 0..h {
        let half_width = (w * row) / (2 * h);
        let y = top_y + row;
        for x in (cx - half_width)..=(cx + half_width) {
            put_pixel_safe(img, x, y, color);
        }
    }
}

/// Alpha-blend `color` over the existing pixel by `coverage` (0..1); for
/// fully-opaque draws use `put_pixel_safe` directly.
fn blend_pixel(img: &mut RgbaImage, x: i32, y: i32, color: Rgba<u8>, coverage: f32) {
    if coverage <= 0.0 || x < 0 || y < 0 || x as u32 >= img.width() || y as u32 >= img.height() {
        return;
    }
    let coverage = coverage.clamped(0.0, 1.0);
    let background = img.get_pixel(x as u32, y as u32).0;
    let foreground = color.0;
    let mut out = [255u8; 4];
    for channel in 0..3 {
        out[channel] = (foreground[channel] as f32 * coverage + background[channel] as f32 * (1.0 - coverage))
            .round() as u8;
    }
    img.put_pixel(x as u32, y as u32, Rgba(out));
}

fn put_pixel_safe(img: &mut RgbaImage, x: i32, y: i32, color: Rgba<u8>) {
    if x >= 0 && y >= 0 && (x as u32) < img.width() && (y as u32) < img.height() {
        img.put_pixel(x as u32, y as u32, color);
    }
}

/// Advance width of `text` in pixels at the given font size, including kerning.
fn text_width(text: &str, scale_px: f32) -> f32 {
    let scaled = FONT.as_scaled(PxScale::from(scale_px));
    let mut width = 0.0;
    let mut previous = None;
    for c in text.chars() {
        let glyph_id = FONT.glyph_id(c);
        if let Some(previous) = previous {
            width += scaled.kern(previous, glyph_id);
        }
        width += scaled.h_advance(glyph_id);
        previous = Some(glyph_id);
    }
    width
}

/// Draw `text` horizontally centered on `center_x`, with its top at `top_y`.
fn draw_text_centered(
    img: &mut RgbaImage,
    center_x: f32,
    top_y: f32,
    text: &str,
    scale_px: f32,
    color: Rgba<u8>,
) {
    draw_text(img, center_x - text_width(text, scale_px) / 2.0, top_y, text, scale_px, color);
}

/// Render `text` with the embedded font, antialiased, top-left anchored at
/// (`left_x`, `top_y`). Each glyph's coverage is alpha-blended onto the image.
fn draw_text(img: &mut RgbaImage, left_x: f32, top_y: f32, text: &str, scale_px: f32, color: Rgba<u8>) {
    let scaled = FONT.as_scaled(PxScale::from(scale_px));
    let baseline_y = top_y + scaled.ascent();
    let mut caret = left_x;
    let mut previous = None;
    for c in text.chars() {
        let glyph_id = FONT.glyph_id(c);
        if let Some(previous) = previous {
            caret += scaled.kern(previous, glyph_id);
        }
        let glyph = glyph_id.with_scale_and_position(PxScale::from(scale_px), point(caret, baseline_y));
        if let Some(outlined) = FONT.outline_glyph(glyph) {
            let bounds = outlined.px_bounds();
            outlined.draw(|gx, gy, coverage| {
                blend_pixel(
                    img,
                    bounds.min.x as i32 + gx as i32,
                    bounds.min.y as i32 + gy as i32,
                    color,
                    coverage,
                );
            });
        }
        caret += scaled.h_advance(glyph_id);
        previous = Some(glyph_id);
    }
}
