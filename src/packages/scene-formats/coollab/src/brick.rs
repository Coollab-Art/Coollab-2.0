//! A Brick file (`.clbbrick`): a scene whose content is WGSL code, placed as the ValueFunction it
//! computes - a shape, an image, a colour. A ```json5 block declares it, a ```wgsl block holds its
//! code, an optional ```md block documents it, read as `declared_code` reads them.
//!
//! The json5 block declares its `inputs` (`slots::DeclaredInput`s), its one output in `outputs`,
//! and its `id`, `name`, `categories` and `keywords`. The output is declared since WGSL cannot say
//! its ValueType (an `f32`: a `SignedDistance` or a `Number`?) nor its encoding (a colour's `space`
//! and `alpha`, an angle's `unit`), in the shape an input is: `type: "Number"` for a single value,
//! `type: {parameters: [{id: "p", type: "Position2D"}], returns: "SignedDistance"}` for a function,
//! what it returns declared with its encoding where it has a choice
//! (`returns: {type: "Color", space: "LinearSrgb", alpha: "Premultiplied"}`). Its id names the WGSL
//! function computing it (`main` by convention, never reserved), whose signature is its type: one
//! argument per parameter, named after it, returning the value - `fn main(p: vec2f) -> f32`, or
//! `fn main() -> f32` for a single value (`315-Lifting and the Domain Rule.md`). Every other
//! function is the file's own helper. Its code reads an input by calling it by its id:
//! `radius()`, `shape(p)`.
//!
//! An input or the output may play an archetype's part (`role: "modifier.input"`). A function
//! wired into an input reading one value is lifted, the Brick then computing over its parameters
//! (a noise into a disk's radius), or for a role input, called at the value the Brick computes
//! from it by the domain rule (a shape into a point turned) - `slots::Application`. An unwired
//! role input places a function, as a function input does: the entry its `default` names
//! (`default: "coollab::Disk"`), else its type's (`default_function`). A Brick computing a single
//! value is also the function of its role inputs, which a reader of such a function takes while
//! nothing is wired into them ([`as_function_output`]).

use crate::declared_code::{DeclaredCode, DeclaresEntry, EntryKeys, read_declared_code};
use crate::default_function::{role_default_function, type_default_function};
use compiler::hir_graph::HirGraph;
use compiler::ir::{HirValueFunction, ValueFunctionType};
use compiler::pin::{InputPin, InputPinGroup};
use compiler::{BoundSlots, ModulePath, SharedModuleResolver, imported_modules};
use scene_format::{
    EntryDeclaration, FileFormat, InlinedGraph, Linkage, Loaded, ReadBy, SceneFormat,
};
use serde::{Deserialize, Serialize};
use slots::{
    AlphaEncoding, AngleUnit, ArchetypePart, BoundTypes, Carrier, DeclaredEncoding, DeclaredInput,
    DeclaredSpace, DeclaredType, EntryId, InputSlot, Interface, LibraryEntryId, OutputSlot,
    OutputSlotContract, Produces, Role, Side, SlotId, SlotType, declared_input_slots,
};
use std::path::Path;
use std::sync::Arc;
use tasks::TaskContext;
use utils::{Error, Result, ResultExt, unsupported_error, user_error, without_bom};

/// A Brick file as a library entry holds it and a project copies it: its text, reading no other
/// file.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
pub struct BrickText {
    pub text: String,
}

/// A Brick file read: what it declares, and its code, verified by [`read_brick`] only.
#[derive(Debug, Clone)]
pub struct Brick {
    pub declaration: EntryDeclaration,
    /// A function input's, or a role input's, `default_function` is the one it declares, else
    /// its type's ([`role_default_function`]).
    pub inputs: Vec<InputSlot>,
    pub output: OutputSlot,
    /// What computes its output, each input a pin of it, as declared: applied to what is wired
    /// into it where it is placed ([`Self::graph`]).
    pub function: HirValueFunction,
}

/// The output of a Brick's graph computing its output `output` as the function of its role
/// inputs: what a wire from `output` carries into a reader of such a function
/// (`slots::Application::AsFunction`).
pub fn as_function_output(output: &str) -> String {
    format!("{output} as a function")
}

impl Brick {
    /// What its output computes as declared: `Position2D -> SignedDistance` for a shape.
    pub fn computed_type(&self) -> &ValueFunctionType {
        self.function.computed_type()
    }

    pub fn interface(&self) -> Interface {
        Interface {
            inputs: self.inputs.clone(),
            outputs: vec![self.output.clone()],
            functions: Vec::new(),
        }
    }
}

impl FileFormat for BrickText {
    fn extensions() -> Vec<&'static str> {
        vec!["clbbrick"]
    }

    /// None: the modules it imports are entries of their own, whose changes read their importers
    /// again (`coollab_scenes::ImportIndex::importers_of`).
    fn reads() -> Vec<(&'static str, ReadBy)> {
        Vec::new()
    }

    // TODO(Web) a file the user picked reaches a browser build as bytes, not a path.
    #[cfg_attr(
        target_arch = "wasm32",
        expect(
            clippy::disallowed_methods,
            reason = "reading from a path is the TODO(Web) above"
        )
    )]
    fn read(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("could not read '{}'", path.display()))?;
        Ok(Self {
            text: without_bom(&text).to_owned(),
        })
    }

    /// Read from its json5 and md blocks alone: no naga parse, no import resolved.
    fn declaration(&self) -> Result<EntryDeclaration> {
        Ok(self.parse()?.declaration())
    }
}

/// A Brick's blocks, parsed once for all that is asked of it: what it declares, imports and
/// places, and its interface.
pub struct ParsedBrick(DeclaredCode<BrickDeclaration>);

impl ParsedBrick {
    /// What it declares of its entry.
    pub fn declaration(&self) -> EntryDeclaration {
        self.0.entry_declaration()
    }

    /// The modules its code imports, each once: no import resolved, no naga parse.
    pub fn imported_modules(&self) -> Result<Vec<ModulePath>> {
        imported_modules(&self.0.wgsl).context("in the wgsl block")
    }

    /// The entries its inputs place as their default functions
    /// (`slots::InputSlot::default_function`), read from its json5 block alone: no naga parse, no
    /// import resolved.
    pub fn default_functions(&self) -> Result<Vec<LibraryEntryId>> {
        let (declared, default_functions) =
            declared_inputs(&self.0.declaration.inputs).context("in the json5 block")?;
        let inputs = input_slots(&declared, default_functions)?;
        Ok((inputs.into_iter())
            .filter_map(|input| input.default_function)
            .collect())
    }

    /// [`SceneFormat::interface`], its code verified ([`read_brick`]), its imports resolved
    /// through `modules`, its holder's.
    pub fn interface_with(
        &self,
        modules: &SharedModuleResolver,
    ) -> Result<(Interface, Vec<Error>)> {
        Ok((
            verified(brick_of(&self.0, modules)?)?.interface(),
            Vec::new(),
        ))
    }
}

impl BrickText {
    /// Its blocks parsed: no naga parse, no import resolved.
    pub fn parse(&self) -> Result<ParsedBrick> {
        Ok(ParsedBrick(read_declared_code(&self.text)?))
    }

    /// [`SceneFormat::load`], its imports resolved through `modules`, its holder's. Its code is
    /// not verified: the compile composing it does.
    pub fn load_with(&self, scene_name: &str, modules: &SharedModuleResolver) -> Result<Loaded> {
        let brick = Arc::new(read_unverified_brick(&self.text, modules)?);
        let interface = brick.interface();
        let scene_name = scene_name.to_owned();
        Ok(Loaded {
            interface,
            warnings: Vec::new(),
            linkage: Linkage::Inlined(InlinedGraph::new(move |bound| {
                brick.graph(&scene_name, bound)
            })),
        })
    }
}

/// A Brick as its holder loads it: its text, and what its imports resolve through - a library its
/// packages, a project the copies of the modules its copy stores (`310-Module Imports.md`).
#[derive(Debug, Clone)]
pub struct BrickSource {
    pub text: BrickText,
    pub modules: SharedModuleResolver,
}

impl BrickText {
    /// It loaded with its imports resolved through `modules`, its holder's.
    pub fn with_modules(self, modules: SharedModuleResolver) -> BrickSource {
        BrickSource {
            text: self,
            modules,
        }
    }
}

/// Its code is verified only by the compile composing it: loading it parses no WGSL, so a holder
/// may load it on the UI thread.
impl SceneFormat for BrickSource {
    fn interface(&self) -> Result<(Interface, Vec<Error>)> {
        let brick = read_unverified_brick(&self.text.text, &self.modules)?;
        Ok((brick.interface(), Vec::new()))
    }

    /// Inlined: it is a ValueFunction, spliced into the shader of what reads it. Read once, its
    /// graph built for each placement.
    fn load(&self, scene_name: &str) -> Result<Loaded> {
        self.text.load_with(scene_name, &self.modules)
    }

    /// Its graph, as it is inlined ([`Brick::graph`]).
    async fn build_graph(
        &self,
        scene_name: &str,
        bound: &BoundSlots,
        _: &TaskContext,
    ) -> Result<(HirGraph, Vec<Error>)> {
        let brick = read_unverified_brick(&self.text.text, &self.modules)?;
        Ok((brick.graph(scene_name, &bound.types)?, Vec::new()))
    }
}

impl Brick {
    /// Its function labelled `scene_name`, each of its inputs a parameter of the graph - edited
    /// from the default it declares - its output the graph's. Each input `bound` binds is applied
    /// to the function of that type wired into it (`HirValueFunction::apply`). While none is, a
    /// Brick computing a single value of its role inputs is also that function, the output
    /// [`as_function_output`] names.
    pub fn graph(&self, scene_name: &str, bound: &BoundTypes) -> Result<HirGraph> {
        let mut function = self.function.clone();
        function.label = Some(scene_name.to_owned());
        for slot in &self.inputs {
            let id = &slot.contract.id;
            if let Some(SlotType::Leaf(wired)) = bound.type_of(id) {
                (function.apply(id.as_str(), wired))
                    .with_context(|| format!("applying what is wired into `{id}`"))?;
            }
        }
        // Refused where a function is wired into a role input, or it is none of a single value:
        // nothing reads it then.
        let mut as_function = function.passed_as_function().ok();
        let mut graph = HirGraph::new();
        for slot in &self.inputs {
            let id = slot.contract.id.as_str();
            let pin = function.input_pin(id)?;
            let mut declared = InputPin::new_typed(id, pin.pin_type());
            declared.label = slot.label.clone();
            declared.description = slot.description.clone();
            if let Some(default) = &slot.default {
                declared.default = Some(default.clone());
                declared.editing_spec = slot.editing_spec.clone();
            }
            graph.forward_input(&mut declared)?;
            let producer = declared.require_producer()?;
            pin.connect(producer.clone())?;
            if let Some(as_function) = &mut as_function
                && !slot.contract.plays_an_input_part()
            {
                as_function.input_pin(id)?.connect(producer)?;
            }
        }
        let output = self.output.contract.id.as_str();
        let computed = graph.add_node(function);
        graph.add_output(output, computed);
        if let Some(as_function) = as_function {
            let passed = graph.add_node(as_function);
            graph.add_output(as_function_output(output), passed);
        }
        Ok(graph)
    }
}

/// The Brick `text`, its code's imports resolved through `modules`, its holder's, and its code
/// verified against what it declares: a naga parse of it with every module it imports, which
/// errs naming its line.
pub fn read_brick(text: &str, modules: &SharedModuleResolver) -> Result<Brick> {
    verified(read_unverified_brick(text, modules)?)
}

/// `brick`, its code verified against what it declares.
fn verified(brick: Brick) -> Result<Brick> {
    brick.function.verify().context("in the wgsl block")?;
    Ok(brick)
}

/// [`read_brick`], its code left for the compile composing it to verify: parses no WGSL.
fn read_unverified_brick(text: &str, modules: &SharedModuleResolver) -> Result<Brick> {
    brick_of(&read_declared_code(text)?, modules)
}

/// The Brick of the blocks `code`, its code unverified.
fn brick_of(
    code: &DeclaredCode<BrickDeclaration>,
    modules: &SharedModuleResolver,
) -> Result<Brick> {
    let DeclaredCode {
        declaration, wgsl, ..
    } = code;
    let (declared, default_functions) =
        declared_inputs(&declaration.inputs).context("in the json5 block")?;
    let inputs = input_slots(&declared, default_functions)?;
    let output = match declaration.outputs.as_slice() {
        [output] => output,
        [] => {
            return Err(user_error!("the Brick declares no output").fix(
                r#"declare the one its code computes, in the json5 block: `outputs: [{id: "main", type: "Number"}]`"#,
            ));
        }
        outputs => {
            return Err(unsupported_error!("a Brick of {} outputs", outputs.len())
                .fix("declare a single output"));
        }
    };
    let computed_type = (output.computed_type())
        .with_context(|| format!("in the output `{}`", output.id))
        .context("in the json5 block")?;
    let reads = (declared.iter())
        .map(|input| {
            let in_input = || format!("in input `{}`", input.id);
            let encoding = input.shader_encoding().with_context(in_input)?;
            let form = input.slot_type().with_context(in_input)?.form().clone();
            Ok((input.id.clone(), ValueFunctionType { encoding, form }))
        })
        .collect::<Result<Vec<_>>>()
        .context("in the json5 block")?;
    let role_inputs: Vec<&str> = (declared.iter())
        .filter(|input| input.role.is_some())
        .map(|input| input.id.as_str())
        .collect();
    let function = HirValueFunction::new(
        wgsl,
        output.id.as_str(),
        computed_type.clone(),
        reads,
        modules.clone(),
    )
    .and_then(|function| function.with_role_inputs(&role_inputs))
    .context("in the wgsl block")?;
    let mut contract = OutputSlotContract::new(
        output.id.clone(),
        computed_type.leaf_type(),
        Produces::Fixed(computed_type.encoding),
    );
    if let Some(part) = output.role {
        if part.side() != Side::Output {
            return Err(user_error!("its output plays `{part}`, an input's part")
                .fix("give it the part of an output, or none"))
            .context("in the json5 block");
        }
        contract = contract.with_role(Role::Archetype(part));
    }
    let mut output_slot = OutputSlot::new(contract);
    if let Some(leaf) = output_slot.contract.leaf_mut() {
        leaf.carrier = Carrier::Code;
    }
    output_slot.label = output.label.clone();
    let brick = Brick {
        declaration: code.entry_declaration(),
        inputs,
        output: output_slot,
        function,
    };
    brick.interface().verify()?;
    Ok(brick)
}

/// The slots of the inputs `declared`, each function input's and role input's default function
/// the one of `default_functions` it declares, else its type's.
fn input_slots(
    declared: &[DeclaredInput],
    default_functions: Vec<Option<LibraryEntryId>>,
) -> Result<Vec<InputSlot>> {
    let slots = declared_input_slots(declared).context("in the json5 block")?;
    (slots.into_iter())
        .zip(default_functions)
        .map(|(mut slot, declared)| {
            // Its code calls what it reads.
            if let Some(leaf) = slot.contract.leaf_mut() {
                leaf.carrier = Carrier::Code;
            }
            let plays_an_input_part = slot.contract.plays_an_input_part();
            slot.default_function = match (declared, slot.contract.leaf()) {
                (Some(declared), _) => Some(declared),
                (None, Some(leaf)) if plays_an_input_part => {
                    role_default_function(&leaf.slot_type)?
                }
                (None, Some(leaf)) => type_default_function(&leaf.slot_type)?,
                (None, None) => None,
            };
            Ok(slot)
        })
        .collect()
}

/// The inputs `declared` declares, each with the entry its default function is, which a function
/// input, or a role input, declares as its `default`, named with its package - a role input's
/// value default is no string. Its errors name the input, not its line, as a particle rule's do.
fn declared_inputs(
    declared: &[serde_json::Value],
) -> Result<(Vec<DeclaredInput>, Vec<Option<LibraryEntryId>>)> {
    let mut inputs = Vec::new();
    let mut default_functions = Vec::new();
    for (index, input) in declared.iter().enumerate() {
        let named = || match input.get("id").and_then(serde_json::Value::as_str) {
            Some(id) => format!("in input `{id}`"),
            None => format!("in input number {}", index + 1),
        };
        let mut input = input.clone();
        let is_function = input.pointer("/type/parameters").is_some();
        let names_a_function = is_function
            || (input.get("role").is_some()
                && input
                    .get("default")
                    .is_some_and(serde_json::Value::is_string));
        let default_function = match input.as_object_mut() {
            Some(declaration) if names_a_function => match declaration.remove("default") {
                Some(serde_json::Value::String(reference)) => Some(
                    (reference.parse::<LibraryEntryId>())
                        .context("its default names no entry")
                        .with_context(named)?,
                ),
                Some(_) => {
                    return Err(user_error!("its default names no entry").fix(
                        r#"name the function it places with its package, `default: "coollab::Disk"`"#,
                    ))
                    .with_context(named);
                }
                None => None,
            },
            Some(_) | None => None,
        };
        inputs.push(serde_json::from_value(input).with_context(named)?);
        default_functions.push(default_function);
    }
    Ok((inputs, default_functions))
}

/// The json5 block. Unknown keys are refused, so a misspelt key errors rather than being ignored.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BrickDeclaration {
    /// Its [`EntryDeclaration::id`].
    #[serde(default)]
    id: Option<EntryId>,
    /// Its [`EntryDeclaration::name`].
    #[serde(default)]
    name: Option<String>,
    /// Its [`EntryMetadata::categories`].
    #[serde(default)]
    categories: Vec<String>,
    /// Its [`EntryMetadata::keywords`].
    #[serde(default)]
    keywords: Vec<String>,
    /// Each a [`DeclaredInput`] once its default function is taken out ([`declared_inputs`]).
    #[serde(default)]
    inputs: Vec<serde_json::Value>,
    outputs: Vec<DeclaredOutput>,
}

impl DeclaresEntry for BrickDeclaration {
    fn entry_keys(&self) -> EntryKeys<'_> {
        EntryKeys {
            id: self.id.as_ref(),
            name: self.name.as_deref(),
            categories: &self.categories,
            keywords: &self.keywords,
        }
    }
}

/// An output as the json5 block declares it, in the shape of an input ([`DeclaredInput`]): what
/// its WGSL function's signature cannot say.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DeclaredOutput {
    /// The name of the WGSL function computing it.
    id: SlotId,
    #[serde(default)]
    label: Option<String>,
    #[serde(rename = "type")]
    declared_type: DeclaredType,
    #[serde(default, with = "slots::archetype_part_by_name")]
    role: Option<ArchetypePart>,
    #[serde(default)]
    space: Option<DeclaredSpace>,
    #[serde(default)]
    alpha: Option<AlphaEncoding>,
    #[serde(default)]
    unit: Option<AngleUnit>,
}

impl DeclaredOutput {
    /// What its function computes: the 32-bit encoding its code returns it in, as declared
    /// (`DeclaredEncoding::shader_encoding`).
    fn computed_type(&self) -> Result<ValueFunctionType> {
        let encoding = self.declared_type.encoding(DeclaredEncoding {
            space: self.space,
            alpha: self.alpha,
            unit: self.unit,
        })?;
        let leaf = self.declared_type.leaf_type(&encoding)?;
        Ok(ValueFunctionType {
            encoding: encoding.shader_encoding(&leaf)?,
            form: leaf.form().clone(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use slots::{Form, ValueType};
    use std::collections::BTreeSet;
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
    outputs: [{id: "main", type: {parameters: [{id: "p", type: "Position2D"}], returns: "SignedDistance"}}],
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
    outputs: [{id: "main", type: "Color", space: "LinearSrgb", alpha: "Premultiplied"}],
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
        {id: "color", type: "Color", space: "LinearSrgb", alpha: "Premultiplied", role: "modifier.input"},
    ],
    outputs: [{id: "main", type: "Color", space: "LinearSrgb", alpha: "Premultiplied", role: "modifier.output"}],
}
```

```wgsl
fn main() -> vec4f {
    let c = color();
    return vec4f(c.a - c.rgb, c.a);
}
```
"#;

    fn read(text: &str) -> Result<Brick> {
        read_brick(text, &SharedModuleResolver::none())
    }

    #[test]
    fn a_brick_computing_a_function_takes_its_parameters() {
        let brick = read(DISK).unwrap();
        let computed = brick.computed_type();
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
    }

    /// `fn main()`: it takes no argument.
    #[test]
    fn a_brick_computing_a_single_value_takes_no_argument() {
        let computed = read(WHITE).unwrap().computed_type().clone();
        assert_eq!(computed.form, Form::Value);
        assert_eq!(computed.encoding.value_type(), ValueType::Color);
        assert!(read(&WHITE.replace("fn main()", "fn main(p: vec2f)")).is_err());
    }

    #[test]
    fn a_declared_output_with_no_function_of_its_id_is_refused() {
        let text = DISK.replace(r#"{id: "main", type"#, r#"{id: "distance", type"#);
        assert!(read(&text).is_err());
        let renamed = text.replace("fn main(", "fn distance(");
        assert_eq!(read(&renamed).unwrap().function.function_name(), "distance");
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

    /// Its parameters are matched by their ids: an argument of another name is refused, naming
    /// the parameter it should be.
    #[test]
    fn main_naming_its_argument_otherwise_than_its_parameter_is_refused() {
        let renamed = DISK
            .replace("p: vec2f", "q: vec2f")
            .replace("length(p)", "length(q)");
        let error = read(&renamed).unwrap_err().to_string();
        assert!(error.contains("`p`"), "{error}");
    }

    #[test]
    fn a_function_returning_another_type_than_declared_is_refused() {
        let text = DISK
            .replace("-> f32", "-> vec4f")
            .replace("length(p) - radius()", "vec4f(1.0)");
        assert!(read(&text).is_err());
    }

    #[test]
    fn a_colour_output_declaring_no_space_is_refused() {
        assert!(read(&WHITE.replace(r#", space: "LinearSrgb""#, "")).is_err());
    }

    /// A colour declaring the alpha its code returns has one; one declaring none is opaque.
    #[test]
    fn a_colour_output_declaring_its_alpha_has_one() {
        let computed = read(WHITE).unwrap().computed_type().clone();
        assert!(computed.leaf_type().wrappers().with_alpha);
        let opaque = read(&WHITE.replace(r#", alpha: "Premultiplied""#, ""))
            .unwrap()
            .computed_type()
            .clone();
        assert!(!opaque.leaf_type().wrappers().with_alpha);
    }

    /// A function's encoding is what it returns', declared with it.
    #[test]
    fn an_encoding_beside_a_function_type_is_refused() {
        let image = WHITE.replace(
            r#"type: "Color", space: "LinearSrgb", alpha: "Premultiplied""#,
            r#"type: {parameters: [{id: "p", type: "Position2D"}], returns: "Color"}, space: "LinearSrgb""#,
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
                r#"{id: "shape", type: {parameters: [{id: "position", type: "Position2D"}], returns: "SignedDistance"}, default: "coollab::Disk"},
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
                r#"inputs: [{id: "image", type: {parameters: [{id: "uv", type: "Position2D"}], returns: {type: "Color", space: "LinearSrgb", alpha: "Premultiplied"}}}],
    outputs:"#,
            )
            .replace(
                r#"type: "Color", space: "LinearSrgb", alpha: "Premultiplied"}]"#,
                r#"type: {parameters: [{id: "p", type: "Position2D"}], returns: {type: "Color", space: "LinearSrgb", alpha: "Premultiplied"}}}]"#,
            )
            .replace("fn main()", "fn main(p: vec2f)")
            .replace("vec4f(1.0)", "image(p)");
        let brick = read(&invert).unwrap();
        assert_eq!(
            default_of(&brick.inputs[0]).as_deref(),
            Some("coollab::Checkerboard")
        );
        // Read from its declarations alone, as a user's file imported is, whose imports the
        // project does not hold yet: code that does not compile changes nothing.
        let unresolved = invert.replace("image(p)", "missing_import(p)");
        assert!(read(&unresolved).is_err());
        let text = BrickText { text: unresolved };
        let defaults = text.parse().unwrap().default_functions().unwrap();
        assert_eq!(defaults, ["coollab::Checkerboard".parse().unwrap()]);
    }

    /// An unwired role input of a single value places its type's function - an image for a
    /// colour - or the one its `default` names; a number keeps its value.
    #[test]
    fn a_role_input_places_a_function_by_its_type() {
        let brick = read(INVERT).unwrap();
        assert_eq!(
            default_of(&brick.inputs[0]).as_deref(),
            Some("coollab::Checkerboard")
        );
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
        assert!(sine.inputs[0].default.is_some());
    }

    #[test]
    fn an_output_playing_an_inputs_part_is_refused() {
        let text = INVERT.replace(r#"role: "modifier.output""#, r#"role: "modifier.input""#);
        assert!(read(&text).is_err());
    }

    /// The default function `input` places, as it is written.
    fn default_of(input: &InputSlot) -> Option<String> {
        input.default_function.as_ref().map(ToString::to_string)
    }

    /// A Brick computing a single value of a role input is also the function of it, while what is
    /// wired into the role input is no function.
    #[test]
    fn a_brick_of_a_role_input_is_also_its_function() {
        let outputs = |bound: &BoundTypes| {
            let graph = read(INVERT).unwrap().graph("invert", bound).unwrap();
            (graph.outputs().iter())
                .map(|(name, _)| name.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(outputs(&BoundTypes::default()).len(), 2);
        let image = SlotType::Leaf(slots::LeafType::COLOR_IMAGE);
        let lifted = BoundTypes::binding(SlotId::new("color").unwrap(), image);
        assert_eq!(outputs(&lifted), ["main"]);
    }

    /// Its graph compiles as the app compiles a scene's: its function baked at the root.
    #[test]
    fn its_graph_compiles() {
        let image = WHITE.replace(
            r#"type: "Color", space: "LinearSrgb", alpha: "Premultiplied"}]"#,
            r#"type: {parameters: [{id: "p", type: "Position2D"}], returns: {type: "Color", space: "LinearSrgb", alpha: "Premultiplied"}}}]"#,
        )
        .replace("fn main()", "fn main(p: vec2f)");
        let brick = BrickText { text: image }.with_modules(SharedModuleResolver::none());
        let tasks = Tasks::new(Config {
            worker_stack_size: Some(shader_utils::NAGA_STACK_SIZE),
            ..Config::default()
        })
        .unwrap();
        let compiled = tasks.run_and_wait("compile", |task| async move {
            let (graph, _) = brick
                .build_graph("white", &BoundSlots::default(), &task)
                .await?;
            compiler::compile_root(Box::new(graph), &task).await
        });
        tasks.shutdown();
        compiled.unwrap();
    }
}
