@vertex
fn main(@location(0) position: vec3f) -> @builtin(position) vec4f {
    let move_x = -0.1;
    let move_y = -0.1;
    let move_z = 0.7;
    let scale = 0.5;
    let x_angle = radians(-15.0);
    let z_angle = radians(15.0);
    let y_angle = radians(35.0);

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
        y_c, 0.0, y_s, 0.0,
        0.0, 1.0, 0.0, 0.0,
        -y_s, 0.0, y_c, 0.0,
        0.0, 0.0, 0.0, 1.0,
    );
    let z_c = cos(z_angle);
    let z_s = sin(z_angle);
    let z_rotation_matrix = mat4x4f(
        z_c, z_s, 0.0, 0.0,
        -z_s, z_c, 0.0, 0.0,
        0.0, 0.0, 1.0, 0.0,
        0.0, 0.0, 0.0, 1.0,
    );
    let x_c = cos(x_angle);
    let x_s = sin(x_angle);
    let x_rotation_matrix = mat4x4f(
        1.0, 0.0, 0.0, 0.0,
        0.0, x_c, x_s, 0.0,
        0.0, -x_s, x_c, 0.0,
        0.0, 0.0, 0.0, 1.0,
    );

    return translation_matrix * z_rotation_matrix * y_rotation_matrix * x_rotation_matrix * scale_matrix * vec4f(position, 1.0);
}
