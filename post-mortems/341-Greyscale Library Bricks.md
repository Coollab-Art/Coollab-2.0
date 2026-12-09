# Greyscale Library Bricks

*2026 December 9*

Step 3 of the library review wrote the composition philosophy decided with the user (`guidelines/library.md`) into the shipped Bricks: patterns, noises and gradients greyscale, coverage an `Opacity`, colour from a Color Ramp or a Combine Color. The decisions below were made while planning it and while running into what the Brick format could not yet say.

## Alternatives considered

**Checkerboard greyscale, vs a colour and transparency.** Checkerboard had one `color` input over transparent squares, so a two-colour board needed a second node, and every pattern would grow its own colour inputs. It is now 1 and 0, a `Percentage`, coloured by a Color Ramp: one pattern for every palette. It stays the default function of Color and Position2D inputs, now black and white. The one test that relied on its colour input, `colors_mixed_toward_transparent`, takes Mix Colors' `b` instead and still checks the same thing, its reference unchanged.

**Color Gradient renamed Color Ramp, and the built-in view renamed Color Plot.** "Gradient" became a family of the menu (Linear, Radial, Angular Gradient), so the node mapping a number to colours took Blender's name, its old name a keyword. The built-in that draws a function of a number to a colour to look at it was already labelled "Color Ramp" (`view.color_ramp`): two nodes of one name in the menu. The view became Color Plot (`view.color_plot`), the colour twin of Plot. `HirColorRamp` and `DrawnBy` kept their "ramp" in the compiler, a ramp being how it is drawn.

**Combine Color fixed in OkLCh with single-value inputs, vs a space picked at runtime, vs function inputs.** Its three inputs are a space's axes, so a space picked at runtime would leave their labels and ranges meaningless (R/G/B against L/C/h); the user chose OkLCh only. Each is a single `Percentage` (chroma a fraction of Oklab's practical maximum 0.37, hue a fraction of a turn), lifted when a noise is wired into it: a function input would have no default value to show while unwired.

**Edges comparing at a pixel plus a distance, vs a distance defaulting to a pixel.** The plan wanted a `Length` defaulting to about a pixel (`footprint()`), but a slot's default is a constant: 0.004 missed the edges of a Checkerboard at the test's resolution, a pixel there being 0.016. The step is `footprint() + distance()`, `distance` defaulting to 0, on a linear scale (a log scale has no 0), and the bounds grow by both.

**Fractalize of a `Percentage` only, vs generic over `T: Interpolable` as planned.** A function input returning a generic parameter is not read: `returns: "T"` is "no ValueType" (`DeclaredValue` holds a leaf, no `TypeArgument`). The plan said to stop rather than work around the format. Making the format generic there means binding `T` from what is wired into a function input, a design of its own, so Fractalize shipped for greyscale, which is what noises are, with a `TODO(Bricks)` in its file; going generic later changes its declaration only.

**A running mix for Fractalize Colors, vs the weighted-mean accumulator in `coollab::mix` the plan called for.** The accumulator (`mean_start`, `mean_add`, `mean_of`, generated per encoding) was to give an exact circular mean of a periodic axis. With Fractalize greyscale, its only user is Fractalize Colors, whose running `mix_values(mean, copy, weight / total_weight)` is the exact weighted mean on every linear axis - all of Oklab, its default space, and of both sRGBs - and only approximates OkLCh's hue. The module waits for a reader that needs the exact mean, a `TODO(Library)` in Fractalize Colors marking it.

**Mask not shipped, vs as planned.** Mask was to be generic over `T: ColorOrRadiance`, passing a colour through in whatever space it arrives in. A Brick's generic reads `T` as a Color (`GenericBound::unbound_value_type`), and `verify_any_colour` (`slots/src/signature/verify.rs`) requires such an input be declared a `Radiance` with colour encodings part by part, so no Brick can declare it. Stopped, as the plan said; `Mask(image, Edges(image))` waits for it.

**No Crossfade Brick.** Mix Colors already plays the transition roles, mixing two premultiplied colours in the space its `ColorSpace` input picks, and is found by "crossfade": a Crossfade would be the same node under another name.

**A function's returned colour naming a space input, fixed, vs a format limitation.** Fractalize Colors' image input and output return a colour in the space `space` picks. The Brick graph read the runtime space from the slot's own encoding only, never from what its function returns, so `coollab::mix` found no `mix_space`. That was a bug, not a design: `DeclaredType::declared_encoding` gives a function's returned encoding, and both the inputs read in a space and the output computed in one go through it.
