use crate::data_graph::DataNode;
use crate::ir::impl_ir_node;
use crate::pin::{InputPin, TypedAtConstruction};
use runtime::operations::prelude::*;
use slots::{Bundle, Role, Shape, SlotType, TypeKind};
use utils::{Result, ResultExt, user_error};

/// Uploads the channel columns of a Bundle (an audio Table, or what was
/// computed per channel) to a texture so they can bind as an image, one row
/// per column, in the order its producer has them. The layout lives in the
/// runtime op. See `56-ISF Audio.md` and `111-Audio as Image Node.md`.
#[derive(Debug, Clone, DataNode)]
#[data_node(no_default)]
pub struct DtnColumnsToImage {
    pub label: Option<String>,
    /// The channel columns, found in its producer by their roles.
    pub columns: InputPin<TypedAtConstruction>,
}

impl DtnColumnsToImage {
    /// Reads the members of `producer`, a Bundle, that play a channel role:
    /// each a `Buffer<Number>`, or a single Number, a column of one. Errors
    /// when it has none, or one of another type.
    pub fn of_channels(producer: &DataType) -> Result<Self> {
        let bundle = match producer.as_slot() {
            Some(SlotType::Bundle { bundle, .. }) => bundle,
            _ => return Err(user_error!("an image of channels is made of a Bundle, not a {producer}")),
        };
        let channels: Vec<_> = bundle
            .members()
            .iter()
            .filter(|member| matches!(member.role, Some(Role::Channel(_))))
            .cloned()
            .collect();
        if let Some(member) = channels.iter().find(|member| !is_number_column(&member.slot_type)) {
            return Err(user_error!(
                "the channel `{}` is a {}, not numbers to make an image of",
                member.id,
                member.slot_type
            ));
        }
        let columns = Bundle::new(channels, bundle.has_shared_extent())
            .context("an image of channels needs channels")?;
        Ok(Self {
            label: None,
            columns: InputPin::new_typed("columns", DataType::Slot(SlotType::bundle(columns))),
        })
    }
}

/// A `Buffer<Number>`, or a single Number.
fn is_number_column(slot_type: &SlotType) -> bool {
    slot_type.as_simple().is_some_and(|simple| {
        *simple.kind() == TypeKind::Number
            && matches!(simple.shape(), Shape::Buffer | Shape::Single)
            && !simple.wrappers().optional
    })
}

impl_ir_node!(DtnColumnsToImage => DtyImage, ColumnsToImage);
