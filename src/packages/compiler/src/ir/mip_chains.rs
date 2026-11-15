//! Where a unit's images need a mip chain. See `240-Mipmaps Where Read.md`.

use crate::ir::{DtnMipmapped, IrGraph, IrNode, TextureSampling};
use crate::pin::{IntoOutputPin, OutputPin, OutputPinAddress, TypedAtConstruction};
use runtime::operations::prelude::MipmapMode;
use utils::Result;
use values::prelude::{EnumValueBridge, Value};

/// Gives one `DtnMipmapped` to each image that some pass reads above level
/// 0, and binds it in the image's place wherever a pass samples that image -
/// at level 0 too, so both read one texture rather than the image beside its
/// mipmapped copy.
pub(crate) fn place_mip_chains(graph: &mut IrGraph) -> Result<()> {
    // In the order the passes read them, so the graph comes out the same every
    // time.
    let mut mipmapped_of: Vec<(OutputPinAddress, OutputPinAddress)> = Vec::new();
    for image in images_read_above_level_zero(graph) {
        if mipmapped_of.iter().any(|(of, _)| *of == image.address) {
            continue;
        }
        let address = image.address;
        let mut mipmapped = DtnMipmapped::new();
        mipmapped.image.connect(image)?;
        mipmapped_of.push((address, graph.add_node(mipmapped).into_output_pin().address));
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
            if let Some(image) = slot.resource.from
                && let Some((_, mipmapped)) = mipmapped_of.iter().find(|(of, _)| *of == image)
            {
                slot.resource.from = Some(*mipmapped);
            }
        }
    }
    Ok(())
}

/// The images the passes read above level 0, in the order they bind them.
fn images_read_above_level_zero(graph: &IrGraph) -> Vec<OutputPin<TypedAtConstruction>> {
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
                images.push(image);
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
