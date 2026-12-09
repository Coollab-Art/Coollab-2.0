What Coollab ships in its [[Library]] (`src/apps/editor/res/Library`): only entries Coollab authors, each a small composable building block (`338-Shipped Library.md`).

## To review with Javelfraise

- `Time Trail.fs` has no default `amount`, and drops alpha.
- `Vector Field From Edges.fs` and `Vector Field Visualization.fs` are an analyzer (an image to a direction field packed in red and green, for `Image Flow`'s and `Fluid Simulation 2D`'s `flowImage`) and a renderer of such a field, filed with the images only because [[ISF]] has no other type. Convert them to a typed field (`Position2D -> Direction2D`), as [[Brick]]s?
