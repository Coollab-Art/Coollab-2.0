//! The time wired into the shipped Sine's `x`, the Sine into the shipped Dithering ISF's Offset,
//! dithering the shipped Linear Gradient: an ISF's number reads code as a Brick's does, the Sine
//! called by the function the ISF is, a single value of each frame. The picture: the gradient,
//! dark on the left, dithered black and white by a Bayer pattern, its threshold shifted by
//! `sin(2 pi t)`: at frame 5 (1/12 s, an Offset of 0.5) only its left quarter dithered, the rest
//! white; at frame 15 (1/4 s, an Offset of 1) all of it white.

use super::into_dithering_offset;
use crate::Result;
use crate::coollab_tests::{Project, shipped_brick, ui_node, wire};
use coollab_formats::{GRAPH_UI_NODE_PIN, InheritedInputDeclaration, UiNodeKind};
use slots::{ClockRole, InheritedRole};

pub fn test() -> Result<Project> {
    let time = InheritedInputDeclaration {
        role: InheritedRole::Clock(ClockRole::CurrentTime),
    };
    into_dithering_offset(
        |offset_source| shipped_brick(offset_source, "Sine"),
        vec![ui_node("time", UiNodeKind::InheritedInput(time))],
        |offset_node, first_extra| {
            Ok(vec![wire(
                first_extra,
                GRAPH_UI_NODE_PIN,
                offset_node,
                "x",
            )?])
        },
    )
}
