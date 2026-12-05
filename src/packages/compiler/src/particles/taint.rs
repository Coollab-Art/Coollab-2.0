//! Which of a rule's slots reach which of its stages' results: a conservative taint analysis on
//! naga IR, from each call of a slot's generated function through expressions, locals, globals,
//! pointers and helper calls to the fields a stage returns. A slot read in a branch, loop or
//! `switch` condition reaches every field its stage returns. Over-approximating is the safe
//! direction: a slot wrongly found used only stays enabled.

use naga::{
    Block, Expression, Function, GlobalVariable, Handle, LocalVariable, Module, Statement,
    TypeInner,
};
use std::collections::{BTreeSet, HashMap};

/// Where a value comes from: a slot of the rule, by its index, or (in a helper) an argument -
/// for a pointer argument, what it points to.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
enum Source {
    Slot(usize),
    Argument(u32),
}

type Taint = BTreeSet<Source>;

/// The slots reaching what a stage returns.
pub(super) struct StageReach {
    /// One set per field of a returned struct, or one for any other result.
    pub fields: Vec<BTreeSet<usize>>,
    /// Stored into a global, which another function may read: used whatever is driven.
    pub stored_in_globals: BTreeSet<usize>,
}

pub(super) fn slots_reaching_result(
    module: &Module,
    function: &Function,
    slot_functions: &HashMap<Handle<Function>, usize>,
) -> StageReach {
    let mut summaries = HashMap::new();
    let analysis = analyse(module, function, slot_functions, &mut summaries);
    StageReach {
        fields: analysis.returned.iter().map(slots_of).collect(),
        stored_in_globals: slots_of(&analysis.stored_in_globals),
    }
}

fn slots_of(taint: &Taint) -> BTreeSet<usize> {
    taint
        .iter()
        .filter_map(|source| match source {
            Source::Slot(slot) => Some(*slot),
            Source::Argument(_) => None,
        })
        .collect()
}

/// What a helper passes on to its caller, in terms of its own arguments and slots.
#[derive(Clone, Default)]
struct Summary {
    /// Reaching its result, whole.
    returned: Taint,
    written_through_pointers: Taint,
    stored_in_globals: Taint,
}

struct Analysis {
    /// Per returned field, or one entry for a result that is not a struct.
    returned: Vec<Taint>,
    written_through_pointers: Taint,
    stored_in_globals: Taint,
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
        globals: HashMap::new(),
        statement_results: HashMap::new(),
        control: Taint::new(),
        returned: vec![Taint::new(); field_count],
        written_through_pointers: Taint::new(),
        stored_in_globals: Taint::new(),
        writes_through_pointers: false,
        writes_globals: false,
        changed: true,
    };
    // Taints only grow, so passes over the body until none changes reach a fixed point, loops
    // included.
    while state.changed {
        state.changed = false;
        state.update_expressions();
        state.block(&function.body, summaries);
    }
    // A write under a condition depends on it as much as a returned value does.
    let control = state.control.clone();
    for returned in &mut state.returned {
        returned.extend(control.iter().copied());
    }
    if state.writes_through_pointers {
        state
            .written_through_pointers
            .extend(control.iter().copied());
    }
    if state.writes_globals {
        state.stored_in_globals.extend(control.iter().copied());
    }
    Analysis {
        returned: state.returned,
        written_through_pointers: state.written_through_pointers,
        stored_in_globals: state.stored_in_globals,
    }
}

struct State<'a> {
    module: &'a Module,
    function: &'a Function,
    slot_functions: &'a HashMap<Handle<Function>, usize>,
    expressions: Vec<Taint>,
    /// Per local, whole (`None`) or per field of a struct local.
    locals: HashMap<(Handle<LocalVariable>, Option<u32>), Taint>,
    globals: HashMap<Handle<GlobalVariable>, Taint>,
    /// The results of calls and of the other statements giving one (an atomic, a subgroup
    /// operation).
    statement_results: HashMap<Handle<Expression>, Taint>,
    /// Reaching a branch, loop or `switch` condition.
    control: Taint,
    returned: Vec<Taint>,
    written_through_pointers: Taint,
    stored_in_globals: Taint,
    /// Whether it writes at all, even values no slot reaches: its conditions then decide them.
    writes_through_pointers: bool,
    writes_globals: bool,
    changed: bool,
}

/// Adds `taint` to `entry`, saying whether it grew.
fn grow(entry: &mut Taint, taint: impl IntoIterator<Item = Source>) -> bool {
    let before = entry.len();
    entry.extend(taint);
    entry.len() != before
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
                Expression::Load { pointer } => taint.extend(self.pointee_taint(*pointer)),
                _ => {}
            }
            taint.extend(
                self.statement_results
                    .get(&handle)
                    .into_iter()
                    .flatten()
                    .copied(),
            );
            self.changed |= grow(&mut self.expressions[handle.index()], taint);
        }
        for (local, variable) in self.function.local_variables.iter() {
            if let Some(init) = variable.init {
                self.store(Root::Local(local, None), init);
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
                Statement::Store { pointer, value } => self.store_through(*pointer, *value),
                Statement::Call {
                    function,
                    arguments,
                    result,
                } => self.call(*function, arguments, *result, summaries),
                Statement::Return { value: Some(value) } => self.returns(*value),
                Statement::Atomic {
                    pointer,
                    value,
                    result,
                    ..
                } => {
                    self.store_through(*pointer, *value);
                    if let Some(result) = result {
                        self.statement_result(*result, &[*pointer, *value]);
                    }
                }
                Statement::WorkGroupUniformLoad { pointer, result } => {
                    self.statement_result(*result, &[*pointer]);
                }
                Statement::SubgroupBallot { result, predicate } => {
                    self.statement_result(*result, predicate.as_slice());
                }
                Statement::SubgroupGather {
                    argument, result, ..
                }
                | Statement::SubgroupCollectiveOperation {
                    argument, result, ..
                } => self.statement_result(*result, &[*argument]),
                Statement::Emit(_)
                | Statement::Break
                | Statement::Continue
                | Statement::Return { value: None }
                | Statement::Kill
                | Statement::ControlBarrier(_)
                | Statement::MemoryBarrier(_)
                | Statement::ImageStore { .. }
                | Statement::ImageAtomic { .. }
                | Statement::RayQuery { .. }
                | Statement::RayPipelineFunction(_)
                | Statement::CooperativeStore { .. } => {}
            }
        }
    }

    fn call(
        &mut self,
        function: Handle<Function>,
        arguments: &[Handle<Expression>],
        result: Option<Handle<Expression>>,
        summaries: &mut HashMap<Handle<Function>, Summary>,
    ) {
        let summary = match self.slot_functions.get(&function) {
            // A slot function returns its slot, tainted by its arguments too: a function input's
            // value depends on where it is read - an image's, on the position it is read at.
            Some(slot) => Summary {
                returned: (0..arguments.len())
                    .filter_map(|index| u32::try_from(index).ok())
                    .map(Source::Argument)
                    .chain([Source::Slot(*slot)])
                    .collect(),
                ..Summary::default()
            },
            None => summary_of(self.module, function, self.slot_functions, summaries),
        };
        // A helper's sources in the caller's terms: an argument becomes what the caller passed,
        // and for a pointer what it points to.
        let passed: Vec<Taint> = (arguments.iter())
            .map(|argument| {
                let mut taint = self.expressions[argument.index()].clone();
                taint.extend(self.pointee_taint(*argument));
                taint
            })
            .collect();
        let in_caller = |taint: &Taint| -> Taint {
            (taint.iter())
                .flat_map(|source| match source {
                    Source::Slot(_) => vec![*source],
                    Source::Argument(index) => (passed.get(*index as usize))
                        .map(|taint| taint.iter().copied().collect())
                        .unwrap_or_default(),
                })
                .collect()
        };
        if let Some(result) = result {
            let taint = in_caller(&summary.returned);
            let entry = self.statement_results.entry(result).or_default();
            self.changed |= grow(entry, taint);
        }
        let written = in_caller(&summary.written_through_pointers);
        if !written.is_empty() {
            for argument in arguments {
                if let Some(root) = self.root(*argument) {
                    self.grow_root(root, written.clone());
                }
            }
        }
        let stored = in_caller(&summary.stored_in_globals);
        self.changed |= grow(&mut self.stored_in_globals, stored);
    }

    fn statement_result(&mut self, result: Handle<Expression>, operands: &[Handle<Expression>]) {
        let taint: Taint = (operands.iter())
            .flat_map(|operand| self.expressions[operand.index()].iter().copied())
            .collect();
        let entry = self.statement_results.entry(result).or_default();
        self.changed |= grow(entry, taint);
    }

    /// What `value`, returned, gives each field of the result.
    fn returns(&mut self, value: Handle<Expression>) {
        let field_count = self.returned.len();
        let fields: Vec<Taint> = match &self.function.expressions[value] {
            Expression::Compose { components, .. } if components.len() == field_count => {
                (components.iter())
                    .map(|component| self.expressions[component.index()].clone())
                    .collect()
            }
            Expression::Load { pointer } => match &self.function.expressions[*pointer] {
                Expression::LocalVariable(local) => (0..field_count)
                    .map(|field| match u32::try_from(field) {
                        Ok(field) => self.field_taint(*local, field),
                        // Never: a struct has far fewer fields. The whole value is safe.
                        Err(_) => self.expressions[value.index()].clone(),
                    })
                    .collect(),
                _ => vec![self.expressions[value.index()].clone(); field_count],
            },
            _ => vec![self.expressions[value.index()].clone(); field_count],
        };
        for (returned, taint) in self.returned.iter_mut().zip(fields) {
            self.changed |= grow(returned, taint);
        }
    }

    fn store_through(&mut self, pointer: Handle<Expression>, value: Handle<Expression>) {
        let index_taint = self.expressions[pointer.index()].clone();
        if let Some(root) = self.root(pointer) {
            self.grow_root(root, index_taint);
            self.store(root, value);
        }
    }

    /// Stores `value` at `root`, a struct literal into a whole local field by field.
    fn store(&mut self, root: Root, value: Handle<Expression>) {
        if let (Root::Local(local, None), Expression::Compose { components, .. }) =
            (root, &self.function.expressions[value])
            && self.is_struct_local(local)
        {
            for (field, component) in (0..).zip(components) {
                let taint = self.expressions[component.index()].clone();
                self.grow_root(Root::Local(local, Some(field)), taint);
            }
            return;
        }
        let taint = self.expressions[value.index()].clone();
        self.grow_root(root, taint);
    }

    fn grow_root(&mut self, root: Root, taint: Taint) {
        let entry = match root {
            Root::Local(local, field) => self.locals.entry((local, field)).or_default(),
            Root::Global(global) => {
                self.writes_globals = true;
                self.changed |= grow(&mut self.stored_in_globals, taint.iter().copied());
                self.globals.entry(global).or_default()
            }
            Root::Argument(_) => {
                self.writes_through_pointers = true;
                &mut self.written_through_pointers
            }
        };
        self.changed |= grow(entry, taint);
    }

    fn pointee_taint(&self, pointer: Handle<Expression>) -> Taint {
        match self.root(pointer) {
            Some(Root::Local(local, None)) => (self.locals.iter())
                .filter(|((candidate, _), _)| *candidate == local)
                .flat_map(|(_, taint)| taint.iter().copied())
                .collect(),
            Some(Root::Local(local, Some(field))) => self.field_taint(local, field),
            Some(Root::Global(global)) => self.globals.get(&global).cloned().unwrap_or_default(),
            Some(Root::Argument(index)) => {
                let mut taint = self.written_through_pointers.clone();
                taint.insert(Source::Argument(index));
                taint
            }
            None => Taint::new(),
        }
    }

    fn field_taint(&self, local: Handle<LocalVariable>, field: u32) -> Taint {
        let whole = self.locals.get(&(local, None)).into_iter().flatten();
        let one = self.locals.get(&(local, Some(field))).into_iter().flatten();
        whole.chain(one).copied().collect()
    }

    /// The variable `pointer` points into: a local's field when it is one access deep.
    fn root(&self, pointer: Handle<Expression>) -> Option<Root> {
        match &self.function.expressions[pointer] {
            Expression::LocalVariable(local) => Some(Root::Local(*local, None)),
            Expression::GlobalVariable(global) => Some(Root::Global(*global)),
            Expression::AccessIndex { base, index } => match &self.function.expressions[*base] {
                Expression::LocalVariable(local) => Some(Root::Local(*local, Some(*index))),
                _ => self.root(*base).map(Root::whole),
            },
            Expression::Access { base, .. } => self.root(*base).map(Root::whole),
            Expression::FunctionArgument(index) => {
                let argument = self.function.arguments.get(*index as usize)?;
                let is_pointer = matches!(
                    self.module.types[argument.ty].inner,
                    TypeInner::Pointer { .. }
                );
                is_pointer.then_some(Root::Argument(*index))
            }
            _ => None,
        }
    }

    fn is_struct_local(&self, local: Handle<LocalVariable>) -> bool {
        let ty = self.function.local_variables[local].ty;
        matches!(self.module.types[ty].inner, TypeInner::Struct { .. })
    }

    fn grow_control(&mut self, condition: Handle<Expression>) {
        let taint = self.expressions[condition.index()].clone();
        self.changed |= grow(&mut self.control, taint);
    }
}

#[derive(Clone, Copy)]
enum Root {
    Local(Handle<LocalVariable>, Option<u32>),
    Global(Handle<GlobalVariable>),
    /// A pointer argument of a helper.
    Argument(u32),
}

impl Root {
    fn whole(self) -> Self {
        match self {
            Root::Local(local, _) => Root::Local(local, None),
            Root::Global(_) | Root::Argument(_) => self,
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
        stored_in_globals: analysis.stored_in_globals,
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
        // A load also reads its pointee, which the analysis tracks apart.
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
