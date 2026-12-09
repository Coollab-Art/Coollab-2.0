//! Which functions a composition reads baked ([`BakePlan`]), decided before it calls any: each
//! function's reads per point of the reader totalled over every path to it, then each decided by
//! `worth_baking` from the inside out - a function read baked costing its reader a read of its
//! bake - rather than at the first path walked (`336-Bakes Worth Their Cost.md`).

use super::{
    BakeReader, Called, ImageFilter, ReaderPoints, Wired, sampled_image_data_wired_into, wired_at,
    wired_into,
};
use crate::ir::{
    HirCapturedFunction, HirMathExpression, HirValueFunction, IrGraph, ValueFunctionInput,
    ValueFunctionType,
};
use crate::pin::{InputPin, InputPinGroup, OutputPin, OutputPinAddress, TypedAtConstruction};
use crate::shader_interface::INSTRUCTION_COST;
use crate::worth_baking::{BakeQuestion, sampled_read_cost, worth_baking};
use crate::{BakeDecision, BakeLoss, BakeSetting};
use runtime::operations::prelude::DtyImageSize;
use slots::{Application, Bounds, FOOTPRINT_PLACEHOLDER, GridShape, InheritedRole, SlotId};
use std::collections::HashMap;
use std::collections::hash_map::Entry;
use utils::{OptionExt, Result, internal_error};

/// How many texels a bake over the frame grown by a dilation known only at runtime is taken to
/// have per point of its reader, the frame: a dilation of up to 0.4 scene units on each side of a
/// frame 2 high, `(1 + 0.4)^2`. Conservative, so a reader reading a function far from its points
/// is not taken to bake it cheaper than it does, short of a dilation reaching further.
const DILATED_TEXELS_PER_POINT: f64 = 2.;

/// What [`BakePlan::of`] decided of a function a composition may read baked.
#[derive(Clone, Copy, Debug)]
pub(super) struct Decided {
    /// How many times it is read per point of the reader, by every reading that may read it baked.
    pub(super) evaluations_per_point: f64,
    /// What one evaluation of it costs, what it reads decided first.
    pub(super) cost: f64,
    pub(super) decision: BakeDecision,
}

/// Where a composition may read a function baked: the root, read by the reader, or an input of
/// the code of a producer.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub(super) enum Reading {
    Root,
    Input(OutputPinAddress, SlotId),
}

/// Where a function may be read baked, and what its bake would be.
#[derive(Clone, Debug)]
pub(super) struct BakeCandidate {
    /// The size its bake would take, where it loses no detail.
    pub(super) resolution: Option<OutputPin<DtyImageSize>>,
    /// How its bake would change the image beyond its resolution, where it would.
    loss: Option<BakeLoss>,
    setting: BakeSetting,
    pub(super) reach: BakeReach,
}

/// How far from its reader's points a function is read: what its bake covers.
#[derive(Clone, Debug)]
pub(super) enum BakeReach {
    AtItsPoints,
    /// As far as the expression of its `bounds` gives (`Bounds::Dilate`), of the single values
    /// wired into the inputs it names, each given with its name.
    By {
        expression: String,
        values: Vec<(String, OutputPin<TypedAtConstruction>)>,
    },
    /// As far as its reader's own bounds say: a particle rule's (`ReaderPoints::Particles`).
    AsItsReaderSays,
    /// Anywhere: `Bounds::Unbounded`, or bounds naming an input a function is wired into.
    Anywhere,
}

/// Each function a composition may read baked, decided: [`Self::of`].
pub(super) struct BakePlan {
    decided: HashMap<OutputPinAddress, Decided>,
    candidates: HashMap<Reading, BakeCandidate>,
}

impl BakePlan {
    /// Each function `reader` reads through `root`, read as `read`, decided: its reads per point
    /// of the reader totalled over every reading of it - each evaluation of code reading each of
    /// its inputs as many times as its calls of it, loops counted - then decided from the inside
    /// out, the cost of code counting each function it reads baked as a read of its bake. The root
    /// may be read baked where its reader reads it more than once per point, or cannot run it.
    pub(super) fn of(
        graph: &IrGraph,
        reader: &BakeReader,
        filter: ImageFilter,
        root: &InputPin<TypedAtConstruction>,
        read: &ValueFunctionType,
    ) -> Result<Self> {
        let root_producer = root.require_producer()?.address;
        let order = code_from(graph, root_producer)?;
        let mut profiles = HashMap::with_capacity(order.len());
        for (address, function) in &order {
            profiles.insert(*address, function.cost_profile()?);
        }
        let mut candidates = HashMap::new();
        // Of each producer, the readings that may read it baked, and how often each reads it.
        let mut readings: HashMap<OutputPinAddress, Vec<(Reading, f64)>> = HashMap::new();
        let needs_reading_baked = !reader.has_fragment_stage;
        // A row covers the arguments from 0 to 1 only: a function of a number its reader cannot
        // run is refused rather than clamped.
        let baked_for_its_stage =
            needs_reading_baked && GridShape::of_function(&read.form) == Some(GridShape::Texture2D);
        if (reader.evaluations_per_point > 1. || baked_for_its_stage)
            && let Some(setting) = bake_setting_if_bakeable(graph, root, read)?
        {
            let resolution = match &reader.points {
                ReaderPoints::Grid(resolution) => Some(*resolution),
                ReaderPoints::Particles(_) | ReaderPoints::Unknown => None,
            };
            let reach = match reader.points {
                ReaderPoints::Particles(_) => BakeReach::AsItsReaderSays,
                ReaderPoints::Grid(_) | ReaderPoints::Unknown => BakeReach::AtItsPoints,
            };
            let candidate = BakeCandidate {
                loss: bake_loss(read, resolution.as_ref()),
                resolution,
                setting,
                reach,
            };
            candidates.insert(Reading::Root, candidate);
            readings.insert(
                root_producer,
                vec![(Reading::Root, reader.evaluations_per_point)],
            );
        }
        // Consumers before producers: each function's reads totalled before it passes them on.
        let mut evaluations_per_point =
            HashMap::from([(root_producer, reader.evaluations_per_point)]);
        for (address, function) in &order {
            let evaluations = evaluations_per_point.get(address).copied().unwrap_or(0.);
            let profile = profiles
                .get(address)
                .with_internal_context(|| "a function of no cost".to_owned())?;
            for input in &function.inputs {
                let producer = input.pin.require_producer()?.address;
                let input_evaluations = evaluations * profile.reads_of(&input.id);
                *evaluations_per_point.entry(producer).or_default() += input_evaluations;
                if let Some(candidate) = bake_candidate(graph, reader, function, input)? {
                    let reading = Reading::Input(*address, input.id.clone());
                    candidates.insert(reading.clone(), candidate);
                    (readings.entry(producer).or_default()).push((reading, input_evaluations));
                }
            }
        }
        let mut plan = Self {
            decided: HashMap::new(),
            candidates,
        };
        // A function crossing a call is decided first: its code is opaque, read nothing here.
        // TODO(Compiler) a crossed function is decided whole: what its own code reads (a noise
        // into a warp a blur Brick reads at 9 taps) was decided by its caller, which composed it
        // read once per point (`BakeReader::without_grid`), so it is never baked on its own for
        // how often this callee reads it. Its calls would need deciding here, read as often as the
        // callee reads the function.
        for producer in readings.keys() {
            if let Wired::Captured(captured) = wired_into_address(graph, *producer)? {
                let (cost, needs_fragment_stage) =
                    captured_cost(captured, filter, needs_reading_baked)?;
                plan.decide(*producer, cost, needs_fragment_stage, &readings, filter);
            }
        }
        // Producers before consumers: from the inside out.
        let mut costs: HashMap<OutputPinAddress, (f64, bool)> = HashMap::new();
        for (address, function) in order.iter().rev() {
            let profile = profiles
                .get(address)
                .with_internal_context(|| "a function of no cost".to_owned())?;
            let mut cost = profile.own_cost;
            let mut needs_fragment_stage =
                needs_reading_baked && !function.fragment_stage_uses()?.is_empty();
            for input in &function.inputs {
                let producer = input.pin.require_producer()?.address;
                let reading = Reading::Input(*address, input.id.clone());
                let read_baked = plan.candidates.contains_key(&reading)
                    && plan.decided.get(&producer).is_some_and(Decided::baked);
                let (input_cost, input_needs) = if read_baked {
                    (sampled_read_cost(filter), false)
                } else {
                    plan.composed_cost(graph, producer, &costs, filter, needs_reading_baked)?
                };
                cost += profile.reads_of(&input.id) * input_cost;
                needs_fragment_stage |= input_needs;
            }
            costs.insert(*address, (cost, needs_fragment_stage));
            plan.decide(*address, cost, needs_fragment_stage, &readings, filter);
        }
        Ok(plan)
    }

    /// How `reading` reads the function wired into it, where it may read it baked.
    pub(super) fn of_reading(
        &self,
        reading: &Reading,
        producer: OutputPinAddress,
    ) -> Option<(&Decided, &BakeCandidate)> {
        Some((self.decided.get(&producer)?, self.candidates.get(reading)?))
    }

    /// Decides `producer`, costing `cost` an evaluation, which `readings` may read baked - where any
    /// does - over the reads of all of them.
    fn decide(
        &mut self,
        producer: OutputPinAddress,
        cost: f64,
        needs_fragment_stage: bool,
        readings: &HashMap<OutputPinAddress, Vec<(Reading, f64)>>,
        filter: ImageFilter,
    ) {
        let Some(readings) = readings.get(&producer) else {
            return;
        };
        let candidates =
            || (readings.iter()).filter_map(|(reading, _)| self.candidates.get(reading));
        let Some(setting) = candidates().map(|candidate| candidate.setting).next() else {
            return;
        };
        let evaluations_per_point = readings.iter().map(|(_, evaluations)| evaluations).sum();
        let question = BakeQuestion {
            evaluations_per_point,
            cost,
            baked_read_cost: sampled_read_cost(filter),
            texels_per_point: candidates()
                .map(BakeCandidate::texels_per_point)
                .fold(1., f64::max),
            loss: candidates().find_map(|candidate| candidate.loss),
            needs_fragment_stage,
            setting,
        };
        let decision = worth_baking(&question);
        self.decided.insert(
            producer,
            Decided {
                evaluations_per_point,
                cost,
                decision,
            },
        );
    }

    /// What one evaluation of what `producer` is costs where it is composed, and whether it then
    /// needs the fragment stage - asked only `where_asked`; `costs` those of the code decided so
    /// far.
    fn composed_cost(
        &self,
        graph: &IrGraph,
        producer: OutputPinAddress,
        costs: &HashMap<OutputPinAddress, (f64, bool)>,
        filter: ImageFilter,
        where_asked: bool,
    ) -> Result<(f64, bool)> {
        Ok(match wired_into_address(graph, producer)? {
            Wired::Value(_) => (INSTRUCTION_COST, false),
            Wired::Sample(_) => (sampled_read_cost(filter), false),
            Wired::Code(_) => *costs
                .get(&producer)
                .with_internal_context(|| "code is costed before the code reading it".to_owned())?,
            Wired::Captured(captured) => captured_cost(captured, filter, where_asked)?,
        })
    }
}

impl Decided {
    fn baked(&self) -> bool {
        self.decision.baked()
    }
}

impl BakeCandidate {
    /// How many texels its bake has per point of its reader: as many as it has points, but for a
    /// bake over the frame grown as far as it is read from them. A row has fewer, one per column,
    /// but is never baked for cost ([`BakeLoss::Range`]).
    fn texels_per_point(&self) -> f64 {
        match self.reach {
            BakeReach::AtItsPoints | BakeReach::Anywhere => 1.,
            BakeReach::By { .. } | BakeReach::AsItsReaderSays => DILATED_TEXELS_PER_POINT,
        }
    }
}

/// The code the function `root` is, and all the code it reads, transitively, each once, every
/// reader before what it reads.
fn code_from(
    graph: &IrGraph,
    root: OutputPinAddress,
) -> Result<Vec<(OutputPinAddress, &HirValueFunction)>> {
    let mut postorder = Vec::new();
    let mut visited = HashMap::new();
    // Each function, and whether its inputs were pushed.
    let mut stack = vec![(root, false)];
    while let Some((address, expanded)) = stack.pop() {
        let Wired::Code(function) = wired_into_address(graph, address)? else {
            continue;
        };
        if expanded {
            postorder.push((address, function));
            continue;
        }
        match visited.entry(address) {
            Entry::Occupied(_) => continue,
            Entry::Vacant(entry) => entry.insert(()),
        };
        stack.push((address, true));
        for input in &function.inputs {
            stack.push((input.pin.require_producer()?.address, false));
        }
    }
    postorder.reverse();
    Ok(postorder)
}

/// What the producer `address` is, as [`wired_into`] says of a pin it feeds.
fn wired_into_address(graph: &IrGraph, address: OutputPinAddress) -> Result<Wired<'_>> {
    wired_at(graph, address, "a function read")
}

/// What one evaluation of the code of a function crossing a call costs, and whether it needs the
/// fragment stage - asked only `where_asked`.
fn captured_cost(
    captured: &HirCapturedFunction,
    filter: ImageFilter,
    where_asked: bool,
) -> Result<(f64, bool)> {
    let calls = &captured.code().calls;
    let root = (calls.len().checked_sub(1))
        .with_internal_context(|| "a captured function of no code".to_owned())?;
    let cost = call_cost(calls, root, filter, &mut vec![None; calls.len()])?;
    Ok((
        cost,
        where_asked && captured_needs_the_fragment_stage(calls)?,
    ))
}

/// Whether the code of a function crossing a call needs the fragment stage.
fn captured_needs_the_fragment_stage(calls: &[Called]) -> Result<bool> {
    for called in calls {
        if let Called::Code { function, .. } = called
            && !function.fragment_stage_uses()?.is_empty()
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The switch of the code wired into `pin`, read as `read`, where it may be read baked: a
/// function of a grid (`GridShape`) computed by code.
pub(super) fn bake_setting_if_bakeable(
    graph: &IrGraph,
    pin: &InputPin<TypedAtConstruction>,
    read: &ValueFunctionType,
) -> Result<Option<BakeSetting>> {
    if GridShape::of_function(&read.form).is_none() {
        return Ok(None);
    }
    super::bake_setting_wired_into(graph, pin)
}

/// The bake `reader` may read what is wired into `input` of `function` through, where it may:
/// code computing a function of a grid (`GridShape`), read as wired. Its resolution is `None`
/// where no bake keeps the detail read - a bake covering less than is read, as an input read
/// anywhere is.
fn bake_candidate(
    graph: &IrGraph,
    reader: &BakeReader,
    function: &HirValueFunction,
    input: &ValueFunctionInput,
) -> Result<Option<BakeCandidate>> {
    if input.application != Application::Direct {
        return Ok(None);
    }
    let Some(setting) = bake_setting_if_bakeable(graph, &input.pin, &input.reads)? else {
        return Ok(None);
    };
    let grid = match &reader.points {
        ReaderPoints::Grid(resolution) => Some(*resolution),
        ReaderPoints::Particles(_) | ReaderPoints::Unknown => None,
    };
    let reads_as_a_texture = (function.texture_reading_code())
        .is_some_and(|code| (code.reads().iter()).any(|read| read.function_input == input.id));
    let row = GridShape::of_function(&input.reads.form) == Some(GridShape::Texture1D);
    let (resolution, reach) = if row {
        (grid, BakeReach::AtItsPoints)
    } else if reads_as_a_texture {
        // Read over the render size where nothing sampled gives it one (`texture_read_size`): a
        // bake at it is the texture the code reads.
        let render_size = (graph.existing_role_parameter(&InheritedRole::render_size()))
            .map(|size| OutputPin::<DtyImageSize>::new(size.address));
        let resolution = match grid {
            // Its reader's pixels are the texels: never read finer than them.
            Some(grid) => render_size.filter(|size| size.address == grid.address),
            // Drawn where its caller says - code crossing a call - which reads it at the render
            // size but where a UiNode's resolution scale draws it finer: there, and past the
            // frame's edges, read baked it trades detail for speed (`336-Bakes Worth Their Cost.md`).
            None => render_size,
        };
        let sampled = sampled_image_data_wired_into(graph, &input.pin)?.is_some();
        (resolution.filter(|_| !sampled), BakeReach::AtItsPoints)
    } else {
        match BakeReach::of_bounds(graph, function, input)? {
            BakeReach::Anywhere => (None, BakeReach::Anywhere),
            reach => (grid, reach),
        }
    };
    Ok(Some(BakeCandidate {
        loss: bake_loss(&input.reads, resolution.as_ref()),
        resolution,
        setting,
        reach,
    }))
}

/// How a bake of a function read as `read`, at `resolution`, would change the image beyond its
/// resolution: a bake of no resolution keeping the detail read loses it, and a row covers only
/// the arguments from 0 to 1, where nothing yet says a function of a number is read.
fn bake_loss(
    read: &ValueFunctionType,
    resolution: Option<&OutputPin<DtyImageSize>>,
) -> Option<BakeLoss> {
    if GridShape::of_function(&read.form) == Some(GridShape::Texture1D) {
        Some(BakeLoss::Range)
    } else if resolution.is_none() {
        Some(BakeLoss::Detail)
    } else {
        None
    }
}

impl BakeReach {
    /// How far from its point the code of `function`, in `graph`, reads `input`, as its `bounds`
    /// say.
    fn of_bounds(
        graph: &IrGraph,
        function: &HirValueFunction,
        input: &ValueFunctionInput,
    ) -> Result<Self> {
        let expression = match &input.bounds {
            None | Some(Bounds::AtThePoint) => return Ok(Self::AtItsPoints),
            Some(Bounds::Unbounded) => return Ok(Self::Anywhere),
            Some(Bounds::Dilate(expression)) => expression,
        };
        let mut values = Vec::new();
        for pin in HirMathExpression::new(expression.as_str()).input_pins() {
            let name = pin.name();
            if name == FOOTPRINT_PLACEHOLDER {
                continue;
            }
            let named = (function
                .inputs
                .iter()
                .find(|named| named.id.as_str() == name))
            .with_internal_context(|| {
                format!("the bounds of `{}` read `{name}`, no input", input.id)
            })?;
            match wired_into(graph, &named.pin)? {
                Wired::Value(value) => values.push((name.to_owned(), value)),
                // Computed by code: how far it reaches is unknown before it runs.
                Wired::Sample(_) | Wired::Captured(_) | Wired::Code(_) => {
                    return Ok(Self::Anywhere);
                }
            }
        }
        Ok(Self::By {
            expression: expression.clone(),
            values,
        })
    }
}

/// What one evaluation of `calls[index]` costs, memoised in `costs`.
pub(super) fn call_cost(
    calls: &[Called],
    index: usize,
    filter: ImageFilter,
    costs: &mut Vec<Option<f64>>,
) -> Result<f64> {
    if let Some(Some(cost)) = costs.get(index) {
        return Ok(*cost);
    }
    let cost = match calls
        .get(index)
        .with_internal_context(|| format!("no call {index}"))?
    {
        Called::Code {
            function,
            bound_functions,
            ..
        } => {
            let profile = function.cost_profile()?;
            let mut cost = profile.own_cost;
            for (id, bound) in bound_functions {
                let reads = profile.reads_of(&SlotId::new(id)?);
                cost += reads * call_cost(calls, *bound, filter, costs)?;
            }
            cost
        }
        Called::Constant { .. } => INSTRUCTION_COST,
        Called::Sample { .. } => sampled_read_cost(filter),
    };
    match costs.get_mut(index) {
        Some(slot) => *slot = Some(cost),
        None => return Err(internal_error!("no cost slot for call {index}")),
    }
    Ok(cost)
}
