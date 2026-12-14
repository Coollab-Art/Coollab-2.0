// A plane tiled by hexagons.

/// After The Art of Code's "Hexagonal Tiling Explained" (https://www.youtube.com/watch?v=VmrIDyYiJBA).
/// The centre of the hexagon `p` falls in, in a grid of hexagons 1 wide from a flat side to the
/// opposite one, a flat side facing right, one centred on the origin: the nearer of the centres of
/// two rectangular grids, the second shifted by half a cell.
fn hexagon_center(p: vec2f) -> vec2f {
    let cell = vec2f(1.0, 1.7320508);
    let first = round(p / cell) * cell;
    let second = (floor(p / cell) + 0.5) * cell;
    if dot(p - first, p - first) < dot(p - second, p - second) {
        return first;
    }
    return second;
}
