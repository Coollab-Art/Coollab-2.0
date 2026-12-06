use super::*;
use runtime::gpu::wgpu_context::WgpuContext;
use runtime::operations::wgpu;
use runtime::operations::wgpu::util::DeviceExt;

fn keys_of_colours() -> RowLayout {
    RowLayout::of_named(&NamedTable::KeyframeTable(ValueType::Color)).unwrap()
}

/// What `call` - an expression of the accessors of a Table input `keys` and of `x`, a `u32` - gives
/// on the GPU at each of `xs`, over the rows of a `KeyframeTable<Color>` at `positions`, in order.
#[expect(
    clippy::disallowed_methods,
    reason = "the accessors' WGSL alone, dispatched on a bare device: no runtime frame to go through"
)]
fn on_the_gpu(positions: &[f32], xs: &[f32], call: &str) -> Vec<u32> {
    let layout = keys_of_colours();
    let stride: usize = (layout.members.iter())
        .map(|member| packed_type(&member.encoding).unwrap().component_count())
        .sum();
    let mut rows = vec![positions.len() as u32];
    for position in positions {
        let mut row = vec![0; stride];
        row[0] = position.to_bits();
        rows.extend(row);
    }
    let accessors = (layout.accessors("keys", "rows").unwrap().into_iter())
        .map(|(_, wgsl)| wgsl)
        .collect::<Vec<_>>()
        .join("\n");
    let wgsl = format!(
        "@group(0) @binding(0) var<storage, read> rows: array<u32>;
@group(0) @binding(1) var<storage, read> xs: array<f32>;
@group(0) @binding(2) var<storage, read_write> results: array<u32>;
{accessors}
@compute @workgroup_size(1) fn evaluate() {{
    for (var index = 0u; index < arrayLength(&xs); index++) {{
        let x = xs[index];
        // Reads `rows` whatever `call` reads, so the layout derived from the shader binds it.
        results[index] = {call} + 0u * keys_count();
    }}
}}"
    );
    let context = pollster::block_on(WgpuContext::new_headless()).unwrap();
    let (device, queue) = (&context.gpu.device, &context.gpu.queue);
    let buffer = |contents: &[u8], usage| {
        device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: None,
            contents,
            usage,
        })
    };
    let words: Vec<u8> = (rows.iter()).flat_map(|word| word.to_le_bytes()).collect();
    let rows = buffer(&words, wgpu::BufferUsages::STORAGE);
    let floats: Vec<u8> = (xs.iter()).flat_map(|x| x.to_le_bytes()).collect();
    let inputs = buffer(&floats, wgpu::BufferUsages::STORAGE);
    let size = (xs.len() * 4) as u64;
    let results = buffer(
        &vec![0; xs.len() * 4],
        wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
    );
    let read = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: None,
        source: wgpu::ShaderSource::Wgsl(wgsl.into()),
    });
    let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: None,
        layout: None,
        module: &module,
        entry_point: Some("evaluate"),
        compilation_options: Default::default(),
        cache: None,
    });
    let entries: Vec<_> = ([&rows, &inputs, &results].into_iter().enumerate())
        .map(|(binding, buffer)| wgpu::BindGroupEntry {
            binding: binding as u32,
            resource: buffer.as_entire_binding(),
        })
        .collect();
    let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &pipeline.get_bind_group_layout(0),
        entries: &entries,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_compute_pass(&Default::default());
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &bind_group, &[]);
        pass.dispatch_workgroups(1, 1, 1);
    }
    encoder.copy_buffer_to_buffer(&results, 0, &read, 0, size);
    queue.submit([encoder.finish()]);
    read.slice(..)
        .map_async(wgpu::MapMode::Read, |mapped| mapped.unwrap());
    device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    let bytes = read.slice(..).get_mapped_range().unwrap().to_vec();
    (bytes.as_chunks::<4>().0.iter())
        .map(|word| u32::from_le_bytes(*word))
        .collect()
}

/// `segment(x)` is the last row at or before `x`: the first when every row is after it, the last
/// of several at one position, 0 for no row.
#[test]
fn segment_finds_the_last_row_at_or_before_a_value() {
    let segments = |positions: &[f32], xs: &[f32]| on_the_gpu(positions, xs, "keys_segment(x)");
    assert_eq!(
        segments(&[0.0, 0.5, 1.0], &[-1.0, 0.0, 0.25, 0.5, 0.75, 1.0, 2.0]),
        [0, 0, 0, 1, 1, 2, 2]
    );
    assert_eq!(segments(&[0.0, 0.5, 0.5, 1.0], &[0.5, 0.6]), [2, 2]);
    assert_eq!(segments(&[0.3], &[0.0, 0.3, 1.0]), [0, 0, 0]);
    assert_eq!(segments(&[], &[0.0, 1.0]), [0, 0]);
}

/// Each option of an Enum member is a constant of the number a row holds it as
/// (`slots::Interpolation::option`).
#[test]
fn an_enum_member_s_options_are_constants_of_their_numbers() {
    let options = slots::Interpolation::options_of(ValueType::Color);
    let call = (options.iter()).fold("0u".to_owned(), |sum, option| {
        let name = &crate::gpu_helpers::option_constants_wgsl(
            "keys",
            "i32",
            [(option.as_string.as_str(), 0)],
        )[0]
        .0;
        format!("({sum}) * 10u + u32({name})")
    });
    let expected = (options.iter()).fold(0, |sum, option| sum * 10 + option.as_int as u32);
    assert_eq!(on_the_gpu(&[0.0], &[0.0], &call), [expected]);
}
