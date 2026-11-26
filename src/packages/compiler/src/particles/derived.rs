//! The particle attributes computed from two others wherever they are read, never written by a
//! rule, and the two parts `size` is computed from. See `299-Particle Size and Shape.md`.

use super::{AttributeKey, Dimension, attribute_wgsl_type, role_default_wgsl, role_encoding};
use slots::{ElementRole, Encoding, FloatWidth, SlotId};
use strum::IntoEnumIterator;
use utils::{Result, internal_error};

/// An attribute computed from its two [`Self::parts`] wherever a stage, a filter or a kernel
/// storing it reads it: a rule reading it reads its parts, so it runs after their writers, and no
/// rule writes it.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, strum::EnumIter)]
pub enum Derived {
    /// How far into its life a particle is: its age over its lifetime, from 0 at its birth to 1
    /// once its lifetime is over, 1 at once for a particle of no lifetime. Never stored.
    NormalizedAge,
    /// Its size, `base_size * scale`: what the particle Table's `size` column holds, so no
    /// renderer applies `scale` twice.
    Size,
}

impl Derived {
    /// What a rule's struct names it.
    pub fn name(self) -> SlotId {
        match self {
            Derived::NormalizedAge => SlotId::normalized_from("normalized_age"),
            Derived::Size => ElementRole::Size.slot_id(),
        }
    }

    /// The derived attribute a rule's struct names `name`.
    pub fn named(name: &str) -> Option<Self> {
        Derived::iter().find(|derived| derived.name().as_str() == name)
    }

    /// What it is computed from, in the order [`Self::wgsl`] takes them.
    pub fn parts(self) -> [AttributeKey; 2] {
        match self {
            Derived::NormalizedAge => [
                AttributeKey::Role(ElementRole::Age),
                AttributeKey::Role(ElementRole::Lifetime),
            ],
            Derived::Size => [
                AttributeKey::SizePart(SizePart::BaseSize),
                AttributeKey::SizePart(SizePart::Scale),
            ],
        }
    }

    pub fn encoding(self, dimension: Dimension) -> Encoding {
        match self {
            Derived::NormalizedAge => Encoding::Number(FloatWidth::F32),
            Derived::Size => role_encoding(ElementRole::Size, dimension),
        }
    }

    /// It as WGSL, of its [`Self::parts`]' values `parts`.
    pub fn wgsl(self, [first, second]: [String; 2]) -> String {
        match self {
            // Never 0 / 0: with no lifetime to live, its life is over at once.
            Derived::NormalizedAge => {
                format!("select(clamp({first} / {second}, 0.0, 1.0), 1.0, {second} <= 0.0)")
            }
            Derived::Size => format!("({first} * {second})"),
        }
    }

    /// Its value when nothing writes its parts, as WGSL.
    pub fn default_wgsl(self, dimension: Dimension) -> Result<String> {
        let [first, second] = self.parts();
        Ok(self.wgsl([
            first.default_wgsl(dimension)?,
            second.default_wgsl(dimension)?,
        ]))
    }

    /// What a rule writing it is told to write instead.
    pub fn write_fix(self) -> &'static str {
        match self {
            Derived::NormalizedAge => {
                "read it only: it is its age over its lifetime, which it writes"
            }
            Derived::Size => {
                "write `base_size` (the size it is born with) or `scale` (a multiplier over its life)"
            }
        }
    }

    /// The part it equals while its other part folds at its default, the identity of what it
    /// computes, and that other part: `size` is `base_size` while `scale` is 1. `None` when no
    /// part's default is an identity.
    pub fn equal_while_folded(self) -> Option<(AttributeKey, AttributeKey)> {
        match self {
            Derived::NormalizedAge => None,
            Derived::Size => Some((
                AttributeKey::SizePart(SizePart::BaseSize),
                AttributeKey::SizePart(SizePart::Scale),
            )),
        }
    }

    /// The role of the particle Table's column holding it; `None` for one never stored.
    pub fn table_role(self) -> Option<ElementRole> {
        match self {
            Derived::NormalizedAge => None,
            Derived::Size => Some(ElementRole::Size),
        }
    }
}

/// One of the two stored attributes `size` is computed from ([`Derived::Size`]), each the
/// dimension's vector. Internal to a system: only rules and filter conditions name them, and the
/// particle Table carries their product alone.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, strum::EnumIter)]
pub enum SizePart {
    /// The size a particle is born with: what a Table's `size` column gives it, what Init Size
    /// writes.
    BaseSize,
    /// The multiplier of its `base_size` over its life: what Size over Life writes.
    Scale,
}

impl SizePart {
    /// What a rule's struct names it.
    pub fn name(self) -> SlotId {
        SlotId::normalized_from(match self {
            SizePart::BaseSize => "base_size",
            SizePart::Scale => "scale",
        })
    }

    /// The part a rule's struct names `name`.
    pub fn named(name: &str) -> Option<Self> {
        SizePart::iter().find(|part| part.name().as_str() == name)
    }

    /// The role whose `drive_<role>` toggle turns a rule's writes of it on and off: `size`'s.
    pub fn driven_by(self) -> ElementRole {
        ElementRole::Size
    }

    pub fn encoding(self, dimension: Dimension) -> Encoding {
        role_encoding(self.driven_by(), dimension)
    }

    /// Its value when nothing writes it, as WGSL of a `Vec`.
    pub fn default_wgsl(self, dimension: Dimension) -> Result<String> {
        vec_default_wgsl(
            dimension,
            match self {
                // A fiftieth of the image's height, the image being 2 units tall: a few hundred
                // particles read as dots apart, none hiding the image, from the first particle a
                // spawner throws.
                SizePart::BaseSize => 0.04,
                // No multiplier.
                SizePart::Scale => 1.0,
            },
        )
    }
}

/// The dimension's vector of `value` on every axis, as WGSL.
fn vec_default_wgsl(dimension: Dimension, value: f32) -> Result<String> {
    Ok(format!(
        "{}({value:?})",
        attribute_wgsl_type(dimension.vec_encoding())?
    ))
}

impl AttributeKey {
    /// Its value when nothing writes it, as WGSL: a role's, a part of `size`'s or a derived
    /// attribute's. An internal error for a custom attribute, a copied column or the source, whose
    /// readers decide theirs.
    pub(super) fn default_wgsl(&self, dimension: Dimension) -> Result<String> {
        match self {
            AttributeKey::Role(role) => role_default_wgsl(*role, dimension),
            AttributeKey::SizePart(part) => part.default_wgsl(dimension),
            AttributeKey::Derived(derived) => derived.default_wgsl(dimension),
            AttributeKey::Custom(..) | AttributeKey::Column(_) | AttributeKey::Source => Err(
                internal_error!("the default of {self:?}, which its reader decides"),
            ),
        }
    }
}
