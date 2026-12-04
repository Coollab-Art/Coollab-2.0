//! Which particles a rule's stages run on, or a renderer draws.

use super::system_plan::source_hash;
use super::{AttributeKey, Dimension, attribute_wgsl_type, role_encoding};
use crate::parse_wgsl::parse_validated_wgsl_on_any_thread;
use crate::wgsl_composer::family_aliases_wgsl;
use naga::keywords::wgsl::{BUILTIN_IDENTIFIERS, RESERVED};
use naga::valid::FunctionInfo;
use naga::{Expression, Function, Handle, Module, Statement};
use runtime::UiNodePath;
use serde::{Deserialize, Serialize};
use slots::{ElementRole, Encoding, SimulationRole, SlotId, ValueTypeFamily};
use strum::IntoEnumIterator;
use std::sync::{LazyLock, Mutex};
use utils::{RecentCache, Result, ResultExt, internal_error, lock, user_error};

/// Whether a filter on a rule decides which particles its output playing `role` runs for: every
/// output over a particle, never a spawning one, which has no particle to test yet.
pub fn is_filtered(role: SimulationRole) -> bool {
    match role {
        SimulationRole::EmitCount | SimulationRole::Ended | SimulationRole::Spawn => false,
        SimulationRole::Init
        | SimulationRole::Interact
        | SimulationRole::Force
        | SimulationRole::Constraint
        | SimulationRole::Evolve
        | SimulationRole::Kill => true,
    }
}

/// The name of the function a condition is the body of.
pub(super) const CONDITION: &str = "condition";

/// What a user can do about a condition that does not compile.
const WRITE_A_CONDITION: &str = "write a WGSL boolean expression over the particle's roles and the columns its Table spawners copy, such as `age > 2.0 && position.y < 0.0`";

/// Which particles pass: those of one of its `sources`, and for which its `condition` holds. The
/// default lets every particle pass. Its sources are its system's members, or as a UiNode authors
/// it, UiNodes of its scene (`ParticleFilter<NodeId>`).
#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub struct ParticleFilter<Source = UiNodePath> {
    /// The spawn sources whose particles pass, by the UiNode placing each; empty for every
    /// source. On an Init rule it picks the births the rule joins, at no cost; anywhere else it
    /// tests the hidden attribute of each particle's source (`AttributeKey::Source`).
    pub sources: Vec<Source>,
    /// A WGSL boolean expression over the particle's roles, each named as rule code names it
    /// (`age > 2.0 && position.y < 0.0`), and over the role-less columns its Table spawners copy
    /// into their particles, each by its name (`weight > 2.0`).
    // TODO(Particles) a public custom attribute readable too, once a WGSL name for
    // `<instance>.<id>` is decided.
    pub condition: Option<String>,
}

impl<Source> Default for ParticleFilter<Source> {
    fn default() -> Self {
        Self {
            sources: Vec::new(),
            condition: None,
        }
    }
}

impl<Source: Clone + PartialEq> ParticleFilter<Source> {
    pub fn lets_every_particle_pass(&self) -> bool {
        self.sources.is_empty() && self.condition.is_none()
    }

    /// Whether it lets the particles of `source` pass, its condition aside: naming no source
    /// lets every source's.
    pub fn passes_source(&self, source: &Source) -> bool {
        self.sources.is_empty() || self.sources.contains(source)
    }

    /// It, naming `sources` instead of its own.
    pub fn with_sources<To>(&self, sources: Vec<To>) -> ParticleFilter<To> {
        ParticleFilter {
            sources,
            condition: self.condition.clone(),
        }
    }

    /// What passes both it and `other`: the sources both name, and both conditions; `None` when
    /// they name no source in common, so that no particle passes.
    pub fn and(&self, other: &ParticleFilter<Source>) -> Option<ParticleFilter<Source>> {
        let sources = if self.sources.is_empty() {
            other.sources.clone()
        } else {
            let common: Vec<Source> = (self.sources.iter())
                .filter(|source| other.passes_source(source))
                .cloned()
                .collect();
            if common.is_empty() {
                return None;
            }
            common
        };
        let condition = match (&self.condition, &other.condition) {
            (Some(mine), Some(theirs)) => Some(format!("({mine}) && ({theirs})")),
            (Some(one), None) | (None, Some(one)) => Some(one.clone()),
            (None, None) => None,
        };
        Some(ParticleFilter { sources, condition })
    }

    /// What its condition reads, each with the encoding it is stored in, in `dimension`: the roles
    /// it names, then those of `columns` - the role-less columns the Table spawners copy into
    /// their particles (`copied_columns_of`). A user error as [`Self::verify`] says.
    pub fn condition_reads(
        &self,
        columns: &[(SlotId, Encoding)],
        dimension: Dimension,
    ) -> Result<Vec<(AttributeKey, Encoding)>> {
        let Some(condition) = &self.condition else {
            return Ok(Vec::new());
        };
        // Every attribute it may read a parameter, those its body reads kept.
        let readable: Vec<(AttributeKey, Encoding)> = (ElementRole::iter())
            .map(|role| {
                (
                    AttributeKey::of_table_role(role),
                    role_encoding(role, dimension),
                )
            })
            .chain(
                (columns.iter())
                    .map(|(id, encoding)| (AttributeKey::Column(id.clone()), *encoding)),
            )
            .collect();
        // The aliases after it, so its lines stay the condition's.
        let wgsl = format!(
            "{}\n{}",
            condition_function(condition, &readable)?,
            family_aliases_wgsl(dimension)?
        );
        let read = arguments_read(&wgsl, readable.len())?;
        Ok((readable.into_iter().enumerate())
            .filter(|(index, _)| read.contains(index))
            .map(|(_, read)| read)
            .collect())
    }

    /// The WGSL function its condition is, named [`CONDITION`], taking what it reads
    /// (`condition_reads`) by name, in order.
    pub(super) fn condition_wgsl(
        &self,
        columns: &[(SlotId, Encoding)],
        dimension: Dimension,
    ) -> Result<Option<String>> {
        let Some(condition) = &self.condition else {
            return Ok(None);
        };
        let reads = self.condition_reads(columns, dimension)?;
        condition_function(condition, &reads).map(Some)
    }

    /// A user error when its condition is no boolean expression over the roles in `dimension` and
    /// `columns` (`condition_reads`) - more than an expression included - with what the shader
    /// compiler says.
    pub fn verify(&self, columns: &[(SlotId, Encoding)], dimension: Dimension) -> Result<()> {
        self.condition_reads(columns, dimension).map(drop)
    }
}

/// The WGSL boolean telling whether the particle whose hidden source `source` reads is of one of
/// `sources` (`source_hash`); `true` for none, which names every source.
pub(super) fn source_test(source: &str, sources: &[UiNodePath]) -> String {
    if sources.is_empty() {
        return "true".to_owned();
    }
    let of_source: Vec<String> = (sources.iter())
        .map(|id| format!("{source} == {}u", source_hash(id)))
        .collect();
    format!("({})", of_source.join(" || "))
}

/// Whether a condition naming `name` would read something other than a column of that name: a
/// WGSL keyword or builtin (`length`), or a ValueType family, which the code of a dimension
/// names (`Position`, `compiler::family_aliases_wgsl`).
pub(super) fn is_named_like_a_wgsl_builtin(name: &str) -> bool {
    RESERVED.contains(&name)
        || BUILTIN_IDENTIFIERS.contains(&name)
        || ValueTypeFamily::iter().any(|family| family.to_string() == name)
}

/// `condition` as the body of the function [`CONDITION`], taking `parameters` by name.
fn condition_function(condition: &str, parameters: &[(AttributeKey, Encoding)]) -> Result<String> {
    let parameters = (parameters.iter())
        .map(|(key, encoding)| {
            let name = match key {
                AttributeKey::Role(role) => role.slot_id(),
                AttributeKey::Derived(derived) => derived.name(),
                AttributeKey::Column(id) => id.clone(),
                AttributeKey::Custom(..) | AttributeKey::Source | AttributeKey::SizePart(_) => {
                    return Err(internal_error!("a condition reads {key:?}"));
                }
            };
            Ok(format!("{name}: {}", attribute_wgsl_type(*encoding)?))
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(format!(
        "fn {CONDITION}({}) -> bool {{\n    return {condition};\n}}\n",
        parameters.join(", ")
    ))
}

/// The function `module` declares, a condition's: a user error when it declares anything else, or
/// its body is more than its `return` - a condition closing the function early
/// (`true; } fn main() -> bool { return true`) (`285-Particle Filters and Several Renderers.md`).
fn condition_function_of(module: &Module) -> Result<(Handle<Function>, &Function)> {
    let more_than_an_expression =
        || user_error!("the filter's condition is more than an expression").fix(WRITE_A_CONDITION);
    let mut functions = module.functions.iter();
    let (Some((handle, function)), None) = (functions.next(), functions.next()) else {
        return Err(more_than_an_expression());
    };
    let declares_more = !module.entry_points.is_empty()
        || !module.global_variables.is_empty()
        || !module.constants.is_empty()
        || !module.overrides.is_empty();
    let statements: Vec<&Statement> = function.body.iter().collect();
    let is_one_return = match statements.split_last() {
        Some((Statement::Return { value: Some(_) }, before)) => before
            .iter()
            .all(|statement| lowers_an_expression(statement)),
        _ => false,
    };
    if declares_more || !is_one_return || function.name.as_deref() != Some(CONDITION) {
        return Err(more_than_an_expression());
    }
    Ok((handle, function))
}

/// Whether `statement` is one an expression lowers to: an evaluation, or the branches and the
/// local a short-circuiting `&&` or `||` lowers to - never a loop, a call or a return.
fn lowers_an_expression(statement: &Statement) -> bool {
    match statement {
        Statement::Emit(_) | Statement::Store { .. } => true,
        Statement::If { accept, reject, .. } => (accept.iter())
            .chain(reject.iter())
            .all(lowers_an_expression),
        Statement::Block(block) => block.iter().all(lowers_an_expression),
        _ => false,
    }
}

/// Whether `function` reads its argument at `index`: naga says what a condition reads, never a
/// tokenizer guessing WGSL's lexing (`285-Particle Filters and Several Renderers.md`).
/// The conditions validated last, by their WGSL: the arguments each reads, or why it does not
/// compile. A particle scene is derived on the UI thread, at each edit, validating its filters'
/// conditions there (the TODO(Tasks) on [`parse_validated_wgsl_on_any_thread`]): an edit leaving
/// them as they were validates none again.
static VALIDATED_CONDITIONS: LazyLock<Mutex<RecentCache<String, Result<Vec<usize>>>>> =
    LazyLock::new(|| Mutex::new(RecentCache::new(64)));

/// Which of the `arguments` of the condition function `wgsl` declares its body reads, validated
/// once per `wgsl` ([`VALIDATED_CONDITIONS`]).
fn arguments_read(wgsl: &str, arguments: usize) -> Result<Vec<usize>> {
    let key = wgsl.to_owned();
    if let Some(read) = lock(&VALIDATED_CONDITIONS).get(&key) {
        return read.clone();
    }
    let read = parse_validated_wgsl_on_any_thread(wgsl, "the filter's condition")
        .fix(WRITE_A_CONDITION)
        .and_then(|(module, info)| {
            let (handle, function) = condition_function_of(&module)?;
            let info = &info[handle];
            Ok((0..arguments)
                .filter(|index| reads_argument(function, info, *index))
                .collect())
        });
    lock(&VALIDATED_CONDITIONS).insert(key, read.clone());
    read
}

fn reads_argument(function: &Function, info: &FunctionInfo, index: usize) -> bool {
    (function.expressions.iter()).any(|(handle, expression)| match expression {
        Expression::FunctionArgument(argument) => {
            usize::try_from(*argument).is_ok_and(|argument| argument == index)
                && info[handle].ref_count > 0
        }
        _ => false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::particles::ui_node_path;
    use slots::{FloatWidth, TimeEncoding};

    fn filter(condition: &str) -> ParticleFilter {
        ParticleFilter {
            sources: Vec::new(),
            condition: Some(condition.to_owned()),
        }
    }

    fn roles_read(condition: &str) -> Vec<AttributeKey> {
        (filter(condition)
            .condition_reads(&[], Dimension::Two)
            .unwrap()
            .into_iter())
        .map(|(key, _)| key)
        .collect()
    }

    /// A filter on top of another passes the sources both name and what both conditions hold
    /// for; none at all when they name no source in common, which no empty list could say.
    #[test]
    fn a_filter_on_top_of_another_passes_what_both_pass() {
        let source = |counter| ui_node_path(0, counter);
        let of = |sources: &[u64], condition: Option<&str>| ParticleFilter {
            sources: sources.iter().map(|counter| source(*counter)).collect(),
            condition: condition.map(str::to_owned),
        };
        let every = ParticleFilter::default();
        let one_and_two = of(&[1, 2], Some("age > 1.0"));
        assert_eq!(every.and(&one_and_two), Some(one_and_two.clone()));
        assert_eq!(one_and_two.and(&every), Some(one_and_two.clone()));
        let both = one_and_two.and(&of(&[2, 3], Some("age < 2.0"))).unwrap();
        assert_eq!(both.sources, [source(2)]);
        let condition = both.condition.unwrap();
        assert!(condition.contains("age > 1.0") && condition.contains("age < 2.0"));
        assert!(
            filter(&condition).verify(&[], Dimension::Two).is_ok(),
            "{condition}"
        );
        assert_eq!(one_and_two.and(&of(&[3], None)), None);
    }

    /// A member named like a role is no read of it, nor a number's exponent.
    #[test]
    fn a_condition_reads_the_roles_it_names_never_a_member() {
        assert_eq!(
            roles_read("age > 2e1 && position.y < velocity.x * 1.5e-2"),
            [
                AttributeKey::Role(ElementRole::Position),
                AttributeKey::Role(ElementRole::Velocity),
                AttributeKey::Role(ElementRole::Age),
            ]
        );
        assert_eq!(
            roles_read("color.a > 0.0"),
            [AttributeKey::Role(ElementRole::Color)]
        );
    }

    /// A Table spawner's column is read by its name, in its own encoding.
    #[test]
    fn a_condition_reads_the_columns_it_names() {
        let weight = SlotId::new("weight").unwrap();
        let columns = [(weight.clone(), Encoding::Number(FloatWidth::F32))];
        let reads = filter("weight > 2.0 && age < 1.0")
            .condition_reads(&columns, Dimension::Two)
            .unwrap();
        assert_eq!(
            reads,
            [
                (
                    AttributeKey::Role(ElementRole::Age),
                    Encoding::Duration(TimeEncoding::Seconds(FloatWidth::F32))
                ),
                (
                    AttributeKey::Column(weight),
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

    /// Spliced into its function, a condition closing it early would put its own code in every
    /// kernel testing it.
    #[test]
    fn a_condition_injecting_code_is_the_user_s_error() {
        for injected in [
            "true; } fn main() -> bool { return true",
            "true; } const x = 1.0; fn other() -> bool { return true",
            "true; return false",
            "true; loop { } return true",
        ] {
            let error = filter(injected).verify(&[], Dimension::Two).unwrap_err();
            assert_eq!(error.kind(), utils::ErrorKind::User, "{injected}");
        }
    }
}
