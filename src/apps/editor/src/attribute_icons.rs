//! The icon of each particle attribute: on a rule's toggles, on the canvas
//! and in the Inspector, and on the nodes menu's particle boxes.

use egui_phosphor::regular as icons;
use slots::ElementRole;

pub fn attribute_icon(role: ElementRole) -> &'static str {
    match role {
        ElementRole::Position => icons::MAP_PIN,
        ElementRole::Velocity => icons::ARROW_FAT_RIGHT,
        ElementRole::Rotation => icons::ARROW_CLOCKWISE,
        ElementRole::Color => icons::PALETTE,
        ElementRole::Opacity => icons::DROP_HALF,
        ElementRole::Radius | ElementRole::Scale | ElementRole::Size => icons::ARROWS_OUT,
        ElementRole::Age | ElementRole::Lifetime => icons::HOURGLASS,
        ElementRole::Id => icons::HASH,
    }
}

/// A custom attribute's, which has no role.
pub const CUSTOM_ATTRIBUTE_ICON: &str = icons::TAG;

/// Whether a UiNode takes part: on, and left out.
pub const ENABLED_ICON: &str = icons::EYE;
pub const DISABLED_ICON: &str = icons::EYE_SLASH;
