//! Which particles a rule's stages run on, or a renderer draws.

use super::{Dimension, attribute_wgsl_type, role_encoding};
use runtime::NodeId;
use serde::{Deserialize, Serialize};
use slots::ElementRole;
use utils::{Result, ResultExt, user_error};

/// Which particles pass: those of one of its `sources`, and for which its `condition` holds. The
/// default lets every particle pass.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Default, Serialize, Deserialize)]
pub struct ParticleFilter {
    /// The spawn sources whose particles pass, by the UiNode placing each; empty for every
    /// source. On an Init rule it picks the births the rule joins, at no cost; anywhere else it
    /// tests the hidden attribute of each particle's source (`AttributeKey::Spawner`).
    pub sources: Vec<NodeId>,
    /// A WGSL boolean expression over the particle's roles, each named as rule code names it
    /// (`age > 2.0 && position.y < 0.0`).
    // TODO(Particles) a public custom attribute and a passed-through column readable too: the
    // former once a WGSL name for `<instance>.<id>` is decided, the latter once whether
    // forwarded columns are copied into the pool at birth is (step 9c's open question).
    pub condition: Option<String>,
}

impl ParticleFilter {
    pub fn lets_every_particle_pass(&self) -> bool {
        self.sources.is_empty() && self.condition.is_none()
    }

    /// The roles its condition reads, by the identifiers it names that are roles' names - those
    /// following a `.` being members, never roles.
    pub fn condition_roles(&self) -> Vec<ElementRole> {
        let Some(condition) = &self.condition else {
            return Vec::new();
        };
        let mut roles = Vec::new();
        let mut characters = condition.char_indices().peekable();
        let mut after_dot = false;
        while let Some((start, character)) = characters.next() {
            if character.is_alphabetic() || character == '_' {
                let mut end = start + character.len_utf8();
                while let Some(&(at, next)) = characters.peek() {
                    if !(next.is_alphanumeric() || next == '_') {
                        break;
                    }
                    end = at + next.len_utf8();
                    characters.next();
                }
                if !after_dot
                    && let Some(role) = ElementRole::named(&condition[start..end])
                    && !roles.contains(&role)
                {
                    roles.push(role);
                }
                after_dot = false;
            } else if character.is_ascii_digit() {
                // A number's digits and suffix, never an identifier: `1e5f`.
                while characters
                    .peek()
                    .is_some_and(|(_, next)| next.is_alphanumeric() || *next == '.')
                {
                    characters.next();
                }
                after_dot = false;
            } else if !character.is_whitespace() {
                after_dot = character == '.';
            }
        }
        roles
    }

    /// The WGSL function its condition is, named `condition`, taking each of its roles by name.
    pub(super) fn condition_wgsl(&self, dimension: Dimension) -> Result<Option<String>> {
        let Some(condition) = &self.condition else {
            return Ok(None);
        };
        let parameters = (self.condition_roles().into_iter())
            .map(|role| {
                Ok(format!(
                    "{}: {}",
                    role.slot_id(),
                    attribute_wgsl_type(role_encoding(role, dimension))?
                ))
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(Some(format!(
            "fn condition({}) -> bool {{\n    return {condition};\n}}\n",
            parameters.join(", ")
        )))
    }

    /// A user error when its condition is no boolean expression over the roles in `dimension`,
    /// with what the shader compiler says.
    pub fn verify(&self, dimension: Dimension) -> Result<()> {
        let Some(function) = self.condition_wgsl(dimension)? else {
            return Ok(());
        };
        let wgsl = format!("{}{function}", dimension.aliases_wgsl());
        let module = naga::front::wgsl::parse_str(&wgsl).map_err(|error| {
            user_error!(
                "the filter's condition does not compile: {}",
                error.emit_to_string(&wgsl)
            )
        });
        let module = module.fix(
            "write a WGSL boolean expression over the particle's roles, such as `age > 2.0 && position.y < 0.0`",
        )?;
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all(),
        )
        .validate(&module)
        .map_err(|error| {
            user_error!(
                "the filter's condition does not compile: {}",
                error.emit_to_string(&wgsl)
            )
        })
        .fix("write a WGSL boolean expression over the particle's roles")?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filter(condition: &str) -> ParticleFilter {
        ParticleFilter {
            sources: Vec::new(),
            condition: Some(condition.to_owned()),
        }
    }

    /// A member named like a role is no read of it, nor a number's exponent.
    #[test]
    fn a_condition_reads_the_roles_it_names_never_a_member() {
        let roles = filter("age > 2e1 && position.y < velocity.x * 1.5e-2").condition_roles();
        assert_eq!(
            roles,
            [
                ElementRole::Age,
                ElementRole::Position,
                ElementRole::Velocity
            ]
        );
        assert!(filter("color.age > 0.0").condition_roles() == [ElementRole::Color]);
    }

    #[test]
    fn a_condition_that_is_no_boolean_is_the_user_s_error() {
        assert!(
            filter("age > 2.0 && position.y < 0.0")
                .verify(Dimension::Two)
                .is_ok()
        );
        for wrong in ["age + 1.0", "age >", "nothing > 1.0"] {
            let error = filter(wrong).verify(Dimension::Two).unwrap_err();
            assert_eq!(error.kind(), utils::ErrorKind::User, "{wrong}");
        }
    }
}
