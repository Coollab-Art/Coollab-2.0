//! 3D-renderer Graph tests: render passes with vertex/index buffers, depth,
//! multiple attachments, instancing, blending, bind groups - the GPU-pipeline
//! features beyond the single-node `atomic` tests.

use crate::graph_tests;

graph_tests!(
    cube_mesh,
    depth_buffer,
    depth_only,
    gbuffer,
    instancing,
    textured_quad,
    shared_depth_buffer,
    vertex_range,
    multiple_vertex_buffers,
    bind_group_uniform,
    sampler_address_mode,
    blending,
    depth_write_off,
    line_topology,
);
