/// A word every bit of which each of `a`, `b`, `c` and `d` moves: the same wherever it is called
/// with them, on every GPU, drawing from no random state. pcg4d (Jarzynski and Olano, Hash
/// Functions for GPU Rendering, 2020). What a particle system seeds each random state with.
fn random_mix(a: u32, b: u32, c: u32, d: u32) -> u32 {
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
