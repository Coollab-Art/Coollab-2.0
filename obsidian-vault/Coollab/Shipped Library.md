What Coollab ships in its [[Library]] (`src/apps/editor/res/Library`): only entries Coollab authors, each a small composable building block (`338-Shipped Library.md`).

## To review with Javelfraise

- `Time Trail.fs` has no default `amount`, and drops alpha.
- `Vector Field From Edges.fs` and `Vector Field Visualization.fs` are an analyzer (an image to a direction field packed in red and green, for `Image Flow`'s and `Fluid Simulation 2D`'s `flowImage`) and a renderer of such a field, filed with the images only because [[ISF]] has no other type. Convert them to a typed field (`Position2D -> Direction2D`), as [[Brick]]s?

## Waiting on the Brick format (`341-Greyscale Library Bricks.md`)

- Fractalize generic over `T: Interpolable` (vectors, directions, angles): a function input or output returning a generic parameter (`returns: "T"`) is read as no ValueType, since `DeclaredValue` holds a leaf, not a `TypeArgument`. Needs `T` bound from what is wired into a function input. It ships greyscale meanwhile.
- A weighted mean generated in `builtin::mix` beside `mix_values`, per encoding and for a space picked at runtime: `mean_start()`, `mean_add(mean, value, weight)`, `mean_of(mean)` (WGSL has no array of runtime length), axis by axis - linear axes summed premultiplied, a periodic axis the angle of the weighted sum of unit vectors, an axis undefined where another is near 0 (a grey's hue) weighted by it, Direction the normalised sum, Rotation3D the same on quaternions aligned to the first. Unit tests: 350° and 10° average to 0°, a grey added to a red keeps red's hue, the runtime-space mean equals the module's. Its first reader: Fractalize Colors in OkLCh, and a generic Fractalize.
- The blend modes generic over `T: ColorOrRadiance`, blending HDR `Radiance` too: a generic slot is read in the encoding its binding brings and refuses a declared `space` or `alpha` (`slots::DeclaredType::bound`), while a blend mode needs one known encoding (premultiplied, linear). Needs a generic slot to declare the encoding its code reads, its ValueType still the binding's; `space` applies to a `Color` only, `Radiance` having none. They ship for `Color` only meanwhile (`361-Grouped Blend and Transition.md`).
- Duration for Init Lifetime and Frequency for the rate of Spawn at Rate and Spray (`TODO(Library)` in their files).

## Friction

- Coollab 1's Join N Times has no [[Brick]] equivalent: it repeated a shape whose parameters read the loop's index, and a Brick takes a single distance with no index to vary. Needs a loop over an index feeding a function input (a Repeat taking `Integer -> SignedDistance`)?
- A [[Brick]] has one plain output (`brick/graph.rs`: "a Brick of N outputs playing no simulation role" is unsupported), so Split Color, the inverse of Combine Color, shipped as Color Component, one component picked by an Enum: getting all four takes four UiNodes. Several plain outputs, each a function the graph calls?
- A [[Brick]] cannot read the render size, so Vignetting is a circle instead of an ellipse fitting the image (`TODO(Library)` in it).
- A function input with no default function fails to compile while unwired, and `widget: "value"` is refused on one, so a Brick cannot take an optional field: Displacement Map takes its field as a `Displacement2D` value picker defaulting to a Heightmap to Displacement of a Simplex Noise, lifted, to have something to place. A default function per function type (a zero field), or a constant default lifted into a function?
- The dimension-generic Bricks (Scale, Tiling, Repeat, Liquid Warp, Symmetry) are compiled alone in 2D only by `every_shipped_node_compiles_when_placed_alone`: nothing checks them in 3D, where Scale's old `Size2D` failed unseen. Compile every entry following the dimension in both, as `every_shipped_particle_rule_compiles_in_both_dimensions` does for rules?
- An entry's id is its file's name by default, unique in its package whatever its folder, so entries of different worlds sharing a natural name collide: the colour Difference blend could not be `Difference`, the shape boolean's, and the colour Add, Subtract, Multiply and Divide took files named `Multiply Blend` declaring `name: "Multiply"` to leave the plain ids to the planned number blends. Every future collision needs the same trick. Ids namespaced by world, or the name declared and the id derived from it plus the world?
- One library file that fails to load (an untracked WIP Brick) fails all four shipped-library tests in the editor (`every_shipped_node_compiles_when_placed_alone` and its siblings), which then check nothing else: the tests read the whole folder or fail. Report the broken file and keep checking the rest?
- `Oscillators/Line` repeats `Curves/Curve to Shape`'s segment distance (`segment`, after Inigo Quilez) and its sampling loop: the two differ only by the argument's span (0..1 against -1..1) and Line's height. A shared module (`coollab::sdf`?) for the segment distance, or Line dropped for Function to Curve -> Curve to Shape? Its id "Line" is a generic one held forever once a release ships it (raised with the user, `365-Audio Levels.md`).

## The import of Coollab 1's nodes

- Coollab 1's nodes count as Coollab's own, those drawing on others' work included (Inigo Quilez's distance functions, Shadertoy-inspired distortions): they ship rewritten as [[Brick]]s to v2's rules, each crediting in a comment the work it drew on (`guidelines/library.md`).
