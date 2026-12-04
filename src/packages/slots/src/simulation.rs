//! The roles of a simulation of a population - particles, agents, a fluid's cells: what an output
//! of a Brick plays in it ([`SimulationRole`]), what each parameter of its function reads and each
//! member of what it returns writes ([`ValueRole`]), and how a write composes with the other
//! outputs' ([`Compose`]). A simulation takes every output playing one of the roles it uses and
//! calls it where its step calls that role; the particle system is the first. An output whose role
//! means nothing on a wire is refused there ([`SimulationRole::verify_wired`]).
//!
//! A file declares an output's function `{parameters: [{role: "velocity"}], returns: {members:
//! [{role: "position"}, {role: "velocity", compose: "add"}]}}`: a role implies its name in the WGSL
//! and its type, so `id` is written only where a name must differ (`{id: "other_position", role:
//! "position", of: "other"}`), and an encoding only where the role's type has a choice (`{role:
//! "color", space: "LinearSrgb", alpha: "Straight"}`). A custom attribute keeps its own name:
//! `{attribute: "phase"}`. See `316-Simulation Roles.md`.

use crate::{AlphaEncoding, AngleUnit, DeclaredEncoding, DeclaredSpace, ElementRole, SlotId};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use strum::IntoEnumIterator;
use utils::{Error, Result, ResultExt, first_duplicate, user_error};

/// What an output of a Brick plays in a simulation, which calls it where its step calls the role.
#[derive(
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Debug,
    Serialize,
    Deserialize,
    strum::EnumIter,
    strum::Display,
    strum::EnumString,
)]
#[serde(rename_all = "snake_case")]
#[strum(serialize_all = "snake_case")]
pub enum SimulationRole {
    /// How many elements a spawner creates this step.
    EmitCount,
    /// Whether a spawner ended: it creates no more elements.
    Ended,
    /// What a spawner gives each element it creates.
    Spawn,
    /// What every element gets at its birth.
    Init,
    /// What an element takes of one of its neighbours, summed over them all for the force or the
    /// constraint reading the sum.
    Interact,
    /// A push, summed over every force, then integrated.
    Force,
    /// A correction of the integrated state.
    Constraint,
    /// A change once the step moved the elements.
    Evolve,
    /// Whether an element dies.
    Kill,
}

impl SimulationRole {
    /// The name of an output playing it when it declares none, and of the WGSL function computing
    /// it.
    pub fn name(self) -> SlotId {
        SlotId::normalized_from(&self.to_string())
    }

    /// The role written `name`; a user error listing them otherwise.
    pub fn named(name: &str) -> Result<Self> {
        name.parse().map_err(|_| {
            let names: Vec<String> = SimulationRole::iter()
                .map(|role| role.to_string())
                .collect();
            user_error!("`{name}` is no simulation role")
                .fix(format!("write one of {}", names.join(", ")))
        })
    }

    /// Whether its function reads an element: a spawner's question is asked before any exists.
    pub fn reads_an_element(self) -> bool {
        match self {
            SimulationRole::EmitCount | SimulationRole::Ended => false,
            SimulationRole::Spawn
            | SimulationRole::Init
            | SimulationRole::Interact
            | SimulationRole::Force
            | SimulationRole::Constraint
            | SimulationRole::Evolve
            | SimulationRole::Kill => true,
        }
    }

    /// Whether its function writes members of an element (a [`Returns`]): the others answer with a
    /// value of their own - a count, a verdict, a neighbour's share.
    pub fn writes(self) -> bool {
        match self {
            SimulationRole::Spawn
            | SimulationRole::Init
            | SimulationRole::Force
            | SimulationRole::Constraint
            | SimulationRole::Evolve => true,
            SimulationRole::EmitCount
            | SimulationRole::Ended
            | SimulationRole::Interact
            | SimulationRole::Kill => false,
        }
    }

    /// A user error for an output playing it wired in an ordinary graph, where it means nothing:
    /// a count of births, a verdict, a neighbour's share. A force is a vector field there.
    pub fn verify_wired(self) -> Result<()> {
        match self {
            SimulationRole::Init
            | SimulationRole::Force
            | SimulationRole::Constraint
            | SimulationRole::Evolve => Ok(()),
            SimulationRole::EmitCount
            | SimulationRole::Ended
            | SimulationRole::Spawn
            | SimulationRole::Interact
            | SimulationRole::Kill => Err(user_error!(
                "the output `{self}` plays a role of a simulation, which means nothing on a wire"
            )
            .fix("place its Brick in a particle scene, which calls it by its role")),
        }
    }
}

/// What a parameter of an output's function reads, or a member of what it returns writes: a part
/// of the element, or what its simulation passes it.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum ValueRole {
    /// `size` is derived from its parts, read only.
    Element(ElementRole),
    /// Its age over its lifetime, derived, read only.
    NormalizedAge,
    /// The part of `size` set once.
    BaseSize,
    /// The part of `size` that changes over its life.
    Scale,
    /// A push, returned by a force alone.
    Force,
    /// The random state the output draws from (`ptr<function, u32>`), one per call.
    Rng,
    /// What an `interact` output returned, summed over the neighbours.
    Interact,
    /// One of its Brick's own attributes, declared in its `attributes`.
    Attribute(SlotId),
}

impl ValueRole {
    /// The role a file writes `role: "<name>"`: an element's part (`position`, `element_id`), a
    /// derived one, `force`, `rng` or `interact`.
    pub fn named(name: &str) -> Result<Self> {
        Ok(match name {
            "normalized_age" => ValueRole::NormalizedAge,
            "base_size" => ValueRole::BaseSize,
            "scale" => ValueRole::Scale,
            "force" => ValueRole::Force,
            "rng" => ValueRole::Rng,
            "interact" => ValueRole::Interact,
            name => ValueRole::Element(ElementRole::named(name).ok_or_else(|| {
                user_error!("`{name}` is no role of a parameter or a returned member").fix(
                    "write an element's part (`position`, `velocity`, `color`, ...), `normalized_age`, `base_size`, `scale`, `force`, `rng` or `interact`, or `attribute: \"<id>\"` for one of the Brick's own",
                )
            })?),
        })
    }

    /// What a parameter or a member playing it is named in the WGSL when it declares no `id`.
    pub fn name(&self) -> SlotId {
        match self {
            ValueRole::Element(role) => role.slot_id(),
            ValueRole::NormalizedAge => SlotId::normalized_from("normalized_age"),
            ValueRole::BaseSize => SlotId::normalized_from("base_size"),
            ValueRole::Scale => SlotId::normalized_from("scale"),
            ValueRole::Force => SlotId::normalized_from("force"),
            ValueRole::Rng => SlotId::normalized_from("rng"),
            ValueRole::Interact => SlotId::normalized_from("interact"),
            ValueRole::Attribute(id) => id.clone(),
        }
    }

    /// A user error when an output playing `output` cannot read it.
    pub fn verify_read_by(&self, output: SimulationRole) -> Result<()> {
        let refused = |why: &str, fix: &str| {
            Err(user_error!("the output `{output}` reads `{}`, {why}", self.name()).fix(fix))
        };
        match self {
            ValueRole::Force => refused(
                "which no output reads",
                "forces are summed over the outputs, then integrated: read `velocity`",
            ),
            ValueRole::Interact => match output {
                SimulationRole::Force | SimulationRole::Constraint => Ok(()),
                _ => refused(
                    "which only a force or a constraint reads",
                    "read the neighbours' sum in a force or a constraint",
                ),
            },
            ValueRole::Rng => Ok(()),
            ValueRole::Element(_)
            | ValueRole::NormalizedAge
            | ValueRole::BaseSize
            | ValueRole::Scale
            | ValueRole::Attribute(_) => {
                if output.reads_an_element() {
                    Ok(())
                } else {
                    refused(
                        "a part of an element, before any exists",
                        "read only the Brick's inputs and `rng`",
                    )
                }
            }
        }
    }

    /// A user error when an output playing `output` cannot write it: a derived or read-only role,
    /// what its simulation passes, a force from anything but a force.
    pub fn verify_written_by(&self, output: SimulationRole) -> Result<()> {
        let name = self.name();
        let refused = |why: String, fix: &str| Err(user_error!("{why}").fix(fix));
        match self {
            ValueRole::Element(ElementRole::Id) => refused(
                format!("the output `{output}` writes an element's `{name}`"),
                "read it only: it identifies the element for its whole life",
            ),
            ValueRole::Element(ElementRole::Size) => refused(
                format!("the output `{output}` writes `size`, derived from its parts"),
                "write `base_size` (at birth) or `scale` (over its life)",
            ),
            ValueRole::NormalizedAge => refused(
                format!("the output `{output}` writes `normalized_age`, derived"),
                "write `age` or `lifetime`",
            ),
            ValueRole::Rng | ValueRole::Interact => refused(
                format!("the output `{output}` returns `{name}`, which its simulation passes it"),
                "take it as a parameter",
            ),
            ValueRole::Force if output != SimulationRole::Force => refused(
                format!("the output `{output}` returns a `force`"),
                "return it from an output playing `force`: forces are summed, then integrated",
            ),
            ValueRole::Force
            | ValueRole::Element(_)
            | ValueRole::BaseSize
            | ValueRole::Scale
            | ValueRole::Attribute(_) => Ok(()),
        }
    }
}

/// How a member an output writes composes with the other outputs' writes of it, in a step: one
/// Set, then every Multiply, then every Add.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Compose {
    #[default]
    Set,
    Multiply,
    Add,
}

/// Whose value a parameter reads: an `interact` output's other particle's, written `of: "other"`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Whose {
    #[default]
    Own,
    Other,
}

/// A parameter of an output's function: what it reads, named in the WGSL after its role unless it
/// declares an `id`.
#[derive(Clone, PartialEq, Debug, Deserialize)]
#[serde(try_from = "DeclaredRoleValue")]
pub struct RoleParameter {
    pub id: SlotId,
    pub role: ValueRole,
    pub of: Whose,
    /// What its code reads it in, where the role's type has a choice.
    pub encoding: DeclaredEncoding,
}

/// A member of what an output's function returns: what it writes, and how.
#[derive(Clone, PartialEq, Debug, Deserialize)]
#[serde(try_from = "DeclaredRoleValue")]
pub struct RoleMember {
    pub id: SlotId,
    pub role: ValueRole,
    pub compose: Compose,
    /// What its code writes it in, where the role's type has a choice.
    pub encoding: DeclaredEncoding,
}

/// What an output's function returns.
#[derive(Clone, PartialEq, Debug, Default, Deserialize)]
#[serde(try_from = "serde_json::Value")]
pub enum Returns {
    /// What its role implies: a count, a verdict, a force, a neighbour's share (an `interact`'s own
    /// struct of numbers).
    #[default]
    Implied,
    /// One member, the value returned.
    One(RoleMember),
    /// Several members, a WGSL struct whose fields are named after them.
    Members(Vec<RoleMember>),
}

/// The function of an output playing a simulation role, as its file declares it.
#[derive(Clone, PartialEq, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SimulationFunction {
    #[serde(default)]
    pub parameters: Vec<RoleParameter>,
    #[serde(default)]
    pub returns: Returns,
}

impl SimulationFunction {
    /// What it returns, member by member: those of [`Returns::Implied`] are its role's - a force
    /// returning a `force` - or none.
    pub fn returned_members(&self, role: SimulationRole) -> Vec<RoleMember> {
        match &self.returns {
            Returns::Implied if role == SimulationRole::Force => vec![RoleMember {
                id: ValueRole::Force.name(),
                role: ValueRole::Force,
                compose: Compose::Set,
                encoding: DeclaredEncoding::default(),
            }],
            Returns::Implied => Vec::new(),
            Returns::One(member) => vec![member.clone()],
            Returns::Members(members) => members.clone(),
        }
    }

    /// A user error when an output playing `role` cannot read or write what it declares, or
    /// declares a name, or a role written, twice.
    pub fn verify(&self, role: SimulationRole) -> Result<()> {
        for parameter in &self.parameters {
            let in_parameter = || format!("in the parameter `{}`", parameter.id);
            parameter
                .role
                .verify_read_by(role)
                .with_context(in_parameter)?;
            if parameter.of == Whose::Other && role != SimulationRole::Interact {
                return Err(user_error!(
                    "the output `{role}` reads another element's `{}`",
                    parameter.id
                )
                .fix("remove its `of`: only `interact` reads its neighbour"))
                .with_context(in_parameter);
            }
        }
        if let Some(duplicate) =
            first_duplicate(self.parameters.iter().map(|parameter| &parameter.id))
        {
            return Err(user_error!("two parameters are named `{duplicate}`")
                .fix("give one of them another `id`"));
        }
        match (&self.returns, role.writes(), role) {
            (Returns::Implied, true, SimulationRole::Force) | (Returns::Implied, false, _) => {}
            (Returns::Implied, true, _) => {
                return Err(user_error!("the output `{role}` declares no `returns`").fix(
                    r#"declare the members it writes: `returns: {role: "velocity"}`, or `returns: {members: [{role: "position"}, {role: "velocity"}]}`"#,
                ));
            }
            (Returns::One(_) | Returns::Members(_), false, _) => {
                return Err(user_error!("the output `{role}` declares a `returns`")
                    .fix("remove it: its role says what it returns"));
            }
            (Returns::One(_) | Returns::Members(_), true, _) => {}
        }
        let members = self.returned_members(role);
        for member in &members {
            let in_member = || format!("in the returned member `{}`", member.id);
            member
                .role
                .verify_written_by(role)
                .with_context(in_member)?;
            if member.role == ValueRole::Force && member.compose != Compose::Set {
                return Err(
                    user_error!("the `force` composes as `{:?}`", member.compose)
                        .fix("remove its `compose`: forces always add up"),
                )
                .with_context(in_member);
            }
        }
        if let Some(duplicate) = first_duplicate(members.iter().map(|member| &member.id)) {
            return Err(user_error!("two returned members are named `{duplicate}`")
                .fix("give one of them another `id`"));
        }
        let mut written = HashSet::new();
        if let Some(twice) = members.iter().find(|member| !written.insert(&member.role)) {
            return Err(
                user_error!("the output `{role}` writes `{}` twice", twice.role.name())
                    .fix("return it once"),
            );
        }
        Ok(())
    }
}

/// A parameter or a returned member as a file writes it.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DeclaredRoleValue {
    #[serde(default)]
    id: Option<SlotId>,
    #[serde(default)]
    role: Option<String>,
    #[serde(default)]
    attribute: Option<SlotId>,
    #[serde(default)]
    of: Option<Whose>,
    #[serde(default)]
    compose: Option<Compose>,
    #[serde(default)]
    space: Option<DeclaredSpace>,
    #[serde(default)]
    alpha: Option<AlphaEncoding>,
    #[serde(default)]
    unit: Option<AngleUnit>,
}

impl DeclaredRoleValue {
    /// Its name and its role: a role's, or an attribute's.
    fn named_role(&self) -> Result<(SlotId, ValueRole)> {
        let role = match (&self.role, &self.attribute) {
            (Some(role), None) => ValueRole::named(role)?,
            (None, Some(attribute)) => ValueRole::Attribute(attribute.clone()),
            (Some(_), Some(_)) => {
                return Err(user_error!("it declares both a `role` and an `attribute`")
                    .fix("keep one: an attribute of the Brick's own plays no role"));
            }
            (None, None) => {
                return Err(user_error!("it declares no `role`").fix(
                    r#"say what it is: `{role: "velocity"}`, or `{attribute: "<id>"}` for one of the Brick's own attributes"#,
                ));
            }
        };
        let id = self.id.clone().unwrap_or_else(|| role.name());
        Ok((id, role))
    }

    fn encoding(&self) -> DeclaredEncoding {
        DeclaredEncoding {
            space: self.space,
            alpha: self.alpha,
            unit: self.unit,
        }
    }
}

impl TryFrom<DeclaredRoleValue> for RoleParameter {
    type Error = Error;
    fn try_from(declared: DeclaredRoleValue) -> Result<Self> {
        let (id, role) = declared.named_role()?;
        if declared.compose.is_some() {
            return Err(user_error!("the parameter `{id}` declares a `compose`")
                .fix("remove it: only a returned member is composed"));
        }
        Ok(Self {
            id,
            role,
            of: declared.of.unwrap_or_default(),
            encoding: declared.encoding(),
        })
    }
}

impl TryFrom<DeclaredRoleValue> for RoleMember {
    type Error = Error;
    fn try_from(declared: DeclaredRoleValue) -> Result<Self> {
        let (id, role) = declared.named_role()?;
        if declared.of.is_some() {
            return Err(user_error!("the returned member `{id}` declares an `of`")
                .fix("remove it: an output writes its own element only"));
        }
        Ok(Self {
            id,
            role,
            compose: declared.compose.unwrap_or_default(),
            encoding: declared.encoding(),
        })
    }
}

/// One member, `{role: "velocity"}`, or several, `{members: [..]}`: told apart by hand, so a
/// type's name, which a role implies, is refused saying so.
impl TryFrom<serde_json::Value> for Returns {
    type Error = Error;
    fn try_from(declared: serde_json::Value) -> Result<Self> {
        returns_of(declared)
    }
}

fn returns_of(declared: serde_json::Value) -> Result<Returns> {
    if declared.is_string() {
        return Err(user_error!("it returns a type's name, {declared}").fix(
            r#"return members by their roles, which imply their types: `{role: "velocity"}`"#,
        ));
    }
    if let Some(members) = declared.get("members") {
        if declared.as_object().is_some_and(|object| object.len() > 1) {
            return Err(user_error!("`members` sits beside other keys")
                .fix("declare each member's keys inside it"));
        }
        return Ok(Returns::Members(serde_json::from_value(members.clone())?));
    }
    Ok(Returns::One(serde_json::from_value(declared)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn function(json: &str) -> SimulationFunction {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn a_role_implies_its_name() {
        let declared = function(
            r#"{"parameters": [{"role": "velocity"}, {"id": "other_position", "role": "position", "of": "other"}, {"attribute": "phase"}]}"#,
        );
        let names: Vec<&str> = (declared.parameters.iter())
            .map(|parameter| parameter.id.as_str())
            .collect();
        assert_eq!(names, ["velocity", "other_position", "phase"]);
        assert_eq!(declared.parameters[1].of, Whose::Other);
        assert_eq!(
            declared.parameters[2].role,
            ValueRole::Attribute(SlotId::new("phase").unwrap())
        );
    }

    #[test]
    fn a_derived_role_returned_is_refused() {
        for derived in ["size", "normalized_age", "element_id"] {
            let declared = function(&format!(r#"{{"returns": {{"role": "{derived}"}}}}"#));
            assert!(
                declared.verify(SimulationRole::Evolve).is_err(),
                "{derived}"
            );
        }
        let scale = function(r#"{"returns": {"role": "scale"}}"#);
        assert!(scale.verify(SimulationRole::Evolve).is_ok());
    }

    #[test]
    fn a_force_is_returned_by_a_force_alone() {
        assert!(function("{}").verify(SimulationRole::Force).is_ok());
        let pushing = function(r#"{"returns": {"role": "force"}}"#);
        assert!(pushing.verify(SimulationRole::Evolve).is_err());
        let read = function(r#"{"parameters": [{"role": "force"}]}"#);
        assert!(read.verify(SimulationRole::Force).is_err());
    }

    #[test]
    fn the_neighbours_sum_is_read_by_a_force_or_a_constraint() {
        let reading = function(r#"{"parameters": [{"id": "neighbors", "role": "interact"}]}"#);
        assert!(reading.verify(SimulationRole::Force).is_ok());
        assert!(reading.verify(SimulationRole::Evolve).is_err());
        let other = function(r#"{"parameters": [{"role": "position", "of": "other"}]}"#);
        assert!(other.verify(SimulationRole::Interact).is_ok());
        assert!(other.verify(SimulationRole::Force).is_err());
    }

    /// A spawner's count is asked before any element exists.
    #[test]
    fn a_count_reads_no_element() {
        let reading = function(r#"{"parameters": [{"role": "position"}]}"#);
        assert!(reading.verify(SimulationRole::EmitCount).is_err());
        let drawing = function(r#"{"parameters": [{"role": "rng"}]}"#);
        assert!(drawing.verify(SimulationRole::EmitCount).is_ok());
    }

    #[test]
    fn an_output_writing_members_declares_them_and_one_answering_does_not() {
        assert!(function("{}").verify(SimulationRole::Init).is_err());
        let verdict = function(r#"{"returns": {"role": "age"}}"#);
        assert!(verdict.verify(SimulationRole::Kill).is_err());
    }

    #[test]
    fn a_role_written_twice_is_refused() {
        let twice = function(
            r#"{"returns": {"members": [{"role": "velocity"}, {"id": "again", "role": "velocity"}]}}"#,
        );
        assert!(twice.verify(SimulationRole::Init).is_err());
    }

    #[test]
    fn members_compose_as_declared() {
        let declared = function(
            r#"{"returns": {"members": [{"role": "position"}, {"role": "velocity", "compose": "add"}]}}"#,
        );
        let composes: Vec<Compose> = (declared.returned_members(SimulationRole::Init).iter())
            .map(|member| member.compose)
            .collect();
        assert_eq!(composes, [Compose::Set, Compose::Add]);
        let forced = function(r#"{"returns": {"members": [{"role": "force", "compose": "add"}]}}"#);
        assert!(forced.verify(SimulationRole::Force).is_err());
    }

    #[test]
    fn a_returned_type_name_is_refused() {
        assert!(
            serde_json::from_str::<SimulationFunction>(r#"{"returns": "Displacement2D"}"#).is_err()
        );
        assert!(
            serde_json::from_str::<SimulationFunction>(r#"{"parameters": [{"id": "x"}]}"#).is_err(),
            "no role"
        );
    }

    #[test]
    fn a_lifecycle_output_is_refused_on_a_wire() {
        assert!(SimulationRole::Force.verify_wired().is_ok());
        for lifecycle in [
            SimulationRole::EmitCount,
            SimulationRole::Ended,
            SimulationRole::Kill,
            SimulationRole::Spawn,
            SimulationRole::Interact,
        ] {
            let error = lifecycle.verify_wired().unwrap_err().to_string();
            assert!(error.contains(&lifecycle.to_string()), "{error}");
        }
    }

    #[test]
    fn a_role_is_named_as_written() {
        assert_eq!(
            SimulationRole::named("emit_count").unwrap(),
            SimulationRole::EmitCount
        );
        assert!(SimulationRole::named("constrain").is_err());
    }
}
