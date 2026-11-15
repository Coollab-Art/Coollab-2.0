//! Where an expanded unit's images need a mip chain. See
//! `240-Mipmaps Where Read.md`.

use crate::ir::{DtnMipmapped, IrGraph, IrNode, TextureSampling};
use crate::pin::{IntoOutputPin, OutputPinAddress};

/// Gives each image some pass samples above level 0 one `DtnMipmapped`, and
/// binds it in its place wherever a pass samples that image - at level 0
/// too, since the chain's level 0 is the image: one texture, rather than the
/// image beside its mipmapped copy.
pub(crate) fn place_mip_chains(graph: &mut IrGraph) {
    // In the order the passes sample them, so the graph comes out the same
    // every time.
    let mut needing_mips: Vec<OutputPinAddress> = Vec::new();
    for (image, sampling) in sampled_slots(graph) {
        if sampling == TextureSampling::AboveLevelZero && !needing_mips.contains(&image) {
            needing_mips.push(image);
        }
    }
    let mipmapped_of: Vec<(OutputPinAddress, OutputPinAddress)> = needing_mips
        .into_iter()
        .map(|image| {
            let mut node = DtnMipmapped::new();
            node.image.from = Some(image);
            (image, graph.add_node(node).into_output_pin().address)
        })
        .collect();
    for node in &mut graph.nodes {
        let bindings = match node {
            IrNode::RenderPass(pass) => &mut pass.bindings,
            IrNode::ComputePass(pass) => &mut pass.bindings,
            _ => continue,
        };
        for slot in bindings {
            if slot.sampling == TextureSampling::None {
                continue;
            }
            if let Some(image) = slot.resource.from
                && let Some((_, mipmapped)) = mipmapped_of.iter().find(|(of, _)| *of == image)
            {
                slot.resource.from = Some(*mipmapped);
            }
        }
    }
}

/// Every pass binding of a sampled texture: its image and how it is
/// sampled.
fn sampled_slots(graph: &IrGraph) -> Vec<(OutputPinAddress, TextureSampling)> {
    graph
        .nodes
        .iter()
        .flat_map(|node| match node {
            IrNode::RenderPass(pass) => pass.bindings.as_slice(),
            IrNode::ComputePass(pass) => pass.bindings.as_slice(),
            _ => &[],
        })
        .filter(|slot| slot.sampling != TextureSampling::None)
        .filter_map(|slot| Some((slot.resource.from?, slot.sampling)))
        .collect()
}
