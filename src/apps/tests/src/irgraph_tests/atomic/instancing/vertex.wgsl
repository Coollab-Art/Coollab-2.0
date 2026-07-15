struct VertexOutput {
    @builtin(position) clip_position: vec4f,
    @location(0) world_position: vec3f,
    @location(1) normal: vec3f,
};

@vertex
fn main(
    @location(0) position: vec4f,
    @location(1) normal: vec3f,
    @location(2) instance_offset: vec3f
) -> VertexOutput {
    var out: VertexOutput;

    // MANUAL TRANSFORM SETTINGS

    let move_x = 0.0;
    let move_y = 0.0;
    let move_z = 1.0;

    let scale = 0.1;

    let x_angle = radians(-15.0);
    let z_angle = radians(15.0);
    let y_angle = radians(35.0);

    // TRANSFORM MATRIXES

    let translation_matrix = mat4x4f(
        1.0, 0.0, 0.0, 0.0,
        0.0, 1.0, 0.0, 0.0,
        0.0, 0.0, 1.0, 0.0,
        move_x, move_y, move_z, 1.0,
    );

    let scale_matrix = mat4x4f(
        scale, 0.0, 0.0, 0.0,
        0.0, scale, 0.0, 0.0,
        0.0, 0.0, scale, 0.0,
        0.0, 0.0, 0.0, 1.0,
    );

    let y_c = cos(y_angle);
    let y_s = sin(y_angle);
    let y_rotation_matrix = mat4x4f(
        y_c,  0.0,   y_s, 0.0,
        0.0, 1.0,  0.0, 0.0,
        -y_s,  0.0,   y_c, 0.0,
        0.0, 0.0,  0.0, 1.0,
    );
    let z_c = cos(z_angle);
    let z_s = sin(z_angle);
    let z_rotation_matrix = mat4x4f(
        z_c,   z_s, 0.0, 0.0,
        -z_s,  z_c, 0.0, 0.0,
         0.0, 0.0, 1.0, 0.0,
         0.0, 0.0, 0.0, 1.0,
    );
    let x_c = cos(x_angle);
    let x_s = sin(x_angle);
    let x_rotation_matrix = mat4x4f(
        1.0,  0.0,  0.0, 0.0,
        0.0,  x_c,  x_s, 0.0,
        0.0, -x_s,  x_c, 0.0,
        0.0,  0.0,  0.0, 1.0,
    );
    
    let local_transformed = z_rotation_matrix * y_rotation_matrix * x_rotation_matrix * scale_matrix * position;
    let instanced_position = local_transformed + vec4f(instance_offset, 0.0);
    out.clip_position = translation_matrix * instanced_position;
    out.world_position = instanced_position.xyz;
    out.normal = normal;
    
    return out;
}