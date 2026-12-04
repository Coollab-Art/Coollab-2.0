//! Fireworks: a system's deaths Table read by another system's Spawn from Table. The rockets,
//! unseen, are a shipped Spray throwing forty particles a second up from the bottom of the image,
//! Gravity bending them back, each dying after 0.7 seconds near the top - stepped at 240 Hz, four
//! substeps a frame, whose deaths the frame's deaths Table gathers. Each death gives birth to a
//! spark where the rocket died - its `position` column the spark's starting value - thrown in a
//! random direction by Init Velocity at Random, which writes over the rocket's velocity column,
//! coloured orange by Init Color, falling and dying after half a second - its age 0, not the
//! rocket's, and its id the sparks' own. One spark per death, a Table spawner giving one particle
//! per row. Frame 30 is empty: no rocket died yet; frame 50 the first sparks, high in the image,
//! none at the bottom where the rockets start; frame 90 a band of sparks spreading and falling
//! from where the rockets keep dying.

use crate::Result;
use compiler::SharedModuleResolver;
use compiler::hir_graph::*;
use compiler::ir::*;
use compiler::particles::{
    Dimension, HirParticleSprites, HirParticleSystem, MinRateFrom, ParticleRuleInstance,
    ParticleSources, ParticleTableSpawner, reflect_rule,
};
use compiler::pin::{OutputPin, TypedAtConstruction};
use compiler::plug_unwired_value_inputs_with_constants;
use coollab_formats::read_rule_source;
use glam::DVec2;
use runtime::{NodeId, UiNodePath};
use slots::prelude::*;
use std::collections::HashSet;
use std::sync::Arc;

/// The text of the shipped rule file at `path`, in `res/Library`, without its
/// extension.
macro_rules! shipped {
    ($path:literal) => {
        include_str!(concat!(
            "../../../../../apps/editor/res/Library/Particles/",
            $path,
            ".clbbrick"
        ))
    };
}

pub fn test_first_run() -> Result<Box<dyn ErasedHirNode>> {
    fireworks()
}

/// The same systems again, in the same process: they draw the same image.
pub fn test_second_run() -> Result<Box<dyn ErasedHirNode>> {
    fireworks()
}

fn fireworks() -> Result<Box<dyn ErasedHirNode>> {
    let mut graph = HirGraph::new();
    let (deaths, deaths_table) = rockets_deaths(&mut graph)?;
    let velocity = rule(11, shipped!("Init Velocity at Random"))?;
    let color = rule(12, shipped!("Init Color"))?;
    let gravity = rule(13, shipped!("Gravity"))?;
    let lifetime = rule(14, shipped!("Init Lifetime"))?;
    let rules = vec![velocity, color, gravity, lifetime];
    let spawner = NodeId::new(0, 15);
    let sparks = {
        let mut system = HirParticleSystem::new(
            Dimension::Two,
            ParticleSources {
                rules: rules.clone(),
                table_spawners: vec![ParticleTableSpawner {
                    id: UiNodePath::of_ui_node(spawner),
                    table: deaths_table,
                }],
                ..ParticleSources::default()
            },
            MinRateFrom::Rules,
        )?;
        system
            .table_spawner(&UiNodePath::of_ui_node(spawner))?
            .connect(deaths)?;
        feed_inputs(
            &mut graph,
            &mut system,
            &rules,
            &[
                (11, "speed", number(0.5)),
                (
                    11,
                    "speed_variation",
                    Value::Normalized(NormalizedValue(0.6)),
                ),
                (13, "strength", number(0.6)),
                (14, "lifetime", number(0.5)),
                (14, "variation", Value::Normalized(NormalizedValue(0.0))),
            ],
        )?;
        system
    };
    let particle_table = sparks.output_table().clone();
    let sparks = graph.add_node(sparks).output_pin_named("particles")?;
    let sprites = {
        let mut sprites = HirParticleSprites::new(particle_table)?;
        sprites.particles.connect(sparks)?;
        plug_unwired_value_inputs_with_constants(&mut graph, &mut sprites)?;
        graph.add_node(sprites)
    };
    graph.set_output(sprites);
    Ok(Box::new(graph))
}

/// The rockets' deaths Table, and its type: a Spray throwing forty a second up from the bottom,
/// Gravity pulling them, each dying after 0.7 seconds, stepped at 240 Hz.
fn rockets_deaths(graph: &mut HirGraph) -> Result<(OutputPin<TypedAtConstruction>, slots::Table)> {
    let spray = rule(1, shipped!("Spray"))?;
    let gravity = rule(2, shipped!("Gravity"))?;
    let lifetime = rule(3, shipped!("Init Lifetime"))?;
    let rules = vec![spray, gravity, lifetime];
    let mut system = HirParticleSystem::new(
        Dimension::Two,
        ParticleSources {
            rules: rules.clone(),
            ..ParticleSources::default()
        },
        MinRateFrom::Input,
    )?;
    system
        .min_rate_input()?
        .connect(graph.add_node(HirConstant::new(FrequencyValue(240.0))));
    feed_inputs(
        graph,
        &mut system,
        &rules,
        &[
            (1, "rate", number(40.0)),
            (1, "origin", vector(0.0, -0.95)),
            (1, "spread", number(0.4)),
            (1, "speed", number(2.4)),
            (
                1,
                "speed_variation",
                Value::Normalized(NormalizedValue(0.1)),
            ),
            (2, "strength", number(1.5)),
            (3, "lifetime", number(0.7)),
            (3, "variation", Value::Normalized(NormalizedValue(0.0))),
        ],
    )?;
    let deaths_table = (system.readable_outputs().iter())
        .find(|output| output.contract.id.as_str() == "deaths")
        .and_then(|output| output.contract.slot_type().as_table())
        .expect("a pool outputs its deaths Table");
    let deaths = graph.add_node(system).output_pin_named("deaths")?;
    Ok((deaths, deaths_table))
}

/// The shipped rule file `text`, placed by the UiNode `counter`.
fn rule(counter: u64, text: &str) -> Result<ParticleRuleInstance> {
    Ok(ParticleRuleInstance {
        id: UiNodePath::of_ui_node(NodeId::new(0, counter)),
        rule: Arc::new(reflect_rule(&read_rule_source(
            text,
            &SharedModuleResolver::none(),
        )?)?),
        undriven: HashSet::new(),
        filter: Default::default(),
    })
}

/// Each value input of each rule of `system` fed its value in `values`, by its rule and its
/// slot, else its default.
fn feed_inputs(
    graph: &mut HirGraph,
    system: &mut HirParticleSystem,
    rules: &[ParticleRuleInstance],
    values: &[(u64, &str, Value)],
) -> Result<()> {
    for rule in rules {
        let inputs = rule.rule.inputs(Dimension::Two).unwrap_or_default();
        for input in inputs.iter().filter(|input| !input.contract.compile_time) {
            let slot = &input.contract.id;
            let value = (values.iter())
                .find(|(counter, id, _)| {
                    UiNodePath::of_ui_node(NodeId::new(0, *counter)) == rule.id
                        && *id == slot.as_str()
                })
                .map(|(_, _, value)| value.clone())
                .or_else(|| input.default.clone())
                .expect("a rule's value input has a default");
            system
                .rule_input(&rule.id, slot)?
                .connect(graph.add_node(HirConstantDyn::new(value)))?;
        }
    }
    Ok(())
}

fn number(value: f64) -> Value {
    Value::Number(NumberValue(value))
}

fn vector(x: f64, y: f64) -> Value {
    Value::Vector2(Vector2Value(DVec2::new(x, y)))
}
