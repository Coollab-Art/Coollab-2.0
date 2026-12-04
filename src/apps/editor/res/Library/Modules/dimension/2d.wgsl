// What differs from 2D to 3D, in 2D: `coollab::dimension` imported by code placed in 2D. Its 3D
// twin, `3d.wgsl`, declares the same names.

/// The dimension of the code importing it: 2 or 3.
const DIMENSION: u32 = 2u;

/// `v` in the dimension: its x and y in 2D.
fn from_xyz(v: vec3<f32>) -> Vector {
    return v.xy;
}

/// `v` turned a quarter turn counterclockwise, around the z axis in 3D.
fn perpendicular(v: Vector) -> Vector {
    return Vector(-v.y, v.x);
}

/// The largest component of `v`: of a `size`, the diameter of the circle a Disk collides as.
fn largest_side(v: Vector) -> f32 {
    return max(v.x, v.y);
}

/// The smallest component of `v`.
fn smallest_side(v: Vector) -> f32 {
    return min(v.x, v.y);
}
