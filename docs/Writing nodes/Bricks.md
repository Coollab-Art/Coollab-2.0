# Bricks

A Brick is a node written as a small file of WGSL code: a shape, a pattern, an effect on an image, a colour. Its file has the extension `.clbbrick`. Placed on the canvas, it is a node like any other: its inputs are pins (or sliders while nothing is wired into them), its output a pin. Under the hood, a Brick is not run on its own: its code is pasted into the shader of whatever reads it, so a chain of Bricks compiles into a single shader, and moving a slider never recompiles anything.

This page is the complete reference: it is meant to be enough, on its own, for a person or an LLM to write a Brick.

## The file

A Brick file is a Markdown-like file holding up to three fenced code blocks, in any order:

- a ` ```md ` block (optional): its description, shown to the user. Write what it does, then one bullet per input.
- a ` ```json5 ` block (required): what it declares - its inputs, its main parameter, its outputs, its id, name, categories and keywords.
- a ` ```wgsl ` block (required): its code.

Disk, the whole file:

````
```md
A disk: a shape, drawn white on transparent wherever an image is read.

- **Center**: where it is, `(0, 0)` the middle of the image.
- **Radius**: how big, 1 being half the image's height.
```

```json5
{
    inputs: [
        {id: "center", type: {value_type: "Position2D"}, default: [0, 0]},
        {id: "radius", type: {value_type: "Length"}, default: 0.5},
    ],
    parameter: {id: "p", type: "Position2D"},
    outputs: [{id: "main", type: {value_type: "SignedDistance"}}],
    categories: ["Shapes"],
    keywords: ["circle", "dot"],
}
```

```wgsl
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
| `parameter`  | no       | The main parameter: the point every output is computed at (see *The main parameter*).              |
| `outputs`    | yes      | The outputs. Exactly one today (see *Outputs*).                                                    |
| `id`         | no       | What references name it by in its package, `"Disk"` for `coollab::Disk`: by default its file's name without the extension. Declare it to keep every reference to it working once its file is renamed or moved. Two entries of one id in one library are both refused. |
| `name`       | no       | What the menus show it as: by default its file's name without the extension.                     |
| `categories` | no       | Where the library files it, `["Shapes"]`.                                                          |
| `keywords`   | no       | Words a user would search it by instead of its name: "circle" for Disk. None when there is no natural synonym. |

## Inputs

Each input is an object:

| Key           | What it is                                                                                                                                             |
| ------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `id`          | Its name in the code, in snake_case: `radius`. Required.                                                                                               |
| `type`        | Its type: `{value_type: "Length"}`, or a function, `{value_type: "SignedDistance", parameters: [{id: "position", type: "Position2D"}]}`. Required.                |
| `label`       | What the node shows; derived from the id when absent (`radius` shows "Radius").                                                                      |
| `description` | A tooltip.                                                                                                                                             |
| `default`     | For a value: its value while nothing is wired and the user set none (`0.5`, `[0, 0]`, `{r: 1, g: 1, b: 1, a: 1}`). For a function input: the function it places while nothing is wired, named with its package, `"coollab::Disk"` (see *Default functions*). |
| `domain`      | The range of values it takes.                                                                                                                          |
| `editing`     | How its slider edits it.                                                                                                                               |
| `space`       | For a colour: the space the code reads it in, `"LinearSrgb"` or `"Srgb"`. Required for a colour.                                                      |
| `alpha`       | For a colour with alpha (`with_alpha: true` in its type): `"Straight"` or `"Premultiplied"`. Required for one.                                         |
| `unit`        | For an angle or a 2D rotation: `"Radians"`, `"Degrees"` or `"Turns"`.                                                                                  |

Whatever the space, alpha or unit the code asks for, the value is converted to it before the code reads it: a Brick reading `alpha: "Straight"` gets a straight colour even when what is wired into it computes a premultiplied one.

### Reading an input

The code reads an input by calling it by its id:

- a value input is read with `x()`: `radius()`. It is a uniform, so changing it from its slider never recompiles.
- a function input is read at a point with `x(p)`: `shape(p)`, `image(p)`. It can be read at any point, as many times as needed - blurring an image reads it at several points.

There is no global to declare: the call is all it takes.

### Function inputs

An input whose type has `parameters` is a function of them: `{value_type: "Color", parameters: [{id: "position", type: "Position2D"}], with_alpha: true}` is an image, a colour at each position. Whatever is wired into it is spliced into this Brick's code: another Brick's output, or a single value (a colour plugged into an image input reads as that colour everywhere).

## The main parameter

`parameter: {id: "p", type: "Position2D"}` says every output is a function of a point `p`: a shape, an image. Each output's WGSL function then takes it as its argument, `fn main(p: vec2f) -> f32`, and the output's type is `Position2D -> R`.

A Brick with no `parameter` is a **constant Brick**: its output is a single value (a colour, a number), its function takes nothing, `fn main() -> vec4f`. It still plugs into a function input, as a value that is the same everywhere, and is shown filling the image when previewed. It does not plug into the input of a node that is no Brick (an ISF's colour, the scene's colour output) yet: no shader computes it there.

## Outputs

Each output is declared, since WGSL cannot say what an `f32` stands for (a `SignedDistance`? a `Number`?) nor how a colour is encoded. It is declared as an input is, its `space`, `alpha` and `unit` the ones its code returns it in:

| Key     | What it is                                                                                                                                       |
| ------- | ------------------------------------------------------------------------------------------------------------------------------------------------ |
| `id`    | The name of the WGSL function computing it. `main` by convention for a single output. Required.                                                 |
| `type`  | Its type, without `parameters` - the main parameter gives them: `{value_type: "SignedDistance"}`, `{value_type: "Color", with_alpha: true}`. Required.      |
| `label` | What the node shows.                                                                                                                             |
| `space` | For a colour: the space its code returns it in, `"LinearSrgb"` or `"Srgb"`. Required for one.                                                    |
| `alpha` | For a colour with alpha (`with_alpha: true` in its type): `"Straight"` or `"Premultiplied"`. Required for one; a colour without alpha is opaque. |
| `unit`  | For an angle: the unit its code returns it in.                                                                                                   |

Its function's signature is checked against the declaration when the file is read: a function taking another parameter, or returning another type, is an error on its line. Every other function in the wgsl block is the file's own helper, never an output.

The WGSL type of each ValueType (for inputs and outputs alike):

| ValueType                                            | WGSL                                    |
| ---------------------------------------------------- | --------------------------------------- |
| `Number`, `Length`, `SignedDistance`, `Normalized`   | `f32`                                   |
| `Integer`                                            | `i32`                                   |
| `Bool`                                               | `u32`                                   |
| `Position2D`, `Displacement2D`, `Size2D`, `Vector2`  | `vec2f`                                 |
| `Vector3`                                            | `vec3f`                                 |
| `Color` with alpha, `Vector4`                        | `vec4f`                                 |
| `Color` without alpha (opaque)                       | `vec4f`, its alpha ignored              |

## Lengths and positions: the scene frame

Every 2D length and position is, for now, in the scene frame: `y` goes from -1 at the bottom of the image to 1 at its top, and `x` as far as the image's aspect takes it, `(0, 0)` the middle. A length of 1 is therefore half the image's height, and a disk is round whatever the aspect. The main parameter `p` of an image or a shape is in this frame too.

This frame is provisional: proper length units (pixels, a fraction of the image, world units) will replace it, and a Brick will then declare the unit it reads a length in.

## Signed distances: shapes

A shape is a `Position2D -> SignedDistance`: at each point, the distance to its edge, **negative inside**, positive outside. That is why it is not a `Length`, which is never negative. Shapes combine with plain arithmetic: Outline is `abs(shape(p)) - thickness() / 2.0`.

## The conversions a Brick's output gets

A Brick's output can be wired into more than what its type says, and is converted the way a user expects:

- **A shape where a colour is read is drawn**: white inside, transparent outside, its edge antialiased over one pixel. So Disk wired into the image output, or into Invert Color, just works.
- **An encoding is converted**: a colour computed in `Srgb` straight, read by an input declaring `LinearSrgb` premultiplied, is converted in the shader between the two.
- **A function where stored data is read is baked**: an ISF's image input, or the scene's image output, reads an image stored in memory, not a function. The Brick is then rendered into an image at the render size, over the scene frame, before it is read.

Everything stays a function until something requires an image: a chain of Bricks is one shader, rendered once.

## Default functions

A function input nothing is wired into places a default function, so a Brick always shows something:

- the one it declares, named in full - its **package**, then its **id** - as an import names a module: `default: "coollab::Disk"` for the Disk Coollab ships, `default: "user::Star"` for a Brick of your own library (the package `user`). A default naming no package (`"Disk"`) is an error;
- else its type's: a `Position2D -> SignedDistance` places `coollab::Disk`, a `Position2D -> Color` (an image) places `coollab::Checkerboard`.

An entry's id is the one it declares (`id` in its json5 block, or in a `.clbmeta` sidecar beside the file), else its file's name without the extension: moving the file into another folder never changes it.

The default's own inputs stay at their defaults: they are not shown, nor editable. To change them, place the default yourself and wire it in.

When a Brick is placed, the default functions it may use are copied into the project, at the library's version, unless the project holds that version already. They are listed nowhere - a project shows only what the user placed - but a newer version of one in the library is offered on the nodes using it, with their Update button: for every node using it, or for that node only, which then runs copies of its own. One saved while the project is open is taken at once instead (hot reload, see [Modules](Modules.md#versions-and-updates)).

A default that places itself (its own default is itself, directly or through others) is an error.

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

A file that does not read says why, naming the block, and for the code the line: an output declaring no function of its id, a function whose parameter or return type disagrees with the declaration, a colour declaring no `space` or `alpha`, a default function naming no package, an unknown key, an import that does not resolve (see [Modules](Modules.md#errors)). A WGSL error is naga's, on its line of the file. A Brick that does not load shows its error on the nodes placing it; fix the file and it reloads.

## Examples

### Outline: a function input with a default

````
```md
The outline of a shape: a band centred on its edge.

- **Shape**: the shape to outline, a disk while nothing is wired into it.
- **Thickness**: how wide the band is, 1 being half the image's height.
```

```json5
{
    inputs: [
        {id: "shape", type: {value_type: "SignedDistance", parameters: [{id: "position", type: "Position2D"}]}, default: "coollab::Disk"},
        {id: "thickness", type: {value_type: "Length"}, default: 0.05},
    ],
    parameter: {id: "p", type: "Position2D"},
    outputs: [{id: "main", type: {value_type: "SignedDistance"}}],
    categories: ["Shapes"],
    keywords: ["stroke", "border", "contour"],
}
```

```wgsl
fn main(p: vec2f) -> f32 {
    return abs(shape(p)) - thickness() / 2.0;
}
```
````

### Invert Color: an image in, an image out

````
```json5
{
    inputs: [
        {id: "image", type: {value_type: "Color", parameters: [{id: "position", type: "Position2D"}], with_alpha: true}, space: "Srgb", alpha: "Straight"},
    ],
    parameter: {id: "p", type: "Position2D"},
    outputs: [{id: "main", type: {value_type: "Color", with_alpha: true}, space: "Srgb", alpha: "Straight"}],
    categories: ["Color Adjustment"],
    keywords: ["negative"],
}
```

```wgsl
fn main(p: vec2f) -> vec4f {
    let color = image(p);
    return vec4f(1.0 - color.rgb, color.a);
}
```
````

### A constant Brick

````
```json5
{
    outputs: [{id: "main", type: {value_type: "Color", with_alpha: true}, space: "LinearSrgb", alpha: "Premultiplied"}],
}
```

```wgsl
fn main() -> vec4f {
    return vec4f(1.0, 0.5, 0.0, 1.0);
}
```
````

## Not yet

A Brick has a single output; several outputs, generic types, and a function plugged into a value input (a radius varying across the image) come later.
