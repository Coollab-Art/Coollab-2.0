use super::system_ui_nodes::{Member, ParticleSystemUiNodes};
use super::{
    IMAGE_OUTPUT, MIN_RATE_INPUT, PARTICLES_OUTPUT, ParticleSceneParts, include_renderers_id,
};
use crate::TableUse;
use crate::built_in::default_particle_renderer;
use crate::graph_scene::{inherited_roles, input_slots};
use crate::ui_graph::place::is_wired;
use crate::ui_graph::{UiGraph, UiNode, UiNodeIndex, at_node, node_at};
use compiler::image::ADDED_LIGHT_ENCODING;
use compiler::particles::{
    AttributeKey, Conflict, Dimension, HirParticleSystem, MinRateFrom, ParticleRule, ReflectedRule,
    compile_time_toggle, drive_toggle, drive_toggle_id,
};
use compiler::pin::InputPinGroup;
use runtime::NodeId;
use runtime::operations::MAX_RATE_IN_HERTZ;
use slots::prelude::{FrequencyValue, Value};
use slots::{
    Accepts, ArchetypePart, Bound, Domain, EditingSpec, ElementRole, Encoding, FloatWidth, Form,
    InheritedRole, InputSlot, InputSlotContract, Interface, LeafType, OutputContent, OutputSlot,
    Produces, Role, SlotId, SlotType, Table, ValueType,
};
use std::sync::Arc;
use strum::IntoEnumIterator;
use utils::{Error, OptionExt, Result, ResultExt, internal_error, user_error};

/// The pins of a pack placing the particle scene of `system_nodes`: those of a rule - the
/// scene's inputs, one `drive_<role>` toggle per role of `driven_roles` (its [`driven_roles`]; off
/// turns that role off on every rule driving it), and [`INCLUDE_RENDERERS`]. No output: its particles are
/// its host's. Its minimum rate is not one: the host's applies.
pub(crate) fn pack_pins(
    system_nodes: &ParticleSystemUiNodes,
    driven_roles: &[ElementRole],
) -> Result<Interface> {
    let mut inputs = input_slots(system_nodes.parts.ui_graph)?;
    inputs.extend(driven_roles.iter().copied().map(drive_toggle));
    let mut include_renderers =
        compile_time_toggle(include_renderers_id(), "Include Renderers".to_owned());
    include_renderers.description = Some(
        "Whether the renderers of the particle scene it places draw here too. Its own default renderer never does: with no renderer placed here nor brought by a pack, this scene draws with its own."
            .to_owned(),
    );
    inputs.push(include_renderers);
    let interface = Interface {
        inputs,
        outputs: Vec::new(),
        functions: Vec::new(),
    };
    interface
        .verify()
        .fix("rename the scene's Input named like one of its toggles")?;
    Ok(interface)
}

/// The roles the system of `system_nodes` drives: those its enabled rules drive, its packs'
/// included, each left on by its `drive_<role>` toggle.
pub(crate) fn driven_roles(system_nodes: &ParticleSystemUiNodes) -> Vec<ElementRole> {
    let dimension = system_nodes.parts.settings.dimension;
    let drives = |role: ElementRole| {
        let toggle = drive_toggle_id(role);
        system_nodes.rules().any(|instance| {
            // A rule not compiling in the system's dimension is no member of it, but an error.
            !instance.undriven.contains(&role)
                && (instance.rule.reflected_in(dimension)).is_ok_and(|reflected| {
                    (reflected.inputs().iter()).any(|input| input.contract.id == toggle)
                })
        })
    };
    ElementRole::iter().filter(|role| drives(*role)).collect()
}

/// Its system, of `system_nodes` (verified), unwired. A user error on rules
/// in conflict (`HirParticleSystem::conflicts`), naming their UiNodes - a
/// pack's as the pack.
pub(super) fn particle_system(
    parts: ParticleSceneParts,
    system_nodes: &ParticleSystemUiNodes,
) -> Result<HirParticleSystem> {
    let sources = system_nodes.sources();
    let located = |error| system_nodes.located(error);
    let conflicts =
        HirParticleSystem::conflicts(parts.settings.dimension, &sources).map_err(located)?;
    if let Some(conflict) = conflicts.first() {
        return Err(match system_nodes.conflict_as_ui_nodes(conflict) {
            Some(between) => conflict_error(parts.ui_graph, &between),
            None => conflict_within_a_pack(parts.ui_graph, conflict),
        });
    }
    let mut system = HirParticleSystem::new(parts.settings.dimension, sources, MinRateFrom::Input)
        .map_err(located)?;
    system.label = Some(PARTICLES_OUTPUT.to_owned());
    Ok(system)
}

/// The user's error for `conflict`, which lies between the rules of one pack of the scene
/// `ui_graph`: it names the pack and sends the user to its scene. The editor resolves it there as
/// it arises, so only what two sessions merged reaches here.
fn conflict_within_a_pack(ui_graph: &UiGraph, conflict: &Conflict) -> Error {
    let pack = (conflict.ids().first())
        .map(|id| id.outermost())
        .and_then(|pack| ui_graph.nodes.iter().find(|node| node.id == pack));
    let Some(pack) = pack else {
        return internal_error!("a conflict within a pack names no UiNode of its host");
    };
    at_node(pack)(
        user_error!("the particle scene it places has rules in conflict")
            .fix("open that scene: placing a rule there again resolves its conflicts"),
    )
}

/// The user's error `conflict` is, naming the UiNodes in it, each attached.
/// The editor resolves conflicts as they arise (`resolve_particle_conflicts`),
/// so what reaches here is what it cannot: what two sessions merged.
fn conflict_error(ui_graph: &UiGraph, conflict: &Conflict<NodeId>) -> Error {
    let label = |id: NodeId| {
        (ui_graph.nodes.iter())
            .find(|node| node.id == id)
            .map_or_else(
                || "?".to_owned(),
                |node| format!("'{}'", node.instance_label),
            )
    };
    let (error, nodes) = match conflict {
        Conflict::TwoPopulations(populations) => (
            user_error!(
                "the particle scene has several '{}' nodes",
                TableUse::Population.name()
            )
                .fix("disable all but one: its particles are the rows of one Table"),
            populations.clone(),
        ),
        Conflict::WithPopulation {
            population,
            ui_node,
        } => (
            user_error!(
                "the node {} creates or kills particles, which the rows of the Table into {} keep fixed",
                label(*ui_node),
                label(*population)
            )
            .fix(format!(
                "disable that node, or disable '{}' to let spawners create the particles",
                TableUse::Population.name()
            )),
            vec![*population, *ui_node],
        ),
        Conflict::TwoSets {
            attribute,
            writers,
            ..
        } => {
            let ids: Vec<NodeId> = writers.iter().map(|writer| *writer.id()).collect();
            let names: Vec<String> = ids.iter().map(|id| label(*id)).collect();
            let attribute = match attribute {
                AttributeKey::Role(role) => role.label().to_owned(),
                AttributeKey::Custom(_, id) => id.to_string(),
                AttributeKey::Column(id) => id.to_string(),
                AttributeKey::Source => "source".to_owned(),
                // What its 'Drive Size' toggle turns off.
                AttributeKey::SizePart(part) => part.driven_by().label().to_owned(),
                // Never written, so never in conflict.
                AttributeKey::Derived(derived) => derived.name().to_string(),
            };
            (
                user_error!(
                    "the nodes {} each set the {attribute} of the same particles",
                    names.join(" and ")
                )
                .fix(format!("turn 'Drive {attribute}' off on all but one of them")),
                ids,
            )
        }
    };
    (nodes.into_iter()).fold(error, |error, node| error.attach(node))
}

/// What a particle scene takes and gives: an input per Input UiNode, in
/// order (`input_slots`), then its minimum rate ([`MIN_RATE_INPUT`]),
/// then the inherited roles its system and the UiNodes its rules, its
/// population, its Table spawners, its packs and its renderer read; its
/// renderers' images out, added - an Image Generator's output - then its
/// particle Table (and for a pool, its deaths Table and the event of its
/// finishing). A user error on a scene whose system does not plan (rules in
/// conflict, a pool with no spawner).
pub(crate) fn particle_scene_interface(system_nodes: &ParticleSystemUiNodes) -> Result<Interface> {
    let parts = system_nodes.parts;
    let mut inputs = input_slots(parts.ui_graph)?;
    system_nodes.verify()?;
    let system = particle_system(parts, system_nodes)?;
    inputs.push(min_rate_slot()?);
    let mut outputs = system.readable_outputs();
    // A pack's roles are those of the scene it places, among `roles`.
    let mut roles = inherited_roles(
        parts.ui_graph,
        parts.scenes,
        &system_nodes.ui_nodes_read(&[]),
    )?;
    let renderers: Vec<&Member> = (system_nodes.renderers())
        .map(|(member, _)| member)
        .collect();
    // A placed renderer's roles are its UiNode's, among `roles`.
    let renderer_roles: Vec<InheritedRole> = if renderers.is_empty() {
        let interface = default_particle_renderer().interface()?;
        let (_, image) =
            image_output(&interface).internal_context("a renderer outputs no image")?;
        outputs.insert(0, as_generator_output(image)?);
        (interface.inputs.iter())
            .filter_map(|input| input.contract.role.as_ref()?.inherited().cloned())
            .collect()
    } else {
        // Its renderers' images added into one: the first's alone as it is, several's in
        // the light they add up to, with premultiplied alpha (`HirAddedImages`).
        let mut images = (renderers.iter())
            .map(|member| renderer_image(member.parts, member.index))
            .collect::<Result<Vec<_>>>()?;
        let several = images.len() > 1;
        let mut image = (!images.is_empty())
            .then(|| images.swap_remove(0))
            .internal_context("no renderer placed among the placed ones")?;
        if several {
            let OutputContent::Leaf(leaf) = &mut image.contract.content else {
                return Err(internal_error!("a renderer's image is no leaf output"));
            };
            leaf.slot_type = LeafType::holding(&ADDED_LIGHT_ENCODING, Form::IMAGE);
            leaf.produces = Produces::Fixed(ADDED_LIGHT_ENCODING);
        }
        outputs.insert(0, image);
        Vec::new()
    };
    let system_roles: Vec<InheritedRole> = (system.input_pins().iter())
        .filter_map(|pin| pin.role()?.inherited().cloned())
        .collect();
    for role in system_roles
        .into_iter()
        .chain(rules_roles(system_nodes)?)
        .chain(renderer_roles)
    {
        if !roles.contains(&role) {
            roles.push(role);
        }
    }
    roles.sort_by_key(|role| role.slot_id());
    inputs.extend(roles.into_iter().map(InputSlot::of_inherited_role));
    let interface = Interface {
        inputs,
        outputs,
        functions: Vec::new(),
    };
    interface
        .verify()
        .fix("delete one of them, and add it again")?;
    Ok(interface)
}

/// The inherited roles the rules read themselves, its packs' included: the
/// render size, of an image input nothing is wired into, which the lowering
/// plugs with an image of that size.
// TODO(Particles) covered by no test until a rule declares an image input.
fn rules_roles(system_nodes: &ParticleSystemUiNodes) -> Result<Vec<InheritedRole>> {
    for member in &system_nodes.members {
        let (Some(instance), parts, index) = (member.rule(), member.parts, member.index) else {
            continue;
        };
        let inputs = instance
            .rule
            .reflected_in(parts.settings.dimension)?
            .inputs();
        let unwired_image = inputs.iter().any(|input| {
            input.contract.slot_type().is_image()
                && !is_wired(parts.ui_graph, index, &input.contract.id)
        });
        if unwired_image {
            return Ok(vec![InheritedRole::render_size()]);
        }
    }
    Ok(Vec::new())
}

/// `rule`, which `node` places, reflected in a particle scene of `dimension`: a user error naming
/// the UiNode where it does not compile there.
pub(super) fn rule_in_dimension<'a>(
    rule: &'a ParticleRule,
    node: &UiNode,
    dimension: Dimension,
) -> Result<&'a Arc<ReflectedRule>> {
    (rule.reflected_in(dimension))
        .map_err(|error| {
            error
                .context(format!(
                    "its rule does not compile in a {} particle scene",
                    dimension.label()
                ))
                .fix("delete the node, or edit its rule to compile in it")
        })
        .map_err(at_node(node))
}

/// The Table `wired` is, of what is wired into a population or a Table
/// spawner, which the user knows as `name`. A user error on nothing wired,
/// or no Table.
pub(super) fn particle_table(name: &str, wired: Option<SlotType>) -> Result<Table> {
    let wired = wired.ok_or_else(|| {
        user_error!("nothing is wired into '{name}'")
            .fix("wire a Table into it: its rows are the particles")
    })?;
    wired.as_table().ok_or_else(|| {
        user_error!("what is wired into '{name}' is a {wired}, not a Table")
            .fix("wire a Table into it: its rows are the particles")
    })
}

/// Its minimum rate: the user's, on top of the highest its rules ask for,
/// which its system folds in as a floor (`ParticleScene::rules_min_rate`), so a
/// value below it changes nothing. 0 Hz by default: no minimum of the
/// user's, the rules' alone, and with no rule asking, one step a frame.
fn min_rate_slot() -> Result<InputSlot> {
    let mut contract = InputSlotContract::new(
        SlotId::new(MIN_RATE_INPUT)?,
        LeafType::single(ValueType::Frequency),
        Accepts::List(vec![Encoding::Frequency(FloatWidth::F64)]),
    );
    if let Some(leaf) = contract.leaf_mut() {
        leaf.domain = Some(Domain::new(
            Bound::inclusive(0.0),
            Bound::inclusive(MAX_RATE_IN_HERTZ),
        )?);
    }
    let editing_spec = EditingSpec::of_soft_range(0.0, 240.0);
    let mut slot =
        InputSlot::new(contract).with_default(Value::Frequency(FrequencyValue(0.0)), editing_spec);
    slot.label = Some("Minimum Rate".to_owned());
    slot.description = Some(
        "How often its particles step at least, besides what its rules ask for: each frame steps them as many times as it takes. 0 asks for nothing more than the rules."
            .to_owned(),
    );
    Ok(slot)
}

/// The image output of the renderer at `index`.
fn renderer_image(parts: ParticleSceneParts, index: UiNodeIndex) -> Result<OutputSlot> {
    let node = node_at(parts.ui_graph, index)?;
    let scene = node
        .kind
        .scene()
        .internal_context("a renderer places no scene")?;
    let interface = parts.scenes.get(scene)?.interface()?;
    let (_, image) = image_output(interface)
        .context("it outputs no image")
        .fix("draw the particles with a renderer outputting an image")
        .map_err(at_node(node))?;
    as_generator_output(image)
}

/// A renderer's image output, and its index among its outputs.
pub(super) fn image_output(interface: &Interface) -> Option<(usize, &OutputSlot)> {
    (interface.outputs.iter().enumerate())
        .find(|(_, output)| output.contract.slot_type().is_image())
}

/// A renderer's image, as the particle scene's output ([`IMAGE_OUTPUT`]):
/// the output of an Image Generator, which a particle scene is when placed
/// as a scene, its first.
fn as_generator_output(image: &OutputSlot) -> Result<OutputSlot> {
    let mut image = image.clone();
    image.contract.id = SlotId::new(IMAGE_OUTPUT)?;
    image.contract.role = Some(Role::Archetype(ArchetypePart::GeneratorOutput));
    Ok(image)
}
