struct VertexOutput {
    @builtin(position) clip_position: vec4f,
    @location(0) world_position: vec3f,
    @location(1) normal: vec3f,
};

@fragment
fn main(in: VertexOutput) -> @location(0) vec4f {
    // BASIC BLINN PHONG

    // Hardcoded Material & Light Properties
    let object_color = vec3f(1.0, 1.0, 0.2); // Light yellow
    let light_pos    = vec3f(2.0, 4.0, -3.0);  // Light source position
    let view_pos     = vec3f(0.0, 0.0, 5.0);  // Camera/Eye position
    
    let ambient_strength  = 0.1;
    let shininess         = 32.0;

    // Derive Vectors
    let normal = normalize(in.normal); 
    
    let light_dir = normalize(light_pos - in.world_position);
    let view_dir  = normalize(view_pos - in.world_position);
    
    // Blinn-Phong Halfway Vector
    let halfway_dir = normalize(light_dir + view_dir);

    // Ambient Component
    let ambient = ambient_strength * object_color;

    // Diffuse Component (Lambertian)
    let diff = max(dot(normal, light_dir), 0.0);
    let diffuse = diff * object_color;

    // Specular Component (Blinn-Phong)
    let spec = pow(max(dot(normal, halfway_dir), 0.0), shininess);
    let specular = vec3f(spec); // White specular highlights

    // Combine parts into final color
    let final_color = ambient + diffuse + specular;
    
    return vec4f(final_color, 1.0);
}