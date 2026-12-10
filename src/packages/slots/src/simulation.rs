//! The roles of a simulation of a population - particles, agents, a fluid's cells - which the
//! outputs of a Brick play, and their functions' parameters and returned members: see
//! `316-Simulation Roles.md`, and `docs/Writing nodes/Bricks.md` for how a file declares them.

use crate::{
    ClockRole, DeclaredEncoding, ElementRole, NameOrObject, SlotId, names_of, parse_one_of,
};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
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
    /// A correction of the integrated state. Never of the velocity, which the step derives from
    /// how far the constraints moved the element.
    Constraint,
    /// A change once the step moved the elements and derived their velocity.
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

    /// A user error listing the roles when `name` is none of them.
    pub fn from_name(name: &str) -> Result<Self> {
        parse_one_of(name, "simulation role")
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
    pub fn writes_members(self) -> bool {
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
}

/// What a parameter of an output's function reads, or a member of what it returns writes.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum ValueRole {
    /// A part of the element; its `size`, derived from its parts, is read only.
    Element(ElementRole),
    Simulation(SimulationValue),
    /// A part of its simulation's clock: `frame_delta`, the duration of the step calling it, in
    /// seconds - a substep's when it substeps.
    Clock(ClockRole),
    /// One of its Brick's own attributes, declared in its `attributes`.
    Attribute(SlotId),
}

/// What a parameter or a returned member plays that is no part of an element: one derived from
/// them, or what its simulation passes or sums.
#[derive(
    Clone, Copy, PartialEq, Eq, Hash, Debug, strum::EnumIter, strum::Display, strum::EnumString,
)]
#[strum(serialize_all = "snake_case")]
pub enum SimulationValue {
    /// The element's age over its lifetime, derived, read only.
    NormalizedAge,
    /// The part of `size` set once.
    BaseSize,
    /// The part of `size` that changes over its life.
    Scale,
    /// What a force returns: a push, summed over the forces, then integrated, which no output
    /// reads.
    Force,
    /// The random state the output draws from (`ptr<function, u32>`), one per call.
    Rng,
    /// What an `interact` output returned, summed over the neighbours.
    Interact,
    /// The shape every element of its simulation is drawn and collides as, a `u32`
    /// (`ParticleShape::index`). The same for every element of a simulation, which its compiler
    /// folds.
    ParticleShape,
}

/// Attached to the refusal of a constraint writing `velocity`, which rules written before the step
/// derived the velocity did: a project's older copy of a shipped rule, which updating it from the
/// library fixes.
#[derive(Debug)]
pub struct RuleFromBeforeDerivedVelocity;

impl ValueRole {
    /// The role a file writes `role: "<name>"`: an element's part (`position`, `element_id`), a
    /// derived one, `force`, `rng` or `interact`.
    pub fn from_name(name: &str) -> Result<Self> {
        if let Ok(value) = name.parse() {
            return Ok(ValueRole::Simulation(value));
        }
        if let Some(clock) = ClockRole::iter().find(|clock| clock.slot_id().as_str() == name) {
            return Ok(ValueRole::Clock(clock));
        }
        let element = ElementRole::from_name(name).ok_or_else(|| {
            user_error!("`{name}` is no role of a parameter or a returned member").fix(format!(
                "write an element's part (`position`, `velocity`, `color`, ...) or {}, or name one of the Brick's own attributes",
                names_of::<SimulationValue>()
            ))
        })?;
        Ok(ValueRole::Element(element))
    }

    /// What a parameter or a member playing it is named in the WGSL when it declares no `id`.
    pub fn name(&self) -> SlotId {
        match self {
            ValueRole::Element(role) => role.slot_id(),
            ValueRole::Simulation(value) => SlotId::normalized_from(&value.to_string()),
            ValueRole::Clock(clock) => clock.slot_id(),
            ValueRole::Attribute(id) => id.clone(),
        }
    }

    /// A user error when an output playing `output` cannot read it.
    pub fn verify_read_by(&self, output: SimulationRole) -> Result<()> {
        let refused = |why: &str, fix: &str| {
            Err(user_error!("the output `{output}` reads `{}`, {why}", self.name()).fix(fix))
        };
        match self {
            ValueRole::Simulation(SimulationValue::Force) => refused(
                "which no output reads",
                "forces are summed over the outputs, then integrated: read `velocity`",
            ),
            ValueRole::Simulation(SimulationValue::Interact) => match output {
                SimulationRole::Force | SimulationRole::Constraint => Ok(()),
                _ => refused(
                    "which only a force or a constraint reads",
                    "read the neighbours' sum in a force or a constraint",
                ),
            },
            ValueRole::Simulation(SimulationValue::Rng | SimulationValue::ParticleShape)
            | ValueRole::Clock(ClockRole::FrameDelta) => Ok(()),
            ValueRole::Clock(
                ClockRole::CurrentTime
                | ClockRole::FrameIndex
                | ClockRole::StepIndex
                | ClockRole::FrameRate
                | ClockRole::TimeJump,
            ) => refused(
                "which a simulation does not pass yet",
                "read `frame_delta`, the duration of the step",
            ),
            ValueRole::Element(_)
            | ValueRole::Simulation(
                SimulationValue::NormalizedAge | SimulationValue::BaseSize | SimulationValue::Scale,
            )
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
    /// what its simulation passes, a force from anything but a force, a velocity from a
    /// constraint.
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
            ValueRole::Simulation(SimulationValue::NormalizedAge) => refused(
                format!("the output `{output}` writes `normalized_age`, derived"),
                "write `age` or `lifetime`",
            ),
            ValueRole::Simulation(
                SimulationValue::Rng | SimulationValue::Interact | SimulationValue::ParticleShape,
            )
            | ValueRole::Clock(_) => refused(
                format!("the output `{output}` returns `{name}`, which its simulation passes it"),
                "take it as a parameter",
            ),
            ValueRole::Element(ElementRole::Velocity) if output == SimulationRole::Constraint => {
                refused(
                    format!(
                        "the output `{output}` writes `velocity`, which the step derives from how far the constraints moved the particle"
                    ),
                    "change it in an `evolve`",
                )
                .map_err(|error| error.attach(RuleFromBeforeDerivedVelocity))
            }
            ValueRole::Simulation(SimulationValue::Force) if output != SimulationRole::Force => {
                refused(
                    format!("the output `{output}` returns a `force`"),
                    "return it from an output playing `force`: forces are summed, then integrated",
                )
            }
            ValueRole::Simulation(
                SimulationValue::Force | SimulationValue::BaseSize | SimulationValue::Scale,
            )
            | ValueRole::Element(_)
            | ValueRole::Attribute(_) => Ok(()),
        }
    }
}

/// How a member an output writes composes with the other outputs' writes of it, in a step: one
/// Set, then every Multiply, then every Add.
#[derive(
    Clone, Copy, PartialEq, Eq, Hash, Debug, Default, Serialize, Deserialize, strum::Display,
)]
#[serde(rename_all = "snake_case")]
#[strum(serialize_all = "snake_case")]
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
#[derive(Clone, PartialEq, Debug)]
pub struct RoleParameter {
    pub id: SlotId,
    pub role: ValueRole,
    pub of: Whose,
    /// What its code reads it in, where the role's type has a choice.
    pub encoding: DeclaredEncoding,
}

/// A member of what an output's function returns: what it writes, and how.
#[derive(Clone, PartialEq, Debug)]
pub struct RoleMember {
    pub id: SlotId,
    pub role: ValueRole,
    pub compose: Compose,
    /// What its code writes it in, where the role's type has a choice.
    pub encoding: DeclaredEncoding,
}

/// What an output's function returns.
#[derive(Clone, PartialEq, Debug, Default)]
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

/// The function of an output playing a simulation role, as its file declares it: read from a
/// [`SimulationFunctionShape`].
#[derive(Clone, PartialEq, Debug, Default)]
pub struct SimulationFunction {
    pub parameters: Vec<RoleParameter>,
    pub returns: Returns,
}

impl SimulationFunction {
    /// What it returns, member by member: those of [`Returns::Implied`] are its role's - a force
    /// returning a `force` - or none.
    pub fn returned_members(&self, role: SimulationRole) -> Cow<'_, [RoleMember]> {
        match &self.returns {
            Returns::Implied if role == SimulationRole::Force => {
                let force = ValueRole::Simulation(SimulationValue::Force);
                Cow::Owned(vec![RoleMember {
                    id: force.name(),
                    role: force,
                    compose: Compose::Set,
                    encoding: DeclaredEncoding::default(),
                }])
            }
            Returns::Implied => Cow::Borrowed(&[]),
            Returns::One(member) => Cow::Borrowed(std::slice::from_ref(member)),
            Returns::Members(members) => Cow::Borrowed(members),
        }
    }

    /// A user error when an output playing `role` cannot read or write what it declares, or
    /// declares a name, or a role written, twice.
    pub fn verify(&self, role: SimulationRole) -> Result<()> {
        self.verify_parameters(role)?;
        self.verify_returned_members(role)
    }

    fn verify_parameters(&self, role: SimulationRole) -> Result<()> {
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
                .fix("read its own element's: only `interact` reads its neighbour's"))
                .with_context(in_parameter);
            }
        }
        if let Some(duplicate) =
            first_duplicate(self.parameters.iter().map(|parameter| &parameter.id))
        {
            return Err(user_error!("two parameters are named `{duplicate}`")
                .fix("name one of them otherwise"));
        }
        Ok(())
    }

    fn verify_returned_members(&self, role: SimulationRole) -> Result<()> {
        let declares_members = self.returns != Returns::Implied;
        // A force returns its push when it declares nothing else.
        if role.writes_members() && !declares_members && role != SimulationRole::Force {
            return Err(user_error!("the output `{role}` declares no member it returns").fix(
                "declare what it writes: a member playing a role of the element, `velocity`, or several, a struct",
            ));
        }
        if !role.writes_members() && declares_members {
            return Err(
                user_error!("the output `{role}` declares members it returns")
                    .fix("declare none: its role says what it returns"),
            );
        }
        let members = self.returned_members(role);
        let force = ValueRole::Simulation(SimulationValue::Force);
        if role == SimulationRole::Force && !members.iter().any(|member| member.role == force) {
            return Err(user_error!("the output `force` returns no push").fix(
                "return a member playing `force` among its members, or declare none, returning the push alone",
            ));
        }
        for member in members.iter() {
            let in_member = || format!("in the returned member `{}`", member.id);
            member
                .role
                .verify_written_by(role)
                .with_context(in_member)?;
            if member.role == force && member.compose != Compose::Set {
                return Err(user_error!("the `force` composes as `{}`", member.compose)
                    .fix("compose it as `set`: forces always add up"))
                .with_context(in_member);
            }
        }
        if let Some(duplicate) = first_duplicate(members.iter().map(|member| &member.id)) {
            return Err(user_error!("two returned members are named `{duplicate}`")
                .fix("name one of them otherwise"));
        }
        if let Some(twice) = first_duplicate(members.iter().map(|member| &member.role)) {
            return Err(
                user_error!("the output `{role}` writes `{}` twice", twice.name())
                    .fix("return it once"),
            );
        }
        Ok(())
    }
}

/// The function of an output playing a simulation role as a file writes it, before anything is
/// checked: serde reads it, keeping where a malformed one is, then
/// `SimulationFunction::try_from` checks what serde cannot, its errors saying how to fix them.
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SimulationFunctionShape {
    #[serde(default)]
    pub parameters: Vec<RoleValueShape>,
    /// One member, `{role: "velocity"}`, or several, `{members: [..]}`; a type's name is refused,
    /// which a role implies.
    #[serde(default)]
    pub returns: Option<NameOrObject<RoleValueShape>>,
}

/// A parameter or a returned member as a file writes it.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoleValueShape {
    #[serde(default)]
    pub id: Option<SlotId>,
    #[serde(default)]
    pub role: Option<String>,
    #[serde(default)]
    pub attribute: Option<SlotId>,
    #[serde(default)]
    pub of: Option<Whose>,
    #[serde(default)]
    pub compose: Option<Compose>,
    #[serde(flatten)]
    pub encoding: DeclaredEncoding,
    /// What a `returns` writes when it returns several members: then it declares nothing else.
    #[serde(default)]
    pub members: Option<Vec<RoleValueShape>>,
}

impl TryFrom<SimulationFunctionShape> for SimulationFunction {
    type Error = Error;
    fn try_from(shape: SimulationFunctionShape) -> Result<Self> {
        let parameters = (shape.parameters.into_iter())
            .map(RoleParameter::try_from)
            .collect::<Result<_>>()
            .context("in its `parameters`")?;
        let returns = match shape.returns {
            None => Returns::Implied,
            Some(returns) => Returns::try_from(returns).context("in its `returns`")?,
        };
        Ok(Self {
            parameters,
            returns,
        })
    }
}

impl RoleValueShape {
    /// Its name and its role: a role's, or an attribute's.
    fn named_role(&self) -> Result<(SlotId, ValueRole)> {
        if self.members.is_some() {
            return Err(user_error!("it lists `members` among its keys").fix(
                "list members only on their own, as what an output returns: each its own role",
            ));
        }
        let role = match (&self.role, &self.attribute) {
            (Some(role), None) => ValueRole::from_name(role)?,
            (None, Some(attribute)) => ValueRole::Attribute(attribute.clone()),
            (Some(_), Some(_)) => {
                return Err(user_error!("it plays both a role and an attribute")
                    .fix("keep one: an attribute of the Brick's own plays no role"));
            }
            (None, None) => {
                return Err(user_error!("it plays no role").fix(
                    "say what it is: a role of the element (`velocity`, ...), or one of the Brick's own attributes",
                ));
            }
        };
        let id = self.id.clone().unwrap_or_else(|| role.name());
        Ok((id, role))
    }
}

impl TryFrom<RoleValueShape> for RoleParameter {
    type Error = Error;
    fn try_from(shape: RoleValueShape) -> Result<Self> {
        let (id, role) = shape.named_role()?;
        if shape.compose.is_some() {
            return Err(user_error!("the parameter `{id}` declares how it composes")
                .fix("remove its `compose`: only a returned member is composed"));
        }
        Ok(Self {
            id,
            role,
            of: shape.of.unwrap_or_default(),
            encoding: shape.encoding,
        })
    }
}

impl TryFrom<RoleValueShape> for RoleMember {
    type Error = Error;
    fn try_from(shape: RoleValueShape) -> Result<Self> {
        let (id, role) = shape.named_role()?;
        if shape.of.is_some() {
            return Err(
                user_error!("the returned member `{id}` declares whose it is")
                    .fix("remove its `of`: an output writes its own element only"),
            );
        }
        Ok(Self {
            id,
            role,
            compose: shape.compose.unwrap_or_default(),
            encoding: shape.encoding,
        })
    }
}

impl TryFrom<NameOrObject<RoleValueShape>> for Returns {
    type Error = Error;
    fn try_from(shape: NameOrObject<RoleValueShape>) -> Result<Self> {
        let shape = match shape {
            NameOrObject::Name(name) => {
                return Err(user_error!("it returns a type's name, `{name}`").fix(
                    "return members by their roles, which imply their types: a member playing `velocity`",
                ));
            }
            NameOrObject::Object(shape) => shape,
        };
        let Some(members) = shape.members else {
            return Ok(Returns::One(RoleMember::try_from(shape)?));
        };
        let RoleValueShape {
            id: None,
            role: None,
            attribute: None,
            of: None,
            compose: None,
            encoding,
            members: _,
        } = shape
        else {
            return Err(user_error!("its `members` sit beside other keys")
                .fix("declare each member's keys inside it"));
        };
        if encoding != DeclaredEncoding::default() {
            return Err(user_error!("its `members` sit beside an encoding's keys")
                .fix("declare each member's encoding inside it"));
        }
        Ok(Returns::Members(
            (members.into_iter())
                .map(RoleMember::try_from)
                .collect::<Result<_>>()?,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn function(json: &str) -> SimulationFunction {
        read(json).unwrap()
    }

    fn read(json: &str) -> Result<SimulationFunction> {
        let shape: SimulationFunctionShape = serde_json::from_str(json)?;
        SimulationFunction::try_from(shape)
    }

    #[test]
    fn a_role_implies_its_name() {
        let declared = function(
            r#"{"parameters": [{"role": "velocity"}, {"id": "other_position", "role": "position", "of": "other"}, {"attribute": "phase"}, {"role": "rng"}]}"#,
        );
        let names: Vec<&str> = (declared.parameters.iter())
            .map(|parameter| parameter.id.as_str())
            .collect();
        assert_eq!(names, ["velocity", "other_position", "phase", "rng"]);
        assert_eq!(declared.parameters[1].of, Whose::Other);
        assert_eq!(
            declared.parameters[2].role,
            ValueRole::Attribute(SlotId::new("phase").unwrap())
        );
        assert_eq!(
            declared.parameters[3].role,
            ValueRole::Simulation(SimulationValue::Rng)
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

    /// The step derives the velocity from what the constraints moved: one written there too
    /// would count the move twice.
    #[test]
    fn a_constraint_writes_no_velocity() {
        let writes_velocity =
            function(r#"{"returns": {"members": [{"role": "position"}, {"role": "velocity"}]}}"#);
        assert!(writes_velocity.verify(SimulationRole::Constraint).is_err());
        assert!(writes_velocity.verify(SimulationRole::Evolve).is_ok());
        let reads_velocity =
            function(r#"{"parameters": [{"role": "velocity"}], "returns": {"role": "position"}}"#);
        assert!(reads_velocity.verify(SimulationRole::Constraint).is_ok());
    }

    #[test]
    fn a_force_returning_no_push_is_refused() {
        for returns in [
            r#"{"role": "force"}"#,
            r#"{"members": [{"role": "force"}, {"attribute": "phase"}]}"#,
        ] {
            let declared = function(&format!(r#"{{"returns": {returns}}}"#));
            assert!(declared.verify(SimulationRole::Force).is_ok(), "{returns}");
        }
        for returns in [r#"{"role": "velocity"}"#, r#"{"members": []}"#] {
            let declared = function(&format!(r#"{{"returns": {returns}}}"#));
            assert!(declared.verify(SimulationRole::Force).is_err(), "{returns}");
        }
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
        assert!(read(r#"{"returns": "Displacement2D"}"#).is_err());
        assert!(read(r#"{"parameters": [{"id": "x"}]}"#).is_err(), "no role");
        assert!(
            read(r#"{"returns": {"role": "age", "members": [{"role": "age"}]}}"#).is_err(),
            "members beside a member's keys"
        );
    }

    #[test]
    fn a_role_is_named_as_written() {
        assert_eq!(
            SimulationRole::from_name("emit_count").unwrap(),
            SimulationRole::EmitCount
        );
        assert!(SimulationRole::from_name("constrain").is_err());
    }
}
