//! A Brick file (`.clbbrick`): a scene whose content is WGSL code, placed as the ValueFunctions it
//! computes - a shape, an image, a colour, a force. A ```json5 block declares it, a ```wgsl block
//! holds its code, an optional ```md block documents it, read as `declared_code` reads them.
//!
//! The json5 block declares its `inputs` (`slots::DeclaredInput`s), its `outputs`, and its `id`,
//! `name`, `categories` and `keywords`. An output is declared since WGSL cannot say its ValueType
//! (an `f32`: a `SignedDistance` or a `Number`?) nor its encoding (a colour's `space` and `alpha`,
//! an angle's `unit`), in the shape an input is: `type: "Number"` for a single value,
//! `type: {parameters: [{id: "p", type: "Position2D"}], returns: "SignedDistance"}` for a function,
//! what it returns declared with its encoding where it has a choice
//! (`returns: {type: "Color", space: "LinearSrgb", alpha: "Premultiplied"}`). Its id names the WGSL
//! function computing it (`main` by convention, never reserved), whose signature is its type: one
//! argument per parameter, named after it, returning the value - `fn main(p: vec2f) -> f32`, or
//! `fn main() -> f32` for a single value (`315-Lifting and the Domain Rule.md`). Every other
//! function is the file's own helper. Its code reads an input by calling it by its id:
//! `radius()`, `shape(p)`.
//!
//! An input or an output may play an archetype's part (`role: "modifier.input"`). A function
//! wired into an input reading one value is lifted, the Brick then computing over its parameters
//! (a noise into a disk's radius), or for a role input, called at the value the Brick computes
//! from it by the domain rule (a shape into a point turned) - `slots::Application`. An unwired
//! role input places a function, as a function input does: the entry its `default` names
//! (`default: "coollab::Disk"`), else its type's (`default_function`). A Brick computing a single
//! value is also the function of its role inputs, which a reader of such a function takes while
//! nothing is wired into them (`scene_format::InlinedOutput::FunctionOfRoleInputs`).
//!
//! An output may instead play a simulation role (`role: "force"`, `slots::SimulationRole`): its
//! parameters and the members it returns are declared by role, each named and typed as its role
//! is ([`DeclaredRuleOutput`]), its role's options in an object of the role's name
//! (`constraint: {hard: true}`), and the Brick's own per-element values in its `attributes`. A
//! particle scene calls each where its pipeline calls that stage ([`Brick::rule`]); a graph wires
//! those that are a value function of what it knows - a force of the position a
//! `Position2D -> Displacement2D` vector field - and refuses the others on a wire, naming their
//! role. A Brick none of whose outputs a graph wires is placed in a particle scene only
//! ([`EntryKind::Rule`]). An input of such a Brick may name a ValueType without its dimension -
//! `"Direction"`, `"Vector"` (`slots::ValueTypeFamily`) - which each dimension reads as its own,
//! its default written as a 2D or a 3D value: a 2D one gets a z of 0 in 3D, a 3D one loses its z
//! in 2D; a `"Direction"` declares the `space` a 3D one is read in (`"World"`), which a 2D one
//! ignores.

use crate::EntryKind;
use crate::declared_code::{DeclaredCode, DeclaresEntry, EntryKeys, read_declared_code};
use crate::default_function::{role_default_function, type_default_function};
use compiler::hir_graph::HirGraph;
use compiler::ir::{HirValueFunction, ValueFunctionType};
use compiler::particles::{
    ConstraintOptions, DeclaredAttribute, Dimension, Need, NeighborReach, ParticleRuleSource,
    PerDimension, ReflectedRule, RuleOutput, reflect_rule, rule_built_ins_outside_a_system_wgsl,
};
use compiler::pin::{InputPin, InputPinGroup};
use compiler::{BoundSlots, ModulePath, SharedModuleResolver, imported_modules};
use scene_format::{
    EntryDeclaration, FileFormat, InlinedGraph, InlinedOutput, Linkage, Loaded, ReadBy,
    SceneFormat, SceneId,
};
use serde::{Deserialize, Serialize};
use slots::prelude::FrequencyValue;
use slots::{
    AlphaEncoding, AngleUnit, ArchetypePart, BoundTypes, Carrier, DeclaredEncoding,
    DeclaredFunction, DeclaredInput, DeclaredSpace, DeclaredType, DeclaredValue, DeclaredValueType,
    ElementRole, EntryId, Form, InputKind, InputSlot, Interface, LeafType, LibraryEntryId,
    OutputPart, OutputSlot, OutputSlotContract, Parameter, Produces, Role, SimulationFunction,
    SimulationRole, SimulationValue, SlotId, SlotType, ValueRole, ValueType, ValueTypeFamily,
    Whose, declared_input_slots,
};
use std::borrow::Cow;
use std::hash::{Hash, Hasher};
use std::num::NonZeroU32;
use std::path::Path;
use std::sync::{Arc, OnceLock};
use strum::IntoEnumIterator;
use tasks::TaskContext;
use utils::{Error, Result, ResultExt, unsupported_error, user_error, without_bom};

utils::hex_id!(
    /// Identifies a Brick of a project playing simulation roles, as a particle scene places it:
    /// the id of the entry holding it, written the same, typed apart from a scene's so that
    /// placing it as a rule cannot be mistaken for calling it as a scene.
    RuleId,
    "rule"
);

impl RuleId {
    /// The rule the project's entry `entry` holds.
    pub const fn of_entry(entry: SceneId) -> Self {
        Self::from_raw(entry.raw())
    }

    /// The id of the project's entry holding it.
    pub const fn entry(self) -> SceneId {
        SceneId::from_raw(self.raw())
    }
}

/// A Brick file as a library entry holds it and a project copies it: its text, reading no other
/// file. Equal, and hashed, by its text alone.
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
pub struct BrickText {
    text: String,
    /// [`ParsedBrick::entry_kind`], worked out the first time it is asked.
    #[serde(skip)]
    #[schemars(skip)]
    entry_kind: OnceLock<Result<EntryKind>>,
}

impl PartialEq for BrickText {
    fn eq(&self, other: &Self) -> bool {
        self.text == other.text
    }
}

impl Eq for BrickText {}

impl Hash for BrickText {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.text.hash(state);
    }
}

/// A Brick file read: what it declares, and its code, verified by [`read_brick`] only.
#[derive(Debug, Clone)]
pub struct Brick {
    pub declaration: EntryDeclaration,
    /// As a graph reads them, a ValueType named without its dimension read as its 2D one. A
    /// function input's, or a role input's, `default_function` is the one it declares, else its
    /// type's ([`role_default_function`]). None for a Brick none of whose outputs a graph wires:
    /// no pin of it reads them.
    pub inputs: Vec<InputSlot>,
    pub outputs: Vec<BrickOutput>,
    /// Its outputs playing simulation roles, as a particle system calls them; `None` for a Brick
    /// playing none.
    pub rule: Option<ParticleRuleSource>,
}

/// An output of a Brick, as a graph places it.
#[derive(Debug, Clone)]
pub struct BrickOutput {
    pub slot: OutputSlot,
    /// What computes it, each input a pin of it, as declared: applied to what is wired into it
    /// where it is placed ([`Brick::graph`]). `None` for an output playing a simulation role that
    /// means nothing on a wire (`emit_count`), which a graph refuses to wire.
    pub function: Option<HirValueFunction>,
}

impl Brick {
    pub fn interface(&self) -> Interface {
        Interface {
            inputs: self.inputs.clone(),
            outputs: (self.outputs.iter())
                .map(|output| output.slot.clone())
                .collect(),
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
        Ok(Self::new(without_bom(&text).to_owned()))
    }

    /// Read from its json5 and md blocks alone: no naga parse, no import resolved.
    fn declaration(&self) -> Result<EntryDeclaration> {
        Ok(self.parse()?.declaration())
    }
}

/// A Brick's blocks, parsed once for all that is asked of it: what it declares, imports and
/// places, and its interface. Each output is told a plain one or one playing a simulation role as
/// it is parsed, so a misspelt role fails the parse.
pub struct ParsedBrick {
    code: DeclaredCode<BrickDeclaration>,
    outputs: Vec<DeclaredOutputKind>,
}

impl ParsedBrick {
    /// What it declares of its entry.
    pub fn declaration(&self) -> EntryDeclaration {
        self.code.entry_declaration()
    }

    /// What it is, read from its json5 block alone: a rule when one of its outputs plays a
    /// simulation role, which a particle scene places as one, also placeable as a scene when a
    /// graph wires one of its outputs.
    pub fn entry_kind(&self) -> Result<EntryKind> {
        if !(self.outputs.iter()).any(|output| matches!(output, DeclaredOutputKind::PlayingRole(_)))
        {
            return Ok(EntryKind::Scene);
        }
        let reads_an_image = reads_an_image(&self.inputs_in(Dimension::Two)?);
        let placeable_as_scene = (self.outputs.iter()).any(|output| match output {
            DeclaredOutputKind::Plain(_) => true,
            DeclaredOutputKind::PlayingRole(output) => {
                matches!(wired_as(output, reads_an_image), WiredAs::Function(_))
            }
        });
        Ok(EntryKind::Rule { placeable_as_scene })
    }

    /// The modules its code imports, each once: no import resolved, no naga parse.
    pub fn imported_modules(&self) -> Result<Vec<ModulePath>> {
        imported_modules(&self.code.wgsl).context("in the wgsl block")
    }

    /// The entries its inputs place as their default functions
    /// (`slots::InputSlot::default_function`), read from its json5 block alone: no naga parse, no
    /// import resolved. A Brick none of whose outputs a graph wires lists its inputs' too: they
    /// are the rule's, which places them.
    pub fn default_functions(&self) -> Result<Vec<LibraryEntryId>> {
        let inputs = (self.inputs_in(Dimension::Two))?;
        Ok((inputs.into_iter())
            .filter_map(|input| input.default_function)
            .collect())
    }

    /// [`SceneFormat::interface`], its code verified ([`read_brick`]), its imports resolved
    /// through `modules`, its holder's; and the rule its outputs playing simulation roles make,
    /// reflected - naga validates its code in each dimension - `None` for a Brick playing none.
    pub fn interface_and_rule_with(
        &self,
        modules: &SharedModuleResolver,
    ) -> Result<(Interface, Option<ReflectedRule>)> {
        let brick = brick_of(self, modules)?;
        verify_functions(&brick)?;
        let rule = (brick.rule.as_ref()).map(reflect_rule).transpose()?;
        Ok((brick.interface(), rule))
    }

    /// Its inputs as `dimension` reads them.
    fn inputs_in(&self, dimension: Dimension) -> Result<Vec<InputSlot>> {
        let (declared, default_functions) =
            declared_inputs(&self.code.declaration.inputs, dimension)
                .context("in the json5 block")?;
        input_slots(&declared, default_functions)
    }
}

impl BrickText {
    pub fn new(text: String) -> Self {
        Self {
            text,
            entry_kind: OnceLock::new(),
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// Its blocks parsed: no naga parse, no import resolved.
    pub fn parse(&self) -> Result<ParsedBrick> {
        parse_brick(&self.text)
    }

    /// [`ParsedBrick::entry_kind`], parsing it the first time only.
    pub fn entry_kind(&self) -> Result<EntryKind> {
        (self.entry_kind)
            .get_or_init(|| self.parse()?.entry_kind())
            .clone()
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
            linkage: Linkage::Inlined(InlinedGraph::new(move |bound, output| {
                brick.graph(&scene_name, bound, output)
            })),
        })
    }

    /// The rule its outputs playing simulation roles make ([`read_rule_source`]), reflected - its
    /// code read once per dimension, slow-ish - its imports resolved through `modules`, its
    /// holder's.
    pub fn reflect_rule(&self, modules: &SharedModuleResolver) -> Result<ReflectedRule> {
        reflect_rule(&read_rule_source(&self.text, modules)?)
    }

    /// It loaded with its imports resolved through `modules`, its holder's.
    pub fn with_modules(self, modules: SharedModuleResolver) -> BrickSource {
        BrickSource {
            text: self,
            modules,
        }
    }
}

/// The pins of a UiNode placing `rule` in a particle scene of `dimension`: its inputs there;
/// `None` where it does not compile.
pub fn rule_interface(rule: &ReflectedRule, dimension: Dimension) -> Option<Interface> {
    Some(Interface {
        inputs: rule.inputs(dimension)?.to_vec(),
        outputs: Vec::new(),
        functions: Vec::new(),
    })
}

/// A Brick as its holder loads it: its text, and what its imports resolve through - a library its
/// packages, a project the copies of the modules its copy stores (`310-Module Imports.md`).
#[derive(Debug, Clone)]
pub struct BrickSource {
    pub text: BrickText,
    pub modules: SharedModuleResolver,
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
        Ok((
            brick.graph(scene_name, &bound.types, InlinedOutput::Computed)?,
            Vec::new(),
        ))
    }
}

impl Brick {
    /// Its functions, labelled `scene_name`, each of its inputs a parameter of the graph - edited
    /// from the default it declares - and each output computed by a function of the graph. Each
    /// input `bound` binds is applied to the function of that type wired into it
    /// (`HirValueFunction::apply_wired`). Built as [`InlinedOutput::FunctionOfRoleInputs`], each is
    /// the function of its role inputs, which are its arguments: no parameter of the graph,
    /// whatever `bound` binds them to. An output no function computes is no output of the graph:
    /// nothing wires it.
    pub fn graph(
        &self,
        scene_name: &str,
        bound: &BoundTypes,
        output: InlinedOutput,
    ) -> Result<HirGraph> {
        let mut graph = HirGraph::new();
        if self.outputs.iter().all(|output| output.function.is_none()) {
            return Ok(graph);
        }
        let is_argument = |slot: &&InputSlot| {
            output == InlinedOutput::FunctionOfRoleInputs
                && slot.contract.input_kind() == InputKind::Role
        };
        let parameters: Vec<&InputSlot> = (self.inputs.iter())
            .filter(|slot| !is_argument(slot))
            .collect();
        let mut functions = Vec::new();
        for function_output in &self.outputs {
            let Some(function) = &function_output.function else {
                continue;
            };
            let mut function = function.clone();
            function.label = Some(scene_name.to_owned());
            for slot in &parameters {
                let id = &slot.contract.id;
                if let Some(SlotType::Leaf(wired)) = bound.type_of(id) {
                    (function.apply_wired(id.as_str(), wired))
                        .with_context(|| format!("applying what is wired into `{id}`"))?;
                }
            }
            if output == InlinedOutput::FunctionOfRoleInputs {
                function = function.as_function_of_role_inputs()?;
            }
            functions.push((function_output.slot.contract.id.as_str(), function));
        }
        // Every function takes the Brick's inputs: the first one's pins type the graph's.
        for slot in parameters {
            let id = slot.contract.id.as_str();
            let Some((_, first)) = functions.first_mut() else {
                break;
            };
            let mut declared = InputPin::new_typed(id, first.input_pin(id)?.pin_type());
            declared.label = slot.label.clone();
            declared.description = slot.description.clone();
            if let Some(default) = &slot.default {
                declared.default = Some(default.clone());
                declared.editing_spec = slot.editing_spec.clone();
            }
            graph.forward_input(&mut declared)?;
            let producer = declared.require_producer()?;
            for (_, function) in &mut functions {
                function.input_pin(id)?.connect(producer.clone())?;
            }
        }
        for (id, function) in functions {
            let computed = graph.add_node(function);
            graph.add_output(id, computed);
        }
        Ok(graph)
    }
}

/// The Brick `text`, its code's imports resolved through `modules`, its holder's, and its output
/// functions verified against what it declares: a naga parse of each with every module it
/// imports, which errs naming its line. The rule its outputs playing simulation roles make is
/// left unreflected ([`BrickText::reflect_rule`]).
pub fn read_brick(text: &str, modules: &SharedModuleResolver) -> Result<Brick> {
    let brick = read_unverified_brick(text, modules)?;
    verify_functions(&brick)?;
    Ok(brick)
}

/// The rule the Brick `text` makes of its outputs playing simulation roles, its code's imports
/// resolved through `modules`, unverified: reflecting it verifies it (`reflect_rule`). A user
/// error for a Brick playing none.
pub fn read_rule_source(text: &str, modules: &SharedModuleResolver) -> Result<ParticleRuleSource> {
    (read_unverified_brick(text, modules)?.rule).ok_or_else(|| {
        user_error!("the Brick plays no simulation role")
            .fix(r#"declare an output playing one: `outputs: [{role: "force"}]`"#)
    })
}

/// Verifies each of `brick`'s output functions against what it declares.
fn verify_functions(brick: &Brick) -> Result<()> {
    for output in &brick.outputs {
        if let Some(function) = &output.function {
            function.verify().context("in the wgsl block")?;
        }
    }
    Ok(())
}

/// [`read_brick`], its code left for the compile composing it to verify: parses no WGSL.
fn read_unverified_brick(text: &str, modules: &SharedModuleResolver) -> Result<Brick> {
    brick_of(&parse_brick(text)?, modules)
}

/// The blocks of the Brick `text`, each output told plain or playing a simulation role.
fn parse_brick(text: &str) -> Result<ParsedBrick> {
    let code: DeclaredCode<BrickDeclaration> = read_declared_code(text)?;
    let outputs = declared_outputs(&code.declaration.outputs).context("in the json5 block")?;
    Ok(ParsedBrick { code, outputs })
}

/// What the role an output declares is: an archetype's part, or a simulation role - each read
/// again by its output's declaration, into its own type.
#[derive(Clone, Copy)]
enum OutputRole {
    Archetype,
    Simulation,
}

impl OutputRole {
    /// The role written `name`: a simulation role's (`force`), or an output's archetype part
    /// (`modifier.output`).
    fn from_name(name: &str) -> Result<Self> {
        if name.parse::<SimulationRole>().is_ok() {
            return Ok(OutputRole::Simulation);
        }
        if let Ok(part) = ArchetypePart::from_name(name) {
            OutputPart::try_from(part)?;
            return Ok(OutputRole::Archetype);
        }
        let simulation_roles: Vec<String> = SimulationRole::iter()
            .map(|role| role.to_string())
            .collect();
        let parts: Vec<String> = (ArchetypePart::iter())
            .filter_map(|part| OutputPart::try_from(part).ok())
            .map(|part| part.part().to_string())
            .collect();
        Err(
            user_error!("`{name}` is no role an output plays").fix(format!(
                "write a simulation role - {} - or an archetype part - {}",
                simulation_roles.join(", "),
                parts.join(", ")
            )),
        )
    }
}

/// An output as the json5 block declares it.
enum DeclaredOutputKind {
    Plain(DeclaredOutput),
    PlayingRole(DeclaredRuleOutput),
}

/// The outputs `declared`, each told by its role.
fn declared_outputs(declared: &[serde_json::Value]) -> Result<Vec<DeclaredOutputKind>> {
    (declared.iter())
        .map(|output| {
            let named = || match output.get("id").and_then(serde_json::Value::as_str) {
                Some(id) => format!("in the output `{id}`"),
                None => "in an output".to_owned(),
            };
            let role = (output.get("role").and_then(serde_json::Value::as_str))
                .map(OutputRole::from_name)
                .transpose()
                .with_context(named)?;
            let output = output.clone();
            Ok(match role {
                Some(OutputRole::Simulation) => DeclaredOutputKind::PlayingRole(
                    serde_json::from_value(output).with_context(named)?,
                ),
                Some(OutputRole::Archetype) | None => {
                    DeclaredOutputKind::Plain(serde_json::from_value(output).with_context(named)?)
                }
            })
        })
        .collect()
}

/// The Brick of the blocks `parsed`, its code unverified.
fn brick_of(parsed: &ParsedBrick, modules: &SharedModuleResolver) -> Result<Brick> {
    let (declared, default_functions) =
        declared_inputs(&parsed.code.declaration.inputs, Dimension::Two)
            .context("in the json5 block")?;
    let inputs = input_slots(&declared, default_functions)?;
    let rule = rule_source(parsed, modules)?;
    let outputs = brick_outputs(parsed, &declared, reads_an_image(&inputs), modules)?;
    // Placed as a scene, a Brick none of whose outputs a graph wires has no pin its inputs reach:
    // they are its rule's, which a particle scene places.
    let has_wired_output = outputs.iter().any(|output| output.function.is_some());
    let brick = Brick {
        declaration: parsed.code.entry_declaration(),
        inputs: if has_wired_output { inputs } else { Vec::new() },
        outputs,
        rule,
    };
    brick.interface().verify()?;
    Ok(brick)
}

/// Whether one of `inputs` is an image, which a rule samples through functions a graph does not
/// declare.
fn reads_an_image(inputs: &[InputSlot]) -> bool {
    (inputs.iter())
        .any(|input| matches!(input.contract.slot_type(), SlotType::Leaf(leaf) if leaf.is_image()))
}

/// The rule the outputs of `parsed` playing simulation roles make, their code's imports resolved
/// through `modules`; `None` for a Brick playing none.
fn rule_source(
    parsed: &ParsedBrick,
    modules: &SharedModuleResolver,
) -> Result<Option<ParticleRuleSource>> {
    let declaration = &parsed.code.declaration;
    let outputs = (parsed.outputs.iter())
        .filter_map(|output| match output {
            DeclaredOutputKind::PlayingRole(output) => Some(output),
            DeclaredOutputKind::Plain(_) => None,
        })
        .map(DeclaredRuleOutput::rule_output)
        .collect::<Result<Vec<_>>>()
        .context("in the json5 block")?;
    if outputs.is_empty() {
        if !declaration.attributes.is_empty() {
            return Err(user_error!(
                "the Brick declares `attributes`, but no output of it plays a simulation role"
            )
            .fix(
                "remove them: they are what its outputs playing simulation roles read and write",
            ))
            .context("in the json5 block");
        }
        return Ok(None);
    }
    Ok(Some(ParticleRuleSource {
        wgsl: parsed.code.wgsl.clone(),
        inputs: PerDimension {
            two: rule_inputs(&declaration.inputs, Dimension::Two)?,
            three: rule_inputs(&declaration.inputs, Dimension::Three)?,
        },
        attributes: (declaration.attributes.iter())
            .map(AttributeDeclaration::attribute)
            .collect(),
        outputs,
        modules: modules.clone(),
    }))
}

/// The outputs of `parsed` as a graph places them, its inputs `declared`, as a graph reads them.
fn brick_outputs(
    parsed: &ParsedBrick,
    declared: &[DeclaredInput],
    reads_an_image: bool,
    modules: &SharedModuleResolver,
) -> Result<Vec<BrickOutput>> {
    let wgsl = &parsed.code.wgsl;
    if parsed.outputs.is_empty() {
        return Err(user_error!("the Brick declares no output").fix(
            r#"declare the one its code computes, in the json5 block: `outputs: [{id: "main", type: "Number"}]`"#,
        ));
    }
    let plain = (parsed.outputs.iter())
        .filter(|output| matches!(output, DeclaredOutputKind::Plain(_)))
        .count();
    if plain > 1 {
        return Err(
            unsupported_error!("a Brick of {plain} outputs playing no simulation role")
                .fix("declare a single output"),
        );
    }
    let reads = (declared.iter())
        .map(|input| {
            let in_input = || format!("in input `{}`", input.id);
            let encoding = input.shader_encoding().with_context(in_input)?;
            let form = input.slot_type().with_context(in_input)?.form().clone();
            let kind = match input.role {
                Some(_) => InputKind::Role,
                None => InputKind::Ordinary,
            };
            Ok((input.id.clone(), ValueFunctionType { encoding, form }, kind))
        })
        .collect::<Result<Vec<_>>>()
        .context("in the json5 block")?;
    let function_output = |declared: &DeclaredOutput, simulation, wgsl: &str| {
        let (slot, computed_type) = output_slot(declared, simulation)?;
        let function = HirValueFunction::new(
            wgsl,
            declared.id.as_str(),
            computed_type,
            reads.clone(),
            modules.clone(),
        )
        .context("in the wgsl block")?;
        Ok::<_, Error>(BrickOutput {
            slot,
            function: Some(function),
        })
    };
    let mut outputs = Vec::new();
    for output in &parsed.outputs {
        let output = match output {
            DeclaredOutputKind::Plain(declared) => function_output(declared, None, wgsl)?,
            DeclaredOutputKind::PlayingRole(output) => match wired_as(output, reads_an_image) {
                WiredAs::Function(declared) => {
                    // The particle built-ins after its code, so its lines stay the file's.
                    let code = format!(
                        "{wgsl}\n{}",
                        rule_built_ins_outside_a_system_wgsl(Dimension::Two)
                    );
                    function_output(&declared, Some(output.role), &code)?
                }
                WiredAs::Refused(declared) => BrickOutput {
                    slot: output_slot(&declared, Some(output.role))?.0,
                    function: None,
                },
                WiredAs::Nothing => continue,
            },
        };
        outputs.push(output);
    }
    Ok(outputs)
}

/// The slot of the output `declared`, playing the simulation role `simulation` if any, and what
/// its function computes.
fn output_slot(
    declared: &DeclaredOutput,
    simulation: Option<SimulationRole>,
) -> Result<(OutputSlot, ValueFunctionType)> {
    let computed_type = (declared.computed_type())
        .with_context(|| format!("in the output `{}`", declared.id))
        .context("in the json5 block")?;
    let mut contract = OutputSlotContract::new(
        declared.id.clone(),
        computed_type.leaf_type(),
        Produces::Fixed(computed_type.encoding),
    );
    if let Some(part) = declared.role {
        contract = contract.with_role(Role::Archetype(part.part()));
    }
    if let Some(role) = simulation {
        contract = contract.with_role(Role::Simulation(role));
    }
    let mut slot = OutputSlot::new(contract);
    if let Some(leaf) = slot.contract.leaf_mut() {
        leaf.carrier = Carrier::Code;
    }
    slot.label = declared.label.clone();
    Ok((slot, computed_type))
}

/// How a graph places an output playing a simulation role.
enum WiredAs {
    /// The value function it is in a graph, declared as an output of an archetype's is.
    Function(DeclaredOutput),
    /// A pin no wire takes, of what it computes, refused naming its role
    /// (`SimulationRole::means_something_on_a_wire`).
    Refused(DeclaredOutput),
    /// No pin.
    // TODO(Particles) A pin for a bundle (an `init` writing several members), an output reading
    // the age, an attribute or the rng, once a graph can give them.
    Nothing,
}

/// How a graph places `output`, in 2D until the dimension is generic: refused when its role means
/// nothing on a wire; else a value, or a function of the position, when it reads nothing else and
/// returns one value a graph holds - a force a vector field; unless its Brick reads an image,
/// which a rule samples through functions a graph does not declare.
fn wired_as(output: &DeclaredRuleOutput, reads_an_image: bool) -> WiredAs {
    if !output.role.means_something_on_a_wire() {
        // The type of its pin: a spawner's question, or a verdict. A spawn's or an interact's
        // members are no value a graph holds.
        let value_type = match output.role {
            SimulationRole::EmitCount => ValueType::Integer,
            SimulationRole::Ended | SimulationRole::Kill => ValueType::Bool,
            SimulationRole::Spawn
            | SimulationRole::Interact
            | SimulationRole::Init
            | SimulationRole::Force
            | SimulationRole::Constraint
            | SimulationRole::Evolve => return WiredAs::Nothing,
        };
        return WiredAs::Refused(output.declared_output(
            DeclaredType::Value(LeafType::single(value_type)),
            DeclaredEncoding::default(),
        ));
    }
    if reads_an_image {
        return WiredAs::Nothing;
    }
    match vector_field_declaration(output) {
        Some((declared_type, encoding)) => {
            WiredAs::Function(output.declared_output(declared_type, encoding))
        }
        None => WiredAs::Nothing,
    }
}

/// The type of `output` as a graph holds it, and the encoding declared beside it: a value, or a
/// function of the position, when it reads nothing else and returns one value a graph holds;
/// `None` otherwise.
fn vector_field_declaration(
    output: &DeclaredRuleOutput,
) -> Option<(DeclaredType, DeclaredEncoding)> {
    let members = output.function.returned_members(output.role);
    let [member] = members.as_slice() else {
        return None;
    };
    let returned = LeafType::single(wired_value_type(&member.role)?);
    let mut parameters = Vec::new();
    for parameter in &output.function.parameters {
        let is_the_position = parameter.role == ValueRole::Element(ElementRole::Position)
            && parameter.of == Whose::Own;
        if !is_the_position {
            return None;
        }
        parameters.push(Parameter {
            id: Cow::Owned(parameter.id.as_str().to_owned()),
            value_type: ValueType::Position2D,
        });
    }
    if parameters.is_empty() {
        return Some((DeclaredType::Value(returned), member.encoding));
    }
    let function = DeclaredFunction {
        parameters,
        returns: DeclaredValue {
            declared_leaf: returned,
            encoding: member.encoding,
        },
    };
    Some((
        DeclaredType::Function(function),
        DeclaredEncoding::default(),
    ))
}

/// The ValueType a graph holds a value playing `role` as, in 2D; `None` for one it holds none of
/// yet.
// TODO(Particles) Every role, and 3D, once the dimension is generic.
fn wired_value_type(role: &ValueRole) -> Option<ValueType> {
    Some(match role {
        ValueRole::Element(ElementRole::Position) => ValueType::Position2D,
        ValueRole::Element(ElementRole::Velocity)
        | ValueRole::Simulation(SimulationValue::Force) => ValueType::Displacement2D,
        ValueRole::Element(ElementRole::Color) => ValueType::Color,
        ValueRole::Element(ElementRole::Opacity) => ValueType::Normalized,
        ValueRole::Element(
            ElementRole::Rotation
            | ElementRole::Age
            | ElementRole::Lifetime
            | ElementRole::Size
            | ElementRole::Id,
        )
        | ValueRole::Simulation(
            SimulationValue::NormalizedAge
            | SimulationValue::BaseSize
            | SimulationValue::Scale
            | SimulationValue::Rng
            | SimulationValue::Interact,
        )
        | ValueRole::Attribute(_) => return None,
    })
}

/// The inputs a particle system reads of a Brick, as `dimension` reads them: a single value, or
/// an image of colours, which its code samples (`sample_<id>`, `uv_in_<id>`).
// TODO(Particles) Each input's span (a json5 parser reporting positions), to attach its file line
// to its errors again, as the rest of a Brick's diagnostics do.
fn rule_inputs(declared: &[serde_json::Value], dimension: Dimension) -> Result<Vec<InputSlot>> {
    let (inputs, _) = declared_inputs(declared, dimension).context("in the json5 block")?;
    let inputs = declared_input_slots(&inputs).context("in the json5 block")?;
    for input in &inputs {
        let slot_type = input.contract.slot_type();
        let is_read = match &slot_type {
            SlotType::Leaf(leaf) => {
                *leaf.form() == Form::Value
                    || (leaf.is_image() && *leaf.value_type() == ValueType::Color)
            }
            SlotType::Bundle { .. } => false,
        };
        if !is_read {
            return Err(unsupported_error!(
                "an input `{}` of type {slot_type} of a Brick playing simulation roles",
                input.contract.id
            )
            .fix("declare it a single value, or an image of colours"));
        }
    }
    Ok(inputs)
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
            let kind = slot.contract.input_kind();
            slot.default_function = match (declared, slot.contract.leaf()) {
                (Some(declared), _) => Some(declared),
                (None, Some(leaf)) if kind == InputKind::Role => {
                    role_default_function(&leaf.slot_type)?
                }
                (None, Some(leaf)) => type_default_function(&leaf.slot_type)?,
                (None, None) => None,
            };
            Ok(slot)
        })
        .collect()
}

/// The inputs `declared` declares, as `dimension` reads a ValueType named without its dimension
/// ([`with_dimension_resolved`]), each with the entry its default function is, which a function
/// input, or a role input, declares as its `default`, named with its package - a role input's
/// value default is no string. Its errors name the input, not its line: the json5 block is read
/// into values first.
fn declared_inputs(
    declared: &[serde_json::Value],
    dimension: Dimension,
) -> Result<(Vec<DeclaredInput>, Vec<Option<LibraryEntryId>>)> {
    let mut inputs = Vec::new();
    let mut default_functions = Vec::new();
    for (index, input) in declared.iter().enumerate() {
        let named = || match input.get("id").and_then(serde_json::Value::as_str) {
            Some(id) => format!("in input `{id}`"),
            None => format!("in input number {}", index + 1),
        };
        let mut input = with_dimension_resolved(input, dimension).with_context(named)?;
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

/// `input` with its type's ValueType, if it names one without its dimension, the ValueType of
/// `dimension`, and its default, a 2D or a 3D value, as many components long.
// TODO(Particles) Gone once a `DeclaredType` holds a `slots::DeclaredValueType`, resolved once the
// dimension is generic.
fn with_dimension_resolved(
    input: &serde_json::Value,
    dimension: Dimension,
) -> Result<serde_json::Value> {
    let mut input = input.clone();
    let pointer = if input.pointer("/type/value_type").is_some() {
        "/type/value_type"
    } else {
        "/type"
    };
    let Some(family) = (input.pointer(pointer).and_then(serde_json::Value::as_str))
        .and_then(|name| name.parse::<ValueTypeFamily>().ok())
    else {
        return Ok(input);
    };
    match family {
        ValueTypeFamily::Direction | ValueTypeFamily::Vector => {}
        // TODO(Slots) Accepted once a position and a displacement have a value an input holds,
        // which waits for the unit of the space particles live in.
        ValueTypeFamily::Position | ValueTypeFamily::Displacement => {
            return Err(
                unsupported_error!("a `{family}` input: no input holds one yet")
                    .fix("declare it a `Vector` or a `Direction`"),
            );
        }
    }
    let value_type = DeclaredValueType::Family(family).in_dimension(dimension);
    if let Some(declared_value_type) = input.pointer_mut(pointer) {
        *declared_value_type =
            serde_json::to_value(value_type).internal_context("naming a ValueType")?;
    }
    // A 3D direction's frame, which a 2D one has not.
    if value_type == ValueType::Direction2D
        && let Some(declaration) = input.as_object_mut()
    {
        declaration.remove("space");
    }
    if let Some(serde_json::Value::Array(components)) = input.pointer_mut("/default") {
        if !matches!(components.len(), 2 | 3) {
            return Err(
                user_error!("a `{family}` default of {} components", components.len())
                    .fix("write it as a 2D or a 3D value"),
            );
        }
        let length = match dimension {
            Dimension::Two => 2,
            Dimension::Three => 3,
        };
        components.resize(length, serde_json::Value::from(0.0));
    }
    Ok(input)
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
    /// Each a [`DeclaredInput`] once its dimension is resolved and its default function taken
    /// out ([`declared_inputs`]).
    #[serde(default)]
    inputs: Vec<serde_json::Value>,
    /// Each a [`DeclaredOutput`], or a [`DeclaredRuleOutput`] when it plays a simulation role
    /// ([`declared_outputs`]).
    outputs: Vec<serde_json::Value>,
    /// What its outputs playing simulation roles keep of each element besides its roles.
    #[serde(default)]
    attributes: Vec<AttributeDeclaration>,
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
    #[serde(default)]
    role: Option<OutputPart>,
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

/// An output playing a simulation role, as the json5 block declares it:
/// `{role: "force", type: {parameters: [{role: "velocity"}]}, force: {min_rate_hz: 60}}`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DeclaredRuleOutput {
    /// The name of its WGSL function; its role's when it declares none ([`Self::id`]).
    #[serde(default, rename = "id")]
    declared_id: Option<SlotId>,
    #[serde(default)]
    label: Option<String>,
    role: SimulationRole,
    #[serde(rename = "type", default)]
    function: SimulationFunction,
    #[serde(default)]
    force: Option<ForceDeclaration>,
    #[serde(default)]
    constraint: Option<ConstraintDeclaration>,
    #[serde(default)]
    interact: Option<InteractDeclaration>,
}

/// What a `force` declares of itself.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ForceDeclaration {
    /// The rate below which it misbehaves (a stiff spring exploding), in steps per second.
    #[serde(default)]
    min_rate_hz: Option<FrequencyValue>,
}

/// What a `constraint` declares of itself ([`ConstraintOptions`]).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ConstraintDeclaration {
    #[serde(default)]
    hard: bool,
    #[serde(default)]
    iterations: Option<NonZeroU32>,
    /// The rate below which it misbehaves (a collider tunnelled through), in steps per second.
    #[serde(default)]
    min_rate_hz: Option<FrequencyValue>,
}

/// What an `interact` declares of itself: the neighbours it reads ([`Need`]).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct InteractDeclaration {
    needs: NeedDeclaration,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
enum NeedDeclaration {
    Neighbors { reach: ReachDeclaration },
}

/// [`NeighborReach`]: `{radius: "<the id of an input>"}` or `"touching"`.
#[derive(Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
enum ReachDeclaration {
    Radius(SlotId),
    Touching,
}

impl DeclaredRuleOutput {
    /// The name of its WGSL function.
    fn id(&self) -> SlotId {
        (self.declared_id.clone()).unwrap_or_else(|| self.role.name())
    }

    /// The output a particle system calls, its options verified ([`Self::verify_options`]).
    fn rule_output(&self) -> Result<RuleOutput> {
        let id = self.id();
        self.verify_options()
            .with_context(|| format!("in the output `{id}`"))?;
        let force_rate = (self.force.as_ref()).and_then(|force| force.min_rate_hz.clone());
        let constraint_rate =
            (self.constraint.as_ref()).and_then(|constraint| constraint.min_rate_hz.clone());
        Ok(RuleOutput {
            id,
            role: self.role,
            function: self.function.clone(),
            min_rate: force_rate.or(constraint_rate),
            constraint: (self.constraint.as_ref()).map(|constraint| ConstraintOptions {
                hard: constraint.hard,
                iterations: constraint.iterations,
            }),
            needs: (self.interact.as_ref()).map(|interact| match &interact.needs {
                NeedDeclaration::Neighbors { reach } => Need::Neighbors {
                    reach: match reach {
                        ReachDeclaration::Radius(input) => NeighborReach::Radius(input.clone()),
                        ReachDeclaration::Touching => NeighborReach::Touching,
                    },
                },
            }),
        })
    }

    /// A user error on an options object of another role than its own, and on an `interact`
    /// declaring none: it reads neighbours, which only its options say how far.
    fn verify_options(&self) -> Result<()> {
        let declared = [
            (SimulationRole::Force, self.force.is_some()),
            (SimulationRole::Constraint, self.constraint.is_some()),
            (SimulationRole::Interact, self.interact.is_some()),
        ];
        if let Some((other, _)) =
            (declared.iter()).find(|(role, declared)| *declared && *role != self.role)
        {
            return Err(user_error!(
                "the output, playing `{}`, declares the options of `{other}`",
                self.role
            )
            .fix(format!(
                "remove its `{other}` object, or make it play `{other}`"
            )));
        }
        if self.role == SimulationRole::Interact && self.interact.is_none() {
            return Err(user_error!("the output declares no neighbours it reads")
                .fix(r#"declare how far they are: `interact: {needs: {neighbors: {reach: {radius: "<the id of an input>"}}}}`, or `{reach: "touching"}`"#));
        }
        Ok(())
    }

    /// The output a graph places for it, of `declared_type`, `encoding` declared beside it.
    fn declared_output(
        &self,
        declared_type: DeclaredType,
        encoding: DeclaredEncoding,
    ) -> DeclaredOutput {
        let DeclaredEncoding { space, alpha, unit } = encoding;
        DeclaredOutput {
            id: self.id(),
            label: self.label.clone(),
            declared_type,
            role: None,
            space,
            alpha,
            unit,
        }
    }
}

/// A custom attribute, as the json5 block declares it in its `attributes`:
/// `{id: "phase", type: "Number"}`, its outputs naming it `{attribute: "phase"}`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AttributeDeclaration {
    id: SlotId,
    /// A ValueType's name, or one named without its dimension (`"Vector"`).
    #[serde(rename = "type")]
    value_type: DeclaredValueType,
    #[serde(default)]
    public: bool,
}

impl AttributeDeclaration {
    fn attribute(&self) -> DeclaredAttribute {
        DeclaredAttribute {
            id: self.id.clone(),
            value_type: self.value_type,
            public: self.public,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use compiler::particles::Field;
    use compiler::pin::PinType;
    use slots::{Form, ValueType};
    use std::collections::BTreeSet;
    use std::num::NonZeroU32;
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

fn force(phase: f32) -> Vec {
    return Vec(strength() * cos(phase));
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
fn pull(position: Vec) -> Vec { return -strength() * position; }
fn kill(age: f32) -> bool { return age > 1.0; }
```
"#;

    fn read(text: &str) -> Result<Brick> {
        read_brick(text, &SharedModuleResolver::none())
    }

    /// What `brick`'s output `id` computes as declared, nothing wired.
    fn computed(brick: &Brick, id: &str) -> ValueFunctionType {
        let output = (brick.outputs.iter())
            .find(|output| output.slot.contract.id.as_str() == id)
            .unwrap();
        output.function.as_ref().unwrap().declared_type().clone()
    }

    fn rule(text: &str) -> Result<ReflectedRule> {
        BrickText::new(text.to_owned()).reflect_rule(&SharedModuleResolver::none())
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
        assert!(brick.rule.is_none());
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
        let function = brick.outputs[0].function.as_ref().unwrap();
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
        let white = computed(&read(WHITE).unwrap(), "main");
        assert!(white.leaf_type().wrappers().with_alpha);
        let opaque = read(&WHITE.replace(r#", alpha: "Premultiplied""#, "")).unwrap();
        assert!(!computed(&opaque, "main").leaf_type().wrappers().with_alpha);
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
        let text = BrickText::new(unresolved);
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

    /// A Brick computing a single value of a role input, built as the function of it, takes it as
    /// its argument: no parameter of its graph, whatever is bound to it - its role default lifted.
    #[test]
    fn a_brick_built_as_the_function_of_its_role_input_takes_it_as_its_argument() {
        let image = SlotType::Leaf(slots::LeafType::COLOR_IMAGE);
        let defaulted = BoundTypes::binding(SlotId::new("color").unwrap(), image);
        let mut graph = (read(INVERT).unwrap())
            .graph("invert", &defaulted, InlinedOutput::FunctionOfRoleInputs)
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

    /// Its graph compiles as the app compiles a scene's: its function baked at the root.
    #[test]
    fn its_graph_compiles() {
        let image = WHITE.replace(
            r#"type: "Color", space: "LinearSrgb", alpha: "Premultiplied"}]"#,
            r#"type: {parameters: [{id: "p", type: "Position2D"}], returns: {type: "Color", space: "LinearSrgb", alpha: "Premultiplied"}}}]"#,
        )
        .replace("fn main()", "fn main(p: vec2f)");
        let brick = BrickText::new(image).with_modules(SharedModuleResolver::none());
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

    #[test]
    fn a_brick_playing_simulation_roles_reads_into_a_reflectable_rule() {
        let brick = read(WANDER).unwrap();
        assert!(brick.declaration.metadata.keywords.contains("drift"));
        assert!(
            (brick.declaration.metadata.description.as_deref().unwrap())
                .contains("turns over time")
        );
        let rule = rule(WANDER).unwrap();
        let force = rule.stage(SimulationRole::Force).unwrap();
        let written: Vec<&Field> = (force.output.as_ref().unwrap().members.iter())
            .map(|member| &member.field)
            .collect();
        assert_eq!(written, [&Field::Force]);
        assert!(
            BrickText::new(DISK.to_owned())
                .reflect_rule(&SharedModuleResolver::none())
                .is_err(),
            "it plays no simulation role"
        );
    }

    /// A force is a vector field in a graph: a value, or a function of the position.
    #[test]
    fn a_force_is_a_displacement_or_a_function_of_the_position() {
        let falling = FALL
            .replace(r#"type: {parameters: [{role: "position"}]}, "#, "")
            .replace("pull(position: Vec)", "pull()")
            .replace("* position;", "* Vec(0.0, 1.0);");
        let fall = computed(&read(&falling).unwrap(), "pull");
        assert_eq!(fall.form, Form::Value);
        assert_eq!(fall.encoding.value_type(), ValueType::Displacement2D);
        let pull = computed(&read(FALL).unwrap(), "pull");
        assert!(pull.form.is_function_of(ValueType::Position2D));
        assert_eq!(pull.encoding.value_type(), ValueType::Displacement2D);
    }

    /// An output meaning nothing on a wire is a pin playing its role, which no wire takes: it has
    /// no function.
    #[test]
    fn an_output_meaning_nothing_on_a_wire_has_no_function() {
        let brick = read(FALL).unwrap();
        let kill = (brick.outputs.iter())
            .find(|output| output.slot.contract.id.as_str() == "kill")
            .unwrap();
        assert!(kill.function.is_none());
        assert_eq!(
            kill.slot.contract.role,
            Some(Role::Simulation(SimulationRole::Kill))
        );
        // Wired outputs only in its graph.
        let graph = brick
            .graph("fall", &BoundTypes::default(), InlinedOutput::Computed)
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
            .replace("pull(position: Vec)", "pull(p: Vec)")
            .replace("* position;", "* p;");
        assert!(rule(&renamed).is_err());
    }

    /// A misspelt role is refused, never read as a plain output making the Brick a scene.
    #[test]
    fn an_unknown_role_is_refused() {
        let text = FALL.replace(r#"role: "kill""#, r#"role: "die""#);
        assert!(read(&text).is_err());
        assert!(BrickText::new(text).entry_kind().is_err());
    }

    /// A Brick playing simulation roles is a rule, also placed as a scene when a graph wires one
    /// of its outputs.
    #[test]
    fn a_rule_is_placeable_as_a_scene_when_a_graph_wires_an_output() {
        let kind = |text: &str| BrickText::new(text.to_owned()).entry_kind().unwrap();
        assert_eq!(kind(DISK), EntryKind::Scene);
        assert_eq!(
            kind(FALL),
            EntryKind::Rule {
                placeable_as_scene: true
            }
        );
        assert_eq!(
            kind(WANDER),
            EntryKind::Rule {
                placeable_as_scene: false
            }
        );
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
        {id: "toward", type: "Direction", default: [0, -1], space: "World"},"#,
        );
        let rule = rule(&text).unwrap();
        let toward = |dimension| rule.inputs(dimension).unwrap()[1].clone();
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
            input
                .default
                .as_ref()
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
        {id: "tint", type: {value_type: "Color", with_alpha: true}, default: {r: 1, g: 0.5, b: 0, a: 1}, space: "LinearSrgb", alpha: "Straight"},
    ],
    outputs: [{role: "init", type: {returns: {role: "color", space: "LinearSrgb", alpha: "Straight"}}}],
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
            r#"{role: "color", space: "LinearSrgb", alpha: "Straight"}"#,
            r#"{role: "color"}"#,
        );
        assert!(read(&undeclared_role).is_err());
        let undeclared_input = TINT.replace(
            r#"a: 1}, space: "LinearSrgb", alpha: "Straight"},"#,
            "a: 1}},",
        );
        assert!(read(&undeclared_input).is_err());
    }

    /// A direction's frame is a 3D one's: a 2D rule reads the direction alone.
    #[test]
    fn a_direction_declares_its_frame_for_3d() {
        let toward = serde_json::json!(
            {"id": "toward", "type": {"value_type": "Direction"}, "default": [0, -1], "space": "World"}
        );
        assert!(rule_inputs(std::slice::from_ref(&toward), Dimension::Two).is_ok());
        assert!(rule_inputs(&[toward], Dimension::Three).is_ok());
        let unframed = serde_json::json!(
            {"id": "toward", "type": {"value_type": "Direction"}, "default": [0, -1]}
        );
        assert!(rule_inputs(&[unframed], Dimension::Three).is_err());
    }

    /// A rule samples an image of colours, and reads no other function.
    #[test]
    fn a_shape_input_of_a_simulation_brick_is_refused() {
        let shape = serde_json::json!({"id": "shape", "type": {
            "parameters": [{"id": "position", "type": "Position2D"}],
            "returns": "SignedDistance"
        }});
        assert!(rule_inputs(&[shape], Dimension::Two).is_err());
    }

    #[test]
    fn a_position_input_is_refused_until_one_holds_a_value() {
        let center = serde_json::json!({"id": "center", "type": {"value_type": "Position"}});
        assert!(rule_inputs(&[center], Dimension::Two).is_err());
    }

    /// Neither a 2D nor a 3D value: refused rather than resized.
    #[test]
    fn a_dimension_free_default_of_another_length_is_refused() {
        let toward = serde_json::json!(
            {"id": "toward", "type": {"value_type": "Direction"}, "default": [0, 0, 0, 1]}
        );
        assert!(rule_inputs(&[toward], Dimension::Two).is_err());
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
struct Push { push: Vec, count: f32 }
fn interact(position: Vec, size: Vec, other_position: Vec, other_size: Vec) -> Push {
    return Push(position - other_position, 1.0);
}
fn constraint(position: Vec, neighbors: Push) -> Vec { return position + neighbors.push; }
```
"#;
        let source = read(text).unwrap().rule.unwrap();
        let interact = (source.outputs.iter())
            .find(|output| output.role == SimulationRole::Interact)
            .unwrap();
        assert_eq!(
            *interact.needs.as_ref().unwrap(),
            Need::Neighbors {
                reach: NeighborReach::Touching
            }
        );
        let constraint = (source.outputs.iter())
            .find(|output| output.role == SimulationRole::Constraint)
            .unwrap();
        let options = constraint.constraint.as_ref().unwrap();
        assert!(options.hard);
        assert_eq!(options.iterations, NonZeroU32::new(4));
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
}
