import coollab::angle::TAU;
import coollab::dimension::{DIMENSION, from_xyz};

// Random numbers. A particle rule draws from its random state, a `ptr<function, u32>` it takes as
// a parameter playing `rng` - seeded by its system before each call, apart for each particle,
// output and step - and passes on to the helpers drawing for it. Integer arithmetic (a PCG) turned
// into a float by a product by a power of two, so it draws alike on every GPU. See
// `280-Particle Random Draws.md`.

/// The next number of the random state `rng`, in [0, 1).
fn random(rng: ptr<function, u32>) -> f32 {
    *rng = *rng * 747796405u + 2891336453u;
    let state = *rng;
    let word = ((state >> ((state >> 28u) + 4u)) ^ state) * 277803737u;
    return f32(((word >> 22u) ^ word) >> 8u) * (1.0 / 16777216.0);
}

/// `x` rounded up or down at random, so that it averages to `x`; 0 for a negative `x`.
/// `random_round(rng, rate() * dt)`, `dt` a parameter playing `frame_delta`, emits `rate` per
/// second, whatever the frame rate.
fn random_round(rng: ptr<function, u32>, x: f32) -> u32 {
    return u32(floor(max(x, 0.0) + random(rng)));
}

/// A unit vector, uniformly over the circle (the sphere in 3D).
fn random_direction(rng: ptr<function, u32>) -> Direction {
    if DIMENSION == 2u {
        let angle = TAU * random(rng);
        return from_xyz(vec3<f32>(cos(angle), sin(angle), 0.0));
    }
    let z = 1.0 - 2.0 * random(rng);
    let angle = TAU * random(rng);
    let radius = sqrt(max(0.0, 1.0 - z * z));
    return from_xyz(vec3<f32>(radius * cos(angle), radius * sin(angle), z));
}

/// A point uniformly inside the unit disk (the unit ball in 3D).
fn random_in_ball(rng: ptr<function, u32>) -> Vector {
    let draw = random(rng);
    var distance = sqrt(draw);
    if DIMENSION == 3u {
        distance = pow(draw, 1.0 / 3.0);
    }
    return distance * random_direction(rng);
}

/// A point uniformly inside the square from -1 to 1 (the cube in 3D).
fn random_in_box(rng: ptr<function, u32>) -> Vector {
    let x = random(rng);
    let y = random(rng);
    var z = 0.0;
    if DIMENSION == 3u {
        z = random(rng);
    }
    return 2.0 * from_xyz(vec3<f32>(x, y, z)) - 1.0;
}

/// The unit vector `direction` scattered by about `spread`, from 0 (along it) to 1 (over the
/// whole half-circle facing it, the half-sphere in 3D).
fn random_in_cone(rng: ptr<function, u32>, direction: Direction, spread: f32) -> Direction {
    let scattered = direction + spread * random_in_ball(rng);
    return select(direction, normalize(scattered), length(scattered) > 1e-6);
}

/// A word every bit of which each of `a`, `b`, `c` and `d` moves: the same wherever it is called
/// with them, on every GPU, drawing from no random state. pcg4d (Jarzynski and Olano, Hash
/// Functions for GPU Rendering, 2020).
fn hash(a: u32, b: u32, c: u32, d: u32) -> u32 {
    var mixed = vec4<u32>(a, b, c, d) * 1664525u + 1013904223u;
    mixed.x += mixed.y * mixed.w;
    mixed.y += mixed.z * mixed.x;
    mixed.z += mixed.x * mixed.y;
    mixed.w += mixed.y * mixed.z;
    mixed ^= mixed >> vec4<u32>(16u);
    mixed.x += mixed.y * mixed.w;
    mixed.y += mixed.z * mixed.x;
    mixed.z += mixed.x * mixed.y;
    mixed.w += mixed.y * mixed.z;
    return mixed.x ^ mixed.y ^ mixed.z ^ mixed.w;
}

/// The `draw`th number in [0, 1) `a` and `b` pick, as `random` turns a word into one.
fn hashed_unit(a: u32, b: u32, draw: u32) -> f32 {
    return f32(hash(a, b, draw, 0u) >> 8u) * (1.0 / 16777216.0);
}

/// A unit vector `a` and `b` alone pick, uniformly over the circle (the sphere in 3D).
fn hashed_direction(a: u32, b: u32) -> Direction {
    if DIMENSION == 2u {
        let angle = TAU * hashed_unit(a, b, 0u);
        return from_xyz(vec3<f32>(cos(angle), sin(angle), 0.0));
    }
    let z = 1.0 - 2.0 * hashed_unit(a, b, 0u);
    let angle = TAU * hashed_unit(a, b, 1u);
    let radius = sqrt(max(0.0, 1.0 - z * z));
    return from_xyz(vec3<f32>(radius * cos(angle), radius * sin(angle), z));
}
