// Binding 0 = writable 1D texture
@group(0) @binding(0)
var my_texture: texture_storage_1d<rgba8unorm, write>;

@group(1) @binding(0)
var<storage, read> stop_positions: array<f32>;
@group(1) @binding(1)
var<storage, read> stop_colors: array<vec4<f32>>;

struct Uniforms{
    stop_count: u32,
    texture_size: u32,
}
@group(1) @binding(2)
var<uniform> u: Uniforms; 

// Workgroup size: 1 thread per texel
@compute @workgroup_size(1) // TODO group size should be 32 (or 64)
fn cs_main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let index: u32 = gid.x;
    // TODO i could optimize out these two ifs by using a completely different compute shader to fill a texture with a uniform color
    // It would be the responsibility of rust to only call this shader if there are two or more colors
    if (u.stop_count == 0)
    {
        textureStore(my_texture, i32(index), vec4f(0., 0., 0., 1.));
        return;
    }
    if (u.stop_count == 1)
    {
        textureStore(my_texture, i32(index), stop_colors[0]);
        return;
    }

    let pos = f32(index) / f32(u.texture_size-1);
    // textureStore(my_texture, i32(index), vec4f(pos, pos, pos, 1.));
    // return;
    
    if pos < stop_positions[0]
    {
        textureStore(my_texture, i32(index), stop_colors[0]);
        return;
    }
    if pos > stop_positions[u.stop_count-1]
    {
        textureStore(my_texture, i32(index), stop_colors[u.stop_count-1]);
        return;
    }

    var color1: vec4f;
    var color2: vec4f;
    var pos1: f32;
    var pos2: f32;

    for (var i = 0u; i <  u.stop_count - 1u; i++)
    {
        let idx = u.stop_count - 2u - i;
        if (pos > stop_positions[idx])
        {
            color1 = stop_colors[idx];
            pos1 = stop_positions[idx];
            color2 = stop_colors[idx+1];
            pos2 = stop_positions[idx+1];
            // bobi = i;
            break;
        }
    }
// let bob = f32(bobi) / f32(u.stop_count-1);

    let t: f32 = (pos - pos1) / (pos2 - pos1);
    let color = mix(color1, color2, t);
    // let color = vec4f(bob, bob, bob , 1.);
    textureStore(my_texture, i32(index), color);
}
