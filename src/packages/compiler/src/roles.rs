//! The pins and parameters playing an inherited role, through which the
//! render size, the date and the clock's parts reach what reads them. See
//! `249-Role Parameters.md` and `250-Clock Roles.md`.

use crate::Callee;
use crate::hir_graph::GraphBuilder;
use crate::ir::{HirMathExpression, HirSplitImageSize};
use crate::pin::{
    InputPin, InputPinGroup, IntoOutputPin, OutputPin, OutputPinAddress, PinType, StaticPinKind,
    TypedAtConstruction,
};
use runtime::operations::prelude::{DataType, DtyImageSize, WithDataType};
use slots::{AcceptedEncodings, InheritedRole, Role, add_inherited_role};
use utils::{OptionExt, Result, internal_error};

/// A pin playing `role`, named and typed after it.
pub fn role_input(role: &InheritedRole) -> InputPin<TypedAtConstruction> {
    // A clock's time and duration are values, in the nanoseconds a value
    // holds.
    let slot_type = role.slot_type();
    let accepts = slot_type
        .single_value_type()
        .map_or(AcceptedEncodings::Any, |value_type| {
            AcceptedEncodings::of_cpu_value(*value_type)
        });
    InputPin::new_typed(role.slot_id().as_str(), DataType::Slot(slot_type))
        .with_part_accepts(accepts)
        .with_role(Role::Inherited(role.clone()))
}

/// One pin per inherited role `callees`' bodies read, playing it, as the
/// readers of each merge it (`InheritedRole::merged_with`): a container's own
/// pins, which its graph forwards (`HirGraph::add_node`).
pub(crate) fn forwarded_role_inputs<'a>(
    callees: impl IntoIterator<Item = &'a Callee>,
) -> Vec<InputPin<TypedAtConstruction>> {
    let mut roles: Vec<InheritedRole> = Vec::new();
    for role in callees.into_iter().flat_map(Callee::body_roles) {
        add_inherited_role(&mut roles, role.clone());
    }
    roles.iter().map(role_input).collect()
}

/// Connects each of `node`'s unplugged pins playing an inherited role to
/// what `producer_of` gives for that role, asked only for a pin of the
/// role's type. A pin left unplugged - of another type, or given nothing -
/// is for codegen to report.
pub fn connect_role_inputs(
    node: &mut dyn InputPinGroup,
    mut producer_of: impl FnMut(&InheritedRole) -> Option<OutputPin<TypedAtConstruction>>,
) -> Result<()> {
    for pin in node.input_pins_mut() {
        if pin.from().is_some() {
            continue;
        }
        let Some(role) = pin.role().and_then(Role::inherited).cloned() else {
            continue;
        };
        if !PinType::Data(DataType::Slot(role.slot_type())).connects_as_is(&pin.pin_type()) {
            continue;
        }
        if let Some(producer) = producer_of(&role) {
            pin.connect(producer)?;
        }
    }
    Ok(())
}

/// Connects each of `node`'s unplugged pins playing a role derived from another
/// ([`InheritedRole::derived_from`]) to that role derived, in `graph`, from what its pin of the
/// other is given, where it has one plugged: a call given another render size than its caller's
/// gives its callee the aspect ratio of that size, not its caller's.
pub(crate) fn connect_derived_role_inputs(
    graph: &mut impl GraphBuilder,
    node: &mut dyn InputPinGroup,
) -> Result<()> {
    let given: Vec<(InheritedRole, OutputPinAddress)> = (node.input_pins().iter())
        .filter_map(|pin| Some((pin.role().and_then(Role::inherited)?.clone(), pin.from()?)))
        .collect();
    for pin in node.input_pins_mut() {
        if pin.from().is_some() {
            continue;
        }
        let Some(role) = pin.role().and_then(Role::inherited).cloned() else {
            continue;
        };
        let Some(base) = role.derived_from() else {
            continue;
        };
        if let Some((_, producer)) = given.iter().find(|(given, _)| given.is_same_role_as(&base)) {
            pin.connect(derived_role(graph, &role, *producer)?)?;
        }
    }
    Ok(())
}

/// What gives the derived `role` ([`InheritedRole::derived_from`]), computed in `graph` from
/// `base`, the output giving the role it derives from.
fn derived_role(
    graph: &mut impl GraphBuilder,
    role: &InheritedRole,
    base: OutputPinAddress,
) -> Result<OutputPin<TypedAtConstruction>> {
    match role {
        InheritedRole::RenderAspectRatio => {
            let mut split = HirSplitImageSize::new();
            split.size.connect(OutputPin::<DtyImageSize>::new(base));
            let split = graph.add_node_with_outputs(split);
            let mut ratio = HirMathExpression::new("{width} / {height}");
            ratio.label = Some(role.label().to_owned());
            ratio.input_pin("width")?.connect(split.width)?;
            ratio.input_pin("height")?.connect(split.height)?;
            Ok(graph.add_node(ratio).into_output_pin())
        }
        role => Err(internal_error!("the {role} role derives from no other")),
    }
}

/// What plays each inherited role a builder reads or wires: a unit's role
/// parameters, for a format whose code reads them by role.
#[derive(Debug, Clone, Default)]
pub struct RoleProducers(Vec<(InheritedRole, OutputPin<TypedAtConstruction>)>);

impl RoleProducers {
    pub fn new() -> Self {
        Self::default()
    }

    /// These, with `role` played by `producer`. The render size is given with its aspect ratio
    /// ([`Self::with_render_size`]), so the two never disagree.
    pub fn with(self, role: InheritedRole, producer: impl IntoOutputPin) -> Self {
        debug_assert!(
            !matches!(role, InheritedRole::RenderSize { .. }),
            "the render size is given with its aspect ratio, by `with_render_size`"
        );
        self.with_parameter(role, producer)
    }

    /// These, with `role` played by `producer`, a graph's parameter of it: each role a graph
    /// derives from another is a parameter of its own, which its caller gives in step.
    pub(crate) fn with_parameter(
        mut self,
        role: InheritedRole,
        producer: impl IntoOutputPin,
    ) -> Self {
        self.0.push((role, producer.into_output_pin()));
        self
    }

    /// These, with the render size played by `size`, and its aspect ratio by that of `size`,
    /// computed in `graph`.
    pub fn with_render_size(
        mut self,
        graph: &mut impl GraphBuilder,
        size: impl IntoOutputPin,
    ) -> Result<Self> {
        let size = size.into_output_pin();
        let aspect_ratio = InheritedRole::RenderAspectRatio;
        let derived = derived_role(graph, &aspect_ratio, size.address)?;
        self.0.push((InheritedRole::render_size(), size));
        self.0.push((aspect_ratio, derived));
        Ok(self)
    }

    /// What plays `role`, for `connect_role_inputs`: one parameter plays every value of a role
    /// (`InheritedRole::is_same_role_as`).
    pub fn producer_of(&self, role: &InheritedRole) -> Option<OutputPin<TypedAtConstruction>> {
        self.0
            .iter()
            .find(|(played, _)| played.is_same_role_as(role))
            .map(|(_, producer)| producer.clone())
    }

    /// What plays `role`, which the builder cannot do without.
    pub fn required<K: StaticPinKind + WithDataType>(
        &self,
        role: &InheritedRole,
    ) -> Result<OutputPin<K>> {
        self.producer_of(role)
            .with_internal_context(|| format!("nothing plays the {role} role"))?
            .try_typed()
    }
}
