use compiler_backend::ir::{IrGraph, IrnRenderPass, IrnUniformBuffer};
use runtime::operations::wgpu;
use utils::Result;

pub fn compile(shader_code: &str) -> Result<IrGraph> {
    Err("TEST".into())

    // let ubo_node = IrnUniformBuffer{};
    //     if let Some(ubo_node) = ubo_node {
    //         shared_entries.push(IrBindGroupEntry::uniform_buffer(*ubo_node));
    //     }

    // let node: IrPinRef = graph
    //     .add_node(IrnRenderPass {
    //         label: Some("Shadertoy".into()), // TODO
    //         pipeline: RenderPipelineDesc {
    //             vertex_source: ShaderSource::Wgsl(Cow::Owned(naga_module_to_wgsl(&vertex_module)?)), // TODO(ISF) switch back to ShaderSource::Naga once our naga fixes are merged upstream and we can use the same naga version everywhere
    //             vertex_entry_point: Some("main"),
    //             vertex_count,
    //             fragment_source: ShaderSource::GLsl(Cow::Owned(naga_module_to_wgsl(
    //                 &fragment_module,
    //             )?)), // TODO(ISF) switch back to ShaderSource::Naga once our naga fixes are merged upstream and we can use the same naga version everywhere// TODO(ISF) if naga changes their serialization it will break us which is annoying. Also for portability, if someone else wants to write a runtime it's not nice to force them to use naga. Probably the compiler needs to choose: when in the editor using naga::Ir is fine, but when saving the exported file we should use wgsl (or glsl)
    //             fragment_entry_point: Some("main"),
    //         },
    //         bind_groups: vec![
    //             IrBindGroup {
    //                 entries: shared_entries,
    //             },
    //             IrBindGroup {
    //                 entries: per_pass_entries,
    //             },
    //         ],
    //         output_target,
    //         wgpu::TextureFormat::Rgba8Unorm,
    //         output_size,
    //     })
    //     .into();

    // // Update named buffer sources for subsequent passes.
    // // Both persistent and transient buffers point at this pass node here to
    // // create a dependency edge ensuring correct execution order.
    // // See `31-Persistent Buffer Multipass Ordering.md`
    // if let Some(target) = &pass.TARGET {
    //     named_buffer_sources.insert(target.clone(), node);
    // }

    // output_node = Some(node);
}
