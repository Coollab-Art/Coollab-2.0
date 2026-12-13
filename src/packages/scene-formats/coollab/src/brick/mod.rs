//! A Brick file (`.clbbrick`): a scene whose content is WGSL code, placed as the ValueFunctions it
//! computes - a shape, an image, a colour, a force. A ```json5 block declares it, a ```wgsl block
//! holds its code, an optional ```md block documents it, read as `declared_code` reads them.
//!
//! The json5 block declares its `inputs` (`slots::DeclaredInput`s), its `outputs`, and its `id`,
//! `name`, `categories` and `keywords`. An output is declared since WGSL cannot say its ValueType
//! (an `f32`: a `SignedDistance` or a `Number`?) nor its encoding (a colour's `space` and `alpha`,
//! an angle's `unit`), in the shape an input is: `type: "Number"` for a single value,
//! `type: {parameters: ["Position2D"], returns: "SignedDistance"}` for a function,
//! what it returns declared with its encoding where it has a choice
//! (`returns: {type: "Color", space: "linear_srgb", alpha: "Premultiplied"}`). Its id names the WGSL
//! function computing it (`main` by convention, never reserved), whose signature is its type: one
//! argument per parameter, in order and named as it likes (a function type's parameters have no
//! name), returning the value - `fn main(p: vec2f) -> f32`, or
//! `fn main() -> f32` for a single value (`315-Lifting and the Domain Rule.md`). Every other
//! function is the file's own helper. Its code reads an input by calling it by its id:
//! `radius()`, `shape(p)`.
//!
//! Its inputs and outputs play the parts of an archetype (`role: "modifier.input"`), which a Brick
//! that is no rule must declare whole to load: what the menu files it by. A part's old name
//! (`renderer.input`, `slots::RENAMED_PARTS`) is read as the part it became, with a warning.
//!
//! A function wired into an input reading one value is lifted, the Brick then computing over its
//! parameters (a noise into a disk's radius), or for a role input, called at the value the Brick
//! computes from it by the domain rule (a shape into a point turned) - `slots::Application`. A
//! colour with alpha lifted into its subject, an input of no alpha playing `modifier.input`, is
//! read straight, and its colour outputs take that alpha again (`357-Alpha Forwarding.md`).
//!
//! An unwired picker places a function: the entry its `default` names
//! (`default: "coollab::Disk"`), else its role's, else its type's (`default_function`: a transition's `to` a Radial Gradient). A
//! function input is a picker, and so is an input playing what an effect works on (a modifier's
//! input, a blend's over) whose role or type a function stands in for;
//! `widget: "function"` or `widget: "value"` overrides it (`slots::DeclaredInput::widget`), a
//! value widget's `default` a value. A Brick computing a single
//! value is also a function of its inputs, which a reader of a function takes as the reader's
//! signature picks its arguments (`slots::Interface::arguments_for`,
//! `compiler::OutputsAs::FunctionOf`).
//!
//! An output may instead play a simulation role (`role: "force"`, `slots::SimulationRole`): its
//! parameters and the members it returns are declared by role, each named and typed as its role
//! is ([`DeclaredRuleOutput`]), its role's options in an object of the role's name
//! (`constraint: {hard: true}`), and the Brick's own per-element values in its `attributes`. A
//! particle scene calls each where its pipeline calls that stage
//! ([`ParsedBrick::rule_source`]); a graph wires those that are a value function of what it knows
//! (a force of the position: a `Position -> Displacement` vector field) and gives the others
//! no pin. A Brick none of whose outputs a graph wires is placed in a particle scene only
//! ([`EntryToPlace::can_be_placed_as_scene`]).
//!
//! Any type it declares may name a ValueType without its dimension (`"Position"`, `"Direction"`,
//! `slots::ValueTypeFamily`), and its code the WGSL type of the same name (`fn main(p: Position)
//! -> Position`), which each dimension reads as its own: the Brick then follows the dimension, a
//! graph binding it to the dimension of what is wired into it (2D when nothing is), a particle
//! scene to its system's. A default is written as a 2D or a 3D value: a 2D one gets a z of 0 in
//! 3D, a 3D one loses its z in 2D; a `"Direction"` declares the `frame` a 3D one is read in
//! (`"World"`), which a 2D one ignores. Its code is composed in each dimension it is placed in,
//! `coollab::dimension` resolving to that dimension's file.

mod declaration;
mod generics;
mod graph;
#[cfg(test)]
mod tests;

#[cfg(doc)]
use crate::EntryToPlace;
use crate::declared_code::{DeclaredCode, read_declared_code};
#[cfg(doc)]
use crate::default_function::stand_in_function;
use compiler::hir_graph::HirGraph;
use compiler::ir::HirValueFunction;
use compiler::particles::{
    DeclaredAttribute, Dimension, ParticleRule, ParticleRuleSource, RuleDeclaration, RuleOutput,
};
use compiler::{BoundSlots, ModulePath, SharedModuleResolver, imported_modules};
use declaration::{AttributeShape, BrickDeclaration, DeclaredOutputKind, DeclaredRuleOutput};
use derivative::Derivative;
use generics::{Bindings, binding_of, bindings_of, generic_named};
#[cfg(doc)]
use graph::wired_as;
use graph::{brick_outputs, graph_inputs, wired_outputs};
use runtime::operations::prelude::{names_used_in_template, verify_math_expression};
use scene_format::{EntryDeclaration, FileFormat, ReadBy, SceneFormat, SceneId};
use serde::{Deserialize, Serialize};
use slots::{
    Archetype, ArchetypePart, Bounds, ByDimension, DeclaredInput, FOOTPRINT_PLACEHOLDER, InputSlot,
    Interface, LibraryEntryId, NoArchetype, OutputSlot, Role, SlotType, ValueType,
    error_in_both_dimensions,
};
use std::path::Path;
use std::sync::Arc;
use strum::IntoEnumIterator;
use tasks::TaskContext;
use utils::{Error, Result, ResultExt, user_error, without_bom};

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
/// file.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
pub struct BrickText {
    text: String,
}

/// A Brick file read: what it declares, and its code, verified by [`read_brick`] only.
#[derive(Debug, Clone)]
pub struct Brick {
    pub declaration: EntryDeclaration,
    /// How its generic parameters are bound in this reading of it, and what reads it again for
    /// another binding; `None` for a Brick of none.
    generic_reading: Option<GenericReading>,
    /// As a graph reads them, following the dimension (`slots::declared_input_slots`). A
    /// picker's `default_function` is the one it declares, else its role's or its type's
    /// ([`stand_in_function`]).
    pub inputs: Vec<InputSlot>,
    /// Those a graph wires: an output playing a simulation role only when it is a value function
    /// of what a graph knows ([`wired_as`]).
    pub outputs: Vec<BrickOutput>,
}

/// An output of a Brick, as a graph places it.
#[derive(Debug, Clone)]
pub struct BrickOutput {
    /// Following the dimension when it names a ValueType without its dimension.
    pub slot: OutputSlot,
    /// What computes it, in each dimension for a Brick following the dimension, each input a pin
    /// of it, as declared: applied to what is wired into it where it is placed ([`Brick::graph`]).
    pub functions: ByDimension<HirValueFunction>,
}

/// A generic Brick's reading: the binding of its parameters it was read for, and what reads it
/// for another. Read again for each placement binding them otherwise, uncached: a reading parses
/// no WGSL.
#[derive(Clone, Derivative)]
#[derivative(Debug)]
struct GenericReading {
    bindings: Bindings,
    #[derivative(Debug = "ignore")]
    parsed: Arc<ParsedBrick>,
    #[derivative(Debug = "ignore")]
    modules: SharedModuleResolver,
}

impl Brick {
    pub fn interface(&self) -> Interface {
        Interface {
            inputs: self.inputs.clone(),
            outputs: (self.outputs.iter())
                .map(|output| output.slot.clone())
                .collect(),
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
/// places, its interface and its rule. Each output is told a plain one or one playing a
/// simulation role as it is parsed, so a misspelt role fails the parse. Its slots naming a
/// generic parameter are read once bound ([`Self::brick`]).
pub struct ParsedBrick {
    code: DeclaredCode<BrickDeclaration>,
    /// The ```wgsl block, shared by its rule and every function a graph places.
    wgsl: Arc<str>,
    outputs: Vec<DeclaredOutputKind>,
    attributes: Vec<DeclaredAttribute>,
    warnings: Vec<Error>,
}

impl ParsedBrick {
    /// What loads but should be written otherwise: a role written by an old name
    /// (`slots::RENAMED_PARTS`).
    pub fn warnings(&self) -> &[Error] {
        &self.warnings
    }

    /// What it declares of its entry.
    pub fn declaration(&self) -> EntryDeclaration {
        self.code.entry_declaration()
    }

    /// Whether one of its outputs plays a simulation role, which makes it a rule a particle scene
    /// places: read from its json5 block alone.
    pub fn is_rule(&self) -> bool {
        self.rule_outputs().next().is_some()
    }

    /// The modules its code imports, each once: no import resolved, no naga parse.
    pub fn imported_modules(&self) -> Result<Vec<ModulePath>> {
        imported_modules(&self.wgsl).context("in the wgsl block")
    }

    /// The entries its inputs place as their default functions, and those nested in them
    /// (`slots::InputSlot::default_function`), read from its json5 block alone: no naga parse, no
    /// import resolved. A Brick none of whose outputs a graph wires lists its inputs' too: they
    /// are the rule's, which places them.
    pub fn default_functions(&self) -> Result<Vec<LibraryEntryId>> {
        let inputs = graph_inputs(&self.unbound_inputs()?)?;
        Ok((inputs.into_iter())
            .filter_map(|input| input.default_function)
            .flat_map(|default| default.entries().cloned().collect::<Vec<_>>())
            .collect())
    }

    /// [`SceneFormat::interface`], its code verified ([`read_brick`]), its imports resolved
    /// through `modules`, its holder's; and the rule its outputs playing simulation roles make,
    /// reflected in each dimension - naga validates its code - `None` for a Brick playing none.
    pub fn interface_and_rule_with(
        self: &Arc<Self>,
        modules: &SharedModuleResolver,
    ) -> Result<(Interface, Option<ParticleRule>)> {
        let brick = self.brick(modules)?;
        let rule = (self.rule_source(modules)?)
            .map(ParticleRule::new)
            .transpose()?;
        // Reflecting the rule verified the code of its outputs, those a graph wires included.
        verify_functions(&brick, |output| {
            !matches!(output.slot.contract.role, Some(Role::Simulation(_)))
        })?;
        Ok((brick.interface(), rule))
    }

    /// The Brick a graph places, its code unverified, its imports resolved through `modules`, its
    /// generic parameters bound to their bounds' unbound ValueTypes.
    pub fn brick(self: &Arc<Self>, modules: &SharedModuleResolver) -> Result<Brick> {
        self.brick_bound(modules, &Bindings::new())
    }

    /// [`Self::brick`], its generic parameters bound as `placed` binds them, those it leaves out
    /// to their bounds' unbound ValueTypes.
    fn brick_bound(
        self: &Arc<Self>,
        modules: &SharedModuleResolver,
        placed: &Bindings,
    ) -> Result<Brick> {
        let bindings = self.bindings(placed)?;
        let generics = &self.code.declaration.generics;
        let declared = self.bound_inputs(&bindings)?;
        let mut inputs = graph_inputs(&declared)?;
        for (input, unbound) in inputs.iter_mut().zip(&self.code.declaration.inputs) {
            if let Some(name) = unbound.declared_type.generic() {
                input.contract =
                    (input.contract.clone()).generic_over(generic_named(generics, name)?);
            }
        }
        let bound_outputs = (self.outputs.iter())
            .map(|output| output.bound(|name| binding_of(&bindings, name)))
            .collect::<Result<Vec<_>>>()
            .context("in the json5 block")?;
        let outputs = wired_outputs(&bound_outputs)?;
        let follows_dimension = (inputs.iter()).any(|input| input.contract.follows_dimension())
            || (outputs.iter()).any(|(_, slot)| slot.contract.follows_dimension());
        let mut outputs = brick_outputs(
            &self.wgsl,
            &bindings,
            &declared,
            outputs,
            follows_dimension,
            modules,
        )?;
        for output in &mut outputs {
            let named = (self.outputs.iter()).find_map(|unbound| match unbound {
                DeclaredOutputKind::Plain(unbound) if unbound.id == output.slot.contract.id => {
                    unbound.declared_type.generic()
                }
                DeclaredOutputKind::Plain(_) | DeclaredOutputKind::PlayingRole(_) => None,
            });
            if let Some(name) = named {
                output.slot.contract.generic = Some(generic_named(generics, name)?);
            }
        }
        let generic_reading = (!bindings.is_empty()).then(|| GenericReading {
            bindings: bindings.clone(),
            parsed: Arc::clone(self),
            modules: modules.clone(),
        });
        // A Brick none of whose outputs a graph wires keeps its inputs too: they are its rule's,
        // read by its code, which tell what is wired into one whether to pass the function of its
        // role inputs (a Keyframes into Size over Life), and where its defaults resolve.
        let brick = Brick {
            declaration: self.code.entry_declaration(),
            generic_reading,
            inputs,
            outputs,
        };
        brick.interface().verify()?;
        Ok(brick)
    }

    /// Each of its generic parameters bound as `placed` binds it, else to its bound's unbound
    /// ValueType.
    fn bindings(&self, placed: &Bindings) -> Result<Bindings> {
        bindings_of(&self.code.declaration.generics, placed).context("in the json5 block")
    }

    /// Its inputs, the generic parameters they name bound as `bindings` binds them.
    fn bound_inputs(&self, bindings: &Bindings) -> Result<Vec<DeclaredInput>> {
        (self.code.declaration.inputs.iter())
            .map(|input| input.bound(|name| binding_of(bindings, name)))
            .collect::<Result<_>>()
            .context("in the json5 block")
    }

    /// Its inputs, the generic parameters they name bound to their bounds' unbound ValueTypes.
    fn unbound_inputs(&self) -> Result<Vec<DeclaredInput>> {
        self.bound_inputs(&self.bindings(&Bindings::new())?)
    }

    /// The rule its outputs playing simulation roles make, their code's imports resolved through
    /// `modules`, unverified: reflecting it verifies it (`reflect_rule`). `None` for a Brick
    /// playing none.
    pub fn rule_source(
        &self,
        modules: &SharedModuleResolver,
    ) -> Result<Option<ParticleRuleSource>> {
        let outputs: Vec<RuleOutput> = (self.rule_outputs())
            .map(|output| output.output.clone())
            .collect();
        if outputs.is_empty() {
            return Ok(None);
        }
        let source = ParticleRuleSource {
            wgsl: self.wgsl.clone(),
            declared_inputs: self.unbound_inputs()?,
            attributes: self.attributes.clone(),
            outputs,
            modules: modules.clone(),
        };
        // Its inputs verified as a system of either dimension reads them.
        // TODO(Particles) Each input's span (a json5 parser reporting positions), to attach its
        // file line to its errors again, as the rest of a Brick's diagnostics do.
        source.inputs().context("in the json5 block")?;
        Ok(Some(source))
    }

    /// What [`Self::rule_source`] declares (`RuleDeclaration::new`): cheap, its code unread. A
    /// user error for a Brick playing no simulation role.
    pub fn declare_rule(&self, modules: &SharedModuleResolver) -> Result<RuleDeclaration> {
        let source = self.rule_source(modules)?.ok_or_else(|| {
            user_error!("the Brick plays no simulation role")
                .fix(r#"declare an output playing one: `outputs: [{role: "force"}]`"#)
        })?;
        RuleDeclaration::new(source)
    }

    /// [`Self::declare_rule`], its code reflected in each dimension (`ParticleRule::reflect`).
    pub fn reflect_rule(&self, modules: &SharedModuleResolver) -> Result<ParticleRule> {
        ParticleRule::reflect(Arc::new(self.declare_rule(modules)?))
    }

    /// The archetype parts its inputs and its plain outputs play.
    fn archetype_parts(&self) -> Vec<ArchetypePart> {
        let of_inputs = (self.code.declaration.inputs.iter())
            .filter_map(|input| Some(input.role?.archetype_part()?.part()));
        let of_outputs = self.outputs.iter().filter_map(|output| match output {
            DeclaredOutputKind::Plain(output) => output.role.map(|role| role.part()),
            DeclaredOutputKind::PlayingRole(_) => None,
        });
        of_inputs.chain(of_outputs).collect()
    }

    fn rule_outputs(&self) -> impl Iterator<Item = &DeclaredRuleOutput> {
        self.outputs.iter().filter_map(|output| match output {
            DeclaredOutputKind::PlayingRole(output) => Some(output),
            DeclaredOutputKind::Plain(_) => None,
        })
    }
}

impl BrickText {
    pub fn new(text: String) -> Self {
        Self { text }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// Its blocks parsed: no naga parse, no import resolved.
    pub fn parse(&self) -> Result<Arc<ParsedBrick>> {
        parse_brick(&self.text)
    }

    /// The rule its outputs playing simulation roles make ([`ParsedBrick::reflect_rule`]) - its
    /// code read by naga, slow-ish - its imports resolved through `modules`, its holder's.
    pub fn reflect_rule(&self, modules: &SharedModuleResolver) -> Result<ParticleRule> {
        self.parse()?.reflect_rule(modules)
    }

    /// It loaded with its imports resolved through `modules`, its holder's.
    pub fn with_modules(self, modules: SharedModuleResolver) -> BrickSource {
        BrickSource {
            text: self,
            modules,
        }
    }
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
        let parsed = self.text.parse()?;
        let brick = parsed.brick(&self.modules)?;
        Ok((brick.interface(), parsed.warnings().to_vec()))
    }

    /// Its graph ([`Brick::graph`]), its outputs computed or passed as `bound` says.
    async fn build_graph(
        &self,
        scene_name: &str,
        bound: &BoundSlots,
        _: &TaskContext,
    ) -> Result<(HirGraph, Vec<Error>)> {
        let brick = read_unverified_brick(&self.text.text, &self.modules)?;
        Ok((
            brick.graph(scene_name, &bound.types, &bound.outputs)?,
            Vec::new(),
        ))
    }
}

/// The Brick `text`, its code's imports resolved through `modules`, its holder's, and its output
/// functions verified against what it declares: a naga parse of each with every module it
/// imports, which errs naming its line. The rule its outputs playing simulation roles make is
/// left unreflected ([`BrickText::reflect_rule`]).
pub fn read_brick(text: &str, modules: &SharedModuleResolver) -> Result<Brick> {
    let brick = read_unverified_brick(text, modules)?;
    verify_functions(&brick, |_| true)?;
    Ok(brick)
}

/// The rule the Brick `text` makes of its outputs playing simulation roles
/// ([`ParsedBrick::rule_source`]): a user error for a Brick playing none.
pub fn read_rule_source(text: &str, modules: &SharedModuleResolver) -> Result<ParticleRuleSource> {
    (parse_brick(text)?.rule_source(modules)?).ok_or_else(|| {
        user_error!("the Brick plays no simulation role")
            .fix(r#"declare an output playing one: `outputs: [{role: "force"}]`"#)
    })
}

/// Verifies the functions of each of `brick`'s outputs `keep` keeps against what it declares, in
/// 2D then, for a Brick following the dimension whose code does not compile in 2D, in 3D: a Brick
/// whose code compiles in one dimension only (one naming a `Vector2`) is kept, a placement in the
/// other refused when it compiles.
fn verify_functions(brick: &Brick, keep: impl Fn(&BrickOutput) -> bool) -> Result<()> {
    let verify_in = |dimension: Dimension| -> Result<()> {
        for output in brick.outputs.iter().filter(|output| keep(output)) {
            output.functions.get(dimension).verify()?;
        }
        Ok(())
    };
    let follows_dimension =
        (brick.outputs.iter()).any(|output| output.functions.follows_dimension());
    let verified = match (verify_in(Dimension::Two), follows_dimension) {
        (Ok(()), _) => Ok(()),
        (Err(error), false) => Err(error),
        (Err(two), true) => verify_in(Dimension::Three).map_err(|three| {
            error_in_both_dimensions("its code compiles in neither 2D nor 3D", two, three)
        }),
    };
    verified.context("in the wgsl block")
}

/// [`read_brick`], its code left for the compile composing it to verify: parses no WGSL.
fn read_unverified_brick(text: &str, modules: &SharedModuleResolver) -> Result<Brick> {
    parse_brick(text)?.brick(modules)
}

/// The blocks of the Brick `text`, each output told plain or playing a simulation role.
fn parse_brick(text: &str) -> Result<Arc<ParsedBrick>> {
    let mut code = read_declared_code::<BrickDeclaration>(text)?;
    let outputs = (std::mem::take(&mut code.declaration.outputs).into_iter())
        .map(|output| {
            let named = match (&output.id, &output.role) {
                (Some(id), _) => format!("in the output `{id}`"),
                (None, Some(role)) => format!("in the output playing `{role}`"),
                (None, None) => "in an output".to_owned(),
            };
            output.kind().context(named)
        })
        .collect::<Result<Vec<_>>>()
        .context("in the json5 block")?;
    let attributes = (std::mem::take(&mut code.declaration.attributes).into_iter())
        .map(AttributeShape::attribute)
        .collect::<Result<Vec<_>>>()
        .context("in the json5 block")?;
    let warnings = renamed_part_warnings(&code.declaration.inputs, &outputs);
    let parsed = ParsedBrick {
        wgsl: Arc::from(code.wgsl.as_str()),
        code,
        outputs,
        attributes,
        warnings,
    };
    verify_dilation_expressions(&parsed.code.declaration.inputs).context("in the json5 block")?;
    if !parsed.attributes.is_empty() && !parsed.is_rule() {
        return Err(user_error!(
            "the Brick declares `attributes`, but no output of it plays a simulation role"
        )
        .fix("remove them: they are what its outputs playing simulation roles read and write"))
        .context("in the json5 block");
    }
    // A rule is placed by the role of each output, never as a whole.
    if !parsed.is_rule() {
        verify_archetype(&parsed.archetype_parts()).context("in the json5 block")?;
    }
    Ok(Arc::new(parsed))
}

/// The warnings on the roles among `inputs` and `outputs` written by an old name.
fn renamed_part_warnings(inputs: &[DeclaredInput], outputs: &[DeclaredOutputKind]) -> Vec<Error> {
    let of_inputs = inputs.iter().filter_map(|input| {
        let warning = input.role?.archetype_part()?.renamed_warning()?;
        Some(warning.context(format!("in the input `{}`", input.id)))
    });
    let of_outputs = outputs.iter().filter_map(|output| match output {
        DeclaredOutputKind::Plain(output) => {
            let warning = output.role?.renamed_warning()?;
            Some(warning.context(format!("in the output `{}`", output.id)))
        }
        DeclaredOutputKind::PlayingRole(_) => None,
    });
    (of_inputs.chain(of_outputs))
        .map(|warning| warning.context("in the json5 block"))
        .collect()
}

/// A user error unless `parts` make an archetype, naming the roles to declare: those an archetype
/// it began lacks, else every archetype's. A rule needs none. See
/// `358-Renderer and Analyzer Folded into Modifier.md`.
fn verify_archetype(parts: &[ArchetypePart]) -> Result<()> {
    if Archetype::of(parts).is_some() {
        return Ok(());
    }
    let listed = |parts: Vec<ArchetypePart>| -> String {
        (parts.iter())
            .map(|part| format!("`{part}`"))
            .collect::<Vec<_>>()
            .join(" and ")
    };
    let begun: Vec<String> = (Archetype::iter())
        .filter(|archetype| archetype.parts().iter().any(|part| parts.contains(part)))
        .map(|archetype| {
            listed(
                (archetype.parts().iter().copied())
                    .filter(|part| !parts.contains(part))
                    .collect(),
            )
        })
        .collect();
    let fix = if begun.is_empty() {
        let every: Vec<String> = (Archetype::iter())
            .map(|archetype| listed(archetype.parts().to_vec()))
            .collect();
        format!(
            "give its slots the roles of one, as `role: \"modifier.input\"`: {}",
            every.join("; or ")
        )
    } else {
        format!("declare {}", begun.join(", or "))
    };
    Err(user_error!("the Brick plays no archetype: whether it is a generator, a modifier, a blend, a transition or a sink").fix(fix).attach(NoArchetype))
}

/// Verifies the expression of each of `inputs` declaring `dilate` bounds is a math expression
/// reading inputs among them holding one distance-like number - a value its placement gives each
/// frame, a Number, a Length or an Integer - or the footprint (`FOOTPRINT_PLACEHOLDER`).
fn verify_dilation_expressions(inputs: &[DeclaredInput]) -> Result<()> {
    for input in inputs {
        let Some(Bounds::Dilate(expression)) = &input.bounds else {
            continue;
        };
        let bounds_of_the_input = || format!("in the bounds of the input `{}`", input.id);
        verify_math_expression(expression).with_context(bounds_of_the_input)?;
        for name in names_used_in_template(expression) {
            if name == FOOTPRINT_PLACEHOLDER {
                continue;
            }
            // Its type in 2D: a value holding one number holds one in every dimension.
            let holds_a_distance = (inputs.iter())
                .find(|other| other.id.as_str() == name)
                .and_then(|other| other.slot_type(Dimension::Two).ok())
                .is_some_and(|slot_type| {
                    SlotType::from(slot_type)
                        .single_value_type()
                        .is_some_and(|value_type| DILATION_VALUE_TYPES.contains(value_type))
                });
            if !holds_a_distance {
                return Err(user_error!(
                    "the bounds of the input `{}` read `{{{name}}}`, which is no input holding one distance",
                    input.id
                )
                .fix(format!(
                    "read an input of the Brick holding one number - a Number, a Length, an Integer -, or `{{{FOOTPRINT_PLACEHOLDER}}}`"
                )));
            }
        }
    }
    Ok(())
}

/// What a `dilate` reads a distance from, which the compiler reads as a number of scene units
/// (`compiler::particles`' dilation expression).
const DILATION_VALUE_TYPES: [ValueType; 3] =
    [ValueType::Number, ValueType::Length, ValueType::Integer];
