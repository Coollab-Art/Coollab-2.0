//! A Brick file (`.clbbrick`): a scene whose content is WGSL code, placed as the ValueFunction it
//! computes - a shape, an image, a colour. A ```json5 block declares it, a ```wgsl block holds its
//! code, an optional ```md block documents it, read as `declared_code` reads them.
//!
//! The json5 block declares its `inputs` (`slots::DeclaredInput`s: a function input may name the
//! function an unwired one places by its package and its id, `default: "coollab::Disk"`), its
//! optional main `parameter` (`{id: "p", type: "Position2D"}`: the point its outputs are
//! computed at), every one of its `outputs`, and its `id`, `name`, `categories` and `keywords`.
//! An output is declared since WGSL cannot say its ValueType (an `f32`: a `SignedDistance` or a
//! `Number`?) nor its encoding (a colour's `space` and `alpha`, an angle's `unit`, as
//! `slots::DeclaredEncoding` reads them), in the shape an input is:
//! `outputs: [{id: "main", type: {value_type: "SignedDistance"}}]`, without the `parameters` the
//! main parameter gives it. Its id names the WGSL function computing it
//! (`main` by convention, never reserved), which takes the main parameter if there is one and
//! returns the output: `fn main(p: vec2f) -> f32`, of type `Position2D -> SignedDistance`;
//! without a parameter, `fn main() -> vec4f`, a single `Color`. Every other function is the
//! file's own helper. Its code reads an input by calling it by its id: `radius()`, `shape(p)`.

use crate::declared_code::{DeclaredCode, DeclaresEntry, EntryKeys, read_declared_code};
use crate::default_function::type_default_function;
use compiler::hir_graph::HirGraph;
use compiler::ir::{HirValueFunction, ValueFunctionType};
use compiler::pin::{InputPin, InputPinGroup};
use compiler::{BoundSlots, ModulePath, SharedModuleResolver, imported_modules};
use scene_format::{EntryDeclaration, FileFormat, Linkage, Loaded, ReadBy, SceneFormat};
use serde::{Deserialize, Serialize};
use slots::{
    AlphaEncoding, AngleUnit, Carrier, DeclaredEncoding, DeclaredInput, DeclaredSpace, EntryId,
    Form, InputSlot, Interface, LeafType, LibraryEntryId, OutputSlot, OutputSlotContract,
    Parameter, Parameters, Produces, SlotId, declared_input_slots,
};
use std::path::Path;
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
    /// A function input's `default_function` is the one it declares, else its type's
    /// ([`type_default_function`]).
    pub inputs: Vec<InputSlot>,
    pub output: OutputSlot,
    /// What computes its output, each input a pin of it.
    pub function: HirValueFunction,
}

impl Brick {
    /// What its output computes: `Position2D -> SignedDistance` for a shape.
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
        let brick = read_unverified_brick(&self.text, modules)?;
        Ok(Loaded {
            interface: brick.interface(),
            warnings: Vec::new(),
            linkage: Linkage::Inlined(brick.graph(scene_name)?),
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

    /// Inlined: it is a ValueFunction, spliced into the shader of what reads it. Read once.
    fn load(&self, scene_name: &str) -> Result<Loaded> {
        self.text.load_with(scene_name, &self.modules)
    }

    /// Its graph, as it is inlined ([`Brick::graph`]).
    async fn build_graph(
        &self,
        scene_name: &str,
        _: &BoundSlots,
        _: &TaskContext,
    ) -> Result<(HirGraph, Vec<Error>)> {
        let brick = read_unverified_brick(&self.text.text, &self.modules)?;
        Ok((brick.graph(scene_name)?, Vec::new()))
    }
}

impl Brick {
    /// Its function labelled `scene_name`, each of its inputs a parameter of the graph - edited
    /// from the default it declares - its output the graph's.
    pub fn graph(self, scene_name: &str) -> Result<HirGraph> {
        let Brick {
            inputs,
            output,
            mut function,
            ..
        } = self;
        let mut graph = HirGraph::new();
        function.label = Some(scene_name.to_owned());
        for slot in &inputs {
            let pin = function.input_pin(slot.contract.id.as_str())?;
            let mut declared = InputPin::new_typed(slot.contract.id.as_str(), pin.pin_type());
            declared.label = slot.label.clone();
            declared.description = slot.description.clone();
            if let Some(default) = &slot.default {
                declared.default = Some(default.clone());
                declared.editing_spec = slot.editing_spec.clone();
            }
            graph.forward_input(&mut declared)?;
            pin.connect(declared.require_producer()?)?;
        }
        let computed = graph.add_node(function);
        graph.add_output(output.contract.id.as_str(), computed);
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
    let form = match declaration.parameter.clone() {
        Some(parameter) => Form::Function {
            parameters: Parameters::new(vec![parameter]).context("in the json5 block")?,
        },
        None => Form::Value,
    };
    let output = match declaration.outputs.as_slice() {
        [output] => output,
        [] => {
            return Err(user_error!("the Brick declares no output").fix(
                r#"declare the one its code computes, in the json5 block: `outputs: [{id: "main", type: {value_type: "SignedDistance"}}]`"#,
            ));
        }
        outputs => {
            return Err(unsupported_error!("a Brick of {} outputs", outputs.len())
                .fix("declare a single output"));
        }
    };
    let computed_type = (output.computed_type(form))
        .with_context(|| format!("in the output `{}`", output.id))
        .context("in the json5 block")?;
    let reads = (declared.iter())
        .map(|input| {
            let encoding =
                (input.shader_encoding()).with_context(|| format!("in input `{}`", input.id))?;
            let form = input.slot_type.form().clone();
            Ok((input.id.clone(), ValueFunctionType { encoding, form }))
        })
        .collect::<Result<Vec<_>>>()
        .context("in the json5 block")?;
    let function = HirValueFunction::new(
        wgsl,
        output.id.as_str(),
        computed_type.clone(),
        reads,
        modules.clone(),
    )
    .context("in the wgsl block")?;
    let mut output_slot = OutputSlot::new(OutputSlotContract::new(
        output.id.clone(),
        computed_type.leaf_type(),
        Produces::Fixed(computed_type.encoding),
    ));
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

/// The slots of the inputs `declared`, each function input's default function the one of
/// `default_functions` it declares, else its type's.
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
            slot.default_function = match (declared, slot.contract.leaf()) {
                (Some(declared), _) => Some(declared),
                (None, Some(leaf)) => type_default_function(&leaf.slot_type)?,
                (None, None) => None,
            };
            Ok(slot)
        })
        .collect()
}

/// The inputs `declared` declares, each with the entry its default function is, which a function
/// input declares as its `default`, named with its package. Its errors name the input, not its
/// line, as a particle rule's do.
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
        let default_function = match input.as_object_mut() {
            Some(declaration) if is_function => match declaration.remove("default") {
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
    /// What each output's function takes: none for a single value.
    #[serde(default)]
    parameter: Option<Parameter>,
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
/// its WGSL function's return type cannot say.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DeclaredOutput {
    /// The name of the WGSL function computing it.
    id: SlotId,
    #[serde(default)]
    label: Option<String>,
    /// Of no `parameters`: the Brick's main parameter gives them.
    #[serde(rename = "type")]
    slot_type: LeafType,
    #[serde(default)]
    space: Option<DeclaredSpace>,
    /// A colour's `with_alpha`'s.
    #[serde(default)]
    alpha: Option<AlphaEncoding>,
    #[serde(default)]
    unit: Option<AngleUnit>,
}

impl DeclaredOutput {
    /// What its function computes, a function of `form`: the 32-bit encoding its code returns it
    /// in, as declared ([`DeclaredEncoding::shader_encoding`]).
    fn computed_type(&self, form: Form) -> Result<ValueFunctionType> {
        if *self.slot_type.form() != Form::Value {
            return Err(user_error!("its type declares parameters").fix(
                r#"remove them: what every output is computed at is the Brick's `parameter`, `parameter: {id: "p", type: "Position2D"}`"#,
            ));
        }
        let declared = DeclaredEncoding {
            space: self.space,
            alpha: self.alpha,
            unit: self.unit,
        };
        Ok(ValueFunctionType {
            encoding: declared.shader_encoding(&self.slot_type)?,
            form,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use slots::ValueType;
    use std::collections::BTreeSet;
    use tasks::{Config, Tasks};

    const DISK: &str = r#"
```md
A disk.
```

```json5
{
    inputs: [
        {id: "radius", type: {value_type: "Number"}, default: 0.5},
    ],
    parameter: {id: "p", type: "Position2D"},
    outputs: [{id: "main", type: {value_type: "SignedDistance"}}],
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
    outputs: [{id: "main", type: {value_type: "Color", with_alpha: true}, space: "LinearSrgb", alpha: "Premultiplied"}],
}
```

```wgsl
fn main() -> vec4f {
    return vec4f(1.0);
}
```
"#;

    #[test]
    fn a_brick_with_a_main_parameter_is_a_function_of_it() {
        let brick = read_brick(DISK, &SharedModuleResolver::none()).unwrap();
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

    #[test]
    fn a_brick_without_a_main_parameter_is_a_single_value() {
        let computed = read_brick(WHITE, &SharedModuleResolver::none())
            .unwrap()
            .computed_type()
            .clone();
        assert_eq!(computed.form, Form::Value);
        assert_eq!(computed.encoding.value_type(), ValueType::Color);
    }

    #[test]
    fn a_declared_output_with_no_function_of_its_id_is_refused() {
        let text = DISK.replace(r#"{id: "main", type"#, r#"{id: "distance", type"#);
        assert!(read_brick(&text, &SharedModuleResolver::none()).is_err());
        let renamed = text.replace("fn main(", "fn distance(");
        assert_eq!(
            read_brick(&renamed, &SharedModuleResolver::none())
                .unwrap()
                .function
                .function_name(),
            "distance"
        );
    }

    /// Refused on the line of the function, in the file.
    #[test]
    fn a_function_taking_another_parameter_than_declared_is_refused() {
        let error = read_brick(
            &DISK.replace("p: vec2f", "p: vec3f"),
            &SharedModuleResolver::none(),
        )
        .unwrap_err()
        .to_string();
        let line = DISK
            .lines()
            .position(|line| line.starts_with("fn main"))
            .unwrap()
            + 1;
        assert!(error.contains(&format!("line {line}")), "{error}");
        assert!(
            read_brick(&DISK.replace("p: vec2f", ""), &SharedModuleResolver::none()).is_err(),
            "no argument"
        );
    }

    #[test]
    fn a_function_returning_another_type_than_declared_is_refused() {
        let text = DISK
            .replace("-> f32", "-> vec4f")
            .replace("length(p) - radius()", "vec4f(1.0)");
        assert!(read_brick(&text, &SharedModuleResolver::none()).is_err());
    }

    #[test]
    fn a_colour_output_declaring_no_encoding_is_refused() {
        assert!(
            read_brick(
                &WHITE.replace(r#", space: "LinearSrgb""#, ""),
                &SharedModuleResolver::none()
            )
            .is_err()
        );
    }

    /// A colour's alpha is declared as an input's is: `with_alpha` in its type, and the `alpha`
    /// its code returns it in; an opaque colour declares neither.
    #[test]
    fn a_colour_output_declares_its_alpha_as_an_input_does() {
        let no_alpha = WHITE.replace(r#", alpha: "Premultiplied""#, "");
        assert!(read_brick(&no_alpha, &SharedModuleResolver::none()).is_err());
        let opaque = no_alpha.replace(", with_alpha: true", "");
        let computed = read_brick(&opaque, &SharedModuleResolver::none())
            .unwrap()
            .computed_type()
            .clone();
        assert!(!computed.leaf_type().wrappers().with_alpha);
        let alpha_of_no_alpha = WHITE.replace(", with_alpha: true", "");
        assert!(read_brick(&alpha_of_no_alpha, &SharedModuleResolver::none()).is_err());
    }

    /// Its main parameter gives an output its parameters.
    #[test]
    fn an_output_declaring_parameters_is_refused() {
        let text = DISK.replace(
            r#"type: {value_type: "SignedDistance"}}"#,
            r#"type: {value_type: "SignedDistance", parameters: [{id: "q", type: "Position2D"}]}}"#,
        );
        assert!(read_brick(&text, &SharedModuleResolver::none()).is_err());
    }

    #[test]
    fn a_helper_function_is_no_output() {
        let text = DISK
            .replace("fn main", "fn edge(d: f32) -> f32 { return d; }\nfn main")
            .replace(
                "return length(p) - radius();",
                "return edge(length(p) - radius());",
            );
        let interface = read_brick(&text, &SharedModuleResolver::none())
            .unwrap()
            .interface();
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
                r#"{id: "radius", type: {value_type: "Number"}, default: 0.5},"#,
                r#"{id: "shape", type: {value_type: "SignedDistance", parameters: [{id: "position", type: "Position2D"}]}, default: "coollab::Disk"},
        {id: "thickness", type: {value_type: "Number"}, default: 0.05},"#,
            )
            .replace("length(p) - radius()", "abs(shape(p)) - thickness()");
        let brick = read_brick(&outline, &SharedModuleResolver::none()).unwrap();
        assert_eq!(
            default_of(&brick.inputs[0]).as_deref(),
            Some("coollab::Disk")
        );
        assert_eq!(brick.inputs[1].default_function, None);
        let not_a_name = outline.replace(r#"default: "coollab::Disk""#, "default: 1");
        assert!(read_brick(&not_a_name, &SharedModuleResolver::none()).is_err());
        let unqualified = outline.replace(r#"default: "coollab::Disk""#, r#"default: "Disk""#);
        assert!(read_brick(&unqualified, &SharedModuleResolver::none()).is_err());
        let unknown = outline.replace(r#"default: "coollab::Disk""#, r#"default: "nope::Disk""#);
        assert!(read_brick(&unknown, &SharedModuleResolver::none()).is_err());
        let its_own = outline.replace(r#"default: "coollab::Disk""#, r#"default: "user::Star""#);
        let its_own = read_brick(&its_own, &SharedModuleResolver::none()).unwrap();
        assert_eq!(
            default_of(&its_own.inputs[0]).as_deref(),
            Some("user::Star")
        );
    }

    /// A function input declaring no default places its type's.
    #[test]
    fn a_function_input_declaring_no_default_takes_its_types() {
        let invert = WHITE
            .replace(
                "outputs:",
                r#"inputs: [{id: "image", type: {value_type: "Color", parameters: [{id: "uv", type: "Position2D"}], with_alpha: true}, space: "LinearSrgb", alpha: "Premultiplied"}],
    parameter: {id: "p", type: "Position2D"},
    outputs:"#,
            )
            .replace("fn main()", "fn main(p: vec2f)")
            .replace("vec4f(1.0)", "image(p)");
        let brick = read_brick(&invert, &SharedModuleResolver::none()).unwrap();
        assert_eq!(
            default_of(&brick.inputs[0]).as_deref(),
            Some("coollab::Checkerboard")
        );
        // Read from its declarations alone, as a user's file imported is, whose imports the
        // project does not hold yet: code that does not compile changes nothing.
        let unresolved = invert.replace("image(p)", "missing_import(p)");
        assert!(read_brick(&unresolved, &SharedModuleResolver::none()).is_err());
        let text = BrickText { text: unresolved };
        let defaults = text.parse().unwrap().default_functions().unwrap();
        assert_eq!(defaults, ["coollab::Checkerboard".parse().unwrap()]);
    }

    /// The default function `input` places, as it is written.
    fn default_of(input: &InputSlot) -> Option<String> {
        input.default_function.as_ref().map(ToString::to_string)
    }

    /// Its graph compiles as the app compiles a scene's: its function baked at the root.
    #[test]
    fn its_graph_compiles() {
        let image = WHITE
            .replace(
                "outputs:",
                r#"parameter: {id: "p", type: "Position2D"}, outputs:"#,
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
