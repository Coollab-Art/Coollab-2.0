use super::HirParticleSystem;
use crate::gpu_helpers::LeafName;
use crate::ir::*;
use crate::particles::RuleInputKind;
use crate::particles::generated::{called_type, declared_form};
use crate::particles::kernels::rule_input_name;
use crate::gpu_helpers::FunctionDilation;
use crate::particles::rule_functions::{
    FunctionRead, RuleFunction, RuleInputRead, leaf_slot, resolve_function,
    rule_leaf_names,
};
use crate::particles::step::{RuleArgument, RuleArgumentOwner};
use crate::particles::system_sources::ParticleRuleInstance;
use crate::pin::{InputPin, PinType, TypedAtConstruction};
use runtime::UiNodePath;
use slots::{AcceptedEncodings, BoundTypes, Bounds, Dimension, InputSlot, SlotId};
use utils::{Result, internal_error, user_error};

/// A run-time input of one of a system's rules.
#[derive(Debug, Clone)]
pub(super) struct RuleInput {
    /// Named `rule<index>_<slot>` (`rule_input_name`), apart from the other rules' inputs: a
    /// value's typed as data, unless a function is lifted into it, a function input's as the
    /// function its code calls.
    pub(super) pin: InputPin<TypedAtConstruction>,
    pub(super) rule: UiNodePath,
    /// Its rule's index among the system's rules sorted by id.
    rule_index: usize,
    /// As its rule declares it, in its system's dimension.
    pub(super) declared: InputSlot,
    pub(super) dimension: Dimension,
    /// How far from a particle's position its rule's code calls it, a function input.
    bounds: Option<Bounds>,
}

impl RuleInput {
    /// `declared`, an input of `rule`, of index `rule_index`: its pin labelled as the rule labels
    /// it, with a value's default and editing - or typed as the function lifted into it
    /// (`ParticleRuleInstance::lift_into`).
    pub(super) fn new(
        rule_index: usize,
        rule: &ParticleRuleInstance,
        declared: &InputSlot,
    ) -> Result<Self> {
        let name = rule_input_name(rule_index, &declared.contract.id);
        let dimension = rule.reflected.dimension;
        let lifted = rule.lifted_inputs.get(&declared.contract.id);
        let pin = match (RuleInputKind::of(declared), lifted) {
            (RuleInputKind::Value, None) => argument_pin(
                &value_slot(declared, &name, dimension)?,
                &BoundTypes::default(),
            )?,
            (RuleInputKind::Value, Some(form)) => function_pin(
                &name,
                declared,
                dimension,
                called_type(declared, form.clone())?,
            ),
            (RuleInputKind::Function, _) => function_pin(
                &name,
                declared,
                dimension,
                called_type(declared, declared_form(declared)?)?,
            ),
        };
        Ok(Self {
            pin,
            rule: rule.id.clone(),
            rule_index,
            declared: declared.clone(),
            dimension,
            bounds: (rule.rule.declaration.bounds(&declared.contract.id)).cloned(),
        })
    }

    /// How its rule reads it: a value input a function is wired into reads that function, lifted.
    fn read(&self) -> RuleInputRead {
        match (RuleInputKind::of(&self.declared), self.pin.pin_type()) {
            (RuleInputKind::Function, _) => RuleInputRead::Function,
            (RuleInputKind::Value, PinType::ValueFunction(_)) => RuleInputRead::Lifted,
            (RuleInputKind::Value, PinType::Data(_)) => RuleInputRead::Value,
        }
    }

    /// The call's slot of it, a value input, named as its pin.
    fn value_slot(&self) -> Result<InputSlot> {
        value_slot(&self.declared, &self.pin.name, self.dimension)
    }

    /// What an argument feeding it, or its function's leaf `leaf`, feeds.
    fn owner(&self, leaf: Option<LeafName>) -> RuleArgumentOwner {
        RuleArgumentOwner {
            rule: self.rule.clone(),
            slot: self.declared.contract.id.clone(),
            leaf,
        }
    }
}

/// The slot of a system's call taking `declared`, a value input of a rule, named `name` and
/// labelled as the rule labels it - never by its id among the system's inputs: the value it reads
/// is the rule UiNode's input. Taking a value as a value holds it, which the uniform write
/// converts into what the rule's code reads (`parameter_stored_as`).
fn value_slot(declared: &InputSlot, name: &str, dimension: Dimension) -> Result<InputSlot> {
    let mut slot = (declared.clone()).with_label(
        Some(declared.label(dimension).into_owned()),
        declared.fields(dimension).description.clone(),
    );
    slot.contract.id = SlotId::new(name)?;
    // Its condition names the rule's toggles, which are compiled in, not inputs.
    slot.contract.used_when = None;
    if let Some(leaf) = slot.contract.leaf_mut() {
        leaf.encodings = AcceptedEncodings::of_cpu_value(*leaf.slot_type.value_type());
    }
    Ok(slot)
}

/// The pin named `name` taking the function `called` for `declared`, labelled as its rule labels
/// it.
fn function_pin(
    name: &str,
    declared: &InputSlot,
    dimension: Dimension,
    called: ValueFunctionType,
) -> InputPin<TypedAtConstruction> {
    let mut pin = InputPin::new_typed(name, called.pin_type());
    pin.label = Some(declared.label(dimension).into_owned());
    pin.description = declared.fields(dimension).description.clone();
    pin
}

impl HirParticleSystem {
    /// The functions wired into its rules' inputs, each resolved in `graph`
    /// (`resolve_function`), and its rules' arguments: a value input's, or one per leaf of the
    /// function wired into an input.
    pub(super) fn resolve_rule_inputs(
        &self,
        graph: &mut IrGraph,
    ) -> Result<(Vec<RuleFunction>, Vec<RuleArgument>)> {
        let mut functions = Vec::new();
        let mut arguments = Vec::new();
        for input in &self.rule_inputs {
            let read_as = match input.read() {
                RuleInputRead::Value => {
                    arguments.push(RuleArgument {
                        slot: input.value_slot()?,
                        owner: input.owner(None),
                        producer: input.pin.require_producer()?,
                    });
                    continue;
                }
                RuleInputRead::Lifted => FunctionRead::Lifted,
                RuleInputRead::Function => FunctionRead::Called,
            };
            let PinType::ValueFunction(read) = input.pin.pin_type() else {
                return Err(internal_error!(
                    "the rule input `{}` read as a function is typed as data",
                    input.pin.name
                ));
            };
            let label = input.declared.label(input.dimension);
            let dilation = FunctionDilation {
                bounds: input.bounds.as_ref(),
                // Each of its rule's single values a `dilate` names is the input of that id.
                value_of: &|id: &str| {
                    let value = self.find_rule_input(&input.rule, id)?;
                    match value.pin.pin_type() {
                        PinType::ValueFunction(_) => {
                            let read = value.declared.label(value.dimension);
                            Err(user_error!(
                                "how far the rule calls `{label}` from a particle reads `{read}`, one number for the whole scene, but a function varying over it is wired into `{read}`"
                            )
                            .fix(format!("wire a single value into `{read}`")))
                        }
                        PinType::Data(_) => value.pin.require_producer(),
                    }
                },
            };
            let shader = resolve_function(
                graph,
                &input.pin,
                &read,
                self.image_filter,
                &label,
                &dilation,
            )
            .map_err(|error| error.attach(input.rule.clone()))?;
            let names = rule_leaf_names(input.rule_index, &input.declared.contract.id);
            for leaf in shader.leaves() {
                arguments.push(RuleArgument {
                    slot: leaf_slot(
                        SlotId::new(names.binding(&leaf.name))?,
                        leaf,
                        shader.filter(),
                    )?,
                    owner: input.owner(Some(leaf.name.clone())),
                    producer: leaf.producer.clone(),
                });
            }
            functions.push(RuleFunction {
                rule: input.rule.clone(),
                slot: input.declared.contract.id.clone(),
                shader,
                read,
                read_as,
            });
        }
        Ok((functions, arguments))
    }
}
