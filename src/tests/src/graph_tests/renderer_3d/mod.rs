//! 3D-renderer Graph tests: render passes with vertex/index buffers, depth,
//! multiple attachments, instancing, blending, bind groups - the GPU-pipeline
//! features beyond the single-node `atomic` tests.

use crate::graph_tests;

graph_tests!(
    blending,
    cube_mesh,
    depth_buffer,
    depth_only,
    gbuffer,
    index_format {
        test_u16,
        test_u32,
        test_narrowest
    },
    instancing,
    line_topology,
    multiple_vertex_buffers,
    sampler_address_mode,
    shared_depth_buffer,
    textured_quad,
    uniform_buffer,
    vertex_range,
);
