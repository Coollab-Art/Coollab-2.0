// What differs from 2D to 3D, in 3D: `coollab::dimension` imported by code placed in 3D. Its 2D
// twin, `2d.wgsl`, declares the same names.

/// The dimension of the code importing it: 2 or 3.
const DIMENSION: u32 = 3u;

/// `v` in the dimension: itself in 3D.
fn from_xyz(v: vec3<f32>) -> Vector {
    return v;
}

/// `v` turned a quarter turn counterclockwise, around the z axis in 3D.
fn perpendicular(v: Vector) -> Vector {
    return Vector(-v.y, v.x, 0.0);
}

/// The largest component of `v`: of a `size`, the diameter of the sphere a Disk collides as.
fn largest_side(v: Vector) -> f32 {
    return max(max(v.x, v.y), v.z);
}

/// The smallest component of `v`.
fn smallest_side(v: Vector) -> f32 {
    return min(min(v.x, v.y), v.z);
}
