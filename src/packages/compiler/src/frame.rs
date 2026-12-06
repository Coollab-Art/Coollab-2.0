//! The units and axes as WGSL (`frame.wgsl`): the twin of `slots`'s CPU functions
//! (`slots::scene_from_pixel`), the one place a shader converts between pixels, texture uvs, the
//! scene frame and an equirectangular image's directions. A shader declaring it calls them, never
//! restates their arithmetic.

/// `scene_from_pixel`, `pixel_from_scene`, `pixels_per_unit`, `uv_from_scene`, `scene_from_uv`, `clip_from_scene`,
/// `equirectangular_uv_from_direction` and `direction_from_equirectangular_uv`, each named and
/// computed as `slots`'s namesake.
pub const FRAME_WGSL: &str = include_str!("frame.wgsl");

#[cfg(test)]
mod tests {
    //! The WGSL evaluated on the CPU, through naga's IR, against `slots`'s functions.

    use super::FRAME_WGSL;
    use glam::{DVec2, DVec3};
    use naga::{
        BinaryOperator, Expression, Function, Handle, Literal, MathFunction, Module, Statement,
        UnaryOperator,
    };
    use utils::Clamped;

    fn module() -> Module {
        naga::front::wgsl::parse_str(FRAME_WGSL).unwrap()
    }

    /// `name`'s result for `arguments`, each a vector's components.
    fn call(module: &Module, name: &str, arguments: &[Vec<f64>]) -> Vec<f64> {
        let (_, function) = (module.functions.iter())
            .find(|(_, function)| function.name.as_deref() == Some(name))
            .unwrap_or_else(|| panic!("no `{name}` in the frame's WGSL"));
        evaluate_function(module, function, arguments)
    }

    fn evaluate_function(module: &Module, function: &Function, arguments: &[Vec<f64>]) -> Vec<f64> {
        let returned = function
            .body
            .iter()
            .find_map(|statement| match statement {
                Statement::Return { value: Some(value) } => Some(*value),
                _ => None,
            })
            .unwrap();
        evaluate(module, function, arguments, returned)
    }

    fn evaluate(
        module: &Module,
        function: &Function,
        arguments: &[Vec<f64>],
        expression: Handle<Expression>,
    ) -> Vec<f64> {
        let of = |handle| evaluate(module, function, arguments, handle);
        match &function.expressions[expression] {
            Expression::Literal(literal) => vec![match *literal {
                Literal::F32(value) => value.into(),
                Literal::AbstractFloat(value) | Literal::F64(value) => value,
                Literal::I32(value) => value.into(),
                Literal::AbstractInt(value) => value as f64,
                literal => panic!("{literal:?}"),
            }],
            Expression::FunctionArgument(index) => arguments[*index as usize].clone(),
            Expression::Compose { components, .. } => components
                .iter()
                .flat_map(|&component| of(component))
                .collect(),
            Expression::Splat { size, value } => vec![of(*value)[0]; *size as usize],
            Expression::AccessIndex { base, index } => vec![of(*base)[*index as usize]],
            Expression::Unary {
                op: UnaryOperator::Negate,
                expr,
            } => of(*expr).into_iter().map(|value| -value).collect(),
            Expression::Binary { op, left, right } => {
                let (left, right) = (of(*left), of(*right));
                let length = left.len().max(right.len());
                let at = |values: &Vec<f64>, index: usize| values[index.min(values.len() - 1)];
                (0..length)
                    .map(|index| {
                        let (a, b) = (at(&left, index), at(&right, index));
                        match op {
                            BinaryOperator::Add => a + b,
                            BinaryOperator::Subtract => a - b,
                            BinaryOperator::Multiply => a * b,
                            BinaryOperator::Divide => a / b,
                            op => panic!("{op:?}"),
                        }
                    })
                    .collect()
            }
            Expression::Math {
                fun,
                arg,
                arg1,
                arg2,
                ..
            } => {
                let value = of(*arg);
                let scalar = |apply: fn(f64) -> f64| vec![apply(value[0])];
                match fun {
                    MathFunction::Cos => scalar(f64::cos),
                    MathFunction::Sin => scalar(f64::sin),
                    MathFunction::Asin => scalar(f64::asin),
                    MathFunction::Atan2 => vec![value[0].atan2(of(arg1.unwrap())[0])],
                    MathFunction::Clamp => {
                        vec![value[0].clamped(of(arg1.unwrap())[0], of(arg2.unwrap())[0])]
                    }
                    MathFunction::Normalize => {
                        let length = value.iter().map(|x| x * x).sum::<f64>().sqrt();
                        value.iter().map(|x| x / length).collect()
                    }
                    fun => panic!("{fun:?}"),
                }
            }
            Expression::CallResult(called) => {
                let call_arguments = function
                    .body
                    .iter()
                    .find_map(|statement| match statement {
                        Statement::Call {
                            result: Some(result),
                            arguments,
                            ..
                        } if *result == expression => Some(arguments.clone()),
                        _ => None,
                    })
                    .unwrap();
                let evaluated: Vec<Vec<f64>> = call_arguments.into_iter().map(of).collect();
                evaluate_function(module, &module.functions[*called], &evaluated)
            }
            expression => panic!("{expression:?}"),
        }
    }

    fn assert_agree(wgsl: Vec<f64>, cpu: &[f64]) {
        // The WGSL's literals are `f32`s.
        for (wgsl, cpu) in wgsl.iter().zip(cpu) {
            assert!(
                (wgsl - cpu).abs() < 1e-6,
                "{wgsl} in WGSL, {cpu} on the CPU"
            );
        }
        assert_eq!(wgsl.len(), cpu.len());
    }

    /// Each WGSL function computes what its `slots` namesake does, on a square and a wide image,
    /// at corners, centres and points past the image.
    #[test]
    fn the_wgsl_frame_agrees_with_the_cpu_one() {
        let module = module();
        let two = |value: DVec2| vec![value.x, value.y];
        for size in [DVec2::new(64., 64.), DVec2::new(1920., 1080.)] {
            for point in [
                DVec2::ZERO,
                DVec2::new(0.5, 0.5),
                size,
                DVec2::new(-0.7, 1.3),
            ] {
                let arguments = [two(point), two(size)];
                for (name, cpu) in [
                    ("scene_from_pixel", slots::scene_from_pixel(point, size)),
                    ("pixel_from_scene", slots::pixel_from_scene(point, size)),
                    ("uv_from_scene", slots::uv_from_scene(point, size)),
                    ("scene_from_uv", slots::scene_from_uv(point, size)),
                    ("clip_from_scene", slots::clip_from_scene(point, size)),
                ] {
                    assert_agree(call(&module, name, &arguments), &cpu.to_array());
                }
            }
        }
        for size in [DVec2::new(64., 64.), DVec2::new(1920., 1080.)] {
            let wgsl = call(&module, "pixels_per_unit", &[two(size)]);
            assert_agree(wgsl, &[slots::pixels_per_unit(size)]);
        }
        for direction in [DVec3::new(1., 0., 0.), DVec3::new(0.3, -0.5, 0.2)] {
            let wgsl = call(
                &module,
                "equirectangular_uv_from_direction",
                &[direction.to_array().to_vec()],
            );
            let cpu = slots::equirectangular_uv_from_direction(direction);
            assert_agree(wgsl, &cpu.to_array());
        }
        let uv = DVec2::new(0.3, 0.6);
        let wgsl = call(&module, "direction_from_equirectangular_uv", &[two(uv)]);
        let cpu = slots::direction_from_equirectangular_uv(uv);
        assert_agree(wgsl, &cpu.to_array());
    }
}
