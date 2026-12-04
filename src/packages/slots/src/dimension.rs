use crate::prelude::{
    Direction2DValue, Direction3DValue, Displacement2DValue, Displacement3DValue, Position2DValue,
    Position3DValue, Rotation2DValue, Rotation3DValue, Value, Vector2Value, Vector3Value,
};
use crate::{
    AngleUnit, CoordinateSpace, DirectionStorage, ElementRole, Encoding, FloatWidth, Form,
    LeafType, LengthUnit, Parameter, Parameters, SimulationValue, SlotType, ValueRole, ValueType,
    names_of,
};
use glam::{DQuat, DVec2, DVec3};
use serde::de::IntoDeserializer;
use serde::{Deserialize, Serialize};
use std::ops::{Index, IndexMut};
use strum::IntoEnumIterator;
use utils::{Result, internal_error, user_error};

/// The space a simulation lives in. 2D where nothing says otherwise: a scene following the
/// dimension that nothing wired binds (`BoundTypes::dimension`).
#[derive(
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Debug,
    Default,
    strum::EnumIter,
    Serialize,
    Deserialize,
    schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Dimension {
    #[default]
    Two,
    Three,
}

impl Dimension {
    /// What a user calls it: "2D", "3D".
    pub fn label(self) -> &'static str {
        match self {
            Dimension::Two => "2D",
            Dimension::Three => "3D",
        }
    }
}

/// One `T` per [`Dimension`], indexed by it.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default, Serialize, Deserialize)]
pub struct PerDimension<T> {
    pub two: T,
    pub three: T,
}

impl<T> PerDimension<T> {
    /// `of` of each dimension.
    pub fn from_fn(mut of: impl FnMut(Dimension) -> T) -> Self {
        Self {
            two: of(Dimension::Two),
            three: of(Dimension::Three),
        }
    }

    /// [`Self::from_fn`], the first error of either dimension, 2D's first.
    pub fn try_from_fn(mut of: impl FnMut(Dimension) -> Result<T>) -> Result<Self> {
        Ok(Self {
            two: of(Dimension::Two)?,
            three: of(Dimension::Three)?,
        })
    }

    pub fn as_ref(&self) -> PerDimension<&T> {
        PerDimension {
            two: &self.two,
            three: &self.three,
        }
    }

    pub fn map<U>(self, mut transform: impl FnMut(T) -> U) -> PerDimension<U> {
        PerDimension {
            two: transform(self.two),
            three: transform(self.three),
        }
    }

    /// Each dimension and its `T`, 2D first.
    pub fn iter(&self) -> impl Iterator<Item = (Dimension, &T)> {
        [(Dimension::Two, &self.two), (Dimension::Three, &self.three)].into_iter()
    }
}

/// A `T` the same in both dimensions, or one per [`Dimension`] for what follows the dimension.
#[derive(Clone, PartialEq, Debug)]
pub enum ByDimension<T> {
    Same(T),
    Each(PerDimension<T>),
}

impl<T> ByDimension<T> {
    /// Its `T` in `dimension`.
    pub fn get(&self, dimension: Dimension) -> &T {
        match self {
            ByDimension::Same(same) => same,
            ByDimension::Each(each) => &each[dimension],
        }
    }

    /// Each distinct `T`, with the dimension it is of: `None` for the one of both.
    pub fn iter(&self) -> impl Iterator<Item = (Option<Dimension>, &T)> {
        let (same, each) = match self {
            ByDimension::Same(same) => (Some((None, same)), None),
            ByDimension::Each(each) => (
                None,
                Some(each.iter().map(|(dimension, t)| (Some(dimension), t))),
            ),
        };
        same.into_iter().chain(each.into_iter().flatten())
    }
}

impl<T> Index<Dimension> for PerDimension<T> {
    type Output = T;
    fn index(&self, dimension: Dimension) -> &T {
        match dimension {
            Dimension::Two => &self.two,
            Dimension::Three => &self.three,
        }
    }
}

impl<T> IndexMut<Dimension> for PerDimension<T> {
    fn index_mut(&mut self, dimension: Dimension) -> &mut T {
        match dimension {
            Dimension::Two => &mut self.two,
            Dimension::Three => &mut self.three,
        }
    }
}

/// A ValueType a declaration names without its dimension, which each dimension reads as its own.
#[derive(
    Clone, Copy, PartialEq, Eq, Hash, Debug, strum::EnumIter, strum::Display, strum::EnumString,
)]
pub enum ValueTypeFamily {
    Direction,
    Vector,
    Position,
    Displacement,
    /// An angle in 2D, a unit quaternion in 3D.
    Rotation,
}

impl ValueTypeFamily {
    pub fn in_dimension(self, dimension: Dimension) -> ValueType {
        let members = match self {
            ValueTypeFamily::Direction => (ValueType::Direction2D, ValueType::Direction3D),
            ValueTypeFamily::Vector => (ValueType::Vector2, ValueType::Vector3),
            ValueTypeFamily::Position => (ValueType::Position2D, ValueType::Position3D),
            ValueTypeFamily::Displacement => (ValueType::Displacement2D, ValueType::Displacement3D),
            ValueTypeFamily::Rotation => (ValueType::Rotation2D, ValueType::Rotation3D),
        };
        match dimension {
            Dimension::Two => members.0,
            Dimension::Three => members.1,
        }
    }

    /// The 32-bit encoding a shader holds its member in `dimension` in: what every WGSL type of a
    /// family is derived from (`compiler::family_aliases_wgsl`), a choice made where its ValueType
    /// has one - an angle in radians, a direction in the scene's frame.
    pub fn shader_encoding(self, dimension: Dimension) -> Encoding {
        let width = FloatWidth::F32;
        // TODO(Slots) in the unit each declares, once step 5b designs the length units.
        let unit = LengthUnit::SceneUnits;
        match (self, dimension) {
            (ValueTypeFamily::Direction, Dimension::Two) => Encoding::Direction2D(width),
            (ValueTypeFamily::Direction, Dimension::Three) => Encoding::Direction3D {
                storage: DirectionStorage::Float(width),
                space: CoordinateSpace::World,
            },
            (ValueTypeFamily::Vector, Dimension::Two) => Encoding::Vector2(width),
            (ValueTypeFamily::Vector, Dimension::Three) => Encoding::Vector3(width),
            (ValueTypeFamily::Position, Dimension::Two) => Encoding::Position2D { width, unit },
            (ValueTypeFamily::Position, Dimension::Three) => Encoding::Position3D {
                width,
                unit,
                space: CoordinateSpace::World,
            },
            (ValueTypeFamily::Displacement, Dimension::Two) => {
                Encoding::Displacement2D { width, unit }
            }
            (ValueTypeFamily::Displacement, Dimension::Three) => {
                Encoding::Displacement3D { width, unit }
            }
            (ValueTypeFamily::Rotation, Dimension::Two) => Encoding::Rotation2D {
                width,
                unit: AngleUnit::Radians,
            },
            (ValueTypeFamily::Rotation, Dimension::Three) => Encoding::Rotation3D(width),
        }
    }
}

impl ValueType {
    /// The family it is a member of, and the dimension it is that family's in; `None` for a
    /// ValueType of no dimension.
    pub fn family(self) -> Option<(ValueTypeFamily, Dimension)> {
        ValueTypeFamily::iter()
            .flat_map(|family| Dimension::iter().map(move |dimension| (family, dimension)))
            .find(|(family, dimension)| family.in_dimension(*dimension) == self)
    }

    /// The member of its family in `dimension`; itself for a ValueType of no dimension.
    pub fn in_dimension(self, dimension: Dimension) -> ValueType {
        match self.family() {
            Some((family, _)) => family.in_dimension(dimension),
            None => self,
        }
    }
}

impl LeafType {
    /// It in `dimension`: its ValueType and its parameters' each the member of their family
    /// there ([`ValueType::in_dimension`]).
    pub fn in_dimension(&self, dimension: Dimension) -> Result<LeafType> {
        let form = match self.form() {
            Form::Function { parameters } => Form::Function {
                parameters: Parameters::new(
                    (parameters.as_slice().iter())
                        .map(|parameter| Parameter {
                            id: parameter.id.clone(),
                            value_type: parameter.value_type.in_dimension(dimension),
                        })
                        .collect(),
                )?,
            },
            form @ (Form::Value | Form::List) => form.clone(),
        };
        LeafType::new(
            self.value_type().in_dimension(dimension),
            form,
            self.wrappers(),
        )
    }

    /// The dimension a value or a function of this type, wired into a slot declared
    /// `declared`, binds its scene to: the dimension of its ValueType where `declared` names a
    /// member of a family, else of its parameters' (a `Vector3` wired into a `Displacement` binds
    /// 3D, whether or not it then plugs). `None` when it is of neither.
    pub fn dimension_bound_into(&self, declared: &LeafType) -> Option<Dimension> {
        let wired_dimension = |wired: ValueType, declared: ValueType| {
            let (_, dimension) = wired.family()?;
            declared.family().is_some().then_some(dimension)
        };
        let parameters = |form: &Form| -> Vec<ValueType> {
            form.parameters()
                .map(|parameters| parameters.value_types().collect())
                .unwrap_or_default()
        };
        wired_dimension(*self.value_type(), *declared.value_type()).or_else(|| {
            (parameters(self.form()).into_iter())
                .zip(parameters(declared.form()))
                .find_map(|(wired, declared)| wired_dimension(wired, declared))
        })
    }
}

impl SlotType {
    /// [`LeafType::in_dimension`] for a leaf; a Bundle as it is.
    pub fn in_dimension(&self, dimension: Dimension) -> Result<SlotType> {
        Ok(match self {
            SlotType::Leaf(leaf) => SlotType::Leaf(leaf.in_dimension(dimension)?),
            bundle @ SlotType::Bundle { .. } => bundle.clone(),
        })
    }
}

impl Value {
    /// The value of `value_type` a value held in its family's 3D form stands for: itself in 3D,
    /// its x and y in 2D - a direction's turned to a unit vector, its z's lost; a rotation's
    /// twist about the z axis. A value already of `value_type` is itself. Held so, a dimension
    /// flip loses nothing the user set (`317-Dimension Generic.md`).
    pub fn as_family_member(&self, value_type: ValueType) -> Result<Value> {
        if self.value_type() == value_type {
            return Ok(self.clone());
        }
        let xy = |vector: &DVec3| DVec2::new(vector.x, vector.y);
        Ok(match (self, value_type) {
            (Value::Position3D(Position3DValue(vector)), ValueType::Position2D) => {
                Value::Position2D(Position2DValue(xy(vector)))
            }
            (Value::Displacement3D(Displacement3DValue(vector)), ValueType::Displacement2D) => {
                Value::Displacement2D(Displacement2DValue(xy(vector)))
            }
            (Value::Vector3(Vector3Value(vector)), ValueType::Vector2) => {
                Value::Vector2(Vector2Value(xy(vector)))
            }
            (Value::Direction3D(Direction3DValue(vector)), ValueType::Direction2D) => {
                let flat = xy(vector);
                let direction = if flat.length_squared() > 0.0 {
                    flat.normalize()
                } else {
                    DVec2::X
                };
                Value::Direction2D(Direction2DValue(direction))
            }
            (Value::Rotation3D(rotation), ValueType::Rotation2D) => {
                Value::Rotation2D(Rotation2DValue(twist_about_z(rotation.quaternion())))
            }
            (value, value_type) => {
                return Err(internal_error!(
                    "a {:?} read as a {value_type:?}, of no family it is the 3D form of",
                    value.value_type()
                ));
            }
        })
    }

    /// It, a value held in its family's 3D form, with `edited`, a member of the same family in
    /// a dimension, set: what that dimension shows changed, the rest kept - a position's z, a
    /// rotation's swing out of the plane. A direction keeps its z, its x and y scaled to keep it
    /// a unit vector.
    pub fn with_family_member_set(&self, edited: &Value) -> Result<Value> {
        if self.value_type() == edited.value_type() {
            return Ok(edited.clone());
        }
        let with_xy = |vector: &DVec3, xy: &DVec2| DVec3::new(xy.x, xy.y, vector.z);
        Ok(match (self, edited) {
            (
                Value::Position3D(Position3DValue(vector)),
                Value::Position2D(Position2DValue(xy)),
            ) => Value::Position3D(Position3DValue(with_xy(vector, xy))),
            (
                Value::Displacement3D(Displacement3DValue(vector)),
                Value::Displacement2D(Displacement2DValue(xy)),
            ) => Value::Displacement3D(Displacement3DValue(with_xy(vector, xy))),
            (Value::Vector3(Vector3Value(vector)), Value::Vector2(Vector2Value(xy))) => {
                Value::Vector3(Vector3Value(with_xy(vector, xy)))
            }
            (
                Value::Direction3D(Direction3DValue(vector)),
                Value::Direction2D(Direction2DValue(xy)),
            ) => {
                let flat = (1.0 - vector.z * vector.z).max(0.0).sqrt();
                let direction = if flat > 1e-9 {
                    DVec3::new(xy.x * flat, xy.y * flat, vector.z)
                } else {
                    DVec3::new(xy.x, xy.y, 0.0)
                };
                Value::Direction3D(Direction3DValue(direction))
            }
            (Value::Rotation3D(rotation), Value::Rotation2D(Rotation2DValue(angle))) => {
                let quaternion = rotation.quaternion();
                let swing =
                    quaternion * DQuat::from_rotation_z(twist_about_z(quaternion)).inverse();
                Value::Rotation3D(Rotation3DValue::new(
                    swing * DQuat::from_rotation_z(*angle),
                )?)
            }
            (held, edited) => {
                return Err(internal_error!(
                    "a {:?} edited as a {:?}, of no family it is the 3D form of",
                    held.value_type(),
                    edited.value_type()
                ));
            }
        })
    }
}

/// The angle `rotation` turns about the z axis: its twist, in radians, of a swing-twist
/// decomposition about z.
fn twist_about_z(rotation: DQuat) -> f64 {
    if rotation.z == 0.0 && rotation.w == 0.0 {
        return 0.0;
    }
    2.0 * rotation.z.atan2(rotation.w)
}

/// A ValueType as a declaration names it: one of a dimension (`"Direction2D"`), or a family
/// (`"Direction"`).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum DeclaredValueType {
    Exact(ValueType),
    Family(ValueTypeFamily),
}

impl DeclaredValueType {
    pub fn in_dimension(self, dimension: Dimension) -> ValueType {
        match self {
            DeclaredValueType::Exact(value_type) => value_type,
            DeclaredValueType::Family(family) => family.in_dimension(dimension),
        }
    }

    /// The ValueType a declaration writes `name`: a user error listing the families when it is
    /// none of them and no ValueType's name.
    pub fn from_name(name: &str) -> Result<Self> {
        if let Ok(family) = name.parse() {
            return Ok(DeclaredValueType::Family(family));
        }
        let value_type = ValueType::deserialize(name.into_deserializer()).map_err(
            |_: serde::de::value::Error| {
                user_error!("`{name}` is no ValueType").fix(format!(
                    "write a ValueType's name, or one named without its dimension: {}",
                    names_of::<ValueTypeFamily>()
                ))
            },
        )?;
        Ok(DeclaredValueType::Exact(value_type))
    }
}

impl ValueRole {
    /// The ValueType a graph holds a value playing it as, in `dimension`: a force a displacement,
    /// a colour a `Color`. `None` for a role it holds none of yet. Not what a particle stores it in
    /// (`compiler::particles::role_encoding`: a position is stored as a plain vector).
    // TODO(Particles) Every role, once a graph holds what it plays.
    pub fn value_type_in(&self, dimension: Dimension) -> Option<ValueType> {
        Some(match self {
            ValueRole::Element(ElementRole::Position) => {
                ValueTypeFamily::Position.in_dimension(dimension)
            }
            ValueRole::Element(ElementRole::Velocity)
            | ValueRole::Simulation(SimulationValue::Force) => {
                ValueTypeFamily::Displacement.in_dimension(dimension)
            }
            ValueRole::Element(ElementRole::Color) => ValueType::Color,
            ValueRole::Element(ElementRole::Opacity) => ValueType::Normalized,
            ValueRole::Element(ElementRole::Rotation) => {
                ValueTypeFamily::Rotation.in_dimension(dimension)
            }
            ValueRole::Element(
                ElementRole::Age | ElementRole::Lifetime | ElementRole::Size | ElementRole::Id,
            )
            | ValueRole::Simulation(
                SimulationValue::NormalizedAge
                | SimulationValue::BaseSize
                | SimulationValue::Scale
                | SimulationValue::Rng
                | SimulationValue::Interact
                | SimulationValue::ParticleShape,
            )
            | ValueRole::Clock(_)
            | ValueRole::Attribute(_) => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// No two families share a member, so a member finds its family back.
    #[test]
    fn a_member_is_of_one_family_and_one_dimension() {
        for family in ValueTypeFamily::iter() {
            for dimension in Dimension::iter() {
                let member = family.in_dimension(dimension);
                assert_eq!(member.family(), Some((family, dimension)), "{member:?}");
                assert_eq!(family.shader_encoding(dimension).value_type(), member);
            }
        }
    }

    #[test]
    fn a_family_is_each_dimension_s_own() {
        let declared = DeclaredValueType::from_name("Vector").unwrap();
        assert_eq!(declared.in_dimension(Dimension::Two), ValueType::Vector2);
        assert_eq!(declared.in_dimension(Dimension::Three), ValueType::Vector3);
        let exact = DeclaredValueType::from_name("Number").unwrap();
        assert_eq!(exact.in_dimension(Dimension::Three), ValueType::Number);
        assert!(DeclaredValueType::from_name("Vec").is_err());
        let rotation = DeclaredValueType::from_name("Rotation").unwrap();
        assert_eq!(rotation.in_dimension(Dimension::Two), ValueType::Rotation2D);
        assert_eq!(
            rotation.in_dimension(Dimension::Three),
            ValueType::Rotation3D
        );
    }

    /// A quaternion is no vector a wire reads as one: nothing would keep it normalised.
    #[test]
    fn a_vector4_is_refused_where_a_rotation3d_is_wanted() {
        let rotation = SlotType::single(ValueType::Rotation3D);
        let vector = SlotType::single(ValueType::Vector4);
        assert!(!vector.is_subtype_of(&rotation));
        assert!(matches!(
            crate::plug(crate::PlugEnd::new(&vector), crate::PlugTo::new(&rotation)),
            crate::Plug::Refused(_)
        ));
    }

    /// A function's parameters follow the dimension too.
    #[test]
    fn a_function_of_a_position_is_mapped_whole() {
        let parameters = Parameters::new(vec![Parameter {
            id: "p".into(),
            value_type: ValueType::Position2D,
        }])
        .unwrap();
        let field = LeafType::of(ValueType::Displacement2D, Form::Function { parameters });
        let in_three = field.in_dimension(Dimension::Three).unwrap();
        assert_eq!(*in_three.value_type(), ValueType::Displacement3D);
        assert!(in_three.form().is_function_of(ValueType::Position3D));
        assert_eq!(
            in_three.dimension_bound_into(&field),
            Some(Dimension::Three)
        );
        let number = LeafType::single(ValueType::Number);
        assert_eq!(number.dimension_bound_into(&field), None);
    }

    fn position3d(x: f64, y: f64, z: f64) -> Value {
        Value::Position3D(Position3DValue(DVec3::new(x, y, z)))
    }

    /// A value set in 3D, shown in 2D and set back: what 2D does not show is kept.
    #[test]
    fn a_value_set_in_3d_is_unchanged_across_a_flip() {
        let held = position3d(1.0, 2.0, 3.0);
        let in_two = held.as_family_member(ValueType::Position2D).unwrap();
        assert_eq!(
            in_two,
            Value::Position2D(Position2DValue(DVec2::new(1.0, 2.0)))
        );
        assert_eq!(held.with_family_member_set(&in_two).unwrap(), held);
        let moved = Value::Position2D(Position2DValue(DVec2::new(4.0, 5.0)));
        assert_eq!(
            held.with_family_member_set(&moved).unwrap(),
            position3d(4.0, 5.0, 3.0)
        );
    }

    /// A rotation about the x axis is no turn in 2D, and a turn set in 2D keeps it.
    #[test]
    fn a_rotation_about_another_axis_than_z_is_kept_across_a_flip() {
        let about_x = Value::Rotation3D(Rotation3DValue::new(DQuat::from_rotation_x(0.7)).unwrap());
        let in_two = about_x.as_family_member(ValueType::Rotation2D).unwrap();
        assert!(in_two.scalar().unwrap().abs() < 1e-12);
        assert_eq!(about_x.with_family_member_set(&in_two).unwrap(), about_x);
        let turned = Value::Rotation2D(Rotation2DValue(0.3));
        let held = about_x.with_family_member_set(&turned).unwrap();
        let back = held.as_family_member(ValueType::Rotation2D).unwrap();
        assert!((back.scalar().unwrap() - 0.3).abs() < 1e-9);
        let Value::Rotation3D(held) = held else {
            panic!("a rotation held as {held:?}");
        };
        let swing = held.quaternion() * DQuat::from_rotation_z(0.3).inverse();
        assert!(swing.abs_diff_eq(DQuat::from_rotation_x(0.7), 1e-9));
    }

    #[test]
    fn a_direction_keeps_its_z_and_its_length() {
        let held = Value::Direction3D(Direction3DValue(DVec3::new(0.0, 0.6, 0.8)));
        let leftward = Value::Direction2D(Direction2DValue(DVec2::new(-1.0, 0.0)));
        let Value::Direction3D(Direction3DValue(set)) =
            held.with_family_member_set(&leftward).unwrap()
        else {
            panic!("a direction held as another ValueType");
        };
        assert!(set.abs_diff_eq(DVec3::new(-0.6, 0.0, 0.8), 1e-12));
    }
}
