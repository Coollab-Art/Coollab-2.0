use crate::data_graph::{DataNode, TypedDataNode};
use crate::ir::{IntoIrNode, IrGraph, IrNode};
use crate::pin::{InputPin, OutputPinSpec, OutputPins, TypedAtConstruction};
use runtime::operations::prelude::*;
use slots::{Bundle, Encoding, IntWidth, MemberPath, Produces, SlotType};
use utils::{Result, user_error};

/// Which rows of several Tables go together, as a UiNode applied to every
/// row pairs them (`OpPairRows`): by their element ids when each Table has
/// them, else by their index. An output per Table, named as its input, the
/// index of its row in each pair - which `DtnGatherElements` gathers each
/// of its columns by.
#[derive(Debug, Clone, DataNode)]
#[data_node(no_default)]
pub struct DtnPairRows {
    pub label: Option<String>,
    /// One per Table, named as the input it is wired into, which an error
    /// names it by.
    pub tables: Vec<InputPin<TypedAtConstruction>>,
    /// What each of `tables` holds, in order.
    bundles: Vec<Bundle>,
}

impl DtnPairRows {
    /// The rows of Tables of `tables`, each with the name of the input it is
    /// wired into. A user error on a Bundle that is no Table, or a Table of
    /// no column, which has no rows to count.
    pub fn new(tables: Vec<(String, Bundle)>) -> Result<Self> {
        for (name, bundle) in &tables {
            if !bundle.has_shared_extent() {
                return Err(user_error!(
                    "the rows of what is wired into '{name}' are paired, but it is no Table"
                ));
            }
            if bundle.columns().next().is_none() {
                return Err(user_error!(
                    "the Table wired into '{name}' has no column to count its rows by"
                )
                .fix("wire a Table of at least one column"));
            }
        }
        let (pins, bundles) = tables
            .into_iter()
            .map(|(name, bundle)| {
                let pin =
                    InputPin::new_typed(&name, DataType::Slot(SlotType::bundle(bundle.clone())));
                (pin, bundle)
            })
            .unzip();
        Ok(Self {
            label: None,
            tables: pins,
            bundles,
        })
    }

    pub(crate) fn bundles(&self) -> &[Bundle] {
        &self.bundles
    }

    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        self.tables
            .iter()
            .map(|table| {
                OutputPinSpec::new(&table.name, DtyBuffer::<DtyInteger>::data_type()).with_produces(
                    vec![(
                        MemberPath::root(),
                        Produces::Fixed(Encoding::Integer(IntWidth::I64)),
                    )],
                )
            })
            .collect()
    }
}

impl IntoIrNode for DtnPairRows {
    fn into_node(self) -> IrNode {
        IrNode::PairRows(Box::new(self))
    }
}

impl TypedDataNode for DtnPairRows {
    type Outputs = OutputPins;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        graph.add_atomic(self)
    }
}
