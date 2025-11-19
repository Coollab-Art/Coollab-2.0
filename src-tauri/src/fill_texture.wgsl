// Binding 0 = writable 1D texture
@group(0) @binding(0)
var my_texture: texture_storage_1d<rgba8unorm, write>;

// Workgroup size: 1 thread per texel
@compute @workgroup_size(1) // TODO group size should be 32 (or 64)
fn cs_main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let index: u32 = gid.x;

    // Define 5 colors manually
    var color: vec4<f32>;
    switch index%10 {
        case 0u: { color = vec4<f32>(1.0, 0.0, 0.0, 1.0); } // Red
        case 1u: { color = vec4<f32>(0.0, 1.0, 0.0, 1.0); } // Green
        case 2u: { color = vec4<f32>(0.0, 0.0, 1.0, 1.0); } // Blue
        case 3u: { color = vec4<f32>(1.0, 1.0, 0.0, 1.0); } // Yellow
        case 4u: { color = vec4<f32>(1.0, 0.0, 1.0, 1.0); } // Magenta
        default: { color = vec4<f32>(0.0, 0.0, 0.0, 1.0); }
    }

    // Write color to texture
    textureStore(my_texture, i32(index), color);
}
