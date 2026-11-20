//! What a placement makes of its scene's generic slots: an output declared
//! the same as an input (`OutputContent::SameAs`) is what that input
//! received. A type is bound when a UiNode is placed (`Interface::bind`),
//! from the types of the outputs wired in: the call needs its pins' types to
//! be wired at all, and a compiled scene is compiled once per set of bound
//! types. The encodings those parts are produced in are resolved later,
//! after expansion (`resolve_produced`). See `260-Generic Interfaces.md`.

use crate::{
    Accepts, InputSlotContract, Interface, MemberPath, OutputContent, OutputSlotContract, Produces,
    SlotId, SlotType, columns_added_produces, same_as_produces,
};
use std::collections::BTreeMap;
use utils::{OptionExt, Result, user_error};

/// The types a placement binds its scene's generic inputs to
/// (`InputSlotContract::generic`): each the type of what is wired into it.
/// Empty for a scene with none. A compiled scene is compiled once per
/// set of bound types.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Default)]
pub struct BoundTypes {
    types: BTreeMap<SlotId, SlotType>,
}

impl BoundTypes {
    /// The one generic input `input` bound to `bound`, as `Interface::bind`
    /// would bind it: for a DataNode checking a function against the Table
    /// it is placed on.
    pub fn binding(input: SlotId, bound: SlotType) -> Self {
        Self {
            types: BTreeMap::from([(input, bound)]),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.types.is_empty()
    }

    /// The type the generic input `input` is bound to.
    pub fn type_of(&self, input: &SlotId) -> Option<&SlotType> {
        self.types.get(input)
    }

    /// [`Self::type_of`], where `input` must be bound: an internal error
    /// otherwise.
    pub fn require(&self, input: &SlotId) -> Result<&SlotType> {
        self.type_of(input)
            .with_internal_context(|| format!("the generic input `{input}` is not bound"))
    }
}

impl Interface {
    pub fn is_generic(&self) -> bool {
        self.inputs.iter().any(|input| input.contract.generic)
    }

    /// Binds each generic input to the type `wired` gives for it, what is
    /// wired into it whole. Errs, as the user's, on a generic input wired
    /// nothing, or a type its declared one is no supertype of.
    pub fn bind(&self, wired: impl Fn(&SlotId) -> Option<SlotType>) -> Result<BoundTypes> {
        let mut types = BTreeMap::new();
        for input in self.inputs.iter().map(|input| &input.contract) {
            if !input.generic {
                continue;
            }
            let declared = input.slot_type();
            let Some(bound) = wired(&input.id) else {
                return Err(user_error!(
                    "nothing is wired into '{}', which takes any {declared}",
                    input.id
                )
                .fix(format!("wire a {declared} into it")));
            };
            if !bound.is_subtype_of(&declared) {
                return Err(user_error!(
                    "'{}' takes a {declared}, but a {bound} is wired into it",
                    input.id
                )
                .fix(format!("wire a {declared} into it")));
            }
            types.insert(input.id.clone(), bound);
        }
        Ok(BoundTypes { types })
    }
}

impl InputSlotContract {
    /// Its type at a placement binding it `bound_types`: its declared one,
    /// unless it is generic.
    pub fn bound_type(&self, bound_types: &BoundTypes) -> Result<SlotType> {
        match self.generic {
            true => bound_types.require(&self.id).cloned(),
            false => Ok(self.slot_type()),
        }
    }

    /// `leaf_accepts` at a placement binding it `bound_types`: a generic input's
    /// declared parts at the paths of the parts standing for them in the
    /// type it is bound to, which may find a member by its role under
    /// another id. Its other parts are listed nowhere: they take what
    /// arrives.
    pub fn bound_leaf_accepts(
        &self,
        bound_types: &BoundTypes,
    ) -> Result<Vec<(MemberPath, Accepts)>> {
        let declared_accepts = self.leaf_accepts();
        if !self.generic {
            return Ok(declared_accepts);
        }
        let bound = self.bound_type(bound_types)?;
        let matched = bound
            .matched_leaves(&self.slot_type())
            .with_internal_context(|| {
                format!(
                    "`{}` is bound to a {bound}, which lacks its members",
                    self.id
                )
            })?;
        let bound_paths = bound.leaves();
        declared_accepts
            .into_iter()
            .zip(matched)
            .map(|((_, accepts), leaf)| {
                let (path, _) = bound_paths
                    .get(leaf.produced_index)
                    .internal_context("a matched part out of its type")?;
                Ok((path.clone(), accepts))
            })
            .collect()
    }
}

impl OutputSlotContract {
    /// Its type at a placement binding its scene's inputs `bound_types`: what a
    /// generic input received is that input's bound type.
    pub fn bound_type(&self, bound_types: &BoundTypes) -> Result<SlotType> {
        match &self.content {
            OutputContent::SameAs(same_as) => bound_types.require(&same_as.input).cloned(),
            OutputContent::ColumnsAdded(columns_added) => bound_types
                .require(&columns_added.base.input)?
                .with_columns_of(bound_types.require(&columns_added.columns_from.input)?),
            OutputContent::Simple(_) | OutputContent::Bundle(_) => Ok(self.slot_type()),
        }
    }

    /// `leaf_produces` at a placement binding its scene's inputs `bound_types`:
    /// what a generic input received produces each part of its bound type
    /// as that input received it.
    pub fn bound_leaf_produces(
        &self,
        bound_types: &BoundTypes,
    ) -> Result<Vec<(MemberPath, Produces)>> {
        match &self.content {
            OutputContent::SameAs(same_as) => Ok(same_as_produces(
                &self.bound_type(bound_types)?,
                &same_as.input,
            )),
            OutputContent::ColumnsAdded(columns_added) => Ok(columns_added_produces(
                &self.bound_type(bound_types)?,
                bound_types.require(&columns_added.columns_from.input)?,
                &columns_added.base.input,
                &columns_added.columns_from.input,
            )),
            OutputContent::Simple(_) | OutputContent::Bundle(_) => Ok(self.leaf_produces()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        BundleContract, ElementRole, Encoding, FloatWidth, InputSlot, OutputSlot, Role, Signature,
        SimpleType, TypeKind,
    };

    fn id(text: &str) -> SlotId {
        SlotId::new(text).unwrap()
    }

    fn column(name: &str, kind: TypeKind, role: Option<Role>) -> InputSlotContract {
        let contract = InputSlotContract::new(
            id(name),
            SimpleType::shaped(kind, crate::Shape::Buffer),
            Accepts::only(Encoding::Vector2(FloatWidth::F64)),
        );
        match role {
            Some(role) => contract.with_role(role),
            None => contract,
        }
    }

    /// A Sort's interface: any Table that has a position, and the same
    /// Table out.
    fn sorts_positions() -> Interface {
        let positions = BundleContract::new(
            vec![column(
                "position",
                TypeKind::Vector2,
                Some(Role::Element(ElementRole::Position)),
            )],
            true,
        )
        .unwrap();
        let table = InputSlotContract::bundle(id("table"), positions).generic();
        let sorted = OutputSlotContract::same_as(id("sorted"), &table);
        Interface {
            inputs: vec![InputSlot::new(table)],
            outputs: vec![OutputSlot::new(sorted)],
            functions: Vec::new(),
        }
    }

    fn points_table(position_id: &str) -> SlotType {
        let member = |name: &str, kind: TypeKind, role: Option<Role>| crate::Member {
            id: id(name),
            slot_type: SlotType::column_of(kind),
            role,
        };
        SlotType::bundle(
            crate::Table::new(
                vec![
                    member("size", TypeKind::Number, None),
                    member(
                        position_id,
                        TypeKind::Vector2,
                        Some(Role::Element(ElementRole::Position)),
                    ),
                ],
                vec![],
            )
            .unwrap(),
        )
    }

    #[test]
    fn a_generic_interface_verifies() {
        sorts_positions().signature().verify().unwrap();
    }

    /// The output is the whole Table wired in, its extra columns included;
    /// what it declares still accepts what it lists, at the path of the
    /// member standing for it.
    #[test]
    fn an_output_the_same_as_a_generic_input_is_its_bound_type() {
        let interface = sorts_positions();
        let wired = points_table("where");
        let bound_types = interface.bind(|_| Some(wired.clone())).unwrap();
        let output = &interface.outputs[0].contract;
        assert_eq!(output.bound_type(&bound_types).unwrap(), wired);
        let accepts = interface.inputs[0]
            .contract
            .bound_leaf_accepts(&bound_types)
            .unwrap();
        let paths: Vec<_> = accepts.iter().map(|(path, _)| path.clone()).collect();
        assert_eq!(paths, [MemberPath::root().then(&id("where"))]);
        let produces = output.bound_leaf_produces(&bound_types).unwrap();
        assert_eq!(produces.len(), wired.leaves().len());
        assert!(
            produces
                .iter()
                .all(|(_, produces)| *produces == Produces::SameAs(id("table")))
        );
    }

    /// Add columns' interface: any Table, any other Table, the second's
    /// columns added to the first.
    fn adds_columns() -> Interface {
        let any_table = || BundleContract::<InputSlotContract>::new(vec![], true).unwrap();
        let table = InputSlotContract::bundle(id("table"), any_table()).generic();
        let added = InputSlotContract::bundle(id("added"), any_table()).generic();
        let merged = OutputSlotContract::columns_added(id("merged"), &table, &added).unwrap();
        Interface {
            inputs: vec![InputSlot::new(table), InputSlot::new(added)],
            outputs: vec![OutputSlot::new(merged)],
            functions: Vec::new(),
        }
    }

    fn table_of(columns: &[(&str, TypeKind)]) -> SlotType {
        let columns = columns
            .iter()
            .map(|(name, kind)| crate::Member {
                id: id(name),
                slot_type: SlotType::column_of(*kind),
                role: None,
            })
            .collect();
        SlotType::bundle(crate::Table::new(columns, vec![]).unwrap())
    }

    /// The second Table's column of an id the first has replaces it where
    /// it is, in its own type; its others come after; each part is
    /// produced as the input it comes from received it.
    #[test]
    fn an_output_adding_columns_is_both_bound_types_merged() {
        let interface = adds_columns();
        interface.signature().verify().unwrap();
        let bound_types = interface
            .bind(|input| {
                Some(match input.as_str() {
                    "table" => table_of(&[("x", TypeKind::Number), ("word", TypeKind::Text)]),
                    _ => table_of(&[("size", TypeKind::Number), ("x", TypeKind::Integer)]),
                })
            })
            .unwrap();
        let output = &interface.outputs[0].contract;
        assert_eq!(
            output.bound_type(&bound_types).unwrap(),
            table_of(&[
                ("x", TypeKind::Integer),
                ("word", TypeKind::Text),
                ("size", TypeKind::Number)
            ])
        );
        let from: Vec<String> = output
            .bound_leaf_produces(&bound_types)
            .unwrap()
            .into_iter()
            .map(|(_, produces)| match produces {
                Produces::SameAs(input) => input.to_string(),
                other => panic!("an added column is produced as {other:?}"),
            })
            .collect();
        assert_eq!(from, ["added", "table", "added"]);
    }

    #[test]
    fn columns_are_added_only_from_a_table_to_a_table() {
        let column = SlotType::column_of(TypeKind::Number);
        let table = table_of(&[("x", TypeKind::Number)]);
        assert!(table.with_columns_of(&column).is_err());
        assert!(column.with_columns_of(&table).is_err());
    }

    #[test]
    fn a_generic_input_refuses_what_its_bound_refuses() {
        let interface = sorts_positions();
        assert!(interface.bind(|_| None).is_err());
        let no_position = SlotType::bundle(
            crate::Table::new(
                vec![crate::Member {
                    id: id("size"),
                    slot_type: SlotType::column_of(TypeKind::Number),
                    role: None,
                }],
                vec![],
            )
            .unwrap(),
        );
        assert!(interface.bind(|_| Some(no_position.clone())).is_err());
    }

    /// Only a whole Bundle input is generic, and only it may be a Table of
    /// no column.
    #[test]
    fn a_generic_input_is_a_bundle() {
        let simple = InputSlotContract::new(
            id("x"),
            SimpleType::single(TypeKind::Number),
            Accepts::only(Encoding::Number(FloatWidth::F32)),
        )
        .generic();
        let signature = Signature {
            inputs: vec![simple],
            outputs: Vec::new(),
        };
        assert!(signature.verify().is_err());
        let any_table = BundleContract::<InputSlotContract>::new(vec![], true).unwrap();
        let not_generic = Signature {
            inputs: vec![InputSlotContract::bundle(id("table"), any_table.clone())],
            outputs: Vec::new(),
        };
        assert!(not_generic.verify().is_err());
        let generic = Signature {
            inputs: vec![InputSlotContract::bundle(id("table"), any_table).generic()],
            outputs: Vec::new(),
        };
        generic.verify().unwrap();
    }
}
