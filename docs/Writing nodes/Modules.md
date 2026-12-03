# Modules

A module is a plain `.wgsl` file of WGSL code that [Bricks](Bricks.md) import: functions, structs, constants shared by several of them, written once. A module is never placed on the canvas, and is listed in no menu: a Brick using it is what the user sees.

This page is the complete reference: it is meant to be enough, on its own, for a person or an LLM to write a module and import it.

Write a module only where code really is shared. A Brick is self-contained: when you want to reuse a bit of another Brick, copying it into yours is usually the simplest answer.

## Packages: where a module lives

Every module lives in a **package**: a folder directly inside the `Modules/` folder of a library. Your library (`Documents/Coollab/Library/` by default) starts with one, `Modules/user/`; add as many as you like next to it (`Modules/julesfouchy/` for what you share with others). The library Coollab ships holds its own packages, `Modules/coollab/` among them.

A module's **path** is its file's path inside `Modules/`, folders separated by `::`, without the `.wgsl` extension. The package is the first segment:

| File                                       | Module path             |
| ------------------------------------------ | ----------------------- |
| `Modules/user/shapes.wgsl`                 | `user::shapes`          |
| `Modules/user/noise/value.wgsl`            | `user::noise::value`    |
| `Modules/coollab/random.wgsl`              | `coollab::random`       |

Each segment - the package, every folder, the file's name - is snake_case and starts with a letter (`my_shapes`, not `My Shapes` nor `2d`). A `.wgsl` file in no package - directly in `Modules/`, or outside it - is an error.

Packages are namespaces shared by every library: a Brick of your library imports `coollab::...` as a shipped one does. So two packages cannot have the same name: if your library holds a package named like one Coollab ships (`Modules/coollab/`), Coollab keeps its own, yours is not loaded, and an error names both folders until you rename yours. Sharing a package with someone is giving them its folder, to drop into their `Modules/`.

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

Only Bricks and modules import, for now: a particle rule cannot yet.

## Versions and updates

A module has no version of its own that you ever see: a Brick's version includes the modules it imports, and theirs, all the way down. So editing a module gives every Brick importing it - directly or through other modules - a new version, offered as any newer version of a Brick is.

When a Brick is placed, the modules it imports are copied into the project along with it, at the library's version, and so are the modules those import. Like the default functions of a Brick, these copies are listed nowhere: a project shows only what the user placed. The project then renders with its copies, whatever happens to the library, until the user takes a newer version.

A Brick's newer version is offered on each node placing it, from its Update button:

- **Update** (**Update all N nodes** when several nodes place the same Brick): every node placing it takes the new version, with the modules it imports.
- **Update only this one** (when several nodes place the same Brick): this node alone takes it, from copies of its own; the others keep running the version they had. Two versions of one module can then be in one project, and even in one shader.
- **Always auto update** (**Always auto update all N nodes** when several nodes place the same Brick): every node placing it takes each newer version as soon as it is in the library, from now on - so editing a module of your library shows up live on the nodes using it.
- **Always auto update only this one** (when several nodes place the same Brick, also in the node's own menu before any newer version is out): this node alone does, from copies of its own; the others keep the version they run, and are still offered each newer one.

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
- a module in no package, or a path segment that is not snake_case;
- two packages of one name, naming both folders;
- a WGSL error in a module, naga's, reported naming the module.

A Brick importing a module that does not compile does not load, and says why on the nodes placing it. Fixing the module, or adding the one it lacked, reloads it.

## A complete example

`Modules/user/geometry.wgsl`:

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

`Shapes/Ring of Copies.clbbrick`, copies of a shape turned around the middle of the image:

````
```json5
{
    inputs: [
        {id: "shape", type: {value_type: "SignedDistance", parameters: [{id: "position", type: "Position2D"}]}},
        {id: "count", type: {value_type: "Integer"}, default: 6},
    ],
    parameter: {id: "p", type: "Position2D"},
    outputs: [{id: "main", type: {value_type: "SignedDistance"}}],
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
