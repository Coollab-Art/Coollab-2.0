//! Where a unit's images need a mip chain. See `240-Mipmaps Where Read.md`.

use crate::ir::{BindingSlot, DtnMipmapped, IrGraph, IrNode, TextureSampling};
use crate::pin::{IntoOutputPin, OutputPin, OutputPinAddress, TypedAtConstruction};
use runtime::operations::prelude::{MipFiltering, MipmapMode};
use slots::prelude::{EnumValueBridge, Value};
use utils::Result;

/// Gives one `DtnMipmapped` to each image that some pass reads above level
/// 0, and binds it in the image's place wherever a pass samples that image -
/// at level 0 too, so both read one texture rather than the image beside its
/// mipmapped copy. A pass reading the image as a colour gets levels filtered
/// in linear light, one reading it as data levels filtered as stored
/// (`mip_filtering`).
pub(crate) fn place_mip_chains(graph: &mut IrGraph) -> Result<()> {
    // In the order the passes read them, so the graph comes out the same every
    // time.
    let mut mipmapped_of: Vec<((OutputPinAddress, MipFiltering), OutputPinAddress)> = Vec::new();
    for (image, filtering) in images_read_above_level_zero(graph) {
        let read = (image.address, filtering);
        if mipmapped_of.iter().any(|(of, _)| *of == read) {
            continue;
        }
        let mut mipmapped = DtnMipmapped::new(filtering);
        mipmapped.image.connect(image)?;
        mipmapped_of.push((read, graph.add_node(mipmapped).into_output_pin().address));
    }
    for node in &mut graph.nodes {
        let bindings = match node {
            IrNode::RenderPass(pass) => &mut pass.bindings,
            IrNode::ComputePass(pass) => &mut pass.bindings,
            _ => continue,
        };
        for slot in bindings {
            if slot.sampling == TextureSampling::Ignored {
                continue;
            }
            let filtering = mip_filtering(slot);
            if let Some(image) = slot.resource.from
                && let Some((_, mipmapped)) = mipmapped_of
                    .iter()
                    .find(|(of, _)| *of == (image, filtering))
            {
                slot.resource.from = Some(*mipmapped);
            }
        }
    }
    Ok(())
}

/// How the levels of what `slot` binds are filtered: as a colour when the
/// pass declares what it accepts there, as stored for data
/// (`TextureRead::Data`).
fn mip_filtering(slot: &BindingSlot) -> MipFiltering {
    if slot.resource.accepts.is_empty() {
        MipFiltering::AsStored
    } else {
        MipFiltering::LinearLight
    }
}

/// The images the passes read above level 0, in the order they bind them,
/// each with how its levels are filtered.
fn images_read_above_level_zero(
    graph: &IrGraph,
) -> Vec<(OutputPin<TypedAtConstruction>, MipFiltering)> {
    let mut images = Vec::new();
    for node in &graph.nodes {
        let bindings = match node {
            IrNode::RenderPass(pass) => pass.bindings.as_slice(),
            IrNode::ComputePass(pass) => pass.bindings.as_slice(),
            _ => continue,
        };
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
            if reads_levels && let Some(image) = slot.resource.producer() {
                images.push((image, mip_filtering(slot)));
            }
        }
    }
    images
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
