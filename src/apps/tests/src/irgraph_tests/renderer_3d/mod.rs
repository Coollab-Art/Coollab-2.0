//! 3D-renderer IrnGraph tests: render passes with vertex/index buffers, depth,
//! multiple attachments, instancing, blending, bind groups - the GPU-pipeline
//! features beyond the single-node `atomic` tests.

use crate::irgraph_tests;

irgraph_tests!(
    cube_mesh,
    depth_buffer,
    depth_only,
    g_buffer,
    instancing,
    shared_depth_buffer,
    vertex_buffer,
    vertex_range,
    index_buffer,
    multiple_vertex_buffers,
    bind_group_uniform,
    bind_group_texture,
    blending,
    missing_clear_color,
    depth_write_off,
    line_topology,
);
