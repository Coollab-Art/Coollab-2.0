//! Which of a rule's slots reach which of its stages' results: a conservative taint analysis on
//! naga IR, from each call of a slot's generated function through expressions, locals and helper
//! calls to the fields a stage returns. A slot read in a branch, loop or `switch` condition
//! reaches every field its stage returns. Over-approximating is the safe direction: a slot wrongly
//! found used only stays enabled.

use naga::{Block, Expression, Function, Handle, LocalVariable, Module, Statement, TypeInner};
use std::collections::{BTreeSet, HashMap};

/// Where a value comes from: a slot of the rule, by its index, or (in a helper) an argument.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
enum Source {
    Slot(usize),
    Argument(u32),
}

type Taint = BTreeSet<Source>;

/// The slots reaching what a function returns: one set per field of a returned struct, or one
/// for any other result.
pub(super) fn slots_reaching_result(
    module: &Module,
    function: &Function,
    slot_functions: &HashMap<Handle<Function>, usize>,
) -> Vec<BTreeSet<usize>> {
    let mut summaries = HashMap::new();
    let analysis = analyse(module, function, slot_functions, &mut summaries);
    (analysis.returned.iter())
        .map(|taint| {
            taint
                .iter()
                .filter_map(|source| match source {
                    Source::Slot(slot) => Some(*slot),
                    Source::Argument(_) => None,
                })
                .collect()
        })
        .collect()
}

/// What a helper passes on to its caller, in terms of its own arguments and slots.
#[derive(Clone, Default)]
struct Summary {
    /// Reaching its result, whole.
    returned: Taint,
    /// Written through its pointer arguments.
    written_through_pointers: Taint,
}

struct Analysis {
    /// Per returned field, or one entry for a result that is not a struct.
    returned: Vec<Taint>,
    written_through_pointers: Taint,
}

fn analyse(
    module: &Module,
    function: &Function,
    slot_functions: &HashMap<Handle<Function>, usize>,
    summaries: &mut HashMap<Handle<Function>, Summary>,
) -> Analysis {
    let field_count = function
        .result
        .as_ref()
        .and_then(|result| match &module.types[result.ty].inner {
            TypeInner::Struct { members, .. } => Some(members.len()),
            _ => None,
        })
        .unwrap_or(1);
    let mut state = State {
        module,
        function,
        slot_functions,
        expressions: vec![Taint::new(); function.expressions.len()],
        locals: HashMap::new(),
        call_results: HashMap::new(),
        control: Taint::new(),
        returned: vec![Taint::new(); field_count],
        written_through_pointers: Taint::new(),
        changed: true,
    };
    // Taints only grow, so passes over the body until none changes reach a fixed point, loops
    // included.
    while state.changed {
        state.changed = false;
        state.update_expressions();
        state.block(&function.body, summaries);
    }
    let control = state.control.clone();
    for field in &mut state.returned {
        field.extend(control.iter().copied());
    }
    Analysis {
        returned: state.returned,
        written_through_pointers: state.written_through_pointers,
    }
}

struct State<'a> {
    module: &'a Module,
    function: &'a Function,
    slot_functions: &'a HashMap<Handle<Function>, usize>,
    expressions: Vec<Taint>,
    /// Per local, whole (`None`) or per field of a struct local.
    locals: HashMap<(Handle<LocalVariable>, Option<u32>), Taint>,
    call_results: HashMap<Handle<Expression>, Taint>,
    /// Reaching a branch, loop or `switch` condition.
    control: Taint,
    returned: Vec<Taint>,
    written_through_pointers: Taint,
    changed: bool,
}

impl State<'_> {
    fn update_expressions(&mut self) {
        for (handle, expression) in self.function.expressions.iter() {
            let mut taint = Taint::new();
            for operand in operands(expression) {
                taint.extend(self.expressions[operand.index()].iter().copied());
            }
            match expression {
                Expression::FunctionArgument(index) => {
                    taint.insert(Source::Argument(*index));
                }
                Expression::CallResult(_) => {
                    taint.extend(
                        self.call_results
                            .get(&handle)
                            .into_iter()
                            .flatten()
                            .copied(),
                    );
                }
                Expression::Load { pointer } => taint.extend(self.pointee_taint(*pointer)),
                _ => {}
            }
            self.grow_expression(handle, taint);
        }
        for (local, variable) in self.function.local_variables.iter() {
            if let Some(init) = variable.init {
                let taint = self.expressions[init.index()].clone();
                self.grow_local((local, None), &taint);
            }
        }
    }

    fn block(&mut self, block: &Block, summaries: &mut HashMap<Handle<Function>, Summary>) {
        for statement in block.iter() {
            match statement {
                Statement::Block(inner) => self.block(inner, summaries),
                Statement::If {
                    condition,
                    accept,
                    reject,
                } => {
                    self.grow_control(*condition);
                    self.block(accept, summaries);
                    self.block(reject, summaries);
                }
                Statement::Switch { selector, cases } => {
                    self.grow_control(*selector);
                    for case in cases {
                        self.block(&case.body, summaries);
                    }
                }
                Statement::Loop {
                    body,
                    continuing,
                    break_if,
                } => {
                    if let Some(break_if) = break_if {
                        self.grow_control(*break_if);
                    }
                    self.block(body, summaries);
                    self.block(continuing, summaries);
                }
                Statement::Store { pointer, value } => {
                    let taint = self.expressions[value.index()].clone();
                    self.store(*pointer, &taint);
                }
                Statement::Call {
                    function,
                    arguments,
                    result,
                } => self.call(*function, arguments, *result, summaries),
                Statement::Return { value: Some(value) } => self.returns(*value),
                Statement::Atomic { pointer, value, .. } => {
                    let taint = self.expressions[value.index()].clone();
                    self.store(*pointer, &taint);
                }
                Statement::Emit(_)
                | Statement::Break
                | Statement::Continue
                | Statement::Return { value: None }
                | Statement::Kill
                | Statement::ControlBarrier(_)
                | Statement::MemoryBarrier(_)
                | Statement::ImageStore { .. }
                | Statement::ImageAtomic { .. }
                | Statement::WorkGroupUniformLoad { .. }
                | Statement::RayQuery { .. }
                | Statement::RayPipelineFunction(_)
                | Statement::SubgroupBallot { .. }
                | Statement::SubgroupGather { .. }
                | Statement::SubgroupCollectiveOperation { .. }
                | Statement::CooperativeStore { .. } => {}
            }
        }
    }

    fn call(
        &mut self,
        function: Handle<naga::Function>,
        arguments: &[Handle<Expression>],
        result: Option<Handle<Expression>>,
        summaries: &mut HashMap<Handle<Function>, Summary>,
    ) {
        let summary = match self.slot_functions.get(&function) {
            Some(slot) => Summary {
                returned: Taint::from([Source::Slot(*slot)]),
                written_through_pointers: Taint::new(),
            },
            None => summary_of(self.module, function, self.slot_functions, summaries),
        };
        // A helper's sources, in the caller's terms: an argument becomes what the caller passed.
        let in_caller = |taint: &Taint, state: &State| -> Taint {
            taint
                .iter()
                .flat_map(|source| match source {
                    Source::Slot(_) => vec![*source],
                    Source::Argument(index) => (arguments.get(*index as usize))
                        .map(|argument| {
                            state.expressions[argument.index()]
                                .iter()
                                .copied()
                                .collect()
                        })
                        .unwrap_or_default(),
                })
                .collect()
        };
        if let Some(result) = result {
            let taint = in_caller(&summary.returned, self);
            let entry = self.call_results.entry(result).or_default();
            let before = entry.len();
            entry.extend(taint);
            self.changed |= entry.len() != before;
        }
        if !summary.written_through_pointers.is_empty() {
            let taint = in_caller(&summary.written_through_pointers, self);
            for argument in arguments {
                self.store(*argument, &taint);
            }
        }
    }

    /// What `value`, returned, gives each field of the result.
    fn returns(&mut self, value: Handle<Expression>) {
        let fields = match &self.function.expressions[value] {
            Expression::Compose { components, .. } if components.len() == self.returned.len() => {
                components
                    .iter()
                    .map(|component| self.expressions[component.index()].clone())
                    .collect()
            }
            Expression::Load { pointer } => match &self.function.expressions[*pointer] {
                Expression::LocalVariable(local) => (0..self.returned.len())
                    .map(|field| {
                        let field = u32::try_from(field).ok();
                        let mut taint = self
                            .locals
                            .get(&(*local, None))
                            .cloned()
                            .unwrap_or_default();
                        taint.extend(
                            self.locals
                                .get(&(*local, field))
                                .into_iter()
                                .flatten()
                                .copied(),
                        );
                        taint
                    })
                    .collect(),
                _ => vec![self.expressions[value.index()].clone(); self.returned.len()],
            },
            _ => vec![self.expressions[value.index()].clone(); self.returned.len()],
        };
        for (returned, taint) in self.returned.iter_mut().zip(fields) {
            let before = returned.len();
            returned.extend(taint);
            self.changed |= returned.len() != before;
        }
    }

    fn store(&mut self, pointer: Handle<Expression>, taint: &Taint) {
        let mut taint = taint.clone();
        taint.extend(self.expressions[pointer.index()].iter().copied());
        match self.root(pointer) {
            Some(Root::Local(local, field)) => self.grow_local((local, field), &taint),
            Some(Root::Argument) => {
                let before = self.written_through_pointers.len();
                self.written_through_pointers.extend(taint);
                self.changed |= self.written_through_pointers.len() != before;
            }
            // A global written here is read by another function, which this analysis does not
            // follow.
            None => {}
        }
    }

    fn pointee_taint(&self, pointer: Handle<Expression>) -> Taint {
        match self.root(pointer) {
            Some(Root::Local(local, None)) => (self.locals.iter())
                .filter(|((candidate, _), _)| *candidate == local)
                .flat_map(|(_, taint)| taint.iter().copied())
                .collect(),
            Some(Root::Local(local, Some(field))) => {
                let mut taint = self.locals.get(&(local, None)).cloned().unwrap_or_default();
                taint.extend(
                    self.locals
                        .get(&(local, Some(field)))
                        .into_iter()
                        .flatten()
                        .copied(),
                );
                taint
            }
            Some(Root::Argument) | None => Taint::new(),
        }
    }

    /// The variable `pointer` points into: a local's field when it is one access deep.
    fn root(&self, pointer: Handle<Expression>) -> Option<Root> {
        match &self.function.expressions[pointer] {
            Expression::LocalVariable(local) => Some(Root::Local(*local, None)),
            Expression::AccessIndex { base, index } => match &self.function.expressions[*base] {
                Expression::LocalVariable(local) => Some(Root::Local(*local, Some(*index))),
                _ => self.root(*base).map(Root::whole),
            },
            Expression::Access { base, .. } => self.root(*base).map(Root::whole),
            Expression::FunctionArgument(_) => Some(Root::Argument),
            _ => None,
        }
    }

    fn grow_expression(&mut self, handle: Handle<Expression>, taint: Taint) {
        let entry = &mut self.expressions[handle.index()];
        let before = entry.len();
        entry.extend(taint);
        self.changed |= entry.len() != before;
    }

    fn grow_local(&mut self, key: (Handle<LocalVariable>, Option<u32>), taint: &Taint) {
        let entry = self.locals.entry(key).or_default();
        let before = entry.len();
        entry.extend(taint.iter().copied());
        self.changed |= entry.len() != before;
    }

    fn grow_control(&mut self, condition: Handle<Expression>) {
        let taint = self.expressions[condition.index()].clone();
        let before = self.control.len();
        self.control.extend(taint);
        self.changed |= self.control.len() != before;
    }
}

#[derive(Clone, Copy)]
enum Root {
    Local(Handle<LocalVariable>, Option<u32>),
    /// A pointer argument of a helper.
    Argument,
}

impl Root {
    fn whole(self) -> Self {
        match self {
            Root::Local(local, _) => Root::Local(local, None),
            Root::Argument => Root::Argument,
        }
    }
}

fn summary_of(
    module: &Module,
    function: Handle<Function>,
    slot_functions: &HashMap<Handle<Function>, usize>,
    summaries: &mut HashMap<Handle<Function>, Summary>,
) -> Summary {
    if let Some(summary) = summaries.get(&function) {
        return summary.clone();
    }
    // WGSL forbids recursion, so a helper's summary never needs its own.
    let analysis = analyse(
        module,
        &module.functions[function],
        slot_functions,
        summaries,
    );
    let summary = Summary {
        returned: analysis.returned.into_iter().flatten().collect(),
        written_through_pointers: analysis.written_through_pointers,
    };
    summaries.insert(function, summary.clone());
    summary
}

/// The expressions `expression` reads, in its function's arena.
fn operands(expression: &Expression) -> Vec<Handle<Expression>> {
    match expression {
        Expression::Literal(_)
        | Expression::Constant(_)
        | Expression::Override(_)
        | Expression::ZeroValue(_)
        | Expression::FunctionArgument(_)
        | Expression::GlobalVariable(_)
        | Expression::LocalVariable(_)
        | Expression::CallResult(_)
        | Expression::AtomicResult { .. }
        | Expression::WorkGroupUniformLoadResult { .. }
        | Expression::RayQueryProceedResult
        | Expression::SubgroupBallotResult
        | Expression::SubgroupOperationResult { .. } => Vec::new(),
        Expression::Compose { components, .. } => components.clone(),
        Expression::Access { base, index } => vec![*base, *index],
        Expression::AccessIndex { base, .. } => vec![*base],
        Expression::Splat { value, .. } => vec![*value],
        Expression::Swizzle { vector, .. } => vec![*vector],
        // A load reads its pointee, which the analysis tracks apart.
        Expression::Load { pointer } => vec![*pointer],
        Expression::ImageSample {
            image,
            sampler,
            coordinate,
            array_index,
            offset,
            level,
            depth_ref,
            ..
        } => {
            let mut operands = vec![*image, *sampler, *coordinate];
            operands.extend(array_index.iter().chain(offset).chain(depth_ref));
            match level {
                naga::SampleLevel::Auto | naga::SampleLevel::Zero => {}
                naga::SampleLevel::Exact(level) | naga::SampleLevel::Bias(level) => {
                    operands.push(*level);
                }
                naga::SampleLevel::Gradient { x, y } => operands.extend([*x, *y]),
            }
            operands
        }
        Expression::ImageLoad {
            image,
            coordinate,
            array_index,
            sample,
            level,
        } => {
            let mut operands = vec![*image, *coordinate];
            operands.extend(array_index.iter().chain(sample).chain(level));
            operands
        }
        Expression::ImageQuery { image, query } => {
            let mut operands = vec![*image];
            if let naga::ImageQuery::Size { level: Some(level) } = query {
                operands.push(*level);
            }
            operands
        }
        Expression::Unary { expr, .. }
        | Expression::Derivative { expr, .. }
        | Expression::As { expr, .. }
        | Expression::ArrayLength(expr) => vec![*expr],
        Expression::Relational { argument, .. } => vec![*argument],
        Expression::Binary { left, right, .. } => vec![*left, *right],
        Expression::Select {
            condition,
            accept,
            reject,
        } => vec![*condition, *accept, *reject],
        Expression::Math {
            arg,
            arg1,
            arg2,
            arg3,
            ..
        } => {
            let mut operands = vec![*arg];
            operands.extend(arg1.iter().chain(arg2).chain(arg3));
            operands
        }
        Expression::RayQueryVertexPositions { query, .. }
        | Expression::RayQueryGetIntersection { query, .. } => vec![*query],
        Expression::CooperativeLoad { data, .. } => vec![data.pointer, data.stride],
        Expression::CooperativeMultiplyAdd { a, b, c } => vec![*a, *b, *c],
    }
}
