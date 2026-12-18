# Bricks

A Brick is a node written as a small file of WGSL code: a shape, a pattern, an effect on an image, a colour, a curve, a rule of a particle system (see *Simulation roles*). Its file has the extension `.clbbrick`. Placed on the canvas, it is a node like any other: its inputs are pins (or sliders while nothing is wired into them), its output a pin. Under the hood, a Brick is not run on its own: its code is pasted into the shader of whatever reads it, so a chain of Bricks compiles into a single shader, and moving a slider never recompiles anything.

This page is the complete reference: it is meant to be enough, on its own, for a person or an LLM to write a Brick.

## The file

A Brick file is a Markdown-like file holding up to three fenced code blocks, in any order:

- a ` ```md ` block (optional): its description, shown to the user under its name. Write only what the name, the types and the inputs cannot say - a non-obvious behaviour, a unit, a tip on what to combine it with - and never a bullet per input: the user learns an input by moving it.
- a ` ```json5 ` block (required): what it declares - its inputs, its output, its id, name, categories and keywords.
- a ` ```wgsl ` block (required): its code.

Disk, the whole file:

````
```json5
{
    inputs: [
        {id: "center", type: "Position2D", default: [0, 0]},
        {id: "radius", type: "Length", default: 0.5, editing: {scale: "log"}},
    ],
    outputs: [{id: "main", type: {parameters: ["Position2D"], returns: "SignedDistance"}, role: "generator.output"}],
    keywords: ["circle", "dot"],
}
```

```wgsl
// After Inigo Quilez's "2D distance functions" (https://iquilezles.org/articles/distfunctions2d/).
fn main(p: vec2f) -> f32 {
    return length(p - center()) - radius();
}
```
````

The json5 block refuses keys it does not know, so a misspelt key is an error rather than silently ignored.

## The json5 block

| Key          | Required | What it is                                                                                         |
| ------------ | -------- | -------------------------------------------------------------------------------------------------- |
| `inputs`     | no       | The inputs, in the order the node shows them (see *Inputs*).                                       |
| `outputs`    | yes      | The outputs: one playing no simulation role (see *Outputs*), and any number playing one (see *Simulation roles*). |
| `attributes` | no       | For a Brick playing simulation roles: what it keeps of each particle besides its roles (see *Simulation roles*). |
| `id`         | no       | What references name it by in its package, `"Disk"` for `coollab::Disk`: by default its file's name without the extension. Declare it to keep every reference to it working once its file is renamed or moved. Two entries of one id in one library are both refused. |
| `name`       | no       | What the menus show it as: by default its file's name without the extension.                     |
| `categories` | no       | Where the menu files it, in a tab that has categories (Images): one of Patterns, Noise, Gradients, Color, Transform, Blur, Stylize, Feedback - `["Transform"]`. |
| `keywords`   | no       | Words a user would search it by instead of its name: "circle" for Disk. None when there is no natural synonym. |

## Types

A type is written one of two ways:

- **a single value**: its ValueType, `"Length"`, `"Color"`, `"Position2D"`.
- **a function**: its parameters' types and what it returns, `{parameters: ["Position2D"], returns: "SignedDistance"}`. A parameter has no name: the code names its arguments as it likes. An image is a function of a position returning a colour, a shape one returning a signed distance.

A colour, an angle, a 2D rotation or a 3D direction also says how its code holds it - its encoding, declared with `space`, `alpha`, `unit` and `frame` (see *Inputs*). For a single value they sit beside its `type`; for a function, on what it returns: `returns: {type: "Color", space: "linear_srgb", alpha: "Premultiplied"}`. A colour declaring an `alpha` has one; a colour declaring none is opaque.

## Inputs

Each input is an object:

| Key           | What it is                                                                                                                                             |
| ------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `id`          | Its name in the code, in snake_case: `radius`. Required.                                                                                               |
| `type`        | Its type (see *Types*): `"Length"`, or a function, `{parameters: ["Position2D"], returns: "SignedDistance"}`. Required.       |
| `role`        | The archetype part it plays, `"modifier.input"`: what it is to the node, which decides what can be wired into it (see *Roles*); or a part of the clock it reads, `"current_time"` (see *Default functions*). |
| `label`       | What the node shows; when absent, the word of the archetype part it plays ("From", "Over"; nothing for a node's one main input), else derived from the id (`radius` shows "Radius"). |
| `description` | A tooltip.                                                                                                                                             |
| `widget`      | What it shows while nothing is wired into it: `"function"`, a picker of the function it places, or `"value"`, its type's widget (a slider, a colour picker). Absent, its type and role choose (see *Default functions*). |
| `default`     | Read as its widget says. Under a value widget: its value while nothing is wired and the user set none (`0.5`, `[0, 0]`, `{r: 1, g: 1, b: 1, a: 1}`). Under a picker: the function it places while nothing is wired, named with its package, `"coollab::Disk"` - often absent, the picker then placing its type's (see *Default functions*). |
| `domain`      | The range of values it takes.                                                                                                                          |
| `bounds`      | For an image input (a function of a `Position2D`): how far from the point it is computed at the code reads it, `{dilate: "{your_input} + {footprint}"}`, `"same"` or `"unbounded"` (see *Reading an image elsewhere: bounds*). |
| `editing`     | How its slider edits it. A time's (`Duration`, `TimePoint`) numbers are in seconds, as its `default` is, and it declares no `precision`: its text shows its units (`13m 41s`), with no decimals to set. |
| `space`       | For a colour: the colour space the code reads it in, `"linear_srgb"`, `"srgb"`, `"oklab"` or `"oklch"` (lightness, chroma, and hue in degrees), spelled as the options of a `ColorSpace` input. Required for a colour. Or the space a `ColorSpace` input picks, `{input: "space"}` (see *A colour space picked by an input*). |
| `alpha`       | For a colour with alpha: `"Straight"` or `"Premultiplied"`. Absent, the colour is opaque.                                                              |
| `unit`        | For an angle or a 2D rotation: `"Radians"`, `"Degrees"` or `"Turns"`. Required for one.                                                               |
| `frame`       | For a 3D direction: the frame the code reads it in, `"World"` or `"Tangent"`. Required for one.                                                       |

Whatever the space, alpha, unit or frame the code asks for, the value is converted to it before the code reads it: a Brick reading `alpha: "Straight"` gets a straight colour even when what is wired into it computes a premultiplied one.

### A colour space picked by an input

An input of type `ColorSpace` (`{id: "space", type: "ColorSpace", default: "oklab"}`) is an Enum whose options are the colour spaces - `linear_srgb`, `srgb`, `oklab`, `oklch`, in that order, shown to the user as "Linear sRGB", "sRGB", "Oklab" and "OkLCh" - and lists no `options` of its own. A colour slot naming it, `space: {input: "space"}`, is read in the space it picks, and an output naming it is computed in it - so is the colour a function returns (`returns: {type: "Color", space: {input: "space"}, alpha: "Premultiplied"}`, as in Fractalize Colors): the code reads and returns its colours in whatever space the user picks, converted as the space changes, without recompiling. The output stays in that space, converted only where something reads it in another. Such a colour is held premultiplied or opaque, never `"Straight"`. A KeyframeTable of colours names it too (`type: "KeyframeTable<Color>", space: {input: "space"}`), each key read in the space picked. `builtin::mix` mixes in the space the output is computed in. Mix Colors and Color Ramp mix in the space their `Color Space` input picks.

### Reading an input

The code reads an input by calling it by its id:

- a value input is read with `x()`: `radius()`. Changing it from its slider never recompiles.
- a function input is read at a point with `x(p)`: `shape(p)`, `image(p)`. It can be read at any point, as many times as needed - blurring an image reads it at several points.

There is no global to declare: the call is all it takes.

### Function inputs

An input whose type is a function (`{parameters: ["Position2D"], returns: {type: "Color", space: "linear_srgb", alpha: "Premultiplied"}}`, an image) takes whatever computes it, spliced into this Brick's code: another Brick's output, a single value (a colour plugged into an image input reads as that colour everywhere), or an image, read at each point between its pixels. Left unplugged, it takes the default function of its role, else of its type (a Checkerboard for the image an effect works on, Transparent for any other image, a Disk for a shape, a Sine for a curve of a `Number`). Declare one when the code reads it at points of its own choosing - several copies of a shape, a blur. When it only ever reads it at the point it is computed at, declare a single value with a role instead (see *Roles*): the Brick is simpler, and works on single values too.

### Reading an image elsewhere: bounds

What is wired into an image input is sometimes stored in memory first, as pixels (see *Function inputs in a rule*), or because your code reads it so many times that computing it once per pixel is cheaper, which covers only part of the scene. So a Brick reading an image input anywhere but at the point it is computed at says how far, with `bounds`, and the stored image covers that much more around the visible frame:

- `bounds: {dilate: "{your_input} + {footprint}"}`: at most that far, in the unit of every 2D length (1 = half the image's height). It is a math expression, as a node's expression is written, of the Brick's inputs holding one number - a Number, an Integer - by their ids in braces, and of `{footprint}` (see *The footprint*): `"{radius} * 2 + {footprint}"`. An animated input regrows what is covered each frame, without a recompile. An expression that does not parse, or names anything else, is an error when the Brick loads.
- `bounds: "unbounded"`: anywhere - a copy turned around the middle, a point drawn at random. What is stored then may not cover what the code reads, and a warning says so whenever a stored image is read this way.
- `bounds: "same"`: only at the point, as you vouch: what your code computes from the point is the point after all, which Coollab takes your word for. A plain read, `image(p)` with the point it is given or a helper given it unchanged, needs no `bounds` at all.

Reading an image input elsewhere without declaring its `bounds` is an error when the Brick loads, naming the input and the function calling it. Anything computed from the point counts as elsewhere: `image(p + offset)`, `image(rotate(p, a))`, `image(p * 2.0)`, even when the offset is zero.

Past the part of the scene it covers, an image is what its producer says: an image file's `outside` input picks transparent (the default), mirrored, repeated, or its edge stretched.

## Outputs

Each output is declared, since WGSL cannot say what an `f32` stands for (a `SignedDistance`? a `Number`?) nor how a colour is encoded:

| Key     | What it is                                                                                                                                       |
| ------- | ------------------------------------------------------------------------------------------------------------------------------------------------ |
| `id`    | The name of the WGSL function computing it. `main` by convention for a single output. Required.                                                 |
| `type`  | Its type (see *Types*): a function, `{parameters: ["Position2D"], returns: "SignedDistance"}`, or a single value, `"Color"`. Required. |
| `role`  | The archetype part it plays, an output's: `"generator.output"`, `"modifier.output"`, `"blend.output"`. Its Brick declares a whole archetype (see *Roles*). |
| `label` | What the node shows; when absent, nothing for a node's one main output, else derived from the id.                                               |
| `space`, `alpha`, `unit`, `frame`    | For a single value: the encoding its code returns it in, as an input declares it. A function's goes on what it `returns`.            |

Its function's signature is its type: one argument per parameter, in order and named as the code likes, returning the value - `fn main(p: vec2f) -> f32` for the Disk above, `fn main() -> vec4f` for a single colour. It is checked against the declaration when the file is read: a missing argument, one of another type, or another return type is an error on its line. Every other function in the wgsl block is the file's own helper, never an output.

The WGSL type of each ValueType (for inputs and outputs alike):

| ValueType                                                                  | WGSL                       |
| -------------------------------------------------------------------------- | -------------------------- |
| `Number`, `Length`, `SignedDistance`, `Percentage`, `SignedPercentage`, `Opacity`, `Angle`, `Rotation2D` | `f32` |
| `Integer`                                                                  | `i32`                      |
| `Bool`                                                                     | `u32`                      |
| `Position2D`, `Displacement2D`, `Direction2D`, `Size2D`, `Vector2`         | `vec2f`                    |
| `Position3D`, `Displacement3D`, `Direction3D`, `Vector3`                   | `vec3f`                    |
| `Color` with alpha, `Vector4`, `Rotation3D` (a unit quaternion)            | `vec4f`                    |
| `Color` without alpha (opaque)                                             | `vec4f`, its alpha ignored |

A `Percentage` (or `SignedPercentage`) is a percentage of a range: your code reads it, and your `default` is written, as a fraction - `0.9` for the 90% the node shows. It is not bounded: 1.2 (120%) reaches your code as it is. If a value past the range would break your code, declare a `domain` on the input (`domain: [0, 1]`) rather than clamping in code: a value set past it is brought into it with a warning, and a wire into it clamps by default, a choice the user sees and can change.

An `Opacity` is how present something is, from 0 (absent) to 1 (fully there), shown in percent too: what Soft Shape gives, and a particle's opacity. Read where a colour is read, it is white at that alpha, so an opacity wired into an image draws a white mask; read as a number, it is that number.

## 2D and 3D: one Brick for both

A type may name a ValueType without its dimension - `Position`, `Displacement`, `Direction`, `Vector`, `Rotation` - in an input, an output, a parameter or what a function returns, and the code names the WGSL type of the same name: Translate is

```wgsl
fn main() -> Position {
    return point() - offset();
}
```

its `point` a `"Position"` and its `offset` a `"Displacement"`. The Brick then works in 2D and in 3D alike: a node graph places it in the dimension of what is wired into it - a `Position3D` into Translate's point makes it 3D - and in 2D while nothing is; a particle scene in its own. Wiring a 2D value into one of its inputs and a 3D one into another is an error naming both. In 2D, `Position`, `Displacement`, `Direction` and `Vector` are `vec2f` and `Rotation` an angle, `f32`; in 3D, `vec3f`, and `Rotation` a unit quaternion, `vec4f`.

A default is written in 2D or in 3D: a 2D one gets a z of 0 in 3D, a 3D one loses its z in 2D. A value set on such an input is kept whole, so switching its node from 3D to 2D and back loses none of it. A `"Direction"` declares the frame a 3D one is read in (`frame: "World"`), which a 2D one ignores.

Where the two dimensions want different values - "up" is y in 2D but z in 3D, which is right-handed with Z up - write it once per dimension, an object of the keys `2d` and `3d`: Gravity pulls `default: {"2d": [0, -1], "3d": [0, 0, -1]}`. A `label`, a `description`, an `identity`, a `domain` and an `editing` may be written per dimension too, on an input whose type follows the dimension, and so may an output's `label`; an object naming only one of the two is an error, and so is a default function written per dimension, or a default that is a value in one dimension and a function in the other. In 2D a unit is half the image's height, in 3D a meter (see *Lengths and positions*).

What the code does differently in each dimension comes from `coollab::dimension` (see [Modules](Modules.md)): `DIMENSION` (2 or 3), `from_xyz(v)` (a `vec3f` in the dimension: its x and y in 2D), `perpendicular(v)` (turned a quarter turn about z), `largest_side(v)` and `smallest_side(v)`.

## Roles

A role says what an input or the output is to the node, by the archetype part it plays:

| Role                                   | What it is                                                                    |
| -------------------------------------- | ----------------------------------------------------------------------------- |
| `generator.output`                     | What a generator makes out of nothing: Disk's shape, Checkerboard's image.    |
| `modifier.input`, `modifier.output`    | What a modifier works on, and what it gives: Outline's shape, Invert Color's colour, Rotate's point - of any types, so a renderer (Soft Shape, a shape into its coverage) and an analyzer are modifiers too. |
| `blend.over`, `blend.under`, `blend.output` | The two things a blend mixes, and the mix: Screen.                       |
| `blend.opacity`                        | How much of its over a blend lays over its under, which a blend may declare and none needs: what a Switcher layer shows as its opacity. |
| `transition.from`, `transition.to`, `transition.progress`, `transition.output` | What a transition goes from and to, how far along it is, and what it shows: Mix Colors. |
| `sink.input`                           | What a sink sends out.                                                        |

A Brick must declare every role of one of these archetypes - a generator's output, a modifier's input and output, ... - or it does not load: its archetype is what the menu files it by. Whether a modifier lands under Modifiers, Renderers or Analyzers follows from its types: a non-image into an image (a shape into a colour or an opacity) renders, an image into a non-image analyzes, anything else modifies. A Brick playing simulation roles needs none (see *Simulation roles*). The roles `renderer.input`, `renderer.output` and `analyzer.input` of older Bricks still load, read as `modifier.input` and `modifier.output`, with a warning to rename them.

A role input is the heart of most Bricks, and is declared as **a single value**: Invert Color reads one `Color`, Outline one `SignedDistance`, Rotate one `Position2D`. Its code reads it with `x()`, never at a point - and yet anything computing it at each point can be wired into it, an image into Invert Color, a shape into Outline: the Brick then works on each of its values, and becomes a function itself (see *Wiring a function into a value input*). Written this way, one Brick works on a single colour, on an image, on a colour varying over time, alike.

### Wiring a function into a value input

A function wired into an input declaring a single value is applied by type, two ways:

- **Lifted**, into any input, when what the function computes fits the input: a noise of the position into a Disk's `radius`. Each of the Brick's values is then computed with the radius the noise gives at its point: a disk with a wobbly edge. Lifting is only over the point the Brick is computed at - its own parameters (a Disk's position), else those every lifted function shares: a function of anything else (a curve of a `Number` into a Disk's radius) is refused, and so are two inputs lifting functions of different parameters (a position and a time). Invert Color wired an image lifts it: it inverts each of its colours.
- **By the domain rule**, into a role input only, when the input's values fit the function's one parameter: a Disk wired into a Rotate's `point`. The Disk is then read at the point the Rotate computes, so the Rotate becomes the turned disk, a function of the position. A Brick takes at most one function by the domain rule.

When both fit, the function is lifted. Either way, the Brick's code is unchanged: `point()` and `shape()` still read one value. Two Rotates in a chain turn by the sum of their angles; each instance reads its own point.

A modifier computing a colour carries on the transparency of what is lifted into its `modifier.input`, when that input declares a single value without alpha - a `Color` without `alpha`, or any other type, as Color Ramp's `t`. Its code reads the colour straight, black where it is transparent, and its output takes that alpha, times its own where it declares one: Invert Color writes `return vec4f(1.0 - color().rgb, 1.0);`, and an image with a transparent background stays transparent there, through as many modifiers as are chained. A Brick declaring an alpha on its `modifier.input` (Mask), or reading it as a function (Fractalize Colors), handles transparency itself and carries nothing. Any other colour input read without alpha - a palette's keys, a `color` input without the role - loses the alpha of what is wired into it as the input declares, over black by default.

A function of the point is lifted into a **function input** too, when it does not fit that input as it is and the input takes no position of its own (a raymarcher's 3D `shape` reads a point its code chooses, so a 2D shape stays refused there): an image wired into a `color` declared `Number -> Color` is read at the point the Brick is computed at, whatever number its code calls `color(i)` with - the Brick then shows the image, read where it is. A function of anything besides the point (a `(Position2D, Number) -> Color`) is refused there, naming the type of the parameter nothing passes. A function input read at no point, a vertex shader's, refuses an image, offering to sample it.

### A Brick passed as a function

A Brick computing a single value is also a function of its inputs, to whatever reads a function: Sine, a `Number` of its `x`, is the curve `x -> sin(x)` to an input reading a function of a `Number`. Its output is wired as usual; the wire then reads "function", and the inputs taking the reader's arguments say "<- argument". Which inputs take them is the reader's to say, never by name - names are for users, renamed and translated: for each of the reader's parameters, the input playing its role, else the input taking its type best - of the same ValueType, then a subtype read as it is (an `Integer` into a `Number`), then a value converted as it is (a `Number` into a `Percentage`), then a subtype changing what it means (a `Number` read as a grey `Color`) - the Brick's main input (the one playing a `modifier.input` or another archetype input part) first among equals. So Mix Colors wired into a reader of `Number -> Color` is the gradient from `a` to `b`, its `t` the argument: a `Percentage` taking the number beats `a`, a colour reading it as a grey. Sine's `x` beats its `frequency`, both `Number`s, `x` being its main input. Every other input keeps its value or its wire. Wiring a value into an argument makes the Brick a single value again, and wiring it as a function is then refused, with the fix "unplug `t`": a button on the refused wire in the Inspector, and an item of the menu opening where such a wire is dropped. A pick or a default in that input never blocks it.

A graph scene is passed the same way, when its Inputs are read as code all the way to its Output (a Sine, then a Smoothstep): the Inputs matched to the reader's parameters, as a Brick's inputs are, are its arguments, as many as the reader passes. A graph scene has no main input: two of its Inputs fitting a parameter equally tie by the order of their labels, the first taking it. One read as data on its way (a particle system, a bake) cannot be, the refusal naming the node in the way.

## Simulation roles

An output may instead play a role of a simulation, `role: "force"`: a particle scene places the Brick as a rule, and calls each such output where its step calls that role. The roles:

| Role          | What it is                                                                         | Returns                                  |
| ------------- | ---------------------------------------------------------------------------------- | ---------------------------------------- |
| `emit_count`  | How many particles a spawner creates this step.                                    | its count, `u32`                         |
| `ended`       | Whether a spawner ended: it creates no more.                                       | `bool`                                   |
| `spawn`       | What a spawner gives each particle it creates.                                     | the members it writes                    |
| `init`        | What every particle gets at its birth.                                             | the members it writes                    |
| `interact`    | What a particle takes of one of its neighbours, summed over them all.             | a struct of numbers of its own           |
| `force`       | A push, summed over every force, then integrated.                                  | the force, `Displacement`                |
| `constraint`  | A correction of the integrated state. Never the velocity: the step derives it.     | the members it writes                    |
| `evolve`      | A change once the step moved the particles and derived their velocity.             | the members it writes                    |
| `kill`        | Whether a particle dies.                                                           | `bool`                                   |

Its `type` declares, by role, what its function reads and writes - the role implies each one's name in the code and its type, so a name is written only where it must differ:

- `parameters`: what it reads, each an argument of its function in order: a part of the particle (`{role: "position"}`, `velocity`, `color`, `opacity`, `rotation`, `age`, `lifetime`, `size`, `element_id`), a derived one (`normalized_age`, `base_size`, `scale`), its own attribute (`{attribute: "phase"}`), the random state it draws from (`{role: "rng"}`, a `ptr<function, u32>`), the neighbours' sum of an `interact` (`{id: "neighbors", role: "interact"}`, in a force or a constraint), or in an `interact`, the neighbour's (`{id: "other_position", role: "position", of: "other"}`). Two read the system rather than the particle: the duration of the step in seconds (`{id: "dt", role: "frame_delta"}`, an `f32`, a substep's when the system substeps, 0 while seeding a population from a Table), and the shape of its particles (`{id: "shape", role: "particle_shape"}`, a `u32` compared with `coollab::particle_shape::DISK` or `SQUARE`).
- `returns`: what it writes - one member, the value its function returns (`returns: {role: "velocity"}`), or several, a struct whose fields are named after them (`returns: {members: [{role: "position"}, {role: "velocity"}]}`). A member sets its value by default; `compose: "multiply"` or `compose: "add"` combines it with the other rules' writes. A force, a count or a verdict declares no `returns`: its role says it.

A colour or an angle declares its encoding beside its role (`{role: "color", space: "linear_srgb", alpha: "Straight"}`), converted from and into how the particle stores it around each call. Each role's options sit in an object named after it: `force: {min_rate_hz: 60}`, `constraint: {hard: true, iterations: 4, min_rate_hz: 60}`, `interact: {needs: {neighbors: {reach: {radius: "reach"}}}}` (or `{reach: "touching"}`). A hard constraint reading no neighbour also runs on the positions a step starts from, before the forces, for the position it returns alone, so a particle born outside it is put back without being thrown: it must give the same position run twice. A particle's vectors are named without their dimension (see *2D and 3D*), `Vector` in the code, so one rule works in a 2D and a 3D particle scene alike.

Random numbers come from the random state the output takes, passed on to each draw of `coollab::random`: `random(rng)`, `random_round(rng, x)` (`x` rounded up or down so that it averages to `x`: `random_round(rng, rate() * dt)` emits `rate` particles a second), `random_direction(rng)`, `random_in_ball(rng)`, `random_in_box(rng)`, `random_in_cone(rng, direction, spread)`, and without a state, `hash(a, b, c, d)`, `hashed_unit(a, b, draw)` and `hashed_direction(a, b)`. Each output of each placed Brick draws from a stream of its own, per particle and per step; a helper of the file drawing through the state it is passed continues the output's sequence.

Gravity, the whole file:

````
```json5
{
    inputs: [{id: "strength", type: "Number", default: 1}],
    outputs: [{role: "force"}],
}
```

```wgsl
fn force() -> Vector {
    var down = Vector();
    down.y = -strength();
    return down;
}
```
````

### Function inputs in a rule

A rule reads a function input as any Brick does, at points of its own choosing: Push by Image compares `image(q)` on both sides of the particle, Attractor to an SDF follows `shape(q)` down to its edge. What is wired into it decides how it is provided, the same code either way:

- **A function computed in a shader** (a shape, a noise, a chain of Bricks) is pasted into the rule's code, exact at every point.
- **Stored data** (an image file, an ISF's output) is read from its pixels, filtered between them, placed as Image pixels places them: its height spanning the scene from bottom to top, and past its edge what its producer says (transparent by default). A function only a fragment shader can compute (one calling `fwidth` or `dpdx`, or sampling a texture at its implicit level) is first baked into such an image, one texel per footprint, over the visible frame grown by the input's `bounds` (see *Reading an image elsewhere: bounds*): Push by Image declares `bounds: {dilate: "{reach}"}`, so particles near the edge still compare the image on both sides. One that nothing can bake is refused, the error naming what it calls.
- **Nothing wired**: its default function, placed as for any Brick (see *Default functions*).

A function wired into a value input of a rule is lifted, read at each particle's position: a noise into Gravity's `strength` makes it vary over the scene. Only functions of the position lift into a rule for now.

In a node graph, the same Brick is placed as a scene: an output computing one value a graph holds, of nothing or of the position, is a function there, in the dimension the graph places it in - a force a `Position -> Displacement` vector field, an `init` setting the position a `Position`. The others are no pin: an output whose role means nothing on a wire (`emit_count`, `ended`, `kill`, `spawn`, `interact`), and, for now, one reading anything but the position. A Brick none of whose outputs a graph wires is placed in particle scenes only.

## The footprint

`footprint()` is the size of the area one evaluation stands for, in the unit of every 2D length (1 = half the image's height) - always greater than 0. A function reads it to antialias an edge, pick a level of detail, or size a step: drawing a shape fades its edge over one footprint, and Attractor to an SDF measures the slope of its shape over one. In an image it is one pixel (`fwidth` of the position); in a particle system, `2 / 1024`: one pixel of an image 1024 pixels high, whatever the resolution the scene is rendered at, so a simulation behaves the same in the preview and in a 4K export. A Brick calls `footprint()` and `footprint_per_axis()` without importing them; a [module](Modules.md#the-package-builtin) imports them from `builtin::footprint`.

`antialiased_step(edge, x)` is `step(edge, x)` softened over one footprint: 0 below `edge`, 1 above it, a ramp one footprint wide between. It is what drawing a shape calls (`antialiased_step(0.0, -distance)`), and a Brick imports it from Coollab's own modules: `import builtin::antialias::antialiased_step;` ([Modules](Modules.md#the-package-builtin)). Unlike `smoothstep` over `fwidth`, it takes no derivative, so it works everywhere, a particle rule included.

## Lengths and positions: the scene frame

Every 2D length and position is in the scene frame: `y` goes from -1 at the bottom of the image to 1 at its top, and `x` as far as the image's aspect takes it, `(0, 0)` the middle. A length of 1 is therefore half the image's height, and a disk is round whatever the aspect. The position an image or a shape is computed at is in this frame too. In 3D, every length and position is in meters, right-handed, `Z` up: the 2D frame is the ground plane `z = 0` seen from above.

Each dimension has this one unit, so no Brick declares the unit it reads a length in: a file in a unit of its own (a 3D model in centimeters) is converted where it enters.

Your code can call the frame's functions, which every Brick sees, so a Brick of your own cannot name a function of its own like them: `scene_from_pixel(pixel, size)` and `pixel_from_scene(position, size)` (a pixel counted from the image's top-left corner, `y` down, `size` the image's in pixels), `pixels_per_scene_unit(size)`, `uv_from_scene(position, size)` and `scene_from_uv(uv, size)` (a texture's uv, `(0, 0)` at its top-left corner), `clip_from_scene(position, size)`, `clip_from_uv(uv)` and `uv_from_clip(clip)`, and `equirectangular_uv_from_direction(direction)` and `direction_from_equirectangular_uv(uv)` (an environment map around `Z`).

## Signed distances: shapes

A shape is a `Position2D -> SignedDistance`: at each point, the distance to its edge, **negative inside**, positive outside. That is why it is not a `Length`: a length is a size, a signed distance says inside or outside - they differ in meaning, not in range (a negative length is taken: a disk of negative radius, made to glow). Shapes combine with plain arithmetic: Outline, centred on the edge, is `abs(shape()) - thickness() / 2.0`.

## The conversions a Brick's output gets

A Brick's output can be wired into more than what its type says, and is converted the way a user expects:

- **A shape where a colour is read is drawn**: white inside, transparent outside, its edge antialiased over one pixel of the image it is drawn into (in a particle rule, a pixel of a frame 1024 pixels high, whatever the output's resolution). So Disk wired into the image output, or into Invert Color, just works.
- **An encoding is converted**: a colour computed in `Srgb` straight, read by an input declaring `Linear` premultiplied, is converted in the shader between the two.
- **A function where stored data is read is baked**: an ISF's image input its code reads as a raw texture (a `textureGather`), or the scene's image output, reads an image stored in memory, not a function. An ISF reading its image input through `IMG_PIXEL` and its kin reads the Brick as a function, composed into the ISF's shader. The Brick is then rendered into pixels stored at the render size, over the scene frame, before it is read.

Everything stays a function until something requires stored pixels: a chain of Bricks is one shader, rendered once.

A Brick computing a single value (a colour, a number) still plugs into a function input, as a value that is the same everywhere, and is shown filling the image when previewed - a number as a grey. To see a Brick computing a number as its curve, wire it into a Plot (a colour into a Color Plot). It plugs into an ISF's numbers and colours too, called where the ISF runs as a Brick's input calls it, but not into a number read on the CPU, such as one an ISF sizes one of its buffers with: no shader computes it there.

## Default functions

An input nothing is wired into shows a **picker** of the function it places, or its type's **value widget**. Its `widget` says which; absent, its type and role choose:

- a function input is a picker - it has no value to edit, so `widget: "value"` on one is an error;
- an input playing what an effect works on - a `modifier.input`, a blend's `over` and `under`, a transition's `from` and `to` - is a picker when a function stands in for its type: a `SignedDistance` (a Disk), a `Color` and a `Position2D` (a Checkerboard). So Outline, Invert Color and Rotate write nothing: a lone Rotate shows a turned checkerboard;
- every other input is a value widget: a subject no function stands in for (Sine's `Number` `x`), a parameter (a transition's `progress`), an input playing no role.

Write `widget: "value"` where an effect's subject reads better as a value to set: Mix Colors' two colours, and Normal's `under` (opaque black, so that the blend shows), are colours to pick while nothing is wired into them. Write `widget: "function"` for a picker on an input that would be a widget, an easing on a `Number`; it then names the function it places, since none stands in for a `Number`. An `Event` input takes `widget: "function"` the same way: Spawn Burst on Event's `burst` is a picker placing On First Frame (`default: "coollab::events.on_first_frame"`), so it bursts once at the start until another event is picked or wired in.

A picker places:

- the function its `default` names, in full - its **package**, then its **id** - as an import names a module: `default: "coollab::Disk"` for the Disk Coollab ships, `default: "user::Star"` for a Brick of your own library (the package `user`). A default naming no package (`"Disk"`), or a value under a picker, is an error;
- else its role's: a `modifier.input` image, a transition's `from` and a blend's `under` place `coollab::Checkerboard`, a transition's `to` and a blend's `over` `coollab::Radial Gradient`, so a transition or a blend placed alone shows two different images. Every format follows it: an ISF transition's two images, and a graph scene's image Inputs, too;
- else its type's, so most pickers write no `default`: a `Position2D -> SignedDistance` and a `SignedDistance` place `coollab::Disk`, a `Position2D -> Color` (an image) and a `Color` `coollab::Transparent` - an image playing no role is none of what the Brick works on (a mask, a flow), so it adds nothing until one is wired -, a `Position2D` `coollab::Checkerboard`, a `Number -> Number` (a curve) `coollab::Sine`, a `Number -> Color` (colours along a number) `coollab::Color Ramp`, a `Percentage -> Position2D` (a curve) `coollab::Circle`. Every format follows the same rule: an ISF's `inputImage` left unwired places a Checkerboard too, its other images Transparent. Write a `default` only to place another function than its type's: Spawn from Image's `image`, the whole point of the rule, declares `coollab::Checkerboard`. A function input of a type no function stands in for (a `Number -> SignedDistance`) places nothing: its Brick shows nothing until one is wired.

A value widget's `default` is a value (`default: 0`, `{r: 1, g: 1, b: 1, a: 1}`).

An entry's id is the one it declares (`id` in its json5 block, or in a `.clbmeta` sidecar beside the file), else its file's name without the extension: moving the file into another folder never changes it.

A default may also set the inputs of the function it places, each to a value or to a function of its own, nested as deep as needed: `default: {function: "coollab::Soft Shape", inputs: {align: "inside", shape: {function: "coollab::Particle Shape"}}}` - Sprites' default, a Soft Shape of the particles' own shape. An Enum's value names its option (`"inside"`), a Table's is its rows.

The Inspector shows a picker as a dropdown of every scene fitting it - Bricks, graph scenes, any scene whose interface matches it the way a wire would - its default until another is picked there, searchable as you type. Below the dropdown, the inputs of what it places are shown and edited, nested for its own function inputs; "Expand into a node" makes it a node of its own on the canvas, wired into the input, and a node wired into a function input alone collapses back into it. A node can also be wired into a function input directly: its scene is then called as the function.

An input playing a part of the clock (`{id: "time", type: "TimePoint", role: "current_time"}`) reads what the node placing it is given, as a graph's Time node does: the preview's time, a scene's own time where it is placed in one. It is drawn as any scene's inherited pin, dimmed and on Auto, and a time wired into it overrides it. The parts are `current_time` (a `TimePoint`), `frame_delta` (a `Duration`), `frame_rate` (a `Frequency`), `frame_index` and `step_index` (`Integer`s), and `time_jump` (an `Event`). Liquid Warp, Film Grain and Simplex Noise read the time this way: placed, they move.

An input reads what the node is shown at the same way: `render_size` (an `ImageSize`), `render_aspect_ratio` (its width over its height, a `Number`), `current_date` (a `Date`) and `tick_progress` (a `Percentage`). Its `type` may also be one the role's value reads as without change - a render size as a `Size2D` (`{id: "size", type: "Size2D", role: "render_size"}`, a `vec2f` in the code) or an `IntVector2`. A position already spans the aspect ratio (x from `-aspect_ratio` to `aspect_ratio`, y from -1 to 1), so a circle stays round without it: read it to find the frame's edges. Since its caller fills it, an input playing one of these roles or a part of the clock declares no `default`, `widget`, `identity`, `domain`, `options` nor `editing`.

An input playing the `particle_shape` role (`{id: "shape", type: "Enum", options: ["disk", "square"], role: "particle_shape"}`, as the shipped Particle Shape declares) takes, while nothing is wired into it, the shape of the particles drawn by the renderer it is a default of, or picked for: what their particle scene collides them as.

When a Brick is placed, the default functions it may use are copied into the project, at the library's version, unless the project holds that version already. They are listed nowhere - a project shows only what the user placed - but a newer version of one in the library is offered on the nodes using it, with their Update button: for every node using it, or for that node only, which then runs copies of its own. One saved while the project is open is taken at once instead (hot reload, see [Modules](Modules.md#versions-and-updates)).

A default that places itself (its own default is itself, directly or through others) is an error.

## Generic types

A Brick may take a value of any of several types: `generics: {T: "Interpolable"}` declares a type `T`, which a slot names as its `type` (`type: "T"`, or `"KeyframeTable<T>"` for keys of it), and its code as a WGSL type (`fn main() -> T`). `Interpolable` is any value two of which mix - a number, a position, an angle, a direction, a rotation - but a colour: colours mix in a space chosen for them, which **Mix Colors** does. `Arithmetic` ("Number or Vector") is a number or a vector of floats, what arithmetic works on component by component: Add, Multiply and the other math operations. `ColorOrRadiance` is a `Color` or a `Radiance`, so an effect on light gives back what it is given (a blur of a `Radiance`, a `Radiance`); a number wired into it reads as a grey `Color`.

Where the Brick is placed, every slot of `T` holds one type, in one encoding: that of what is wired into its first wired slot of `T`, in the order they are declared - an angle in degrees wired into `a` makes `T` an angle in degrees for `b` and the output too, `b` converting what is wired into it - else that of the value set on it. A slot of `T` therefore declares no encoding of its own (`unit`, `space`, ...).

```wgsl
import builtin::mix::mix_values;
```

`mix_values(a, b, t)` mixes two values of what the Brick's output computes, a fraction `t` of the way from `a` to `b`, each the way it mixes: a number or a position along a straight line, an angle or a hue the short way round, a direction or a rotation along its arc, a colour premultiplied, so that it keeps its colour fading toward transparent. Mix, Mix Colors and Color Ramp all mix with it. A particle rule imports it when its outputs write one encoding (Init Color Between Two mixes its colours so), the one it mixes in.

## Importing modules

Code shared by several Bricks lives in a module, a `.wgsl` file in a library's `Modules/` folder, which a Brick imports at the top of its wgsl block:

```wgsl
import user::shapes::square;
import user::geometry::{rotate, TAU as FULL_TURN};

fn main(p: vec2f) -> f32 {
    return square(rotate(p, FULL_TURN / 8.0), 0.2, 0.0);
}
```

Each import names the module by its full path - its package, its folders, its file - then the items it takes, which the code then calls by their name, or by the name `as` gives them. A module's new version gives every Brick importing it a new version, taken at once when saved while the project is open, offered on the nodes placing them otherwise; placing a Brick copies the modules it imports into the project, hidden, as its default functions are. Packages, the import syntax, what can be imported and the errors are in [Modules](Modules.md).

Prefer a Brick that is self-contained: write a module only for code several Bricks really share.

## Errors

A file that does not read says why, naming the block, and for the code the line: an output declaring no function of its id, a function taking other arguments than its parameters, or whose return type disagrees with the declaration, a colour declaring no `space`, an encoding beside a function's `type` instead of on what it `returns`, an output playing an input's part, a default function naming no package, an unknown key, an import that does not resolve (see [Modules](Modules.md#errors)). A WGSL error is naga's, on its line of the file. A Brick that does not load shows its error on the nodes placing it; fix the file and it reloads.

## Examples

### Outline: a role input

````
```json5
{
    inputs: [
        {id: "shape", type: "SignedDistance", role: "modifier.input"},
        {id: "thickness", type: "Length", default: 0.05, editing: {scale: "log"}},
        {id: "align", type: "Enum", options: ["centered", "inside", "outside"]},
    ],
    outputs: [{id: "main", type: "SignedDistance", role: "modifier.output"}],
    keywords: ["stroke", "border", "contour"],
}
```

```wgsl
fn main() -> f32 {
    let half_thickness = thickness() / 2.0;
    let align = align();
    // How far the band's middle is from the edge, outward.
    var middle = 0.0;
    if align == align_INSIDE {
        middle = -half_thickness;
    }
    if align == align_OUTSIDE {
        middle = half_thickness;
    }
    return abs(shape() - middle) - half_thickness;
}
```
````

### Screen Blend: a blend of two colours, or two images

A blend mode, which the Blend node offers by its types alone. Its file is named "Screen Blend" and declares the name the menus show, and the id it had before that rename.

````
```md
As two slides projected on one wall, the result is never darker than either: black leaves the other colour unchanged, white gives white.
```

```json5
{
    id: "Screen",
    name: "Screen",
    inputs: [
        {id: "over", type: "Color", space: "linear_srgb", alpha: "Premultiplied", role: "blend.over"},
        {id: "under", type: "Color", space: "linear_srgb", alpha: "Premultiplied", role: "blend.under"},
        {id: "opacity", type: "Percentage", default: 1},
    ],
    outputs: [{id: "main", type: "Color", space: "linear_srgb", alpha: "Premultiplied", role: "blend.output"}],
    keywords: ["lighten"],
}
```

```wgsl
import coollab::blend::{composited, unpremultiplied};

// After W3C's "Compositing and Blending Level 1" (https://www.w3.org/TR/compositing-1/#blendingscreen).
fn main() -> vec4f {
    let above = over();
    let below = under();
    let backdrop = unpremultiplied(below);
    let source = unpremultiplied(above);
    let blended = backdrop + source - backdrop * source;
    return composited(above, below, blended, opacity());
}
```
````

### Rotate: a shape turned

Wired a shape, Rotate reads it at the point it turns (the domain rule), so what it reads turns the other way round from the point: write where each point reads from, as a shader does, turning the point clockwise to turn the shape counterclockwise.

````
```json5
{
    inputs: [
        {id: "point", type: "Position2D", role: "modifier.input"},
        {id: "angle", type: "Angle", default: 0.5235987755982988, unit: "Radians"},
    ],
    outputs: [{id: "main", type: "Position2D", role: "modifier.output"}],
    categories: ["Transform"],
    keywords: ["turn", "spin"],
}
```

```wgsl
fn main() -> vec2f {
    let c = cos(angle());
    let s = sin(angle());
    let p = point();
    return vec2f(c * p.x + s * p.y, c * p.y - s * p.x);
}
```
````

### Ring of Copies: a function input

A shape read at points of its own choosing needs a function input, declaring how far from the point it reads it - here anywhere, a copy turned around the middle:

````
```json5
{
    inputs: [
        {id: "shape", type: {parameters: ["Position2D"], returns: "SignedDistance"}, role: "modifier.input", bounds: "unbounded"},
        {id: "count", type: "Integer", default: 6},
    ],
    outputs: [{id: "main", type: {parameters: ["Position2D"], returns: "SignedDistance"}, role: "modifier.output"}],
}
```

```wgsl
import coollab::geometry::{rotate, TAU};

fn main(p: vec2f) -> f32 {
    var distance = shape(p);
    for (var i = 1; i < count(); i++) {
        distance = min(distance, shape(rotate(p, TAU * f32(i) / f32(count()))));
    }
    return distance;
}
```
````

## Not yet

A Brick has a single output playing no simulation role; several outputs come later. In a node graph, a Brick playing simulation roles shows only its outputs of the 2D roles a graph holds.
