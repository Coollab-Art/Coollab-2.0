//! What a placement makes of its scene's generic slots, and what a
//! producer's declared encodings stand for once its inputs are known: the
//! two halves of one rule, an output declared the same as an input
//! (`OutputContent::SameAs`, `Produces::SameAs`) is what that input received.
//!
//! The halves run at two moments, because what they read exists at two
//! moments. A type is bound when a UiNode is placed (`Interface::bind`), from
//! the types of the outputs wired in: the call needs its pins' types to be
//! wired at all, and a compiled scene is compiled once per set of bound types. An
//! encoding is resolved after expansion (`resolve_produced`, which the
//! compiler's conversion pass calls along the wires), since most producers
//! only exist then - a composite's output is the attachment of a pass inside
//! it.

use crate::signature::{columns_added_leaf_produces, same_as_leaf_produces};
use crate::{
    Accepts, Encoding, FloatWidth, InputSlotContract, Interface, MemberPath, NormalizedWidth,
    OutputContent, OutputSlotContract, Produced, Produces, SlotId, SlotType, TypeKind,
};
use std::collections::BTreeMap;
use utils::{OptionExt, Result, ResultExt, user_error};

/// The types a placement binds its scene's generic inputs to
/// (`InputSlotContract::generic`): each the type of what is wired into it.
/// Empty for a scene with none. A compiled scene is compiled once per
/// set of bound types.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Default)]
pub struct BoundTypes {
    types: BTreeMap<SlotId, SlotType>,
}

impl BoundTypes {
    pub fn is_empty(&self) -> bool {
        self.types.is_empty()
    }

    /// The type the generic input `input` is bound to.
    pub fn type_of(&self, input: &SlotId) -> Option<&SlotType> {
        self.types.get(input)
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
        if !self.generic {
            return Ok(self.slot_type());
        }
        bound_types
            .type_of(&self.id)
            .cloned()
            .with_internal_context(|| format!("the generic input `{}` is not bound", self.id))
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
            OutputContent::SameAs(same_as) => bound(bound_types, &same_as.input).cloned(),
            OutputContent::ColumnsAdded(added) => bound(bound_types, &added.table.input)?
                .with_columns_of(bound(bound_types, &added.added.input)?),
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
            OutputContent::SameAs(same_as) => Ok(same_as_leaf_produces(
                same_as,
                &self.bound_type(bound_types)?,
            )),
            OutputContent::ColumnsAdded(added) => Ok(columns_added_leaf_produces(
                added,
                &self.bound_type(bound_types)?,
                bound(bound_types, &added.added.input)?,
            )),
            OutputContent::Simple(_) | OutputContent::Bundle(_) => Ok(self.leaf_produces()),
        }
    }
}

/// The type the generic input `input` is bound to.
fn bound<'a>(bound_types: &'a BoundTypes, input: &SlotId) -> Result<&'a SlotType> {
    bound_types
        .type_of(input)
        .with_internal_context(|| format!("the generic input `{input}` is not bound"))
}

/// The inputs of a producer whose declared encodings [`resolve_produced`]
/// reads, as the wires into them make them.
pub trait ProducerInputs {
    /// The encoding the input `input` received at `path`, after the
    /// conversion in front of it; `None` when known only at runtime.
    fn received(&mut self, input: &SlotId, path: &MemberPath) -> Result<Option<Encoding>>;

    /// The encoding the input `input` holds as its value (a conversion's
    /// target); `None` when known only at runtime.
    fn held(&mut self, input: &SlotId) -> Result<Option<Encoding>>;
}

/// The encoding `produces`, declared for the part at `path` of an output,
/// a value of `kind` when known, stands for once its producer's `inputs`
/// are known: `None` when only the data says, at runtime. The one reading of
/// what any producer declares - a scene's output, a pass's attachment, a
/// conversion - each followed along the wires into it.
pub fn resolve_produced(
    produces: &Produces,
    kind: Option<&TypeKind>,
    path: &MemberPath,
    inputs: &mut impl ProducerInputs,
) -> Result<Option<Encoding>> {
    Ok(match produces {
        Produces::Fixed(encoding) => Some(*encoding),
        Produces::SameAs(input) => inputs.received(input, path)?,
        Produces::NamedBy(input) => inputs.held(input)?,
        Produces::AtRuntime => None,
        Produces::Color(parts) => {
            let space = resolve_part(&parts.space, path, inputs, Encoding::color_space)?;
            let alpha = resolve_part(&parts.alpha, path, inputs, Encoding::alpha)?;
            let width = resolve_part(&parts.width, path, inputs, color_width)?;
            match (kind, space, alpha, width) {
                (Some(kind), Some(space), Some(alpha), Some(width)) => Some(
                    Encoding::color(kind, space, alpha, width)
                        .internal_context("resolving a colour produced part by part")?,
                ),
                _ => None,
            }
        }
    })
}

/// One part of a colour's encoding, as [`resolve_produced`] resolves it. A
/// part an input names holds a value (a space picked at runtime): it is
/// known only then.
fn resolve_part<T: Copy>(
    produced: &Produced<T>,
    path: &MemberPath,
    inputs: &mut impl ProducerInputs,
    part_of: impl Fn(&Encoding) -> Option<T>,
) -> Result<Option<T>> {
    Ok(match produced {
        Produced::Fixed(part) => Some(*part),
        Produced::SameAs(input) => inputs
            .received(input, path)?
            .and_then(|encoding| part_of(&encoding)),
        Produced::NamedBy(_) | Produced::AtRuntime => None,
    })
}

/// A colour's width, whatever its range.
fn color_width(encoding: &Encoding) -> Option<NormalizedWidth> {
    match encoding {
        Encoding::SdrColor { width, .. } => Some(*width),
        Encoding::Color { width, .. } => Some(match width {
            FloatWidth::F16 => NormalizedWidth::F16,
            FloatWidth::F32 => NormalizedWidth::F32,
            FloatWidth::F64 => NormalizedWidth::F64,
        }),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        AlphaEncoding, BundleContract, ColorProduces, ColorSpace, ElementRole, InputSlot,
        OutputSlot, Role, Signature, SimpleType,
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
            crate::Bundle::table(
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
        SlotType::bundle(crate::Bundle::table(columns, vec![]).unwrap())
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
            crate::Bundle::table(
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

    /// Inputs answering from a table: what each received, and what each
    /// holds.
    struct Known(Vec<(&'static str, Encoding)>);

    impl ProducerInputs for Known {
        fn received(&mut self, input: &SlotId, _: &MemberPath) -> Result<Option<Encoding>> {
            Ok(self.find(input))
        }
        fn held(&mut self, input: &SlotId) -> Result<Option<Encoding>> {
            Ok(self.find(input))
        }
    }

    impl Known {
        fn find(&self, input: &SlotId) -> Option<Encoding> {
            self.0
                .iter()
                .find_map(|(name, encoding)| (*name == input.as_str()).then_some(*encoding))
        }
    }

    /// A colour produced part by part takes each part from where it says:
    /// its space from what an input received, its width fixed.
    #[test]
    fn a_colour_is_resolved_part_by_part() {
        let mut inputs = Known(vec![("image", Encoding::SRGB_U8_STRAIGHT)]);
        let produces = Produces::Color(ColorProduces {
            space: Produced::SameAs(id("image")),
            alpha: Produced::Fixed(AlphaEncoding::Premultiplied),
            width: Produced::Fixed(NormalizedWidth::F16),
        });
        let resolved = resolve_produced(
            &produces,
            Some(&TypeKind::SdrColor),
            &MemberPath::root(),
            &mut inputs,
        )
        .unwrap();
        assert_eq!(
            resolved,
            Some(Encoding::SdrColor {
                width: NormalizedWidth::F16,
                space: ColorSpace::Srgb,
                alpha: AlphaEncoding::Premultiplied,
            })
        );
        // A part picked at runtime leaves the whole known only then.
        let picked = Produces::Color(ColorProduces {
            space: Produced::NamedBy(id("space")),
            alpha: Produced::Fixed(AlphaEncoding::Premultiplied),
            width: Produced::Fixed(NormalizedWidth::F16),
        });
        assert_eq!(
            resolve_produced(
                &picked,
                Some(&TypeKind::SdrColor),
                &MemberPath::root(),
                &mut inputs
            )
            .unwrap(),
            None
        );
    }
}
