//! Which particles a rule's stages run on, or a renderer draws.

use super::{AttributeKey, Dimension, attribute_wgsl_type, role_encoding};
use runtime::NodeId;
use serde::{Deserialize, Serialize};
use slots::{ElementRole, Encoding, SlotId};
use utils::{Result, ResultExt, internal_error, user_error};

/// Which particles pass: those of one of its `sources`, and for which its `condition` holds. The
/// default lets every particle pass.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Default, Serialize, Deserialize)]
pub struct ParticleFilter {
    /// The spawn sources whose particles pass, by the UiNode placing each; empty for every
    /// source. On an Init rule it picks the births the rule joins, at no cost; anywhere else it
    /// tests the hidden attribute of each particle's source (`AttributeKey::Spawner`).
    pub sources: Vec<NodeId>,
    /// A WGSL boolean expression over the particle's roles, each named as rule code names it
    /// (`age > 2.0 && position.y < 0.0`), and over the role-less columns its Table spawners copy
    /// into their particles, each by its name (`weight > 2.0`).
    // TODO(Particles) a public custom attribute readable too, once a WGSL name for
    // `<instance>.<id>` is decided.
    pub condition: Option<String>,
}

impl ParticleFilter {
    pub fn lets_every_particle_pass(&self) -> bool {
        self.sources.is_empty() && self.condition.is_none()
    }

    /// The roles its condition reads, by the identifiers it names that are roles' names.
    pub fn condition_roles(&self) -> Vec<ElementRole> {
        (self.condition_names().into_iter())
            .filter_map(ElementRole::named)
            .collect()
    }

    /// What its condition reads, in the order it first names each: the roles, and those of
    /// `columns` - the role-less columns the Table spawners copy into their particles
    /// (`forwarded_columns`) - each with the encoding it is stored in, in `dimension`.
    pub fn condition_reads(
        &self,
        columns: &[(SlotId, Encoding)],
        dimension: Dimension,
    ) -> Vec<(AttributeKey, Encoding)> {
        (self.condition_names().into_iter())
            .filter_map(|name| match ElementRole::named(name) {
                Some(role) => Some((AttributeKey::Role(role), role_encoding(role, dimension))),
                None => (columns.iter())
                    .find(|(id, _)| id.as_str() == name)
                    .map(|(id, encoding)| (AttributeKey::Column(id.clone()), *encoding)),
            })
            .collect()
    }

    /// The identifiers its condition names, each once - those following a `.` being members,
    /// never names of its own.
    fn condition_names(&self) -> Vec<&str> {
        let Some(condition) = &self.condition else {
            return Vec::new();
        };
        let mut names = Vec::new();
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
                let name = &condition[start..end];
                if !after_dot && !names.contains(&name) {
                    names.push(name);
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
        names
    }

    /// The WGSL function its condition is, named `condition`, taking what it reads
    /// (`condition_reads`) by name, in order.
    pub(super) fn condition_wgsl(
        &self,
        columns: &[(SlotId, Encoding)],
        dimension: Dimension,
    ) -> Result<Option<String>> {
        let Some(condition) = &self.condition else {
            return Ok(None);
        };
        let parameters = (self.condition_reads(columns, dimension).into_iter())
            .map(|(key, encoding)| {
                let name = match key {
                    AttributeKey::Role(role) => role.slot_id(),
                    AttributeKey::Column(id) => id,
                    AttributeKey::Custom(..) | AttributeKey::Spawner => {
                        return Err(internal_error!("a condition reads {key:?}"));
                    }
                };
                Ok(format!("{name}: {}", attribute_wgsl_type(encoding)?))
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(Some(format!(
            "fn condition({}) -> bool {{\n    return {condition};\n}}\n",
            parameters.join(", ")
        )))
    }

    /// A user error when its condition is no boolean expression over the roles in `dimension` and
    /// `columns` (`condition_reads`), with what the shader compiler says.
    pub fn verify(&self, columns: &[(SlotId, Encoding)], dimension: Dimension) -> Result<()> {
        let Some(function) = self.condition_wgsl(columns, dimension)? else {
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
            "write a WGSL boolean expression over the particle's roles and its Table's columns, such as `age > 2.0 && position.y < 0.0`",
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
        .fix("write a WGSL boolean expression over the particle's roles and its Table's columns")?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use slots::FloatWidth;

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

    /// A Table spawner's column is read by its name, in its own encoding; a name no role nor
    /// column has is read nowhere.
    #[test]
    fn a_condition_reads_the_columns_it_names() {
        let weight = SlotId::new("weight").unwrap();
        let columns = [(weight.clone(), Encoding::Number(FloatWidth::F32))];
        let reads =
            filter("weight > 2.0 && age < heaviness").condition_reads(&columns, Dimension::Two);
        assert_eq!(
            reads,
            [
                (
                    AttributeKey::Column(weight),
                    Encoding::Number(FloatWidth::F32)
                ),
                (
                    AttributeKey::Role(ElementRole::Age),
                    Encoding::Number(FloatWidth::F32)
                ),
            ]
        );
    }

    #[test]
    fn a_condition_that_is_no_boolean_is_the_user_s_error() {
        let columns = [(
            SlotId::new("weight").unwrap(),
            Encoding::Vector2(FloatWidth::F32),
        )];
        for right in ["age > 2.0 && position.y < 0.0", "weight.x > 1.0"] {
            assert!(
                filter(right).verify(&columns, Dimension::Two).is_ok(),
                "{right}"
            );
        }
        for wrong in ["age + 1.0", "age >", "nothing > 1.0", "weight > 1.0"] {
            let error = filter(wrong).verify(&columns, Dimension::Two).unwrap_err();
            assert_eq!(error.kind(), utils::ErrorKind::User, "{wrong}");
        }
    }
}
