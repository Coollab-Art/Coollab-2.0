# Modules

A module is a plain `.wgsl` file of WGSL code that [Bricks](Bricks.md) import: functions, structs, constants shared by several of them, written once. A module is never placed on the canvas, and is listed in no menu: a Brick using it is what the user sees.

This page is the complete reference: it is meant to be enough, on its own, for a person or an LLM to write a module and import it.

Write a module only where code really is shared. A Brick is self-contained: when you want to reuse a bit of another Brick, copying it into yours is usually the simplest answer.

## Packages: where a module lives

Every library is a **package**: your library (`Documents/Coollab/Library/` by default) is the package `user`, the library Coollab ships the package `coollab`. A library's modules are the `.wgsl` files inside its `Modules/` folder, which Coollab creates in yours.

A module's **path** is its package, then its file's path inside `Modules/`, folders separated by `::`, without the `.wgsl` extension:

| File                       | In the library of | Module path          |
| -------------------------- | ----------------- | -------------------- |
| `Modules/shapes.wgsl`      | yours             | `user::shapes`       |
| `Modules/noise/value.wgsl` | yours             | `user::noise::value` |
| `Modules/random.wgsl`      | Coollab's         | `coollab::random`    |

Each segment - every folder, the file's name - is snake_case and starts with a letter (`my_shapes`, not `My Shapes` nor `2d`). A `.wgsl` file outside `Modules/` is an error. The one exception is a module written once per dimension (below), whose files are named `2d.wgsl` and `3d.wgsl`.

Packages are namespaces shared by every library: a Brick of your library imports `coollab::...` as a shipped one does, and refers to its own modules as `user::...`.

### The package `builtin`

One package is no library: `builtin`, the modules Coollab's own code is written with, which come with its version. They are read-only: in no library folder, never copied into a project, and no file of yours can replace one. A Brick or a module imports them as any other:

| Module               | What it declares                                                                                                                 |
| -------------------- | -------------------------------------------------------------------------------------------------------------------------------- |
| `builtin::antialias` | `antialiased_step(edge, x)`: `step(edge, x)` softened over one footprint ([Bricks](Bricks.md#the-footprint))                     |
| `builtin::footprint` | `footprint()` and `footprint_per_axis()`, the size of the area one evaluation stands for, which a Brick calls without importing |
| `builtin::mix`       | `mix_values(a, b, t)`, written for what the importing Brick computes ([Bricks](Bricks.md#generic-types))                         |
| `builtin::random`    | `random_mix(a, b, c, d)`: a `u32` every bit of which each argument moves (pcg4d), what seeds a particle rule's random state    |

## Writing a module

A module is WGSL, with its imports at the top (see below). A `///` comment above an item documents it.

```wgsl
import user::geometry::rotate;

/// The signed distance from `p` to a square centred on the origin, `half_side` from its centre to
/// each side, turned by `angle` radians.
fn square(p: vec2f, half_side: f32, angle: f32) -> f32 {
    let q = abs(rotate(p, -angle)) - vec2f(half_side);
    return length(max(q, vec2f(0.0))) + min(max(q.x, q.y), 0.0);
}
```

What a module may declare, and so what can be imported from it:

- **functions**;
- **structs**;
- **constants**, with their type written out: `const TAU: f32 = 6.2831855;`. A constant without its type (`const TAU = 6.28;`) cannot be imported;
- **aliases**: `alias Distance = f32;`;
- **private variables**: `var<private> count: u32;` - one per shader, shared by every part of it importing it.

What it may not declare, since Coollab generates them for the shader it ends up in: an entry point (`@vertex`, `@fragment`, `@compute`), a binding (`@group`, `@binding`), an `override`, a module-wide `diagnostic` directive.

A module sees only what it declares and what it imports. It cannot read a Brick's inputs (`radius()`): take what it needs as arguments.

A module may name the ValueTypes without their dimension (`Position`, `Vector`, `Direction`, `Displacement`, `Rotation`, see [Bricks](Bricks.md)), as the Brick importing it does: it is then read in the dimension of that Brick's placement, so a 2D and a 3D Brick each get their own copy of it.

## A module written once per dimension

When what a module does differs from 2D to 3D more than its types say, write it twice: a folder named after the module, holding `2d.wgsl` and `3d.wgsl`, which declare the same names. `Modules/dimension/2d.wgsl` and `Modules/dimension/3d.wgsl` are the one module `coollab::dimension`; a Brick importing it gets the file of the dimension it is placed in. Code of no dimension - a Brick naming no ValueType without its dimension - cannot import such a module. Editing either file is a new version of every Brick importing it.

## The modules Coollab ships

- `coollab::random`: the random draws of a particle rule, each from the random state it is passed (`random(rng)`, `random_round(rng, x)`, `random_direction(rng)`, `random_in_ball(rng)`, `random_in_box(rng)`, `random_in_cone(rng, direction, spread)`), and the hashes drawing from none (`hash(a, b, c, d)`, `hashed_unit(a, b, draw)`, `hashed_direction(a, b)`).
- `coollab::dimension`, written once per dimension: `DIMENSION` (2 or 3), `from_xyz(v)`, `perpendicular(v)`, `largest_side(v)`, `smallest_side(v)`.
- `coollab::particle_shape`: `DISK` and `SQUARE`, what a parameter playing `particle_shape` is compared with.

Its names are its own: a module declaring `main`, or a struct of the same name as one in the Brick importing it, collides with nothing - each module is added to a shader under names of its own.

## Importing

An import is a line at the top of a Brick's `wgsl` block, or of a module, above every declaration. It names the module by its full path, then the item:

```wgsl
import user::shapes::square;
import user::geometry::{rotate, TAU};
import user::geometry::{rotate as turn, TAU as FULL_TURN};
import user::noise::{value::{noise, Grid}, perlin::noise as perlin};
```

- One item: `import package::module::item;`.
- Several items of one module, between braces: `import package::module::{item, other};`. Braces nest, so one import can reach several modules of a package; a trailing comma is allowed.
- `as` renames an item in the importing file: `import user::geometry::TAU as FULL_TURN;`. Use it when the name clashes with something the file already has, or reads better.

The file then uses the item by the name it imported it as, as if it had declared it: `square(p, 0.1, 0.0)`, `turn(p, FULL_TURN / 4.0)`.

What an import cannot be:

- **A whole module**: `import user::shapes;` is refused, and so is a path in the code, `shapes::square(p)` - WGSL cannot spell one. Import each item you use.
- **Relative**: there is no `package::` nor `super::`. Even a module importing from its own package names it in full.
- **Anywhere else** than at the top of the file.

A module may import other modules, which may import others; two modules importing each other, directly or through others, are refused. However many Bricks and modules of one shader import a module, it is in the shader once.

The imports are removed before the code is compiled, without moving any line: an error in the code below them is still reported on its line of the file.

Only Bricks and modules import. A particle rule is a Brick, so it imports as any other does.

## Versions and updates

A module has no version of its own that you ever see: a Brick's version includes the modules it imports, and theirs, all the way down. So editing a module gives every Brick importing it - directly or through other modules - a new version, taken or offered as any newer version of a Brick is (below).

When a Brick is placed, the modules it imports are copied into the project along with it, at the library's version, and so are the modules those import. Like the default functions of a Brick, these copies are listed nowhere: a project shows only what the user placed. The project then renders with its copies, whatever happens to the library, until it takes a newer version.

Editing a module or a Brick of the library while a project is open shows up live: every node running the version it had just before your save takes the new one at once (hot reload), so you see your edit as you make it. This is not an edit of the project: undo does not take it back - edit the file again for that.

A newer version found when a project opens - the library changed while the project was closed, or a newer Coollab ships another version - is never taken by itself. It is offered on each node placing the Brick, from its Update button:

- **Update** (**Update all N nodes** when several nodes place the same Brick): every node placing it takes the new version, with the modules it imports.
- **Update only this one** (when several nodes place the same Brick): this node alone takes it, from copies of its own; the others keep running the version they had, and hot reload leaves them be. Two versions of one module can then be in one project, and even in one shader.

A Brick imported from a file of your own, outside the library, takes each edit of that file at once; an edit of a library module it imports is offered, as above.

Taking a version of a Brick whose module does not compile keeps the last image that rendered, the error on the node. Fix the module, and the next version replaces it.

## Errors

Each error says what is wrong and how to fix it, on its line of the file where there is one:

- an import below a declaration;
- a malformed import: a missing `;`, an empty `{}`, a name missing after `::` or `as`;
- an import relative to `package` or `super`;
- an import of a whole module rather than of items of it;
- an import named like a reserved word of WGSL, like another import, or like something the importing file already has (its own declaration, a Brick's input);
- an import naming no module, or an item the module does not declare (the error lists what it does declare);
- an import of a constant of no type;
- modules importing each other, naming the cycle: `user::a -> user::b -> user::a`;
- a module declaring an entry point, a binding, an override or a module-wide `diagnostic` directive;
- a module outside `Modules/`, or a path segment that is not snake_case;
- a file of a module written once per dimension directly in `Modules/`, in no folder of its own; a module written once per dimension imported by code of no dimension;
- a WGSL error in a module, naga's, reported naming the module.

A Brick importing a module that does not compile does not load, and says why on the nodes placing it. Fixing the module, or adding the one it lacked, reloads it.

## A complete example

`Modules/geometry.wgsl`, in your library: `user::geometry`.

```wgsl
/// A full turn, in radians.
const TAU: f32 = 6.2831855;

/// `p` turned around the origin by `angle` radians, counterclockwise.
fn rotate(p: vec2f, angle: f32) -> vec2f {
    let c = cos(angle);
    let s = sin(angle);
    return vec2f(c * p.x - s * p.y, s * p.x + c * p.y);
}
```

`Bricks/Ring of Copies.clbbrick`, copies of a shape turned around the middle of the image:

````
```json5
{
    inputs: [
        {id: "shape", type: {parameters: ["Position2D"], returns: "SignedDistance"}, role: "modifier.input"},
        {id: "count", type: "Integer", default: 6},
    ],
    outputs: [{id: "main", type: {parameters: ["Position2D"], returns: "SignedDistance"}, role: "modifier.output"}],
    categories: ["Shapes"],
}
```

```wgsl
import user::geometry::{rotate, TAU as FULL_TURN};

fn main(p: vec2f) -> f32 {
    var distance = shape(p);
    for (var i = 1; i < count(); i++) {
        distance = min(distance, shape(rotate(p, FULL_TURN * f32(i) / f32(count()))));
    }
    return distance;
}
```
````
