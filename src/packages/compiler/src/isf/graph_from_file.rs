//! Turning an `.fs` file on disk into a graph that can be compiled on its own.

use crate::data_graph::{DataGraph, DataNode};
use crate::effect_role::{EffectRole, PROGRESS_PIN, effect_role};
use crate::image::DtnLoadImage;
use crate::ir::*;
use crate::isf::DtnIsf;
use crate::pin::OutputPin;
use crate::{plug_unwired_image_inputs_with, plug_unwired_value_inputs_with_variables};
use runtime::operations::prelude::*;
use std::path::{Path, PathBuf};
use utils::Result;
use values::prelude::*;
use variables::prelude::*;

/// A float input driven by an expression over the clock, rather than held at one
/// value. `expression` is a `DtnMathExpression` template whose only placeholder
/// is `{t}` - the clock in seconds - so `"2.0 + sin(6.28 * {t})"` breathes an
/// input in and out once a second.
///
/// This is the hand-built-graph route to animating a parameter: no shader knows
/// about it, and the effect becomes time-dependent purely because something is
/// now feeding it from a clock.
pub struct DrivenInput {
    /// The input pin's `NAME` - what the shader declares, not its `LABEL`.
    pub pin: String,
    pub expression: String,
}

/// Who decides how far through a transition we are.
pub enum ProgressDrive {
    /// `progress` becomes a plain blackboard variable, for a caller that sets it
    /// itself - a snapshot test pinning 0.25, or a VJ fader.
    Variable,
    /// A transition's `progress` is wired to a clock, so the effect animates on
    /// its own with nothing driving it from outside. The clock runs on a fixed
    /// timestep, so what it produces is reproducible rather than dependent on
    /// how fast frames happen to arrive.
    Clock {
        seconds_per_step: f32,
        duration_seconds: f32,
        ping_pong: bool,
    },
}

/// Read an ISF file and wrap it in a graph ready to compile: every image input
/// gets its own `DtnLoadImage` fed by `image_for_pin`, and every value input
/// becomes a blackboard variable so the caller can drive it. Returns the graph
/// and what the effect turned out to be.
///
/// `image_for_pin` is called once per unwired image pin with that pin's name,
/// which is what lets a transition's `startImage` and `endImage` differ - the
/// caller owns that policy (a test feeds fixed pictures, a preview feeds chosen
/// ones). See `161-ISF Transition Tests.md`.
pub fn graph_from_file(
    path: &Path,
    mut image_for_pin: impl FnMut(&str) -> PathBuf,
    progress: ProgressDrive,
    driven: &[DrivenInput],
) -> Result<(DataGraph, EffectRole)> {
    let mut graph = DataGraph::new();

    let stem = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .ok_or_else(|| format!("'{}' has no valid UTF-8 stem", path.display()))?;
    let folder = path.parent().unwrap_or(Path::new("."));
    let content = std::fs::read_to_string(path)
        .map_err(|e| format!("Failed to read '{}': {e}", path.display()))?;

    let mut node = DtnIsf::new(folder, &content, &format!("{stem}.fs"))
        .map_err(|e| format!("Compilation failed: {e}"))?;

    plug_unwired_image_inputs_with(&mut graph, &mut node, |graph, pin_name| {
        let mut load = DtnLoadImage::new();
        load.label = Some(format!("Image for {pin_name}"));
        load.path
            .connect(graph.add_node(DtnConstant::new(PathValue::new(image_for_pin(pin_name)))));
        graph.add_node(load)
    })?;

    let role = effect_role(&node)?;

    // Everything below claims its pin *before* the value pins are plugged, so
    // `plug_unwired_value_inputs_with_variables` leaves those alone - it skips
    // anything already connected.
    let clock = match progress {
        ProgressDrive::Clock {
            seconds_per_step, ..
        } if role == EffectRole::Transition || !driven.is_empty() => {
            Some(clock_in_seconds(&mut graph, stem, seconds_per_step))
        }
        _ => None,
    };

    // Only a transition has a `progress` to drive.
    if role == EffectRole::Transition
        && let ProgressDrive::Clock {
            duration_seconds,
            ping_pong,
            ..
        } = progress
        && let Some(clock) = clock
    {
        let swept = if ping_pong {
            // A triangle: up over the first half of the duration, back down over
            // the second, so the last frame matches the first.
            format!("1.0 - abs(1.0 - 2.0 * min({{t}} / {duration_seconds:?}, 1.0))")
        } else {
            format!("min({{t}} / {duration_seconds:?}, 1.0)")
        };
        let progress = expression_over_clock(&mut graph, "Progress", &swept, clock)?;
        node.input_pin(PROGRESS_PIN)?.connect(progress)?;
    }

    for input in driven {
        let Some(clock) = clock else {
            return Err(
                "driving an input needs a clock, so pass `ProgressDrive::Clock`"
                    .to_owned()
                    .into(),
            );
        };
        let driver = expression_over_clock(&mut graph, &input.pin, &input.expression, clock)?;
        node.input_pin(&input.pin)?.connect(driver)?;
    }

    plug_unwired_value_inputs_with_variables(&mut graph, &mut node)?;

    let output = graph.add_node(node);
    graph.set_output(output);
    Ok((graph, role))
}

/// The preview's clock, in seconds. Fixed-timestep, so frame n sits at exactly
/// `n * seconds_per_step` - which is what lets a sweep land precisely on its
/// endpoints, and what makes a preview reproducible run to run.
fn clock_in_seconds(
    graph: &mut DataGraph,
    scope: &str,
    seconds_per_step: f32,
) -> OutputPin<DtyFloat> {
    let time = graph.add_node(DtnVariable::<DtyTime>::new(
        VariableId::stable("Preview Clock", scope, "PREVIEW_CLOCK"),
        NamedVariable {
            name: "Preview Clock".to_owned(),
            value: ValueWithMetadata::Time(
                TimeValue::ZERO,
                TimeMetadata {
                    timestep: TimestepMode::fixed_from_seconds(seconds_per_step),
                    ..Default::default()
                },
            ),
        },
    ));

    let mut seconds = DtnConvertTimeToFloat::new(TimeComponent::Time, TimeUnit::Seconds);
    seconds.time.connect(time);
    graph.add_node(seconds)
}

/// Evaluate `template` - whose one placeholder is `{t}`, the clock in seconds.
fn expression_over_clock(
    graph: &mut DataGraph,
    label: &str,
    template: &str,
    clock: OutputPin<DtyFloat>,
) -> Result<OutputPin<DtyFloat>> {
    let mut expression = DtnMathExpression::new(template);
    expression.label = Some(label.to_owned());
    expression
        .input_pin("t")
        .map_err(|e| format!("an expression driven by the clock must use `{{t}}`: {e}"))?
        .connect(clock)?;
    Ok(graph.add_node(expression))
}
