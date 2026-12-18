use super::*;
use crate::{EntryToPlace, HeldRule, shipped_modules};
use compiler::ir::ValueFunctionType;
use compiler::particles::{
    ConstraintOptions, Field, NeighborReach, ParticleShape, ReflectedRule, RoleOptions,
};
use compiler::pin::{InputPinGroup, PinType};
use compiler::{CompileDebugOptions, OutputsAs};
use runtime::operations::prelude::DataType;
use scene_format::InterfaceState;
use slots::{
    BoundTypes, DeclaredInput, Form, SimulationRole, SlotId, SlotType, ValueType,
    default_code_encoding,
};
use std::collections::BTreeSet;
use std::num::NonZeroU32;
use strum::IntoEnumIterator;
use tasks::{Config, Tasks};

const DISK: &str = r#"
```md
A disk.
```

```json5
{
    inputs: [
        {id: "radius", type: "Number", default: 0.5},
    ],
    outputs: [{id: "main", type: {parameters: ["Position2D"], returns: "SignedDistance"}, role: "generator.output"}],
    categories: ["Shapes"],
    keywords: ["circle"],
}
```

```wgsl
fn main(p: vec2f) -> f32 {
    return length(p) - radius();
}
```
"#;

const WHITE: &str = r#"
```json5
{
    outputs: [{id: "main", type: "Color", space: "linear_srgb", alpha: "Premultiplied", role: "generator.output"}],
}
```

```wgsl
fn main() -> vec4f {
    return vec4f(1.0);
}
```
"#;

/// A colour turned to its negative: its colour a role input, the image of a colour wired into
/// it lifted.
const INVERT: &str = r#"
```json5
{
    inputs: [
        {id: "color", type: "Color", space: "linear_srgb", alpha: "Premultiplied", role: "modifier.input"},
    ],
    outputs: [{id: "main", type: "Color", space: "linear_srgb", alpha: "Premultiplied", role: "modifier.output"}],
}
```

```wgsl
fn main() -> vec4f {
    let c = color();
    return vec4f(c.a - c.rgb, c.a);
}
```
"#;

/// Particles pushed along a direction that turns over their life.
const WANDER: &str = r#"
```md
Pushes each particle along a direction that turns over time.
```

```json5
{
    inputs: [
        {id: "strength", type: "Number", default: 0.5},
    ],
    attributes: [{id: "phase", type: "Number"}],
    outputs: [
        {role: "init", type: {returns: {attribute: "phase"}}},
        {role: "force", type: {parameters: [{attribute: "phase"}]}},
        {role: "evolve", type: {parameters: [{attribute: "phase"}], returns: {attribute: "phase"}}},
    ],
    categories: ["Motion"],
    keywords: ["drift"],
}
```

```wgsl
fn init() -> f32 { return 0.0; }

fn force(phase: f32) -> Vector {
    return Vector(strength() * cos(phase));
}

fn evolve(phase: f32) -> f32 {
    return phase + 0.1;
}
```
"#;

/// Particles pulled toward the origin, a force of their position, dying after a second.
const FALL: &str = r#"
```json5
{
    inputs: [{id: "strength", type: "Number", default: 1}],
    outputs: [
        {id: "pull", role: "force", type: {parameters: [{role: "position"}]}, force: {min_rate_hz: 30}},
        {role: "kill", type: {parameters: [{role: "age"}]}},
    ],
}
```

```wgsl
fn pull(position: Vector) -> Vector { return -strength() * position; }
fn kill(age: f32) -> bool { return age > 1.0; }
```
"#;

fn read(text: &str) -> Result<Brick> {
    read_brick(text, &shipped_modules())
}

/// A Brick written when renderers were apart from modifiers keeps loading, its roles read as the
/// modifier's, warned to rename them.
#[test]
fn a_renderer_role_reads_as_the_modifier_s_with_a_warning() {
    let old = INVERT.replace("modifier.", "renderer.");
    let parsed = BrickText::new(old.clone()).parse().unwrap();
    assert_eq!(parsed.warnings().len(), 2);
    let brick = read(&old).unwrap();
    assert_eq!(brick.interface().archetype(), Some(Archetype::Modifier));
    let current = BrickText::new(INVERT.to_owned()).parse().unwrap();
    assert!(current.warnings().is_empty());
}

/// The menu files a Brick by its archetype: one declaring none, or half of one, does not load;
/// a rule needs none.
#[test]
fn a_brick_without_a_whole_archetype_does_not_load() {
    assert!(read(&INVERT.replace(r#", role: "modifier.output""#, "")).is_err());
    let roles = [
        r#", role: "modifier.input""#,
        r#", role: "modifier.output""#,
    ];
    let without_roles = (roles.iter()).fold(INVERT.to_owned(), |text, role| text.replace(role, ""));
    assert!(read(&without_roles).is_err());
    read(INVERT).unwrap();
    assert!(BrickText::new(WANDER.to_owned()).parse().is_ok());
}

/// What `brick`'s output `id` computes as declared, nothing wired.
fn computed(brick: &Brick, id: &str) -> ValueFunctionType {
    let output = (brick.outputs.iter())
        .find(|output| output.slot.contract.id.as_str() == id)
        .unwrap();
    output.functions.get(Dimension::Two).declared_type().clone()
}

/// The rule of the Brick `text`, reflected in 2D.
fn rule(text: &str) -> Result<Arc<ReflectedRule>> {
    Ok(particle_rule(text)?.reflected_in(Dimension::Two)?.clone())
}

fn particle_rule(text: &str) -> Result<ParticleRule> {
    BrickText::new(text.to_owned()).reflect_rule(&shipped_modules())
}

#[test]
fn a_brick_computing_a_function_takes_its_parameters() {
    let brick = read(DISK).unwrap();
    let computed = computed(&brick, "main");
    assert!(computed.form.is_function_of(ValueType::Position2D));
    assert_eq!(computed.encoding.value_type(), ValueType::SignedDistance);
    assert!(brick.declaration.metadata.keywords.contains("circle"));
    assert_eq!(
        brick.declaration.metadata.categories,
        BTreeSet::from(["Shapes".to_owned()])
    );
    assert!(
        brick
            .declaration
            .metadata
            .description
            .unwrap()
            .contains("A disk")
    );
    assert!(!BrickText::new(DISK.to_owned()).parse().unwrap().is_rule());
}

/// `fn main()`: it takes no argument.
#[test]
fn a_brick_computing_a_single_value_takes_no_argument() {
    let computed = computed(&read(WHITE).unwrap(), "main");
    assert_eq!(computed.form, Form::Value);
    assert_eq!(computed.encoding.value_type(), ValueType::Color);
    assert!(read(&WHITE.replace("fn main()", "fn main(p: vec2f)")).is_err());
}

#[test]
fn a_declared_output_with_no_function_of_its_id_is_refused() {
    let text = DISK.replace(r#"{id: "main", type"#, r#"{id: "distance", type"#);
    assert!(read(&text).is_err());
    let renamed = text.replace("fn main(", "fn distance(");
    let brick = read(&renamed).unwrap();
    let function = brick.outputs[0].functions.get(Dimension::Two);
    assert_eq!(function.function_name(), "distance");
}

/// Refused on the line of the function, in the file.
#[test]
fn a_function_taking_another_parameter_than_declared_is_refused() {
    let error = read(&DISK.replace("p: vec2f", "p: vec3f"))
        .unwrap_err()
        .to_string();
    let line = DISK
        .lines()
        .position(|line| line.starts_with("fn main"))
        .unwrap()
        + 1;
    assert!(error.contains(&format!("line {line}")), "{error}");
    assert!(read(&DISK.replace("p: vec2f", "")).is_err(), "no argument");
}

/// A function type declares its parameters' types only, so its code names its arguments as it
/// likes.
#[test]
fn a_function_names_its_arguments_as_it_likes() {
    let renamed = DISK
        .replace("p: vec2f", "q: vec2f")
        .replace("length(p)", "length(q)");
    read(&renamed).unwrap();
}

#[test]
fn parameters_named_as_2_0_0_alpha_2_wrote_them_are_read() {
    let named = DISK.replace(
        r#"parameters: ["Position2D"]"#,
        r#"parameters: [{id: "position", type: "Position2D"}]"#,
    );
    let brick = read(&named).unwrap();
    assert!(
        computed(&brick, "main")
            .form
            .is_function_of(ValueType::Position2D)
    );
}

#[test]
fn a_function_returning_another_type_than_declared_is_refused() {
    let text = DISK
        .replace("-> f32", "-> vec4f")
        .replace("length(p) - radius()", "vec4f(1.0)");
    assert!(read(&text).is_err());
}

/// A Bool is written as a `u32` in WGSL: a `main` returning a `bool` is refused, the error naming
/// the type to return.
#[test]
fn a_bool_output_returned_as_a_wgsl_bool_is_refused_naming_the_u32() {
    let text = r#"
```json5
{
    outputs: [{id: "main", type: "Bool", role: "generator.output"}],
}
```

```wgsl
fn main() -> bool {
    return true;
}
```
"#;
    let error = read(text).unwrap_err();
    assert!(format!("{error:?}").contains("`u32`"), "{error:?}");
    assert!(read(&text.replace("-> bool", "-> u32").replace("true", "1u")).is_ok());
}

#[test]
fn a_colour_output_declaring_no_space_is_refused() {
    assert!(read(&WHITE.replace(r#", space: "linear_srgb""#, "")).is_err());
}

/// A colour declaring the alpha its code returns has one; one declaring none is opaque.
#[test]
fn a_colour_output_declaring_its_alpha_has_one() {
    let white = computed(&read(WHITE).unwrap(), "main");
    assert!(white.leaf_type().wrappers().with_alpha);
    let opaque = read(&WHITE.replace(r#", alpha: "Premultiplied""#, "")).unwrap();
    assert!(!computed(&opaque, "main").leaf_type().wrappers().with_alpha);
}

/// A function's encoding is what it returns', declared with it.
#[test]
fn an_encoding_beside_a_function_type_is_refused() {
    let image = WHITE.replace(
        r#"type: "Color", space: "linear_srgb", alpha: "Premultiplied""#,
        r#"type: {parameters: ["Position2D"], returns: "Color"}, space: "linear_srgb""#,
    );
    assert!(read(&image).is_err());
}

/// The point it is computed at is its output's type's parameter, not a key of its own.
#[test]
fn a_main_parameter_key_is_refused() {
    let text = DISK.replace(
        "    outputs:",
        "    parameter: {id: \"p\", type: \"Position2D\"},\n    outputs:",
    );
    assert!(read(&text).is_err());
}

#[test]
fn a_helper_function_is_no_output() {
    let text = DISK
        .replace("fn main", "fn edge(d: f32) -> f32 { return d; }\nfn main")
        .replace(
            "return length(p) - radius();",
            "return edge(length(p) - radius());",
        );
    let interface = read(&text).unwrap().interface();
    let outputs: Vec<&str> = (interface.outputs.iter())
        .map(|output| output.contract.id.as_str())
        .collect();
    assert_eq!(outputs, ["main"]);
}

/// A function input reads a function, calling it at a point; its default names an entry with
/// its package, and one naming none, or an unknown one, is refused.
#[test]
fn a_function_input_keeps_its_default_function() {
    let outline = DISK
            .replace(
                r#"{id: "radius", type: "Number", default: 0.5},"#,
                r#"{id: "shape", type: {parameters: ["Position2D"], returns: "SignedDistance"}, default: "coollab::Disk"},
        {id: "thickness", type: "Number", default: 0.05},"#,
            )
            .replace("length(p) - radius()", "abs(shape(p)) - thickness()");
    let brick = read(&outline).unwrap();
    assert_eq!(
        default_of(&brick.inputs[0]).as_deref(),
        Some("coollab::Disk")
    );
    assert_eq!(brick.inputs[1].default_function, None);
    let not_a_name = outline.replace(r#"default: "coollab::Disk""#, "default: 1");
    assert!(read(&not_a_name).is_err());
    let unqualified = outline.replace(r#"default: "coollab::Disk""#, r#"default: "Disk""#);
    assert!(read(&unqualified).is_err());
    let unknown = outline.replace(r#"default: "coollab::Disk""#, r#"default: "nope::Disk""#);
    assert!(read(&unknown).is_err());
    let its_own = outline.replace(r#"default: "coollab::Disk""#, r#"default: "user::Star""#);
    assert_eq!(
        default_of(&read(&its_own).unwrap().inputs[0]).as_deref(),
        Some("user::Star")
    );
}

/// A function input declaring no default places its type's.
#[test]
fn a_function_input_declaring_no_default_takes_its_types() {
    let invert = WHITE
            .replace(
                "outputs:",
                r#"inputs: [{id: "image", type: {parameters: ["Position2D"], returns: {type: "Color", space: "linear_srgb", alpha: "Premultiplied"}}}],
    outputs:"#,
            )
            .replace(
                r#"type: "Color", space: "linear_srgb", alpha: "Premultiplied", role: "generator.output"}]"#,
                r#"type: {parameters: ["Position2D"], returns: {type: "Color", space: "linear_srgb", alpha: "Premultiplied"}}, role: "generator.output"}]"#,
            )
            .replace("fn main()", "fn main(p: vec2f)")
            .replace("vec4f(1.0)", "image(p)");
    let brick = read(&invert).unwrap();
    assert_eq!(
        default_of(&brick.inputs[0]).as_deref(),
        Some("coollab::Transparent")
    );
    // Read from its declarations alone, as a user's file imported is, whose imports the
    // project does not hold yet: code that does not compile changes nothing.
    let unresolved = invert.replace("image(p)", "missing_import(p)");
    assert!(read(&unresolved).is_err());
    let text = BrickText::new(unresolved);
    let defaults = text.parse().unwrap().default_functions().unwrap();
    assert_eq!(defaults, ["coollab::Transparent".parse().unwrap()]);
}

/// An unwired subject of a single value places the function standing in for it - the Checkerboard
/// for a colour - or the one its `default` names; a number keeps its value, and so does a colour writing
/// `widget: "value"`, whose `default` is then a value - a picker's being a function.
#[test]
fn a_role_input_places_a_function_by_its_type() {
    let brick = read(INVERT).unwrap();
    assert_eq!(
        default_of(&brick.inputs[0]).as_deref(),
        Some("coollab::Checkerboard")
    );
    let valued = INVERT.replace(
        r#"role: "modifier.input""#,
        r#"role: "modifier.input", widget: "value", default: {r: 1, g: 0, b: 0, a: 1}"#,
    );
    let valued = read(&valued).unwrap();
    assert_eq!(valued.inputs[0].default_function, None);
    assert!(valued.inputs[0].fields(Dimension::Two).default.is_some());
    let picker_valued = INVERT.replace(
        r#"role: "modifier.input""#,
        r#"role: "modifier.input", default: {r: 1, g: 0, b: 0, a: 1}"#,
    );
    assert!(read(&picker_valued).is_err());
    let named = INVERT.replace(
        r#"role: "modifier.input""#,
        r#"role: "modifier.input", default: "user::Gradient""#,
    );
    assert_eq!(
        default_of(&read(&named).unwrap().inputs[0]).as_deref(),
        Some("user::Gradient")
    );
    let sine = r#"
```json5
{
    inputs: [{id: "x", type: "Number", default: 0.25, role: "modifier.input"}],
    outputs: [{id: "main", type: "Number", role: "modifier.output"}],
}
```

```wgsl
fn main() -> f32 { return sin(x()); }
```
"#;
    let sine = read(sine).unwrap();
    assert_eq!(sine.inputs[0].default_function, None);
    assert!(sine.inputs[0].fields(Dimension::Two).default.is_some());
}

#[test]
fn an_output_playing_an_inputs_part_is_refused() {
    let text = INVERT.replace(r#"role: "modifier.output""#, r#"role: "modifier.input""#);
    assert!(read(&text).is_err());
}

/// The default function `input` places, as it is written.
fn default_of(input: &InputSlot) -> Option<String> {
    input.default_entry().map(ToString::to_string)
}

/// A Brick computing a single value, built as the function of one of its inputs, takes it as its
/// argument: no parameter of its graph, whatever is bound to it - its role default lifted.
#[test]
fn a_brick_built_as_the_function_of_an_input_takes_it_as_its_argument() {
    let image = SlotType::Leaf(slots::LeafType::IMAGE);
    let color = SlotId::new("color").unwrap();
    let defaulted = BoundTypes::binding(color.clone(), image);
    let mut graph = (read(INVERT).unwrap())
        .graph("invert", &defaulted, &OutputsAs::FunctionOf(vec![color]))
        .unwrap();
    assert!(graph.input_pin("color").is_err());
    let [(_, output)] = graph.outputs() else {
        panic!("one output");
    };
    let PinType::ValueFunction(function) = output.pin_type() else {
        panic!("a ValueFunction");
    };
    assert!(
        function.form.is_function_of(ValueType::Color),
        "{function:?}"
    );
}

/// A Brick passed as the function of one input keeps its others, which the graph placing it
/// wires or sets: a wave of `x` keeps its frequency.
#[test]
fn a_brick_passed_as_a_function_keeps_its_other_inputs() {
    let wave = r#"
```json5
{
    inputs: [
        {id: "x", type: "Number", default: 0, role: "modifier.input"},
        {id: "frequency", type: "Number", default: 1},
    ],
    outputs: [{id: "main", type: "Number", role: "modifier.output"}],
}
```

```wgsl
fn main() -> f32 { return sin(x() * frequency()); }
```
"#;
    let x = SlotId::new("x").unwrap();
    let mut graph = (read(wave).unwrap())
        .graph(
            "wave",
            &BoundTypes::default(),
            &OutputsAs::FunctionOf(vec![x]),
        )
        .unwrap();
    assert!(graph.input_pin("x").is_err());
    assert!(graph.input_pin("frequency").is_ok());
}

/// Its graph compiles as the app compiles a scene's: its function baked at the root.
#[test]
fn its_graph_compiles() {
    let image = WHITE.replace(
            r#"type: "Color", space: "linear_srgb", alpha: "Premultiplied", role: "generator.output"}]"#,
            r#"type: {parameters: ["Position2D"], returns: {type: "Color", space: "linear_srgb", alpha: "Premultiplied"}}, role: "generator.output"}]"#,
        )
        .replace("fn main()", "fn main(p: vec2f)");
    compiled_as_a_root(image, "white").unwrap();
}

/// The Brick `text` compiled as the app compiles a scene's, named `name`.
fn compiled_as_a_root(text: String, name: &'static str) -> utils::Result<compiler::Compiled> {
    let brick = BrickText::new(text).with_modules(shipped_modules());
    let tasks = Tasks::new(Config {
        worker_stack_size: Some(shader_utils::NAGA_STACK_SIZE),
        ..Config::default()
    })
    .unwrap();
    let compiled = tasks.run_and_wait("compile", move |task| async move {
        let (graph, _) = brick
            .build_graph(name, &BoundSlots::default(), &task)
            .await?;
        compiler::compile_root(Box::new(graph), CompileDebugOptions::current(), &task).await
    });
    tasks.shutdown();
    compiled
}

/// An input declaring a part of its caller's clock plays it, whichever its place among the
/// inputs, and the graph reading it compiles.
#[test]
fn an_input_declaring_the_current_time_plays_it() {
    let text = r#"
```json5
{
    inputs: [
        {id: "time", type: "TimePoint", role: "current_time"},
        {id: "speed", type: "Number", default: 1},
    ],
    outputs: [{id: "main", type: "Number", role: "generator.output"}],
}
```

```wgsl
fn main() -> f32 { return time() * speed(); }
```
"#;
    let brick = read(text).unwrap();
    let time = (brick.inputs.iter())
        .find(|input| input.contract.id.as_str() == "time")
        .unwrap();
    assert_eq!(
        time.contract.role,
        Some(slots::Role::Inherited(slots::InheritedRole::Clock(
            slots::ClockRole::CurrentTime
        )))
    );
    compiled_as_a_root(text.to_owned(), "time").unwrap();
}

/// An input declaring the render size plays it, read by its code as the `Size2D` it declares; one
/// declaring its aspect ratio plays that; each is the role's own slot, under its id; the graph
/// reading them compiles.
#[test]
fn inputs_declaring_the_render_size_and_its_aspect_ratio_play_them() {
    let text = r#"
```json5
{
    inputs: [
        {id: "size", type: "Size2D", role: "render_size"},
        {id: "aspect", type: "Number", role: "render_aspect_ratio"},
    ],
    outputs: [{id: "main", type: "Number", role: "generator.output"}],
}
```

```wgsl
fn main() -> f32 { return size().x / aspect(); }
```
"#;
    let brick = read(text).unwrap();
    let input = |id: &str| {
        (brick.inputs.iter())
            .find(|input| input.contract.id.as_str() == id)
            .unwrap()
    };
    let render_size = slots::InheritedRole::render_size();
    let size = input("size");
    assert_eq!(
        size.contract.role,
        Some(slots::Role::Inherited(render_size.clone()))
    );
    assert_eq!(size.contract.slot_type(), render_size.slot_type());
    assert_eq!(
        input("aspect").contract.role,
        Some(slots::Role::Inherited(
            slots::InheritedRole::RenderAspectRatio
        ))
    );
    compiled_as_a_root(text.to_owned(), "aspect").unwrap();
}

/// An input playing an inherited role declaring a type its value does not read as is refused:
/// an aspect ratio is no size.
#[test]
fn an_input_playing_an_inherited_role_declares_a_type_its_value_reads_as() {
    let text = r#"
```json5
{
    inputs: [{id: "aspect", type: "Size2D", role: "render_aspect_ratio"}],
    outputs: [{id: "main", type: "Number", role: "generator.output"}],
}
```

```wgsl
fn main() -> f32 { return aspect().x; }
```
"#;
    assert!(read(text).is_err());
}

const TRANSLATE: &str =
    include_str!("../../../../../apps/editor/res/Library/Transforms/Translate.clbbrick");

/// The shipped Translate, of a `Position`, is bound to 3D by a `Position3D` wired into it, and to
/// 2D while nothing is.
#[test]
fn a_brick_following_the_dimension_is_bound_to_what_is_wired_into_it() {
    let interface = read(TRANSLATE).unwrap().interface();
    let point = SlotId::new("point").unwrap();
    let position_3d = SlotType::Leaf(slots::LeafType::single(ValueType::Position3D));
    let wired_3d = interface
        .bind(None, |id| {
            (*id == point).then(|| slots::Arriving::encoding_unknown(position_3d.clone()))
        })
        .unwrap();
    assert_eq!(wired_3d.dimension(), Dimension::Three);
    let unwired = interface.bind(None, |_| None).unwrap();
    assert_eq!(unwired.dimension(), Dimension::Two);
}

/// Translate's `point`, of the `Position` family, is a picker in 2D as Rotate's is, placing the
/// Checkerboard while nothing is wired into it; in 3D, where no function stands in for a
/// `Position3D`, it keeps its value.
#[test]
fn a_subject_following_the_dimension_is_a_picker_where_a_function_stands_in_for_it() {
    let brick = read(TRANSLATE).unwrap();
    let point = &brick.inputs[0];
    assert!(crate::places_a_function(point, Dimension::Two));
    assert_eq!(default_of(point).as_deref(), Some("coollab::Checkerboard"));
    assert!(!crate::places_a_function(point, Dimension::Three));
}

/// Translate placed in 3D composes its code with the 3D `Position`, which naga validates, and its
/// graph's output computes a 3D position.
#[test]
fn a_brick_following_the_dimension_composes_in_3d() {
    let brick = read(TRANSLATE).unwrap();
    let in_3d = brick
        .interface()
        .bind(Some(Dimension::Three), |_| None)
        .unwrap();
    let graph = brick
        .graph("translate", &in_3d, &OutputsAs::Computed)
        .unwrap();
    let [(_, output)] = graph.outputs() else {
        panic!("one output");
    };
    let PinType::ValueFunction(function) = output.pin_type() else {
        panic!("a ValueFunction");
    };
    assert_eq!(function.encoding.value_type(), ValueType::Position3D);
    brick.outputs[0]
        .functions
        .get(Dimension::Three)
        .verify()
        .unwrap();
}

#[test]
fn a_brick_playing_simulation_roles_reads_into_a_reflectable_rule() {
    let brick = read(WANDER).unwrap();
    assert!(brick.declaration.metadata.keywords.contains("drift"));
    assert!(
        (brick.declaration.metadata.description.as_deref().unwrap()).contains("turns over time")
    );
    let rule = rule(WANDER).unwrap();
    let force = rule.stage(SimulationRole::Force).unwrap();
    let written: Vec<&Field> = (force.output.as_ref().unwrap().members.iter())
        .map(|member| &member.field)
        .collect();
    assert_eq!(written, [&Field::Force]);
    assert!(
        BrickText::new(DISK.to_owned())
            .reflect_rule(&shipped_modules())
            .is_err(),
        "it plays no simulation role"
    );
}

/// A force is a vector field in a graph, following the dimension: a value, or a function of the
/// position.
#[test]
fn a_force_is_a_displacement_or_a_function_of_the_position() {
    let falling = FALL
        .replace(r#"type: {parameters: [{role: "position"}]}, "#, "")
        .replace(
            "fn pull(position: Vector)",
            "import coollab::dimension::from_xyz;\nfn pull()",
        )
        .replace("* position;", "* from_xyz(vec3f(0.0, 1.0, 0.0));");
    let fall = computed(&read(&falling).unwrap(), "pull");
    assert_eq!(fall.form, Form::Value);
    assert_eq!(fall.encoding.value_type(), ValueType::Displacement2D);
    let brick = read(FALL).unwrap();
    let pull = computed(&brick, "pull");
    assert!(pull.form.is_function_of(ValueType::Position2D));
    assert_eq!(pull.encoding.value_type(), ValueType::Displacement2D);
    let in_3d = brick.outputs[0]
        .functions
        .get(Dimension::Three)
        .declared_type();
    assert!(in_3d.form.is_function_of(ValueType::Position3D));
    assert_eq!(in_3d.encoding.value_type(), ValueType::Displacement3D);
}

/// Every draw of the shipped `coollab::random`, and `coollab::dimension`, compose into a rule of
/// either dimension.
#[test]
fn the_shipped_draws_compose_in_both_dimensions() {
    let drawing = r#"
```json5
{
    outputs: [
        {role: "init", type: {parameters: [{role: "rng"}], returns: {members: [{role: "position"}, {role: "velocity"}]}}},
        {role: "force", type: {parameters: [{role: "rng"}]}},
    ],
}
```

```wgsl
import coollab::random::{random, random_direction, random_in_ball, random_in_box, random_in_cone, random_round, hashed_direction};
import coollab::dimension::perpendicular;
struct InitOut { position: Position, velocity: Displacement }
fn init(rng: ptr<function, u32>) -> InitOut {
    return InitOut(random_in_ball(rng) + perpendicular(random_in_box(rng)), random_in_cone(rng, random_direction(rng), 0.5));
}
fn force(rng: ptr<function, u32>) -> Vector {
    return Vector(random(rng) * f32(random_round(rng, 0.5))) + hashed_direction(1u, 2u);
}
```
"#;
    let rule = particle_rule(drawing).unwrap();
    for dimension in [Dimension::Two, Dimension::Three] {
        let reflected = rule.reflected_in(dimension).unwrap();
        assert!(reflected.stage(SimulationRole::Init).unwrap().takes_rng());
    }
}

/// The shipped `coollab::particle_shape` names each shape by the index a rule's parameter playing
/// `particle_shape` holds of it.
#[test]
fn the_shipped_particle_shapes_are_the_compiler_s_indices() {
    let module = include_str!("../../../../../apps/editor/res/Library/Modules/particle_shape.wgsl");
    for shape in ParticleShape::iter() {
        let name = format!("{shape:?}").to_uppercase();
        let declared = format!("const {name}: u32 = {}u;", shape.index());
        assert!(module.contains(&declared), "{declared}");
    }
}

/// An output meaning nothing on a wire has no pin.
#[test]
fn an_output_meaning_nothing_on_a_wire_has_no_pin() {
    let brick = read(FALL).unwrap();
    let ids: Vec<&str> = (brick.outputs.iter())
        .map(|output| output.slot.contract.id.as_str())
        .collect();
    assert_eq!(ids, ["pull"]);
    let graph = brick
        .graph("fall", &BoundTypes::default(), &OutputsAs::Computed)
        .unwrap();
    let outputs: Vec<&str> = (graph.outputs().iter())
        .map(|(id, _)| id.as_str())
        .collect();
    assert_eq!(outputs, ["pull"]);
}

/// Options of a role sit in an object of its name, on an output playing it.
#[test]
fn an_options_object_of_another_role_is_refused() {
    assert!(rule(FALL).is_ok());
    let misplaced = FALL.replace("force: {min_rate_hz: 30}", "constraint: {hard: true}");
    assert!(rule(&misplaced).is_err());
    let unknown = FALL.replace("force: {min_rate_hz: 30}", "force: {hard: true}");
    assert!(read(&unknown).is_err());
}

/// Its parameters are named after their roles: an argument of another name is refused, naming
/// the parameter it should be.
#[test]
fn an_argument_naming_its_role_otherwise_is_refused() {
    let renamed = FALL
        .replace("pull(position: Vector)", "pull(p: Vector)")
        .replace("* position;", "* p;");
    assert!(rule(&renamed).is_err());
}

/// A misspelt role is refused, never read as a plain output making the Brick a scene.
#[test]
fn an_unknown_role_is_refused() {
    let text = FALL.replace(r#"role: "kill""#, r#"role: "die""#);
    assert!(read(&text).is_err());
    assert!(BrickText::new(text).parse().is_err());
}

/// A Brick playing simulation roles is a rule, also placed as a scene when a graph wires one
/// of its outputs.
#[test]
fn a_rule_is_placeable_as_a_scene_when_a_graph_wires_an_output() {
    let placed = |text: &str| {
        let parsed = BrickText::new(text.to_owned()).parse().unwrap();
        let (interface, rule) = parsed.interface_and_rule_with(&shipped_modules()).unwrap();
        let interface = Arc::new(interface);
        let rule = rule.map(|rule| HeldRule::from(Arc::new(rule)));
        let to_place = EntryToPlace {
            interface: InterfaceState::Ready(&interface),
            rule: rule.as_ref().map(Ok),
        };
        (to_place.is_rule(), to_place.can_be_placed_as_scene())
    };
    assert_eq!(placed(DISK), (false, true));
    assert_eq!(placed(FALL), (true, true));
    assert_eq!(placed(WANDER), (true, false));
}

#[test]
fn attributes_without_a_simulation_output_are_refused() {
    let text = DISK.replace(
        "    outputs:",
        "    attributes: [{id: \"phase\", type: \"Number\"}],\n    outputs:",
    );
    assert!(read(&text).is_err());
}

/// A ValueType named without its dimension is each dimension's own, its default as long.
#[test]
fn a_dimension_free_value_type_follows_the_dimension() {
    let text = WANDER.replace(
        r#"{id: "strength", type: "Number", default: 0.5},"#,
        r#"{id: "strength", type: "Number", default: 0.5},
        {id: "toward", type: "Direction", default: [0, -1], frame: "World"},"#,
    );
    let rule = particle_rule(&text).unwrap();
    let toward = |dimension| rule.reflected_in(dimension).unwrap().inputs()[1].clone();
    let (flat, deep) = (toward(Dimension::Two), toward(Dimension::Three));
    assert_eq!(
        flat.contract.slot_type().single_value_type(),
        Some(&ValueType::Direction2D)
    );
    assert_eq!(
        deep.contract.slot_type().single_value_type(),
        Some(&ValueType::Direction3D)
    );
    let components = |input: &InputSlot| {
        (input.fields(Dimension::Two).default.as_ref())
            .unwrap()
            .float_components()
            .unwrap()
            .len()
    };
    assert_eq!((components(&flat), components(&deep)), (2, 3));
}

const TINT: &str = r#"
```json5
{
    inputs: [
        {id: "tint", type: {value_type: "Color", with_alpha: true}, default: {r: 1, g: 0.5, b: 0, a: 1}, space: "linear_srgb", alpha: "Straight"},
    ],
    outputs: [{role: "init", type: {returns: {role: "color", space: "linear_srgb", alpha: "Straight"}}}],
}
```

```wgsl
fn init() -> vec4<f32> { return tint(); }
```
"#;

/// A colour, an input or a role, declares the space and alpha its code reads it in: an
/// undeclared one is refused.
#[test]
fn a_colour_declares_its_encoding() {
    assert!(rule(TINT).is_ok());
    let undeclared_role = TINT.replace(
        r#"{role: "color", space: "linear_srgb", alpha: "Straight"}"#,
        r#"{role: "color"}"#,
    );
    assert!(read(&undeclared_role).is_err());
    let undeclared_input = TINT.replace(
        r#"a: 1}, space: "linear_srgb", alpha: "Straight"},"#,
        "a: 1}},",
    );
    assert!(read(&undeclared_input).is_err());
}

/// A direction's frame is a 3D one's: a 2D rule reads the direction alone.
#[test]
fn a_direction_declares_its_frame_for_3d() {
    let toward = serde_json::json!(
        {"id": "toward", "type": {"value_type": "Direction"}, "default": [0, -1], "frame": "World"}
    );
    assert!(rule_inputs(&declared(toward.clone()), Dimension::Two).is_ok());
    assert!(rule_inputs(&declared(toward), Dimension::Three).is_ok());
    let unframed = serde_json::json!(
        {"id": "toward", "type": {"value_type": "Direction"}, "default": [0, -1]}
    );
    assert!(rule_inputs(&declared(unframed), Dimension::Three).is_err());
}

/// A rule calls any function of its inputs, a shape as an image.
#[test]
fn a_shape_input_of_a_simulation_brick_is_read() {
    let shape = serde_json::json!({"id": "shape", "type": {
        "parameters": ["Position2D"],
        "returns": "SignedDistance"
    }});
    assert!(rule_inputs(&declared(shape), Dimension::Two).is_ok());
}

#[test]
fn a_position_input_is_read_in_either_dimension() {
    let center = serde_json::json!({"id": "center", "type": {"value_type": "Position"}});
    assert!(rule_inputs(&declared(center.clone()), Dimension::Two).is_ok());
    assert!(rule_inputs(&declared(center), Dimension::Three).is_ok());
}

/// Neither a 2D nor a 3D value: refused rather than resized.
#[test]
fn a_dimension_free_default_of_another_length_is_refused() {
    let toward = serde_json::json!(
        {"id": "toward", "type": {"value_type": "Direction"}, "default": [0, 0, 0, 1]}
    );
    assert!(rule_inputs(&declared(toward), Dimension::Two).is_err());
}

/// The input `value` declares, as the json5 block holds it.
fn declared(value: serde_json::Value) -> Vec<DeclaredInput> {
    vec![serde_json::from_value(value).unwrap()]
}

/// The inputs `declared` of a rule, as a system of `dimension` reads them.
fn rule_inputs(declared: &[DeclaredInput], dimension: Dimension) -> Result<Vec<InputSlot>> {
    ParticleRuleSource {
        wgsl: Arc::from(""),
        declared_inputs: declared.to_vec(),
        attributes: Vec::new(),
        outputs: Vec::new(),
        modules: shipped_modules(),
    }
    .inputs()?
    .iter()
    .map(|input| input.in_dimension(dimension))
    .collect()
}

/// A unit variant of a reach is a string in json5; zero iterations are refused.
#[test]
fn interact_and_constraint_options_are_read() {
    let text = r#"
```json5
{
    outputs: [
        {role: "interact", type: {parameters: [{role: "position"}, {role: "size"}, {id: "other_position", role: "position", of: "other"}, {id: "other_size", role: "size", of: "other"}]}, interact: {needs: {neighbors: {reach: "touching"}}}},
        {role: "constraint", type: {parameters: [{role: "position"}, {id: "neighbors", role: "interact"}], returns: {role: "position"}}, constraint: {hard: true, iterations: 4}},
    ],
}
```

```wgsl
struct Push { push: Vector, count: f32 }
fn interact(position: Vector, size: Vector, other_position: Vector, other_size: Vector) -> Push {
    return Push(position - other_position, 1.0);
}
fn constraint(position: Vector, neighbors: Push) -> Vector { return position + neighbors.push; }
```
"#;
    let source = read_rule_source(text, &shipped_modules()).unwrap();
    let options = |role| {
        (source.outputs.iter())
            .find(|output| output.role == role)
            .map(|output| output.options.clone())
            .unwrap()
    };
    assert_eq!(
        options(SimulationRole::Interact),
        RoleOptions::Interact(NeighborReach::Touching)
    );
    assert_eq!(
        options(SimulationRole::Constraint),
        RoleOptions::Constraint {
            options: ConstraintOptions {
                hard: true,
                iterations: NonZeroU32::new(4),
            },
            min_rate: None,
        }
    );
    assert!(read(&text.replace("iterations: 4", "iterations: 0")).is_err());
}

#[test]
fn an_unknown_json5_key_is_refused() {
    let text = WANDER.replace("attributes:", "atributes:");
    assert!(read(&text).is_err());
}

#[test]
fn a_wgsl_error_of_a_rule_names_its_line_in_the_file() {
    let text = WANDER.replace("phase + 0.1", "phase + undeclared");
    let message = rule(&text).unwrap_err().to_string();
    let line = WANDER
        .lines()
        .position(|line| line.contains("phase + 0.1"))
        .unwrap()
        + 1;
    assert!(message.contains(&format!(":{line}:")), "{message}");
}

/// `a` and `b` mixed by `t`, of any Interpolable `T`.
const GENERIC_MIX: &str = r#"
```json5
{
    generics: {T: "Interpolable"},
    inputs: [
        {id: "a", type: "T"},
        {id: "b", type: "T"},
        {id: "t", type: "Number", default: 0.5},
    ],
    outputs: [{id: "main", type: "T", role: "generator.output"}],
}
```

```wgsl
fn main() -> T {
    return a() + (b() - a()) * t();
}
```
"#;

fn t() -> slots::GenericName {
    slots::GenericName::new("T").unwrap()
}

/// Its slots naming `T` are generic over it, read as a `Number` until a placement binds it; bound
/// to an angle by what is wired into `a`, it is read again with `T` an angle in the encoding `T`
/// is bound to, which composes.
#[test]
fn a_brick_with_generics_binds_its_slots_to_what_is_wired() {
    let brick = read(GENERIC_MIX).unwrap();
    let interface = brick.interface();
    let generic_of = |id: &str| interface.input(id).unwrap().contract.parameter().cloned();
    assert_eq!(generic_of("a").map(|generic| generic.name), Some(t()));
    assert!(generic_of("t").is_none());
    assert!(interface.outputs[0].contract.generic.is_some());
    assert_eq!(
        computed(&brick, "main").encoding.value_type(),
        ValueType::Number
    );

    let a = SlotId::new("a").unwrap();
    let angle = SlotType::single(ValueType::Angle);
    let bound = interface
        .bind(None, |id| {
            (*id == a).then(|| slots::Arriving::encoding_unknown(angle.clone()))
        })
        .unwrap();
    assert_eq!(bound.parameter(&t()), Some(ValueType::Angle));
    brick.graph("mix", &bound, &OutputsAs::Computed).unwrap();
    let degrees = slots::Encoding::Angle {
        unit: slots::AngleUnit::Degrees,
    };
    let in_degrees = parse_brick(GENERIC_MIX)
        .unwrap()
        .brick_bound(&shipped_modules(), &[(t(), degrees)].into())
        .unwrap();
    verify_functions(&in_degrees, |_| true).unwrap();
    assert_eq!(computed(&in_degrees, "main").encoding, degrees.into());
}

#[test]
fn an_unknown_bound_is_refused() {
    assert!(read(&GENERIC_MIX.replace("Interpolable", "Mixable")).is_err());
}

/// A default function may set the inputs of the function it places, read where it is placed.
#[test]
fn a_default_function_with_inputs_reads() {
    let sized = r#"
```json5
{
    inputs: [
        {
            id: "size",
            type: {parameters: ["Percentage"], returns: "Number"},
            default: {function: "coollab::Keyframes", inputs: {keys: [{position: 0, value: 1}, {position: 1, value: 0}]}},
        },
    ],
    outputs: [{id: "main", type: "Number", role: "generator.output"}],
}
```

```wgsl
fn main() -> f32 { return size(0.5); }
```
"#;
    let brick = read(sized).unwrap();
    let Some(default) = brick.inputs[0].default_function.clone() else {
        panic!("no library entry as its default");
    };
    assert_eq!(default.entry.to_string(), "coollab::Keyframes");
    assert!(default.inputs.contains_key(&SlotId::new("keys").unwrap()));
    assert!(read(&sized.replace("function:", "entry:")).is_err());
}

const FIRST_KEY: &str = r#"
```json5
{
    generics: {T: "Interpolable"},
    inputs: [
        // Rows written for one binding of T only would refuse the others.
        {id: "keys", type: "KeyframeTable<T>", default: [{position: 0.5}]},
    ],
    outputs: [{id: "main", type: "T", role: "generator.output"}],
}
```

```wgsl
fn main() -> T {
    if keys_count() == 0u {
        return T();
    }
    return keys_value(0u);
}
```
"#;

/// A Table input is read through its accessors, its default rows kept; placed, the graph takes
/// the Table, and bound to 2D positions its code is read again over a Table of positions.
#[test]
fn a_brick_with_generics_and_a_table_input_reads() {
    let brick = read(FIRST_KEY).unwrap();
    let keys = brick.interface().input("keys").unwrap().clone();
    assert_eq!(keys.default_rows.map(|rows| rows.rows.len()), Some(1));
    let unwired = brick.interface().bind(None, |_| None).unwrap();
    let mut graph = brick
        .graph("first key", &unwired, &OutputsAs::Computed)
        .unwrap();
    let pin = graph.input_pin("keys").unwrap();
    assert!(matches!(
        pin.pin_type().as_data(),
        Some(DataType::Slot(slot_type)) if slot_type.named_table().is_some()
    ));
    let as_positions = parse_brick(FIRST_KEY)
        .unwrap()
        .brick_bound(
            &shipped_modules(),
            &[(t(), default_code_encoding(ValueType::Position2D).unwrap())].into(),
        )
        .unwrap();
    verify_functions(&as_positions, |_| true).unwrap();
    assert!(read(&FIRST_KEY.replace("keys_value", "keys_colour")).is_err());
}

/// The shipped Brick or rule at `path` in the library.
macro_rules! shipped {
    ($path:literal) => {
        include_str!(concat!(
            "../../../../../apps/editor/res/Library/",
            $path,
            ".clbbrick"
        ))
    };
}

/// The shipped rules pulling down or throwing up do so along each dimension's up: y in 2D, z in 3D.
#[test]
fn the_shipped_rules_point_up_in_each_dimension() {
    for (text, input, up) in [
        (shipped!("Particles/Gravity"), "direction", -1.0),
        (shipped!("Particles/Spray"), "direction", 1.0),
        (
            shipped!("Particles/Init Velocity in Cone"),
            "direction",
            1.0,
        ),
    ] {
        let source = (parse_brick(text).unwrap())
            .rule_source(&shipped_modules())
            .unwrap()
            .unwrap();
        let default_in = |dimension| {
            let inputs = rule_inputs(&source.declared_inputs, dimension).unwrap();
            let slot = inputs
                .into_iter()
                .find(|slot| slot.contract.id.as_str() == input);
            let default = slot
                .unwrap()
                .fields(Dimension::Two)
                .default
                .clone()
                .unwrap();
            default.float_components().unwrap().to_vec()
        };
        assert_eq!(default_in(Dimension::Two), [0.0, up]);
        assert_eq!(default_in(Dimension::Three), [0.0, 0.0, up]);
    }
}

/// The shipped Keyframes, Color Ramp, Mix and Mix Colors read - Mix bound to each family of
/// mix - and so do the rules over a particle's life, which take one as their functions' defaults.
#[test]
fn the_shipped_keyframes_gradient_and_mix_read() {
    for text in [
        shipped!("Math/Keyframes"),
        shipped!("Images/Color Ramp"),
        shipped!("Math/Mix"),
        shipped!("Images/Mix Colors"),
    ] {
        read(text).unwrap();
    }
    for value_type in [
        ValueType::Angle,
        ValueType::Opacity,
        ValueType::Direction3D,
        ValueType::Rotation2D,
        ValueType::Rotation3D,
        ValueType::Position2D,
    ] {
        let bound = parse_brick(shipped!("Math/Mix"))
            .unwrap()
            .brick_bound(
                &shipped_modules(),
                &[(t(), default_code_encoding(value_type).unwrap())].into(),
            )
            .unwrap();
        verify_functions(&bound, |_| true)
            .unwrap_or_else(|error| panic!("{value_type:?}: {error}"));
    }
    for text in [
        shipped!("Particles/Size over Life"),
        shipped!("Particles/Opacity over Life"),
        shipped!("Particles/Color over Life"),
    ] {
        rule(text).unwrap();
    }
}

/// An output following the dimension may write its label per dimension; one of the same type in
/// both may not.
#[test]
fn an_output_label_per_dimension_is_read_in_its_dimension() {
    let brick = |output_type: &str, returned: &str, label: &str| {
        let swizzle = if output_type == "Vector" { "" } else { ".xy" };
        read(&format!(
            r#"
```json5
{{
    inputs: [{{id: "pull", type: "Vector", default: [0, 1]}}],
    outputs: [{{id: "main", type: "{output_type}", label: {label}, role: "generator.output"}}],
}}
```

```wgsl
fn main() -> {returned} {{ return pull(){swizzle}; }}
```
"#
        ))
    };
    let per_dimension = r#"{"2d": "Flat", "3d": "Deep"}"#;
    let following = brick("Vector", "Vector", per_dimension).unwrap();
    let output = &following.outputs[0].slot;
    assert_eq!(output.label(Dimension::Two), "Flat");
    assert_eq!(output.label(Dimension::Three), "Deep");
    brick("Vector2", "vec2f", r#""Flat""#).unwrap();
    assert!(brick("Vector2", "vec2f", per_dimension).is_err());
}

/// A Brick blurring its image input across `{width}`, its `image` input declaring `bounds` and
/// its other input `other`.
fn blurring(bounds: &str, other: &str) -> Result<Brick> {
    read(&format!(
        r#"
```json5
{{
    inputs: [
        {{id: "image", type: {{parameters: ["Position2D"], returns: {{type: "Color", space: "linear_srgb", alpha: "Premultiplied"}}}}{bounds}}},
        {other},
    ],
    outputs: [{{id: "main", type: {{parameters: ["Position2D"], returns: {{type: "Color", space: "linear_srgb", alpha: "Premultiplied"}}}}, role: "generator.output"}}],
}}
```

```wgsl
fn main(p: vec2f) -> vec4f {{
    return (image(p - vec2f(0.1, 0.0)) + image(p + vec2f(0.1, 0.0))) * 0.5;
}}
```
"#
    ))
}

const WIDTH: &str = r#"{id: "width", type: "Number", default: 0.1}"#;

/// Its image read away from the point, a Brick declares how far, in a math expression of its
/// Number inputs and the footprint, or that it reads anywhere.
#[test]
fn an_image_read_away_from_the_point_declares_its_bounds() {
    assert!(blurring("", WIDTH).is_err());
    blurring(r#", bounds: {dilate: "{width} + {footprint}"}"#, WIDTH).unwrap();
    blurring(r#", bounds: "unbounded""#, WIDTH).unwrap();
}

/// What a `dilate` reads is an input holding one distance-like number - a Number, a Length, an
/// Integer -: a value its placement gives each frame. A Bool, which a subtype makes a number, is
/// no distance.
#[test]
fn bounds_reading_no_distance_input_are_refused() {
    assert!(blurring(r#", bounds: {dilate: "{missing}"}"#, WIDTH).is_err());
    let name = r#"{id: "name", type: "Text", default: "a"}"#;
    assert!(blurring(r#", bounds: {dilate: "{name}"}"#, name).is_err());
    let wide = r#"{id: "wide", type: "Bool", default: true}"#;
    assert!(blurring(r#", bounds: {dilate: "{wide}"}"#, wide).is_err());
    let steps = r#"{id: "steps", type: "Integer", default: 2}"#;
    blurring(r#", bounds: {dilate: "{steps} * {footprint}"}"#, steps).unwrap();
    let radius = r#"{id: "radius", type: "Length", default: 0.1}"#;
    blurring(r#", bounds: {dilate: "{radius}"}"#, radius).unwrap();
}

/// A `dilate` that is no math expression is refused when its Brick loads, not each time it is
/// built.
#[test]
fn bounds_of_no_math_expression_are_refused() {
    assert!(blurring(r#", bounds: {dilate: "{width} +* 2"}"#, WIDTH).is_err());
}

/// Only a function input is called away from a point.
#[test]
fn bounds_on_a_single_value_are_refused() {
    let bounded_width = r#"{id: "width", type: "Number", default: 0.1, bounds: "unbounded"}"#;
    assert!(blurring(r#", bounds: "unbounded""#, bounded_width).is_err());
}

/// Mix Colors mixes in the space its `space` input picks, and gives the mix in it, known only at
/// runtime: nothing converts it back until a reader reads it in another. Its `space` lists every
/// colour space, in order.
#[test]
fn mix_colors_gives_its_mix_in_the_space_it_picks() {
    let brick = read(shipped!("Images/Mix Colors")).unwrap();
    let at_runtime = slots::CodeEncoding::ColorSpaceAtRuntime {
        alpha: slots::AlphaEncoding::Premultiplied,
    };
    assert_eq!(computed(&brick, "main").encoding, at_runtime);
    let output = (brick.outputs.iter())
        .find(|output| output.slot.contract.id.as_str() == "main")
        .unwrap();
    let leaf = output.slot.contract.leaf_in(Dimension::Two).unwrap();
    assert_eq!(leaf.code_encoding, Some(at_runtime));
    let interface = brick.interface();
    let space = (interface.inputs.iter())
        .find(|input| input.contract.id.as_str() == "space")
        .unwrap();
    let fields = space.fields(Dimension::Two);
    let options: Vec<String> = (fields.editing_spec.options().iter())
        .map(|option| option.as_string.clone())
        .collect();
    assert_eq!(options, ["linear_srgb", "srgb", "oklab", "oklch"]);
}

/// A shape, a function of a `Position2D`, wired into the shipped Translate's `point`, of a
/// `Position`, is called at it by the domain rule as into Rotate's, of a `Position2D`: the
/// shape's parameter binds the dimension.
#[test]
fn a_shape_wired_into_a_brick_following_the_dimension_binds_it_by_its_parameter() {
    let interface = read(TRANSLATE).unwrap().interface();
    let square = SlotType::Leaf(slots::LeafType::of(
        ValueType::SignedDistance,
        Form::Function {
            parameters: slots::Parameters::new(vec![slots::ValueType::Position2D]).unwrap(),
        },
    ));
    let point = slots::SlotPath::of_slot(SlotId::new("point").unwrap());
    let plugged = interface.plug_into(
        &point,
        "Translate",
        slots::PlugEnd::new(&square),
        None,
        |_| None,
    );
    let slots::PlugInto::Allowed(offer) = plugged else {
        panic!("refused: {plugged:?}");
    };
    assert_eq!(offer.application(), slots::Application::ByDomainRule);
}
