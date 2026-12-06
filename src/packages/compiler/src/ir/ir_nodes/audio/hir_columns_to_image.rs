use crate::hir_graph::HirNode;
use crate::ir::impl_ir_node;
use crate::pin::{InputPin, OutputPin, TypedAtConstruction};
use runtime::operations::prelude::*;
use slots::{Bundle, Encoding, Format, Member, ProducedEncoding, Role, SlotType};
use utils::{Result, ResultExt, internal_error, user_error};

/// Uploads the channel columns of a Bundle (an audio Table, or what was
/// computed per channel) to a texture so they can bind as an image, one row
/// per column, in the order its producer has them. The layout lives in the
/// runtime op. See `56-ISF Audio.md` and `111-Audio as Image Node.md`.
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirColumnsToImage {
    pub label: Option<String>,
    /// The channel columns, found in its producer by their roles.
    pub columns: InputPin<TypedAtConstruction>,
}

impl HirColumnsToImage {
    /// Reads the members of `producer`, a Bundle, that play a channel role:
    /// each a `Buffer<Number>`, or a single Number, a row of one. Errors
    /// when it has none, or one of another type.
    pub fn of_channels(producer: OutputPin<TypedAtConstruction>) -> Result<Self> {
        let produced = producer.pin_type();
        let Some(SlotType::Bundle { bundle, .. }) = produced.as_data_slot() else {
            return Err(internal_error!(
                "an image of channels is made of a Bundle, not a {produced}"
            ));
        };
        let channels: Vec<_> = bundle
            .members()
            .iter()
            .filter(|member| matches!(member.role, Some(Role::Channel(_))))
            .cloned()
            .collect();
        if let Some(member) = channels.iter().find(|member| !is_number_row(member)) {
            return Err(user_error!(
                "the channel `{}` is a {}, not numbers to make an image of",
                member.id,
                member.slot_type
            ));
        }
        let channels = Bundle::new(channels, bundle.has_shared_extent())
            .context("an image of channels needs channels")?;
        let mut columns =
            InputPin::new_typed("columns", DataType::Slot(SlotType::bundle(channels)));
        columns.connect(producer)?;
        Ok(Self {
            label: None,
            columns,
        })
    }
}

/// A channel its role accepts (a `Buffer<Number>`, or a single Number),
/// never missing.
fn is_number_row(member: &Member) -> bool {
    member
        .role
        .as_ref()
        .is_some_and(|role| role.accepts(&member.slot_type))
        && !member.slot_type.is_optional()
}

impl HirColumnsToImage {
    fn produces(&self) -> (ProducedEncoding, Option<Format>) {
        (ProducedEncoding::Fixed(Encoding::Number), Some(Format::F32))
    }
}

impl_ir_node!(HirColumnsToImage => DtyNumberImage, ColumnsToImage, produces Self::produces);
