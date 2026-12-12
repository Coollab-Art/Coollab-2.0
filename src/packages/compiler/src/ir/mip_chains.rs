//! Where a unit's images need a mip chain, and in which encoding. See
//! `240-Mipmaps Where Read.md` and `259-Typed Data Textures.md`.

use crate::encodings::{
    ImageConversion, OvershootLoss, ProducedEncodings, clamp_warning, clamped_reading,
    image_conversion, produced_image,
};
use crate::ir::{
    BindingSlot, HirConstant, HirMipmapped, IrGraph, IrNode, TextureSampling, output_spec,
};
use crate::pin::{InputPinView, IntoOutputPin, OutputPin, OutputPinAddress};
use runtime::operations::prelude::{ClampedReading, MipmapMode};
use slots::prelude::{EnumValueBridge, ImageStorageValue, Value};
use slots::{AcceptedEncodings, ColorLosses, SlotType};
use utils::{Error, OptionExt, Result, internal_error};

/// Gives one `HirMipmapped` to each image that some pass reads above level
/// 0 in an encoding, its chain built in that encoding - the pass's
/// conversion of that image, then, none other inserted before it - or in the
/// image's own storage for a pass taking any (`ReadAs::AsStored`), and
/// binds it in the image's place wherever a pass samples that image in that
/// encoding, at level 0 too, so both read one texture rather than the image
/// beside its mipmapped copy. Runs before the other conversions
/// (`insert_conversions`), which then leave the bindings it rewired alone.
// TODO(Perf) a function reading an image of the scene picks its level from its footprint at
// runtime, so every such image gets a chain, rebuilt each step it changes, though a reader about
// as dense as it reads level 0 everywhere: a chain built only once a reader shrinks it to half
// or less (`runtime::gpu::mip_level::unclamped_mip_level`, as the blit decides) would skip it.
pub(crate) fn place_mip_chains(graph: &mut IrGraph) -> Result<Vec<Error>> {
    // In the order the passes read them, so the graph comes out the same every
    // time.
    let mut known = ProducedEncodings::default();
    // A chain warning at runtime of a clamp names its reader: it is that
    // reader's own.
    let mut mipmapped_of: Vec<((TextureRead, Option<ClampedReading>), OutputPinAddress)> =
        Vec::new();
    for read in reads_above_level_zero(graph, &mut known)? {
        if mipmapped_of.iter().any(|(of, _)| *of == read) {
            continue;
        }
        let (read, runtime_clamp_warning) = read;
        let image_type = output_spec(&graph.nodes, read.image)?.pin_type;
        let mut mipmapped = match &read.read_as {
            ReadAs::Converted(conversion) => HirMipmapped::new(
                conversion,
                graph.add_atomic(HirConstant::new(ImageStorageValue(conversion.target))),
            ),
            ReadAs::AsStored => HirMipmapped::in_own_storage(
                (image_type.as_data_slot())
                    .and_then(SlotType::as_leaf)
                    .with_internal_context(|| format!("a chain of a {image_type}"))?
                    .clone(),
            ),
        };
        mipmapped
            .image
            .connect(OutputPin::new_typed(read.image, image_type))?;
        mipmapped.runtime_clamp_warning = runtime_clamp_warning.clone();
        let mipmapped = graph.add_node(mipmapped).into_output_pin().address;
        mipmapped_of.push(((read, runtime_clamp_warning), mipmapped));
    }
    let mut rewires = Vec::new();
    // Each binding rewired reads the chain as it is: what its conversion
    // loses is warned of here.
    let mut warnings = Vec::new();
    for (node_index, node) in graph.nodes.iter().enumerate() {
        for (slot_index, slot) in bindings_of(node).iter().enumerate() {
            if slot.sampling == TextureSampling::Ignored {
                continue;
            }
            let Some(read) = texture_read(graph, &mut known, slot)? else {
                continue;
            };
            let read = with_runtime_clamp_warning(graph, node, &slot.name, read);
            if let Some((_, mipmapped)) = mipmapped_of.iter().find(|(of, _)| *of == read) {
                let (read, _) = read;
                match &read.read_as {
                    ReadAs::Converted(conversion) => warnings.extend(clamp_warning(
                        graph, node, &slot.name, read.image, conversion,
                    )),
                    ReadAs::AsStored => {}
                }
                rewires.push((node_index, slot_index, *mipmapped));
            }
        }
    }
    for (node_index, slot_index, mipmapped) in rewires {
        let node = graph
            .nodes
            .get_mut(node_index)
            .internal_context("an IrNode index out of the graph")?;
        let slot = bindings_of_mut(node)
            .and_then(|bindings| bindings.get_mut(slot_index))
            .internal_context("a binding out of its pass")?;
        slot.resource.from = Some(mipmapped);
        // The chain is in what it accepts: nothing is left to convert.
        slot.resource.accepts.clear();
    }
    Ok(warnings)
}

/// An image a pass reads, and how.
#[derive(Clone, PartialEq, Eq)]
struct TextureRead {
    image: OutputPinAddress,
    read_as: ReadAs,
}

/// How a pass reads an image it binds.
#[derive(Clone, PartialEq, Eq)]
enum ReadAs {
    /// As it is stored, whatever that is: the pass takes any encoding, its texels converted by
    /// flags read at runtime.
    AsStored,
    /// In its own encoding when the pass accepts it, otherwise converted to the best accepted,
    /// the others passed through as they are when the image's own is known only at runtime.
    Converted(ImageConversion),
}

/// How `slot`'s pass reads what it binds there; `None` for a binding
/// declaring nothing it accepts, or unplugged.
fn texture_read(
    graph: &IrGraph,
    known: &mut ProducedEncodings,
    slot: &BindingSlot,
) -> Result<Option<TextureRead>> {
    let (Some(image), Some(accepts)) = (slot.resource.from, slot.resource.root_accepts()) else {
        return Ok(None);
    };
    if *accepts == AcceptedEncodings::Any {
        return Ok(Some(TextureRead {
            image,
            read_as: ReadAs::AsStored,
        }));
    }
    let pin_type = output_spec(&graph.nodes, image)?.pin_type;
    let produced_value_type = pin_type
        .as_data_slot()
        .and_then(|slot_type| slot_type.as_leaf())
        .with_internal_context(|| format!("the texture `{}` is bound a {pin_type}", slot.name))?
        .value_type();
    let produced = produced_image(graph, known, image, &slot.name)?;
    let formats = slot.resource.root_formats();
    let read_as = match image_conversion(
        produced_value_type,
        accepts,
        formats,
        &slot.name,
        produced.as_ref(),
    )? {
        Some(conversion) => conversion,
        None => ImageConversion {
            target: produced.with_internal_context(|| {
                format!(
                    "the texture `{}` accepts an image of unknown encoding",
                    slot.name
                )
            })?,
            also_accepted: None,
            losses: ColorLosses {
                alpha: accepts.alpha_removal(),
                radiance: None,
            },
            overshoot_loss: OvershootLoss::None,
        },
    };
    Ok(Some(TextureRead {
        image,
        read_as: ReadAs::Converted(read_as),
    }))
}

/// `read`, by the input `input` of `reader`, and who its chain warns at
/// runtime of a clamp only the image's data tells
/// (`OvershootLoss::OnlyItsDataTells`).
fn with_runtime_clamp_warning(
    graph: &IrGraph,
    reader: &IrNode,
    input: &str,
    read: TextureRead,
) -> (TextureRead, Option<ClampedReading>) {
    let warning = matches!(&read.read_as,
        ReadAs::Converted(conversion) if conversion.overshoot_loss == OvershootLoss::OnlyItsDataTells)
    .then(|| clamped_reading(graph, reader, input, read.image));
    (read, warning)
}

/// How the images the passes read above level 0 are read, in the order the
/// passes bind them, and who each one's chain warns
/// (`with_runtime_clamp_warning`).
fn reads_above_level_zero(
    graph: &IrGraph,
    known: &mut ProducedEncodings,
) -> Result<Vec<(TextureRead, Option<ClampedReading>)>> {
    let mut reads = Vec::new();
    for node in &graph.nodes {
        let bindings = bindings_of(node);
        let sampler_of = |name: &str| {
            bindings
                .iter()
                .find(|slot| slot.name == name)
                .and_then(|slot| slot.resource.producer())
        };
        for slot in bindings {
            let reads_levels = match &slot.sampling {
                TextureSampling::Ignored | TextureSampling::LevelZero => false,
                TextureSampling::AboveLevelZero => true,
                // A sampler the pass doesn't bind, or whose mode is computed,
                // lets them through: never too few levels.
                TextureSampling::AboveLevelZeroThrough(samplers) => {
                    samplers.iter().any(|sampler_name| {
                        sampler_of(sampler_name).is_none_or(|sampler| {
                            constant_mipmap_mode(graph, sampler.address) != Some(MipmapMode::Off)
                        })
                    })
                }
            };
            if !reads_levels {
                continue;
            }
            match texture_read(graph, known, slot)? {
                Some(read) => reads.push(with_runtime_clamp_warning(graph, node, &slot.name, read)),
                // Every sampled texture declares what it accepts
                // (`TextureReads`).
                None if slot.resource.from.is_some() => {
                    return Err(internal_error!(
                        "the texture `{}` is read above level 0, but its pass declares nothing it accepts there",
                        slot.name
                    ));
                }
                None => {}
            }
        }
    }
    Ok(reads)
}

fn bindings_of(node: &IrNode) -> &[BindingSlot] {
    match node {
        IrNode::RenderPass(pass) => &pass.bindings,
        IrNode::ComputePass(pass) => &pass.bindings,
        _ => &[],
    }
}

fn bindings_of_mut(node: &mut IrNode) -> Option<&mut Vec<BindingSlot>> {
    match node {
        IrNode::RenderPass(pass) => Some(&mut pass.bindings),
        IrNode::ComputePass(pass) => Some(&mut pass.bindings),
        _ => None,
    }
}

/// The mode of the sampler `sampler_pin` points at, when a constant sets it.
fn constant_mipmap_mode(graph: &IrGraph, sampler_pin: OutputPinAddress) -> Option<MipmapMode> {
    let IrNode::Sampler(sampler) = graph.nodes.get(sampler_pin.node.0)? else {
        return None;
    };
    let mode = sampler.mipmap_mode.producer()?;
    let IrNode::Constant(constant) = graph.nodes.get(mode.address.node.0)? else {
        return None;
    };
    let Value::Enum(value) = &constant.value else {
        return None;
    };
    MipmapMode::resolve(value).ok()
}
