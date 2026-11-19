//! The shape every file-backed loader expands into: read the file, decode it
//! when there is one, fall back to a default while none is picked.

use crate::data_graph::{DataGraph, ErasedDataNode};
use crate::ir::{DtnLoadFile, DtnMatchOption, DtnMatchOptionDyn, IrGraph};
use crate::pin::{IntoOutputPin, OutputPin, StaticPinKind, TypedAtConstruction};
use runtime::operations::prelude::{DataType, DtyBytes, WithDataType};
use utils::Result;

/// Adds `file`, then a match on what it read: `decode` makes an `Output` of
/// the bytes, `none` is the `Output` while no file is picked.
pub(crate) fn load_and_decode<Output: WithDataType + StaticPinKind, P: IntoOutputPin>(
    graph: &mut IrGraph,
    file: DtnLoadFile,
    label: Option<String>,
    decode: impl FnOnce(&mut DataGraph, OutputPin<DtyBytes>) -> P,
    none: Box<dyn ErasedDataNode>,
) -> OutputPin<Output> {
    let file = graph.add_node(file);
    let mut decoded = DtnMatchOption::<DtyBytes, Output>::new(
        Box::new(DataGraph::of_one_parameter::<DtyBytes, _>("bytes", decode)),
        none,
    );
    decoded.label = label;
    decoded.option.connect(file);
    graph.add_node(decoded)
}

/// [`load_and_decode`] for an `output` whose type is known only once built
/// (a Table of the schema compiled).
pub(crate) fn load_and_decode_dyn<P: IntoOutputPin>(
    graph: &mut IrGraph,
    file: DtnLoadFile,
    label: Option<String>,
    output: DataType,
    decode: impl FnOnce(&mut DataGraph, OutputPin<DtyBytes>) -> P,
    none: Box<dyn ErasedDataNode>,
) -> Result<OutputPin<TypedAtConstruction>> {
    let file = graph.add_node(file);
    let mut decoded = DtnMatchOptionDyn::new(
        DtyBytes::data_type(),
        output,
        Box::new(DataGraph::of_one_parameter::<DtyBytes, _>("bytes", decode)),
        none,
    );
    decoded.label = label;
    decoded.option.connect(file)?;
    Ok(graph.add_node(decoded))
}
