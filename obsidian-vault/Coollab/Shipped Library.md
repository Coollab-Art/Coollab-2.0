What Coollab ships in its [[Library]] (`src/apps/editor/res/Library`): only entries Coollab authors, each a small composable building block (`338-Shipped Library.md`).

## To review with Javelfraise

- `Time Trail.fs` has no default `amount`, and drops alpha.
- `Vector Field From Edges.fs` and `Vector Field Visualization.fs` are an analyzer (an image to a direction field packed in red and green, for `Image Flow`'s and `Fluid Simulation 2D`'s `flowImage`) and a renderer of such a field, filed with the images only because [[ISF]] has no other type. Convert them to a typed field (`Position2D -> Direction2D`), as [[Brick]]s?

## Waiting on the Brick format (`341-Greyscale Library Bricks.md`)

- Mask, `mix_values(transparent, color, mask)` with an `Opacity` mask, generic over `T: ColorOrRadiance` so a colour passes through in whatever space it arrives in: no Brick can declare a `ColorOrRadiance` generic yet. A Brick's generic reads `T` as a Color (`GenericBound::unbound_value_type`), and `verify_any_colour` (`slots/src/signature/verify.rs`) wants such an input declared a `Radiance` with colour encodings part by part. Then coloured edges are `Mask(image, Edges(image))`, with a snapshot test. See [[Masking]].
- Fractalize generic over `T: Interpolable` (vectors, directions, angles): a function input or output returning a generic parameter (`returns: "T"`) is read as no ValueType, since `DeclaredValue` holds a leaf, not a `TypeArgument`. Needs `T` bound from what is wired into a function input. It ships greyscale meanwhile.
- A weighted mean generated in `coollab::mix` beside `mix_values`, per encoding and for a space picked at runtime: `mean_start()`, `mean_add(mean, value, weight)`, `mean_of(mean)` (WGSL has no array of runtime length), axis by axis - linear axes summed premultiplied, a periodic axis the angle of the weighted sum of unit vectors, an axis undefined where another is near 0 (a grey's hue) weighted by it, Direction the normalised sum, Rotation3D the same on quaternions aligned to the first. Unit tests: 350° and 10° average to 0°, a grey added to a red keeps red's hue, the runtime-space mean equals the module's. Its first reader: Fractalize Colors in OkLCh, and a generic Fractalize.
- Duration for Init Lifetime and Frequency for the rate of Spawn at Rate and Spray (`TODO(Library)` in their files).
