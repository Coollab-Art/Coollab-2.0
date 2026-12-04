use super::*;
use crate::Runtime;
use crate::gpu::cache_store::texture_bytes;
use crate::graph::in_frame;
use slots::DirectionStorage;
use std::future::Future;
use std::pin::Pin;
use std::task::Context;

fn red(key: u8) -> ImageData {
    ImageData::flat_color(
        Key::of(&key),
        ColorValue::new(1., 0., 0., 1.),
        ImageSize::new(4, 4).unwrap(),
    )
}

/// The upload is the key's, not the image's: within a frame, and once
/// its key is asked for in a second step, in later ones from the store.
#[test]
fn two_images_of_one_key_upload_once() {
    let runtime = Runtime::new_headless().unwrap();
    let store = CacheStore::default();
    let first_pull = uploads_in_pull(&runtime, &store, 1, &[red(1), red(1), red(2)]);
    assert_eq!(first_pull[0], first_pull[1]);
    assert_ne!(first_pull[0], first_pull[2]);
    let upload_key = red(1).upload_key().unwrap();
    assert!(store.get(upload_key).is_none());
    uploads_in_pull(&runtime, &store, 2, &[red(1)]);
    let published = store.get(upload_key).unwrap();
    let third_pull = uploads_in_pull(&runtime, &store, 3, &[red(1)]);
    let Some(Some(Data::Image(ImageData {
        content: ImageContent::Gpu(published),
        ..
    }))) = published.outputs.first()
    else {
        panic!("an upload is published as a texture");
    };
    assert_eq!(**published, third_pull[0]);
}

/// A readback dropped before it is read leaves its buffer unmapped: the
/// next readback, lent the same buffer, maps it again.
#[test]
fn a_readback_dropped_unread_leaves_its_buffer_reusable() {
    let runtime = Runtime::new_headless().unwrap();
    let store = CacheStore::default();
    in_frame(&runtime, &store, 1, |ctx| {
        let image = storage_image(ctx);
        let mut abandoned = image.submit_readback(ctx).unwrap();
        let waker = std::task::Waker::noop();
        let _ = Pin::new(&mut abandoned).poll(&mut Context::from_waker(waker));
        let gpu = ctx.gpu.clone();
        let pixels = gpu
            .catch_errors("read back again", || {
                drop(abandoned);
                image.to_cpu_image_rgba8(ctx)
            })
            .unwrap()
            .unwrap();
        assert_eq!(pixels.get_pixel(0, 0).0, [255, 0, 0, 255]);
    });
}

/// A readback is kept as an upload is: a key read back in one step alone
/// is not kept; asked for again in a later step, it is read back once
/// more and kept, and every later readback of its key is the store's.
#[test]
fn an_image_read_back_in_a_second_step_is_kept() {
    let runtime = Runtime::new_headless().unwrap();
    let store = CacheStore::default();
    let image = in_frame(&runtime, &store, 1, storage_image);
    let readbacks = || store.counters().snapshot().get(Counter::Readbacks);
    let read_back = |pull| {
        let pixels = in_frame(&runtime, &store, pull, |ctx| {
            image.to_cpu_image_rgba8(ctx).unwrap()
        });
        assert_eq!(pixels.get_pixel(0, 0).0, [255, 0, 0, 255]);
    };
    read_back(2);
    assert!(!store.holds(image.readback_key()));
    read_back(3);
    assert_eq!(readbacks(), 2);
    assert!(store.holds(image.readback_key()));
    read_back(4);
    read_back(5);
    assert_eq!(readbacks(), 2);
}

/// A CPU image made writable while its upload exists is copied from that
/// upload, not uploaded again, and never written in the upload itself:
/// the upload is painted green, so the written image shows which one it
/// came from.
#[test]
fn a_cpu_image_made_writable_is_copied_from_its_existing_upload() {
    let runtime = Runtime::new_headless().unwrap();
    let store = CacheStore::default();
    in_frame(&runtime, &store, 1, |ctx| {
        let image = red(1);
        let size = image.size().unwrap();
        let upload = image.to_gpu_texture(ctx).unwrap();
        let green = [0, 255, 0, 255].repeat(size.pixels_count() as usize);
        ctx.frame
            .write_texture(&upload, &green, 4 * size.width(), size)
            .unwrap();
        let written = image
            .into_writable(Key::of(&2u8), WriteMode::Update, render_target(), ctx)
            .unwrap();
        assert_ne!(*written.to_gpu_texture(ctx).unwrap(), *upload);
        let pixels = written.to_cpu_image_rgba8(ctx).unwrap();
        assert_eq!(pixels.get_pixel(0, 0).0, [0, 255, 0, 255]);
    });
}

/// A CPU image a later op also reads is converted and uploaded once: its
/// write copies from the shared upload, which the later reader finds, so
/// the frame makes that upload and the target and nothing else.
#[test]
fn a_cpu_image_also_read_later_is_uploaded_once() {
    let runtime = Runtime::new_headless().unwrap();
    let store = CacheStore::default();
    let image = red(1);
    let later_reader = image.clone();
    let spec = upload_spec(image.size().unwrap(), wgpu::TextureFormat::Rgba8Unorm);
    in_frame(&runtime, &store, 1, |ctx| {
        let written = image
            .into_writable(Key::of(&2u8), WriteMode::Update, render_target(), ctx)
            .unwrap();
        let upload = later_reader.existing_upload(ctx).unwrap();
        assert_ne!(*written.to_gpu_texture(ctx).unwrap(), *upload);
    });
    assert_eq!(store.bytes_in_use().vram, 2 * texture_bytes(&spec));
}

/// An image already in the encoding asked for is itself; another is
/// converted, here premultiplied: half-transparent red keeps half its red.
#[test]
fn an_image_is_converted_only_to_an_encoding_it_is_not_in() {
    let runtime = Runtime::new_headless().unwrap();
    let store = CacheStore::default();
    let premultiplied = Encoding::SRGB_U8_PREMULTIPLIED;
    in_frame(&runtime, &store, 1, |ctx| {
        let image = ImageData::flat_color(
            Key::of(&1u8),
            ColorValue::new(1., 0., 0., 0.5),
            ImageSize::new(4, 4).unwrap(),
        );
        let same = image
            .converted_to(
                &Encoding::SRGB_U8_STRAIGHT,
                ColorLosses::default(),
                Key::of(&2u8),
                ctx,
            )
            .unwrap()
            .image;
        assert_eq!(same.key(), image.key());
        let converted = image
            .converted_to(&premultiplied, ColorLosses::default(), Key::of(&3u8), ctx)
            .unwrap()
            .image;
        assert_eq!(converted.encoding(), &premultiplied);
        let [red, _, _, alpha] = converted.to_cpu_image_rgba8(ctx).unwrap().get_pixel(0, 0).0;
        assert_eq!(alpha, 128);
        assert!(red.abs_diff(alpha) <= 1);
    });
}

/// Shrunk, a black and white sRGB image averages the light its pixels
/// emit (linear 0.5, sRGB 188), not their sRGB values (128), through its
/// mip chain and the blit alike; at its own size, it is only converted.
#[test]
fn an_image_is_resampled_in_linear_light() {
    let runtime = Runtime::new_headless().unwrap();
    let store = CacheStore::default();
    let pixels = image::RgbaImage::from_fn(4, 2, |x, _| {
        let value = if x % 2 == 0 { 0 } else { 255 };
        image::Rgba([value, value, value, 255])
    });
    let image = ImageData::from_cpu(
        Key::of(&1u8),
        CpuImage(Arc::new(image::DynamicImage::ImageRgba8(pixels))),
        Encoding::SRGB_U8_STRAIGHT,
    );
    let stretched = ResizeBehaviour {
        placement: ResizePlacement::Stretch,
        filter: InterpolationFilter::Linear,
    };
    in_frame(&runtime, &store, 1, |ctx| {
        let shrunk = image
            .resampled(
                ImageSize::new(1, 1).unwrap(),
                stretched,
                &Encoding::SRGB_U8_PREMULTIPLIED,
                ColorLosses::default(),
                Key::of(&2u8),
                ctx,
            )
            .unwrap()
            .image;
        let [red, _, _, _] = shrunk.to_cpu_image_rgba8(ctx).unwrap().get_pixel(0, 0).0;
        assert!(red.abs_diff(188) <= 2, "{red}");

        let before = ctx.store.counters().snapshot();
        let same_size = image
            .resampled(
                ImageSize::new(4, 2).unwrap(),
                stretched,
                &Encoding::SRGB_U8_PREMULTIPLIED,
                ColorLosses::default(),
                Key::of(&3u8),
                ctx,
            )
            .unwrap()
            .image;
        assert_eq!(same_size.encoding(), &Encoding::SRGB_U8_PREMULTIPLIED);
        let since = ctx.store.counters().snapshot().since(&before);
        assert_eq!(since.get(Counter::Resizes), 0);
    });
}

/// A 16-bit image is uploaded in halves, and reads back as its values.
#[test]
fn a_16_bit_image_is_uploaded_in_halves() {
    let runtime = Runtime::new_headless().unwrap();
    let store = CacheStore::default();
    let halves = Encoding::Color {
        storage: ColorStorage::float(FloatWidth::F16, ColorRange::InRange),
        space: ColorSpace::Srgb,
        alpha: AlphaEncoding::Straight,
    };
    let pixels = image::ImageBuffer::from_pixel(2, 2, image::Rgba([65535u16, 32896, 0, 65535]));
    let image = ImageData::from_cpu(
        Key::of(&1u8),
        CpuImage(Arc::new(image::DynamicImage::ImageRgba16(pixels))),
        halves,
    );
    in_frame(&runtime, &store, 1, |ctx| {
        assert_eq!(
            image.to_gpu_texture(ctx).unwrap().format(),
            wgpu::TextureFormat::Rgba16Float
        );
        let bytes = image
            .converted_to(
                &Encoding::SRGB_U8_STRAIGHT,
                ColorLosses::default(),
                Key::of(&2u8),
                ctx,
            )
            .unwrap()
            .image
            .to_cpu_image_rgba8(ctx)
            .unwrap();
        assert_eq!(bytes.get_pixel(0, 0).0, [255, 128, 0, 255]);
    });
}

/// Mipmapping gives the same pixels with the whole chain below them, and
/// an image that has its chain is its own mipmapped image.
#[test]
fn a_mipmapped_image_has_every_level_and_the_same_pixels() {
    let runtime = Runtime::new_headless().unwrap();
    let store = CacheStore::default();
    in_frame(&runtime, &store, 1, |ctx| {
        let image = red(1);
        let mipmapped = image
            .mipmapped(
                Key::of(&2u8),
                &Encoding::SRGB_U8_STRAIGHT,
                ColorLosses::default(),
                ctx,
            )
            .unwrap()
            .image;
        let texture = mipmapped.to_gpu_texture(ctx).unwrap();
        assert_eq!(
            texture.mip_level_count(),
            max_mip_levels(image.size().unwrap())
        );
        let pixels = mipmapped.to_cpu_image_rgba8(ctx).unwrap();
        assert_eq!(pixels.get_pixel(0, 0).0, [255, 0, 0, 255]);
        let again = mipmapped
            .mipmapped(
                Key::of(&3u8),
                &Encoding::SRGB_U8_STRAIGHT,
                ColorLosses::default(),
                ctx,
            )
            .unwrap()
            .image;
        assert_eq!(*again.to_gpu_texture(ctx).unwrap(), *texture);

        // Already on the GPU, its pixels are copied into the chain.
        let on_the_gpu = storage_image(ctx);
        let mipmapped = on_the_gpu
            .mipmapped(
                Key::of(&4u8),
                &Encoding::SRGB_U8_STRAIGHT,
                ColorLosses::default(),
                ctx,
            )
            .unwrap()
            .image;
        let texture = mipmapped.to_gpu_texture(ctx).unwrap();
        assert_eq!(
            texture.mip_level_count(),
            max_mip_levels(on_the_gpu.size().unwrap())
        );
        let pixels = mipmapped.to_cpu_image_rgba8(ctx).unwrap();
        assert_eq!(pixels.get_pixel(0, 0).0, [255, 0, 0, 255]);
    });
}

/// A normal map stored mapped into 8 bits is unmapped and renormalised
/// into floats: +x stays +x, and (1, 1, 0) comes out of unit length
/// (0.707 each, read back as 180) rather than as it is stored (255).
#[test]
fn a_normal_map_is_converted_from_its_mapped_storage() {
    let runtime = Runtime::new_headless().unwrap();
    let store = CacheStore::default();
    let pixels =
        image::RgbaImage::from_vec(2, 1, vec![255, 128, 128, 255, 255, 255, 128, 255]).unwrap();
    let image = ImageData::from_cpu(
        Key::of(&1u8),
        CpuImage(Arc::new(image::DynamicImage::ImageRgba8(pixels))),
        tangent_directions(DirectionStorage::Mapped(PercentageWidth::U8)),
    );
    in_frame(&runtime, &store, 1, |ctx| {
        let converted = image
            .converted_to(
                &tangent_directions(DirectionStorage::Float(FloatWidth::F16)),
                ColorLosses::default(),
                Key::of(&2u8),
                ctx,
            )
            .unwrap()
            .image;
        let bytes = converted.to_cpu_image_rgba8(ctx).unwrap();
        let [x, y, z, _] = bytes.get_pixel(0, 0).0;
        assert_eq!(x, 255);
        assert!(y <= 2 && z <= 2, "{y} {z}");
        let [x, y, _, _] = bytes.get_pixel(1, 0).0;
        assert!(x.abs_diff(180) <= 2 && y.abs_diff(180) <= 2, "{x} {y}");
    });
}

/// A level of directions averages them, then renormalises: +x and +y
/// give (0.707, 0.707, 0), stored mapped as 218, not their plain mean
/// (191).
#[test]
fn a_mip_level_of_directions_is_renormalised() {
    let runtime = Runtime::new_headless().unwrap();
    let store = CacheStore::default();
    let mapped = tangent_directions(DirectionStorage::Mapped(PercentageWidth::U8));
    let pixels =
        image::RgbaImage::from_vec(2, 1, vec![255, 128, 128, 255, 128, 255, 128, 255]).unwrap();
    let image = ImageData::from_cpu(
        Key::of(&1u8),
        CpuImage(Arc::new(image::DynamicImage::ImageRgba8(pixels))),
        mapped,
    );
    in_frame(&runtime, &store, 1, |ctx| {
        let mipmapped = image
            .mipmapped(Key::of(&2u8), &mapped, ColorLosses::default(), ctx)
            .unwrap()
            .image;
        let [x, y, z, _] = level_one_pixel(&mipmapped, ctx);
        assert!(x.abs_diff(218) <= 2 && y.abs_diff(218) <= 2, "{x} {y}");
        assert!(z.abs_diff(128) <= 1, "{z}");
    });
}

/// A level of colours averages the light its pixels emit: black and
/// white give linear 0.5, sRGB 188, not their sRGB mean (128).
#[test]
fn a_mip_level_of_colours_is_filtered_in_linear_light() {
    let runtime = Runtime::new_headless().unwrap();
    let store = CacheStore::default();
    let pixels = image::RgbaImage::from_vec(2, 1, vec![0, 0, 0, 255, 255, 255, 255, 255]).unwrap();
    let image = ImageData::from_cpu(
        Key::of(&1u8),
        CpuImage(Arc::new(image::DynamicImage::ImageRgba8(pixels))),
        Encoding::SRGB_U8_STRAIGHT,
    );
    in_frame(&runtime, &store, 1, |ctx| {
        let mipmapped = image
            .mipmapped(
                Key::of(&2u8),
                &Encoding::SRGB_U8_STRAIGHT,
                ColorLosses::default(),
                ctx,
            )
            .unwrap()
            .image;
        let [red, _, _, alpha] = level_one_pixel(&mipmapped, ctx);
        assert!(red.abs_diff(188) <= 2, "{red}");
        assert_eq!(alpha, 255);
    });
}

/// Red where alpha is 0 beside opaque black, as an opaque material's
/// base colour holds it.
fn red_hidden_beside_black() -> ImageData {
    rgba8_image(vec![255, 0, 0, 0, 0, 0, 0, 255], Encoding::SRGB_U8_STRAIGHT)
}

fn rgba8_image(pixels: Vec<u8>, encoding: Encoding) -> ImageData {
    let width = u32::try_from(pixels.len() / 4).unwrap();
    let pixels = image::RgbaImage::from_vec(width, 1, pixels).unwrap();
    ImageData::from_cpu(
        Key::of(&1u8),
        CpuImage(Arc::new(image::DynamicImage::ImageRgba8(pixels))),
        encoding,
    )
}

fn srgb_u8_opaque() -> Encoding {
    Encoding::Color {
        storage: ColorStorage::U8,
        space: ColorSpace::Srgb,
        alpha: AlphaEncoding::Opaque,
    }
}

/// The two pixels of `image` once its alpha is removed as `alpha_removal`
/// says.
fn without_alpha(image: ImageData, alpha_removal: AlphaRemoval) -> [[u8; 4]; 2] {
    let cpu = converted_to_rgba8(&image, &srgb_u8_opaque(), alpha_removal);
    [cpu.get_pixel(0, 0).0, cpu.get_pixel(1, 0).0]
}

/// `image` converted to `target`, its alpha removed as `alpha_removal`
/// says, its numbers as they are stored, read back in 8 bits.
fn converted_to_rgba8(
    image: &ImageData,
    target: &Encoding,
    alpha_removal: AlphaRemoval,
) -> image::RgbaImage {
    let runtime = Runtime::new_headless().unwrap();
    let store = CacheStore::default();
    in_frame(&runtime, &store, 1, |ctx| {
        let converted = image
            .converted_to(
                target,
                ColorLosses {
                    alpha: alpha_removal,
                    radiance: None,
                },
                Key::of(&2u8),
                ctx,
            )
            .unwrap()
            .image;
        converted.to_cpu_image_rgba8(ctx).unwrap()
    })
}

/// Over black, a colour loses its alpha as it shows, whether held straight
/// or premultiplied: half-transparent red emits half the light, linear 0.5,
/// sRGB 188; transparent red is black.
#[test]
fn removing_alpha_over_black_shows_its_light() {
    let over_black = AlphaRemoval::CompositeOver(slots::Backdrop::BLACK);
    let composited = [[188, 0, 0, 255], [0, 0, 0, 255]];
    let straight = rgba8_image(
        vec![255, 0, 0, 128, 255, 0, 0, 0],
        Encoding::SRGB_U8_STRAIGHT,
    );
    assert_eq!(without_alpha(straight, over_black), composited);
    let premultiplied = rgba8_image(
        vec![128, 0, 0, 128, 0, 0, 0, 0],
        Encoding::SRGB_U8_PREMULTIPLIED,
    );
    assert_eq!(without_alpha(premultiplied, over_black), composited);
}

/// Over a white backdrop, a transparent pixel shows white, whatever colour
/// its alpha hid; an opaque one shows itself.
#[test]
fn compositing_over_a_backdrop_shows_it_where_alpha_leaves_room() {
    let white = AlphaRemoval::CompositeOver(slots::Backdrop::new([1., 1., 1.]));
    let [hidden_red, black] = without_alpha(red_hidden_beside_black(), white);
    assert_eq!(hidden_red, [255, 255, 255, 255]);
    assert_eq!(black, [0, 0, 0, 255]);
}

const LIGHT_F32: Encoding = Encoding::Radiance {
    width: FloatWidth::F32,
    unit: RadianceUnit::Relative,
    alpha: AlphaEncoding::Straight,
};

/// Linear `Color`s, kept past 1: what a value conversion's result is read back
/// in, a tonemap applying only into a `Color`.
const LINEAR_COLOR_F32: Encoding = Encoding::linear_float_color(AlphaEncoding::Straight);

/// A one-pixel-high HDR image of linear `pixels`, under `key`.
fn hdr_image(key: u32, pixels: &[[f32; 3]]) -> ImageData {
    let channels: Vec<f32> = pixels
        .iter()
        .flat_map(|&[red, green, blue]| [red, green, blue, 1.])
        .collect();
    let width = u32::try_from(pixels.len()).unwrap();
    ImageData::from_cpu(
        Key::of(&key),
        CpuImage(Arc::new(image::DynamicImage::ImageRgba32F(
            image::Rgba32FImage::from_vec(width, 1, channels).unwrap(),
        ))),
        LIGHT_F32,
    )
}

/// `image`'s pixels converted into `target` as `conversion` says, as an
/// image's conversion applies it - `Radiance` shown as a `Color` its
/// losses' - as 8 bits.
fn read_as_rgba8(
    runtime: &Runtime,
    store: &CacheStore,
    pull: u64,
    image: &ImageData,
    target: &Encoding,
    conversion: &slots::ResolvedConversion,
) -> Vec<[u8; 4]> {
    let radiance = conversion.radiance_to_color();
    let value_conversion = match radiance {
        Some(_) => slots::ResolvedValueConversion::default(),
        None => conversion.value,
    };
    in_frame(runtime, store, pull, |ctx| {
        let texel_value_conversion =
            TexelValueConversion::new(&value_conversion, image.encoding()).unwrap();
        let read = image
            .read_as(
                target,
                ColorLosses {
                    radiance,
                    ..ColorLosses::default()
                },
                texel_value_conversion,
                None,
                Key::of(&(pull, "read")),
                ctx,
            )
            .unwrap()
            .image;
        let cpu = read.to_cpu_image_rgba8(ctx).unwrap();
        cpu.pixels().map(|pixel| pixel.0).collect()
    })
}

/// The two pixels of an HDR image of linear `levels`, read as `reading`
/// into 8-bit sRGB.
fn read_hdr(levels: [f32; 2], reading: slots::WireReading) -> Vec<[u8; 4]> {
    let runtime = Runtime::new_headless().unwrap();
    let store = CacheStore::default();
    let hdr = hdr_image(1, &levels.map(|level| [level; 3]));
    read_as_rgba8(
        &runtime,
        &store,
        1,
        &hdr,
        &Encoding::SRGB_U8_STRAIGHT,
        &slots::ResolvedConversion::of_reading(reading),
    )
}

/// Tonemapped, an HDR highlight of 4 keeps a little room under white (ACES
/// fitted: linear 0.909, sRGB 244) where a clamp burns it out, and a mid
/// grey darkens.
#[test]
fn an_hdr_image_is_tonemapped_per_pixel() {
    use slots::{RadianceToColor, WireReading};
    let tonemapped = read_hdr(
        [4., 0.18],
        WireReading::RadianceToColor(RadianceToColor::Tonemap),
    );
    let [highlight, grey] = [tonemapped[0], tonemapped[1]];
    assert!(highlight[0].abs_diff(244) <= 2, "{highlight:?}");
    assert!(grey[0] < 118, "darker than an untouched 0.18: {grey:?}");
    let clamped = read_hdr(
        [4., 0.18],
        WireReading::RadianceToColor(RadianceToColor::Clamp),
    );
    assert_eq!(clamped[0], [255, 255, 255, 255]);
}

/// A value conversion gives on a pixel what it gives on a value: the CPU and the GPU
/// apply the same numbers (`slots::ResolvedDomainFit`, `slots::Affine`), each read in
/// linear light.
#[test]
fn a_value_conversion_gives_on_a_pixel_what_it_gives_on_a_value() {
    use crate::operations::OpConvert;
    use crate::operations::input_pin::UntypedInputPin;
    use slots::prelude::{
        ColorValue, IntegerValue, NumberValue, PercentageValue, RadianceValue, Value,
    };
    use slots::{
        Bound, ColorToNumber, Domain, DomainFit, PercentageToNumber, RadianceToColor,
        ResolvedConversion, ResolvedDomainFit, ResolvedValueConversion, Rounding, ValueRange,
        ValueType, ValueTypeStep, WireReading,
    };
    let domain_fit = |fit, domain: Domain, value_type| {
        Some(ResolvedDomainFit::new(fit, &domain, value_type).unwrap())
    };
    let half_open = Domain::new(Bound::inclusive(0.2), Bound::exclusive(0.6)).unwrap();
    let middle = Domain::inclusive(0.25, 0.75).unwrap();
    let reading = |reading| Some(ValueTypeStep::Reading(reading));
    let srgb = |linear: [f32; 3]| {
        let [red, green, blue] =
            linear.map(|channel| ColorSpace::Srgb.channel_from_linear(channel));
        ColorValue::new(red, green, blue, 1.)
    };
    // Each pixel, the value it stands for, the value's target and the value conversion.
    let cases: Vec<([f32; 3], Value, DataType, ResolvedValueConversion)> = vec![
        (
            [0.9; 3],
            Value::Number(NumberValue(0.9)),
            DataType::NUMBER,
            ResolvedValueConversion {
                value_type_step: None,
                remap: None,
                domain_fit: domain_fit(DomainFit::Clamp, middle, ValueType::Number),
            },
        ),
        (
            [0.9; 3],
            Value::Number(NumberValue(0.9)),
            DataType::NUMBER,
            ResolvedValueConversion {
                value_type_step: None,
                remap: None,
                domain_fit: domain_fit(DomainFit::Clamp, half_open, ValueType::Number),
            },
        ),
        (
            [0.7; 3],
            Value::Number(NumberValue(0.7)),
            DataType::NUMBER,
            ResolvedValueConversion {
                value_type_step: None,
                remap: None,
                domain_fit: domain_fit(DomainFit::Wrap, half_open, ValueType::Number),
            },
        ),
        (
            [-0.3; 3],
            Value::Number(NumberValue(-0.3)),
            DataType::NUMBER,
            ResolvedValueConversion {
                value_type_step: None,
                remap: None,
                domain_fit: domain_fit(DomainFit::Wrap, half_open, ValueType::Number),
            },
        ),
        (
            [1.5; 3],
            Value::Number(NumberValue(1.5)),
            DataType::NUMBER,
            ResolvedValueConversion {
                value_type_step: None,
                remap: None,
                domain_fit: domain_fit(
                    DomainFit::Remap(ValueRange::new(0., 2.)),
                    half_open,
                    ValueType::Number,
                ),
            },
        ),
        (
            [1.; 3],
            Value::Integer(IntegerValue(1)),
            DataType::INTEGER,
            ResolvedValueConversion {
                value_type_step: None,
                remap: None,
                domain_fit: domain_fit(
                    DomainFit::Wrap,
                    Domain::inclusive(0., 1.).unwrap(),
                    ValueType::Integer,
                ),
            },
        ),
        (
            [0.7; 3],
            Value::Number(NumberValue(0.7)),
            DataType::INTEGER,
            ResolvedValueConversion {
                value_type_step: reading(WireReading::NumberToInteger(Rounding::Floor)),
                remap: None,
                domain_fit: None,
            },
        ),
        (
            [0.3; 3],
            Value::Number(NumberValue(0.3)),
            DataType::INTEGER,
            ResolvedValueConversion {
                value_type_step: reading(WireReading::NumberToInteger(Rounding::Ceil)),
                remap: None,
                domain_fit: None,
            },
        ),
        (
            [0.25; 3],
            Value::Percentage(PercentageValue(0.25)),
            DataType::NUMBER,
            ResolvedValueConversion {
                value_type_step: reading(WireReading::PercentageToNumber(
                    PercentageToNumber::Remap(ValueRange::new(0.2, 0.8)),
                )),
                remap: Some(ValueRange::new(0.0, 1.0).onto(0.2, 0.8)),
                domain_fit: None,
            },
        ),
        (
            [0.2, 0.5, 0.9],
            Value::Color(srgb([0.2, 0.5, 0.9])),
            DataType::NUMBER,
            ResolvedValueConversion {
                value_type_step: reading(WireReading::ColorToNumber(ColorToNumber::Luminance)),
                remap: None,
                domain_fit: None,
            },
        ),
        (
            [0.2, 0.5, 0.9],
            Value::Color(srgb([0.2, 0.5, 0.9])),
            DataType::NUMBER,
            ResolvedValueConversion {
                value_type_step: reading(WireReading::ColorToNumber(ColorToNumber::Average)),
                remap: None,
                domain_fit: None,
            },
        ),
        (
            [2., 0.5, 0.1],
            Value::Radiance(RadianceValue::new(2., 0.5, 0.1, 1.)),
            DataType::COLOR,
            ResolvedValueConversion {
                value_type_step: reading(WireReading::RadianceToColor(RadianceToColor::Tonemap)),
                remap: None,
                domain_fit: None,
            },
        ),
        (
            [1.5, 0.5, -0.2],
            Value::Radiance(RadianceValue::new(1.5, 0.5, -0.2, 1.)),
            DataType::COLOR,
            ResolvedValueConversion {
                value_type_step: reading(WireReading::RadianceToColor(RadianceToColor::Clamp)),
                remap: None,
                domain_fit: None,
            },
        ),
        (
            [0.6, 0.2, 0.05],
            Value::Radiance(RadianceValue::new(0.6, 0.2, 0.05, 1.)),
            DataType::NUMBER,
            ResolvedValueConversion {
                value_type_step: reading(WireReading::ColorToNumber(ColorToNumber::Luminance)),
                remap: None,
                domain_fit: None,
            },
        ),
    ];
    let colours = (1000..)
        .zip(cases)
        .map(|(key, (pixel, value, to, bound))| (hdr_image(key, &[pixel]), value, to, bound));
    // A number read as a grey, from its pixel in an image of numbers.
    let greys = (2000..)
        .zip([
            (
                0.5,
                Encoding::Number(FloatWidth::F32),
                Value::Number(NumberValue(0.5)),
                DataType::COLOR,
            ),
            (
                0.25,
                Encoding::Percentage(PercentageWidth::F32),
                Value::Percentage(PercentageValue(0.25)),
                DataType::COLOR,
            ),
        ])
        .map(|(key, (level, encoding, value, to))| {
            let image = ImageData::from_cpu(
                Key::of(&key),
                CpuImage(Arc::new(image::DynamicImage::ImageRgba32F(
                    image::Rgba32FImage::from_vec(1, 1, vec![level, 0., 0., 1.]).unwrap(),
                ))),
                encoding,
            );
            let subtype = ResolvedValueConversion {
                value_type_step: Some(ValueTypeStep::Subtype),
                remap: None,
                domain_fit: None,
            };
            (image, value, to, subtype)
        });
    // A `Color` read as `Radiance`, from its pixel in an sRGB image.
    let lights = [[0.6, 0.2, 0.05], [0.9, 0.5, 0.]]
        .into_iter()
        .map(|linear| {
            let encoded = srgb(linear);
            let image = float_pixel([encoded.r, encoded.g, encoded.b, 1.], ColorValue::ENCODING);
            let subtype = ResolvedValueConversion {
                value_type_step: Some(ValueTypeStep::Subtype),
                remap: None,
                domain_fit: None,
            };
            (image, Value::Color(encoded), DataType::RADIANCE, subtype)
        });
    let runtime = Runtime::new_headless().unwrap();
    let store = CacheStore::default();
    for (index, (image, value, to, bound)) in colours.chain(greys).chain(lights).enumerate() {
        let op = OpConvert {
            input: UntypedInputPin {
                from: crate::operations::prelude::Operand::Parameter(0),
            },
            to,
            conversion: ResolvedConversion {
                alpha: None,
                value: bound,
            },
        };
        let on_value = match op.converted(&value).unwrap() {
            Value::Number(NumberValue(number)) | Value::Percentage(PercentageValue(number)) => {
                [number as f32; 3]
            }
            Value::Integer(IntegerValue(integer)) => [integer as f32; 3],
            Value::Color(color) => [color.r, color.g, color.b]
                .map(|channel| ColorSpace::Srgb.channel_to_linear(channel)),
            Value::Radiance(light) => [light.r, light.g, light.b],
            other => panic!("case {index}: a {other:?} out"),
        };
        let pull = u64::try_from(index).unwrap() + 1;
        let on_pixel = read_as_rgba8(
            &runtime,
            &store,
            pull,
            &image,
            &LINEAR_COLOR_F32,
            &op.conversion,
        )[0];
        for channel in 0..3 {
            let read = f32::from(on_pixel[channel]) / 255.;
            assert!(
                (read - on_value[channel]).abs() <= 1.5 / 255.,
                "case {index}: {bound:?} gives {on_value:?} on a value, {on_pixel:?} on a pixel"
            );
        }
    }
}

/// The first pixel of `image` converted to `target`, its numbers as they
/// are stored, read back in 8 bits.
fn stored_after_conversion(image: &ImageData, target: &Encoding) -> [u8; 4] {
    converted_to_rgba8(image, target, AlphaRemoval::default())
        .get_pixel(0, 0)
        .0
}

/// A one-pixel float image of `pixel`, held as `encoding`.
fn float_pixel(pixel: [f32; 4], encoding: Encoding) -> ImageData {
    ImageData::from_cpu(
        Key::of(&pixel.map(f32::to_bits)),
        CpuImage(Arc::new(image::DynamicImage::ImageRgba32F(
            image::Rgba32FImage::from_vec(1, 1, pixel.to_vec()).unwrap(),
        ))),
        encoding,
    )
}

/// `Radiance` converted to nits is scaled by the reference white.
#[test]
fn light_is_scaled_into_nits() {
    let relative = float_pixel([0.002, 0.001, 0., 1.], LIGHT_F32);
    let nits = Encoding::Radiance {
        width: FloatWidth::F32,
        unit: RadianceUnit::Nits,
        alpha: AlphaEncoding::Straight,
    };
    let [red, green, ..] = stored_after_conversion(&relative, &nits);
    let expected = |relative: f32| relative * slots::REFERENCE_WHITE_IN_NITS * 255.;
    assert!((f32::from(red) - expected(0.002)).abs() <= 1., "{red}");
    assert!((f32::from(green) - expected(0.001)).abs() <= 1., "{green}");
}

/// A flat colour past 1 is held as its value holds it, not clamped into the
/// 8 bits one in [0, 1] takes.
#[test]
fn a_flat_colour_image_keeps_an_overshoot() {
    let size = ImageSize::ONE_PIXEL;
    let in_range = ImageData::flat_color(Key::of(&1u8), ColorValue::new(1., 0.5, 0., 1.), size);
    assert_eq!(in_range.encoding(), &Encoding::SRGB_U8_STRAIGHT);
    let overshooting = ImageData::flat_color(Key::of(&2u8), ColorValue::new(2., 0.5, 0., 1.), size);
    assert_eq!(overshooting.encoding(), &ColorValue::ENCODING);
    let ImageContent::Cpu(cpu) = &overshooting.content else {
        panic!("a flat colour is made on the CPU");
    };
    assert_eq!(cpu.0.to_rgba32f().get_pixel(0, 0).0, [2., 0.5, 0., 1.]);
}

/// A `Color` overshooting, read where only [0, 1] is, is clamped in
/// straight light, then premultiplied: half-transparent red at 2 is half
/// red, not a full red its premultiplication would reach unclamped. The CPU
/// clamps a value the same way at a uniform's write.
#[test]
fn an_overshoot_is_clamped_into_an_encoding_in_range() {
    let linear = |range, alpha| Encoding::Color {
        storage: ColorStorage::float(FloatWidth::F32, range),
        space: ColorSpace::LinearSrgb,
        alpha,
    };
    let overshooting = float_pixel(
        [2., 0.5, -1., 0.5],
        linear(ColorRange::Overshoot, AlphaEncoding::Straight),
    );
    let [red, green, blue, alpha] = stored_after_conversion(
        &overshooting,
        &linear(ColorRange::InRange, AlphaEncoding::Premultiplied),
    );
    assert!(red.abs_diff(128) <= 1, "{red}");
    assert!(green.abs_diff(64) <= 1, "{green}");
    assert_eq!(blue, 0);
    assert!(alpha.abs_diff(128) <= 1, "{alpha}");
}

/// Light beyond a premultiplied colour's alpha (a glow) is kept into straight
/// alpha held in [0, 1], its alpha raised: composited over black, it shows
/// what the premultiplied one shows, rather than clipped. Light at alpha 0
/// does not vanish.
#[test]
fn light_beyond_its_alpha_is_kept_into_straight_alpha() {
    let premultiplied = Encoding::Color {
        storage: ColorStorage::float(FloatWidth::F32, ColorRange::InRange),
        space: ColorSpace::LinearSrgb,
        alpha: AlphaEncoding::Premultiplied,
    };
    let over_black_in_linear_light = |[red, green, blue, alpha]: [u8; 4]| {
        let shown = |channel: u8| {
            ColorSpace::Srgb.channel_to_linear(f32::from(channel) / 255.) * f32::from(alpha) / 255.
        };
        [shown(red), shown(green), shown(blue)]
    };
    for [red, green, blue, alpha] in [[0.8, 0.2, 0., 0.1], [0.5, 0., 0., 0.]] {
        let glow = float_pixel([red, green, blue, alpha], premultiplied);
        let straight = stored_after_conversion(&glow, &Encoding::SRGB_U8_STRAIGHT);
        let shown = over_black_in_linear_light(straight);
        for (shown, expected) in shown.into_iter().zip([red, green, blue]) {
            // An 8-bit channel's step, at its brightest.
            assert!(
                (shown - expected).abs() <= 0.01,
                "{straight:?} shows {shown}"
            );
        }
    }
}

/// Dropping a straight alpha keeps the colour where alpha was 0.
#[test]
fn dropping_alpha_keeps_the_straight_colour() {
    let [hidden_red, black] = without_alpha(red_hidden_beside_black(), AlphaRemoval::Drop);
    assert_eq!(hidden_red, [255, 0, 0, 255]);
    assert_eq!(black, [0, 0, 0, 255]);
}

/// A level of colours whose alpha is dropped averages them as they are:
/// the red alpha hid is half the light, not premultiplied away into
/// black.
#[test]
fn a_mip_level_without_alpha_averages_plainly() {
    let runtime = Runtime::new_headless().unwrap();
    let store = CacheStore::default();
    in_frame(&runtime, &store, 1, |ctx| {
        let mipmapped = red_hidden_beside_black()
            .mipmapped(
                Key::of(&2u8),
                &srgb_u8_opaque(),
                ColorLosses {
                    alpha: AlphaRemoval::Drop,
                    radiance: None,
                },
                ctx,
            )
            .unwrap()
            .image;
        let [red, green, _, alpha] = level_one_pixel(&mipmapped, ctx);
        assert!(red.abs_diff(188) <= 2, "{red}");
        assert_eq!(green, 0);
        assert_eq!(alpha, 255);
    });
}

/// An image mipmapped into another encoding converts its level 0 on the
/// way: one chain, in the encoding its reader accepts.
#[test]
fn a_mipmapped_image_is_in_its_target_encoding() {
    let runtime = Runtime::new_headless().unwrap();
    let store = CacheStore::default();
    let linear = Encoding::Color {
        storage: ColorStorage::float(FloatWidth::F16, ColorRange::InRange),
        space: ColorSpace::LinearSrgb,
        alpha: AlphaEncoding::Premultiplied,
    };
    in_frame(&runtime, &store, 1, |ctx| {
        let mipmapped = red(1)
            .mipmapped(Key::of(&2u8), &linear, ColorLosses::default(), ctx)
            .unwrap()
            .image;
        assert_eq!(mipmapped.encoding(), &linear);
        let texture = mipmapped.to_gpu_texture(ctx).unwrap();
        assert_eq!(texture.format(), wgpu::TextureFormat::Rgba16Float);
        assert!(texture.has_mip_chain());
    });
}

fn tangent_directions(storage: DirectionStorage) -> Encoding {
    Encoding::Direction3D {
        storage,
        space: slots::CoordinateSpace::Tangent,
    }
}

/// The one pixel of level 1 of a 2x1 mipmapped image, as stored, read
/// back as RGBA8.
fn level_one_pixel(mipmapped: &ImageData, ctx: &mut FrameContext<'_>) -> [u8; 4] {
    let texture = mipmapped.to_gpu_texture(ctx).unwrap();
    let copy = ctx
        .acquire_texture(&TextureSpec {
            size: ImageSize::ONE_PIXEL,
            format: texture.format(),
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
            mip_level_count: 1,
        })
        .unwrap();
    ctx.blit(
        texture.higher_level_views().first().unwrap(),
        &copy,
        BlitSettings::exact_copy(ImageSize::ONE_PIXEL),
    )
    .unwrap();
    ImageData::from_gpu(Key::of(&"level one"), copy, *mipmapped.encoding())
        .to_cpu_image_rgba8(ctx)
        .unwrap()
        .get_pixel(0, 0)
        .0
}

/// Writing only level 0 would leave the levels below stale: a mipmapped
/// image held alone is still copied to be written.
#[test]
fn a_mipmapped_image_is_not_written_in_place() {
    let runtime = Runtime::new_headless().unwrap();
    let store = CacheStore::default();
    in_frame(&runtime, &store, 1, |ctx| {
        let mipmapped = red(1)
            .mipmapped(
                Key::of(&2u8),
                &Encoding::SRGB_U8_STRAIGHT,
                ColorLosses::default(),
                ctx,
            )
            .unwrap()
            .image;
        let texture = mipmapped.to_gpu_texture(ctx).unwrap();
        let written = mipmapped
            .into_writable(Key::of(&3u8), WriteMode::Update, render_target(), ctx)
            .unwrap();
        assert_ne!(*written.to_gpu_texture(ctx).unwrap(), *texture);
    });
}

/// A storage texture the writer holds alone is written in place.
#[test]
fn a_storage_texture_held_alone_is_written_in_place() {
    let runtime = Runtime::new_headless().unwrap();
    let store = CacheStore::default();
    in_frame(&runtime, &store, 1, |ctx| {
        let image = storage_image(ctx);
        let texture = (*image.to_gpu_texture(ctx).unwrap()).clone();
        let written = image
            .into_writable(Key::of(&2u8), WriteMode::Update, storage_target(), ctx)
            .unwrap();
        assert_eq!(*written.to_gpu_texture(ctx).unwrap(), texture);
    });
}

/// A texture is handed over alone when nothing else holds it, shared while
/// a clone is held elsewhere, and fresh when copied into the format asked
/// for, whoever else holds the original.
#[test]
fn a_taken_texture_is_alone_shared_or_fresh() {
    let runtime = Runtime::new_headless().unwrap();
    let store = CacheStore::default();
    in_frame(&runtime, &store, 1, |ctx| {
        let handover = |image: ImageData, required, ctx: &mut FrameContext<'_>| {
            image
                .into_gpu_texture(WriteMode::Update, required, ctx)
                .unwrap()
                .handover()
        };
        assert_eq!(
            handover(storage_image(ctx), storage_target(), ctx),
            Handover::Alone
        );
        let shared = storage_image(ctx);
        let kept = shared.clone();
        assert_eq!(handover(shared, storage_target(), ctx), Handover::Shared);
        assert_eq!(handover(kept, rgba16_float_storage(), ctx), Handover::Fresh);
    });
}

/// A write keeping no content of a texture in another format gets a
/// texture of the format it asked for, made for it, with nothing copied.
#[test]
fn a_texture_of_another_format_overwritten_is_not_copied() {
    let runtime = Runtime::new_headless().unwrap();
    let store = CacheStore::default();
    in_frame(&runtime, &store, 1, |ctx| {
        let taken = storage_image(ctx)
            .into_gpu_texture(WriteMode::Overwrite, rgba16_float_storage(), ctx)
            .unwrap();
        assert_eq!(taken.handover(), Handover::Fresh);
    });
    assert_eq!(store.counters().snapshot().get(Counter::TextureCopies), 0);
}

/// A CPU image nothing else holds is uploaded straight into the texture
/// written, counted as an in-place write as a texture held alone is.
#[test]
fn a_cpu_image_held_alone_is_written_in_place() {
    let runtime = Runtime::new_headless().unwrap();
    let store = CacheStore::default();
    in_frame(&runtime, &store, 1, |ctx| {
        red(1)
            .into_writable(Key::of(&2u8), WriteMode::Update, render_target(), ctx)
            .unwrap();
    });
    let counted = store.counters().snapshot();
    assert_eq!(counted.get(Counter::InPlaceWrites), 1);
    assert_eq!(counted.get(Counter::TextureCopies), 0);
}

/// A copy into the format asked for is written without a second copy, but
/// spared none, so it is no in-place write.
#[test]
fn a_texture_copied_into_another_format_is_not_written_in_place() {
    let runtime = Runtime::new_headless().unwrap();
    let store = CacheStore::default();
    in_frame(&runtime, &store, 1, |ctx| {
        let taken = storage_image(ctx)
            .into_gpu_texture(WriteMode::Update, rgba16_float_storage(), ctx)
            .unwrap();
        ctx.reuse_or(taken, |_, _| panic!("a fresh copy is written as it is"))
            .unwrap();
    });
    let counted = store.counters().snapshot();
    assert_eq!(counted.get(Counter::TextureCopies), 1);
    assert_eq!(counted.get(Counter::InPlaceWrites), 0);
}

fn rgba16_float_storage() -> TextureRequirement {
    TextureRequirement {
        usage: wgpu::TextureUsages::STORAGE_BINDING,
        format: wgpu::TextureFormat::Rgba16Float,
    }
}

/// A storage texture something else also holds is copied, and the copy
/// holds its content.
#[test]
fn a_shared_storage_texture_is_copied() {
    let runtime = Runtime::new_headless().unwrap();
    let store = CacheStore::default();
    in_frame(&runtime, &store, 1, |ctx| {
        let image = storage_image(ctx);
        let other_holder = image.clone();
        let written = image
            .into_writable(Key::of(&2u8), WriteMode::Update, storage_target(), ctx)
            .unwrap();
        let original = other_holder.to_gpu_texture(ctx).unwrap();
        assert_ne!(*written.to_gpu_texture(ctx).unwrap(), *original);
        let pixels = written.to_cpu_image_rgba8(ctx).unwrap();
        assert_eq!(pixels.get_pixel(0, 0).0, [255, 0, 0, 255]);
    });
}

/// A shader declaring another format than the image's gets a copy in its
/// format, converted through the blitter, even when the image is held
/// alone.
#[test]
fn a_format_mismatch_copies_through_the_blitter() {
    let runtime = Runtime::new_headless().unwrap();
    let store = CacheStore::default();
    in_frame(&runtime, &store, 1, |ctx| {
        let image = storage_image(ctx);
        let texture = (*image.to_gpu_texture(ctx).unwrap()).clone();
        let target = TextureRequirement {
            usage: wgpu::TextureUsages::STORAGE_BINDING,
            format: wgpu::TextureFormat::Rgba16Float,
        };
        let written = image
            .into_writable(Key::of(&2u8), WriteMode::Update, target, ctx)
            .unwrap();
        let written_texture = written.to_gpu_texture(ctx).unwrap();
        assert_ne!(*written_texture, texture);
        assert_eq!(written_texture.format(), wgpu::TextureFormat::Rgba16Float);
        let pixels = written.to_cpu_image_rgba8(ctx).unwrap();
        assert_eq!(pixels.get_pixel(0, 0).0, [255, 0, 0, 255]);
    });
}

/// The blitter samples float and writes `vec4f`: a conversion to an
/// integer format errs, and allocates nothing first.
#[test]
fn a_conversion_to_an_integer_format_is_refused_before_allocating() {
    let runtime = Runtime::new_headless().unwrap();
    let store = CacheStore::default();
    in_frame(&runtime, &store, 1, |ctx| {
        let image = storage_image(ctx);
        let bytes_before = ctx.store.bytes_in_use().vram;
        let required = TextureRequirement {
            usage: wgpu::TextureUsages::STORAGE_BINDING,
            format: wgpu::TextureFormat::R32Uint,
        };
        assert!(
            image
                .into_writable(Key::of(&2u8), WriteMode::Update, required, ctx)
                .is_err()
        );
        assert_eq!(ctx.store.bytes_in_use().vram, bytes_before);
    });
}

#[test]
fn only_a_lossy_conversion_warns() {
    use wgpu::TextureFormat::*;
    for (from, to) in [
        (Rgba16Float, Rgba8Unorm), // fewer bits, and float to normalized
        (Rgba32Float, Rgba16Float),
        (Rgba8Unorm, R8Unorm),
        (R32Float, R8Unorm),
    ] {
        assert!(
            narrowing_conversion(from, to).is_some(),
            "{from:?} to {to:?}"
        );
    }
    for (from, to) in [
        (Rgba8Unorm, Rgba8Unorm),
        (Rgba8UnormSrgb, Rgba8Unorm),
        (Rgba8Unorm, Rgba16Float),
        (Rgba16Float, Rgba32Float),
        (R8Unorm, Rgba8Unorm),
    ] {
        assert!(
            narrowing_conversion(from, to).is_none(),
            "{from:?} to {to:?}"
        );
    }
}

/// What a render pass writes an `Rgba8Unorm` image through.
fn render_target() -> TextureRequirement {
    TextureRequirement {
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        format: wgpu::TextureFormat::Rgba8Unorm,
    }
}

/// What a compute pass writes an `rgba8unorm` storage texture through.
fn storage_target() -> TextureRequirement {
    TextureRequirement {
        usage: wgpu::TextureUsages::STORAGE_BINDING,
        format: wgpu::TextureFormat::Rgba8Unorm,
    }
}

/// A red image in a texture a compute pass can write, held alone.
fn storage_image(ctx: &mut FrameContext<'_>) -> ImageData {
    let red = red(1);
    let base = upload_spec(red.size().unwrap(), wgpu::TextureFormat::Rgba8Unorm);
    let spec = TextureSpec {
        usage: base.usage | wgpu::TextureUsages::STORAGE_BINDING,
        ..base
    };
    let texture = ctx.acquire_texture(&spec).unwrap();
    let upload = red.to_gpu_texture(ctx).unwrap();
    ctx.frame.encoder().copy_texture_to_texture(
        upload.as_image_copy(),
        texture.as_image_copy(),
        wgpu::Extent3d {
            width: texture.width(),
            height: texture.height(),
            depth_or_array_layers: 1,
        },
    );
    ImageData::from_gpu(Key::of(&1u8), texture, Encoding::SRGB_U8_STRAIGHT)
}

/// The uploads `images` get in one frame of pull `pull`.
fn uploads_in_pull(
    runtime: &Runtime,
    store: &CacheStore,
    pull: u64,
    images: &[ImageData],
) -> Vec<wgpu::Texture> {
    in_frame(runtime, store, pull, |ctx| {
        images
            .iter()
            .map(|image| (*image.to_gpu_texture(ctx).unwrap()).clone())
            .collect()
    })
}
