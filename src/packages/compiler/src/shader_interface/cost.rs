//! The static cost of a function of a `naga::Module`: what `worth_baking` weighs a function by, and
//! how many times one evaluation of a function calls another. Each loop counts its body by its
//! trip count where a constant bound gives it, else by [`UNKNOWN_LOOP_TRIPS`]. The weights are
//! calibrated by the tests bench's group `_extras_bake_cost` (`guidelines/profiling.md`), each
//! measurement recorded on the weight it gives; why only heavy frames are fit:
//! `336-Bakes Worth Their Cost.md`.

use naga::{
    BinaryOperator, Block, Expression, Function, Handle, Literal, LocalVariable, MathFunction,
    Module, Statement, UnaryOperator,
};
use std::collections::HashMap;

/// The unit of cost: one expression naga emits, loads and accesses included, which a GPU's
/// compiler mostly folds away - so less than one of its instructions, and a texture read worth
/// many.
pub(crate) const INSTRUCTION_COST: f64 = 1.;
/// A transcendental function (`sin`, `exp`, `pow`, `sqrt`...), run by a GPU's special-function
/// units at a fraction of the rate of an arithmetic instruction: measured 2.1.
// Measured on an NVIDIA GeForce RTX 2060 (laptop, on mains power, Vulkan), 2026-12-08, by
// `_extras_bake_cost/heavy_function_at_taps` at 3840x2160, the medians of the warm first frame's
// GPU time over four runs: what one more tap of the reader adds, from 1 to 25 taps, is 1.764 ms
// for the loop of 64 rounds of transcendentals (777 instructions and 128 transcendentals as
// counted here, plus 16 instructions of the reader's own per tap) and 1.418 ms for the loop of 64
// rounds of arithmetic (841 instructions, plus the reader's 16): an instruction is 1.655 us of
// that frame, a transcendental 3.53 us, 2.1 instructions. Only frames this heavy keep the GPU at
// its full clock: a light source's time varied by up to 2.6x between runs.
pub(crate) const TRANSCENDENTAL_COST: f64 = 2.;
/// A texture read (`textureSample`, `textureLoad`): a sampled read's measured 120
/// (`worth_baking::sampled_read_cost`) less the 41 this module counts in the code placing its texel,
/// rounded.
pub(crate) const TEXTURE_READ_COST: f64 = 80.;
/// The trip count of a loop whose bound no constant gives (an ISF blur's uniform radius): a wrong
/// guess only flips a decision between two renderings that differ by their resolution.
pub(crate) const UNKNOWN_LOOP_TRIPS: f64 = 8.;

/// What one evaluation of `function` costs: each expression it evaluates weighted, each function it
/// calls by what `priced` says it costs - the function an input of a ValueFunction is, which its
/// composition prices - else by its own code, each loop by its trip count.
pub(crate) fn function_cost(
    module: &Module,
    function: Handle<Function>,
    priced: &dyn Fn(Handle<Function>) -> Option<f64>,
) -> f64 {
    Walker {
        module,
        weights: Weights::COST,
        priced,
        memo: HashMap::new(),
    }
    .function(function)
}

/// How many times one evaluation of `function` calls `callee`, through the functions it calls,
/// each loop counted by its trip count, each `if` or `switch` by its branch calling it the most.
pub(crate) fn calls_per_evaluation(
    module: &Module,
    function: Handle<Function>,
    callee: Handle<Function>,
) -> f64 {
    let priced = |called: Handle<Function>| (called == callee).then_some(1.);
    Walker {
        module,
        weights: Weights::NONE,
        priced: &priced,
        memo: HashMap::new(),
    }
    .function(function)
}

/// [`calls_per_evaluation`] of any of `callees` by `function`, an entry point's.
pub(crate) fn entry_calls_per_evaluation(
    module: &Module,
    function: &Function,
    callees: &[Handle<Function>],
) -> f64 {
    let priced = |called: Handle<Function>| callees.contains(&called).then_some(1.);
    Walker {
        module,
        weights: Weights::NONE,
        priced: &priced,
        memo: HashMap::new(),
    }
    .block(function, &function.body)
}

/// What each kind of expression counts for.
struct Weights {
    instruction: f64,
    transcendental: f64,
    texture_read: f64,
}

impl Weights {
    const COST: Self = Self {
        instruction: INSTRUCTION_COST,
        transcendental: TRANSCENDENTAL_COST,
        texture_read: TEXTURE_READ_COST,
    };
    /// Counting only calls.
    const NONE: Self = Self {
        instruction: 0.,
        transcendental: 0.,
        texture_read: 0.,
    };
}

struct Walker<'a> {
    module: &'a Module,
    weights: Weights,
    priced: &'a dyn Fn(Handle<Function>) -> Option<f64>,
    /// What each function of the module costs, walked once.
    memo: HashMap<Handle<Function>, f64>,
}

impl Walker<'_> {
    fn function(&mut self, handle: Handle<Function>) -> f64 {
        if let Some(price) = (self.priced)(handle) {
            return price;
        }
        if let Some(cost) = self.memo.get(&handle) {
            return *cost;
        }
        let module = self.module;
        let function = &module.functions[handle];
        let cost = self.block(function, &function.body);
        self.memo.insert(handle, cost);
        cost
    }

    fn block(&mut self, function: &Function, block: &Block) -> f64 {
        let mut cost = 0.;
        for (index, statement) in block.iter().enumerate() {
            cost += match statement {
                Statement::Emit(range) => (range.clone())
                    .map(|expression| self.expression(&function.expressions[expression]))
                    .sum(),
                Statement::Call {
                    function: callee, ..
                } => self.function(*callee),
                Statement::Block(inner) => self.block(function, inner),
                Statement::If { accept, reject, .. } => {
                    let accept = self.block(function, accept);
                    accept.max(self.block(function, reject))
                }
                Statement::Switch { cases, .. } => (cases.iter())
                    .map(|case| self.block(function, &case.body))
                    .fold(0., f64::max),
                Statement::Loop {
                    body, continuing, ..
                } => {
                    let preceding = block.iter().take(index).collect::<Vec<_>>();
                    let trips = trip_count(self.module, function, &preceding, body, continuing)
                        .unwrap_or(UNKNOWN_LOOP_TRIPS);
                    trips * (self.block(function, body) + self.block(function, continuing))
                }
                _ => 0.,
            };
        }
        cost
    }

    fn expression(&self, expression: &Expression) -> f64 {
        match expression {
            Expression::Math { fun, .. } if is_transcendental(*fun) => self.weights.transcendental,
            Expression::ImageSample { .. } | Expression::ImageLoad { .. } => {
                self.weights.texture_read
            }
            _ => self.weights.instruction,
        }
    }
}

fn is_transcendental(function: MathFunction) -> bool {
    matches!(
        function,
        MathFunction::Cos
            | MathFunction::Cosh
            | MathFunction::Sin
            | MathFunction::Sinh
            | MathFunction::Tan
            | MathFunction::Tanh
            | MathFunction::Acos
            | MathFunction::Asin
            | MathFunction::Atan
            | MathFunction::Atan2
            | MathFunction::Asinh
            | MathFunction::Acosh
            | MathFunction::Atanh
            | MathFunction::Exp
            | MathFunction::Exp2
            | MathFunction::Log
            | MathFunction::Log2
            | MathFunction::Pow
            | MathFunction::Sqrt
            | MathFunction::InverseSqrt
            | MathFunction::Length
            | MathFunction::Distance
            | MathFunction::Normalize
    )
}

/// How many times a loop of `body` and `continuing` runs its body, where it counts a local variable
/// from a constant to a constant bound by a constant step: `for (var i = 0; i < 9; i++)`, as naga
/// lowers it from WGSL or GLSL - the bound tested by the first `if` of its body breaking out of it,
/// the step stored in its continuing block or at the end of its body, the start its variable's
/// initializer or the last store to it in `preceding`, the statements before the loop.
fn trip_count(
    module: &Module,
    function: &Function,
    preceding: &[&Statement],
    body: &Block,
    continuing: &Block,
) -> Option<f64> {
    let constant = |expression: Handle<Expression>| constant_number(module, function, expression);
    let counter_of = |expression: Handle<Expression>| match function.expressions[expression] {
        Expression::Load { pointer } => match function.expressions[pointer] {
            Expression::LocalVariable(variable) => Some(variable),
            _ => None,
        },
        _ => None,
    };
    // The test going on with the loop: its condition, true or false, and the comparison in it.
    let (mut condition, mut continues_while) =
        body.iter().find_map(|statement| match statement {
            Statement::If {
                condition,
                accept,
                reject,
            } => {
                let is_break =
                    |block: &Block| matches!(block.iter().as_slice(), [Statement::Break]);
                if is_break(reject) && accept.is_empty() {
                    Some((*condition, true))
                } else if is_break(accept) && reject.is_empty() {
                    Some((*condition, false))
                } else {
                    None
                }
            }
            _ => None,
        })?;
    while let Expression::Unary {
        op: UnaryOperator::LogicalNot,
        expr,
    } = function.expressions[condition]
    {
        condition = expr;
        continues_while = !continues_while;
    }
    let Expression::Binary { op, left, right } = function.expressions[condition] else {
        return None;
    };
    // `counter op bound`.
    let (counter, op, bound) = match (counter_of(left), constant(right)) {
        (Some(counter), Some(bound)) => (counter, op, bound),
        _ => (counter_of(right)?, mirrored(op)?, constant(left)?),
    };
    let op = if continues_while { op } else { negated(op)? };
    let start = start_of(function, preceding, counter, &constant)?;
    let step = (continuing.iter().chain(body.iter()))
        .find_map(|statement| step_of(function, statement, counter, &constant))?;
    let trips = match op {
        BinaryOperator::Less if step > 0. => ((bound - start) / step).ceil(),
        BinaryOperator::LessEqual if step > 0. => ((bound - start) / step).floor() + 1.,
        BinaryOperator::Greater if step < 0. => ((start - bound) / -step).ceil(),
        BinaryOperator::GreaterEqual if step < 0. => ((start - bound) / -step).floor() + 1.,
        _ => return None,
    };
    Some(trips.max(0.))
}

/// `b op a` written as `a op' b`.
fn mirrored(op: BinaryOperator) -> Option<BinaryOperator> {
    Some(match op {
        BinaryOperator::Less => BinaryOperator::Greater,
        BinaryOperator::LessEqual => BinaryOperator::GreaterEqual,
        BinaryOperator::Greater => BinaryOperator::Less,
        BinaryOperator::GreaterEqual => BinaryOperator::LessEqual,
        _ => return None,
    })
}

/// The comparison true where `op` is false.
fn negated(op: BinaryOperator) -> Option<BinaryOperator> {
    Some(match op {
        BinaryOperator::Less => BinaryOperator::GreaterEqual,
        BinaryOperator::LessEqual => BinaryOperator::Greater,
        BinaryOperator::Greater => BinaryOperator::LessEqual,
        BinaryOperator::GreaterEqual => BinaryOperator::Less,
        _ => return None,
    })
}

/// The constant `counter` holds when the loop starts: its initializer, or the last constant stored
/// in it before the loop.
fn start_of(
    function: &Function,
    preceding: &[&Statement],
    counter: Handle<LocalVariable>,
    constant: &dyn Fn(Handle<Expression>) -> Option<f64>,
) -> Option<f64> {
    let stored = preceding
        .iter()
        .rev()
        .find_map(|statement| match statement {
            Statement::Store { pointer, value }
                if function.expressions[*pointer] == Expression::LocalVariable(counter) =>
            {
                Some(*value)
            }
            _ => None,
        });
    match stored {
        Some(value) => constant(value),
        None => constant(function.local_variables[counter].init?),
    }
}

/// What `statement` adds to `counter`, where it stores `counter + k` or `counter - k`.
fn step_of(
    function: &Function,
    statement: &Statement,
    counter: Handle<LocalVariable>,
    constant: &dyn Fn(Handle<Expression>) -> Option<f64>,
) -> Option<f64> {
    let Statement::Store { pointer, value } = statement else {
        return None;
    };
    if function.expressions[*pointer] != Expression::LocalVariable(counter) {
        return None;
    }
    let Expression::Binary { op, left, right } = function.expressions[*value] else {
        return None;
    };
    let step = constant(right)?;
    let Expression::Load { pointer: loaded } = function.expressions[left] else {
        return None;
    };
    if function.expressions[loaded] != Expression::LocalVariable(counter) {
        return None;
    }
    match op {
        BinaryOperator::Add => Some(step),
        BinaryOperator::Subtract => Some(-step),
        _ => None,
    }
}

/// The number `expression` is, where it is a scalar literal or a constant of one.
fn constant_number(
    module: &Module,
    function: &Function,
    expression: Handle<Expression>,
) -> Option<f64> {
    match &function.expressions[expression] {
        Expression::Literal(literal) => literal_value(*literal),
        Expression::Constant(constant) => {
            match module.global_expressions[module.constants[*constant].init] {
                Expression::Literal(literal) => literal_value(literal),
                _ => None,
            }
        }
        _ => None,
    }
}

fn literal_value(literal: Literal) -> Option<f64> {
    #[expect(
        clippy::cast_precision_loss,
        reason = "a loop bound beyond 2^53 is no count anyone relies on"
    )]
    Some(match literal {
        Literal::F64(value) | Literal::AbstractFloat(value) => value,
        Literal::F32(value) => value.into(),
        Literal::U32(value) => value.into(),
        Literal::I32(value) => value.into(),
        Literal::U16(value) => value.into(),
        Literal::I16(value) => value.into(),
        Literal::U64(value) => value as f64,
        Literal::I64(value) | Literal::AbstractInt(value) => value as f64,
        Literal::F16(_) | Literal::Bool(_) => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn module(wgsl: &str) -> Module {
        naga::front::wgsl::parse_str(wgsl).unwrap()
    }

    fn handle(module: &Module, name: &str) -> Handle<Function> {
        (module.functions.iter())
            .find(|(_, function)| function.name.as_deref() == Some(name))
            .unwrap()
            .0
    }

    /// How many times `main` calls `read`.
    fn reads(wgsl: &str) -> f64 {
        let module = module(wgsl);
        calls_per_evaluation(&module, handle(&module, "main"), handle(&module, "read"))
    }

    const READ: &str = "fn read(p: vec2f) -> f32 { return p.x; }\n";

    #[test]
    fn a_loop_of_constant_bound_counts_its_body_by_its_bound() {
        let wgsl = format!(
            "{READ}fn main(p: vec2f) -> f32 {{ var sum = 0.0; for (var i = 0; i < 9; i++) {{ sum += read(p + f32(i)); }} return sum; }}"
        );
        assert_eq!(reads(&wgsl), 9.);
        let wgsl = format!(
            "{READ}fn main(p: vec2f) -> f32 {{ var sum = 0.0; for (var i = -2; i <= 2; i += 1) {{ for (var j = 4; j > 0; j--) {{ sum += read(p); }} }} return sum; }}"
        );
        assert_eq!(reads(&wgsl), 20.);
    }

    /// As naga lowers an ISF's GLSL.
    #[test]
    fn a_glsl_loop_of_constant_bound_counts_its_body_by_its_bound() {
        let glsl = r"#version 450
layout(location = 0) out vec4 color;
float read(vec2 p) { return p.x; }
float main_(vec2 p) { float sum = 0.0; for (int i = 0; i < 9; i++) { sum += read(p); } return sum; }
void main() { color = vec4(main_(vec2(0.5))); }";
        let module = shader_utils::glsl_to_naga_module(
            glsl,
            naga::ShaderStage::Fragment,
            naga::FastHashMap::default(),
        )
        .unwrap();
        let reads =
            calls_per_evaluation(&module, handle(&module, "main_"), handle(&module, "read"));
        assert_eq!(reads, 9.);
    }

    #[test]
    fn a_loop_of_unknown_bound_counts_its_body_by_a_guess() {
        let wgsl = format!(
            "{READ}fn main(p: vec2f) -> f32 {{ var sum = 0.0; for (var i = 0; i < i32(p.x); i++) {{ sum += read(p); }} return sum; }}"
        );
        assert_eq!(reads(&wgsl), UNKNOWN_LOOP_TRIPS);
    }

    /// Through a helper calling it twice, called three times.
    #[test]
    fn calls_through_helpers_multiply() {
        let wgsl = format!(
            "{READ}fn twice(p: vec2f) -> f32 {{ return read(p) + read(-p); }}\nfn main(p: vec2f) -> f32 {{ return twice(p) + twice(p * 2.0) + twice(p * 3.0); }}"
        );
        assert_eq!(reads(&wgsl), 6.);
    }

    /// A function calling an input priced by its composition costs what it reads of it.
    #[test]
    fn a_priced_callee_costs_its_price_per_call() {
        let module = module(&format!(
            "{READ}fn main(p: vec2f) -> f32 {{ return read(p) + read(-p); }}"
        ));
        let (main, read) = (handle(&module, "main"), handle(&module, "read"));
        let cheap = function_cost(&module, main, &|function| (function == read).then_some(1.));
        let heavy = function_cost(&module, main, &|function| {
            (function == read).then_some(100.)
        });
        assert!((heavy - cheap - 198.).abs() < 1e-9);
    }

    /// A transcendental costs more than an arithmetic instruction.
    #[test]
    fn a_transcendental_costs_more() {
        let arithmetic = module("fn main(x: f32) -> f32 { return x * x + x; }");
        let transcendental = module("fn main(x: f32) -> f32 { return sin(x) + x; }");
        let cost = |module: &Module| function_cost(module, handle(module, "main"), &|_| None);
        assert!(cost(&transcendental) > cost(&arithmetic));
    }
}
