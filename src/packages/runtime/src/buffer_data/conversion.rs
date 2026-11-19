//! A buffer's elements in another encoding of their kind: what a shader's
//! array declares, when a column arrives in another one (a Table's 64-bit
//! numbers bound as `array<f32>`). On the CPU while uploading them, on the
//! GPU by a dispatch of its own.

use super::{BufferElement, ElementBytes, ElementComponents, storage_buffer_spec};
use crate::prelude::*;
use slots::IntWidth;

/// What an element is made of: a number, or a vector's components.
pub(super) trait Component: BufferElement + Copy {
    fn widened(self) -> Wide;
    /// `None` when `wide` does not fit.
    fn narrowed(wide: Wide) -> Option<Self>;
}

/// A component at its widest. Elements of one kind hold either floats or
/// integers, so a conversion never meets both.
#[derive(Clone, Copy, Debug)]
pub(super) enum Wide {
    Float(f64),
    Integer(i64),
}

impl std::fmt::Display for Wide {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Wide::Float(value) => write!(formatter, "{value}"),
            Wide::Integer(value) => write!(formatter, "{value}"),
        }
    }
}

macro_rules! impl_float_component {
    ($($component:ty),*) => { $(
        impl Component for $component {
            fn widened(self) -> Wide {
                Wide::Float(f64::from(self))
            }
            fn narrowed(wide: Wide) -> Option<Self> {
                match wide {
                    // To the nearest: a float loses precision, never fails.
                    Wide::Float(value) => Some(value as $component),
                    Wide::Integer(_) => None,
                }
            }
        }
    )* };
}

macro_rules! impl_integer_component {
    ($($component:ty),*) => { $(
        impl Component for $component {
            fn widened(self) -> Wide {
                Wide::Integer(i64::from(self))
            }
            fn narrowed(wide: Wide) -> Option<Self> {
                match wide {
                    Wide::Integer(value) => <$component>::try_from(value).ok(),
                    Wide::Float(_) => None,
                }
            }
        }
    )* };
}

impl_float_component!(f32, f64);
impl_integer_component!(i32, i64, u32);

/// `elements`, stored as `Source`, as `Target`'s components, one element of
/// the same kind for each. A user error on an integer `Target` cannot hold:
/// what the user wrote in a Table.
pub(super) fn converted<Source: ElementComponents, Target: ElementComponents>(
    elements: &[u8],
) -> Result<Box<dyn ElementBytes>> {
    if Source::ENCODING.kind() != Target::ENCODING.kind() {
        return Err(internal_error!(
            "a buffer of {:?} is bound as an array of {:?}, another kind",
            Source::ENCODING,
            Target::ENCODING
        ));
    }
    let components: Vec<Source::Component> = bytemuck::pod_collect_to_vec(elements);
    let converted = components
        .into_iter()
        .map(|component| {
            let wide = component.widened();
            Target::Component::narrowed(wide).ok_or_else(|| {
                let (min, max) = integer_range(&Target::ENCODING);
                user_error!("{wide} does not fit an array of {:?}", Target::ENCODING)
                    .fix(format!("keep the column's values between {min} and {max}"))
            })
        })
        .collect::<Result<Vec<Target::Component>>>()?;
    Ok(Box::new(converted))
}

/// The integers an encoding's components hold.
fn integer_range(encoding: &Encoding) -> (i64, i64) {
    match encoding {
        Encoding::Integer(width) | Encoding::IntVector2(width) | Encoding::IntVector4(width) => {
            match width {
                IntWidth::I32 => (i64::from(i32::MIN), i64::from(i32::MAX)),
                IntWidth::U32 => (0, i64::from(u32::MAX)),
                IntWidth::I64 => (i64::MIN, i64::MAX),
            }
        }
        _ => (i64::MIN, i64::MAX),
    }
}

/// `source`, `len` elements of `from` on the GPU, converted into a buffer of
/// `to`, recorded in the frame. Only a signedness changes on the GPU: a
/// shader's arrays hold 32-bit components alone, so a float or an integer
/// is always one width there. A negative integer becomes 0 in an unsigned
/// one, and one past `i32::MAX` becomes it in a signed one: the GPU cannot
/// report one that does not fit.
pub(super) fn converted_on_gpu(
    source: &PooledBuffer,
    len: usize,
    from: Encoding,
    to: Encoding,
    ctx: &mut FrameContext<'_>,
) -> Result<(PooledBuffer, u64)> {
    let element_size = super::buffer_element_size_in_bytes(&to)?;
    let size_in_bytes = element_size * len as u64;
    let destination = ctx
        .store
        .acquire_buffer(ctx.gpu, &storage_buffer_spec(size_in_bytes))?;
    let conversion = ctx
        .store
        .memo(Key::of(&("buffer conversion", from, to)), || {
            GpuConversion::new(ctx.gpu, from, to)
        })?;
    let bind_group = ctx.gpu.catch_errors("bind a buffer conversion", || {
        ctx.gpu
            .device
            .create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("buffer conversion"),
                layout: &conversion.layout,
                entries: &[
                    storage_entry(0, source, size_in_bytes),
                    storage_entry(1, &destination, size_in_bytes),
                ],
            })
    })?;
    let workgroups = (len as u64).div_ceil(GpuConversion::WORKGROUP_SIZE);
    let max_per_dimension = u64::from(ctx.gpu.device.limits().max_compute_workgroups_per_dimension);
    let (x, y) = (
        workgroups.min(max_per_dimension),
        workgroups.div_ceil(max_per_dimension),
    );
    {
        let mut pass = ctx.frame.begin_compute_pass(Some("buffer conversion"));
        pass.set_pipeline(&conversion.pipeline);
        pass.set_bind_group(0, &bind_group, &[]);
        pass.dispatch_workgroups(x as u32, y as u32, 1);
    }
    Ok((destination, size_in_bytes))
}

fn storage_entry(
    binding: u32,
    buffer: &PooledBuffer,
    size_in_bytes: u64,
) -> wgpu::BindGroupEntry<'_> {
    wgpu::BindGroupEntry {
        binding,
        resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
            buffer,
            offset: 0,
            size: wgpu::BufferSize::new(size_in_bytes),
        }),
    }
}

/// The pipeline converting an array of one encoding into another, built once
/// per pair.
struct GpuConversion {
    pipeline: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
}

impl GpuConversion {
    const WORKGROUP_SIZE: u64 = 64;

    fn new(gpu: &GpuDevice, from: Encoding, to: Encoding) -> Result<Self> {
        let wgsl = conversion_wgsl(&from, &to)?;
        gpu.catch_errors("create a buffer conversion", || {
            let device = &gpu.device;
            let entry = |binding, read_only| wgpu::BindGroupLayoutEntry {
                binding,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            };
            let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("buffer conversion"),
                entries: &[entry(0, true), entry(1, false)],
            });
            let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("buffer conversion"),
                bind_group_layouts: &[Some(&layout)],
                immediate_size: 0,
            });
            let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("buffer conversion"),
                source: wgpu::ShaderSource::Wgsl(wgsl.into()),
            });
            let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("buffer conversion"),
                layout: Some(&pipeline_layout),
                module: &module,
                entry_point: Some("main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                cache: None,
            });
            Self { pipeline, layout }
        })
    }
}

/// The shader converting an array of `from` into one of `to`. Errs on a pair
/// a shader's arrays never hold, or that differs by more than signedness.
fn conversion_wgsl(from: &Encoding, to: &Encoding) -> Result<String> {
    let unsupported = || unsupported_error!("converting a buffer of {from:?} to {to:?} on the GPU");
    let (from_type, to_type) = (
        wgsl_type(from).ok_or_else(unsupported)?,
        wgsl_type(to).ok_or_else(unsupported)?,
    );
    let clamped = match (integer_width(from), integer_width(to)) {
        (Some(IntWidth::I32), Some(IntWidth::U32)) => format!("max(value, {from_type}(0))"),
        (Some(IntWidth::U32), Some(IntWidth::I32)) => {
            format!("min(value, {from_type}(2147483647u))")
        }
        _ => return Err(unsupported()),
    };
    Ok(format!(
        r"
@group(0) @binding(0) var<storage, read> source: array<{from_type}>;
@group(0) @binding(1) var<storage, read_write> destination: array<{to_type}>;

@compute @workgroup_size({workgroup_size})
fn main(
    @builtin(global_invocation_id) id: vec3u,
    @builtin(num_workgroups) workgroups: vec3u,
) {{
    let index = id.x + id.y * workgroups.x * {workgroup_size}u;
    if index >= arrayLength(&destination) {{
        return;
    }}
    let value = source[index];
    destination[index] = {to_type}({clamped});
}}
",
        workgroup_size = GpuConversion::WORKGROUP_SIZE,
    ))
}

/// How a shader's array declares an element stored as `encoding`; `None` for
/// one no shader's array holds.
fn wgsl_type(encoding: &Encoding) -> Option<String> {
    let component = |width: &IntWidth| match width {
        IntWidth::I32 => Some("i32"),
        IntWidth::U32 => Some("u32"),
        IntWidth::I64 => None,
    };
    Some(match encoding {
        Encoding::Number(FloatWidth::F32) => "f32".to_owned(),
        Encoding::Vector2(FloatWidth::F32) => "vec2<f32>".to_owned(),
        Encoding::Vector4(FloatWidth::F32) => "vec4<f32>".to_owned(),
        Encoding::Integer(width) => component(width)?.to_owned(),
        Encoding::IntVector2(width) => format!("vec2<{}>", component(width)?),
        Encoding::IntVector4(width) => format!("vec4<{}>", component(width)?),
        _ => return None,
    })
}

fn integer_width(encoding: &Encoding) -> Option<IntWidth> {
    match encoding {
        Encoding::Integer(width) | Encoding::IntVector2(width) | Encoding::IntVector4(width) => {
            Some(*width)
        }
        _ => None,
    }
}
