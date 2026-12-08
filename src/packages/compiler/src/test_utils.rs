//! The compiler run as the app runs it - in a task, its callees in tasks of
//! their own - for a test, which runs outside any; and WGSL run on a device.

use crate::compile::compile_expanded;
use crate::hir_graph::{ErasedHirNode, HirGraph, TypedHirNode};
use crate::image::HirLoadImage;
use crate::ir::{HirConstant, HirParameterDyn, HirValueFunction, IrGraph, ValueFunctionType};
use crate::pin::{IntoOutputPin, OutputPin, TypedAtConstruction};
use crate::wgsl_composer::CodeEnvironment;
use crate::{CompileDebugOptions, RoleProducers, compile_root, compile_unit, connect_role_inputs};
use runtime::gpu::wgpu_context::WgpuContext;
use runtime::operations::Executable;
use runtime::operations::prelude::{DataType, DtyImageSize};
use runtime::operations::wgpu;
use runtime::operations::wgpu::util::DeviceExt;
use slots::prelude::PathValue;
use slots::{
    AlphaEncoding, Encoding, Form, Format, InheritedRole, Parameter, Parameters, Role, Stored,
    ValueType,
};
use std::sync::{Arc, LazyLock};
use tasks::{Config, Tasks};
use utils::{Error, Result};

/// Shared by every test: a worker blocked in `run_and_wait` is never one of
/// these.
static TASKS: LazyLock<Tasks> = LazyLock::new(|| {
    Tasks::new(Config {
        worker_stack_size: Some(shader_utils::NAGA_STACK_SIZE),
        ..Config::default()
    })
    .unwrap()
});

/// An expanded graph compiled as `compile_unit` compiles it past its
/// expansion - its conversions inserted, then codegen - its warnings
/// dropped.
pub(crate) fn codegen_blocking(graph: &IrGraph) -> Result<Executable> {
    let graph = graph.clone();
    TASKS.run_and_wait("codegen", |task| async move {
        Ok(Arc::unwrap_or_clone(
            compile_expanded(graph, &task).await?.executable,
        ))
    })
}

/// What compiling an expanded graph (`codegen_blocking`) warns about.
pub(crate) fn codegen_with_warnings(graph: &IrGraph) -> Result<Vec<Error>> {
    let graph = graph.clone();
    TASKS.run_and_wait("codegen", |task| async move {
        Ok(compile_expanded(graph, &task).await?.warnings)
    })
}

/// [`compile_unit`], its warnings dropped.
pub(crate) fn compile_blocking(node: Box<dyn ErasedHirNode>) -> Result<Executable> {
    compile_blocking_under(node, CompileDebugOptions::default())
}

/// [`compile_blocking`] under `options`.
pub(crate) fn compile_blocking_under(
    node: Box<dyn ErasedHirNode>,
    options: CompileDebugOptions,
) -> Result<Executable> {
    TASKS.run_and_wait("compile", move |task| async move {
        Ok(Arc::unwrap_or_clone(
            compile_unit(node, options, &task).await?.executable,
        ))
    })
}

/// [`compile_root`], its warnings dropped.
pub(crate) fn compile_root_blocking(node: Box<dyn ErasedHirNode>) -> Result<Executable> {
    compile_root_blocking_under(node, CompileDebugOptions::default())
}

/// [`compile_root_blocking`] under `options`.
pub(crate) fn compile_root_blocking_under(
    node: Box<dyn ErasedHirNode>,
    options: CompileDebugOptions,
) -> Result<Executable> {
    TASKS.run_and_wait("compile", move |task| async move {
        Ok(Arc::unwrap_or_clone(
            compile_root(node, options, &task).await?.executable,
        ))
    })
}

/// Whether `executable`'s entry function takes a parameter playing `role`.
pub(crate) fn reads_role(executable: &Executable, role: InheritedRole) -> bool {
    (executable.entry_function().code.parameters.values())
        .any(|parameter| parameter.role == Some(Role::Inherited(role.clone())))
}

/// A function of one `parameter`, `t`, computing `encoding`.
pub(crate) fn function_of_one(parameter: ValueType, encoding: Encoding) -> ValueFunctionType {
    ValueFunctionType {
        encoding: encoding.into(),
        form: Form::Function {
            parameters: Parameters::new(vec![Parameter {
                id: "t".into(),
                value_type: parameter,
            }])
            .unwrap(),
        },
    }
}

/// A function of a 2D position computing `encoding`: an image.
pub(crate) fn image_function_type(encoding: Encoding) -> ValueFunctionType {
    ValueFunctionType {
        encoding: encoding.into(),
        form: Form::FUNCTION_OF_A_POSITION_2D,
    }
}

/// A ValueFunction of a 2D position computing `encoding`, the `main` of `wgsl`, reading
/// nothing.
pub(crate) fn image_function(wgsl: &str, encoding: Encoding) -> HirValueFunction {
    HirValueFunction::new(
        wgsl,
        "main",
        image_function_type(encoding),
        vec![],
        CodeEnvironment::none(),
    )
    .unwrap()
}

/// A disk ignoring the footprint it is read over: sharp at every level.
pub(crate) const SHARP_DISK: &str =
    "fn main(position: vec2f) -> vec4f { return vec4f(step(length(position), 0.5)); }";
/// A disk filtering itself at the footprint it is read over.
pub(crate) const FILTERED_DISK: &str = "fn main(position: vec2f) -> vec4f { return vec4f(smoothstep(0.5 + footprint(), 0.5, length(position))); }";

/// The function of a disk, `wgsl`, in linear light premultiplied, added to `graph`.
pub(crate) fn disk(graph: &mut HirGraph, wgsl: &str) -> OutputPin<TypedAtConstruction> {
    graph
        .add_node(image_function(
            wgsl,
            Encoding::linear_color(AlphaEncoding::Premultiplied),
        ))
        .into_output_pin()
}

/// An image loaded from a file, added to `graph`.
pub(crate) fn loaded_image(graph: &mut HirGraph) -> OutputPin<TypedAtConstruction> {
    let mut load = HirLoadImage::new();
    load.path
        .connect(graph.add_node(HirConstant::new(PathValue::new("dummy.png"))));
    graph.add_node(load).into_output_pin()
}

impl IrGraph {
    /// The unit's render size, as its parameter 0: for a test graph with no
    /// other parameter.
    pub(crate) fn test_render_size_parameter(&mut self) -> OutputPin<DtyImageSize> {
        let role = Role::Inherited(InheritedRole::render_size());
        let parameter = HirParameterDyn::new(0, DataType::IMAGE_SIZE).with_role(role);
        OutputPin::new(self.add_node(parameter).address)
    }

    /// `node`, its render-size pins plugged into the unit's render size
    /// first, as a `HirGraph` forwards them.
    pub(crate) fn add_forwarding<N: TypedHirNode>(&mut self, mut node: N) -> N::Outputs {
        let producers = RoleProducers::new().with(
            InheritedRole::render_size(),
            self.test_render_size_parameter(),
        );
        connect_role_inputs(&mut node, |role| producers.producer_of(role)).unwrap();
        self.add_node(node)
    }
}

/// The `result_count` words `body` writes into `results: array<u32>`, run once on a headless
/// device after `declarations`, each of `inputs` bound as `var<storage, read> <name>: array<u32>`.
#[expect(
    clippy::disallowed_methods,
    reason = "WGSL alone, dispatched on a bare device: no runtime frame to go through"
)]
pub(crate) fn run_on_the_gpu(
    declarations: &str,
    inputs: &[(&str, &[u32])],
    body: &str,
    result_count: usize,
) -> Vec<u32> {
    let input_declarations: String = (inputs.iter().enumerate())
        .map(|(binding, (name, _))| {
            format!("@group(0) @binding({binding}) var<storage, read> {name}: array<u32>;\n")
        })
        .collect();
    let results_binding = inputs.len();
    let wgsl = format!(
        "{input_declarations}@group(0) @binding({results_binding}) var<storage, read_write> results: array<u32>;
{declarations}
@compute @workgroup_size(1) fn evaluate() {{
{body}
}}"
    );
    let context = pollster::block_on(WgpuContext::new_headless()).unwrap();
    let (device, queue) = (&context.gpu.device, &context.gpu.queue);
    let to_bytes = |words: &[u32]| -> Vec<u8> {
        // An empty buffer can't be bound: one word stands in.
        let words = if words.is_empty() { &[0][..] } else { words };
        (words.iter()).flat_map(|word| word.to_le_bytes()).collect()
    };
    let mut buffers: Vec<_> = (inputs.iter())
        .map(|(_, words)| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: None,
                contents: &to_bytes(words),
                usage: wgpu::BufferUsages::STORAGE,
            })
        })
        .collect();
    let size = (result_count.max(1) * 4) as u64;
    buffers.push(device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    }));
    let read = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    // Laid out by hand rather than derived from the shader, which would leave out an input the
    // body doesn't read.
    let layout_entries: Vec<_> = (0..buffers.len())
        .map(|binding| wgpu::BindGroupLayoutEntry {
            binding: binding as u32,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage {
                    read_only: binding != results_binding,
                },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        })
        .collect();
    let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: None,
        entries: &layout_entries,
    });
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: None,
        bind_group_layouts: &[Some(&bind_group_layout)],
        immediate_size: 0,
    });
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: None,
        source: wgpu::ShaderSource::Wgsl(wgsl.into()),
    });
    let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: None,
        layout: Some(&pipeline_layout),
        module: &module,
        entry_point: Some("evaluate"),
        compilation_options: Default::default(),
        cache: None,
    });
    let entries: Vec<_> = (buffers.iter().enumerate())
        .map(|(binding, buffer)| wgpu::BindGroupEntry {
            binding: binding as u32,
            resource: buffer.as_entire_binding(),
        })
        .collect();
    let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &bind_group_layout,
        entries: &entries,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_compute_pass(&Default::default());
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &bind_group, &[]);
        pass.dispatch_workgroups(1, 1, 1);
    }
    encoder.copy_buffer_to_buffer(&buffers[results_binding], 0, &read, 0, size);
    queue.submit([encoder.finish()]);
    read.slice(..)
        .map_async(wgpu::MapMode::Read, |mapped| mapped.unwrap());
    device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    let bytes = read.slice(..).get_mapped_range().unwrap().to_vec();
    (bytes.as_chunks::<4>().0.iter())
        .map(|word| u32::from_le_bytes(*word))
        .take(result_count)
        .collect()
}

/// A radiance image in 16-bit floats, relative to the reference white.
pub(crate) fn radiance_f16(alpha: AlphaEncoding) -> Stored {
    Stored::admitted(Encoding::relative_radiance(alpha), Format::F16)
}
