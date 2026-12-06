#[cfg(doc)]
use super::parse_brick;
use crate::declared_code::{DeclaresEntry, EntryKeys};
use compiler::ir::ValueFunctionType;
use compiler::particles::{
    ConstraintOptions, DeclaredAttribute, Dimension, NeighborReach, RoleOptions, RuleOutput,
};
#[cfg(doc)]
use scene_format::{EntryDeclaration, EntryMetadata};
use serde::Deserialize;
use slots::prelude::FrequencyValue;
use slots::{
    AlphaEncoding, AngleUnit, ArchetypePart, CoordinateFrame, DeclaredEncoding, DeclaredInput,
    DeclaredType, DeclaredValueType, EntryId, GenericBound, GenericName, OutputPart,
    SimulationFunction, SimulationFunctionShape, SimulationRole, SlotId, Transfer, ValueType,
    names_of,
};
use std::collections::BTreeMap;
use std::num::NonZeroU32;
use strum::IntoEnumIterator;
use utils::{Result, ResultExt, user_error};

/// The role an output plays: an archetype's part, or a simulation role.
enum OutputRole {
    Archetype(OutputPart),
    Simulation(SimulationRole),
}

impl OutputRole {
    /// The role written `name`: a simulation role's (`force`), or an output's archetype part
    /// (`modifier.output`).
    fn from_name(name: &str) -> Result<Self> {
        if let Ok(role) = name.parse::<SimulationRole>() {
            return Ok(OutputRole::Simulation(role));
        }
        if let Ok(part) = ArchetypePart::from_name(name) {
            return Ok(OutputRole::Archetype(OutputPart::try_from(part)?));
        }
        let parts: Vec<String> = (ArchetypePart::iter())
            .filter_map(|part| OutputPart::try_from(part).ok())
            .map(|part| part.part().to_string())
            .collect();
        Err(
            user_error!("`{name}` is no role an output plays").fix(format!(
                "write a simulation role - {} - or an archetype part - {}",
                names_of::<SimulationRole>(),
                parts.join(", ")
            )),
        )
    }
}

/// An output as the json5 block declares it, told by its role.
#[derive(Clone)]
pub(super) enum DeclaredOutputKind {
    Plain(DeclaredOutput),
    PlayingRole(DeclaredRuleOutput),
}

impl DeclaredOutputKind {
    /// It, a plain one's type naming a generic parameter bound to `binding_of` it
    /// ([`DeclaredOutput::bound`]); one playing a simulation role names none.
    pub(super) fn bound(
        &self,
        binding_of: impl Fn(&GenericName) -> Result<ValueType>,
    ) -> Result<Self> {
        Ok(match self {
            DeclaredOutputKind::Plain(output) => {
                DeclaredOutputKind::Plain(output.bound(binding_of)?)
            }
            DeclaredOutputKind::PlayingRole(_) => self.clone(),
        })
    }
}

/// The json5 block. Unknown keys are refused, so a misspelt key errors rather than being ignored.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct BrickDeclaration {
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
    #[serde(default)]
    pub(super) inputs: Vec<DeclaredInput>,
    /// Taken out by [`parse_brick`], each told by its role.
    pub(super) outputs: Vec<OutputShape>,
    /// What its outputs playing simulation roles keep of each element besides its roles; taken
    /// out by [`parse_brick`].
    #[serde(default)]
    pub(super) attributes: Vec<AttributeShape>,
    /// The generic parameters its slots may name (`super::generics`).
    #[serde(default)]
    pub(super) generics: BTreeMap<GenericName, GenericBound>,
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

/// An output as the json5 block writes it, which its role tells a plain one - a
/// [`DeclaredOutput`] - or one playing a simulation role - a [`DeclaredRuleOutput`]:
/// `{role: "force", type: {parameters: [{role: "velocity"}]}, force: {min_rate_hz: 60}}`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct OutputShape {
    /// The name of its WGSL function; for one playing a simulation role, its role's when it
    /// declares none.
    #[serde(default)]
    pub(super) id: Option<SlotId>,
    #[serde(default)]
    label: Option<String>,
    #[serde(default)]
    pub(super) role: Option<String>,
    /// A [`DeclaredType`], or for an output playing a simulation role a
    /// [`SimulationFunctionShape`].
    // TODO(Bricks) Typed, once one json5 shape holds both: read whole and told apart here, a
    // mistake in it names no line.
    #[serde(rename = "type", default)]
    declared_type: Option<serde_json::Value>,
    // Not a flattened `DeclaredEncoding`: serde refuses `flatten` beside `deny_unknown_fields`.
    #[serde(default)]
    transfer: Option<Transfer>,
    #[serde(default)]
    alpha: Option<AlphaEncoding>,
    #[serde(default)]
    unit: Option<AngleUnit>,
    #[serde(default)]
    frame: Option<CoordinateFrame>,
    #[serde(default)]
    force: Option<ForceDeclaration>,
    #[serde(default)]
    constraint: Option<ConstraintDeclaration>,
    #[serde(default)]
    interact: Option<InteractDeclaration>,
}

impl OutputShape {
    fn declared_encoding(&self) -> DeclaredEncoding {
        DeclaredEncoding {
            transfer: self.transfer,
            alpha: self.alpha,
            unit: self.unit,
            frame: self.frame,
        }
    }

    /// What it declares, told by its role.
    pub(super) fn kind(self) -> Result<DeclaredOutputKind> {
        let role = (self.role.as_deref())
            .map(OutputRole::from_name)
            .transpose()?;
        Ok(match role {
            Some(OutputRole::Simulation(role)) => {
                DeclaredOutputKind::PlayingRole(self.playing(role)?)
            }
            Some(OutputRole::Archetype(part)) => DeclaredOutputKind::Plain(self.plain(Some(part))?),
            None => DeclaredOutputKind::Plain(self.plain(None)?),
        })
    }

    /// It, playing the archetype part `role` if any.
    fn plain(self, role: Option<OutputPart>) -> Result<DeclaredOutput> {
        if let Some(other) = self.declared_options().next() {
            return Err(user_error!(
                "the output declares the options of `{other}`, a role it does not play"
            )
            .fix(format!(
                "remove its `{other}` object, or make it play `{other}`"
            )));
        }
        let encoding = self.declared_encoding();
        let id = self.id.ok_or_else(|| {
            user_error!("the output names no function")
                .fix(r#"give it the `id` of the WGSL function computing it: `id: "main"`"#)
        })?;
        let declared_type = self.declared_type.ok_or_else(|| {
            user_error!("the output declares no type")
                .fix(r#"declare what it computes: `type: "Number"`"#)
        })?;
        Ok(DeclaredOutput {
            id,
            label: self.label,
            declared_type: DeclaredType::try_from(declared_type)?,
            role,
            encoding,
        })
    }

    /// It, playing the simulation role `role`.
    fn playing(self, role: SimulationRole) -> Result<DeclaredRuleOutput> {
        if self.declared_encoding() != DeclaredEncoding::default() {
            return Err(user_error!(
                "the output, playing `{role}`, declares a `transfer`, an `alpha`, a `unit` or a `frame`"
            )
            .fix("declare them beside the parameter or the member they are read or written in"));
        }
        let options = self.options(role)?;
        let shape: SimulationFunctionShape = match self.declared_type {
            Some(declared) => serde_json::from_value(declared)?,
            None => SimulationFunctionShape::default(),
        };
        let function = SimulationFunction::try_from(shape)?;
        Ok(DeclaredRuleOutput {
            label: self.label,
            output: RuleOutput::new(self.id, role, function, options)?,
        })
    }

    /// The roles whose options it declares.
    fn declared_options(&self) -> impl Iterator<Item = SimulationRole> {
        [
            (SimulationRole::Force, self.force.is_some()),
            (SimulationRole::Constraint, self.constraint.is_some()),
            (SimulationRole::Interact, self.interact.is_some()),
        ]
        .into_iter()
        .filter_map(|(role, declared)| declared.then_some(role))
    }

    /// What it declares of itself for its role `role`: a user error on an options object of
    /// another role, and on an `interact` declaring none - it reads neighbours, which only its
    /// options say how far.
    fn options(&self, role: SimulationRole) -> Result<RoleOptions> {
        if let Some(other) = self.declared_options().find(|declared| *declared != role) {
            return Err(user_error!(
                "the output, playing `{role}`, declares the options of `{other}`"
            )
            .fix(format!(
                "remove its `{other}` object, or make it play `{other}`"
            )));
        }
        if let Some(force) = &self.force {
            return Ok(RoleOptions::Force {
                min_rate: force.min_rate_hz.clone(),
            });
        }
        if let Some(constraint) = &self.constraint {
            return Ok(RoleOptions::Constraint {
                options: ConstraintOptions {
                    hard: constraint.hard,
                    iterations: constraint.iterations,
                },
                min_rate: constraint.min_rate_hz.clone(),
            });
        }
        if let Some(interact) = &self.interact {
            let NeedDeclaration::Neighbors { reach } = &interact.needs;
            return Ok(RoleOptions::Interact(match reach {
                ReachDeclaration::Radius(input) => NeighborReach::Radius(input.clone()),
                ReachDeclaration::Touching => NeighborReach::Touching,
            }));
        }
        RoleOptions::of_no_choice(role).ok_or_else(|| {
            user_error!("the output declares no neighbours it reads")
                .fix(r#"declare how far they are: `interact: {needs: {neighbors: {reach: {radius: "<the id of an input>"}}}}`, or `{reach: "touching"}`"#)
        })
    }
}

/// An output playing no simulation role, as the json5 block declares it, in the shape of an input
/// ([`DeclaredInput`]): what its WGSL function's signature cannot say.
#[derive(Clone)]
pub(super) struct DeclaredOutput {
    /// The name of the WGSL function computing it.
    pub(super) id: SlotId,
    pub(super) label: Option<String>,
    pub(super) declared_type: DeclaredType,
    pub(super) role: Option<OutputPart>,
    /// What it declares beside its type.
    pub(super) encoding: DeclaredEncoding,
}

impl DeclaredOutput {
    /// It, the generic parameter its type names bound to `binding_of` it
    /// (`DeclaredType::bound`).
    pub(super) fn bound(
        &self,
        binding_of: impl Fn(&GenericName) -> Result<ValueType>,
    ) -> Result<Self> {
        let (declared_type, encoding) = (self.declared_type)
            .bound(self.encoding, binding_of)
            .with_context(|| format!("in the output `{}`", self.id))?;
        Ok(Self {
            declared_type,
            encoding,
            ..self.clone()
        })
    }

    /// What its function computes in `dimension`: the 32-bit encoding its code returns it in, as
    /// declared (`DeclaredEncoding::shader_encoding`).
    pub(super) fn computed_type(&self, dimension: Dimension) -> Result<ValueFunctionType> {
        let encoding = (self.declared_type).encoding(self.encoding, dimension)?;
        let leaf = (self.declared_type).leaf_type(&encoding, dimension)?;
        Ok(ValueFunctionType {
            encoding: encoding.shader_encoding(&leaf)?,
            form: leaf.form().clone(),
        })
    }
}

/// An output playing a simulation role, as a particle system calls it, and its label.
#[derive(Clone)]
pub(super) struct DeclaredRuleOutput {
    pub(super) label: Option<String>,
    pub(super) output: RuleOutput,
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

/// What an `interact` declares of itself: the neighbours it reads.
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

/// A custom attribute, as the json5 block declares it in its `attributes`:
/// `{id: "phase", type: "Number"}`, its outputs naming it `{attribute: "phase"}`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct AttributeShape {
    id: SlotId,
    /// A ValueType's name, or one named without its dimension (`"Vector"`).
    #[serde(rename = "type")]
    value_type: String,
    #[serde(default)]
    public: bool,
}

impl AttributeShape {
    pub(super) fn attribute(self) -> Result<DeclaredAttribute> {
        let value_type = DeclaredValueType::from_name(&self.value_type)
            .with_context(|| format!("in the attribute `{}`", self.id))?;
        Ok(DeclaredAttribute {
            id: self.id,
            value_type,
            public: self.public,
        })
    }
}
