use egui::style::*;
use egui::{Color32, FontData, FontDefinitions, FontFamily, Shadow, Stroke};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use utils::Clamped;

/// The editor's look: a user setting (`user_settings.set_theme`).
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Theme {
    #[default]
    Dark,
    Light,
}

impl Theme {
    pub fn palette(self) -> Palette {
        match self {
            Theme::Dark => Palette::dark(),
            Theme::Light => Palette::light(),
        }
    }
}

/// The base colors that control the entire theme.
/// Derived from Coollab v1's color category system.
#[derive(Clone, Copy)]
pub struct Palette {
    pub background: Color32,
    pub medium: Color32,
    pub bright: Color32,
    pub text: Color32,
    pub accent: Color32,
    pub warning: Color32,
    pub error: Color32,
}

impl Palette {
    pub fn dark() -> Self {
        Self {
            background: Color32::from_rgb(16, 18, 20),
            medium: Color32::from_rgb(28, 32, 37),
            bright: Color32::from_rgb(50, 57, 67),
            text: Color32::from_rgb(228, 233, 232),
            accent: Color32::from_rgb(77, 114, 227),
            warning: Color32::from_rgb(212, 148, 23),
            error: Color32::from_rgb(191, 64, 92),
        }
    }

    pub fn light() -> Self {
        Self {
            background: Color32::from_rgb(228, 233, 232),
            medium: Color32::from_rgb(205, 211, 220),
            bright: Color32::from_rgb(171, 179, 193),
            text: Color32::from_rgb(16, 18, 20),
            accent: Color32::from_rgb(77, 114, 227),
            warning: Color32::from_rgb(212, 148, 23),
            error: Color32::from_rgb(191, 64, 92),
        }
    }
}

pub fn to_wgpu_color(color: Color32) -> wgpu::Color {
    wgpu::Color {
        r: color.r() as f64 / 255.0,
        g: color.g() as f64 / 255.0,
        b: color.b() as f64 / 255.0,
        a: color.a() as f64 / 255.0,
    }
}

/// Adjust perceptual lightness in Okhsl color space.
/// `delta` is in the range -1.0..1.0 (0.1 = 10% lighter).
pub fn adjust_brightness(color: Color32, delta: f32) -> Color32 {
    let oklab = okhsl::srgb_to_oklab(okhsl::Rgb::new(color.r(), color.g(), color.b()));
    let mut hsl = okhsl::oklab_to_okhsl(oklab);
    hsl.l = (hsl.l + delta).clamped(0.0, 1.0);
    let rgb = okhsl::oklab_to_srgb(okhsl::okhsl_to_oklab(hsl));
    Color32::from_rgba_unmultiplied(rgb.r, rgb.g, rgb.b, color.a())
}

pub fn with_alpha(color: Color32, alpha: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(
        color.r(),
        color.g(),
        color.b(),
        (alpha * 255.0).round() as u8,
    )
}

/// Sets both colors (from `theme`'s palette) and non-color style settings
/// (rounding, spacing, etc.).
pub fn apply(ctx: &egui::Context, theme: Theme) {
    let palette = &theme.palette();
    let is_dark = theme == Theme::Dark;

    // Derived colors matching v1's group modifiers
    let bright_brighter = adjust_brightness(palette.bright, 0.105);
    let medium_darker = adjust_brightness(palette.medium, -0.25);
    let medium_brighter = adjust_brightness(palette.medium, 0.035);
    let text_darker = with_alpha(palette.text, 0.75);

    let corner_radius = 9.0; // v1's FrameRounding - pill-shaped

    let visuals = Visuals {
        dark_mode: is_dark,

        override_text_color: None,
        weak_text_alpha: 0.65,
        weak_text_color: Some(text_darker),

        // Panels and windows
        panel_fill: palette.medium,
        window_fill: palette.medium,
        extreme_bg_color: palette.background,
        faint_bg_color: palette.medium,
        code: CodeVisuals {
            bg_color: palette.medium,
            ..CodeVisuals::default()
        },

        // Selection
        selection: Selection {
            bg_fill: with_alpha(palette.accent, 0.4),
            stroke: Stroke::new(1.0_f32, palette.accent),
        },

        hyperlink_color: palette.accent,
        warn_fg_color: palette.warning,
        error_fg_color: palette.error,

        // Window chrome
        window_corner_radius: 1.0.into(), // v1: WindowRounding = 1
        window_shadow: Shadow {
            offset: [0, 2],
            blur: 8,
            spread: 0,
            color: Color32::from_black_alpha(if is_dark { 96 } else { 32 }),
        },
        window_stroke: Stroke::new(1.0_f32, palette.bright),
        menu_corner_radius: 1.0.into(), // v1: PopupRounding = 1
        popup_shadow: Shadow {
            offset: [0, 2],
            blur: 6,
            spread: 0,
            color: Color32::from_black_alpha(if is_dark { 80 } else { 24 }),
        },

        text_cursor: egui::style::TextCursorStyle {
            stroke: Stroke::new(2.0_f32, palette.text),
            ..Default::default()
        },

        // egui shows it only over a `Button`: `interact_cursor::point_at_clickable` everywhere.
        interact_cursor: Some(egui::CursorIcon::PointingHand),
        disabled_alpha: 0.38, // v1: DisabledAlpha

        collapsing_header_frame: true,
        // Striped like tables, which egui stripes by default.
        grid: GridStyle {
            striped: true,
            ..GridStyle::default()
        },
        handle_shape: HandleShape::Circle, // v1: GrabRounding = 9 (fully round)
        slider_trailing_fill: true,

        widgets: Widgets {
            noninteractive: WidgetVisuals {
                bg_fill: palette.medium,
                weak_bg_fill: palette.medium,
                bg_stroke: Stroke::new(1.0_f32, palette.bright),
                fg_stroke: Stroke::new(1.0_f32, palette.text),
                corner_radius: corner_radius.into(),
                expansion: 0.0,
            },
            inactive: WidgetVisuals {
                bg_fill: palette.medium,
                weak_bg_fill: palette.bright,
                bg_stroke: Stroke::NONE, // v1: FrameBorderSize = 0
                fg_stroke: Stroke::new(1.0_f32, palette.text),
                corner_radius: corner_radius.into(),
                expansion: 0.0,
            },
            hovered: WidgetVisuals {
                bg_fill: medium_brighter,
                weak_bg_fill: bright_brighter,
                bg_stroke: Stroke::new(1.0_f32, bright_brighter),
                fg_stroke: Stroke::new(1.5_f32, palette.text),
                corner_radius: corner_radius.into(),
                expansion: 1.0,
            },
            active: WidgetVisuals {
                bg_fill: medium_darker,
                weak_bg_fill: palette.accent,
                bg_stroke: Stroke::new(1.0_f32, palette.accent),
                fg_stroke: Stroke::new(2.0_f32, palette.text),
                corner_radius: corner_radius.into(),
                expansion: 1.0,
            },
            open: WidgetVisuals {
                bg_fill: palette.medium,
                weak_bg_fill: palette.medium,
                bg_stroke: Stroke::new(1.0_f32, palette.bright),
                fg_stroke: Stroke::new(1.0_f32, palette.text),
                corner_radius: corner_radius.into(),
                expansion: 0.0,
            },
        },

        // Inherit remaining non-color settings from egui defaults
        ..if is_dark {
            Visuals::dark()
        } else {
            Visuals::light()
        }
    };

    ctx.set_visuals(visuals);

    // Spacing settings from v1's style.json
    let mut style = (*ctx.global_style()).clone();
    style.spacing.button_padding = [7.0, 4.0].into(); // v1: FramePadding
    style.spacing.item_spacing = [3.0, 3.5].into(); // v1: ItemSpacing
    style.spacing.window_margin = 6.0.into(); // v1: WindowPadding
    style.spacing.menu_margin = 6.0.into(); // Match window_margin
    style.spacing.indent = 16.0; // v1: IndentSpacing
    style.spacing.indent_ends_with_horizontal_line = true;
    style.spacing.interact_size = [40.0, 20.0].into(); // Slightly taller click targets
    style.spacing.slider_rail_height = 6.0; // Thinner rails, looks refined with circle handles
    style.spacing.icon_width = 16.0; // Slightly larger checkboxes/radio buttons
    style.spacing.icon_spacing = 6.0; // v1: ItemInnerSpacing.x
    style.spacing.tooltip_width = 300.0; // Narrower tooltips
    style.spacing.scroll.bar_width = 12.0; // v1: ScrollbarSize
    style.interaction.tooltip_delay = 0.1; // v1: HoverDelayShort = 0.15
    ctx.set_global_style(style);
}

/// The editor's fonts, set once: a theme changes no font.
pub fn install_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    fonts.font_data.insert(
        "Satoshi".to_owned(),
        Arc::new(FontData::from_static(include_bytes!(
            "../res/fonts/Satoshi-Regular.otf"
        ))),
    );
    fonts.font_data.insert(
        "SatoshiBold".to_owned(),
        Arc::new(FontData::from_static(include_bytes!(
            "../res/fonts/Satoshi-Bold.otf"
        ))),
    );
    fonts.font_data.insert(
        "SatoshiItalic".to_owned(),
        Arc::new(FontData::from_static(include_bytes!(
            "../res/fonts/Satoshi-Italic.otf"
        ))),
    );
    fonts.font_data.insert(
        "RobotoMono".to_owned(),
        Arc::new(FontData::from_static(include_bytes!(
            "../res/fonts/RobotoMono-Regular.ttf"
        ))),
    );
    // Its COLRv1 version: vector colour glyphs, which epaint draws (its `color_fonts`).
    let emoji = "NotoColorEmoji".to_owned();
    fonts.font_data.insert(
        emoji.clone(),
        Arc::new(FontData::from_static(include_bytes!(
            "../res/fonts/NotoColorEmoji.ttf"
        ))),
    );
    // Satoshi as primary proportional font, then the colour emoji, then
    // egui's default as fallback for missing glyphs, then its monospace font
    // for the box drawing of a compile error.
    let proportional = fonts.families.entry(FontFamily::Proportional).or_default();
    proportional.splice(0..0, ["Satoshi".to_owned(), emoji.clone()]);
    proportional.push("Hack".to_owned());
    fonts
        .families
        .entry(FontFamily::Monospace)
        .or_default()
        .splice(0..0, ["RobotoMono".to_owned(), emoji.clone()]);
    // Bold and Italic as custom families
    fonts
        .families
        .entry(FontFamily::Name("Bold".into()))
        .or_default()
        .extend([
            "SatoshiBold".to_owned(),
            "Satoshi".to_owned(),
            emoji.clone(),
        ]);
    fonts
        .families
        .entry(FontFamily::Name("Italic".into()))
        .or_default()
        .extend([
            "SatoshiItalic".to_owned(),
            "Satoshi".to_owned(),
            emoji.clone(),
        ]);
    egui_phosphor::add_to_fonts(&mut fonts, egui_phosphor::Variant::Regular);
    ctx.set_fonts(fonts);
}

#[cfg(test)]
mod tests {
    use egui::{Color32, FontFamily, FontId};

    /// The bug report block says "🙏", in every family the editor writes in.
    #[test]
    fn an_emoji_is_drawn_in_colour() {
        let ctx = egui::Context::default();
        super::install_fonts(&ctx);
        let families = [
            FontFamily::Proportional,
            FontFamily::Monospace,
            FontFamily::Name("Bold".into()),
            FontFamily::Name("Italic".into()),
        ];
        let mut is_color = Vec::new();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            is_color = families
                .iter()
                .map(|family| {
                    let galley = ui.painter().layout_no_wrap(
                        "🙏".to_owned(),
                        FontId::new(14.0, family.clone()),
                        Color32::WHITE,
                    );
                    galley
                        .rows
                        .iter()
                        .flat_map(|row| &row.glyphs)
                        .any(|glyph| glyph.is_color)
                })
                .collect();
        });
        // No renderer takes the font atlas.
        output.textures_delta.clear();
        assert_eq!(is_color, [true; 4]);
    }
}
